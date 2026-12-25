//! The direct tiers under an armed user break: an operand that can meet a
//! data comparison takes the ordinary step, so a program leaves what the
//! ordinary step alone leaves, and one that never meets its comparison
//! keeps the tier.
use super::poll_tests::{BODY, FLAG, machine, wait_loop};
use super::tier_tests::{assert_epochs, resident_machine, run_program};
use crate::{
    Machine,
    bus::{HIGH_WRAM, Memory, Processor},
};

const WINDOW: u32 = HIGH_WRAM + 0x8000;
const HANDLER: u32 = HIGH_WRAM + 0x4000;
const BRCR: u32 = 0xFFFF_FF78;

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() >> 8) % n
    }
    fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len() as u32) as usize]
    }
}

/// One channel's address, mask and cycle conditions.
type Channel = (u32, u32, u16);

/// Program both channels and the control register, then read the register
/// written last, which makes the conditions the active ones.
fn arm(m: &mut Machine, channels: [Channel; 2], control: u16, data: (u32, u32)) {
    let mut bus = m.bus.for_cpu(Processor::Master);
    for (base, (address, mask, cycle)) in [0xFFFF_FF40, 0xFFFF_FF60].into_iter().zip(channels) {
        bus.write32(base, address).unwrap();
        bus.write32(base + 4, mask).unwrap();
        bus.write16(base + 8, cycle).unwrap();
    }
    bus.write32(0xFFFF_FF70, data.0).unwrap();
    bus.write32(0xFFFF_FF74, data.1).unwrap();
    bus.write16(BRCR, control).unwrap();
    bus.read16(BRCR).unwrap();
}

fn pending(m: &mut Machine) -> bool {
    m.bus.for_cpu(Processor::Master).break_pending()
}

fn window(m: &Machine) -> Vec<u8> {
    (0..0x100)
        .map(|i| m.bus.read8(WINDOW + i).unwrap())
        .collect()
}

struct Case {
    code: Vec<u16>,
    channels: [Channel; 2],
    control: u16,
    data: (u32, u32),
    fetch: bool,
}

