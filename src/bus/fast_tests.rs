//! Relaxed playback keeps the exact scheduler's write buffering and VDP1
//! port ownership in aggregate, although devices catch up after the CPUs.
use super::*;
use crate::vdp1::{REGISTERS, VRAM};

const TEXTURE: u32 = VRAM | 0x2000_0000;

fn relaxed() -> Bus {
    let mut bus = Bus::default();
    bus.set_fast_video(true);
    bus.set_fast_running(true);
    bus
}

#[test]
fn a_quiet_relaxed_bus_still_completes_local_pipeline_waits() {
    let mut bus = relaxed();
    bus.set_slave_enabled(true);
    for cpu in [Processor::Master, Processor::Slave] {
        bus.queue_cached_pipeline_wait(cpu, 5);
        assert!(bus.fast_bus_quiet());
        bus.fast_advance(2).unwrap();
        assert!(!bus.take_cpu_transaction_completion(cpu));
        bus.fast_advance(128).unwrap();
        assert!(bus.take_cpu_transaction_completion(cpu));
        assert!(!bus.take_cpu_transaction_completion(cpu));
        bus.finish_cpu_transaction(cpu);
    }
}

/// The store's own bus time, as the serial model charged it to the CPU.
fn serial_store_clocks() -> u32 {
    let mut bus = Bus::default();
    bus.for_cpu(Processor::Master)
        .write32(TEXTURE, 0x1234_5678)
        .unwrap();
    bus.cpu_main_delay(Processor::Master, 1)
}

#[test]
fn relaxed_cpu_stores_are_posted_and_the_next_external_access_waits() {
    let store = serial_store_clocks();
    // Reset BCR1 gives CS2 six Tw states plus T1/T2.
    assert_eq!(store, 8);
    let mut bus = relaxed();
    bus.set_fast_cpu_time(Processor::Master, 100);
    bus.for_cpu(Processor::Master)
        .write32(TEXTURE, 0x1234_5678)
        .unwrap();
    // One issue state plus the internal-bus acceptance clock.
    assert_eq!(bus.cpu_main_delay(Processor::Master, 1), 2);
    // A second store two clocks later first waits for the BSC beats.
    bus.set_fast_cpu_time(Processor::Master, 102);
    bus.for_cpu(Processor::Master)
        .write32(TEXTURE + 4, 0)
        .unwrap();
    assert_eq!(bus.cpu_main_delay(Processor::Master, 1), 2 + (store - 1));
    // A read waits for the pending write; once drained it pays only itself.
    bus.set_fast_cpu_time(Processor::Master, 104);
    bus.for_cpu(Processor::Master).read32(TEXTURE).unwrap();
    let waited = bus.cpu_main_delay(Processor::Master, 1);
    bus.set_fast_cpu_time(Processor::Master, 10_000);
    bus.for_cpu(Processor::Master).read32(TEXTURE).unwrap();
    let drained = bus.cpu_main_delay(Processor::Master, 1);
    // Each store is accepted after its predecessor drains, then takes its beats.
    assert_eq!(waited - drained, 100 + 2 * (1 + store) - 104);
}

#[test]
fn relaxed_sound_area_reads_wait_for_the_scsp_on_both_b_bus_halfwords() {
    use crate::sound::{SCSP, SOUND_RAM};
    // The reference SCU's calibration: every CPU read runs both 16-bit
    // halves of the aligned longword at 24 clocks each (Mednafen/Beetle
    // Saturn `SCU_FromSH2_BusRW_DB_u8/_u16/_u32`), whatever the cycle's own
    // waits.
    let mut bus = relaxed();
    let mut at = 0;
    for processor in [Processor::Master, Processor::Slave] {
        for address in [SOUND_RAM | 0x2000_0000, SCSP | 0x2000_0400] {
            at += 5_000;
            bus.set_fast_cpu_time(processor, at);
            bus.for_cpu(processor).read32(address).unwrap();
            assert_eq!(bus.cpu_main_delay(processor, 1), 48);
        }
        for address in [SOUND_RAM | 0x2000_0002, SCSP | 0x2000_0408] {
            at += 5_000;
            bus.set_fast_cpu_time(processor, at);
            bus.for_cpu(processor).read16(address).unwrap();
            assert_eq!(bus.cpu_main_delay(processor, 1), 48);
        }
        at += 5_000;
        bus.set_fast_cpu_time(processor, at);
        bus.for_cpu(processor)
            .read8(SOUND_RAM | 0x2000_0001)
            .unwrap();
        assert_eq!(bus.cpu_main_delay(processor, 1), 48);
    }
    // Stores stay posted, and other B-bus reads keep their own cycle.
    at += 5_000;
    bus.set_fast_cpu_time(Processor::Master, at);
    bus.for_cpu(Processor::Master)
        .write32(SOUND_RAM | 0x2000_0000, 0x1234_5678)
        .unwrap();
    assert_eq!(bus.cpu_main_delay(Processor::Master, 1), 2);
    at += 5_000;
    bus.set_fast_cpu_time(Processor::Master, at);
    bus.for_cpu(Processor::Master).read32(TEXTURE).unwrap();
    assert_eq!(bus.cpu_main_delay(Processor::Master, 1), 8);
    // The exact scheduler's functional read keeps the serial charge.
    let mut serial = Bus::default();
    serial
        .for_cpu(Processor::Master)
        .read32(SOUND_RAM | 0x2000_0000)
        .unwrap();
    assert_eq!(serial.cpu_main_delay(Processor::Master, 1), 8);
}

