//! Independent ST-169 §§2.4/2.5 and tables 3.18/3.19 packet and timing vectors.
use super::*;
fn input(s: &mut Smpc, bytes: &[u8]) {
    for (i, b) in bytes.iter().enumerate() {
        s.write(SMPC + 1 + i as u32 * 2, *b).unwrap();
    }
}
fn issue(s: &mut Smpc, command: u8) {
    s.write(SMPC + 0x63, 1).unwrap();
    s.write(SMPC + 0x1F, command).unwrap();
}

#[test]
fn restore_rejects_binary_month_that_aliases_a_valid_packet() {
    crate::state::assert_rejected_progress(
        |bus| bus.smpc.battery.memory = [1, 2, 3, 4],
        |bus| {
            let battery = &mut bus.smpc.battery;
            let packet = battery.packet();
            battery.month = 33; // Weekday 6 already sets bit 5.
            assert_eq!(battery.packet(), packet);
            battery.memory = [0; 4];
        },
    );
}

#[test]
fn status_overlap_retains_one_control_and_executes_it_after_status_publication() {
    for (control, clocks) in [(0x19, 807), (0x1a, 807), (6, 807), (9, 1075)] {
        for pen in [0, 8] {
            let mut s = Smpc::default();
            input(&mut s, &[1, pen, 0xf0]);
            issue(&mut s, 0x10);
            s.advance_clocks(907);
            let status_deadline = s.pending;
            s.write(SMPC + 0x1f, control).unwrap();
            assert_eq!(s.pending, status_deadline);
            assert_eq!(s.command_state().deferred_control, Some(control));
            assert_eq!(s.read(SMPC + 0x5f), Ok(0x10));
            assert!(
                matches!(s.write(SMPC + 0x1f, 7), Err(BusError::Smpc(f)) if f.reason == Rejection::Busy)
            );
            assert!(s.write(SMPC + 3, 0).is_err());
            assert_eq!(s.advance_clocks(7692), None);
            assert_eq!(s.advance_clocks(1), Some(0x10));
            assert!(s.take_irq());
            assert_eq!(s.read(SMPC + 0x21), Ok(0x40));
            assert_eq!(s.read(SMPC + 0x5f), Ok(control));
            assert_eq!(s.pending, Some((control, clocks)));
            assert!(s.sf && s.busy());
            assert!(!s.await_continue && !s.await_vblank && !s.peripheral_phase);
            assert_eq!(s.advance_clocks(clocks - 1), None);
            assert_eq!(s.advance_clocks(1), Some(control));
            assert!(!s.sf && !s.busy() && !s.take_irq());
            match control {
                0x19 => assert!(!s.reset_disabled),
                0x1a => assert!(s.reset_disabled),
                6 => assert!(s.sound_enabled),
                9 => assert!(!s.cd_enabled),
                _ => unreachable!(),
            }
            s.vblank_out();
            s.advance_clocks(100000);
            assert!(!s.take_irq());
        }
    }
}

#[test]
fn queued_status_control_is_canceled_by_reset_and_does_not_relax_other_overlap() {
    let mut s = Smpc::default();
    input(&mut s, &[1, 8, 0xf0]);
    issue(&mut s, 0x10);
    for value in [0x10, 0x16, 0x17, 0xff] {
        assert!(s.write(SMPC + 0x1f, value).is_err());
        assert_eq!(s.deferred_control, None);
    }
    s.write(SMPC + 0x1f, 0x19).unwrap();
    s.reset_volatile();
    assert_eq!(s.deferred_control, None);
    s.advance_clocks(100000);
    assert!(s.reset_disabled && !s.busy() && !s.take_irq());
    input(&mut s, &[1, 8, 0xf0]);
    s.write(SMPC + 0x1f, 0x10).unwrap(); // Idle SF=0 acceptance keeps SF clear.
    s.write(SMPC + 0x1f, 0x19).unwrap();
    assert_eq!(s.deferred_control, Some(0x19));
    assert!(!s.sf);
    assert_eq!(s.advance_clocks(Smpc::STATUS_CLOCKS), Some(0x10));
    assert!(s.sf);
    assert_eq!(s.pending, Some((0x19, Smpc::CPU_COMMAND_CLOCKS)));
}
fn output(s: &Smpc, count: usize) -> Vec<u8> {
    (0..count)
        .map(|i| s.read(SMPC + 0x21 + i as u32 * 2).unwrap())
        .collect()
}

#[test]
fn quiet_clocks_keep_controller_reset_and_battery_boundaries() {
    let mut reference = Smpc::default();
    let mut optimized = Smpc::default();
    optimized.set_quiet_interval_enabled(true);
    for smpc in [&mut reference, &mut optimized] {
        smpc.battery.phase = REFERENCE_HZ - 54 - 807;
        smpc.set_analog(0, Some([0x12, 0x34, 0xAB]));
        for (offset, value) in [(0x79, 0x60), (0x7D, 1), (0x75, 0x60), (0x75, 0x20)] {
            smpc.write(SMPC + offset, value).unwrap();
        }
        assert_eq!(smpc.advance_clocks(54), None);
        smpc.write(SMPC + 0x75, 0).unwrap();
        issue(smpc, 3);
        assert_eq!(smpc.read(SMPC + 0x75).unwrap() & 31, 0x11);
        assert_eq!(smpc.clocks_to_cpu_reset(), Some(807));
        assert_eq!(smpc.clocks_to_event(), 54);
        for clocks in [17, 36] {
            assert_eq!(smpc.advance_clocks(clocks), None);
        }
        assert_eq!(smpc.read(SMPC + 0x75).unwrap() & 31, 0x11);
        assert_eq!(smpc.clocks_to_event(), 1);
        assert_eq!(smpc.command_state().remaining, Some(754));
        assert_eq!(smpc.clocks_to_cpu_reset(), Some(754));
        assert_eq!(smpc.advance_clocks(1), None);
        assert_eq!(smpc.read(SMPC + 0x75).unwrap() & 31, 0x01);
        assert_eq!(smpc.clocks_to_event(), 753);
        for clocks in [500, 252] {
            assert_eq!(smpc.advance_clocks(clocks), None);
        }
        assert_eq!(smpc.read(SMPC + 0x63), Ok(1));
        assert_eq!(smpc.clocks_to_cpu_reset(), Some(1));
        assert_eq!(smpc.advance_clocks(1), Some(3));
        assert_eq!(smpc.read(SMPC + 0x63), Ok(0));
        assert_eq!(smpc.battery.second, 1);
        assert_eq!(smpc.battery.phase, 0);
        assert_eq!(smpc.advance_clocks(7), None);
        assert_eq!(smpc.clocks_to_event(), u32::MAX);
        smpc.reset_volatile();
        assert_eq!(smpc.battery.phase, 7);
    }
    assert_eq!(optimized.quiet_interval_steps, 2);
}
#[test]
fn command_report_survives_status_publication_continue_break_and_rejected_writes() {
    // ST-169 §§2.3/2.4: OREG31 publishes at processing start; SF
    // distinguishes current from completed commands. INTBACK includes OREG31
    // in both its status result and subsequent peripheral packet.
    for chunk in [1, 3, 127, 8600] {
        let mut s = Smpc::default();
        for command in [6, 7, 8, 9, 0x18, 0x19, 0x1A] {
            issue(&mut s, command);
            assert_eq!(s.read(SMPC + 0x5F), Ok(command));
            assert_eq!(s.read(SMPC + 0x63), Ok(1));
            assert!(s.write(SMPC + 0x1F, 2).is_err());
            assert_eq!(s.read(SMPC + 0x5F), Ok(command));
            let mut left = s.clocks_to_event();
            while left > 1 {
                let n = chunk.min(left - 1);
                assert_eq!(s.advance_clocks(n), None);
                left -= n;
            }
            assert_eq!(s.read(SMPC + 0x63), Ok(1));
            assert_eq!(s.advance_clocks(1), Some(command));
            assert_eq!(s.read(SMPC + 0x5F), Ok(command));
            assert_eq!(s.read(SMPC + 0x63), Ok(0));
        }
        for peripheral in [false, true] {
            input(&mut s, &[1, if peripheral { 8 } else { 0 }, 0xF0]);
            issue(&mut s, 0x10);
            assert_eq!(s.read(SMPC + 0x5F), Ok(0x10));
            s.advance_clocks(Smpc::STATUS_CLOCKS - 1);
            assert!(!s.take_irq());
            s.advance_clocks(1);
            assert!(s.take_irq());
            assert_eq!(s.read(SMPC + 0x5F), Ok(0x10));
            assert_eq!(s.read(SMPC + 0x63), Ok(u8::from(peripheral)));
            if peripheral {
                s.write(SMPC + 1, 0x81).unwrap();
                assert_eq!(s.read(SMPC + 0x5F), Ok(0x10));
                s.write(SMPC + 1, 0x41).unwrap();
                assert_eq!(s.read(SMPC + 0x63), Ok(0));
                assert_eq!(s.read(SMPC + 0x5F), Ok(0x10));
            }
        }
        s.system_reset();
        assert_eq!(s.read(SMPC + 0x5F), Ok(0x0D));
        s.reset_volatile();
        assert_eq!(s.read(SMPC + 0x5F), Ok(0));
    }
}

