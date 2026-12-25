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
        assert_epochs(&direct, &stepped);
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

/// On-chip issue ordering (DIVU's back-to-back access rule) counts every
/// issued instruction.
pub(super) fn assert_epochs(direct: &Machine, stepped: &Machine) {
    for processor in [Processor::Master, Processor::Slave] {
        assert_eq!(
            direct.bus.instruction_epoch(processor),
            stepped.bus.instruction_epoch(processor)
        );
    }
}

/// Power on the master at `code` in High Work RAM and run one relaxed slice.
pub(super) fn run_program(
    code: &[u16],
    nmi: bool,
    step_only: bool,
    setup: impl Fn(&mut Machine, u32),
) -> Machine {
    let mut m = Machine::new();
    m.set_fast_mode(true);
    let start = crate::bus::HIGH_WRAM + 0x100;
    let handler = crate::bus::HIGH_WRAM + 0x4000;
    let mut rom = vec![0; crate::bus::BIOS_SIZE];
    rom[0..4].copy_from_slice(&start.to_be_bytes());
    rom[4..8].copy_from_slice(&(crate::bus::HIGH_WRAM + 0x10000).to_be_bytes());
    rom[44..48].copy_from_slice(&handler.to_be_bytes());
    rom[48..52].copy_from_slice(&handler.to_be_bytes());
    m.bus.load_bios(&rom).unwrap();
    for (i, word) in code.iter().enumerate() {
        m.bus.write16(start + 2 * i as u32, *word).unwrap();
    }
    m.bus.write16(handler, 0xAFFE).unwrap();
    m.bus.write16(handler + 2, 0x0009).unwrap();
    m.cpu = crate::cpu::Cpu::power_on(&m.bus.for_cpu(Processor::Master)).unwrap();
    m.cpu_reset_vectors = [None, None];
    if nmi {
        // Stop in the delay slot of the leading BRA.
        m.cpu.step(&mut m.bus.for_cpu(Processor::Master)).unwrap();
        assert_eq!(m.cpu_state().pc, start + 2);
        m.nmi_pending = true;
    }
    setup(&mut m, start);
    m.fast.step_only = step_only;
    m.bus.set_fast_running(true);
    m.fast.time = [0; 2];
    m.fast_run_cpu(Processor::Master, 300).unwrap();
    m
}

#[test]
fn direct_tier_issues_on_chip_accesses_in_the_ordinary_order() {
    // DIVU: a read right after any DIVU write waits one more issue cycle
    // (DVSR, which starts nothing). Then a division's quotient.
    let code = [
        0xE8FF, // MOV #-1,R8
        0x4818, // SHLL8 R8 (DIVU at 0xFFFFFF00)
        0xE907, // MOV #7,R9
        0xE364, // MOV #100,R3
        0x2892, // MOV.L R9,@R8
        0x6282, // MOV.L @R8,R2
        0x1831, // MOV.L R3,@(4,R8)
        0x5181, // MOV.L @(4,R8),R1
        0xAFFE, // BRA $
        0x0009, // NOP
    ];
    let [direct, stepped] =
        [false, true].map(|step_only| run_program(&code, false, step_only, |_, _| ()));
    assert_eq!(direct.cpu_state().r[1..3], [14, 7]);
    assert!(direct.fast.direct > 0);
    assert!(direct.cpu == stepped.cpu);
    assert_eq!(direct.fast.time, stepped.fast.time);
    assert_epochs(&direct, &stepped);
}

#[test]
fn direct_tier_retries_a_deferred_nmi_after_each_instruction() {
    // BRA, then ADD #1,R0 in its delay slot and after it. An NMI pending in
    // the slot is accepted right after the slot, as in the ordinary loop.
    let mut code = vec![0xA000];
    code.resize(1000, 0x7001);
    let [direct, stepped] =
        [false, true].map(|step_only| run_program(&code, true, step_only, |_, _| ()));
    let s = direct.cpu_state();
    assert_eq!((s.r[0], s.exceptions), (1, 1));
    assert!(direct.cpu == stepped.cpu);
}