#[test]
fn exact_scheduler_functional_stores_keep_the_serial_charge() {
    // Relaxed playback may be selected while debugger steps or a fallback
    // field run the exact scheduler; only a relaxed field posts stores.
    let mut bus = Bus::default();
    bus.set_fast_video(true);
    bus.set_fast_cpu_time(Processor::Master, 100);
    bus.for_cpu(Processor::Master)
        .write32(TEXTURE, 0x1234_5678)
        .unwrap();
    assert_eq!(bus.cpu_main_delay(Processor::Master, 1), 8);
    assert_eq!(bus.fast_vdp1_busy[0].get(), 0);
}

#[test]
fn relaxed_vdp1_stores_hold_the_port_for_both_b_bus_halfwords() {
    let store = serial_store_clocks();
    let mut bus = relaxed();
    bus.for_cpu(Processor::Master)
        .write32(TEXTURE, 0x1234_5678)
        .unwrap();
    bus.for_cpu(Processor::Master)
        .write16(TEXTURE + 4, 0x1234)
        .unwrap();
    let halfword = {
        let mut serial = Bus::default();
        serial
            .for_cpu(Processor::Master)
            .write16(TEXTURE, 0x1234)
            .unwrap();
        serial.cpu_main_delay(Processor::Master, 1)
    };
    assert_eq!(bus.fast_vdp1_busy[0].get(), 2 * store + halfword);
    assert_eq!(bus.fast_vdp1_busy[1].get(), 0);
    bus.for_cpu(Processor::Master)
        .write16(crate::vdp1::FRAMEBUFFER | 0x2000_0000, 0)
        .unwrap();
    assert_ne!(bus.fast_vdp1_busy[1].get(), 0);
}

/// One 64x64 textured sprite, enough VRAM reads to see a stall.
fn drawing() -> Bus {
    let mut bus = relaxed();
    for (offset, value) in [
        // System clipping to the 320x224 screen.
        (0, 9),
        (0x14, 319),
        (0x16, 223),
        // Normal sprite: RGB texture at 0x8000, 64x64 at the origin.
        (0x20, 0),
        (0x24, 0xE8),
        (0x28, 0x1000),
        (0x2A, 0x0840),
        (0x40, 0x8000),
    ] {
        bus.write16(VRAM + offset, value).unwrap();
    }
    for offset in (0x8000..0x8000 + 64 * 64 * 2).step_by(2) {
        bus.write16(VRAM + offset, 0x8000 | offset as u16).unwrap();
    }
    bus.write16(REGISTERS + 2, 2).unwrap();
    bus.write16(REGISTERS + 4, 1).unwrap();
    bus
}

fn draw_clocks(bus: &mut Bus) -> u32 {
    let mut clocks = 0;
    while bus.vdp1.busy() {
        bus.fast_devices(1).unwrap();
        clocks += 1;
        assert!(clocks < 100_000);
    }
    clocks
}

