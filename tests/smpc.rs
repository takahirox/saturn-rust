use saturn_rust::{
    Boot, Machine,
    bus::{BIOS_SIZE, Memory},
};
fn rom() -> Vec<u8> {
    fixture_rom(include_str!("fixtures/smpc.hex"))
}
fn fixture_rom(source: &str) -> Vec<u8> {
    let mut bytes = vec![0; BIOS_SIZE];
    for line in source.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        let mut a = usize::from_str_radix(words.next().unwrap(), 16).unwrap();
        for word in words {
            let v = u16::from_str_radix(word, 16).unwrap();
            bytes[a..a + 2].copy_from_slice(&v.to_be_bytes());
            a += 2;
        }
    }
    bytes
}

#[test]
fn continuous_intback_guest_observes_fresh_press_and_release_reports_on_both_ports() {
    let rom = fixture_rom(include_str!("fixtures/digital-input.hex"));
    let mut m = Machine::new();
    m.reset(Boot::ExternalBios(&rom)).unwrap();
    for (mask, digital) in [(0, [255, 255]), (0x1fff, [0, 7]), (0, [255, 255])] {
        m.set_buttons(mask);
        m.set_port2_buttons(mask);
        let before = m.bus().read32(0x06008044).unwrap();
        for _ in 0..100 {
            m.run_steps(1000).unwrap();
            if m.bus().read32(0x06008044).unwrap() >= before + 2 {
                break;
            }
        }
        assert!(m.bus().read32(0x06008044).unwrap() >= before + 2);
        let packet: Vec<_> = (0..8)
            .map(|i| m.bus().read8(0x06008020 + i).unwrap())
            .collect();
        assert_eq!(
            packet,
            [
                0xf1, 2, digital[0], digital[1], 0xf1, 2, digital[0], digital[1]
            ]
        );
    }
}
#[test]
fn guest_sets_rtc_smem_reads_status_and_timed_digital_analog_packets_and_handles_smpc_irqs() {
    let mut m = Machine::new();
    let rom = rom();
    for _ in 0..2 {
        m.reset(Boot::ExternalBios(&rom)).unwrap();
        m.set_buttons(1 | 16 | 4096);
        m.set_port2_buttons(8 | 128 | 2048);
        m.set_analog(1, Some([0, 128, 255]));
        for _ in 0..10 {
            m.run_steps(10000).unwrap();
        }
        let packet =
            |a: u32| -> Vec<u8> { (0..16).map(|i| m.bus().read8(a + i).unwrap()).collect() };
        assert_eq!(
            packet(0x06008000),
            [
                0xC0, 0x20, 0x24, 0x32, 0x29, 0x12, 0x34, 0x56, 0, 1, 0x35, 0, 0x12, 0x34, 0x56,
                0x78
            ]
        );
        assert_eq!(
            packet(0x06008020),
            [
                0xF1, 2, 0xEE, 0xF7, 0xF1, 0x15, 0x77, 0x7F, 0, 128, 255, 255, 255, 255, 255, 255
            ]
        );
        assert_eq!(m.bus().read32(0x06008040).unwrap(), 2);
        assert_eq!(m.bus().read32(0x06008044).unwrap(), 0x600D);
        assert_eq!(m.cpu_state().exceptions, 2);
        assert_eq!(m.cpu_state().r[15], 0x06100000);
    }
}

