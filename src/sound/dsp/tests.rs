//! Independent numeric vectors for ST-077 figs.4.5–4.7/5.1, tables4.26/4.29,
//! and ST-228 Reference2's TEMP/sample and sound-memory delay model.
use super::*;
use crate::sound::SOUND_RAM_SIZE;

#[test]
fn restore_checks_dsp_metadata_and_continues_live_steps_in_relaxed_playback() {
    let mut live = crate::Machine::new();
    live.reset(crate::Boot::ExternalBios(&vec![0; crate::bus::BIOS_SIZE]))
        .unwrap();
    let dsp = &mut live.bus.sound.scsp.dsp;
    dsp.write(0xC02, 0x1234).unwrap(); // TEMP0 feeds the accumulator on zero steps.
    dsp.write(0x808, 1).unwrap();
    dsp.write(0x800 + 65 * 8 + 4, 0x1002).unwrap(); // Store ACC in EFREG0.
    assert!(dsp.program_cannot_fault());
    let reject = |corrupt: fn(&mut Dsp)| {
        crate::state::assert_rejected_machine(&live, |m| corrupt(&mut m.bus.sound.scsp.dsp));
    };
    reject(|d| d.live_steps[1] = 0);
    reject(|d| d.nonzero_program = 0);
    reject(|d| d.nonzero_temp = 0);
    reject(|d| d.programmed = false);
    reject(|d| {
        d.write(0x804, 0x2000).unwrap(); // Memory access on an even step faults.
        d.validated_program.set(Some(true));
    });

    let mut restored = live.prepare_state(&live.save_state().unwrap()).unwrap();
    for m in [&mut live, &mut restored] {
        m.bus.sound.advance_fast(400, None).unwrap();
        assert_eq!(m.bus.sound.scsp.dsp.effects[0], 0x1234);
    }
    assert!(live.save_state().unwrap() == restored.save_state().unwrap());
}

#[test]
fn zero_word_specialization_matches_the_full_decoder_and_delayed_input_stages() {
    for step in 0..128 {
        for temp in [-0x800000, -1, 0, 1, 0x7FFFFF] {
            for fraction in [-4096, -1, 0, 2047, 4095] {
                for accumulator in [-0x2000000, -1, 0, 1, 0x1FFFFFF] {
                    for pending in 0..4 {
                        let mut fast = Dsp {
                            programmed: true,
                            decrement: (step * 113) as u16,
                            ..Dsp::default()
                        };
                        fast.temp.fill(temp);
                        fast.nonzero_temp = if temp == 0 { 0 } else { 128 };
                        fast.fraction = fraction;
                        fast.accumulator = accumulator;
                        fast.memory = 123;
                        fast.reads = [
                            if pending & 1 != 0 {
                                Some(-0x123456)
                            } else {
                                None
                            },
                            if pending & 2 != 0 {
                                Some(0x654321)
                            } else {
                                None
                            },
                        ];
                        let mut literal = fast.clone();
                        let config = RamConfig { four_mbit: true };
                        fast.step_core::<true>(step, &mut [0; 8], config, 0, [0; 2], None)
                            .unwrap();
                        literal
                            .step_core::<false>(step, &mut [0; 8], config, 0, [0; 2], None)
                            .unwrap();
                        assert_eq!(fast, literal, "zero MPRO at step {step}");
                    }
                }
            }
        }
    }
}

#[test]
fn live_program_deadlines_follow_every_partial_word_write_and_clear() {
    let mut dsp = Dsp::default();
    for pass in 0..2 {
        for word in 0..512 {
            dsp.write(0x800 + word * 2, if pass == 0 { 1 } else { 0 })
                .unwrap();
            for step in 0..128 {
                let expected = (step..128)
                    .find(|&i| dsp.program[i] != [0; 4])
                    .map_or(128, |i| (i - step) as u32);
                assert_eq!(dsp.idle_zero_steps(step), expected);
            }
        }
    }
    dsp.accumulator = 1;
    assert_eq!(dsp.idle_zero_steps(0), 0);
    dsp.accumulator = 0;
    dsp.reads[1] = Some(123);
    assert_eq!(dsp.idle_zero_steps(0), 0);
}