#[test]
fn relaxed_vdp1_drawing_waits_for_charged_port_clocks_at_catch_up() {
    let free = draw_clocks(&mut drawing());
    let mut stalled = drawing();
    stalled.charge_fast_vdp1_busy((true, false), 1000);
    // Charges spill across catch-ups until all are spent.
    assert_eq!(draw_clocks(&mut stalled), free + 1000);
    assert_eq!(stalled.fast_vdp1_busy[0].get(), 0);
    // A framebuffer-only hold does not stop texture fetches, only plotting.
    let mut plotted = drawing();
    plotted.charge_fast_vdp1_busy((false, true), 1000);
    assert!(draw_clocks(&mut plotted) > free);
}

/// Main clocks until the last word of a cycle-steal auto-request block of
/// two 16-byte units from High Work RAM reaches VDP1 VRAM, and the CPU
/// waits the block left behind.
fn cycle_steal_block_clocks(relaxed_playback: bool) -> (u64, u32) {
    let mut bus = if relaxed_playback {
        relaxed()
    } else {
        Bus::default()
    };
    for i in 0..8 {
        bus.write32(HIGH_WRAM + 0x100 + i * 4, 0x1234_0000 + i)
            .unwrap();
    }
    for (offset, value) in [
        (0, HIGH_WRAM + 0x100),
        (4, VRAM + 0x2000),
        (8, 8),
        // Incrementing addresses, 16-byte units, auto-request cycle steal.
        (12, 0x5E01),
        (0x30, 1),
    ] {
        bus.onchip[0]
            .write32(crate::onchip::DMAC + offset, value)
            .unwrap();
    }
    let start = bus.main_clocks;
    while bus.read32(VRAM + 0x201C) != Ok(0x1234_0007) {
        if relaxed_playback {
            bus.fast_advance(1).unwrap();
        } else {
            bus.advance_clocks(1).unwrap();
        }
        assert!(bus.main_clocks - start < 10_000);
    }
    for i in 0..8 {
        assert_eq!(bus.read32(VRAM + 0x2000 + i * 4), Ok(0x1234_0000 + i));
    }
    assert_ne!(
        bus.onchip[0].read32(crate::onchip::DMAC + 12).unwrap() & 2,
        0
    );
    (
        bus.main_clocks - start,
        bus.cpu_main_delay(Processor::Master, 1),
    )
}

#[test]
fn relaxed_dmac_beats_take_the_arbiter_timing_without_cpu_charges() {
    // Posted-store drains, the cycle-steal penalty and the per-access VDP1
    // charge model the CPU's accesses. A Machi portrait copy that paid them
    // on its own beats ran six times longer and overlapped the name text.
    let exact = cycle_steal_block_clocks(false);
    assert_eq!(cycle_steal_block_clocks(true), exact);
    assert_eq!(exact.1, 1);
}

/// Starts an auto-request cycle-steal block of `units` units of `size`
/// (0 = byte, 3 = 16 bytes) from High Work RAM to VDP1 VRAM on the master.
fn start_cycle_steal_block(bus: &mut Bus, size: u32, units: u32) {
    start_block_to(bus, size, units, VRAM + 0x2000);
}
fn start_block_to(bus: &mut Bus, size: u32, units: u32, destination: u32) {
    let longwords = if size == 3 { 4 } else { 1 };
    for (offset, value) in [
        (0, HIGH_WRAM + 0x100),
        (4, destination),
        (8, units * longwords),
        (12, 0x5201 | size << 10),
        (0x30, 1),
    ] {
        bus.onchip[0]
            .write32(crate::onchip::DMAC + offset, value)
            .unwrap();
    }
}

#[test]
fn relaxed_peripheral_access_waits_for_a_sixteen_byte_cycle_steal_block() {
    // The exact scheduler withholds the peripheral bus from the owning CPU
    // for a whole 16-byte cycle-steal block. Cache hits and external
    // accesses before that keep running, as in a byte-unit block.
    for (size, held) in [(3, true), (0, false)] {
        let mut bus = relaxed();
        start_cycle_steal_block(&mut bus, size, 8);
        assert!(!bus.fast_dmac_holds_bus(Processor::Master));
        bus.for_cpu(Processor::Master)
            .read32(HIGH_WRAM + 0x100)
            .unwrap();
        assert!(!bus.fast_dmac_holds_bus(Processor::Master));
        bus.for_cpu(Processor::Master)
            .write32(crate::onchip::DMAC + 0x30, 1)
            .unwrap();
        assert_eq!(
            bus.fast_dmac_holds_bus(Processor::Master),
            held,
            "size {size}"
        );
        while bus.onchip[0].read32(crate::onchip::DMAC + 12).unwrap() & 2 == 0 {
            assert!(bus.fast_dmac_holds_bus(Processor::Master) == held);
            bus.fast_advance(16).unwrap();
        }
        assert!(!bus.fast_dmac_holds_bus(Processor::Master));
        // The next block needs a new peripheral access to hold the CPU.
        start_cycle_steal_block(&mut bus, size, 8);
        assert!(!bus.fast_dmac_holds_bus(Processor::Master));
    }
}

