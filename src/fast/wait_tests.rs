//! A wait for the CD block is held only while every iteration would repeat
//! the one that was executed and checked, and whatever the loop can read
//! releases it.
use crate::{
    Machine,
    bus::{HIGH_WRAM, Memory, Processor},
    scu::SCU,
};

const START: u32 = HIGH_WRAM + 0x100;
/// Where the loop keeps the response it read.
const OUT: u32 = HIGH_WRAM + 0x2000;
const ISSUED: u32 = START + 26;
const FOUND: u32 = START + 62;
const HANDLER: u32 = START + 0x80;
const COUNT: u32 = HIGH_WRAM + 0x2100;
const STACK_TOP: u32 = HIGH_WRAM + 0x10000;
const CD: u32 = 0x2589_0000;

/// A loop that acknowledges CMOK, issues `command`, waits for the response
/// and stores it, runs `body`, and leaves when `tail` (which ends in a
/// branch back to the loop) falls through.
fn wait_loop(command: u8, body: [u16; 4], tail: [u16; 3]) -> Vec<u16> {
    let long = |value: u32| [(value >> 16) as u16, value as u16];
    let mut code = vec![
        0xD810,                      // MOV.L @(64,PC),R8: the CD block
        0xD911,                      // MOV.L @(68,PC),R9: CR1
        0xDA11,                      // MOV.L @(68,PC),R10: OUT
        0xEB00 | u16::from(command), // MOV #command,R11
        0x4B18,                      // SHLL8 R11
        0xE0FE,                      // loop: MOV #-2,R0
        0x8184,                      // MOV.W R0,@(8,R8): acknowledge CMOK
        0x60B3,                      // MOV R11,R0
        0x8190,                      // MOV.W R0,@(0,R9): CR1
        0xE000,                      // MOV #0,R0
        0x8192,                      // MOV.W R0,@(4,R9): CR2
        0x8194,                      // MOV.W R0,@(8,R9): CR3
        0x8196,                      // MOV.W R0,@(12,R9): CR4 issues
        0x8584,                      // wait: MOV.W @(8,R8),R0: HIRQ
        0xC801,                      // TST #1,R0
        0x89FC,                      // BT wait
        0x8590,                      // MOV.W @(0,R9),R0
        0x2A01,                      // MOV.W R0,@R10
        0x8592,                      // MOV.W @(4,R9),R0
        0x81A1,                      // MOV.W R0,@(2,R10)
        0x8594,                      // MOV.W @(8,R9),R0
        0x81A2,                      // MOV.W R0,@(4,R10)
        0x8596,                      // MOV.W @(12,R9),R0: releases the response
        0x81A3,                      // MOV.W R0,@(6,R10)
    ];
    code.extend(body);
    code.extend(tail);
    code.extend([0xAFFE, 0x0009, 0x0009]); // found: BRA found
    assert_eq!(code.len(), 34);
    code.extend(long(CD));
    code.extend(long(CD + 0x18));
    code.extend(long(OUT));
    code.push(0xFE10); // the free-running timer, for MOV.W @(28,PC),R13
    code
}
/// MOV.L R0,@-R15; MOV.L @R15+,R1: stores that leave Work RAM as it was.
const STACK: [u16; 4] = [0x2F06, 0x61F6, 0x0009, 0x0009];
/// MOV.B @(0,R10),R0; CMP/EQ #status,R0; BF loop: leave at a drive status.
fn until_status(status: u8) -> [u16; 3] {
    [0x84A0, 0x8800 | u16::from(status), 0x8BE5]
}
/// No drive reports this status.
const NEVER: u8 = 0x7E;