#[test]
fn coefficient_internal_ram_and_byte_lanes_obey_physical_widths() {
    let mut scsp = Scsp::default();
    for (base, low_mask) in [(0xC00, 255), (0xE00, 255), (0xE80, 15)] {
        scsp.write16(base, 0xFFFF).unwrap();
        scsp.write16(base + 2, 0xA135).unwrap();
        assert_eq!(scsp.read16(base), Ok(low_mask));
        assert_eq!(scsp.read16(base + 2), Ok(0xA135));
        scsp.write8(base + 2, 0x12).unwrap();
        scsp.write8(base + 3, 0x34).unwrap();
        assert_eq!(scsp.read16(base + 2), Ok(0x1234));
        assert_eq!(scsp.read16(base), Ok(low_mask));
    }
    scsp.write16(0x700, 0xFFFF).unwrap();
    assert_eq!(scsp.read16(0x700), Ok(0xFFF8));
    scsp.write8(0x701, 0x23).unwrap();
    assert_eq!(scsp.read16(0x700), Ok(0xFF20));
    scsp.write16(0x402, 0xFFFF).unwrap();
    assert_eq!(scsp.read16(0x402), Ok(0));
    assert_eq!(scsp.common[1], 0x1FF);
    scsp.write16(0x7C0, 1).unwrap();
    assert_eq!(scsp.read16(0x7C0), Ok(0));
    assert!(scsp.read16(0xC01).is_err());
}

#[test]
fn reserved_address_program_gap_has_no_coefficient_address_or_program_side_effects() {
    let mut scsp = Scsp::default();
    scsp.write16(0x77e, 0x5ab8).unwrap();
    scsp.write16(0x7be, 0x1234).unwrap();
    for offset in (0x7c0..0x800).step_by(2) {
        scsp.write16(offset, 0xffff).unwrap();
        scsp.write8(offset, 0x12).unwrap();
        scsp.write8(offset + 1, 0x34).unwrap();
        assert_eq!(scsp.read16(offset), Ok(0));
    }
    assert_eq!(scsp.read16(0x77e), Ok(0x5ab8));
    assert_eq!(scsp.read16(0x7be), Ok(0x1234));
    assert_eq!(scsp.read16(0x800), Ok(0));
    assert!(!scsp.dsp.programmed);
    assert!(scsp.read16(0x7c1).is_err());
    for slot in 0..32 {
        scsp.write16(slot * 32 + 0x16, 0x1200).unwrap();
        for word in (0x18..0x20).step_by(2) {
            scsp.write16(slot * 32 + word, 0xffff).unwrap();
            assert_eq!(scsp.read16(slot * 32 + word), Ok(0));
        }
        assert_eq!(scsp.read16(slot * 32 + 0x16), Ok(0x1200));
    }
}

#[test]
fn multiply_accumulate_uses_signed_13_bit_y_and_previous_accumulator_output() {
    let mut dsp = Dsp::default();
    let mut ram = vec![0; SOUND_RAM_SIZE];
    dsp.mems[0] = 0x120000;
    dsp.coefficients[0] = 0x4000; // +0.5 in signed Q12, left aligned.
    dsp.coefficients[1] = 0xC000; // -0.5.
    dsp.programmed = true;
    dsp.program[0] = [0, 0xA000, 2, 0]; // X=MEMS0, Y=COEF0, B=0
    dsp.program[1] = [0, 0xA000, 0x1001, 0]; // EF0=previous; ACC += half
    dsp.program[2] = [0, 0xA000, 0x1102, 0x0200]; // EF1=sum; ACC=-half
    dsp.program[3] = [0, 0, 0x1202, 0]; // EF2=-half
    dsp.sample(&mut ram, RamConfig { four_mbit: true }, 0, [0; 2])
        .unwrap();
    assert_eq!(&dsp.effects[..3], &[2304, 4608, -2304]);
}

#[test]
fn temp_pointer_moves_once_per_sample_and_reads_precede_parallel_writes() {
    let mut dsp = Dsp::default();
    let mut ram = vec![0; SOUND_RAM_SIZE];
    dsp.coefficients[0] = 0x4000;
    dsp.programmed = true;
    dsp.program[0] = [0, 0xAC00, 2, 0]; // EXTS0 * .5
    dsp.program[1] = [0x0080, 0, 2, 0]; // previous result -> TEMP0
    dsp.program[2] = [0x0100, 0, 2, 0]; // B=0 (clear accumulator)
    dsp.program[3] = [0x0100, 0x2000, 2, 0]; // previous sample's TEMP1 * .5
    dsp.program[4] = [0, 0, 0x1002, 0];
    for (input, output) in [(8000, 0), (-4000, 2000), (12000, -1000)] {
        dsp.sample(&mut ram, RamConfig { four_mbit: true }, 0, [input, 0])
            .unwrap();
        assert_eq!(dsp.effects[0], output);
    }
    // A simultaneous TEMP read/write must multiply the old data.
    dsp.decrement = 0;
    dsp.write(0xC02, (0x100000 >> 8) as u16).unwrap();
    dsp.program[0] = [0x0080, 0x2000, 2, 0];
    dsp.program[1] = [0, 0, 0x1102, 0];
    dsp.sample(&mut ram, RamConfig { four_mbit: true }, 0, [0; 2])
        .unwrap();
    assert_eq!(dsp.effects[1], 2048);
}