#[test]
fn exact_scheduler_peripheral_accesses_record_no_relaxed_hold() {
    let mut bus = Bus::default();
    start_cycle_steal_block(&mut bus, 3, 8);
    bus.for_cpu(Processor::Master)
        .write32(crate::onchip::DMAC + 0x30, 1)
        .unwrap();
    bus.set_fast_running(true);
    assert!(!bus.fast_dmac_holds_bus(Processor::Master));
}

/// A relaxed board whose VDP1 erases the displayed buffer in every VBlank,
/// as a retail dialogue (Chaos Seed) does, with the video journal enabled.
fn blank_erasing_board(front_events: bool) -> Bus {
    let mut bus = Bus::default();
    assert!(bus.enable_video_journal(true));
    bus.set_fast_video(true);
    bus.set_fast_running(true);
    bus.fast_front_events = front_events;
    for (offset, value) in [
        // VBE: erase the displayed buffer during VBlank.
        (0, 8),
        // A 320x224 rectangle in 0x8421.
        (6, 0x8421),
        (8, 0),
        (10, 40 << 9 | 223),
    ] {
        bus.vdp1.write16(REGISTERS + offset, value).unwrap();
    }
    bus
}

#[test]
fn relaxed_catch_ups_skip_front_changes_only_while_the_bus_is_quiet() {
    // Nothing observes VDP1's front between device events while no beat
    // runs, so a quiet span may skip the per-dot erase catch-ups. A beat
    // into VDP1 VRAM charges the port mid-span; the board must first catch
    // up at each skipped point, or the erase and drawing timing would move.
    let (mut merged, mut exact) = (blank_erasing_board(false), blank_erasing_board(true));
    let mut seed = 0x1234_5679u32;
    let (mut skipped, mut contended) = (0, 0);
    for step in 0..60_000u32 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        if seed.is_multiple_of(97) {
            let (size, units) = (seed >> 8 & 3, 1 + (seed >> 12) % 64);
            for bus in [&mut merged, &mut exact] {
                if bus.onchip[0].read32(crate::onchip::DMAC + 12).unwrap() & 1 == 0
                    || bus.onchip[0].read32(crate::onchip::DMAC + 12).unwrap() & 2 != 0
                {
                    // VDP1 VRAM, or the drawing framebuffer: the erase's port.
                    let destination = if seed & 0x10000 != 0 {
                        crate::vdp1::FRAMEBUFFER + 0x400
                    } else {
                        VRAM + 0x2000
                    };
                    start_block_to(bus, size, units, destination);
                }
            }
        }
        if merged.fast_device_deadline(true) != merged.fast_device_deadline(false) {
            skipped += 1;
            contended += usize::from(!merged.fast_bus_quiet());
        }
        for bus in [&mut merged, &mut exact] {
            bus.fast_advance(128).unwrap();
        }
        assert!(merged.vdp1 == exact.vdp1, "step {step}");
        assert_eq!(merged.main_clocks, exact.main_clocks, "step {step}");
        assert_eq!(merged.raster.counters(), exact.raster.counters());
        assert_eq!(
            merged.onchip[0].read32(crate::onchip::DMAC + 8),
            exact.onchip[0].read32(crate::onchip::DMAC + 8),
            "step {step}"
        );
    }
    assert!(skipped > 1000 && contended > 100, "{skipped} {contended}");
    assert_eq!(merged.fast_front_replays, 0);
    for bus in [&mut merged, &mut exact] {
        bus.settle_video_front();
        bus.drain_video_journal();
    }
    let front = |bus: &Bus| {
        let domain = bus.video_domain.as_ref().unwrap().borrow();
        domain.renderer.sprites.display_surface()
    };
    assert!(front(&merged) == front(&exact));
    assert!(front(&merged) == merged.vdp1.display_surface());
}