fn machine(code: &[u16], held: bool) -> Machine {
    machine_from(code, START, held)
}
fn machine_from(code: &[u16], entry: u32, held: bool) -> Machine {
    let mut m = Machine::new();
    m.set_fast_mode(true);
    m.set_lean_cpu(true);
    let mut rom = vec![0; crate::bus::BIOS_SIZE];
    rom[0..4].copy_from_slice(&entry.to_be_bytes());
    rom[4..8].copy_from_slice(&STACK_TOP.to_be_bytes());
    // V-blank in.
    rom[0x100..0x104].copy_from_slice(&HANDLER.to_be_bytes());
    m.bus.load_bios(&rom).unwrap();
    for (i, word) in code.iter().enumerate() {
        m.bus.write16(START + 2 * i as u32, *word).unwrap();
    }
    m.cpu = crate::cpu::Cpu::power_on(&m.bus.for_cpu(Processor::Master)).unwrap();
    m.cpu_reset_vectors = [None, None];
    m.fast.wait.disabled = !held;
    // Only a change releases: the periodic check and the end of a hold
    // before each report of the block's would hide a missed one.
    m.fast.wait.unlimited = true;
    m
}

fn response(m: &Machine) -> [u16; 4] {
    std::array::from_fn(|i| m.bus.read16(OUT + 2 * i as u32).unwrap())
}

/// Run the loop held beside the loop executed. Returns both and the field
/// in which each left the loop.
fn run(
    code: &[u16],
    fields: usize,
    event: impl FnMut(usize, &mut Machine),
) -> ([Machine; 2], [Option<usize>; 2]) {
    run_from(code, START, fields, event)
}
fn run_from(
    code: &[u16],
    entry: u32,
    fields: usize,
    mut event: impl FnMut(usize, &mut Machine),
) -> ([Machine; 2], [Option<usize>; 2]) {
    let mut machines = [
        machine_from(code, entry, true),
        machine_from(code, entry, false),
    ];
    let mut found = [None; 2];
    for field in 0..fields {
        for (m, found) in machines.iter_mut().zip(&mut found) {
            event(field, m);
            m.advance_frame().unwrap();
            assert!(m.lean_tier(), "field {field}");
            if found.is_none() && (FOUND..=FOUND + 4).contains(&m.cpu_state().pc) {
                *found = Some(field);
            }
        }
        let [held, executed] = &machines;
        assert_eq!(held.clocks(), executed.clocks(), "field {field}");
        assert_eq!(executed.fast.wait.holds, 0);
    }
    (machines, found)
}

#[test]
fn a_wait_that_repeats_is_held() {
    for command in [0x00, 0x51] {
        let code = wait_loop(command, STACK, until_status(NEVER));
        let ([held, executed], found) = run(&code, 6, |_, _| ());
        assert_eq!(found, [None; 2], "command {command:#x}");
        // The same answer, with almost none of the instructions.
        assert_eq!(response(&held), response(&executed));
        assert_ne!(response(&held), [0; 4]);
        // Held once, and once more after the first periodic report raised
        // its interrupt factor.
        assert_eq!(held.fast.wait.holds, 2, "command {command:#x}");
        assert!(held.fast.wait.holding());
        assert!(
            held.cpu_state().instructions * 100 < executed.cpu_state().instructions,
            "command {command:#x}: {} of {}",
            held.cpu_state().instructions,
            executed.cpu_state().instructions
        );
        // The held master stands at the issue of its query.
        assert_eq!(held.cpu_state().pc, ISSUED);
        assert_eq!(held.cpu_state().r[15], STACK_TOP);
    }
}

#[test]
fn the_periodic_check_executes_an_iteration_and_holds_again() {
    let code = wait_loop(0x00, STACK, until_status(NEVER));
    let mut m = machine(&code, true);
    m.fast.wait.unlimited = false;
    for _ in 0..6 {
        m.advance_frame().unwrap();
    }
    // About two checks a field, one executed iteration each.
    assert!(
        (8..=16).contains(&m.fast.wait.holds),
        "{}",
        m.fast.wait.holds
    );
    assert!(
        m.cpu_state().instructions < 2000,
        "{}",
        m.cpu_state().instructions
    );
}