#[test]
fn a_cpu_ahead_of_the_device_sees_its_selection_settle_at_its_own_time() {
    // Relaxed playback: the CPU selects 100 clocks ahead of the SMPC and
    // reads before the SMPC has advanced at all.
    let mut s = Smpc::default();
    s.write(SMPC + 0x7D, 3).unwrap();
    s.write(SMPC + 0x79, 0x60).unwrap();
    s.write(SMPC + 0x75, 0x60).unwrap();
    s.set_buttons(0x842);
    s.write_ahead(Processor::Master, SMPC + 0x75, 0x20, 100)
        .unwrap();
    assert_eq!(s.read_ahead(SMPC + 0x75, 153).unwrap() & 15, 0xC);
    assert_eq!(s.read_ahead(SMPC + 0x75, 154).unwrap() & 15, 0xD);
    // The device then catches up over the same clocks.
    s.advance_clocks(153);
    assert_eq!(s.read(SMPC + 0x75).unwrap() & 15, 0xC);
    s.advance_clocks(1);
    assert_eq!(s.read(SMPC + 0x75).unwrap() & 15, 0xD);
}

#[test]
fn a_selection_late_in_a_slice_is_settled_for_a_read_in_the_next() {
    for quiet in [false, true] {
        let mut s = Smpc::default();
        s.set_quiet_interval_enabled(quiet);
        s.write(SMPC + 0x7D, 3).unwrap();
        s.write(SMPC + 0x79, 0x60).unwrap();
        s.write(SMPC + 0x75, 0x60).unwrap();
        s.set_buttons(0x842);
        // Selected 250 clocks into a 256-clock slice: due 48 into the next.
        s.write_ahead(Processor::Master, SMPC + 0x75, 0x20, 250)
            .unwrap();
        s.advance_clocks(256);
        assert_eq!(s.read_ahead(SMPC + 0x75, 47).unwrap() & 15, 0xC, "{quiet}");
        assert_eq!(s.read_ahead(SMPC + 0x75, 48).unwrap() & 15, 0xD, "{quiet}");
    }
}

#[test]
fn a_new_selection_replaces_one_that_settled_before_the_cpus_time() {
    let mut s = Smpc::default();
    s.write(SMPC + 0x7D, 3).unwrap();
    s.write(SMPC + 0x79, 0x60).unwrap();
    s.write(SMPC + 0x75, 0x60).unwrap();
    s.set_buttons(0x842);
    s.write_ahead(Processor::Master, SMPC + 0x75, 0x20, 10)
        .unwrap();
    // 0x20 settled at 64. Selecting 0x40 at 150 holds 0x20's bank until 204.
    s.write_ahead(Processor::Master, SMPC + 0x75, 0x40, 150)
        .unwrap();
    assert_eq!(s.read_ahead(SMPC + 0x75, 203).unwrap() & 15, 0xD);
    assert_eq!(s.read_ahead(SMPC + 0x75, 204).unwrap() & 15, 0xB);
}