#[test]
fn relaxed_catch_ups_keep_a_deadline_read_before_a_beat_that_starts_vdp1() {
    // A DMA beat that completes just after a catch-up can start VDP1. The
    // per-deadline loop keeps the deadline it read before that beat until
    // the next catch-up; merging must not reread it, or sprite-draw end
    // (and the SCU DMA it starts) would move.
    for scu_start in [false, true] {
        let target = if scu_start { 11 } else { 18 };
        let (mut merged, mut exact) = (blank_erasing_board(false), blank_erasing_board(true));
        for bus in [&mut merged, &mut exact] {
            // END at the command table head.
            bus.write16(VRAM, 0x8000).unwrap();
            // PTMR = 1 as the DMA source word.
            bus.write32(HIGH_WRAM + 0x100, 0x0001_8421).unwrap();
            for i in 0..0x400u32 {
                bus.write32(HIGH_WRAM + 0x1000 + i * 4, 0xA5A5_0000 ^ i)
                    .unwrap();
            }
            // SCU DMA level 0 started by sprite draw end (factor 6).
            for (offset, value) in [
                (0x00, HIGH_WRAM + 0x1000),
                (0x04, 0x05E0_1000),
                (0x08, 0x1000),
                (0x0C, 0x101),
                (0x14, 6),
                (0x10, 0x100),
            ] {
                bus.write32(0x05FE_0000 + offset, value).unwrap();
            }
        }
        let idle = |bus: &Bus| {
            let control = bus.onchip[0].read32(crate::onchip::DMAC + 12).unwrap();
            control & 1 == 0 || control & 2 != 0
        };
        let mut starts = 0;
        for step in 0..20_000u32 {
            let erasing = merged.fast_device_deadline(true) != merged.fast_device_deadline(false);
            let near = (40..=80).contains(&merged.fast_device_deadline(true)) && !erasing;
            if near && idle(&merged) && idle(&exact) && !merged.scu.dma_pending() {
                starts += 1;
                // The PTMR write then completes exactly at a catch-up.
                while merged.fast_device_deadline(true) > target {
                    for bus in [&mut merged, &mut exact] {
                        bus.fast_advance(1).unwrap();
                    }
                }
                for bus in [&mut merged, &mut exact] {
                    if scu_start {
                        // SCU DMA level 1, started immediately, writes PTMR.
                        for (offset, value) in [
                            (0x20, HIGH_WRAM + 0x100),
                            (0x24, REGISTERS + 4),
                            (0x28, 4),
                            (0x2C, 0x101),
                            (0x34, 7),
                            (0x30, 0x101),
                        ] {
                            bus.write32(0x05FE_0000 + offset, value).unwrap();
                        }
                    } else {
                        start_block_to(bus, 1, 1, REGISTERS + 4);
                    }
                }
            }
            for bus in [&mut merged, &mut exact] {
                bus.fast_advance(128).unwrap();
            }
            assert_eq!(merged.main_clocks, exact.main_clocks);
            assert!(merged.vdp1 == exact.vdp1, "scu {scu_start} step {step}");
            for i in 0..0x400u32 {
                assert_eq!(
                    merged.read32(0x05E0_1000 + i * 4),
                    exact.read32(0x05E0_1000 + i * 4),
                    "scu {scu_start} word {i} step {step}"
                );
            }
        }
        assert!(starts > 10, "{starts}");
    }
}