#[test]
fn direct_tier_checks_breaks_after_a_device_access() {
    // Reading the last-written UBC register activates the queued channel A
    // conditions (native mode, break after execution) on that same read.
    let code = [
        0xD101, // MOV.L @(4,PC),R1 (BRCR)
        0x6011, // MOV.W @R1,R0
        0xAFFE, // BRA $
        0x0009, // NOP
        0xFFFF, // literal 0xFFFFFF78
        0xFF78,
    ];
    let setup = |m: &mut Machine, start: u32| {
        let mut bus = m.bus.for_cpu(Processor::Master);
        bus.write32(0xFFFF_FF40, start + 2).unwrap(); // BARA
        bus.write32(0xFFFF_FF44, 0).unwrap(); // BAMRA
        bus.write16(0xFFFF_FF48, 0x54).unwrap(); // BBRA: CPU fetch read
        bus.write16(0xFFFF_FF78, 0x1400).unwrap(); // BRCR: native, PCBA
    };
    let [mut direct, mut stepped] =
        [false, true].map(|step_only| run_program(&code, false, step_only, setup));
    // The power-on mask (I = 15) keeps the level-15 break pending.
    let pending = |m: &mut Machine| m.bus.for_cpu(Processor::Master).break_pending();
    assert!(pending(&mut stepped));
    assert!(pending(&mut direct));
    assert!(direct.cpu == stepped.cpu);
}

#[test]
fn repeated_idle_iterations_match_executed_ones() {
    // The mixed guest waits for interrupts in cache-resident loops. Applying
    // a verified iteration's counters must leave every CPU, clock, epoch,
    // audio sample, RAM byte and pixel as executing it does.
    let machine = || {
        let mut m = Machine::new();
        m.set_fast_mode(true);
        m.reset_media(hardware_lab()).unwrap();
        enable_caches(&mut m);
        m
    };
    let (mut repeated, mut executed) = (machine(), machine());
    executed.fast.no_idle_repeat = true;
    for field in 0..400 {
        for m in [&mut repeated, &mut executed] {
            m.advance_frame().unwrap();
        }
        assert!(repeated.cpu == executed.cpu, "master, field {field}");
        assert!(repeated.slave == executed.slave, "slave, field {field}");
        assert_epochs(&repeated, &executed);
        assert_eq!(repeated.clocks(), executed.clocks(), "field {field}");
        assert_eq!(
            repeated.drain_audio(8192),
            executed.drain_audio(8192),
            "field {field}"
        );
        if field % 16 == 15 {
            assert!(work_ram(&repeated) == work_ram(&executed), "field {field}");
            assert_eq!(
                repeated.framebuffer().unwrap(),
                executed.framebuffer().unwrap()
            );
        }
    }
    assert_eq!(executed.fast.idle_repeats, 0);
    assert!(
        repeated.fast.idle_repeats > 10_000,
        "{}",
        repeated.fast.idle_repeats
    );
}

/// An idle loop whose closing delay slot reads the free-running counter.
fn onchip_slot_machine(no_repeat: bool) -> Machine {
    let code: [u16; 6] = [
        0xD101, // MOV.L @(4,PC),R1 (FRC high byte)
        0xAFFE, // loop: BRA loop
        0x6010, // MOV.B @R1,R0 (delay slot)
        0x0009, 0xFFFF, 0xFE12,
    ];
    let mut m = Machine::new();
    m.set_fast_mode(true);
    let start = crate::bus::HIGH_WRAM + 0x100;
    let mut rom = vec![0; crate::bus::BIOS_SIZE];
    rom[0..4].copy_from_slice(&start.to_be_bytes());
    rom[4..8].copy_from_slice(&(crate::bus::HIGH_WRAM + 0x10000).to_be_bytes());
    m.bus.load_bios(&rom).unwrap();
    for (i, word) in code.iter().enumerate() {
        m.bus.write16(start + 2 * i as u32, *word).unwrap();
    }
    m.cpu = crate::cpu::Cpu::power_on(&m.bus.for_cpu(Processor::Master)).unwrap();
    m.cpu_reset_vectors = [None, None];
    enable_caches(&mut m);
    m.fast.no_idle_repeat = no_repeat;
    m
}