#[test]
fn digital_selection_settles_after_two_microseconds_independently_on_both_ports() {
    // ST-169 §3.4, table3.36; no assumed success from immediate readback.
    for chunk in [1, 3, 8, 53] {
        let mut s = Smpc::default();
        s.write(SMPC + 0x7D, 3).unwrap();
        s.write(SMPC + 0x79, 0x60).unwrap();
        s.write(SMPC + 0x7B, 0x60).unwrap();
        s.write(SMPC + 0x75, 0x60).unwrap();
        s.write(SMPC + 0x77, 0x60).unwrap();
        s.set_buttons(0x842);
        s.set_port2_buttons(0x184);
        // Nibbles: port1 2/4/8 pressed in the three banks, port2 4/8/1.
        let mut old = [0xC, 0xC];
        for (select, pins) in [
            (0x20, [0xD, 0xB]),
            (0x40, [0xB, 7]),
            (0, [7, 0xE]),
            (0x60, [0xC, 0xC]),
        ] {
            s.write(SMPC + 0x75, select).unwrap();
            let mut left = 53;
            while left != 0 {
                let n = left.min(chunk);
                s.advance_clocks(n);
                left -= n;
            }
            assert_eq!(s.read(SMPC + 0x75).unwrap() & 15, old[0]);
            assert_eq!(s.read(SMPC + 0x77).unwrap() & 15, old[1]);
            // Port 2 starts one clock before port 1's deadline.
            s.write(SMPC + 0x77, select).unwrap();
            s.advance_clocks(1);
            assert_eq!(s.read(SMPC + 0x75).unwrap() & 15, pins[0]);
            assert_eq!(s.read(SMPC + 0x77).unwrap() & 15, old[1]);
            // Rewriting the same electrical selection cannot restart settling.
            s.write(SMPC + 0x77, select).unwrap();
            s.advance_clocks(52);
            assert_eq!(s.read(SMPC + 0x77).unwrap() & 15, old[1]);
            s.advance_clocks(1);
            assert_eq!(s.read(SMPC + 0x77).unwrap() & 15, pins[1]);
            old = pins;
        }
        s.write(SMPC + 0x75, 0x20).unwrap();
        s.advance_clocks(53);
        s.reset_volatile();
        s.advance_clocks(1);
        s.write(SMPC + 0x7D, 1).unwrap();
        assert_eq!(s.read(SMPC + 0x75), Ok(0x7C));
    }
}
#[test]
fn clock_commands_latch_dotsel_at_the_deadline_and_reset_sound_without_an_irq() {
    // ST-169 §§2.3.9/10, §2.4.2 OREG10 bit6/bit0.
    for chunk in [1, 8, 607, Smpc::SYSTEM_RESET_CLOCKS] {
        let mut s = Smpc::default();
        for (command, expected) in [(0x0E, 0x75), (0x0F, 0x35), (0x0E, 0x75)] {
            issue(&mut s, 6);
            s.advance_clocks(Smpc::CPU_COMMAND_CLOCKS);
            assert!(s.sound_enabled);
            let before = s.clock_352;
            issue(&mut s, command);
            let mut left = Smpc::SYSTEM_RESET_CLOCKS - 1;
            while left != 0 {
                let n = left.min(chunk);
                assert_eq!(s.advance_clocks(n), None);
                left -= n;
            }
            assert_eq!(s.clock_352, before);
            assert_eq!(s.read(SMPC + 0x63), Ok(1));
            assert_eq!(s.advance_clocks(1), Some(command));
            assert_eq!(s.read(SMPC + 0x63), Ok(0));
            assert!(!s.take_irq());
            assert!(!s.sound_enabled);
            input(&mut s, &[1, 0, 0xF0]);
            issue(&mut s, 0x10);
            s.advance_clocks(Smpc::STATUS_CLOCKS);
            assert_eq!(s.output[10], expected);
            assert!(s.take_irq());
        }
        s.system_reset();
        assert!(!s.clock_352);
    }
}
#[test]
fn sysres_has_a_hardware_deadline_and_retains_battery_calendar_memory_and_input() {
    // ST-169 §2.3.8: no IRQ, power-on controls, 256 Kbit backup is external.
    for chunk in [1, 8, 1024, Smpc::SYSTEM_RESET_CLOCKS] {
        let mut s = Smpc {
            battery: Battery::parse([0x20, 0x24, 0x11, 1, 0x12, 0, 0]).unwrap(),
            ..Smpc::default()
        };
        s.battery.memory = [1, 2, 3, 4];
        s.set_buttons(0x1001);
        issue(&mut s, 0x0D);
        assert_eq!(s.clocks_to_event(), Smpc::SYSTEM_RESET_CLOCKS);
        let mut left = Smpc::SYSTEM_RESET_CLOCKS - 1;
        while left != 0 {
            let n = left.min(chunk);
            assert_eq!(s.advance_clocks(n), None);
            left -= n;
        }
        assert_eq!(s.read(SMPC + 0x63).unwrap(), 1);
        assert_eq!(s.advance_clocks(1), Some(0x0D));
        assert!(!s.take_irq());
        s.system_reset();
        assert_eq!(s.output[31], 13);
        assert_eq!(s.battery.memory, [1, 2, 3, 4]);
        assert_eq!(s.battery.phase, u64::from(Smpc::SYSTEM_RESET_CLOCKS));
        assert_eq!(s.buttons[0], 0x1001);
        assert!(s.reset_disabled);
        assert!(!s.sound_enabled);
        assert!(!s.busy());
    }
}
#[test]
fn status_time_memory_region_reset_enable_and_irq_are_effects_not_stored_registers() {
    let mut s = Smpc::default();
    input(&mut s, &[0x20, 0x24, 0x32, 0x29, 0x23, 0x59, 0x59]);
    issue(&mut s, 0x16);
    assert_eq!(s.advance_clocks(1881), None);
    assert_eq!(s.advance_clocks(1), Some(0x16));
    assert!(!s.take_irq());
    s.advance_clocks(REFERENCE_HZ as u32);
    input(&mut s, &[0x12, 0x34, 0x56, 0x78]);
    issue(&mut s, 0x17);
    s.advance_clocks(1075);
    issue(&mut s, 0x19);
    s.advance_clocks(807);
    input(&mut s, &[1, 0, 0xF0]);
    issue(&mut s, 0x10);
    assert_eq!(s.advance_clocks(8599), None);
    assert!(!s.take_irq());
    s.advance_clocks(1);
    assert_eq!(
        output(&s, 16),
        [
            0x80, 0x20, 0x24, 0x43, 1, 0, 0, 0, 0, 1, 0x35, 0, 0x12, 0x34, 0x56, 0x78
        ]
    );
    assert_eq!(s.read(SMPC + 0x61).unwrap(), 0x40);
    assert_eq!(s.read(SMPC + 0x63).unwrap(), 0);
    assert!(s.take_irq());
    assert!(!s.take_irq());
}
#[test]
fn rtc_gregorian_boundaries_and_settime_atomicity_do_not_depend_on_clock_chunks() {
    for (date, expected) in [
        (
            [0x20, 0x00, 0x12, 0x28, 0x23, 0x59, 0x59],
            [0x20, 0x00, 0x22, 0x29, 0, 0, 0],
        ),
        (
            [0x21, 0x00, 0x12, 0x28, 0x23, 0x59, 0x59],
            [0x21, 0x00, 0x23, 1, 0, 0, 0],
        ),
        (
            [0x20, 0x99, 0x6C, 0x31, 0x23, 0x59, 0x59],
            [0x21, 0, 1, 1, 0, 0, 0],
        ),
    ] {
        let mut b = Battery::parse(date).unwrap();
        b.advance(REFERENCE_HZ as u32);
        assert_eq!(b.packet(), expected);
    }
    let mut s = Smpc::default();
    let before = s.battery.packet();
    for bad in [
        [0x20, 0x24, 0x02, 0x30, 0, 0, 0],
        [0x20, 0x24, 0x02, 0x29, 0x24, 0, 0],
        [0x20, 0x2A, 0x02, 1, 0, 0, 0],
    ] {
        input(&mut s, &bad);
        s.write(SMPC + 0x63, 1).unwrap();
        assert!(s.write(SMPC + 0x1F, 0x16).is_err());
        assert_eq!(s.battery.packet(), before);
    }
    fn trace(chunk: u32) -> [u8; 7] {
        let mut s = Smpc::default();
        input(&mut s, &[0x20, 0x24, 0x11, 1, 0, 0, 0]);
        issue(&mut s, 0x16);
        let mut left = REFERENCE_HZ as u32 + 1882;
        while left > 0 {
            let n = left.min(chunk);
            s.advance_clocks(n);
            left -= n;
        }
        s.battery.packet()
    }
    for chunk in [3, 807, 10000, REFERENCE_HZ as u32 + 1882] {
        assert_eq!(trace(chunk), [0x20, 0x24, 0x11, 1, 0, 0, 1]);
    }
}
#[test]
fn intback_digital_analog_and_port_modes_use_vblank_continue_and_break_handshakes() {
    let mut s = Smpc::default();
    s.set_buttons((1 << 0) | (1 << 4) | (1 << 12));
    s.set_port2_buttons((1 << 3) | (1 << 7) | (1 << 11));
    s.set_analog(1, Some([0, 128, 255]));
    input(&mut s, &[1, 0x0A, 0xF0]);
    issue(&mut s, 0x10);
    s.advance_clocks(8600);
    assert!(s.take_irq());
    assert_eq!(s.status, 0x60);
    assert!(s.sf);
    assert!(s.busy());
    assert!(s.write(SMPC + 3, 0).is_err());
    s.write(SMPC + 1, 0x81).unwrap();
    s.advance_clocks(10000);
    assert!(!s.take_irq());
    s.vblank_out();
    s.advance_clocks(8600);
    assert_eq!(
        output(&s, 11),
        [0xF1, 2, 0xEE, 0xF7, 0xF1, 0x15, 0x77, 0x7F, 0, 128, 255]
    );
    assert_eq!(s.status, 0xC0);
    assert!(!s.sf);
    assert!(s.take_irq());
    assert!(!s.busy());
    input(&mut s, &[0, 0xCA, 0xF0]);
    issue(&mut s, 0x10);
    s.vblank_out();
    s.advance_clocks(8600);
    assert_eq!(output(&s, 5), [0xF1, 2, 0xEE, 0xF7, 0xFF]);
    assert_eq!(s.status, 0xCC);
    input(&mut s, &[1, 8, 0xF0]);
    issue(&mut s, 0x10);
    s.advance_clocks(8600);
    s.take_irq();
    s.write(SMPC + 1, 0x41).unwrap();
    assert!(!s.busy());
    assert!(!s.sf);
    s.vblank_out();
    s.advance_clocks(100000);
    assert!(!s.take_irq());
}
#[test]
fn battery_calendar_and_smem_survive_volatile_reset_but_input_and_commands_do_not() {
    let mut s = Smpc::default();
    input(&mut s, &[0x20, 0x24, 0x11, 1, 0, 0, 0]);
    issue(&mut s, 0x16);
    s.advance_clocks(1882);
    input(&mut s, &[1, 2, 3, 4]);
    issue(&mut s, 0x17);
    s.advance_clocks(1075);
    s.set_buttons(0x1FFF);
    input(&mut s, &[1, 0, 0xF0]);
    issue(&mut s, 0x10);
    s.reset_volatile();
    assert_eq!(s.battery.packet(), [0x20, 0x24, 0x11, 1, 0, 0, 0]);
    assert_eq!(s.battery.memory, [1, 2, 3, 4]);
    assert!(!s.busy());
    assert_eq!(s.buttons, [0; 2]);
    assert_eq!(s.output, [0; 32]);
    assert!(s.reset_disabled);
}