#[test]
fn a_held_wait_leaves_when_the_answer_changes() {
    // The cover opens: Get CD Status reports it and the loop leaves, in
    // the field in which the executed loop leaves.
    let code = counting(wait_loop(0x00, STACK, until_status(6)));
    let (machines, found) = run(&code, 8, |field, m| {
        if field == 5 {
            m.bus.cd.set_cover_open(true);
        }
    });
    let [held, executed] = &machines;
    assert_eq!(found, [Some(5); 2]);
    assert_eq!(held.fast.wait.holds, 2);
    assert!(!held.fast.wait.holding());
    assert_eq!(response(held), response(executed));
    assert_eq!(response(held)[0] >> 8, 6);
    assert_prompt(machines);
}

#[test]
fn a_held_wait_sees_a_new_interrupt_factor() {
    // The loop leaves when the CD block raises a factor it had cleared.
    // MOV.W @(8,R8),R0; TST #0x40,R0; NOP; BT loop
    let mut code = counting(wait_loop(0x00, STACK, [0xC840, 0x0009, 0x89E5]));
    code[24 + 2] = 0x8584;
    let (machines, found) = run(&code, 8, |field, m| match field {
        0 => m.bus.cd.write16(crate::cd::REGISTERS + 8, 0).unwrap(),
        5 => m.bus.cd.raise_for_test(0x40),
        _ => (),
    });
    assert_eq!(found, [Some(5); 2]);
    assert!(machines[0].fast.wait.holds >= 1);
    assert_prompt(machines);
}

#[test]
fn an_iteration_in_which_the_block_changed_is_not_taken_as_repeating() {
    // The number of queries issued when the wait is first held, with
    // `event` at the start of the first recorded iteration.
    let issues_to_hold = |event: fn(&mut Machine)| {
        let code = wait_loop(0x00, STACK, until_status(NEVER));
        let mut m = machine(&code, true);
        m.fast.wait.on_record = Some(event);
        m.advance_frame().unwrap();
        assert!(m.fast.wait.on_record.is_none());
        m.fast.wait.first_hold.unwrap()
    };
    let undisturbed = issues_to_hold(|_| ());
    // An event of the block's within the recorded iteration: the loop
    // came back the same, but may not have looked since. One more
    // iteration is executed before the wait is held.
    assert_eq!(
        issues_to_hold(|m| m.bus.cd.edge_for_test()),
        undisturbed + 1
    );
}

#[test]
fn a_held_wait_sees_a_store_by_the_other_cpu() {
    // The loop leaves when a longword of Work RAM it reads is set.
    // MOV.L @(8,R10),R0; TST R0,R0; BT loop
    let code = counting(wait_loop(0x00, STACK, [0x50A2, 0x2008, 0x89E5]));
    let (machines, found) = run(&code, 8, |field, m| {
        if field == 5 {
            let mut slave = m.bus.for_cpu(Processor::Slave);
            slave.write32(OUT + 8, 1).unwrap();
        }
    });
    assert_eq!(found, [Some(5); 2]);
    assert!(machines[0].fast.wait.holds >= 1);
    assert_prompt(machines);
}

#[test]
fn a_held_wait_sees_the_timer_flag() {
    // The loop also reads FTCSR and leaves at the overflow flag.
    let body = [0x9D0E, 0x84D1, 0x0009, 0x0009]; // MOV.W @(28,PC),R13; MOV.B @(1,R13),R0
    let tail = [0xC802, 0x0009, 0x89E5]; // TST #2,R0; NOP; BT loop
    let ([held, _], found) = run(&wait_loop(0x00, body, tail), 6, |_, _| ());
    assert!(found[0].is_some());
    assert_eq!(found[0], found[1]);
    assert!(held.fast.wait.holds >= 1);
}

