//! Source-authored board vectors. ST-058-R2 §3.3 fig.3.2/table3.3;
//! SH7604 H §§7.3/9.3 and SCU ST-097 §2.1 supply bus completion costs.
use super::*;

fn board() -> Bus {
    let mut b = Bus::default();
    b.set_slave_enabled(true);
    for p in [Processor::Master, Processor::Slave] {
        // Ordinary 32-bit CS3, zero software/idle waits. CS2 stays
        // 16-bit with its reset six Tw states: a VRAM beat takes eight.
        b.onchip[p as usize]
            .write32(0xFFFFFFE8, 0xA55A0030)
            .unwrap();
        b.onchip[p as usize]
            .write32(0xFFFFFFEC, 0xA55A0000)
            .unwrap();
    }
    for (at, value) in [
        (0, 0x8000),
        (0x10, 0x4EEE),
        (0x12, 0xEEEE),
        (0x20, 0x101),
        (0x28, 2),
        (0x78, 1),
        (0xF8, 1),
    ] {
        b.write16(VDP2 + at, value).unwrap();
    }
    b.write16(crate::vdp2::CRAM + 2, 0x801F).unwrap();
    b.write16(crate::vdp2::CRAM + 4, 0x83E0).unwrap();
    for at in (0..160).step_by(2) {
        b.write16(VRAM + at, 0x1111).unwrap();
    }
    b.write32(HIGH_WRAM + 0x100, 0x22221111).unwrap();
    b
}
fn advance(b: &mut Bus, mut clocks: u32, chunk: u32) {
    while clocks != 0 {
        let n = clocks.min(chunk);
        b.advance_clocks(n).unwrap();
        clocks -= n;
    }
}
fn retained(b: &Bus, address: usize) -> u16 {
    b.vdp2
        .display_fetch
        .trace
        .borrow()
        .iter()
        .find(|r| r.path == 1 && r.layer == 0 && r.address == address)
        .unwrap()
        .words[0]
}

#[test]
fn repeated_tile_addresses_refetch_after_cpu_publication_before_the_next_packet() {
    // ST-058-R2 §3.3 tables3.2–3.4: legal NBG0/16-color T0 name
    // and T0 character accesses in separate banks. The explicit two-cycle
    // lead primes line1 at1644 and its next packet at1676. A CPU write
    // beginning at1650 publishes at1658, between those acquisitions.
    for p in [Processor::Master, Processor::Slave] {
        for chunk in [1, 3, 17, 10000] {
            let mut b = board();
            for (at, value) in [
                (0xE, 0x300),
                (0x10, 0x0EEE),
                (0x28, 0),
                (0x30, 0x8008),
                (0x18, 0x4EEE),
                (0x1A, 0xEEEE),
            ] {
                b.write16(VDP2 + at, value).unwrap();
            }
            for at in (0..160).step_by(2) {
                b.write16(VRAM + at, 0).unwrap();
            }
            b.write32(VRAM + 0x40000, 0x11111111).unwrap();
            advance(&mut b, 1650, chunk);
            assert_eq!(retained(&b, 0x40000), 0x1111);
            assert_eq!(
                b.replay_cpu(p).write16(0x25E40000, 0x2222),
                Err(BusError::Pending)
            );
            b.grant_bus_transaction();
            advance(&mut b, 7, chunk);
            assert_eq!(b.read16(VRAM + 0x40000), Ok(0x1111));
            advance(&mut b, 1, chunk);
            assert_eq!(b.read16(VRAM + 0x40000), Ok(0x2222));
            assert!(b.take_cpu_transaction_completion(p));
            assert_eq!(b.replay_cpu(p).write16(0x25E40000, 0x2222), Ok(()));
            b.finish_cpu_transaction(p);
            advance(&mut b, 18, chunk);
            let chars: Vec<_> = b
                .vdp2
                .display_fetch
                .trace
                .borrow()
                .iter()
                .filter(|r| r.path == 1)
                .map(|r| (r.phase, r.address, r.words))
                .collect();
            assert_eq!(
                chars,
                [(0, 0x40000, [0x1111; 2]), (32, 0x40000, [0x2222, 0x1111]),]
            );
            advance(&mut b, 1708 + 1280 - 1676, chunk);
            for x in 0..16 {
                let at = (320 + x) * 4;
                assert_eq!(
                    &b.vdp2.scanning[at..at + 4],
                    if (8..12).contains(&x) {
                        [0, 255, 0, 255]
                    } else {
                        [255, 0, 0, 255]
                    },
                    "processor={p:?}, chunk={chunk}, x={x}"
                );
            }
        }
    }
}