#[test]
fn shifter_clips_or_wraps_and_effect_stores_replace_the_previous_sixteen_bits() {
    for (shift, expected) in [(0, 24576), (1, 32767), (2, -16384), (3, 24576)] {
        let mut dsp = Dsp::default();
        let mut ram = vec![0; SOUND_RAM_SIZE];
        dsp.write(0xC02, (0x600000 >> 8) as u16).unwrap();
        dsp.programmed = true;
        dsp.program[0] = [0, 0, 0, 0]; // ACC=TEMP0
        dsp.program[1] = [0, 0, 0x1000 | (shift << 4), 0];
        dsp.sample(&mut ram, RamConfig { four_mbit: true }, 0, [0; 2])
            .unwrap();
        assert_eq!(dsp.effects[0], expected);
    }
    let mut dsp = Dsp::default();
    let mut ram = vec![0; SOUND_RAM_SIZE];
    dsp.write(0xC02, (0x600000 >> 8) as u16).unwrap();
    dsp.programmed = true;
    dsp.program[1] = [0, 0, 0x1000, 0];
    dsp.program[2] = [0, 0, 0x1000, 0];
    dsp.sample(&mut ram, RamConfig { four_mbit: true }, 0, [0; 2])
        .unwrap();
    assert_eq!(dsp.effects[0], 24576); // ST-228 p.31: last store wins.
}

#[test]
fn ring_table_linear_reads_use_two_step_latency_and_preserve_read_before_write() {
    let mut dsp = Dsp::default();
    let mut ram = vec![0; SOUND_RAM_SIZE];
    ram[0x4004..0x4006].copy_from_slice(&0x1234u16.to_be_bytes());
    dsp.programmed = true;
    dsp.addresses[0] = 2;
    dsp.program[1] = [0, 0, 0xA002, 0x8000]; // TABLE/MRD, NOFL
    dsp.program[2] = [0, 0x20, 2, 0]; // too early -> old memory latch
    dsp.program[3] = [0, 0x21, 2, 0]; // N+2 -> MEMS1
    dsp.program[4] = [0, 0xA040, 2, 0]; // MEMS1 * .5
    dsp.program[5] = [0, 0, 0x1002, 0];
    dsp.coefficients[0] = 0x4000;
    dsp.sample(&mut ram, RamConfig { four_mbit: true }, 2, [0; 2])
        .unwrap(); // RBP2=0x4000 byte base
    assert_eq!(dsp.mems[0], 0);
    assert_eq!(dsp.mems[1], 0x123400);
    assert_eq!(dsp.effects[0], 2330);
    // Ring address mask applies before RBP; NXADR wraps at each RBL.
    for rbl in 0..4 {
        dsp.decrement = 1;
        dsp.addresses[0] = ((0x2000u32 << rbl) - 2) as u16;
        dsp.program[1] = [0, 0, 0x2002, 0x8001];
        ram[0x4000..0x4002].copy_from_slice(&0xA980u16.to_be_bytes());
        dsp.sample(
            &mut ram,
            RamConfig { four_mbit: true },
            2 | (rbl << 7),
            [0; 2],
        )
        .unwrap();
        assert_eq!(dsp.mems[1], -22144 * 256);
    }
    // Simultaneous MRD/MWT returns the old RAM word and stores the shifter.
    dsp.decrement = 0;
    dsp.write(0xC02, (0x250000 >> 8) as u16).unwrap();
    dsp.program[0] = [0, 0, 0, 0];
    dsp.program[1] = [0, 0, 0xE002, 0x8000];
    dsp.addresses[0] = 0;
    dsp.sample(&mut ram, RamConfig { four_mbit: true }, 2, [0; 2])
        .unwrap();
    assert_eq!(&ram[0x4000..0x4002], &[0x25, 0]);
    assert_eq!(dsp.mems[1], -22144 * 256);
}