#[test]
fn an_idle_iteration_reading_an_on_chip_register_is_executed() {
    let (mut repeated, mut executed) = (onchip_slot_machine(false), onchip_slot_machine(true));
    for field in 0..4 {
        for m in [&mut repeated, &mut executed] {
            m.advance_frame().unwrap();
        }
        assert!(repeated.cpu == executed.cpu, "master, field {field}");
    }
}

fn simple_idle_machine(no_repeat: bool, code: &[u16]) -> Machine {
    let mut m = Machine::new();
    m.set_fast_mode(true);
    let start = crate::bus::HIGH_WRAM + 0x100;
    let mut rom = vec![0; crate::bus::BIOS_SIZE];
    rom[0..4].copy_from_slice(&start.to_be_bytes());
    rom[4..8].copy_from_slice(&(crate::bus::HIGH_WRAM + 0x10000).to_be_bytes());
    m.bus.load_bios(&rom).unwrap();
    for (i, word) in code.iter().enumerate() {
        m.bus.write16(start + 2 * i as u32, *word).unwrap();
    }
    m.cpu = crate::cpu::Cpu::power_on(&m.bus.for_cpu(Processor::Master)).unwrap();
    m.cpu_reset_vectors = [None, None];
    enable_caches(&mut m);
    m.fast.no_idle_repeat = no_repeat;
    m
}

#[test]
fn exact_steps_back_to_an_idle_head_execute_the_next_iteration() {
    // Exact steps leave fetch and execution state that an executed
    // iteration normalizes.
    let code = [0x0009, 0x0009, 0xAFFD, 0x0009];
    let (mut repeated, mut executed) = (
        simple_idle_machine(false, &code),
        simple_idle_machine(true, &code),
    );
    for m in [&mut repeated, &mut executed] {
        m.advance_frame().unwrap();
        m.advance_frame().unwrap();
    }
    assert!(repeated.cpu == executed.cpu);
    let head = repeated.cpu_state().pc;
    for m in [&mut repeated, &mut executed] {
        for _ in 0..40 {
            m.step().unwrap();
        }
        let mut n = 0;
        while m.cpu_state().pc != head || !m.fast_ready() {
            m.step().unwrap();
            n += 1;
            assert!(n < 1000);
        }
    }
    assert!(repeated.cpu == executed.cpu, "after exact");
    for field in 0..3 {
        for m in [&mut repeated, &mut executed] {
            m.advance_frame().unwrap();
        }
        assert_eq!(repeated.clocks(), executed.clocks());
        assert!(repeated.cpu == executed.cpu, "field {field}");
    }
}

/// The master strobes the slave's input capture after `lead` instructions
/// and again `gap` instructions later; the slave counts the captures it
/// sees in R3.
fn strobe_pair(lead: usize, gap: usize) -> Machine {
    // MOV.L @(literal,PC),R1; NOPs; MOV.W R0,@R1; NOPs; MOV.W R0,@R1; BRA self.
    let literal = 1 + lead + 1 + gap + 3;
    let literal = literal + 1 + ((literal + 1) & 1);
    let mut master = vec![0xD100 | ((literal * 2 - 4) / 4) as u16];
    master.resize(1 + lead, 0x0009);
    master.push(0x2101);
    master.resize(2 + lead + gap, 0x0009);
    master.extend([0x2101, 0xAFFE, 0x0009]);
    master.resize(literal, 0x0009);
    master.extend([0x2100, 0x0000]);
    // R1 = FTCSR, R3 = 0. Poll ICF; count and clear each one.
    let slave = [
        0xD105, 0xE300, 0x6010, 0xC880, 0x89FC, 0x7301, 0xE000, 0x2100, 0xAFF8, 0x0009, 0x0009,
        0x0009, 0xFFFF, 0xFE11,
    ];
    let mut m = crate::scheduling_tests::cached_pair(&master, &slave);
    m.set_fast_mode(true);
    m
}

