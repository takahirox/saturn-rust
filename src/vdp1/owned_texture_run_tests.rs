//! Compare owned runs against the original one-clock engine at every host cut.
use super::*;

fn command(v: &mut Vdp1, at: usize, values: &[(usize, u16)]) {
    for &(offset, value) in values {
        v.vram[at + offset..at + offset + 2].copy_from_slice(&value.to_be_bytes());
    }
}
fn scene(mode: u16, kind: u16, runs: bool) -> Vdp1 {
    let mut v = Vdp1 {
        owned_texture_runs: runs,
        ..Vdp1::default()
    };
    command(&mut v, 0, &[(0, 9), (20, 63), (22, 31)]);
    command(
        &mut v,
        32,
        &[
            (0, kind),
            (4, mode),
            (6, 0x200),
            (8, 0x100),
            (10, 0x104),
            (12, 2),
            (14, 2),
            (16, 5),
            (18, 3),
            (20, 4),
            (22, 8),
            (24, 1),
            (26, 6),
            (28, 0x300),
        ],
    );
    command(&mut v, 64, &[(0, 0x8000)]);
    for (i, word) in v.vram[0x800..0x1000]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .enumerate()
    {
        word.copy_from_slice(&[0x0123u16, 0xF456, 0x789A, 0xFFFF][i % 4].to_be_bytes());
    }
    for i in 0..16 {
        command(&mut v, 0x1000 + i * 2, &[(0, 0x8000 | (i as u16 * 37))]);
    }
    for i in 0..4 {
        command(&mut v, 0x1800 + i * 2, &[(0, 0x4210 + i as u16)]);
    }
    for buffer in &mut v.buffers {
        for (i, word) in buffer.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            word.copy_from_slice(&(if i % 2 == 0 { 0x801Fu16 } else { 0 }).to_be_bytes());
        }
    }
    v.write16(REGISTERS + 2, 2).unwrap();
    v.write16(REGISTERS + 4, 1).unwrap();
    v
}
fn assert_same(candidate: &Vdp1, reference: &mut Vdp1, context: &str) {
    // Compare every retained field, including partial fetches, sampled pixels,
    // erase/blank budgets, both buffers and the ordered display journal.
    assert!(candidate.state_valid(), "invalid VDP1 progress: {context}");
    reference.owned_texture_runs = candidate.owned_texture_runs;
    if candidate.phase != reference.phase {
        let summary = |v: &Vdp1| {
            (
                v.phase,
                v.drawing.as_ref().map(|d| {
                    (
                        d.row,
                        d.rows,
                        d.texture,
                        d.line.as_ref().map(|l| (l.dot, l.last)),
                    )
                }),
                v.pending_pixel.as_ref().map(|p| p.clocks),
                v.stop_remaining,
                v.blank_remaining,
            )
        };
        eprintln!(
            "candidate={:?}, reference={:?}",
            summary(candidate),
            summary(reference)
        );
    }
    macro_rules! same_field {
        ($($field:ident),*) => {$(assert!(candidate.$field == reference.$field,
            "VDP1 field {} differs: {context}", stringify!($field));)*};
    }
    same_field!(
        phase,
        running,
        blank_remaining,
        drawing,
        pending_pixel,
        erasing,
        draw,
        edsr,
        lopr,
        copr,
        command_words,
        command_read,
        stop_remaining,
        display_journal,
        buffers,
        vram
    );
    assert!(
        candidate == &*reference,
        "full VDP1 state differs: {context}"
    );
    reference.owned_texture_runs = false;
}
#[test]
fn owned_run_crosses_real_texture_fetches_with_the_original_clock_count() {
    let mut candidate = scene(0xC0, 0, true);
    let mut reference = scene(0xC0, 0, false);
    for v in [&mut candidate, &mut reference] {
        v.vblank = true;
        v.blank_remaining = 200;
    }
    candidate.advance(64).unwrap();
    reference.advance(64).unwrap();
    assert!(candidate.drawing.as_ref().unwrap().texture_pending(0));
    assert_eq!(candidate.try_draw_run(23, true, false), 0);
    assert_eq!(candidate.try_draw_run(23, false, true), 0);
    assert_eq!(candidate.try_draw_run(23, false, false), 23);
    for _ in 0..23 {
        reference.advance(1).unwrap();
    }
    assert_same(
        &candidate,
        &mut reference,
        "23 clocks across retained-word boundaries",
    );
}
#[test]
fn owned_runs_match_one_clock_execution_across_ports_modes_and_control_cuts() {
    for color in 0..=5 {
        for effect in [0, 1, 2, 3, 4, 6, 7, 0xC0] {
            for kind in [0, 0x32] {
                let mode = (color << 3)
                    | effect
                    | if kind & 15 == 2 && color % 2 == 0 {
                        0x1000
                    } else {
                        0
                    };
                let mut candidate = scene(mode, kind, true);
                let mut reference = scene(mode, kind, false);
                let mut completed = false;
                for cut in 0..128 {
                    let clocks = [1, 2, 3, 5, 17, 65, 127][cut % 7];
                    let vram_busy = cut % 4 == 2;
                    let framebuffer_busy = cut % 9 == 7;
                    if cut == 6 {
                        for v in [&mut candidate, &mut reference] {
                            for word in v.vram[0x800..0x880].as_chunks_mut::<2>().0 {
                                word.copy_from_slice(&0x8ABCu16.to_be_bytes());
                            }
                        }
                    }
                    if cut == 7 && effect & 1 != 0 {
                        for v in [&mut candidate, &mut reference] {
                            v.write16(REGISTERS + 0x0C, 0).unwrap();
                        }
                    }
                    if cut == 9 {
                        for v in [&mut candidate, &mut reference] {
                            v.hblank_in();
                            v.vblank_in(1408, 38);
                        }
                    }
                    let actual = candidate
                        .advance_with_bus(clocks, vram_busy, framebuffer_busy)
                        .unwrap();
                    let mut expected = false;
                    for _ in 0..clocks {
                        expected |= reference
                            .advance_with_bus(1, vram_busy, framebuffer_busy)
                            .unwrap();
                    }
                    assert_eq!(actual, expected, "mode={mode:X},kind={kind:X},cut={cut}");
                    assert_same(
                        &candidate,
                        &mut reference,
                        &format!("mode={mode:X},kind={kind:X},cut={cut}"),
                    );
                    if !candidate.busy() {
                        completed = true;
                        break;
                    }
                }
                assert!(completed, "bounded original command must finish");
            }
        }
    }
}