#[test]
fn optimized_collection_has_a_measured_first_frame_and_a_late_second_frame() {
    let mut s = Smpc::default();
    input(&mut s, &[0, 8, 0xF0]);
    issue(&mut s, 0x10);
    s.vblank_out();
    s.advance_clocks(8600);
    assert!(s.take_irq());
    input(&mut s, &[0, 8, 0xF0]);
    issue(&mut s, 0x10);
    s.vblank_out();
    s.advance_clocks(8600);
    assert!(!s.take_irq());
    s.advance_clocks(224 * 1708 - 26875 - 8600);
    assert!(s.take_irq());
}

#[test]
fn fast_clock_optimized_intback_uses_its_own_raster_deadline() {
    let mut s = Smpc::default();
    issue(&mut s, 0x0E);
    s.advance_clocks(Smpc::SYSTEM_RESET_CLOCKS);
    for cycle in 0..2 {
        s.vblank_in();
        input(&mut s, &[0, 8, 0xF0]);
        issue(&mut s, 0x10);
        s.vblank_out();
        let clocks = if cycle == 0 { 8600 } else { 355717 };
        assert_eq!(s.clocks_to_event(), clocks);
        assert_eq!(s.advance_clocks(clocks - 1), None);
        assert!(!s.take_irq());
        assert_eq!(s.advance_clocks(1), Some(0x10));
        assert!(s.take_irq());
    }
}

#[test]
fn reset_button_nmi_is_edge_triggered_masked_by_resd_and_status_latches_at_vblank() {
    let mut s = Smpc::default();
    assert!(!s.set_reset_button(true));
    assert_eq!(s.read(SMPC + 0x61).unwrap() & 16, 0);
    s.vblank_in();
    assert_eq!(s.read(SMPC + 0x61).unwrap() & 16, 16);
    issue(&mut s, 0x19);
    s.advance_clocks(807);
    assert!(!s.set_reset_button(true));
    s.set_reset_button(false);
    assert!(s.set_reset_button(true));
    assert!(!s.set_reset_button(true));
    issue(&mut s, 0x1A);
    s.advance_clocks(807);
    s.set_reset_button(false);
    assert!(!s.set_reset_button(true));
}

#[test]
fn three_d_pad_packet_has_four_channels_and_documented_trigger_hysteresis() {
    // STN-43, Analog mode and L/R button diagram: engage at 146, release at 85.
    let mut s = Smpc::default();
    s.set_buttons(0x15);
    s.set_port2_buttons(0x80);
    for (right, left, expected) in [
        (145, 0, 0xFF),
        (146, 145, 0x7F),
        (100, 146, 0x77),
        (85, 100, 0xF7),
        (0, 85, 0xFF),
    ] {
        s.set_3d_pad(0, Some([17, 239, right, left]));
        input(&mut s, &[0, 0xA, 0xF0]);
        issue(&mut s, 0x10);
        s.vblank_out();
        s.advance_clocks(8600);
        assert_eq!(
            &output(&s, 12)[..8],
            &[0xF1, 0x16, 0xAE, expected, 17, 239, right, left]
        );
        assert_eq!(&output(&s, 12)[8..], &[0xF1, 2, 0xF7, 0xFF]);
        s.take_irq();
    }
    s.set_3d_pad(0, None);
    input(&mut s, &[0, 0xA, 0xF0]);
    issue(&mut s, 0x10);
    s.vblank_out();
    s.advance_clocks(8600);
    assert_eq!(output(&s, 4), [0xF1, 2, 0xAE, 0xFF]);
}
#[test]
fn direct_analog_handshake_has_timed_acknowledgement_snapshot_abort_and_independent_ports() {
    // ST-169 §3.4, table3.37. Start TH↓, then toggle TR and wait for TL.
    for pad in [false, true] {
        let mut s = Smpc::default();
        if pad {
            s.set_3d_pad(0, Some([0x12, 0x34, 0xAB, 0xCD]));
        } else {
            s.set_analog(0, Some([0x12, 0x34, 0xAB]));
        }
        s.set_analog(1, Some([0xFE, 0xDC, 0xBA]));
        s.set_buttons(1 | 16 | 4096);
        s.set_port2_buttons(8 | 128 | 2048);
        for (off, value) in [
            (0x79, 0x60),
            (0x7B, 0x60),
            (0x7D, 3),
            (0x75, 0x60),
            (0x77, 0x60),
        ] {
            s.write(SMPC + off, value).unwrap();
        }
        assert_eq!(s.read(SMPC + 0x75).unwrap(), 0x71);
        s.write(SMPC + 0x75, 0x20).unwrap();
        s.advance_clocks(54);
        // Buttons/axes change mid-transaction; the transferred packet must be latched.
        s.set_buttons(0);
        if pad {
            s.set_3d_pad(0, Some([128, 128, 0, 0]));
        } else {
            s.set_analog(0, Some([128, 128, 0]));
        }
        let expected: &[u8] = if pad {
            &[1, 6, 0xE, 0xE, 7, 7, 1, 2, 3, 4, 0xA, 0xB, 0xC, 0xD, 0, 1]
        } else {
            &[1, 5, 0xE, 0xE, 0xF, 7, 1, 2, 3, 4, 0xA, 0xB, 0, 1]
        };
        for (i, nibble) in expected.iter().enumerate() {
            let pins = if i & 1 == 0 { 0 } else { 0x20 };
            let before = s.read(SMPC + 0x75).unwrap() & 31;
            s.write(SMPC + 0x75, pins).unwrap();
            s.advance_clocks(53);
            assert_eq!(s.read(SMPC + 0x75).unwrap() & 31, before);
            s.advance_clocks(1);
            assert_eq!(
                s.read(SMPC + 0x75).unwrap(),
                pins | if i & 1 == 0 { 0 } else { 16 } | nibble
            );
            assert_eq!(s.read(SMPC + 0x77).unwrap(), 0x71); // other port untouched
        }
        s.write(SMPC + 0x75, 0x60).unwrap();
        assert_eq!(s.read(SMPC + 0x75).unwrap(), 0x71);
        // Abort before the acknowledgement deadline discards the queued response.
        s.write(SMPC + 0x75, 0x20).unwrap();
        s.advance_clocks(54);
        s.write(SMPC + 0x75, 0).unwrap();
        s.advance_clocks(53);
        s.write(SMPC + 0x75, 0x60).unwrap();
        s.advance_clocks(1);
        assert_eq!(s.read(SMPC + 0x75).unwrap(), 0x71);
    }
}