#[test]
fn cpu_writes_publish_before_at_or_after_a_display_access_on_both_processors() {
    // The unprimed reset line reads x8..15 (VRAM+4) at T0=32.
    // Eight-state physical writes beginning at22/24/25 finish30/32/33.
    // Display samples before a simultaneous bus completion.
    for p in [Processor::Master, Processor::Slave] {
        for (start, end, expected) in [(22, 30, 0x2222), (24, 32, 0x1111), (25, 33, 0x1111)] {
            for chunk in [1, 3, 17, 10000] {
                let mut b = board();
                advance(&mut b, start, chunk);
                assert_eq!(
                    b.replay_cpu(p).write16(0x25E00004, 0x2222),
                    Err(BusError::Pending)
                );
                b.grant_bus_transaction();
                assert_eq!(
                    b.transactions
                        .active
                        .as_ref()
                        .unwrap()
                        .clocks_left(b.main_clocks),
                    8
                );
                advance(&mut b, 7, chunk);
                assert_eq!(b.read16(VRAM + 4), Ok(0x1111));
                advance(&mut b, 1, chunk);
                assert_eq!(b.read16(VRAM + 4), Ok(0x2222));
                assert!(b.take_cpu_transaction_completion(p));
                assert_eq!(b.replay_cpu(p).write16(0x25E00004, 0x2222), Ok(()));
                b.finish_cpu_transaction(p);
                advance(&mut b, 40 - end, chunk);
                assert_eq!(retained(&b, 4), expected);
            }
        }
    }
}

#[test]
fn onchip_dmac_writes_obey_the_same_acquisition_boundary_and_irq_order() {
    for p in [Processor::Master, Processor::Slave] {
        for (start, end, expected) in [(19, 30, 0x2222), (21, 32, 0x1111), (22, 33, 0x1111)] {
            for chunk in [1, 3, 17, 10000] {
                let mut b = board();
                advance(&mut b, start, chunk);
                // Word auto-request: zero-wait CS3 source takes two clocks;
                // the physical CS2 destination takes eight after one buffer-accept
                // state. No host result
                // writes occur after arming either DMA controller.
                for (at, value) in [
                    (0, HIGH_WRAM + 0x100),
                    (4, VRAM + 4),
                    (8, 1),
                    (12, 0x5605),
                    (0x20, 0x44),
                    (0x30, 1),
                ] {
                    b.onchip[p as usize]
                        .write32(0xFFFFFF80 + at, value)
                        .unwrap();
                }
                b.onchip[p as usize]
                    .write16(crate::onchip::IPRA, 0x600)
                    .unwrap();
                advance(&mut b, 3, chunk);
                // SH7604 §7.11.2 reports TE/IRQ at buffer acceptance,
                // preceding publication of the accepted physical write.
                assert_eq!(b.onchip[p as usize].interrupt(), Some((6, 0x44)));
                advance(&mut b, 7, chunk);
                assert_eq!(b.read16(VRAM + 4), Ok(0x1111));
                advance(&mut b, 1, chunk);
                assert_eq!(b.read16(VRAM + 4), Ok(0x2222));
                assert_eq!(b.onchip[p as usize].read32(0xFFFFFF88), Ok(0));
                assert_eq!(b.onchip[p as usize].interrupt(), Some((6, 0x44)));
                advance(&mut b, 40 - end, chunk);
                assert_eq!(retained(&b, 4), expected);
            }
        }
    }
}

#[test]
fn each_scu_channel_samples_and_completes_against_the_same_display_edges() {
    // Setup2 + zero-wait CS3 read2 + one SCU-driven B-bus clock per write
    // halfword. The display samples VRAM+4 at clock 32. A halfword granted
    // inside the T0 display access waits for the next CPU slot at 37, so
    // the second (start27) or first (start28) halfword completes there.
    for channel in 0..3 {
        for (start, end, finish, expected) in [
            (26, 31, 32, 0x2222),
            (27, 32, 37, 0x1111),
            (28, 37, 38, 0x1111),
        ] {
            for chunk in [1, 3, 17, 10000] {
                let mut b = board();
                advance(&mut b, start, chunk);
                let base = SCU + channel * 0x20;
                for (at, value) in [
                    (0, HIGH_WRAM + 0x100),
                    (4, VRAM + 4),
                    (8, 4),
                    (12, 0x102),
                    (20, 7),
                    (16, 0x101),
                ] {
                    b.write32(base + at, value).unwrap();
                }
                advance(&mut b, end - start - 1, chunk);
                assert_eq!(b.read16(VRAM + 4), Ok(0x1111));
                advance(&mut b, 1, chunk);
                assert_eq!(b.read16(VRAM + 4), Ok(0x2222));
                if finish > end + 1 {
                    advance(&mut b, finish - end - 1, chunk);
                }
                assert_eq!(b.read32(SCU + 0xA4), Ok(0));
                advance(&mut b, 1, chunk);
                assert_eq!(b.read32(SCU + 0xA4), Ok(1 << (11 - channel)));
                assert_eq!(retained(&b, 4), expected, "channel={channel}, end={end}");
            }
        }
    }
}