#[test]
fn the_slave_answers_each_of_two_master_strobes_within_one_slice() {
    // Both strobes fall inside the first slice. The slave sees a strobe
    // while it catches up to the master's time of issue, so each has a
    // polling loop's worth of time before it.
    for lean in [false, true] {
        let mut m = strobe_pair(50, 50);
        m.set_lean_cpu(lean);
        m.advance_frame().unwrap();
        assert_eq!(m.slave_state().r[3], 2, "lean={lean}");
        assert_eq!(m.slave_state().r[1], 0xFFFF_FE11);
    }
}

#[test]
fn a_sound_ram_polling_loop_runs_at_the_scsp_answer_time_in_both_tiers() {
    // A title polls a sound RAM mailbox a fixed number of times for the
    // sound CPU's answer. Count the iterations of such a loop in 300 clocks.
    let iterations = |area: u16, read: u16, lean: bool| {
        let code = [
            0xD102, // MOV.L @(literal,PC),R1
            0xE300, // MOV #0,R3
            read,   // MOV.L or MOV.W @R1,R5
            0x7301, // ADD #1,R3
            0xAFFC, // BRA to the read
            0x0009, // NOP
            area, 0x0000,
        ];
        let m = run_program(&code, false, false, |m, _| {
            m.fast.no_idle_repeat = true;
            m.set_lean_cpu(lean);
            m.fast.lean_now = lean;
            m.bus.set_lean(lean);
        });
        assert_eq!(m.cpu_state().r[1], u32::from(area) << 16);
        m.cpu_state().r[3]
    };
    let (long, word) = (0x6512, 0x6511);
    // Over VDP1 VRAM a read is the cycle's own eight clocks, whatever the
    // operand: the cache is off, so the modelled tier also fetches each
    // instruction from RAM.
    for (lean, vdp1) in [(false, 7), (true, 22)] {
        assert_eq!(iterations(0x25C0, long, lean), vdp1);
        assert_eq!(iterations(0x25C0, word, lean), vdp1);
    }
    // Over sound RAM the read waits for both 16-bit halves, 48 clocks for
    // either operand: an iteration takes 52 clocks in the lean tier and 75
    // in the modelled one, whose turnaround after the RAM fetch the wait
    // absorbs. The bus-level test pins the exact clocks.
    for (lean, sound) in [(false, 3), (true, 5)] {
        assert_eq!(iterations(0x25A0, long, lean), sound, "lean={lean}");
        assert_eq!(iterations(0x25A0, word, lean), sound, "lean={lean}");
    }
}

#[test]
fn lean_tier_retires_the_same_architectural_results_in_fewer_clocks() {
    // Multiply, a load-use pair, stack stores and loads, then spin.
    let code = [
        0xE105, // MOV #5,R1
        0xE207, // MOV #7,R2
        0x0127, // MUL.L R2,R1
        0x031A, // STS MACL,R3
        0x2F36, // MOV.L R3,@-R15
        0x64F2, // MOV.L @R15,R4
        0x344C, // ADD R4,R4
        0x2F46, // MOV.L R4,@-R15
        0x65F6, // MOV.L @R15+,R5
        0x66F6, // MOV.L @R15+,R6
        0x7501, // ADD #1,R5
        0xAFFE, // BRA self
        0x0009,
    ];
    let run = |lean: bool| {
        run_program(&code, false, false, |m, _| {
            m.fast.no_idle_repeat = true;
            m.set_lean_cpu(lean);
            m.fast.lean_now = lean;
            m.bus.set_lean(lean);
        })
    };
    let (modelled, lean) = (run(false), run(true));
    for m in [&modelled, &lean] {
        let state = m.cpu_state();
        assert_eq!(
            (state.r[3], state.r[4], state.r[5], state.r[6], state.macl),
            (35, 70, 71, 35, 35)
        );
        assert_eq!(state.r[15], crate::bus::HIGH_WRAM + 0x10000);
    }
    // Both ran the same 300 clocks: without cache misses, bus waits and
    // multiplier latency the lean tier spends more of them in the loop.
    assert!(lean.cpu_state().instructions > modelled.cpu_state().instructions);
}