#[test]
fn an_interrupt_releases_a_held_wait() {
    // V-blank in is enabled and its handler counts: every one is taken,
    // and the wait is held again after each.
    let mut code = wait_loop(0x00, STACK, until_status(NEVER));
    // The handler, at HANDLER.
    code.resize(0x80 / 2, 0x0009);
    code.extend([
        0x2F06, // MOV.L R0,@-R15
        0x2F16, // MOV.L R1,@-R15
        0xD103, // MOV.L @(12,PC),R1
        0x6012, // MOV.L @R1,R0
        0x7001, // ADD #1,R0
        0x2102, // MOV.L R0,@R1
        0x61F6, // MOV.L @R15+,R1
        0x60F6, // MOV.L @R15+,R0
        0x002B, // RTE
        0x0009,
        (COUNT >> 16) as u16,
        COUNT as u16,
    ]);
    // The entry selects the SCU's vectors, as the BIOS does, lowers the
    // interrupt mask and jumps to the loop.
    code.resize(0xC0 / 2, 0x0009);
    code.extend([
        0x9108, // MOV.W @(16,PC),R1: ICR
        0xE001, // MOV #1,R0
        0x2101, // MOV.W R0,@R1
        0xE000, // MOV #0,R0
        0x400E, // LDC R0,SR
        0xD001, // MOV.L @(4,PC),R0
        0x402B, // JMP @R0
        0x0009,
        (START >> 16) as u16,
        START as u16,
        0xFEE0,
    ]);
    let ([held, executed], _) = run_from(&code, START + 0xC0, 8, |field, m| {
        if field == 0 {
            m.bus.scu.write32(SCU + 0xA0, 0xBFFE).unwrap();
        }
    });
    let count = |m: &Machine| m.bus.read32(COUNT).unwrap();
    assert_eq!(count(&held), count(&executed));
    assert!(count(&held) >= 7, "{}", count(&held));
    assert!(held.fast.wait.holds >= 7, "{}", held.fast.wait.holds);
    assert!(held.cpu_state().instructions * 20 < executed.cpu_state().instructions);
}

#[test]
fn a_wait_that_does_not_repeat_is_executed() {
    for (body, why) in [
        // MOV.L @(8,R10),R1; ADD #1,R1; MOV.L R1,@(8,R10); MOV #0,R1:
        // every register returns, Work RAM does not.
        ([0x51A2, 0x7101, 0x1A12, 0xE100], "a count in Work RAM"),
        // ADD #1,R12: a register does not return.
        ([0x7C01, 0x0009, 0x0009, 0x0009], "a count in a register"),
        // MOV.W @(28,PC),R13; MOV.B @(2,R13),R0: the timer's counter.
        (
            [0x9D0E, 0x84D2, 0x0009, 0x0009],
            "a device a wait may not read",
        ),
        // MOV.W @(28,PC),R13; MOV.B @(6,R13),R0; MOV.B R0,@(6,R13): TCR.
        (
            [0x9D0E, 0x84D6, 0x80D6, 0x0009],
            "a device a wait may not write",
        ),
    ] {
        let code = wait_loop(0x00, body, until_status(NEVER));
        let ([held, executed], _) = run(&code, 4, |_, _| ());
        assert_eq!(held.fast.wait.holds, 0, "{why}");
        // Nothing was held, so nothing differs.
        assert!(held.cpu == executed.cpu, "{why}");
        assert_eq!(held.fast.time, executed.fast.time, "{why}");
    }
    // Only the two queries proven to change nothing are accepted: not Get
    // Hardware Info, harmless as it is.
    let code = wait_loop(0x01, STACK, until_status(NEVER));
    let ([held, executed], _) = run(&code, 4, |_, _| ());
    assert_eq!(held.fast.wait.holds, 0);
    assert!(held.cpu == executed.cpu);
}

