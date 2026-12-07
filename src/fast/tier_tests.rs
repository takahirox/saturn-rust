//! The direct tier must retire exactly what the ordinary unscheduled step
//! would: same CPU states, memory, cache use, video and audio, every field.
use crate::{
    Boot, Machine,
    bus::{Memory, Processor},
    media::Media,
};

fn hardware_lab() -> Media {
    Media::cue(
        include_str!("../../web/hardware-lab.cue"),
        &[
            (
                "hardware-lab.iso",
                include_bytes!("../../web/hardware-lab.iso"),
            ),
            (
                "hardware-lab-audio.bin",
                include_bytes!("../../web/hardware-lab-audio.bin"),
            ),
        ],
    )
    .unwrap()
}

fn work_ram(m: &Machine) -> Vec<u8> {
    let mut bytes = vec![0; 2 * crate::bus::WRAM_SIZE];
    for (i, base) in [crate::bus::LOW_WRAM, crate::bus::HIGH_WRAM]
        .into_iter()
        .enumerate()
    {
        for (j, chunk) in bytes[i * crate::bus::WRAM_SIZE..][..crate::bus::WRAM_SIZE]
            .chunks_mut(4)
            .enumerate()
        {
            let word = m.bus().read32(base + j as u32 * 4).unwrap();
            chunk.copy_from_slice(&word.to_be_bytes());
        }
    }
    bytes
}

/// Run both machines field by field and require identical observable state.
fn compare(
    mut direct: Machine,
    mut stepped: Machine,
    fields: usize,
    buttons: &[(usize, u16)],
    cache: bool,
) -> u64 {
    stepped.fast.step_only = true;
    let mut cached = false;
    for field in 0..fields {
        for &(at, mask) in buttons {
            if at == field {
                direct.set_buttons(mask);
                stepped.set_buttons(mask);
            }
        }
        for m in [&mut direct, &mut stepped] {
            m.advance_frame().unwrap();
        }
        cached |= direct.bus.cache_control(crate::bus::Processor::Master) & 1 != 0;
        // Whole CPUs, including pipeline, multiplier and fetch bookkeeping.
        assert!(direct.cpu == stepped.cpu, "master, field {field}");
        assert!(direct.slave == stepped.slave, "slave, field {field}");
        assert_eq!(direct.clocks(), stepped.clocks(), "field {field}");
        assert_eq!(
            direct.drain_audio(8192),
            stepped.drain_audio(8192),
            "field {field}"
        );
        if field % 16 == 15 || field + 1 == fields {
            assert!(
                work_ram(&direct) == work_ram(&stepped),
                "work RAM, field {field}"
            );
            assert_eq!(
                direct.framebuffer().unwrap(),
                stepped.framebuffer().unwrap()
            );
        }
    }
    assert_eq!(cached, cache, "the guest's cache use changed");
    assert_eq!(stepped.fast.direct, 0);
    direct.fast.direct
}

fn enable_caches(m: &mut Machine) {
    for processor in [Processor::Master, Processor::Slave] {
        m.bus
            .for_cpu(processor)
            .write8(crate::cache::CCR, 1)
            .unwrap();
    }
}

#[test]
fn direct_tier_matches_the_ordinary_step_on_the_mixed_hardware_guest() {
    let machine = |cache| {
        let mut m = Machine::new();
        m.set_fast_mode(true);
        m.reset_media(hardware_lab()).unwrap();
        if cache {
            // Exercise cache-hit fetches and operands as well.
            enable_caches(&mut m);
        }
        m
    };
    for cache in [false, true] {
        assert!(compare(machine(cache), machine(cache), 400, &[], cache) > 100_000);
    }
}

#[test]
fn direct_tier_matches_the_ordinary_step_in_the_original_disc_game() {
    let iso = include_bytes!("../../web/star-collector.iso");
    let machine = || {
        let mut m = Machine::new();
        m.set_fast_mode(true);
        m.reset(Boot::HleDisc(iso)).unwrap();
        m
    };
    let buttons = [(60, 8), (90, 0), (100, 8), (220, 0)];
    assert!(compare(machine(), machine(), 260, &buttons, false) > 100_000);
}

#[test]
fn direct_tier_retries_a_deferred_nmi_after_each_instruction() {
    // BRA, then ADD #1,R0 in its delay slot and after it. An NMI pending in
    // the slot is accepted right after the slot, as in the ordinary loop.
    let run = |step_only: bool| {
        let mut m = Machine::new();
        m.set_fast_mode(true);
        let code = crate::bus::HIGH_WRAM + 0x100;
        let handler = crate::bus::HIGH_WRAM + 0x4000;
        let mut rom = vec![0; crate::bus::BIOS_SIZE];
        rom[0..4].copy_from_slice(&code.to_be_bytes());
        rom[4..8].copy_from_slice(&(crate::bus::HIGH_WRAM + 0x10000).to_be_bytes());
        rom[44..48].copy_from_slice(&handler.to_be_bytes());
        m.bus.load_bios(&rom).unwrap();
        m.bus.write16(code, 0xA000).unwrap();
        for i in 1..1000 {
            m.bus.write16(code + 2 * i, 0x7001).unwrap();
        }
        m.bus.write16(handler, 0xAFFE).unwrap();
        m.bus.write16(handler + 2, 0x0009).unwrap();
        m.cpu = crate::cpu::Cpu::power_on(&m.bus.for_cpu(Processor::Master)).unwrap();
        m.cpu_reset_vectors = [None, None];
        m.cpu.step(&mut m.bus.for_cpu(Processor::Master)).unwrap();
        assert_eq!(m.cpu_state().pc, code + 2);
        m.nmi_pending = true;
        m.fast.step_only = step_only;
        m.bus.set_fast_running(true);
        m.fast.time = [0; 2];
        m.fast_run_cpu(Processor::Master, 300).unwrap();
        assert_eq!((m.cpu_state().r[0], m.cpu_state().exceptions), (1, 1));
        m.cpu
    };
    assert!(run(false) == run(true));
}