#[test]
fn all_documented_regions_survive_resets_and_reserved_codes_are_rejected() {
    // ST-169 §2.4.2, OREG9 table (physical area straps, not disc metadata).
    for code in 0..=255 {
        if ![1, 2, 4, 5, 6, 10, 12, 13].contains(&code) {
            assert!(Region::try_from(code).is_err());
            continue;
        }
        let mut s = Smpc::default();
        s.set_region(Region::try_from(code).unwrap());
        for reset in [0, 1, 2] {
            match reset {
                1 => s.system_reset(),
                2 => s.reset_volatile(),
                _ => (),
            }
            input(&mut s, &[1, 0, 0xF0]);
            issue(&mut s, 0x10);
            assert_eq!(s.advance_clocks(Smpc::STATUS_CLOCKS - 1), None);
            assert_eq!(s.advance_clocks(1), Some(0x10));
            assert_eq!(s.read(SMPC + 0x33), Ok(code));
            assert!(s.take_irq());
        }
    }
}

#[test]
fn intback_reports_cd_reset_independently_of_sound_reset_at_command_deadlines() {
    // ST-169 §2.3.6/7 (40µs), §2.4.2 OREG10/11 control-signal status.
    for chunk in [1, 8, 1074] {
        let mut s = Smpc::default();
        for (command, sound, cd, deadline) in [
            (9, false, false, 1075),
            (6, true, false, 807),
            (8, true, true, 1075),
            (7, false, true, 807),
        ] {
            let old_cd = s.cd_enabled;
            let old_sound = s.sound_enabled;
            issue(&mut s, command);
            let mut remaining = deadline - 1;
            while remaining != 0 {
                let n = remaining.min(chunk);
                assert_eq!(s.advance_clocks(n), None);
                remaining -= n;
            }
            assert_eq!(s.cd_enabled, old_cd);
            assert_eq!(s.sound_enabled, old_sound);
            assert_eq!(s.advance_clocks(1), Some(command));
            assert_eq!(s.cd_enabled, cd);
            assert_eq!(s.sound_enabled, sound);
            assert!(!s.take_irq());
            input(&mut s, &[1, 0, 0xF0]);
            issue(&mut s, 0x10);
            s.advance_clocks(Smpc::STATUS_CLOCKS);
            assert_eq!(s.read(SMPC + 0x35), Ok(if sound { 0x34 } else { 0x35 }));
            assert_eq!(s.read(SMPC + 0x37), Ok(if cd { 0 } else { 0x40 }));
            assert!(s.take_irq());
        }
    }
}

#[test]
fn vblank_in_ends_an_unanswered_status_continuation() {
    // ST-169 §3.2, termination condition 2. A guest that masks interrupts
    // and waits for SF before its handler answers the status report must
    // not wait forever. Mednafen aborts this wait at VBlank; Ymir and
    // Yabause clear SF with the status report.
    let mut s = Smpc::default();
    input(&mut s, &[1, 8, 0xF0]);
    issue(&mut s, 0x10);
    s.vblank_out();
    assert_eq!(s.advance_clocks(Smpc::STATUS_CLOCKS), Some(0x10));
    assert!(s.take_irq() && s.await_continue);
    assert_eq!(s.read(SMPC + 0x63), Ok(1));
    assert_eq!(s.read(SMPC + 0x61).unwrap() & 0x20, 0x20);
    let measured = s.measured_collection;
    s.vblank_in();
    assert_eq!(s.read(SMPC + 0x63), Ok(0));
    assert_eq!(s.read(SMPC + 0x61).unwrap() & 0x20, 0);
    assert!(!s.busy() && !s.take_irq());
    assert_eq!(s.measured_collection, measured);
    // A late CONTINUE no longer starts a collection.
    s.write(SMPC + 1, 0x81).unwrap();
    s.vblank_out();
    assert_eq!(s.advance_clocks(1_000_000), None);
    assert!(!s.busy() && !s.take_irq());
    // The next command is accepted and completes normally.
    issue(&mut s, 0x1A);
    assert_eq!(s.advance_clocks(Smpc::CPU_COMMAND_CLOCKS), Some(0x1A));
    assert_eq!(s.read(SMPC + 0x63), Ok(0));
}

#[test]
fn optimized_intback_uses_selected_display_interval_and_reset_cancels_it() {
    // ST-169 §3.2: measured first packet, subsequent packet one millisecond
    // before VBlank-in. The bus supplies the selected TV/PLL interval.
    for active in [224 * 1708, 240 * 1708, 256 * 1820, 240 * 1820] {
        let mut s = Smpc::default();
        input(&mut s, &[0, 8, 0xF0]);
        issue(&mut s, 0x10);
        s.vblank_out_after(active);
        assert_eq!(s.advance_clocks(8600), Some(0x10));
        assert!(s.take_irq());
        s.vblank_in();
        input(&mut s, &[0, 8, 0xF0]);
        issue(&mut s, 0x10);
        s.vblank_out_after(active);
        assert_eq!(s.clocks_to_event(), active - 26875);
        assert_eq!(s.advance_clocks(active - 26876), None);
        assert!(!s.take_irq());
        assert_eq!(s.advance_clocks(1), Some(0x10));
        assert!(s.take_irq());
        s.vblank_in();
        input(&mut s, &[0, 8, 0xF0]);
        issue(&mut s, 0x10);
        s.vblank_out_after(active);
        s.reset_volatile();
        assert_eq!(s.advance_clocks(active), None);
        assert!(!s.take_irq());
        assert!(!s.busy());
    }
}

#[test]
fn collection_requested_during_active_display_starts_without_waiting_for_vblank_out() {
    // ST-169 §2.2 asks for INTBACK inside VBlank. A request during active
    // display collects at once (Mednafen `JR_WAIT(!vb)` is already met)
    // instead of keeping SF set through the next field.
    let active = 224 * 1708;
    for continued in [false, true] {
        let mut s = Smpc::default();
        s.vblank_out_after(active);
        s.advance_clocks(50_000);
        if continued {
            input(&mut s, &[1, 8, 0xF0]);
            issue(&mut s, 0x10);
            s.advance_clocks(8600);
            assert!(s.take_irq());
            s.write(SMPC + 1, 0x81).unwrap();
        } else {
            input(&mut s, &[0, 8, 0xF0]);
            issue(&mut s, 0x10);
        }
        // First (measured) collection: the status bound, no VBlank-out wait.
        assert_eq!(s.clocks_to_event(), 8600);
        assert_eq!(s.advance_clocks(8600), Some(0x10));
        assert!(s.take_irq() && !s.sf && !s.busy());
        // Optimized: ready one millisecond before VBlank-in, counted from
        // VBlank-out rather than from the request.
        input(&mut s, &[0, 8, 0xF0]);
        issue(&mut s, 0x10);
        let elapsed = if continued { 67_200 } else { 58_600 };
        assert_eq!(s.clocks_to_event(), active - 26875 - elapsed);
        // A request after that point collects at once; VBlank-in still
        // cuts it off and clears SF without a packet or IRQ.
        s.advance_clocks(active - 26875 - elapsed);
        assert!(s.take_irq());
        s.advance_clocks(20_000);
        input(&mut s, &[0, 8, 0xF0]);
        issue(&mut s, 0x10);
        assert_eq!(s.clocks_to_event(), 8600);
        s.vblank_in();
        assert!(!s.sf && !s.busy() && !s.take_irq());
    }
}