/// Loads, stores, multiply-accumulates and a PR load over the window,
/// under conditions that mostly compare data accesses near it.
fn case(seed: u32) -> Case {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9) | 1);
    let mut code = Vec::new();
    if rng.below(2) == 0 {
        // Lower the mask to 14: a break, at level 15, is then taken and
        // not left pending.
        code.extend([0xE070, 0x4000, 0x400E]); // MOV #0x70,R0; SHLL R0; LDC R0,SR
    }
    let load = code.len();
    code.push(0); // MOV.L @(disp,PC),R1, set below
    // The program itself can arm channel A, at any of its operations:
    // the conditions take effect three clocks on, or at a read-back.
    let late = (rng.below(3) == 0).then(|| (rng.below(10), rng.below(2) == 0));
    code.extend([0xE6FF, 0x4618, 0x7648]); // MOV #-1,R6; SHLL8 R6; ADD #0x48,R6
    code.extend([
        0x6313,                              // MOV R1,R3
        0x7300 | (rng.below(12) * 4) as u16, // ADD #n,R3
        0x6413,                              // MOV R1,R4
        0x7400 | (rng.below(12) * 4) as u16, // ADD #n,R4
    ]);
    for operation in 0..10 {
        if let Some((at, read_back)) = late
            && at == operation
        {
            // MOV #cycle,R0; MOV.W R0,@R6 (BBRA)
            code.extend([0xE000 | rng.pick(&[0x64, 0x68, 0x6C, 0x65, 0x6A]), 0x2601]);
            if read_back {
                code.push(0x6561); // MOV.W @R6,R5
            }
        }
        let d = rng.below(16) as u16;
        let operation = rng.below(11);
        if operation == 7 {
            // Twice, which leaves both pointers long-aligned.
            code.push(0x434F); // MAC.W @R4+,@R3+
        }
        code.push(match operation {
            0 => 0x8410 | d,                     // MOV.B @(d,R1),R0
            1 => 0x8510 | d,                     // MOV.W @(d,R1),R0
            2 => 0x5210 | d,                     // MOV.L @(d,R1),R2
            3 => 0x8010 | d,                     // MOV.B R0,@(d,R1)
            4 => 0x8110 | d,                     // MOV.W R0,@(d,R1)
            5 => 0x1120 | d,                     // MOV.L R2,@(d,R1)
            6 => 0x034F,                         // MAC.L @R4+,@R3+
            7 => 0x434F,                         // MAC.W @R4+,@R3+
            8 => 0x4326,                         // LDS.L @R3+,PR
            9 => 0x7000 | rng.below(256) as u16, // ADD #n,R0
            _ => 0x7200 | rng.below(256) as u16, // ADD #n,R2
        });
    }
    code.extend([0xAFFE, 0x0009]); // BRA self
    if code.len() % 2 != 0 {
        code.push(0x0009);
    }
    // The literal's distance from the load's PC, rounded down to a long.
    let literal = code.len();
    code[load] = 0xD100 | ((literal - (load & !1) - 2) / 2) as u16;
    code.extend([(WINDOW >> 16) as u16, WINDOW as u16]);

    let mut fetch = false;
    let mut channel = |rng: &mut Rng| {
        let address = if rng.below(8) == 0 {
            // Past the end of work RAM, as a title's guard can be.
            0x0610_0000
        } else {
            WINDOW + rng.below(0x48)
        };
        let mask = rng.pick(&[0, 0, 1, 3, 7, 0x1C, 0x3C, 0x7F, 0x002F_FF40, u32::MAX]);
        let kind = rng.pick(&[0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x30, 0x10, 0]);
        fetch |= kind & 0x10 != 0;
        let cycle = rng.pick(&[0x40, 0x40, 0x40, 0xC0, 0x80, 0])
            | kind
            | rng.pick(&[4, 4, 8, 8, 0xC, 0])
            | rng.pick(&[0, 0, 0, 1, 2, 3]);
        (address, mask, cycle)
    };
    let mut channels = [channel(&mut rng), channel(&mut rng)];
    if late.is_some() {
        channels[0].2 = 0;
    }
    Case {
        code,
        channels,
        // Native mode alone, the compatible mode, a sequence and a
        // channel B data comparison.
        control: rng.pick(&[0x1000, 0x1000, 0x1000, 0, 0x1010, 0x1008]),
        data: (
            rng.below(4) * 0x0101_0101,
            rng.pick(&[0, 0xFFFF_FF00, u32::MAX]),
        ),
        fetch,
    }
}

fn run(case: &Case, lean: bool, step_only: bool) -> Machine {
    let mut m = run_program(&case.code, false, step_only, |m, _| {
        for i in 0..0x100u32 {
            m.bus
                .write8(WINDOW + i, (i.wrapping_mul(37) >> 2) as u8)
                .unwrap();
        }
        m.fast.no_idle_repeat = true;
        m.set_lean_cpu(lean);
        m.fast.lean_now = lean;
        m.bus.set_lean(lean);
        arm(m, case.channels, case.control, case.data);
    });
    m.fast_run_cpu(Processor::Master, 6000).unwrap();
    m
}

/// What a program leaves, whatever clocks its instructions took.
fn architecture(m: &mut Machine) -> impl PartialEq + std::fmt::Debug + use<> {
    let brcr = m.bus.for_cpu(Processor::Master).read16(BRCR).unwrap();
    let s = m.cpu_state();
    (
        (s.r, s.sr, s.pr, s.mach, s.macl, s.exceptions),
        // In the break handler, or in the program's closing loop.
        s.pc >= HANDLER,
        m.bus.for_cpu(Processor::Master).break_pending(),
        brcr,
        window(m),
    )
}

#[test]
fn operands_under_break_conditions_match_the_ordinary_step() {
    let (mut met, mut clear, mut tier) = (0, 0, 0);
    for seed in 0..600 {
        let case = case(seed);
        let [mut direct, mut stepped] = [false, true].map(|step_only| run(&case, false, step_only));
        assert!(direct.cpu == stepped.cpu, "seed {seed}");
        assert_eq!(direct.fast.time, stepped.fast.time, "seed {seed}");
        assert_epochs(&direct, &stepped);
        assert_eq!(
            architecture(&mut direct),
            architecture(&mut stepped),
            "seed {seed}"
        );
        let taken = direct.cpu_state().exceptions != 0;
        if pending(&mut direct) || taken {
            met += 1;
        } else {
            clear += 1;
            // No fetch comparison and no match: the tier ran the program.
            if !case.fetch {
                assert!(direct.fast.direct >= 10, "seed {seed}");
                tier += 1;
            }
        }
    }
    assert!(
        met >= 100 && clear >= 100 && tier >= 100,
        "{met} {clear} {tier}"
    );
}