#[test]
fn endr_keeps_the_elapsed_prefix_before_its_last_clock() {
    for runs in [false, true] {
        let mut v = scene(0xC0, 0, runs);
        // Clip command (32) plus two sprite words (4), then ENDR's 30 clocks.
        // Sprite decode consumes the first 28. One texture clock precedes stop.
        v.advance(36).unwrap();
        v.write16(REGISTERS + 12, 0).unwrap();
        assert!(!v.advance(30).unwrap());
        assert!(!v.running);
        assert_eq!(v.phase, 1);
        assert_eq!(v.edsr & 2, 0);
        assert!(v.drawing.is_none());
    }
}

#[test]
fn texel_row_spans_match_one_clock_execution_on_wide_one_to_one_rows() {
    // Horizontal rows at one character dot per screen dot, with end codes
    // disabled: the per-row span path. Random cuts and VRAM contention leave
    // every overlap phase at a character-word boundary.
    let mut seed = 0x1234_5678u32;
    let mut random = move |n: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) % n
    };
    // Positions: whole rows, rows pre-clipped to start part-way, and rows cut
    // by the 63x31 system clip; progressive and both interlaced fields.
    let layouts = [
        (2u16, 0x02u16),
        (0xFFF6, 0x02),
        (40, 0x02),
        (2, 0x0A),
        (40, 0x0E),
    ];
    for color in [0u16, 1, 2, 4] {
        for extra in [0x80u16, 0xC0] {
            for (flip, (x, fbcr)) in [0u16, 0x10]
                .into_iter()
                .flat_map(|f| layouts.map(|l| (f, l)))
            {
                let build = |runs| {
                    let mut v = scene((color << 3) | extra, flip, runs);
                    // 64x4 characters at (x, 2).
                    command(&mut v, 32, &[(10, 0x0804), (12, x)]);
                    v.write16(REGISTERS + 2, fbcr).unwrap();
                    v
                };
                let (mut candidate, mut reference) = (build(true), build(false));
                let mut completed = false;
                for cut in 0..4000 {
                    let clocks = 1 + random(9);
                    let vram_busy = random(10) < 3;
                    let actual = candidate
                        .advance_with_bus(clocks, vram_busy, false)
                        .unwrap();
                    let mut expected = false;
                    for _ in 0..clocks {
                        expected |= reference.advance_with_bus(1, vram_busy, false).unwrap();
                    }
                    let context = format!(
                        "color={color},extra={extra:X},flip={flip:X},x={x:X},fbcr={fbcr:X},cut={cut}"
                    );
                    assert_eq!(actual, expected, "{context}");
                    assert_same(&candidate, &mut reference, &context);
                    if !candidate.busy() {
                        completed = true;
                        break;
                    }
                }
                assert!(completed, "the command must finish");
            }
        }
    }
}