#[test]
fn zero_byte_modes_pack_only_selected_ports_for_both_digital_and_analog_reports() {
    // ST-169 fig3.11/table3.4 and fig3.13; STN-43 analog ID16.
    for (mode, expected) in [
        (
            0,
            vec![
                0xF1, 2, 0xEE, 0xFF, 0xF1, 0x16, 0x77, 0xFF, 0x12, 0x34, 0x56, 0x78,
            ],
        ),
        (0x30, vec![0xF1, 0x16, 0x77, 0xFF, 0x12, 0x34, 0x56, 0x78]),
        (0xC0, vec![0xF1, 2, 0xEE, 0xFF]),
        (0xF0, vec![]),
    ] {
        let mut s = Smpc::default();
        s.set_buttons(0x11);
        s.set_port2_buttons(0x88);
        s.set_3d_pad(1, Some([0x12, 0x34, 0x56, 0x78]));
        input(&mut s, &[0, mode | 0x0A, 0xF0]);
        issue(&mut s, 0x10);
        s.vblank_out();
        s.advance_clocks(8599);
        assert!(!s.take_irq());
        s.advance_clocks(1);
        let actual = output(&s, 16);
        assert_eq!(&actual[..expected.len()], &expected);
        assert!(actual[expected.len()..].iter().all(|v| *v == 0xFF));
        assert_eq!(s.status, 0xC0 | (mode >> 4));
        assert!(!s.sf);
    }
}

#[test]
fn intback_break_cancels_every_collection_phase_without_later_irq_or_stale_output() {
    // ST-169 §3.2/table3.2: break can end a wait or collection.
    for phase in 0..3 {
        let mut s = Smpc::default();
        input(&mut s, &[u8::from(phase == 0), 0x0A, 0xF0]);
        issue(&mut s, 0x10);
        if phase == 0 {
            s.advance_clocks(8600);
            assert!(s.take_irq());
        }
        if phase == 2 {
            s.vblank_out();
            s.advance_clocks(8599);
        }
        let before = s.output;
        s.write(SMPC + 1, 0x40 | u8::from(phase == 0)).unwrap();
        assert!(!s.sf);
        assert!(!s.busy());
        s.vblank_in();
        s.vblank_out();
        s.advance_clocks(100_000);
        assert!(!s.take_irq());
        assert_eq!(s.output, before);
        input(&mut s, &[0, 0x0A, 0xF0]);
        issue(&mut s, 0x10);
        s.vblank_out();
        s.advance_clocks(8600);
        assert!(s.take_irq());
        assert_eq!(output(&s, 4), [0xF1, 2, 0xFF, 0xFF]);
    }
}

#[test]
fn vblank_timeout_discards_incomplete_collection_and_remeasures_next_request() {
    // ST-169 §§3.2/3.3: timeout terminates acquisition and disables reuse
    // of its previous optimization; no collection output arrives next frame.
    let mut s = Smpc::default();
    input(&mut s, &[0, 8, 0xF0]);
    issue(&mut s, 0x10);
    s.vblank_out();
    s.advance_clocks(8600);
    assert!(s.take_irq());
    assert!(s.measured_collection);
    input(&mut s, &[0, 8, 0xF0]);
    issue(&mut s, 0x10);
    s.vblank_out_after(100_000);
    s.advance_clocks(1000);
    let before = s.output;
    s.vblank_in();
    assert!(!s.sf);
    assert!(!s.busy());
    assert!(!s.measured_collection);
    s.advance_clocks(100_000);
    assert!(!s.take_irq());
    assert_eq!(s.output, before);
    input(&mut s, &[0, 8, 0xF0]);
    issue(&mut s, 0x10);
    s.vblank_out_after(100_000);
    s.advance_clocks(8599);
    assert!(!s.take_irq());
    s.advance_clocks(1);
    assert!(s.take_irq());
}

#[test]
fn direct_analog_route_changes_cancel_pending_edges_only_on_the_affected_port() {
    for (offset, value) in [(0x79, 0), (0x7D, 2), (0x7F, 1)] {
        let mut s = Smpc::default();
        for port in 0..2 {
            s.set_analog(port, Some([1, 2, 3]));
        }
        for (at, value) in [
            (0x79, 0x60),
            (0x7B, 0x60),
            (0x7D, 3),
            (0x75, 0x60),
            (0x77, 0x60),
        ] {
            s.write(SMPC + at, value).unwrap();
        }
        for at in [0x75, 0x77] {
            s.write(SMPC + at, 0x20).unwrap();
            s.advance_clocks(54);
            s.write(SMPC + at, 0).unwrap();
        }
        s.write(SMPC + offset, value).unwrap();
        s.advance_clocks(54);
        assert_eq!(s.handshake[0].pins(), 0x11);
        assert_eq!(s.handshake[1].pins(), 1);
        assert_eq!(s.handshake[0].clocks_to_event(), u32::MAX);
        assert_eq!(s.handshake[1].clocks_to_event(), u32::MAX);
    }
}

#[test]
fn every_command_deadline_preserves_sf_and_rejected_transaction_state() {
    for chunk in [1, 3, 127, 10000] {
        let mut s = Smpc::default();
        for (command, clocks) in [
            (2, 807),
            (3, 807),
            (7, 807),
            (8, 1075),
            (9, 1075),
            (0x17, 1075),
            (0x18, 807),
            (0x19, 807),
            (0x1a, 807),
        ] {
            s.write(0x100063, 1).unwrap();
            s.write(0x10001f, command).unwrap();
            let mut left = clocks - 1;
            while left > 0 {
                let n = left.min(chunk);
                s.advance_clocks(n);
                left -= n;
            }
            assert_eq!(s.read(0x100063), Ok(1));
            let before = s.command_state();
            assert!(s.write(0x10001f, 8).is_err());
            assert!(s.write(0x100003, 42).is_err());
            assert!(s.read(0x10001f).is_err());
            assert_eq!(before, s.command_state());
            assert_eq!(s.advance_clocks(1), Some(command));
            assert_eq!(s.read(0x100063), Ok(0));
            assert_eq!(s.advance_clocks(1), None);
            assert_eq!(s.read(0x10005f), Ok(command));
        }
    }
}

#[test]
fn invalid_register_handshake_and_parameter_policies_do_not_mutate_command_state() {
    for value in [0, 2, 255] {
        let mut s = Smpc::default();
        let before = s.command_state();
        assert!(
            matches!(s.write(SMPC+0x63,value), Err(BusError::Smpc(f)) if f.reason == Rejection::InvalidSf)
        );
        assert_eq!(s.command_state(), before);
    }
    let mut s = Smpc::default();
    for offset in [1, 3, 0x1f] {
        assert!(
            matches!(s.read(SMPC+offset), Err(BusError::Smpc(f)) if f.reason == Rejection::WriteOnly)
        );
    }
    for offset in [0x21, 0x5f, 0x61] {
        assert!(
            matches!(s.write(SMPC+offset,0), Err(BusError::Smpc(f)) if f.reason == Rejection::ReadOnly)
        );
    }
    s.write(SMPC + 0x63, 1).unwrap();
    let before = s.command_state();
    for command in [1, 4, 5, 0xff] {
        assert!(
            matches!(s.write(SMPC+0x1f,command), Err(BusError::Smpc(f)) if f.reason == Rejection::UnsupportedCommand)
        );
        assert_eq!(s.command_state(), before);
    }
}

#[test]
fn sf_claim_has_no_deadline_and_only_explicit_reset_discards_an_idle_claim() {
    for chunk in [1, 3, 127, 10000] {
        let mut s = Smpc::default();
        let cold = s.command_state();
        assert!(!cold.sf && !cold.busy);
        assert_eq!(
            (cold.command, cold.pending, cold.command_report),
            (0, None, 0)
        );
        s.write(SMPC + 0x63, 1).unwrap();
        let claimed = s.command_state();
        assert!(claimed.sf && !claimed.busy);
        assert_eq!(claimed.remaining, None);
        let mut left = 30000;
        while left > 0 {
            let n = left.min(chunk);
            assert_eq!(s.advance_clocks(n), None);
            s.vblank_in();
            s.vblank_out();
            s.set_buttons(0x123);
            s.set_th(0, false);
            s.set_reset_button(true); // disabled at power-on
            assert_eq!(s.read(SMPC + 0x63), Ok(1));
            assert!(s.read(SMPC + 0x1f).is_err());
            assert!(s.write(SMPC + 0x63, 0).is_err());
            assert!(s.write(SMPC + 0x5f, 0).is_err());
            assert_eq!(s.command_state(), claimed);
            left -= n;
        }
        s.write(SMPC + 0x1f, 0x1a).unwrap();
        assert_eq!(s.command_state().pending, Some(0x1a));
        s.reset_volatile();
        assert_eq!(s.command_state(), cold);
        assert_eq!(s.advance_clocks(30000), None);
        s.write(SMPC + 0x63, 1).unwrap();
        s.system_reset();
        assert!(!s.sf && !s.busy());
        assert_eq!((s.command, s.output[31]), (0, 0x0d));
    }
}