#[test]
fn lean_tier_runs_the_hardware_guest_and_hands_over_to_the_exact_scheduler() {
    let mut m = Machine::new();
    m.set_fast_mode(true);
    m.set_lean_cpu(true);
    assert!(m.lean_cpu());
    m.reset_media(hardware_lab()).unwrap();
    enable_caches(&mut m);
    for _ in 0..120 {
        m.advance_frame().unwrap();
    }
    assert!(m.cpu_state().instructions > 100_000);
    // Hand over to the exact scheduler and back without a fault.
    m.set_fast_mode(false);
    for _ in 0..4 {
        m.advance_frame().unwrap();
    }
    m.set_fast_mode(true);
    m.advance_frame().unwrap();
}

/// With the cache enabled: fill a line through the ordinary step, store to
/// it, read it back. R3 = 1 only if the read saw the store.
fn cached_store_program(lean: bool, bypass: bool) -> u32 {
    let code = [
        0xD004, // MOV.L @(literal,PC),R0
        0x401E, // LDC R0,GBR
        0xE000, // MOV #0,R0
        0xCF01, // OR.B #1,@(R0,GBR): read-modify-write, ordinary step
        0xC000, // MOV.B R0,@(0,GBR): store 0
        0xCC01, // TST.B #1,@(R0,GBR): ordinary step
        0x0329, // MOVT R3
        0xAFFE, // BRA self
        0x0009, 0x0009, 0x0600, 0x0900,
    ];
    let m = run_program(&code, false, false, |m, start| {
        assert_eq!(start + 0x800, 0x0600_0900);
        enable_caches(m);
        m.fast.no_idle_repeat = true;
        m.set_lean_cpu(lean);
        m.fast.lean_now = lean;
        m.bus.set_lean(bypass);
    });
    m.cpu_state().r[3]
}

#[test]
fn lean_stores_are_read_back_with_the_cache_enabled() {
    assert_eq!(cached_store_program(false, false), 1);
    assert_eq!(cached_store_program(true, true), 1);
    // Without the bypass the second read hits the line filled before the
    // store, which went to RAM alone.
    assert_eq!(cached_store_program(true, false), 0);
}

#[test]
fn a_system_reset_inside_a_lean_field_keeps_the_caches_bypassed() {
    let mut m = Machine::new();
    m.set_fast_mode(true);
    m.set_lean_cpu(true);
    m.reset_media(hardware_lab()).unwrap();
    m.advance_frame().unwrap();
    assert!(m.lean_tier());
    m.bus.set_fast_running(true);
    m.bus.set_lean(true);
    assert!(m.bus.caches_bypassed());
    m.complete_hardware_boundary(Some(0x0D)).unwrap();
    assert!(m.bus.caches_bypassed());
}

#[test]
fn a_system_reset_inside_a_handed_over_field_keeps_the_caches_live() {
    let mut m = resident_machine(true);
    for _ in 0..70 {
        m.advance_frame().unwrap();
    }
    assert!(m.lean_cpu() && !m.lean_tier());
    m.bus.set_fast_running(true);
    m.complete_hardware_boundary(Some(0x0D)).unwrap();
    assert!(!m.bus.caches_bypassed());
}

/// Feed `fields` samples of one workload; the last answer.
fn sample(
    r: &mut super::Residency,
    at: &mut (u64, u64),
    fields: usize,
    misses: u64,
    lean: Option<bool>,
) -> bool {
    let mut resident = false;
    for _ in 0..fields {
        at.0 += 280_000;
        at.1 += misses;
        resident = r.observe(at.0, at.1, lean);
    }
    resident
}