#[test]
fn lean_operands_under_break_conditions_leave_what_the_ordinary_step_leaves() {
    let (mut met, mut clear) = (0, 0);
    for seed in 0..600 {
        let case = case(seed);
        let [mut direct, mut stepped] = [false, true].map(|step_only| run(&case, true, step_only));
        assert_eq!(
            architecture(&mut direct),
            architecture(&mut stepped),
            "seed {seed}"
        );
        let taken = direct.cpu_state().exceptions != 0;
        if pending(&mut direct) || taken {
            met += 1;
        } else {
            clear += 1;
            assert!(case.fetch || direct.fast.direct >= 10, "seed {seed}");
        }
    }
    assert!(met >= 100 && clear >= 100, "{met} {clear}");
}

/// A guard on reads past the end of work RAM, in both CPU and DMAC cycles,
/// which a title can leave armed for a whole fight.
const GUARD: [Channel; 2] = [(0x0610_0000, 0x002F_FF40, 0xE4), (0, 0, 0)];

/// Sums a table in work RAM for ever: neither idle nor a counted wait.
fn summing_loop() -> Vec<u16> {
    vec![
        0xD104, // MOV.L @(16,PC),R1
        0xE200, // MOV #0,R2
        0x6316, // loop: MOV.L @R1+,R3
        0x323C, // ADD R3,R2
        0x2122, // MOV.L R2,@R1
        0x71FC, // ADD #-4,R1
        0xAFFA, // BRA loop
        0x0009, // NOP
        0x0009,
        0x0009,
        (WINDOW >> 16) as u16,
        WINDOW as u16,
    ]
}

#[test]
fn a_guard_the_program_never_reaches_costs_lean_playback_nothing() {
    let run = |guard: bool| {
        let mut m = machine(&summing_loop(), false);
        if guard {
            arm(&mut m, GUARD, 0x1000, (0, 0));
        }
        for _ in 0..3 {
            m.advance_frame().unwrap();
        }
        m
    };
    let (mut guarded, plain) = (run(true), run(false));
    assert!(guarded.lean_tier());
    assert!(!pending(&mut guarded));
    // Every instruction came from the lean tier, at the lean tier's pace.
    assert!(guarded.fast.direct > 100_000);
    assert_eq!(
        guarded.cpu_state().instructions,
        plain.cpu_state().instructions
    );
    assert!(guarded.cpu == plain.cpu);
}

#[test]
fn a_guarded_resident_loop_stays_in_the_lean_tier() {
    // Generated code compares nothing, so a host that would hand this
    // loop over keeps it where the guard costs nothing.
    let mut m = resident_machine(true);
    arm(&mut m, GUARD, 0x1000, (0, 0));
    for _ in 0..70 {
        m.advance_frame().unwrap();
        assert!(m.lean_tier());
    }
    assert!(m.cpu_state().instructions > 70 * 128 * 1024);
}

#[test]
fn a_break_on_every_instruction_returns_lean_playback_to_modelled_timing() {
    // A fetch comparison nothing meets: the tier cannot run under it.
    let fetch = [(0x0600_0000, 0, 0x54), (0, 0, 0)];
    let run = |lean: bool| {
        let mut m = machine(&summing_loop(), false);
        m.set_lean_cpu(lean);
        arm(&mut m, fetch, 0x1000, (0, 0));
        for _ in 0..3 {
            m.advance_frame().unwrap();
        }
        m
    };
    let (mut lean, modelled) = (run(true), run(false));
    assert!(!lean.lean_tier());
    assert!(!lean.bus.caches_bypassed());
    assert!(!pending(&mut lean));
    assert!(lean.cpu == modelled.cpu);
    assert_eq!(lean.clocks(), modelled.clocks());
}