#[test]
fn the_record_accounts_for_every_write() {
    let mut m = machine(&[], true);
    let cell = HIGH_WRAM + 0x3000;
    let store = |m: &mut Machine, processor, value| {
        m.bus.for_cpu(processor).write32(cell, value).unwrap();
    };
    let master = Processor::Master;
    // Changed and restored.
    m.bus.begin_wait_log();
    store(&mut m, master, 5);
    store(&mut m, master, 0);
    assert!(m.bus.wait_log_unchanged(2, 0));
    // Changed.
    m.bus.begin_wait_log();
    store(&mut m, master, 5);
    assert!(!m.bus.wait_log_unchanged(1, 0));
    // The first record of a longword holds what it must return to.
    m.bus.begin_wait_log();
    store(&mut m, master, 6);
    store(&mut m, master, 7);
    store(&mut m, master, 6);
    assert!(!m.bus.wait_log_unchanged(3, 0));
    store(&mut m, master, 5);
    assert!(m.bus.wait_log_unchanged(4, 0));
    // A store by anyone else is not in the record, whatever it wrote.
    m.bus.begin_wait_log();
    store(&mut m, Processor::Slave, 5);
    assert!(!m.bus.wait_log_unchanged(1, 0));
    // A CD block write counts as a write and as a host access.
    m.bus.begin_wait_log();
    m.bus.for_cpu(master).write16(CD + 8, 0xFFFE).unwrap();
    assert!(m.bus.wait_log_unchanged(1, 1));
    assert!(!m.bus.wait_log_unchanged(1, 0));
    // A read of anything but the block's registers and the timer status.
    m.bus.begin_wait_log();
    m.bus.for_cpu(master).read16(CD + 8).unwrap();
    m.bus.for_cpu(master).read8(0xFFFF_FE11).unwrap();
    assert!(m.bus.wait_log_unchanged(0, 0));
    m.bus.for_cpu(master).read8(0xFFFF_FE12).unwrap();
    assert!(!m.bus.wait_log_unchanged(0, 0));
    // The response registers answer the loop's command only until a
    // report of the block's own replaces a released response.
    let read = |m: &mut Machine, register| {
        m.bus.begin_wait_log();
        m.bus.for_cpu(master).read16(CD + register).unwrap();
        !m.bus.wait_log_foreign()
    };
    assert!(!read(&mut m, 0x18) && !read(&mut m, 0x24));
    for register in [0x18, 0x1C, 0x20, 0x24] {
        m.bus.for_cpu(master).write16(CD + register, 0).unwrap();
    }
    m.bus.cd.advance(2000);
    assert!(read(&mut m, 0x18) && read(&mut m, 0x1C) && read(&mut m, 0x20));
    assert!(read(&mut m, 0x24));
    // Released, and still the response.
    assert!(read(&mut m, 0x18) && read(&mut m, 0x24));
    m.bus.cd.advance(1 << 19);
    assert!(!read(&mut m, 0x18) && !read(&mut m, 0x24));
    m.bus.end_wait_log();
    assert!(!m.bus.wait_log_unchanged(0, 0));
}

#[test]
fn the_exact_scheduler_takes_over_a_held_wait() {
    // Leaving relaxed playback releases the master with its query issued.
    let code = wait_loop(0x00, STACK, until_status(6));
    let mut m = machine(&code, true);
    for _ in 0..3 {
        m.advance_frame().unwrap();
    }
    assert!(m.fast.wait.holding());
    m.set_fast_mode(false);
    m.advance_frame().unwrap();
    assert!(!m.fast.wait.holding() && !m.fast.wait.recording());
    m.bus.cd.set_cover_open(true);
    m.advance_frame().unwrap();
    assert!((FOUND..FOUND + 4).contains(&m.cpu_state().pc));
    assert_eq!(response(&m)[0] >> 8, 6);
    // And a reset forgets the wait.
    let mut m = machine(&code, true);
    for _ in 0..3 {
        m.advance_frame().unwrap();
    }
    assert!(m.fast.wait.holding());
    m.fast.reset();
    assert!(!m.fast.wait.holding());
}

/// The loop of `wait_loop`, counting in R1 once it has left: the count
/// tells when it left to within two instructions.
fn counting(mut code: Vec<u16>) -> Vec<u16> {
    code[31] = 0x7101; // found: ADD #1,R1
    code[32] = 0xAFFD; // BRA found
    code[33] = 0x0009;
    code
}
/// How much later the held loop left than the executed one, in
/// milliseconds of guest time.
fn lag([held, executed]: [Machine; 2]) -> f64 {
    let count = |m: &Machine| f64::from(m.cpu_state().r[1]);
    let before = count(&executed);
    let mut probe = executed;
    probe.advance_frame().unwrap();
    (before - count(&held)) / (count(&probe) - before) * 1000.0 / 59.94
}