#[test]
fn bank_rows_keep_latched_words_across_host_cuts_and_vram_wrap() {
    for mode in [0x80, 0xA0] {
        for source in [0x100, 0xFFFE] {
            let build = |runs| {
                let mut v = scene(mode, 0, runs);
                command(&mut v, 0, &[(20, 511)]);
                command(&mut v, 32, &[(6, 0x5E30), (8, source), (10, 0x2004)]);
                v.vram[VRAM_SIZE - 16..].fill(0x7C);
                v
            };
            let (mut candidate, mut reference) = (build(true), build(false));
            let mut changed = false;
            for (cut, clocks) in [15, 19, 36, 13, 12, 17, 64, 33, 128, 5]
                .into_iter()
                .cycle()
                .take(128)
                .enumerate()
            {
                // The already latched word must survive a write to its source
                // between advances. Subsequent reads use the current VRAM.
                if let Some((address, word)) = candidate.drawing.as_ref().and_then(|d| d.texture) {
                    let value = !word;
                    for v in [&mut candidate, &mut reference] {
                        command(v, address, &[(0, value)]);
                    }
                    changed = true;
                }
                let busy = cut % 11 == 8;
                let actual = candidate.advance_with_bus(clocks, busy, false).unwrap();
                let mut expected = false;
                for _ in 0..clocks {
                    expected |= reference.advance_with_bus(1, busy, false).unwrap();
                }
                assert_eq!(actual, expected);
                assert_same(
                    &candidate,
                    &mut reference,
                    &format!("{mode} {source} {cut}"),
                );
                if !candidate.busy() {
                    break;
                }
            }
            assert!(changed && !candidate.busy());
        }
    }
}

