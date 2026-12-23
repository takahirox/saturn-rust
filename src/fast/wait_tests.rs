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
    // Only a change releases: the periodic check would hide a missed one.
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
            if found.is_none() && (FOUND..FOUND + 4).contains(&m.cpu_state().pc) {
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
    let code = wait_loop(0x00, STACK, until_status(6));
    let ([held, executed], found) = run(&code, 8, |field, m| {
        if field == 5 {
            m.bus.cd.set_cover_open(true);
        }
    });
    assert_eq!(found, [Some(5); 2]);
    assert_eq!(held.fast.wait.holds, 2);
    assert!(!held.fast.wait.holding());
    assert_eq!(response(&held), response(&executed));
    assert_eq!(response(&held)[0] >> 8, 6);
}

#[test]
fn a_held_wait_sees_a_new_interrupt_factor() {
    // The loop leaves when the CD block raises a factor it had cleared.
    // MOV.W @(8,R8),R0; TST #0x40,R0; NOP; BT loop
    let mut code = wait_loop(0x00, STACK, [0xC840, 0x0009, 0x89E5]);
    code[24 + 2] = 0x8584;
    let ([held, _], found) = run(&code, 8, |field, m| match field {
        0 => m.bus.cd.write16(crate::cd::REGISTERS + 8, 0).unwrap(),
        5 => m.bus.cd.raise_for_test(0x40),
        _ => (),
    });
    assert_eq!(found, [Some(5); 2]);
    assert!(held.fast.wait.holds >= 1);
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
    let code = wait_loop(0x00, STACK, [0x50A2, 0x2008, 0x89E5]);
    let ([held, _], found) = run(&code, 8, |field, m| {
        if field == 5 {
            let mut slave = m.bus.for_cpu(Processor::Slave);
            slave.write32(OUT + 8, 1).unwrap();
        }
    });
    assert_eq!(found, [Some(5); 2]);
    assert!(held.fast.wait.holds >= 1);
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