/// The held loop left within an iteration of the executed one: a change
/// releases the hold at once, and the held master is a part of an
/// iteration from where execution would be.
fn assert_prompt(machines: [Machine; 2]) {
    let lag = lag(machines);
    assert!(lag.abs() < 0.1, "{lag} ms");
}

fn play_audio(m: &mut Machine, sectors: u16, phase: u32, factors: u16) {
    let data = vec![0u8; 2352 * 600];
    let media = crate::media::Media::cue(
        "FILE \"a.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n",
        &[("a.bin", &data)],
    )
    .unwrap();
    m.mount_media(media);
    m.bus.cd.advance(phase);
    let registers = crate::cd::REGISTERS;
    m.bus.cd.write16(registers + 8, 0).unwrap();
    // Factors an earlier command left set and the guest never acknowledged.
    m.bus.cd.raise_for_test(factors);
    // Play from FAD 150.
    for (offset, word) in [(0x18, 0x1080), (0x1C, 150), (0x20, 0x0080), (0x24, sectors)] {
        m.bus.cd.write16(registers + offset, word).unwrap();
    }
    m.bus.cd.advance(1075);
    m.bus.cd.read16(registers + 0x24).unwrap();
}

#[test]
fn a_held_wait_follows_cd_audio_to_a_position_and_to_its_end() {
    // Independent review of #372: the position of CD audio and the end of
    // its range changed with no event, and a held wait saw them up to
    // 12 ms late, or never without the periodic check.
    for phase in [0, 60_000, 120_000, 180_000, 240_000, 300_000] {
        // MOV.W @(6,R10),R0; ADD #-128,R0; CMP/EQ #42,R0; BF loop: leave at
        // FAD 170.
        let position = counting(wait_loop(
            0x00,
            [0x85A3, 0x7080, 0x0009, 0x0009],
            [0x0009, 0x8800 | (170 - 128), 0x8BE5],
        ));
        // Leave when the drive pauses at the end of 20 sectors, with the
        // end of play (PEND) clear before or left set.
        let end = counting(wait_loop(0x00, STACK, until_status(1)));
        for (code, sectors, factors) in [(&position, 400, 0), (&end, 20, 0), (&end, 20, 0x10)] {
            let (machines, found) = run(code, 24, |field, m| {
                if field == 0 {
                    play_audio(m, sectors, phase, factors);
                }
            });
            assert!(found[0].is_some() && found[0] == found[1], "{found:?}");
            // Held between the sectors.
            assert!(machines[0].fast.wait.holds >= 16);
            assert_prompt(machines);
        }
    }
}

#[test]
fn a_wait_is_not_held_while_an_scu_dma_can_start() {
    // Independent review of #372: a transfer armed on a start factor
    // writes Work RAM without the count of writes a held wait watches.
    // V-blank in copies a VDP1 VRAM longword to the longword the loop
    // polls; the slave sets the source in field 5.
    let code = counting(wait_loop(0x00, STACK, [0x50A2, 0x2008, 0x89E5]));
    let (machines, found) = run(&code, 8, |field, m| match field {
        0 => {
            for (register, value) in [
                (0, 0x05C0_0000),
                (4, OUT + 8),
                (8, 4),
                (12, 0x102),
                (20, 0),
                (16, 0x100),
            ] {
                m.bus.scu.write32(SCU + register, value).unwrap();
            }
        }
        5 => {
            let mut slave = m.bus.for_cpu(Processor::Slave);
            slave.write32(0x25C0_0000, 1).unwrap();
        }
        _ => (),
    });
    assert_eq!(found, [Some(5); 2]);
    assert_eq!(machines[0].fast.wait.holds, 0);
    assert!(machines[0].cpu == machines[1].cpu);
}