#[test]
fn acquisition_and_completed_pixels_are_independent_of_chunks_and_debugger_reads() {
    let mut reference = None;
    for chunk in [1, 3, 17, 10000] {
        for inspect in [false, true] {
            let mut b = board();
            // Prime line1 during line0's final two blanking cycles.
            advance(&mut b, 1708, chunk);
            advance(&mut b, 77, chunk);
            if inspect {
                for _ in 0..3 {
                    let _ = b.vdp2.framebuffer().unwrap();
                }
            }
            advance(&mut b, 1280 - 77, chunk);
            let trace = b.vdp2.display_fetch.trace.borrow().clone();
            let pixels = b.vdp2.scanning.clone();
            let result = (trace, pixels);
            if let Some(expected) = &reference {
                assert_eq!(&result, expected);
            } else {
                reference = Some(result);
            }
            b.reset_volatile();
            advance(&mut b, 1800, chunk);
            assert!(b.vdp2.display_fetch.trace.borrow().is_empty());
        }
    }
}

#[test]
fn a_busy_display_bank_does_not_stall_the_other_cpu_port() {
    let mut b = board();
    b.write16(VDP2 + 0x28, 0x42).unwrap();
    b.write32(VDP2 + 0x10, 0x44444444).unwrap();
    b.write32(VDP2 + 0x18, 0xFFFFFFFF).unwrap();
    assert_eq!(b.vdp2.cpu_access_slots(VRAM), 0);
    assert_eq!(b.vdp2.cpu_access_slots(VRAM + 0x40000), 255);
    assert_eq!(
        b.replay_cpu(Processor::Slave).write16(0x25E40000, 0x1234),
        Err(BusError::Pending)
    );
    advance(&mut b, 7, 3);
    assert_eq!(b.read16(VRAM + 0x40000), Ok(0));
    advance(&mut b, 1, 3);
    assert_eq!(b.read16(VRAM + 0x40000), Ok(0x1234));
    assert!(
        b.vdp2
            .display_fetch
            .trace
            .borrow()
            .iter()
            .any(|r| r.path == 1 && r.address == 8)
    );
}

fn rotation_board() -> Bus {
    let mut b = board();
    for (at, value) in [
        (0x20, 0x10),
        (0xE, 3),
        (0x2A, 0x0200),
        (0x3E, 1),
        (0xFC, 2),
        (0xBC, 3),
        (0xBE, 0x8000),
    ] {
        b.write16(VDP2 + at, value).unwrap();
    }
    for (off, value) in [
        (0x1C, 0x10000),
        (0x2C, 0x10000),
        (0x4C, 0x10000),
        (0x50, 0x10000),
    ] {
        b.write32(VRAM + 0x70000 + off, value).unwrap();
    }
    b.write32(VRAM + 0x20000, 0x11111111).unwrap();
    b
}
fn rotation_word(b: &Bus, phase: u32) -> u16 {
    b.vdp2
        .display_fetch
        .trace
        .borrow()
        .iter()
        .find(|r| r.layer == 4 && r.path == 1 && r.phase == phase)
        .unwrap()
        .words[0]
}