#[test]
fn floating_memory_format_has_independent_bit_patterns_and_bounded_error() {
    for (value, word) in [
        (0, 0x6000),
        (-1, 0xE7FF),
        (0x400000, 0),
        (-0x800000, 0x8000),
        (0x200000, 0x0800),
        (-0x400000, 0x8800),
        (0x7FF800, 0x07FF),
    ] {
        assert_eq!(pack(value), word);
        assert_eq!(unpack(word), value);
    }
    for value in (-0x800000..=0x7FFFFF).step_by(7919) {
        let decoded = unpack(pack(value));
        assert!(decoded <= value && value - decoded <= 2047);
    }
    let mut dsp = Dsp::default();
    let mut ram = vec![0; SOUND_RAM_SIZE];
    dsp.programmed = true;
    dsp.write(0xC02, (0x200000 >> 8) as u16).unwrap();
    dsp.program[1] = [0, 0, 0xC002, 0]; // floating TABLE write
    dsp.program[3] = [0, 0, 0xA002, 0]; // floating TABLE read
    dsp.program[5] = [0, 0x20, 2, 0];
    dsp.sample(&mut ram, RamConfig { four_mbit: true }, 0, [0; 2])
        .unwrap();
    assert_eq!(&ram[..2], &[8, 0]);
    assert_eq!(dsp.mems[0], 0x200000);
}

#[test]
fn y_fraction_and_address_latches_use_previous_step_values() {
    let mut dsp = Dsp::default();
    let mut ram = vec![0; SOUND_RAM_SIZE];
    dsp.mems[0] = 0x200000;
    dsp.programmed = true;
    dsp.program[0] = [0, 0xC000, 10, 0]; // YRL; old Y=0
    dsp.program[1] = [0, 0xC000, 0x1002, 0]; // now Y=0x400
    dsp.program[2] = [0, 0, 0x1102, 0];
    dsp.sample(&mut ram, RamConfig { four_mbit: true }, 0, [0; 2])
        .unwrap();
    assert_eq!(&dsp.effects[..2], &[0, 2048]);
    // FRCL loads the previous shifter result, consumed next instruction.
    dsp.decrement = 0;
    dsp.write(0xC02, (0x200000 >> 8) as u16).unwrap();
    dsp.program.fill([0; 4]);
    dsp.program[1] = [0, 0, 0x42, 0]; // FRCL=0x400
    dsp.program[2] = [0, 0x8000, 2, 0];
    dsp.program[3] = [0, 0, 0x1002, 0];
    dsp.sample(&mut ram, RamConfig { four_mbit: true }, 0, [0; 2])
        .unwrap();
    assert_eq!(dsp.effects[0], 2048);
    dsp.program.fill([0; 4]);
    dsp.mems[0] = 0x020000; // integer address 2
    dsp.program[0] = [0, 0, 0x82, 0]; // ADRL
    dsp.program[1] = [0, 0, 0xA002, 0x8002]; // ADREB, TABLE, linear
    dsp.program[3] = [0, 0x20, 2, 0];
    ram[4..6].copy_from_slice(&0x4321u16.to_be_bytes());
    dsp.sample(&mut ram, RamConfig { four_mbit: true }, 0, [0; 2])
        .unwrap();
    assert_eq!(dsp.mems[0], 0x432100);
}

#[test]
fn slot_send_wraps_mix_without_saturation_and_dsp_output_obeys_routing() {
    let mut scsp = Scsp::default();
    let mut ram = vec![0; SOUND_RAM_SIZE];
    scsp.dsp.add_slot(7, 32767);
    scsp.dsp.add_slot(7, 32767);
    assert_eq!(scsp.dsp.mix[0], 0);
    assert_eq!(scsp.dsp.slot_mix[0], -32);
    scsp.write16(0x400, 15).unwrap();
    scsp.write16(0x700, 0x4000).unwrap();
    // Half EXTS0 -> EFREG0 -> left only. Half EXTS1 -> EFREG1 -> right only.
    for (i, words) in [
        [0, 0xAC00, 2, 0],
        [0, 0, 0x1002, 0],
        [0, 0xAC40, 2, 0],
        [0, 0, 0x1102, 0],
    ]
    .into_iter()
    .enumerate()
    {
        for (j, word) in words.into_iter().enumerate() {
            scsp.write16(0x800 + (i * 8 + j * 2) as u32, word).unwrap();
        }
    }
    scsp.write16(0x16, 0xFF).unwrap();
    scsp.write16(0x36, 0xEF).unwrap();
    scsp.external = [8000, -12000];
    scsp.sample(&mut ram).unwrap();
    assert_eq!(scsp.drain(1), [4000, -6000]);
    assert_eq!(scsp.read16(0xEC0), Ok(4000));
    assert_eq!(scsp.read16(0xEC2), Ok((-6000i16) as u16));
    assert_eq!(scsp.dsp.mix[0], -32);
    scsp.write16(0x16, 0).unwrap();
    scsp.write16(0x36, 0).unwrap();
    scsp.sample(&mut ram).unwrap();
    assert_eq!(scsp.drain(1), [0, 0]);
    assert_eq!(scsp.dsp.mix, [0; 16]);
}