/// A command table of generated draw commands over generated characters:
/// every command code and CMDPMOD bit, vertices on, across and outside the
/// clipping areas, every framebuffer layout and both interlaced fields.
fn generated(seed: u32, runs: bool) -> Vdp1 {
    let mut state = seed.wrapping_mul(0x9E37_79B9) ^ 0x5DEE_CE66;
    let mut random = move |n: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    };
    let mut v = Vdp1 {
        owned_texture_runs: runs,
        ..Vdp1::default()
    };
    // Characters dense in end codes and transparent dots, at every depth.
    for byte in &mut v.vram[0x1000..] {
        *byte = match random(8) {
            0 => 0xFF,
            1 => 0,
            2 => 0x0F,
            3 => 0xF0,
            4 => 0x40,
            _ => random(256) as u8,
        };
    }
    for buffer in &mut v.buffers {
        for byte in buffer.iter_mut() {
            *byte = random(256) as u8;
        }
    }
    let coordinate = |random: &mut dyn FnMut(u32) -> u32| -> u16 {
        match random(12) {
            0 => (random(2048) as i32 - 1024) as u16,
            1 => (random(160) as i32 - 80) as u16,
            _ => (random(72) as i32 - 4) as u16,
        }
    };
    let mut at = 0;
    let (clip_x, clip_y) = (random(80) as u16, random(60) as u16);
    command(&mut v, at, &[(0, 9), (20, clip_x), (22, clip_y)]);
    at += 32;
    let (left, top) = (random(40) as u16, random(30) as u16);
    command(
        &mut v,
        at,
        &[
            (0, 8),
            (12, left),
            (14, top),
            (20, left + random(40) as u16),
            (22, top + random(30) as u16),
        ],
    );
    at += 32;
    if random(3) == 0 {
        command(
            &mut v,
            at,
            &[(0, 10), (12, random(9) as u16), (14, random(9) as u16)],
        );
        at += 32;
    }
    for _ in 0..2 + random(4) {
        let kind = [0, 0, 1, 1, 2, 2, 2, 4, 4, 5, 6, 3, 7][random(13) as usize];
        let color = match random(10) {
            0 => 6 + random(2) as u16,
            n => n as u16 % 6,
        };
        let mut mode = color << 3 | [0, 0, 0, 0, 4, 4, 1, 2, 3, 5, 6, 7][random(12) as usize];
        for (odds, bit) in [
            (2, 0x80),
            (3, 0x40),
            (6, 0x100),
            (4, 0x400),
            (2, 0x200),
            (8, 0x800),
            (5, 0x1000),
            (12, 0x8000),
        ] {
            if random(odds) == 0 {
                mode |= bit;
            }
        }
        let zoom = [0, 5, 6, 7, 9, 10, 11, 13, 14, 15, 1, 4][random(12) as usize];
        let control = kind | (random(4) as u16 * 0x10) | if kind == 1 { zoom << 8 } else { 0 };
        let (wide, tall) = (random(4) == 0, random(4) == 0);
        let size = (1 + random(if wide { 8 } else { 3 }) as u16) << 8
            | (1 + random(if tall { 40 } else { 12 }) as u16);
        let mut words = vec![
            (0, control),
            (4, mode),
            (
                6,
                if color == 1 {
                    0x300 + random(4) as u16 * 4
                } else {
                    random(0x10000) as u16
                },
            ),
            (8, 0x200 + random(0x400) as u16),
            (10, size),
            (28, 0x380 + random(4) as u16),
        ];
        for vertex in 0..4 {
            let (x, y) = if kind == 1 && vertex == 1 {
                // A scaled sprite's display size, sometimes negative.
                (
                    (random(60) as i32 - if random(6) == 0 { 30 } else { 0 }) as u16,
                    (random(40) as i32 - if random(6) == 0 { 20 } else { 0 }) as u16,
                )
            } else {
                (coordinate(&mut random), coordinate(&mut random))
            };
            words.push((12 + vertex * 4, x));
            words.push((14 + vertex * 4, y));
        }
        if random(5) == 0 {
            // A flat row or column: the pre-clipped and one-to-one rows.
            let (x, y) = (random(60) as u16, random(40) as u16);
            let (w, h) = (random(70) as u16, random(6) as u16);
            for (vertex, (px, py)) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
                .into_iter()
                .enumerate()
            {
                words.push((12 + vertex * 4, px));
                words.push((14 + vertex * 4, py));
            }
        }
        command(&mut v, at, &words);
        at += 32;
    }
    command(&mut v, at, &[(0, 0x8000)]);
    for i in 0..64 {
        command(&mut v, 0x1800 + i * 2, &[(0, random(0x10000) as u16)]);
    }
    for i in 0..32 {
        command(&mut v, 0x1C00 + i * 2, &[(0, random(0x10000) as u16)]);
    }
    // Every framebuffer layout, half of them erased in the vertical blank.
    v.write16(
        REGISTERS,
        [0, 0, 0, 1, 2, 3, 4][random(7) as usize] | (random(2) as u16 * 8),
    )
    .unwrap();
    v.erase_latched = [
        [0x1234, 0x5555, 0x00FF][random(3) as usize],
        (random(8) as u16) << 9 | random(40) as u16,
        (1 + random(40) as u16) << 9 | random(240) as u16,
    ];
    v.write16(REGISTERS + 2, 2).unwrap();
    // Single and double interlace on either field, and each sampled parity
    // of a high-speed shrink: latched as a framebuffer change latches them.
    v.draw_control = [0, 0, 0, 0x08, 0x0C, 0x10, 0x18, 0x1C][random(8) as usize];
    v.write16(REGISTERS + 4, 1).unwrap();
    v
}

