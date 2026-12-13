//! Independent original master/slave guest evidence for SH7604 §§5/7/14.
use saturn_rust::{
    Boot, Machine,
    bus::{BIOS_SIZE, Memory},
};
fn rom() -> Vec<u8> {
    let mut rom = vec![0; BIOS_SIZE];
    for line in include_str!("fixtures/standby.hex")
        .lines()
        .filter(|s| !s.starts_with('#') && !s.is_empty())
    {
        let mut words = line.split_whitespace();
        let mut a = usize::from_str_radix(words.next().unwrap(), 16).unwrap();
        for word in words {
            rom[a..a + 2].copy_from_slice(&u16::from_str_radix(word, 16).unwrap().to_be_bytes());
            a += 2;
        }
    }
    rom
}
#[test]
fn guest_standby_halts_local_peripherals_until_timed_nmi_wake() {
    let mut m = Machine::new();
    let mut previous = None;
    for _ in 0..2 {
        m.reset(Boot::ExternalBios(&rom())).unwrap();
        while m.cpu_state().status != saturn_rust::cpu::CpuStatus::Sleeping {
            assert!(m.clocks() < 3000);
            m.step().unwrap();
        }
        assert_eq!(m.cpu_state().pc, 0x1002);
        let retired = m.cpu_state().instructions;
        // Until the NMI settling interval ends the CPU and FRT do not advance.
        let sleep_time = m.clocks();
        for _ in 0..60 {
            m.step().unwrap();
            assert_eq!(m.cpu_state().instructions, retired);
            assert_eq!(m.bus().read8(0xfffffe12).unwrap(), 0);
            assert_eq!(m.bus().read8(0xfffffe13).unwrap(), 0);
        }
        m.run_steps(1000).unwrap();
        assert!(m.clocks() >= sleep_time + 512);
        let expected = [0x1002, 0xf0, 0xffffffc8, 0xffffffff, 0x600d];
        for (i, value) in expected.into_iter().enumerate() {
            assert_eq!(
                m.bus().read32(0x0600d000 + i as u32 * 4).unwrap(),
                value,
                "mailbox {i}"
            );
        }
        assert_eq!(m.cpu_state().exceptions, 1);
        assert_eq!(m.cpu_state().last_exception.as_ref().unwrap().vector, 11);
        assert_eq!(m.cpu_state().r[15], 0x06100000);
        let trace = (m.cpu_state().clone(), m.clocks());
        if let Some(previous) = previous {
            assert_eq!(trace, previous);
        }
        previous = Some(trace);
    }
}

#[test]
fn master_can_wake_from_rom_while_work_ram_is_in_self_refresh() {
    // Original prelude at 0x100. Select CS3 SDRAM, enter self-refresh
    // and run the fixture's SMPC request and standby code from CS0.
    let mut image = rom();
    image[..4].copy_from_slice(&0x100u32.to_be_bytes());
    let prelude: &[u16] = &[
        0xD107, 0xD208, 0x2122, // MOV.L BCR1,R1 / config,R2 / R2,@R1
        0x710C, 0xD207, 0xD308, // ADD #12,R1 (MCR) / enter,R2 / exit,R3
        0x2122, 0xA077, 0x0009, // MOV.L R2,@R1 / BRA 0x200 / NOP
    ];
    for (i, word) in prelude.iter().enumerate() {
        image[0x100 + 2 * i..][..2].copy_from_slice(&word.to_be_bytes());
    }
    for (i, long) in [0xFFFF_FFE0u32, 0xA55A_0001, 0xA55A_004C, 0xA55A_0048]
        .iter()
        .enumerate()
    {
        image[0x120 + 4 * i..][..4].copy_from_slice(&long.to_be_bytes());
    }
    // NMI handler exits self-refresh and publishes a marker. It cannot
    // depend on stack data held in an unavailable SDRAM chip.
    let handler: &[u16] = &[
        0xD102, 0x2132, 0xE02A, 0x2802, // MCR,R1 / R3,@R1 / #42,R0 / R0,@R8
        0xAFFE, 0x0009, 0xFFFF, 0xFFEC, // BRA . / NOP / MCR
    ];
    for (i, word) in handler.iter().enumerate() {
        image[0x1800 + 2 * i..][..2].copy_from_slice(&word.to_be_bytes());
    }
    for sp in [0x0610_0000u32, 0x0030_0000] {
        image[4..8].copy_from_slice(&sp.to_be_bytes());
        let mut m = Machine::new();
        m.reset(Boot::ExternalBios(&image)).unwrap();
        m.run_steps(1000).unwrap();
        assert_eq!(m.bus().read32(0x0600_D000), Ok(42));
        assert_eq!(m.cpu_state().exceptions, 1);
        assert_eq!(m.cpu_state().r[15], sp - 8);
        let expected = if sp == 0x0610_0000 {
            [0, 0]
        } else {
            [0x1002, 0xf0]
        };
        assert_eq!(
            [
                m.bus().read32(sp - 8).unwrap(),
                m.bus().read32(sp - 4).unwrap()
            ],
            expected
        );
    }
}
