//! Counted polling loops applied without executing them must leave what
//! executing them leaves: every register, counter and clock, every field.
use crate::{
    Machine,
    bus::{HIGH_WRAM, Memory, Processor},
};

const START: u32 = HIGH_WRAM + 0x100;
pub(super) const FLAG: u32 = HIGH_WRAM + 0x2000;
const HIRQ: u32 = 0x2589_0008;
const FOUND: u32 = START + 40;
const TIMED_OUT: u32 = START + 28;

/// A wait for `mask` in the word at `address`, counting R3 up to `limit`:
/// the loop SBL's CD driver waits for a command's acknowledgement with.
pub(super) fn wait_loop(address: u32, mask: u8, limit: u32, body: [u16; 3]) -> Vec<u16> {
    let long = |value: u32| [(value >> 16) as u16, value as u16];
    let mut code = vec![
        0xD607,                   // MOV.L @(28,PC),R6
        0xD708,                   // MOV.L @(32,PC),R7
        0xE400 | u16::from(mask), // MOV #mask,R4
        0xE300,                   // MOV #0,R3
        0x6161,                   // loop: MOV.W @R6,R1
    ];
    code.extend(body); // EXTU.W R1,R2; MOV R2,R1; AND R4,R1
    code.extend([
        0x2118, // TST R1,R1
        0x8D01, // BT/S count
        0x7301, // ADD #1,R3
        0xA007, // BRA found
        0x3377, // count: CMP/GT R7,R3
        0x8BF5, // BF loop
        0xAFFE, // timed out: BRA timed out
        0x0009,
    ]);
    code.extend(long(address));
    code.extend(long(limit));
    code.extend([0xAFFE, 0x0009]); // found: BRA found
    code
}
pub(super) const BODY: [u16; 3] = [0x621D, 0x6123, 0x2149];

pub(super) fn machine(code: &[u16], executed: bool) -> Machine {
    let mut m = Machine::new();
    m.set_fast_mode(true);
    m.set_lean_cpu(true);
    let mut rom = vec![0; crate::bus::BIOS_SIZE];
    rom[0..4].copy_from_slice(&START.to_be_bytes());
    rom[4..8].copy_from_slice(&(HIGH_WRAM + 0x10000).to_be_bytes());
    m.bus.load_bios(&rom).unwrap();
    for (i, word) in code.iter().enumerate() {
        m.bus.write16(START + 2 * i as u32, *word).unwrap();
    }
    m.cpu = crate::cpu::Cpu::power_on(&m.bus.for_cpu(Processor::Master)).unwrap();
    m.cpu_reset_vectors = [None, None];
    m.fast.no_poll_repeat = executed;
    m
}

/// Run a machine that applies iterations beside one that executes them.
fn compare(code: &[u16], fields: usize, mut event: impl FnMut(usize, &mut Machine)) -> Machine {
    let (mut applied, mut executed) = (machine(code, false), machine(code, true));
    for field in 0..fields {
        for m in [&mut applied, &mut executed] {
            event(field, m);
            m.advance_frame().unwrap();
        }
        assert!(applied.lean_tier(), "field {field}");
        assert!(applied.cpu == executed.cpu, "master, field {field}");
        assert!(applied.slave == executed.slave, "slave, field {field}");
        assert_eq!(applied.clocks(), executed.clocks(), "field {field}");
        for processor in [Processor::Master, Processor::Slave] {
            assert_eq!(
                applied.bus.instruction_epoch(processor),
                executed.bus.instruction_epoch(processor),
                "field {field}"
            );
            assert_eq!(
                applied.bus.for_cpu(processor).poll_accesses(),
                executed.bus.for_cpu(processor).poll_accesses(),
                "field {field}"
            );
            // What the next access's clocks depend on.
            assert_eq!(
                applied.bus.for_cpu(processor).poll_held(),
                executed.bus.for_cpu(processor).poll_held(),
                "field {field}"
            );
            assert_eq!(
                applied.bus.for_cpu(processor).poll_timing(),
                executed.bus.for_cpu(processor).poll_timing(),
                "field {field}"
            );
        }
        assert_eq!(applied.fast.time, executed.fast.time, "field {field}");
        // The idle rule sees the loop as if its iterations had run.
        assert!(applied.fast.idle == executed.fast.idle, "field {field}");
        assert_eq!(
            applied.fast.lean_loop, executed.fast.lean_loop,
            "field {field}"
        );
    }
    assert_eq!(executed.fast.poll_repeats, 0);
    applied
}

#[test]
fn a_wait_on_work_ram_is_applied_until_the_flag_appears() {
    let code = wait_loop(FLAG, 1, 0x0FFF_FFFF, BODY);
    let m = compare(&code, 6, |field, m| {
        if field == 4 {
            m.bus.write16(FLAG, 1).unwrap();
        }
    });
    assert_eq!(m.cpu_state().pc & !3, FOUND & !3);
    // Almost every iteration of four fields.
    let iterations = u64::from(m.cpu_state().r[3]);
    assert!(
        m.fast.poll_repeats > iterations * 3 / 4,
        "{}",
        m.fast.poll_repeats
    );
}