#[test]
fn reserved_instruction_fields_do_not_change_execution() {
    // Machi's reverb program reads a table word with MPRO8 set
    // (0000 0000 A000 0134); MPRO63 and MPRO44 are equally undecoded.
    let run = |reserved: [u16; 4]| {
        let mut dsp = Dsp {
            programmed: true,
            ..Dsp::default()
        };
        let mut ram = vec![0; SOUND_RAM_SIZE];
        ram[0x4000..0x4040]
            .iter_mut()
            .enumerate()
            .for_each(|(i, b)| *b = (i * 37) as u8);
        dsp.addresses[13] = 3;
        dsp.coefficients[0] = 0x4000;
        let program = [
            [0, 0, 0xA000, 0x0034], // TABLE/MRD from MADRS13
            [0, 0x0020, 0x0002, 0],
            [0, 0x0021, 0x0002, 0],      // MEMS1 after two steps
            [0x0080, 0xA040, 0x0002, 0], // MEMS1 * coefficient -> TEMP0
            [0, 0, 0x1002, 0],
        ];
        for (step, words) in program.into_iter().enumerate() {
            let mut words: [u16; 4] = words;
            for (word, bits) in words.iter_mut().zip(reserved) {
                *word |= bits;
            }
            dsp.program[step * 2 + 1] = words;
        }
        dsp.sample(&mut ram, RamConfig { four_mbit: true }, 2, [0; 2])
            .unwrap();
        (dsp.mems, dsp.temp[0], dsp.effects[0], dsp.accumulator, ram)
    };
    let plain = run([0; 4]);
    assert_ne!(plain.0[1], 0);
    for reserved in [
        [0x8000, 0, 0, 0],
        [0, 0x1000, 0, 0],
        [0, 0, 0, 0x100],
        [0, 0, 0, 0x180],
    ] {
        assert_eq!(run(reserved), plain, "{reserved:X?}");
    }
}

#[test]
fn illegal_memory_steps_and_reserved_ports_fail_without_faking_effects() {
    for words in [[0, 0, 0x2000, 0], [0, 0, 0x4000, 0], [0, 0x8FC0, 0, 0]] {
        let mut dsp = Dsp {
            programmed: true,
            ..Dsp::default()
        };
        dsp.program[0] = words;
        assert!(
            dsp.sample(
                &mut vec![0; SOUND_RAM_SIZE],
                RamConfig { four_mbit: true },
                0,
                [0; 2]
            )
            .is_err()
        );
    }
}

#[test]
fn relaxed_zero_runs_drain_both_read_stages_and_restart_after_live_steps() {
    use crate::sound::wire::Wire;

    for start in [0, 1, 54, 55, 60, 61] {
        let mut scsp = Scsp::default();
        // A live word on either side of the mask boundary. Clear ACC,
        // then have a later word publish the preceding zero word's result.
        scsp.dsp.write(0x800 + 62 * 8 + 4, 2).unwrap();
        scsp.dsp.write(0x800 + 67 * 8 + 4, 0x1000).unwrap();
        scsp.dsp.temp[0] = 0x123400;
        scsp.dsp.nonzero_temp = 1;
        scsp.dsp.accumulator = -45;
        scsp.dsp.reads = [Some(2), Some(7)];
        let mut ram = vec![0; SOUND_RAM_SIZE];
        let mut reference = scsp.clone();
        for end in start + 1..=124 {
            reference.sample_cycle(end - 1, &mut ram).unwrap();
            reference.memory_owner = None;
            let mut fast = scsp.clone();
            fast.relaxed_cycles(start, end, &mut ram).unwrap();
            let (mut actual, mut expected) = (Vec::new(), Vec::new());
            fast.put(&mut actual);
            reference.put(&mut expected);
            assert!(actual == expected, "range {start}..{end}");
        }
        assert_eq!(reference.dsp.memory, if start % 2 == 0 { 2 } else { 7 });
        assert_eq!(reference.dsp.effects[0], 0x1234);
    }
}