#[test]
fn a_held_wait_reads_the_periodic_report_it_waits_for() {
    // Independent review of #372: the block writes a periodic report to
    // CR1 to CR4 only between a response's release and the next command,
    // where a master held at the issue never stands. The loop issues Get
    // CD Status, reads the response, counts down and reads CR1 again, and
    // leaves when it holds a periodic report (bit 5 of the status). A
    // hold ends before a report is due, at an arbitrary phase of the
    // loop, and the report falls in the countdown as it can for the
    // executed loop.
    // MOV #n,R1; DT R1; BF -1; MOV.W @(0,R9),R0; SWAP.B R0,R0; TST #0x20,R0; BT loop
    let mut holds = 0;
    for n in [100, 80, 60] {
        let code = wait_loop(
            0x00,
            [0xE100 | n, 0x4110, 0x8BFD, 0x8590],
            [0x6008, 0xC820, 0x89E5],
        );
        let ([held, _], found) = run(&code, 30, |field, m| {
            if field == 0 {
                m.fast.wait.unlimited = false;
            }
        });
        assert!(
            found[0].is_some() && found[1].is_some(),
            "countdown {n}: {found:?}"
        );
        holds += held.fast.wait.holds;
    }
    assert!(holds > 0);
}

#[test]
fn a_restored_state_continues_a_wait_as_the_saved_machine_does() {
    // A hold shifts the phase of the guest's poll, so the wait is saved
    // with the machine: recognising, recording and holding continue
    // field for field, to the field in which the loop leaves.
    let code = counting(wait_loop(0x00, STACK, until_status(6)));
    let mut rom = vec![0; crate::bus::BIOS_SIZE];
    rom[0..4].copy_from_slice(&START.to_be_bytes());
    rom[4..8].copy_from_slice(&STACK_TOP.to_be_bytes());
    let mut m = Machine::new();
    m.set_fast_mode(true);
    m.set_lean_cpu(true);
    m.reset(crate::Boot::ExternalBios(&rom)).unwrap();
    for (i, word) in code.iter().enumerate() {
        m.bus.write16(START + 2 * i as u32, *word).unwrap();
    }
    let (mut holding, mut left, mut recording) = (0, None, None);
    for field in 0..40 {
        if field == 30 {
            m.bus.cd.set_cover_open(true);
        }
        holding += usize::from(m.fast.wait.holding());
        let saved = m.save_state().unwrap();
        let mut restored = m.prepare_state(&saved).unwrap();
        assert_eq!(restored.fast.wait.holding(), m.fast.wait.holding());
        assert_eq!(restored.fast.wait.recording(), m.fast.wait.recording());
        if m.fast.wait.recording() {
            recording = Some(saved);
        }
        m.advance_frame().unwrap();
        restored.advance_frame().unwrap();
        assert!(m.lean_tier());
        assert_eq!(m.cpu_state(), restored.cpu_state(), "field {field}");
        // Every saved byte. (Once the loop has left, a test build also
        // saves how often the counting loop after it was applied without
        // executing, which a restored machine learns again.)
        assert!(
            left.is_some() || m.save_state().unwrap() == restored.save_state().unwrap(),
            "field {field}"
        );
        if left.is_none() && (FOUND..=FOUND + 4).contains(&m.cpu_state().pc) {
            left = Some(field);
        }
    }
    assert!(holding >= 20, "{holding}");
    assert!(m.fast.wait.holds >= 20, "{}", m.fast.wait.holds);
    assert_eq!(left, Some(30));

    // A record with nothing recording, a record that names anything but
    // Work RAM, and a hold without end are not states this build leaves.
    crate::state::assert_rejected_machine(&m, |bad| bad.bus.wait_log_for_test(0));
    let recording = m.prepare_state(&recording.unwrap()).unwrap();
    let cell = 0x7FFF_FFFE;
    crate::state::assert_rejected_machine(&recording, |bad| bad.bus.wait_log_for_test(cell));
    let mut held = Machine::new();
    held.set_fast_mode(true);
    held.set_lean_cpu(true);
    held.reset(crate::Boot::ExternalBios(&rom)).unwrap();
    for (i, word) in wait_loop(0x00, STACK, until_status(NEVER))
        .iter()
        .enumerate()
    {
        held.bus.write16(START + 2 * i as u32, *word).unwrap();
    }
    while !held.fast.wait.holding() {
        held.advance_frame().unwrap();
    }
    crate::state::assert_rejected_machine(&held, |bad| bad.fast.wait.hold_for_test(u64::MAX));
}