#[test]
fn relaxed_catch_ups_match_the_previous_loop_while_vdp1_draws() {
    // VDP1 draws real commands while erasing the displayed buffer. DMA and
    // the CPU write PTMR, DMA blocks contend for VDP1's ports, sprite-draw
    // end starts SCU DMA, and slices vary. Compare with the previous loop.
    for seed0 in 1..=3u32 {
        let mut skipped = 0;
        let (mut merged, mut exact) = (blank_erasing_board(false), blank_erasing_board(true));
        for bus in [&mut merged, &mut exact] {
            // System clip, local coordinates, a polygon, a polyline, END.
            let mut cmd = |n: u32, words: &[(u32, u16)]| {
                for &(w, v) in words {
                    bus.write16(VRAM + n * 32 + w * 2, v).unwrap();
                }
            };
            cmd(0, &[(0, 0x0009), (10, 319), (11, 223)]);
            cmd(1, &[(0, 0x000A), (6, 0), (7, 0)]);
            cmd(
                2,
                &[
                    (0, 0x0004),
                    (2, 0x00C0),
                    (3, 0x7C1F),
                    (6, 10),
                    (7, 10),
                    (8, 200),
                    (9, 20),
                    (10, 180),
                    (11, 150),
                    (12, 20),
                    (13, 120),
                ],
            );
            cmd(
                3,
                &[
                    (0, 0x0005),
                    (2, 0x00C3),
                    (3, 0x83E0),
                    (6, 0),
                    (7, 0),
                    (8, 100),
                    (9, 60),
                    (10, 120),
                    (11, 200),
                    (12, 5),
                    (13, 90),
                ],
            );
            cmd(4, &[(0, 0x8000)]);
            bus.write32(HIGH_WRAM + 0x100, 0x0001_8421).unwrap();
            for i in 0..0x400u32 {
                bus.write32(HIGH_WRAM + 0x1000 + i * 4, 0xA5A5_0000 ^ i)
                    .unwrap();
            }
            for (offset, value) in [
                (0x00, HIGH_WRAM + 0x1000),
                (0x04, 0x05E0_1000),
                (0x08, 0x200),
                (0x0C, 0x101),
                (0x14, 6),
                (0x10, 0x100),
            ] {
                bus.write32(0x05FE_0000 + offset, value).unwrap();
            }
        }
        let mut seed = seed0.wrapping_mul(0x9E37_79B9) | 1;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let idle = |bus: &Bus| {
            let c = bus.onchip[0].read32(crate::onchip::DMAC + 12).unwrap();
            c & 1 == 0 || c & 2 != 0
        };
        let mut actions = [0u32; 5];
        for step in 0..30_000u32 {
            if merged.fast_device_deadline(true) != merged.fast_device_deadline(false) {
                skipped += 1;
            }
            let r = next();
            let kind = r % 23;
            if kind < 4 && idle(&merged) {
                // Optional alignment to a device deadline.
                if r & 0x100 != 0 {
                    let target = 1 + (r >> 9) % 40;
                    let mut guard = 0;
                    while merged.fast_device_deadline(false) > target && guard < 4000 {
                        for bus in [&mut merged, &mut exact] {
                            bus.fast_advance(1).unwrap();
                        }
                        guard += 1;
                    }
                }
                actions[kind as usize] += 1;
                for bus in [&mut merged, &mut exact] {
                    match kind {
                        0 => start_block_to(bus, 1, 1, REGISTERS + 4),
                        1 => start_block_to(bus, (r >> 20) & 3, 1 + (r >> 22) % 32, VRAM + 0x2000),
                        2 => start_block_to(
                            bus,
                            (r >> 20) & 3,
                            1 + (r >> 22) % 32,
                            crate::vdp1::FRAMEBUFFER + 0x400,
                        ),
                        _ => {
                            if !bus.scu.dma_pending() {
                                for (offset, value) in [
                                    (0x20, HIGH_WRAM + 0x100),
                                    (0x24, REGISTERS + 4),
                                    (0x28, 4),
                                    (0x2C, 0x101),
                                    (0x34, 7),
                                    (0x30, 0x101),
                                ] {
                                    bus.write32(0x05FE_0000 + offset, value).unwrap();
                                }
                            }
                        }
                    }
                }
            } else if kind == 4 {
                actions[4] += 1;
                for bus in [&mut merged, &mut exact] {
                    bus.vdp1.write16(REGISTERS + 4, 1).unwrap();
                }
            }
            let slice = 1 + next() % 300;
            for bus in [&mut merged, &mut exact] {
                bus.fast_advance(slice).unwrap();
            }
            assert_eq!(
                merged.main_clocks, exact.main_clocks,
                "seed {seed0} step {step}"
            );
            assert!(merged.vdp1 == exact.vdp1, "vdp1 seed {seed0} step {step}");
            assert_eq!(
                merged.scu.dma_pending(),
                exact.scu.dma_pending(),
                "seed {seed0} step {step}"
            );
            assert_eq!(
                merged.read32(0x05FE_00A4),
                exact.read32(0x05FE_00A4),
                "ist seed {seed0} step {step}"
            );
            for a in [8u32, 12, 0x30] {
                assert_eq!(
                    merged.onchip[0].read32(crate::onchip::DMAC + a),
                    exact.onchip[0].read32(crate::onchip::DMAC + a),
                    "dmac seed {seed0} step {step}"
                );
            }
            if step % 64 == 0 {
                for i in 0..0x80u32 {
                    assert_eq!(
                        merged.read32(0x05E0_1000 + i * 4),
                        exact.read32(0x05E0_1000 + i * 4)
                    );
                }
            }
        }
        for bus in [&mut merged, &mut exact] {
            bus.settle_video_front();
            bus.drain_video_journal();
        }
        let front = |bus: &Bus| {
            let domain = bus.video_domain.as_ref().unwrap().borrow();
            domain.renderer.sprites.display_surface()
        };
        assert!(front(&merged) == front(&exact));
        assert!(front(&merged) == merged.vdp1.display_surface());
        assert!(actions.iter().all(|&n| n > 50), "seed {seed0} {actions:?}");
        assert!(skipped > 1000, "seed {seed0} {skipped}");
        assert_eq!(merged.fast_front_replays, 0);
    }
}