#[test]
fn resdisa_changes_reset_button_nmi_only_at_completion_and_does_not_clear_a_later_claim() {
    for chunk in [1, 3, 127, 10000] {
        let mut s = Smpc::default();
        issue(&mut s, 0x19);
        assert_eq!(s.advance_clocks(807), Some(0x19));
        assert!(s.set_reset_button(true));
        s.set_reset_button(false);
        issue(&mut s, 0x1a);
        let mut left = 806;
        while left > 0 {
            let n = left.min(chunk);
            assert_eq!(s.advance_clocks(n), None);
            left -= n;
        }
        assert!(s.sf && s.busy());
        assert!(s.set_reset_button(true));
        s.set_reset_button(false);
        let before = s.command_state();
        assert!(
            matches!(s.write(SMPC + 0x1f, 0x19), Err(BusError::Smpc(f)) if f.reason == Rejection::Busy)
        );
        assert_eq!(s.command_state(), before);
        assert_eq!(s.advance_clocks(1), Some(0x1a));
        assert!(!s.sf && !s.busy());
        assert!(!s.set_reset_button(true));
        assert_eq!(s.read(SMPC + 0x5f), Ok(0x1a));
        s.write(SMPC + 0x63, 1).unwrap();
        let claimed = s.command_state();
        assert_eq!(s.advance_clocks(10000), None);
        assert_eq!(s.command_state(), claimed);
        s.reset_volatile();
        assert!(!s.sf && !s.busy() && s.reset_disabled);
    }
}

#[test]
fn idle_commands_keep_sf_independent_of_execution_and_preserve_effect_deadlines() {
    for prewrite in [false, true] {
        for chunk in [1, 3, 127, 10000] {
            for (command, clocks) in [
                (0, 807),
                (2, 807),
                (3, 807),
                (6, 807),
                (7, 807),
                (8, 1075),
                (9, 1075),
                (0x0d, Smpc::SYSTEM_RESET_CLOCKS),
                (0x0e, Smpc::SYSTEM_RESET_CLOCKS),
                (0x0f, Smpc::SYSTEM_RESET_CLOCKS),
                (0x10, 8600),
                (0x16, 1882),
                (0x17, 1075),
                (0x18, 807),
                (0x19, 807),
                (0x1a, 807),
            ] {
                let mut s = Smpc {
                    sound_enabled: command == 7,
                    cd_enabled: command != 8,
                    reset_disabled: command != 0x1a,
                    ..Smpc::default()
                };
                let parameters: &[u8] = match command {
                    0x10 => &[1, 0, 0xf0],
                    0x16 => &[0x20, 0x24, 0x11, 1, 0, 0, 0],
                    _ => &[0x12, 0x34, 0x56, 0x78],
                };
                input(&mut s, parameters);
                if prewrite {
                    s.write(SMPC + 0x63, 1).unwrap();
                }
                let effects = (
                    s.sound_enabled,
                    s.cd_enabled,
                    s.reset_disabled,
                    s.battery.memory,
                    s.battery.set,
                );
                s.write(SMPC + 0x1f, command).unwrap();
                let issued = s.command_state();
                assert_eq!(issued.sf, prewrite);
                assert!(issued.busy);
                assert_eq!(
                    (
                        issued.command,
                        issued.pending,
                        issued.remaining,
                        issued.command_report
                    ),
                    (command, Some(command), Some(clocks), command)
                );
                let mut left = clocks - 1;
                while left > 0 {
                    let n = left.min(chunk);
                    assert_eq!(s.advance_clocks(n), None);
                    left -= n;
                }
                assert_eq!(s.sf, prewrite);
                assert_eq!(
                    effects,
                    (
                        s.sound_enabled,
                        s.cd_enabled,
                        s.reset_disabled,
                        s.battery.memory,
                        s.battery.set
                    )
                );
                let before = s.command_state();
                assert!(
                    matches!(s.write(SMPC + 0x1f, 0x17), Err(BusError::Smpc(f)) if f.reason == Rejection::Busy)
                );
                assert_eq!(s.command_state(), before);
                // Claiming SF during real work must neither replace nor restart it.
                s.write(SMPC + 0x63, 1).unwrap();
                assert_eq!(s.pending, Some((command, 1)));
                assert!(
                    matches!(s.write(SMPC + 0x1f, 0x17), Err(BusError::Smpc(f)) if f.reason == Rejection::Busy)
                );
                assert_eq!(s.advance_clocks(1), Some(command));
                assert!(!s.sf && !s.busy());
                assert_eq!(s.take_irq(), command == 0x10);
                match command {
                    6 => assert!(s.sound_enabled),
                    7 => assert!(!s.sound_enabled),
                    8 => assert!(s.cd_enabled),
                    9 => assert!(!s.cd_enabled),
                    0x19 => assert!(s.set_reset_button(true)),
                    0x1a => assert!(!s.set_reset_button(true)),
                    0x16 => assert!(s.battery.set),
                    0x17 => assert_eq!(s.battery.memory, [0x12, 0x34, 0x56, 0x78]),
                    _ => (),
                }
                assert_eq!(s.advance_clocks(10000), None);
                assert!(!s.take_irq());
                assert_eq!(s.read(SMPC + 0x5f), Ok(command));
            }
        }
    }
}

#[test]
fn no_prewrite_intback_preserves_continue_break_and_reset_cancellation() {
    for phase in 0..4 {
        let mut s = Smpc::default();
        input(&mut s, &[u8::from(phase != 0), 0x0a, 0xf0]);
        s.write(SMPC + 0x1f, 0x10).unwrap();
        assert!(!s.sf && s.busy());
        if phase != 0 {
            assert_eq!(s.advance_clocks(8599), None);
            assert!(!s.sf && !s.take_irq());
            assert_eq!(s.advance_clocks(1), Some(0x10));
            assert!(s.take_irq());
            // Existing INTBACK status/continue protocol explicitly sets SF;
            // that behavior is separate from COMREG's lack of an implicit set.
            assert!(s.sf && s.await_continue);
            if phase >= 2 {
                s.write(SMPC + 1, 0x81).unwrap();
            }
        }
        if phase == 3 {
            s.vblank_out();
            s.advance_clocks(8599);
        }
        // Parameter commands cannot share IREG with INTBACK in any phase.
        assert!(
            matches!(s.write(SMPC + 0x1f, 0x17), Err(BusError::Smpc(f)) if f.reason == Rejection::Busy)
        );
        if phase % 2 == 0 {
            s.write(SMPC + 1, 0x40).unwrap();
        } else {
            s.reset_volatile();
        }
        assert!(!s.sf && !s.busy());
        s.vblank_out();
        s.advance_clocks(100000);
        assert!(!s.take_irq());
        assert_eq!(s.pending, None);
    }
}