#[test]
fn row_runs_match_one_clock_execution_on_generated_command_tables() {
    let (mut drawn, mut erased) = (0u64, 0u64);
    for seed in 0..200u32 {
        let mut state = seed ^ 0xA5A5_1234;
        let mut random = move |n: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % n
        };
        // Runs that read their own character words, runs that leave every
        // read to the one-clock engine, and the one-clock engine itself.
        let mut owned = generated(seed, true);
        let mut plain = generated(seed, false);
        let mut reference = generated(seed, false);
        let mut completed = false;
        let mut blanked = false;
        for cut in 0..200_000 {
            let clocks = match random(6) {
                0 => 1 + random(3),
                1 => 1 + random(400),
                _ => 2 + random(60),
            };
            let vram_busy = random(12) == 0;
            let framebuffer_busy = random(40) == 0;
            if random(50) == 0 {
                // A character or table word changes under the command.
                let (address, value) = (0x1000 + random(0x3000) as usize * 2, random(0x10000));
                for v in [&mut owned, &mut plain, &mut reference] {
                    command(v, address, &[(0, value as u16)]);
                }
            }
            if random(4000) == 0 {
                for v in [&mut owned, &mut plain, &mut reference] {
                    v.write16(REGISTERS + 0x0C, 0).unwrap();
                }
            }
            if random(if blanked { 600 } else { 60 }) == 0 {
                // A vertical blank begins, of a random length, and its first
                // HBlank-in starts the erase where the mode has one.
                blanked = true;
                let lines = 1 + random(40);
                for v in [&mut owned, &mut plain, &mut reference] {
                    v.vblank_in(1820, lines);
                    v.hblank_in();
                }
                erased += u64::from(reference.erasing.is_some());
            }
            let mut expected = false;
            for _ in 0..clocks {
                expected |= reference
                    .advance_with_bus(1, vram_busy, framebuffer_busy)
                    .unwrap();
            }
            let context = format!("seed={seed},cut={cut},clocks={clocks}");
            for candidate in [&mut owned, &mut plain] {
                let actual = candidate
                    .advance_with_bus(clocks, vram_busy, framebuffer_busy)
                    .unwrap();
                assert_eq!(actual, expected, "{context}");
                let runs = candidate.owned_texture_runs;
                assert_same(candidate, &mut reference, &context);
                candidate.owned_texture_runs = runs;
            }
            drawn += u64::from(clocks);
            // The table has ended and so has any erase: the erase goes on
            // alone after the last command.
            if !reference.busy() && reference.erasing.is_none() {
                completed = true;
                break;
            }
        }
        assert!(completed, "seed={seed}: the command table must end");
    }
    assert!(drawn > 1_000_000, "the tables drew for {drawn} clocks");
    assert!(erased > 100, "{erased} blank erases began");
}

#[test]
fn idle_blank_erase_splits_a_call_longer_than_its_phase_counter() {
    let build = || {
        let mut v = Vdp1::default();
        v.write16(REGISTERS, 8).unwrap();
        v.erase_latched = [0x1234, 0, 63 << 9 | 255];
        v.vblank_in(1820, 40);
        v.hblank_in();
        assert_eq!(v.erasing.as_ref().map(|e| e.capacity), Some(72_800));
        v
    };
    let (mut candidate, mut reference) = (build(), build());
    // 60,000 clocks times the erase's capacity exceeds `u32`.
    candidate.advance(60_000).unwrap();
    for _ in 0..60_000 {
        reference.advance(1).unwrap();
    }
    assert!(candidate.erasing.is_some());
    assert_same(&candidate, &mut reference, "one idle call of 60,000 clocks");
}

#[test]
fn row_runs_wrap_character_addresses_at_the_end_of_vram() {
    for mode in [0x00, 0x08, 0x10, 0x28, 0x80, 0x1028] {
        for kind in [0, 2] {
            let build = |runs| {
                let mut v = scene(mode, kind, runs);
                // Characters that start in the last word of VRAM.
                command(&mut v, 32, &[(8, 0xFFFF)]);
                for (i, byte) in v.vram[VRAM_SIZE - 8..].iter_mut().enumerate() {
                    *byte = 0x12 + i as u8 * 0x11;
                }
                v
            };
            let (mut candidate, mut reference) = (build(true), build(false));
            let mut wrapped = false;
            for (cut, clocks) in [3, 2, 5, 1, 7, 4, 2, 9]
                .into_iter()
                .cycle()
                .take(2000)
                .enumerate()
            {
                let actual = candidate.advance(clocks).unwrap();
                let mut expected = false;
                for _ in 0..clocks {
                    expected |= reference.advance(1).unwrap();
                }
                assert_eq!(actual, expected);
                assert_same(
                    &candidate,
                    &mut reference,
                    &format!("{mode:X} {kind} {cut}"),
                );
                wrapped |= reference
                    .drawing
                    .as_ref()
                    .and_then(|d| d.texture)
                    .is_some_and(|(address, _)| address < 0x100);
                if !candidate.busy() {
                    break;
                }
            }
            assert!(!candidate.busy() && wrapped, "{mode:X} {kind}");
        }
    }
}

#[test]
fn command_fetch_runs_leave_an_invalid_table_address_to_the_one_clock_engine() {
    for pc in [16, VRAM_SIZE - 16] {
        let build = || {
            let mut v = scene(0, 4, true);
            v.pc = pc;
            v
        };
        let (mut candidate, mut reference) = (build(), build());
        let actual = candidate.advance(40);
        let mut expected = Ok(false);
        for _ in 0..40 {
            expected = reference.advance(1);
            if expected.is_err() {
                break;
            }
        }
        assert!(expected.is_err());
        assert_eq!(actual, expected);
        assert_same(&candidate, &mut reference, "invalid table address");
    }
}