#[test]
fn rotation_cpu_publication_before_equal_after_first_dot_and_blanking_release() {
    // Line1 begins at1708. Physical stores granted during blank take8;
    // a simultaneous display read precedes publication. A dedicated image
    // bank cannot grant a NEW CPU beat during display, but an active beat
    // retains its grant. Every dot reacquires the repeated address.
    for p in [Processor::Master, Processor::Slave] {
        for (start, old) in [(1698, false), (1700, true), (1701, true)] {
            for chunk in [1, 3, 17, 10000] {
                let mut b = rotation_board();
                advance(&mut b, start, chunk);
                assert_eq!(
                    b.replay_cpu(p).write16(0x25E20000, 0x2222),
                    Err(BusError::Pending)
                );
                b.grant_bus_transaction();
                advance(&mut b, 7, chunk);
                assert_eq!(b.read16(VRAM + 0x20000), Ok(0x1111));
                advance(&mut b, 1, chunk);
                assert_eq!(b.read16(VRAM + 0x20000), Ok(0x2222));
                assert!(b.take_cpu_transaction_completion(p));
                assert_eq!(b.replay_cpu(p).write16(0x25E20000, 0x2222), Ok(()));
                b.finish_cpu_transaction(p);
                advance(&mut b, 1716 - start - 8, chunk);
                assert_eq!(rotation_word(&b, 0), if old { 0x1111 } else { 0x2222 });
                assert_eq!(rotation_word(&b, 4), 0x2222);
                // New requests wait for HBlank; unrelated B remains eligible.
                assert_eq!(b.vdp2.cpu_access_slots(VRAM), 0);
                assert_eq!(b.vdp2.cpu_access_slots(VRAM + 0x40000), 255);
                assert_eq!(
                    b.replay_cpu(p).write16(0x25E20000, 0x3333),
                    Err(BusError::Pending)
                );
                advance(&mut b, 2988 - 1716, chunk);
                assert_eq!(b.read16(VRAM + 0x20000), Ok(0x2222));
                advance(&mut b, 8, chunk);
                assert_eq!(b.read16(VRAM + 0x20000), Ok(0x3333));
                let at = 320 * 4;
                assert_eq!(
                    &b.vdp2.scanning[at..at + 4],
                    if old {
                        &[255, 0, 0, 255]
                    } else {
                        &[0, 255, 0, 255]
                    }
                );
            }
        }
    }
}

#[test]
fn rotation_dmac_acceptance_irq_and_scu_final_write_follow_image_deadlines() {
    for p in [Processor::Master, Processor::Slave] {
        for (start, old) in [(1695, false), (1697, true), (1698, true)] {
            for chunk in [1, 3, 17, 10000] {
                let mut b = rotation_board();
                advance(&mut b, start, chunk);
                for (at, value) in [
                    (0xFFFFFF80, HIGH_WRAM + 0x100),
                    (0xFFFFFF84, 0x25E20000),
                    (0xFFFFFF88, 1),
                    (0xFFFFFF8C, 0x5605),
                    (0xFFFFFFA0, 0x44),
                    (0xFFFFFFB0, 1),
                ] {
                    b.onchip[p as usize].write32(at, value).unwrap();
                }
                b.onchip[p as usize]
                    .write16(crate::onchip::IPRA, 0x600)
                    .unwrap();
                advance(&mut b, 3, chunk);
                assert_eq!(b.onchip[p as usize].interrupt(), Some((6, 0x44)));
                assert_eq!(b.read16(VRAM + 0x20000), Ok(0x1111));
                advance(&mut b, 8, chunk);
                assert_eq!(b.read16(VRAM + 0x20000), Ok(0x2222));
                advance(&mut b, 1716 - start - 11, chunk);
                assert_eq!(rotation_word(&b, 0), if old { 0x1111 } else { 0x2222 });
                assert_eq!(rotation_word(&b, 4), 0x2222);
            }
        }
    }
    // SCU writes take one B-bus clock per halfword. A halfword granted
    // before line start publishes at once; one granted at or after line
    // start waits for blank (2989) before its publication and the IRQ.
    for channel in 0..3 {
        for (start, first, finish, w0, w4) in [
            (1702, 1707, 1708, 0x2222, 0x2222),
            (1703, 1708, 2989, 0x1111, 0x2222),
            (1704, 2989, 2990, 0x1111, 0x1111),
        ] {
            for chunk in [1, 3, 17, 10000] {
                let mut b = rotation_board();
                advance(&mut b, start, chunk);
                let base = SCU + channel * 0x20;
                for (at, value) in [
                    (0, HIGH_WRAM + 0x100),
                    (4, VRAM + 0x20000),
                    (8, 4),
                    (12, 0x102),
                    (20, 7),
                    (16, 0x101),
                ] {
                    b.write32(base + at, value).unwrap();
                }
                let irq = |b: &Bus| b.read32(SCU + 0xA4).map(|v| v & (1 << (11 - channel)));
                advance(&mut b, first - 1 - start, chunk);
                assert_eq!(b.read16(VRAM + 0x20000), Ok(0x1111));
                advance(&mut b, 1, chunk);
                assert_eq!(b.read16(VRAM + 0x20000), Ok(0x2222));
                if finish > first + 1 {
                    advance(&mut b, finish - 1 - first, chunk);
                }
                assert_eq!(irq(&b), Ok(0));
                advance(&mut b, 1, chunk);
                assert_eq!(irq(&b), Ok(1 << (11 - channel)));
                if finish < 1716 {
                    advance(&mut b, 1716 - finish, chunk);
                }
                assert_eq!(rotation_word(&b, 0), w0);
                assert_eq!(rotation_word(&b, 4), w4);
            }
        }
    }
}