#[test]
fn relaxed_dmac_beats_to_sound_ram_leave_remote_sound_with_its_owner() {
    // Relaxed beats to sound DRAM complete at their bus timing, as directly
    // issued CPU writes do, so a remote owner keeps Sound: the BIOS startup
    // logo streams SCU DSP output into sound RAM during its whole animation.
    let mut bus = relaxed();
    bus.set_sound_enabled(true).unwrap();
    bus.remote_sound.enabled = true;
    bus.remote_sound.quiet = 1;
    for i in 0..4 {
        bus.write32(HIGH_WRAM + 0x100 + i * 4, 0xA5A5_0000 + i)
            .unwrap();
    }
    while !bus.remote_sound.remote {
        bus.fast_advance(crate::sound::remote::SLICE as u32)
            .unwrap();
        bus.admit_remote_sound();
    }
    let destination = crate::sound::SOUND_RAM + 0x1000;
    start_block_to(&mut bus, 2, 4, destination);
    let start = bus.main_clocks;
    while bus.onchip[0].read32(crate::onchip::DMAC + 12).unwrap() & 2 == 0 {
        bus.fast_advance(crate::sound::remote::SLICE as u32)
            .unwrap();
        assert!(bus.main_clocks - start < 10_000);
    }
    assert!(bus.remote_sound.remote);
    assert_eq!(bus.remote_sound.stats.replays, 0);
    // Main recomputes the interval from its records: the beats were recorded.
    bus.settle_remote_sound();
    for i in 0..4 {
        assert_eq!(bus.read32(destination + i * 4), Ok(0xA5A5_0000 + i));
    }
}

#[test]
fn a_sound_dram_request_posted_before_relaxed_playback_does_not_outlive_it() {
    // An exact beat to sound DRAM posts its request to Sound's memory
    // interface; relaxed playback completes the beat at bus timing instead.
    // The exact scheduler must later start from an idle port.
    let mut bus = Bus::default();
    bus.set_sound_enabled(true).unwrap();
    for i in 0..8 {
        bus.write32(HIGH_WRAM + 0x100 + i * 4, 0x5A5A_0000 + i)
            .unwrap();
    }
    start_block_to(&mut bus, 2, 4, crate::sound::SOUND_RAM + 0x1000);
    while bus.sound_ram_request().is_none() {
        bus.advance_clocks(1).unwrap();
    }
    bus.set_fast_running(true);
    while bus.onchip[0].read32(crate::onchip::DMAC + 12).unwrap() & 2 == 0 {
        bus.fast_advance(1).unwrap();
    }
    assert!(bus.sound.main_port_idle());
    bus.onchip[0].write32(crate::onchip::DMAC + 12, 0).unwrap();
    start_block_to(&mut bus, 2, 4, crate::sound::SOUND_RAM + 0x2000);
    while bus.sound_ram_request().is_none() {
        bus.fast_advance(1).unwrap();
    }
    bus.set_fast_running(false);
    while bus.onchip[0].read32(crate::onchip::DMAC + 12).unwrap() & 2 == 0 {
        bus.advance_clocks(1).unwrap();
    }
    // The last beat completes in Sound's DRAM after the transfer end flag.
    bus.advance_clocks(256).unwrap();
    for i in 0..4 {
        assert_eq!(
            bus.read32(crate::sound::SOUND_RAM + 0x1000 + i * 4),
            Ok(0x5A5A_0000 + i)
        );
        assert_eq!(
            bus.read32(crate::sound::SOUND_RAM + 0x2000 + i * 4),
            Ok(0x5A5A_0000 + i)
        );
    }
}