#[test]
fn a_break_pending_behind_the_mask_returns_lean_playback_to_modelled_timing() {
    // Power-on leaves the mask at 15: the break the first read of the
    // table raises stays pending, and no tier runs past a pending break.
    let watch = [(WINDOW, 0, 0x64), (0, 0, 0)];
    let run = |lean: bool| {
        let mut m = machine(&summing_loop(), false);
        m.set_lean_cpu(lean);
        // CCR: the program enables its cache, which modelled timing uses.
        let mut bus = m.bus.for_cpu(Processor::Master);
        bus.write8(0xFFFF_FE92, 0x11).unwrap();
        arm(&mut m, watch, 0x1000, (0, 0));
        let mut fields = [0; 3];
        for field in &mut fields {
            m.advance_frame().unwrap();
            *field = m.cpu_state().instructions;
        }
        (m, fields)
    };
    let ((mut lean, pace), (_, modelled)) = (run(true), run(false));
    assert!(pending(&mut lean));
    assert_eq!(lean.cpu_state().exceptions, 0);
    assert!(!lean.lean_tier());
    assert!(!lean.bus.caches_bypassed());
    // From the field after the break was raised the pace is the
    // modelled one, not that of bus fetches behind bypassed caches.
    let (pace, modelled) = (pace[2] - pace[1], modelled[2] - modelled[1]);
    assert!(
        pace.abs_diff(modelled) < modelled / 100,
        "{pace} {modelled}"
    );
}

/// Point VBR at work RAM and lower the mask to 14, so that a break, at
/// level 15, is taken. Eight instructions: PC-relative loads after them
/// keep their alignment.
const TAKE_BREAKS: [u16; 8] = [
    0xE006, // MOV #6,R0
    0x4028, // SHLL16 R0
    0x4018, // SHLL8 R0
    0x402E, // LDC R0,VBR
    0xE070, // MOV #0x70,R0
    0x4000, // SHLL R0
    0x400E, // LDC R0,SR
    0x0009, // NOP
];

/// Two lean machines over `code`, the second of which executes every
/// iteration, with a break handler that spins.
fn waiting_machines(code: &[u16]) -> [Machine; 2] {
    let code = [&TAKE_BREAKS[..], code].concat();
    [false, true].map(|executed| {
        let mut m = machine(&code, executed);
        m.fast.no_idle_repeat = executed;
        m.bus.write32(HIGH_WRAM + 12 * 4, HANDLER).unwrap();
        m.bus.write16(HANDLER, 0xAFFE).unwrap();
        m.bus.write16(HANDLER + 2, 0x0009).unwrap();
        m
    })
}

/// A break on FLAG's reads is armed after three fields of waiting: the
/// next read takes it, at the same iteration in both machines.
fn armed_mid_wait(code: &[u16]) -> [Machine; 2] {
    let watch = [(FLAG, 0, 0x64), (0, 0, 0)];
    let [mut applied, mut executed] = waiting_machines(code);
    for field in 0..6 {
        for m in [&mut applied, &mut executed] {
            if field == 3 {
                assert_eq!(m.cpu_state().exceptions, 0);
                arm(m, watch, 0x1000, (0, 0));
            }
            m.advance_frame().unwrap();
        }
        assert!(applied.cpu == executed.cpu, "field {field}");
        assert_eq!(applied.clocks(), executed.clocks(), "field {field}");
        assert_eq!(applied.fast.time, executed.fast.time, "field {field}");
    }
    for m in [&applied, &executed] {
        let state = m.cpu_state();
        assert_eq!(state.exceptions, 1);
        assert!((HANDLER..HANDLER + 4).contains(&state.pc));
    }
    [applied, executed]
}

#[test]
fn a_known_wait_is_executed_again_once_a_break_watches_its_read() {
    // The counted wait reads FLAG every iteration and never finds it.
    let [applied, executed] = armed_mid_wait(&wait_loop(FLAG, 0x40, 0x7FFF_0000, BODY));
    assert!(applied.fast.poll_repeats > 1000);
    assert_eq!(executed.fast.poll_repeats, 0);
}