#[test]
fn rotation_chunks_previews_independent_bank_and_reset_have_identical_retained_streams() {
    let mut reference = None;
    for chunk in [1, 3, 17, 10000] {
        for inspect in [false, true] {
            let mut b = rotation_board();
            advance(&mut b, 1801, chunk);
            if inspect {
                for _ in 0..2 {
                    b.vdp2.framebuffer().unwrap();
                }
            }
            assert_eq!(
                b.replay_cpu(Processor::Slave).write16(0x25E40000, 0x1234),
                Err(BusError::Pending)
            );
            advance(&mut b, 8, chunk);
            assert_eq!(b.read16(VRAM + 0x40000), Ok(0x1234));
            advance(&mut b, 2988 - 1809, chunk);
            let actual = (
                b.vdp2.display_fetch.trace.borrow().clone(),
                b.vdp2.scanning.clone(),
            );
            if let Some(expected) = &reference {
                assert_eq!(&actual, expected);
            } else {
                reference = Some(actual);
            }
            // Reset cancels a queued/active write and all retained image operands.
            assert_eq!(
                b.replay_cpu(Processor::Master).write16(0x25E20000, 0x3333),
                Err(BusError::Pending)
            );
            b.grant_bus_transaction();
            b.reset_volatile();
            advance(&mut b, 1800, chunk);
            assert_eq!(b.read16(VRAM + 0x20000), Ok(0));
            assert!(b.vdp2.display_fetch.trace.borrow().is_empty());
        }
    }
}

#[test]
fn high_resolution_rotation_pairs_reacquire_at_two_clock_edges_and_reset_cancels() {
    for p in [Processor::Master, Processor::Slave] {
        for (start, old) in [(1698, false), (1700, true), (1701, true)] {
            let mut reference = None;
            for chunk in [1, 3, 17, 10000] {
                for inspect in [false, true] {
                    let mut b = rotation_board();
                    b.write16(VDP2, 0x8002).unwrap();
                    advance(&mut b, start, chunk);
                    assert_eq!(
                        b.replay_cpu(p).write16(0x25E20000, 0x2222),
                        Err(BusError::Pending)
                    );
                    b.grant_bus_transaction();
                    advance(&mut b, 8, chunk);
                    assert!(b.take_cpu_transaction_completion(p));
                    assert_eq!(b.replay_cpu(p).write16(0x25E20000, 0x2222), Ok(()));
                    b.finish_cpu_transaction(p);
                    if inspect {
                        let before = b.vdp2.display_fetch.trace.borrow().clone();
                        b.vdp2.framebuffer().unwrap();
                        b.vdp2.framebuffer().unwrap();
                        assert_eq!(*b.vdp2.display_fetch.trace.borrow(), before);
                    }
                    advance(&mut b, 2988 - start - 8, chunk);
                    assert_eq!(rotation_word(&b, 0), if old { 0x1111 } else { 0x2222 });
                    assert_eq!(rotation_word(&b, 2), 0x2222);
                    // Both dots share picture X=0, but have separate transfers.
                    let at = 640 * 4;
                    assert_eq!(
                        &b.vdp2.scanning[at..at + 8],
                        if old {
                            &[255, 0, 0, 255, 0, 255, 0, 255]
                        } else {
                            &[0, 255, 0, 255, 0, 255, 0, 255]
                        }
                    );
                    let actual = (
                        b.vdp2.display_fetch.trace.borrow().clone(),
                        b.vdp2.scanning.clone(),
                    );
                    if let Some(expected) = &reference {
                        assert_eq!(&actual, expected);
                    } else {
                        reference = Some(actual);
                    }
                    // Reset before granting the queued bank write.
                    assert_eq!(
                        b.replay_cpu(p).write16(0x25E20000, 0x3333),
                        Err(BusError::Pending)
                    );
                    b.reset_volatile();
                    advance(&mut b, 1800, chunk);
                    assert_eq!(b.read16(VRAM + 0x20000), Ok(0));
                    assert!(b.vdp2.display_fetch.trace.borrow().is_empty());
                }
            }
        }
    }
}