#[test]
fn a_wait_stops_at_its_time_out_within_a_slice() {
    for limit in [5, 6, 7, 100, 1000, 1001, 1002, 1003, 30_000] {
        let m = compare(&wait_loop(FLAG, 1, limit, BODY), 2, |_, _| ());
        assert_eq!(m.cpu_state().r[3], limit + 1, "limit {limit}");
        assert!((TIMED_OUT..TIMED_OUT + 4).contains(&m.cpu_state().pc));
        if limit >= 100 {
            assert!(m.fast.poll_repeats > u64::from(limit) / 2, "limit {limit}");
        }
    }
}

#[test]
fn a_wait_on_the_cd_block_interrupt_register_is_applied() {
    let hirq = machine(&[], true).bus.read16(HIRQ).unwrap();
    let clear = (0..7)
        .find(|bit| hirq & (1 << bit) == 0)
        .expect("a clear HIRQ bit");
    let m = compare(
        &wait_loop(HIRQ, 1 << clear, 0x0FFF_FFFF, BODY),
        4,
        |_, _| (),
    );
    let iterations = u64::from(m.cpu_state().r[3]);
    assert!(iterations > 1000);
    assert!(
        m.fast.poll_repeats > iterations * 3 / 4,
        "{}",
        m.fast.poll_repeats
    );
}

#[test]
fn a_loop_the_trace_cannot_account_for_is_executed() {
    // The counter reaches another register; the operand is a device whose
    // read is not known to change nothing; the loop stores.
    for (address, body) in [
        (FLAG, [0x6533, 0x6123, 0x2149]), // MOV R3,R5 for EXTU.W
        (HIRQ + 0x10, BODY),              // CR1
        (FLAG, [0x621D, 0x2632, 0x2149]), // MOV.L R3,@R6 for MOV R2,R1
    ] {
        let m = compare(&wait_loop(address, 0, 20_000, body), 2, |_, _| ());
        assert_eq!(m.fast.poll_repeats, 0, "{address:x} {body:x?}");
        assert_eq!(m.cpu_state().r[3], 20_001);
    }
}

#[test]
fn a_changed_operand_or_instruction_ends_the_known_loop() {
    // Another mask bit appears, then the loop's own code changes: each is
    // seen at the next head, where the loop is traced again or refused.
    let m = compare(
        &wait_loop(FLAG, 1, 0x0FFF_FFFF, BODY),
        8,
        |field, m| match field {
            2 => m.bus.write16(FLAG, 0x40).unwrap(),
            4 => m.bus.write16(START + 12, 0x6023).unwrap(), // MOV R2,R0
            6 => m.bus.write16(START + 12, 0x6123).unwrap(),
            _ => (),
        },
    );
    assert!(m.fast.poll_repeats > 1000);
}

#[test]
fn a_known_loop_entered_with_a_cold_line_charges_its_refill() {
    // A delay loop whose closing branch starts an instruction line, and
    // code 4096 bytes on that takes both of the loop's lines before each
    // pass. The first head of a pass is reached by a branch that paid for
    // its line, which the iterations after it do not.
    let far = START + 0x1000;
    let mut code = vec![0xE364]; // MOV #100,R3
    code.extend([0x0009; 6]);
    code.extend([
        0x4310, // loop: DT R3
        0x8BFD, // BF loop
        0xA7F5, // BRA far
        0x0009,
    ]);
    let m = compare(&code, 3, |field, m| {
        if field == 0 {
            let back = [
                0xD001,
                0x402B,
                0x0009,
                0x0009,
                (START >> 16) as u16,
                START as u16,
            ];
            for (i, word) in [0x0009; 16].into_iter().chain(back).enumerate() {
                m.bus.write16(far + 2 * i as u32, word).unwrap();
            }
        }
    });
    assert!(m.fast.poll_repeats > 10_000, "{}", m.fast.poll_repeats);
}

#[test]
fn applied_iterations_occupy_the_buses_as_executed_ones() {
    // Devices advance after both CPUs' slices: until then every access
    // adds to the time its bus stays occupied, which the slave's accesses
    // and the next slice's turnaround see.
    let hirq = machine(&[], true).bus.read16(HIRQ).unwrap();
    let clear = (0..7)
        .find(|bit| hirq & (1 << bit) == 0)
        .expect("a clear HIRQ bit");
    let code = wait_loop(HIRQ, 1 << clear, 0x0FFF_FFFF, BODY);
    let (mut applied, mut executed) = (machine(&code, false), machine(&code, true));
    for m in [&mut applied, &mut executed] {
        m.advance_frame().unwrap();
    }
    let before = applied.fast.poll_repeats;
    for m in [&mut applied, &mut executed] {
        let end = m.bus.main_clocks + u64::from(m.bus.fast_main_span(super::SLICE));
        m.fast_run_cpu(Processor::Master, end).unwrap();
    }
    assert!(applied.fast.poll_repeats > before);
    assert!(applied.cpu == executed.cpu);
    let (applied, executed) = (
        applied.bus.for_cpu(Processor::Master),
        executed.bus.for_cpu(Processor::Master),
    );
    assert!(executed.poll_held().iter().all(Option::is_some));
    assert_eq!(applied.poll_held(), executed.poll_held());
    assert_eq!(applied.poll_timing(), executed.poll_timing());
}