#[test]
fn three_d_pad_reports_and_both_direct_analog_handshakes_run_as_guest_instructions() {
    // The existing INTBACK guest also parses the longer ID16 report correctly.
    let mut m = Machine::new();
    m.reset(Boot::ExternalBios(&rom())).unwrap();
    m.set_buttons(1 | 16 | 4096);
    m.set_port2_buttons(8 | 128 | 2048);
    m.set_3d_pad(1, Some([17, 239, 146, 85]));
    for _ in 0..10 {
        m.run_steps(10000).unwrap();
    }
    let packet: Vec<_> = (0..12)
        .map(|i| m.bus().read8(0x06008020 + i).unwrap())
        .collect();
    assert_eq!(
        packet,
        [
            0xF1, 2, 0xEE, 0xF7, 0xF1, 0x16, 0x77, 0x7F, 17, 239, 146, 85
        ]
    );
    let bios = fixture_rom(include_str!("fixtures/controller.hex"));
    for _ in 0..2 {
        m.reset(Boot::ExternalBios(&bios)).unwrap();
        m.set_buttons(1 | 16 | 4096);
        m.set_port2_buttons(8 | 128 | 2048);
        m.set_3d_pad(0, Some([0x12, 0x34, 0xAB, 0xCD]));
        m.set_analog(1, Some([0xFE, 0xDC, 0xBA]));
        m.run_steps(10000).unwrap();
        assert_eq!(m.bus().read32(0x0600B040).unwrap(), 0x600D);
        let first: Vec<_> = (0..16)
            .map(|i| m.bus().read8(0x0600B000 + i).unwrap())
            .collect();
        let second: Vec<_> = (0..14)
            .map(|i| m.bus().read8(0x0600B020 + i).unwrap())
            .collect();
        assert_eq!(
            first,
            [
                1, 0x36, 0xE, 0x3E, 7, 0x37, 1, 0x32, 3, 0x34, 0xA, 0x3B, 0xC, 0x3D, 0, 0x31
            ]
        );
        assert_eq!(
            second,
            [
                1, 0x35, 7, 0x37, 7, 0x3F, 0xF, 0x3E, 0xD, 0x3C, 0xB, 0x3A, 0, 0x31
            ]
        );
        assert_eq!(m.cpu_state().r[15], 0x06100000);
    }
}

#[test]
fn restored_direct_packet_finishes_before_the_host_reconnects() {
    let bios = fixture_rom(include_str!("fixtures/controller.hex"));
    let mut live = Machine::new();
    live.reset(Boot::ExternalBios(&bios)).unwrap();
    live.set_3d_pad(0, Some([17, 239, 146, 85]));
    live.set_buttons(1);
    live.set_analog(1, Some([10, 20, 30]));
    live.set_port2_buttons(8);
    // The guest has sampled the 3D pad but has yet to poll the joystick.
    for _ in 0..1000 {
        live.run_steps(1).unwrap();
        if live.bus().read8(0x0600B001).unwrap() == 0x36 {
            break;
        }
    }
    assert_eq!(live.bus().read8(0x0600B001).unwrap(), 0x36);
    assert_eq!(live.bus().read8(0x0600B00F).unwrap(), 0);
    let mut restored = live.prepare_state(&live.save_state().unwrap()).unwrap();
    live.set_buttons(0);
    live.set_port2_buttons(0);
    live.set_3d_pad(0, Some([128, 128, 0, 0]));
    live.set_analog(1, Some([128, 128, 0]));
    for machine in [&mut live, &mut restored] {
        machine.run_steps(10000).unwrap();
        assert_eq!(machine.bus().read32(0x0600B040).unwrap(), 0x600D);
    }
    assert!(restored.save_state().unwrap() == live.save_state().unwrap());
}

#[test]
fn region_and_independent_sound_cd_reset_status_execute_as_guest_commands() {
    use saturn_rust::smpc::Region;
    let mut bios = vec![0; saturn_rust::bus::BIOS_SIZE];
    for line in include_str!("fixtures/smpc-status.hex").lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        let at = usize::from_str_radix(words.next().unwrap(), 16).unwrap();
        for (i, word) in words.enumerate() {
            bios[at + i * 2..at + i * 2 + 2]
                .copy_from_slice(&u16::from_str_radix(word, 16).unwrap().to_be_bytes());
        }
    }
    for code in [1, 2, 4, 5, 6, 10, 12, 13] {
        let mut m = Machine::new();
        m.set_region(Region::try_from(code).unwrap());
        for _ in 0..2 {
            m.reset(Boot::ExternalBios(&bios)).unwrap();
            m.run_steps(10000).unwrap();
            let mut expected = Vec::new();
            for (sound, cd) in [(0x35, 0x40), (0x34, 0x40), (0x34, 0), (0x35, 0)] {
                expected.extend([u32::from(code), sound, cd, 0x10, 0]);
            }
            expected.push(0x600D);
            for (i, value) in expected.into_iter().enumerate() {
                assert_eq!(
                    m.bus().read32(0x06017000 + i as u32 * 4),
                    Ok(value),
                    "area {code}, word {i}"
                );
            }
            assert_eq!(m.cpu_state().exceptions, 0);
        }
    }
}