#[test]
fn a_wait_learned_under_other_conditions_is_executed_under_new_ones() {
    // The wait times out, the program arms a read break and waits again:
    // first on address 0, which nothing reads, then on FLAG. The third
    // wait is known from the second and stands on the same values, and
    // its iterations are applied until the break is armed. `padding`
    // moves the arming write through the slice: written early, the wait
    // is known again within the slice, and the next one would apply a
    // whole slice of iterations past the armed comparison.
    let long = |value: u32| [(value >> 16) as u16, value as u16];
    for (padding, iterations) in [(0, 4), (18, 16), (30, 11), (44, 5)] {
        let mut code = vec![
            0xD60E + padding, // MOV.L @(FLAG,PC),R6
            0xD70F + padding, // MOV.L @(limit,PC),R7
            0xD90F + padding, // MOV.L @(BARA,PC),R9
            0xE800,           // MOV #0,R8
            0xE440,           // MOV #0x40,R4
            0xE300,           // again: MOV #0,R3
            0x6161,           // loop: MOV.W @R6,R1
        ];
        code.extend(BODY);
        code.extend([
            0x2118,               // TST R1,R1
            0x8D01,               // BT/S count
            0x7301,               // ADD #1,R3
            0xA00D + 2 * padding, // BRA found
            0x3377,               // count: CMP/GT R7,R3
            0x8BF5,               // BF loop
            0x2982,               // MOV.L R8,@R9 (BARA)
            0xE064,               // MOV #0x64,R0: CPU data reads
            0x8194,               // MOV.W R0,@(8,R9) (BBRA)
            0xE010,               // MOV #0x10,R0
            0x4018,               // SHLL8 R0: native mode
            0x6593,               // MOV R9,R5
            0x7538,               // ADD #0x38,R5
            0x2501,               // MOV.W R0,@R5 (BRCR)
            0x0009,               // NOP: no read-back, the on-chip clock arms the break
        ]);
        code.extend(std::iter::repeat_n(0x0009, 2 * usize::from(padding)));
        code.extend([
            0x6863,                                                 // MOV R6,R8: FLAG next time
            0xA000 | (0u16.wrapping_sub(23 + 2 * padding) & 0xFFF), // BRA again
            0x0009,                                                 // NOP
            0xAFFE,                                                 // found: BRA found
            0x0009,
        ]);
        code.extend(long(FLAG));
        code.extend(long(20_000));
        code.extend(long(0xFFFF_FF40));
        let [mut applied, mut executed] = waiting_machines(&code);
        for field in 0..8 {
            for m in [&mut applied, &mut executed] {
                m.advance_frame().unwrap();
            }
            // Registers, counters and clocks. An ordinary step's retained
            // EX clock, which lean steps neither use nor clear, is shifted
            // by applied iterations alone.
            assert!(
                applied.cpu_state() == executed.cpu_state(),
                "{padding} field {field}"
            );
            assert_eq!(
                applied.cpu.retired_clocks(),
                executed.cpu.retired_clocks(),
                "{padding} field {field}"
            );
            assert_eq!(applied.clocks(), executed.clocks(), "{padding} {field}");
            assert_eq!(applied.fast.time, executed.fast.time, "{padding} {field}");
        }
        assert!(applied.fast.poll_repeats > 30_000);
        let state = applied.cpu_state();
        assert_eq!(state.exceptions, 1);
        assert!((HANDLER..HANDLER + 4).contains(&state.pc));
        // The break came in the third wait, at the first read after the
        // on-chip clock armed it: no known iteration was applied past it.
        assert_eq!((state.r[3], state.r[8]), (iterations, FLAG), "{padding}");
    }
}

#[test]
fn a_known_wait_is_executed_again_once_its_interrupt_handler_arms_a_break() {
    // The NMI handler arms a break on FLAG's reads and returns into the
    // wait, whose next read takes it: no known iteration is applied
    // first.
    let long = |value: u32| [(value >> 16) as u16, value as u16];
    let mut code = vec![
        0xD90B, // MOV.L @(BARA,PC),R9
        0x0009, // NOP
    ];
    code.extend(wait_loop(FLAG, 0x40, 0x7FFF_0000, BODY));
    code.extend(long(0xFFFF_FF40));
    let nmi = HANDLER + 0x100;
    let handler = [
        0x2962, // MOV.L R6,@R9 (BARA): the wait's address
        0xE064, // MOV #0x64,R0: CPU data reads
        0x8194, // MOV.W R0,@(8,R9) (BBRA)
        0xE010, // MOV #0x10,R0
        0x4018, // SHLL8 R0: native mode
        0x6593, // MOV R9,R5
        0x7538, // ADD #0x38,R5
        0x2501, // MOV.W R0,@R5 (BRCR)
        0x6051, // MOV.W @R5,R0
        0x002B, // RTE
        0x0009, // NOP
    ];
    let [mut applied, mut executed] = waiting_machines(&code);
    for field in 0..6 {
        for m in [&mut applied, &mut executed] {
            if field == 3 {
                m.bus.write32(HIGH_WRAM + 11 * 4, nmi).unwrap();
                for (i, word) in handler.iter().enumerate() {
                    m.bus.write16(nmi + 2 * i as u32, *word).unwrap();
                }
                m.nmi_pending = true;
            }
            m.advance_frame().unwrap();
        }
        assert!(applied.cpu_state() == executed.cpu_state(), "field {field}");
        assert_eq!(applied.clocks(), executed.clocks(), "field {field}");
        assert_eq!(applied.fast.time, executed.fast.time, "field {field}");
    }
    assert!(applied.fast.poll_repeats > 1000);
    let state = applied.cpu_state();
    assert_eq!(state.exceptions, 2);
    assert!((HANDLER..HANDLER + 4).contains(&state.pc));
}