#[test]
fn peripheral_phase_control_waits_for_the_packet_timeout_or_break() {
    // Firmware reboot paths write RESDISA without SF while a continuation
    // is pending. 0: continue requested, 1: collection in flight then
    // VBlank-in timeout, 2: BREAK, 3: continuation not yet requested.
    for case in 0..4 {
        for control in [6, 9, 0x1a] {
            let mut s = Smpc::default();
            input(&mut s, &[1, 8, 0xf0]);
            issue(&mut s, 0x10);
            assert_eq!(s.advance_clocks(Smpc::STATUS_CLOCKS), Some(0x10));
            assert!(s.take_irq() && s.await_continue && s.sf);
            if case != 3 {
                s.write(SMPC + 1, 0x80).unwrap();
                assert!(s.await_vblank && s.peripheral_phase);
            }
            if case == 1 {
                s.vblank_out();
                assert_eq!(s.advance_clocks(100), None);
            }
            s.write(SMPC + 0x1f, control).unwrap();
            let duration = Smpc::control_clocks(control).unwrap();
            if case == 3 {
                assert_eq!(s.deferred_control, None);
                assert_eq!(s.pending, Some((control, duration)));
                assert!(!s.await_continue && s.status & 0x20 == 0);
            } else {
                assert_eq!(s.deferred_control, Some(control));
                assert!(
                    matches!(s.write(SMPC + 0x1f, 7), Err(BusError::Smpc(f)) if f.reason == Rejection::Busy)
                );
                assert_eq!(s.deferred_control, Some(control));
            }
            match case {
                0 => {
                    s.vblank_out();
                    assert_eq!(s.advance_clocks(Smpc::STATUS_CLOCKS - 1), None);
                    assert_eq!(s.advance_clocks(1), Some(0x10));
                    assert!(s.take_irq());
                    assert_eq!(output(&s, 4), [0xf1, 2, 0xff, 0xff]);
                }
                1 => {
                    s.vblank_in();
                    assert!(!s.take_irq());
                }
                2 => s.write(SMPC + 1, 0x40).unwrap(),
                _ => (),
            }
            assert_eq!(s.pending, Some((control, duration)));
            assert_eq!((s.command, s.read(SMPC + 0x5f)), (control, Ok(control)));
            assert!(s.sf && !s.await_continue && !s.await_vblank && !s.peripheral_phase);
            assert_eq!(s.advance_clocks(duration - 1), None);
            assert_eq!(s.advance_clocks(1), Some(control));
            assert!(!s.sf && !s.busy() && !s.take_irq());
            match control {
                6 => assert!(s.sound_enabled),
                9 => assert!(!s.cd_enabled),
                _ => assert!(s.reset_disabled),
            }
            s.vblank_out();
            assert_eq!(s.advance_clocks(100000), None);
            assert!(!s.take_irq());
        }
    }
    let mut s = Smpc::default();
    input(&mut s, &[0, 8, 0xf0]);
    issue(&mut s, 0x10);
    s.write(SMPC + 0x1f, 6).unwrap();
    s.reset_volatile();
    assert_eq!(s.deferred_control, None);
    s.vblank_out();
    s.advance_clocks(100000);
    assert!(!s.sound_enabled && !s.busy() && !s.take_irq());
}

#[test]
fn status_mailbox_has_one_slot_real_deadlines_and_cancels_on_reset() {
    for control in [2, 3, 6, 7, 8, 9, 0x19, 0x1a] {
        for peripheral_request in [0, 8] {
            let mut s = Smpc {
                input: [1, peripheral_request, 0xf0, 0, 0, 0, 0],
                ..Smpc::default()
            };
            issue(&mut s, 0x10);
            s.advance_clocks(907);
            let pending = s.command_state();
            s.write(SMPC + 0x1f, control).unwrap();
            assert_eq!(s.command_state().remaining, Some(7693));
            assert_eq!(s.command_state().pending, pending.pending);
            assert_eq!(s.command_state().deferred_control, Some(control));
            let full = s.command_state();
            for other in [control, 0x10, 0x16, 0x17, 0x18, 0x0d] {
                assert!(
                    matches!(s.write(SMPC + 0x1f, other), Err(BusError::Smpc(f)) if f.reason == Rejection::Busy)
                );
                assert_eq!(s.command_state(), full);
            }
            assert!(s.write(SMPC + 1, 0).is_err());
            assert_eq!(s.advance_clocks(7692), None);
            assert_eq!(s.advance_clocks(1), Some(0x10));
            assert!(s.take_irq());
            assert!(!s.await_continue && !s.await_vblank && !s.peripheral_phase);
            let duration = if matches!(control, 8 | 9) { 1075 } else { 807 };
            assert_eq!(s.command_state().remaining, Some(duration));
            assert!(s.sf);
            assert_eq!(s.advance_clocks(duration - 1), None);
            assert_eq!(s.advance_clocks(1), Some(control));
            assert!(!s.busy() && !s.sf);
            assert_eq!(s.output[31], control);
        }
    }
    for reset in [false, true] {
        let mut s = Smpc {
            input: [1, 8, 0xf0, 0, 0, 0, 0],
            ..Smpc::default()
        };
        issue(&mut s, 0x10);
        // Master-only controls remain prohibited even with an empty mailbox.
        assert!(
            s.write_from(crate::bus::Processor::Slave, SMPC + 0x1f, 2)
                .is_err()
        );
        s.write(SMPC + 0x1f, 9).unwrap();
        if reset {
            s.system_reset();
        } else {
            s.reset_volatile();
        }
        assert_eq!(s.deferred_control, None);
        s.advance_clocks(10000);
        assert!(s.cd_enabled);
        assert!(!s.take_irq());
    }
}

#[test]
fn sound_controller_dependencies_keep_controls_and_deferred_deadlines() {
    let chip = Smpc::default();
    assert_eq!(chip.sound_controller_deadline(), u32::MAX);
    for offset in [1, 3, 5, 7, 9, 11, 13, 0x75, 0x77, 0x79, 0x7B, 0x7D, 0x7F] {
        assert!(chip.sound_independent_controller_write(SMPC + offset, 1));
    }
    assert!(chip.sound_independent_controller_write(SMPC + 0x63, 1));
    assert!(!chip.sound_independent_controller_write(SMPC + 0x63, 0));
    assert!(chip.sound_independent_controller_write(SMPC + 0x1F, 0x10));
    for command in [0, 2, 3, 6, 7, 8, 9, 0x0D, 0x0E, 0x0F, 0x17, 0xFF] {
        assert!(!chip.sound_independent_controller_write(SMPC + 0x1F, command));
        let pending = Smpc {
            pending: Some((command as u8, 100)),
            ..Smpc::default()
        };
        assert_eq!(pending.sound_controller_deadline(), 100);
        assert!(!pending.sound_independent_controller_write(SMPC + 0x63, 1));
    }
    let mut deferred = Smpc {
        command: 0x10,
        input: [1, 8, 0xF0, 0, 0, 0, 0],
        pending: Some((0x10, 8600)),
        deferred_control: Some(6),
        ..Smpc::default()
    };
    assert_eq!(deferred.sound_controller_deadline(), 8600);
    assert!(!deferred.sound_independent_controller_write(SMPC + 1, 0x41));
    assert_eq!(deferred.advance_clocks(8599), None);
    assert_eq!(deferred.advance_clocks(1), Some(0x10));
    assert_eq!(deferred.sound_controller_deadline(), 807);
    assert_eq!(deferred.advance_clocks(806), None);
    assert!(!deferred.sound_enabled);
    assert_eq!(deferred.advance_clocks(1), Some(6));
    assert!(deferred.sound_enabled);
    assert_eq!(deferred.sound_controller_deadline(), u32::MAX);
    deferred.deferred_control = Some(7);
    assert_eq!(deferred.sound_controller_deadline(), 1);
}