#[test]
fn a_workload_is_resident_after_64_fields_that_rarely_miss() {
    let (mut r, mut at) = (super::Residency::default(), (0, 0));
    // The first sample only sets the baseline.
    assert!(!sample(&mut r, &mut at, 64, 200, None));
    assert!(sample(&mut r, &mut at, 1, 200, None));
    // One field that misses every 64th instruction starts over.
    assert!(!sample(&mut r, &mut at, 1, 280_000 / 64, None));
    assert!(!sample(&mut r, &mut at, 63, 200, None));
    assert!(sample(&mut r, &mut at, 1, 200, None));
    // A field of few instructions is not sustained execution.
    at.1 += 1;
    assert!(!r.observe(at.0 + 1000, at.1, None));
}

#[test]
fn lean_playback_nominates_by_the_pace_map_and_backs_off_when_the_cache_disagrees() {
    let (mut r, mut at) = (super::Residency::default(), (0, 0));
    let (lean, cached) = (Some(true), Some(false));
    // A refill every 20th instruction never nominates.
    assert!(!sample(&mut r, &mut at, 200, 14_000, lean));
    // A refill every 48th does, after 64 fields.
    assert!(!sample(&mut r, &mut at, 63, 5_800, lean));
    assert!(sample(&mut r, &mut at, 1, 5_800, lean));
    // The first cached field mixes the two counts and is not judged. The
    // cache model then disagrees: back to lean, with twice the patience.
    assert!(sample(&mut r, &mut at, 1, 280_000, cached));
    assert!(!sample(&mut r, &mut at, 1, 280_000 / 64, cached));
    assert!(!sample(&mut r, &mut at, 1 + 127, 5_800, lean));
    assert!(sample(&mut r, &mut at, 1, 5_800, lean));
    // Sixty-four cached fields that hold restore the first patience.
    assert!(sample(&mut r, &mut at, 1 + 64, 200, cached));
    assert!(!sample(&mut r, &mut at, 1, 280_000, cached));
    assert!(!sample(&mut r, &mut at, 1 + 63, 5_800, lean));
    assert!(sample(&mut r, &mut at, 1, 5_800, lean));
}

/// A loop that stores every iteration, so it is never skipped as idle.
pub(super) fn resident_machine(handover: bool) -> Machine {
    let code = [
        0xD203, // MOV.L @(literal,PC),R2
        0x7101, // ADD #1,R1
        0x2212, // MOV.L R1,@R2
        0x6322, // MOV.L @R2,R3
        0xAFFB, // BRA to the ADD
        0x0009, 0x0009, 0x0009, 0x0600, 0x0900,
    ];
    let mut m = run_program(&code, false, false, |m, start| {
        assert_eq!(start + 0x800, 0x0600_0900);
        enable_caches(m);
        m.set_lean_cpu(true);
    });
    m.fast.handover = handover;
    m
}

#[test]
fn lean_playback_hands_a_resident_loop_to_the_cache_model_and_reads_its_stores() {
    let mut tiers = Vec::new();
    let mut m = resident_machine(true);
    for _ in 0..70 {
        m.advance_frame().unwrap();
        tiers.push(m.lean_tier());
        // Whichever tier ran, the load saw the store before it.
        let state = m.cpu_state();
        assert!(state.r[1].wrapping_sub(state.r[3]) <= 1);
        assert_eq!(m.bus.caches_bypassed(), m.lean_tier());
    }
    assert!(m.cpu_state().instructions > 70 * 128 * 1024);
    // The baseline sample, 64 resident fields, then the cached tier.
    assert_eq!(tiers.iter().position(|lean| !lean), Some(65));
    assert!(tiers[65..].iter().all(|lean| !lean));
    // Without a hand-over the lean tier keeps the loop.
    let mut m = resident_machine(false);
    for _ in 0..70 {
        m.advance_frame().unwrap();
        assert!(m.lean_tier());
    }
}