#[test]
fn a_known_loop_leaves_the_idle_rule_its_record_of_the_loop_head() {
    // A counted delay, then a wait on a flag with no counter, which the
    // idle rule ends once its head repeats. The rule records a head only
    // from the second iteration of a loop that follows another one, so
    // the delay, entered again as a known loop, must count as that other
    // loop, or the wait after it idles an iteration early.
    let far = START + 0x1000;
    let long = |value: u32| [(value >> 16) as u16, value as u16];
    let mut code = vec![
        0xD604, // MOV.L @(16,PC),R6
        0xD505, // MOV.L @(20,PC),R5
        0xE364, // again: MOV #100,R3
        0x4310, // delay: DT R3
        0x8BFD, // BF delay
        0x6160, // wait: MOV.B @R6,R1
        0x2118, // TST R1,R1
        0x89FC, // BT wait
        0x452B, // JMP @R5
        0x0009,
    ];
    code.extend(long(FLAG));
    code.extend(long(far));
    let m = compare(&code, 4, |field, m| {
        if field == 0 {
            let back = [0xD001, 0x402B, 0x0009, 0x0009];
            for (i, word) in back.into_iter().chain(long(START + 4)).enumerate() {
                m.bus.write16(far + 2 * i as u32, word).unwrap();
            }
        }
        if matches!(field, 1 | 2) {
            m.bus.write8(FLAG, u8::from(field == 1)).unwrap();
        }
    });
    assert!(m.fast.poll_repeats > 1000, "{}", m.fast.poll_repeats);
}

#[test]
fn a_counter_comparison_no_branch_reads_leaves_its_flag() {
    // The loop closes with BRA, so T at its head is CMP/GT's result,
    // which changes when the counter passes the limit.
    let long = |value: u32| [(value >> 16) as u16, value as u16];
    for limit in [49_890, 49_900, 49_910] {
        let mut code = vec![
            0xD607, // MOV.L @(28,PC),R6
            0xD708, // MOV.L @(32,PC),R7
            0xE300, // MOV #0,R3
            0x6161, // loop: MOV.W @R6,R1
            0x2118, // TST R1,R1
            0x8B04, // BF found
            0x7301, // ADD #1,R3
            0x3377, // CMP/GT R7,R3
            0xAFF9, // BRA loop
            0x0009, 0x0009, 0xAFFE, // found: BRA found
            0x0009, 0x0009, 0x0009, 0x0009,
        ];
        code.extend(long(FLAG));
        code.extend(long(limit));
        let m = compare(&code, 2, |_, _| ());
        assert!(m.fast.poll_repeats > 10_000, "{}", m.fast.poll_repeats);
    }
}

#[test]
fn a_known_loop_entered_with_another_flag_is_executed() {
    // The loop's own BT closes it with T set; the code after its time-out
    // enters it again with T clear, by a branch of the same states.
    let long = |value: u32| [(value >> 16) as u16, value as u16];
    let mut code = vec![
        0xD607, // MOV.L @(28,PC),R6
        0xD708, // MOV.L @(32,PC),R7
        0xE300, // MOV #0,R3
        0x0009, 0x6161, // loop: MOV.W @R6,R1
        0x7301, // ADD #1,R3
        0x3377, // CMP/GT R7,R3
        0x8902, // BT out
        0x2118, // TST R1,R1
        0x89FA, // BT loop
        0x0009, 0xE300, // out: MOV #0,R3
        0x0008, // CLRT
        0x8BF6, // BF loop
        0x0009, 0x0009,
    ];
    code.extend(long(FLAG));
    code.extend(long(40));
    let m = compare(&code, 2, |_, _| ());
    assert!(m.fast.poll_repeats > 1000, "{}", m.fast.poll_repeats);
}

#[test]
fn a_known_loop_that_stays_unsettled_is_executed() {
    // The loop's head is also reached from an outer branch of other
    // states and the loop's own T, after which the loop ends at once.
    let code = [
        0xD705, // MOV.L @(20,PC),R7
        0xE300, // MOV #0,R3
        0xE500, // MOV #0,R5
        0x0009, //
        0x7301, // loop: ADD #1,R3
        0x3373, // CMP/GE R7,R3
        0x8BFC, // BF loop
        0x7501, // ADD #1,R5
        0xAFFA, // BRA loop
        0x0008, // CLRT
        0x0009, //
        0x0009, //
        0x0000, //
        200,
    ];
    compare(&code, 2, |_, _| ());
}