#[test]
fn a_learned_idle_iteration_is_executed_again_once_a_break_watches_its_read() {
    armed_mid_wait(&[
        0xD102, // MOV.L @(8,PC),R1
        0x6012, // loop: MOV.L @R1,R0
        0x2008, // TST R0,R0
        0x89FC, // BT loop
        0xAFFE, // BRA self
        0x0009,
        (FLAG >> 16) as u16,
        FLAG as u16,
    ]);
}

#[test]
fn either_cpus_break_on_every_instruction_ends_lean_playback() {
    let fetch = [(0x0600_0000, 0, 0x54), (0, 0, 0)];
    let arm_slave = |m: &mut Machine| {
        let mut bus = m.bus.for_cpu(Processor::Slave);
        bus.write32(0xFFFF_FF40, fetch[0].0).unwrap();
        bus.write16(0xFFFF_FF48, fetch[0].2).unwrap();
        bus.write16(BRCR, 0x1000).unwrap();
        bus.read16(BRCR).unwrap();
    };
    let mut m = machine(&summing_loop(), false);
    assert!(m.bus.lean_tier_available());
    arm_slave(&mut m);
    assert!(!m.bus.lean_tier_available());
    m.advance_frame().unwrap();
    assert!(!m.lean_tier());
    // A CPU in standby issues nothing for its comparison to observe.
    let mut m = machine(&summing_loop(), false);
    arm_slave(&mut m);
    let mut bus = m.bus.for_cpu(Processor::Slave);
    bus.write8(0xFFFF_FE91, 0x80).unwrap(); // SBYCR: standby on SLEEP
    bus.enter_sleep();
    assert!(m.bus.lean_tier_available());
    m.advance_frame().unwrap();
    assert!(m.lean_tier());
}

#[test]
fn the_slave_cpu_declines_on_its_own_comparisons() {
    // The master spins; the slave reads the watched longword once.
    for lean in [false, true] {
        let mut slave = TAKE_BREAKS.to_vec();
        slave.extend([
            0xD101, // MOV.L @(4,PC),R1
            0x6012, // MOV.L @R1,R0
            0xAFFE, // BRA self
            0x0009,
            (WINDOW >> 16) as u16,
            WINDOW as u16,
        ]);
        let mut m = crate::scheduling_tests::cached_pair(&[0xAFFE, 0x0009], &slave);
        m.set_fast_mode(true);
        m.set_lean_cpu(lean);
        m.bus.write32(HIGH_WRAM + 12 * 4, HANDLER).unwrap();
        m.bus.write16(HANDLER, 0xAFFE).unwrap();
        m.bus.write16(HANDLER + 2, 0x0009).unwrap();
        let mut bus = m.bus.for_cpu(Processor::Slave);
        bus.write32(0xFFFF_FF40, WINDOW).unwrap();
        bus.write16(0xFFFF_FF48, 0x64).unwrap();
        bus.write16(BRCR, 0x1000).unwrap();
        bus.read16(BRCR).unwrap();
        m.advance_frame().unwrap();
        let state = m.slave_state();
        assert_eq!(state.exceptions, 1, "{lean}");
        assert!((HANDLER..HANDLER + 4).contains(&state.pc), "{lean}");
    }
}
