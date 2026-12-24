use super::*;
use crate::bus::{Bus, Memory};

fn original_image(source: &str) -> Vec<u8> {
    let mut bytes = vec![0; crate::bus::BIOS_SIZE];
    for line in source.lines().filter(|s| !s.starts_with('#')) {
        let mut words = line.split_whitespace();
        let Some(at) = words.next() else { continue };
        let at = usize::from_str_radix(at, 16).unwrap();
        for (i, word) in words.enumerate() {
            bytes[at + i * 2..at + i * 2 + 2]
                .copy_from_slice(&u16::from_str_radix(word, 16).unwrap().to_be_bytes());
        }
    }
    bytes
}

#[test]
fn saving_before_video_delivery_does_not_replay_the_captured_field() {
    fn deliver(board: &mut crate::Machine, renderer: &mut Renderer) {
        for chunk in board.take_video_chunks() {
            renderer.replay_bytes(&chunk).unwrap();
        }
        assert_eq!(renderer.frames(), board.frames());
    }

    let image = original_image(include_str!("../../../tests/fixtures/slave-raster.hex"));
    for (fast, lean) in [(true, true), (true, false), (false, false)] {
        let mut board = crate::Machine::new();
        let mut renderer = Renderer::default();
        assert!(board.enable_video_transport(true));
        board.set_fast_mode(fast);
        board.set_lean_cpu(lean);
        board.reset(crate::Boot::ExternalBios(&image)).unwrap();
        board.advance_video_field().unwrap();
        deliver(&mut board, &mut renderer);

        // Capture the board first, then deliver the flushed field to the renderer.
        board.advance_video_field().unwrap();
        let state = board.save_state().unwrap();
        deliver(&mut board, &mut renderer);
        assert_eq!(renderer.frames(), 2);
        assert!(state == board.save_state().unwrap());
        let mut restored = board.prepare_state(&state).unwrap();
        let mut screen = Renderer::prepare_state(&renderer.save_state().unwrap()).unwrap();

        board.advance_video_field().unwrap();
        restored.advance_video_field().unwrap();
        deliver(&mut board, &mut renderer);
        deliver(&mut restored, &mut screen);
        assert_eq!(screen.frames(), 3);
        assert!(screen.framebuffer().unwrap() == renderer.framebuffer().unwrap());
    }
}

#[test]
fn long_paused_self_refresh_run_stays_within_each_video_chunk_clock_budget() {
    let mut image = original_image(include_str!("../../../tests/fixtures/refresh.hex"));
    assert_eq!(&image[0x4242..0x4244], &0x2A92u16.to_be_bytes());
    image[0x4242..0x4244].copy_from_slice(&9u16.to_be_bytes());
    let (mut reference, mut producer) = (crate::Machine::new(), crate::Machine::new());
    let mut consumer = Renderer::default();
    assert!(producer.enable_video_transport(true));
    for _ in 0..2 {
        for m in [&mut reference, &mut producer] {
            m.reset(crate::Boot::ExternalBios(&image)).unwrap();
            m.run_steps(6000).unwrap();
        }
        let chunks = producer.take_video_chunks();
        assert!(
            chunks.len() > 1,
            "clock budget must split long debugger runs"
        );
        for bytes in chunks {
            consumer.replay_bytes(&bytes).unwrap();
        }
        assert_eq!(reference.cpu, producer.cpu);
        assert_eq!(reference.slave, producer.slave);
        assert_eq!(reference.clocks, producer.clocks);
        assert_eq!(reference.loop_state_hashes(), producer.loop_state_hashes());
        assert_eq!(
            reference.framebuffer().unwrap(),
            consumer.framebuffer().unwrap()
        );
        assert_eq!(reference.drain_audio(8192), producer.drain_audio(8192));
        assert_eq!(producer.frames(), consumer.frames());
    }
}

#[test]
fn external_video_chunks_replay_original_guests_and_cold_reset_without_live_ram() {
    for (source, marker) in [
        (
            include_str!("../../../tests/fixtures/rotation-fetch-tile.hex"),
            0x0600DC0C,
        ),
        (
            include_str!("../../../tests/fixtures/rotation-fetch-rbg1.hex"),
            0x0600DC0C,
        ),
        (
            include_str!("../../../tests/fixtures/sprite-rotation16.hex"),
            0x0600DE18,
        ),
        (
            include_str!("../../../tests/fixtures/sprite-interlace.hex"),
            0x0600DF34,
        ),
    ] {
        let image = original_image(source);
        let (mut reference, mut producer) = (crate::Machine::new(), crate::Machine::new());
        let mut consumer = Renderer::default();
        assert!(producer.enable_video_transport(true));
        let mut chunk_count = 0;
        for _ in 0..2 {
            for m in [&mut reference, &mut producer] {
                m.reset(crate::Boot::ExternalBios(&image)).unwrap();
            }
            for _ in 0..32 {
                reference.advance_video_field().unwrap();
                producer.advance_video_field().unwrap();
                for bytes in producer.take_video_chunks() {
                    consumer.replay_bytes(&bytes).unwrap();
                    chunk_count += 1;
                }
                assert_eq!(reference.cpu, producer.cpu);
                assert_eq!(reference.slave, producer.slave);
                assert_eq!(reference.clocks, producer.clocks);
                assert_eq!(reference.loop_state_hashes(), producer.loop_state_hashes());
                assert_eq!(reference.video_dimensions(), consumer.dimensions());
                assert_eq!(
                    reference.framebuffer().unwrap(),
                    consumer.framebuffer().unwrap()
                );
                assert_eq!(reference.drain_audio(8192), producer.drain_audio(8192));
                assert_eq!(consumer.frames(), producer.frames());
                assert!(producer.video_transport_enabled());
                if reference.bus.read32(marker) == Ok(0x600D) {
                    break;
                }
            }
            assert_eq!(producer.bus.read32(marker), Ok(0x600D));
            assert!(
                producer.framebuffer().is_err(),
                "external output must not fall back to a stale local image"
            );
        }
        assert!(chunk_count > 1, "real producer chunks must be replayed");
    }
}

#[test]
fn queued_original_rotation_and_interlace_guests_match_pixels_cpu_and_reset() {
    for (source, marker) in [
        (
            include_str!("../../../tests/fixtures/rotation-fetch-tile.hex"),
            0x0600DC0C,
        ),
        (
            include_str!("../../../tests/fixtures/rotation-fetch-bitmap.hex"),
            0x0600DC0C,
        ),
        (
            include_str!("../../../tests/fixtures/rotation-fetch-rbg1.hex"),
            0x0600DC0C,
        ),
        (
            include_str!("../../../tests/fixtures/sprite-rotation16.hex"),
            0x0600DE18,
        ),
        (
            include_str!("../../../tests/fixtures/sprite-rotation8.hex"),
            0x0600DE18,
        ),
        (
            include_str!("../../../tests/fixtures/sprite-interlace.hex"),
            0x0600DF34,
        ),
    ] {
        let image = original_image(source);
        let (mut reference, mut queued) = (crate::Machine::new(), crate::Machine::new());
        assert!(queued.enable_video_journal(true));
        for _ in 0..2 {
            for m in [&mut reference, &mut queued] {
                m.reset(crate::Boot::ExternalBios(&image)).unwrap();
            }
            for _ in 0..32 {
                reference.advance_video_field().unwrap();
                queued.advance_video_field().unwrap();
                if reference.bus.read32(marker) == Ok(0x600D) {
                    break;
                }
            }
            assert_eq!(reference.bus.read32(marker), Ok(0x600D));
            assert_eq!(queued.bus.read32(marker), Ok(0x600D));
            assert_eq!(reference.cpu, queued.cpu);
            assert_eq!(reference.slave, queued.slave);
            assert_eq!(reference.clocks, queued.clocks);
            assert_eq!(reference.loop_state_hashes(), queued.loop_state_hashes());
            assert_eq!(reference.video_dimensions(), queued.video_dimensions());
            assert_eq!(reference.framebuffer(), queued.framebuffer());
            assert_eq!(reference.drain_audio(8192), queued.drain_audio(8192));
            reference.advance_video_field().unwrap();
            queued.advance_video_field().unwrap();
            assert_eq!(reference.framebuffer(), queued.framebuffer());
            assert!(queued.video_journal_enabled());
        }
    }
}

fn same_queued_board(reference: &Bus, queued: &Bus) {
    queued.drain_video_journal();
    let domain = queued.video_domain.as_ref().unwrap().borrow();
    same(reference, &domain.renderer);
    assert_eq!(reference.main_clocks, queued.main_clocks);
    assert_eq!(reference.vdp2.vram, queued.vdp2.vram);
    assert_eq!(reference.vdp2.cram, queued.vdp2.cram);
    assert_eq!(
        reference.vdp1.display_surface().bytes,
        queued.vdp1.display_surface().bytes
    );
    assert_eq!(
        queued.vdp1.display_surface().bytes,
        domain.renderer.sprites.display_surface().bytes
    );
    assert!(
        queued.vdp2.display_fetch.trace.borrow().is_empty(),
        "acquisition belongs to consumer"
    );
}

#[test]
fn queued_board_preserves_future_board_clock_catchup_and_video_mutations() {
    for advanced in [false, true] {
        for fast in [false, true] {
            let (mut reference, mut queued) = (Bus::default(), Bus::default());
            for board in [&mut reference, &mut queued] {
                board.change_system_clock(fast);
                for (offset, value) in [
                    (0, 0x8000),
                    (0x10, 0x4444),
                    (0x12, 0x4444),
                    (0x20, 0x101),
                    (0x28, 2),
                    (0x78, 1),
                    (0x7C, 1),
                    (0xF8, 1),
                ] {
                    board.write16(VDP2 + offset, value).unwrap();
                }
                board.vdp2.vram[..0x40000].fill(0x11);
                board.write16(crate::vdp2::CRAM + 2, 0x801F).unwrap();
            }
            reference.literal_display = true;
            assert!(queued.enable_video_journal(true));
            for (index, span) in [1, 3, 7, 13, 31, 64].into_iter().enumerate() {
                for board in [&mut reference, &mut queued] {
                    if advanced {
                        board.main_clocks += u64::from(span);
                        board
                            .advance_isolated_segment::<true>(span, false, false)
                            .unwrap();
                    } else {
                        board
                            .advance_isolated_segment::<false>(span, false, false)
                            .unwrap();
                    }
                }
                same_queued_board(&reference, &queued);
                for board in [&mut reference, &mut queued] {
                    board.write16(VDP2 + 0x70, (index * 3) as u16).unwrap();
                    board
                        .write16(
                            crate::vdp2::CRAM + 2,
                            if index & 1 == 0 { 0x83E0 } else { 0x801F },
                        )
                        .unwrap();
                }
            }
            for board in [&mut reference, &mut queued] {
                board.set_pal(true);
                board.change_system_clock(!fast);
            }
            same_queued_board(&reference, &queued);
            for board in [&mut reference, &mut queued] {
                board.system_reset();
            }
            same_queued_board(&reference, &queued);
            assert!(queued.video_journal_enabled());
        }
    }
}

#[test]
fn queued_board_installs_a_change_latched_after_vblank_out_before_line_zero() {
    // ST-013 §4.2: FBCR written right after VBlank-OUT (a retail FMV writes it
    // from that interrupt) is latched at the first HBlank-in and changes this
    // field. The consumer must compose line 0 from the new front.
    const FIELD: u32 = 263 * 1708;
    let (mut reference, mut queued) = (Bus::default(), Bus::default());
    for board in [&mut reference, &mut queued] {
        for (address, value) in [(VDP2, 0x8000), (VDP2 + 0xE0, 0x20), (VDP2 + 0xF0, 1)] {
            board.write16(address, value).unwrap();
        }
        board.write16(crate::vdp1::REGISTERS + 2, 2).unwrap();
        board.vdp1.install_display_surface(surface(0x801F));
        board.vdp1.draw_buffer_mut()[..2].copy_from_slice(&0xFC00u16.to_be_bytes());
    }
    assert!(queued.enable_video_journal(true));
    let mut previous = 0;
    for (target, request, front) in [
        (FIELD, true, 0x801F),
        (FIELD + 1279, false, 0x801F),
        (FIELD + 1280, false, 0xFC00),
        // After the prohibited window, a request waits for the next field.
        (FIELD + 3 * 1708, true, 0xFC00),
        (2 * FIELD + 1279, false, 0xFC00),
        (2 * FIELD + 1280, false, 0x801F),
    ] {
        for board in [&mut reference, &mut queued] {
            board.advance_main_clocks(target - previous, 0).unwrap();
        }
        same_queued_board(&reference, &queued);
        assert_eq!(queued.vdp1.display_pixel(0, 0), front);
        if target == FIELD + 1280 {
            assert_eq!(&reference.vdp2.scanning[..4], &[0, 0, 255, 255]);
        }
        if request {
            for board in [&mut reference, &mut queued] {
                board.write16(crate::vdp1::REGISTERS + 2, 3).unwrap();
            }
        }
        previous = target;
    }
}

#[test]
fn queued_board_records_captured_front_pixel_at_its_real_completion() {
    let (mut reference, mut queued) = (Bus::default(), Bus::default());
    for board in [&mut reference, &mut queued] {
        for (address, value) in [(VDP2, 0x8000), (VDP2 + 0xE0, 0x20), (VDP2 + 0xF0, 1)] {
            board.write16(address, value).unwrap();
        }
        for (at, words) in [
            (0, &[(0, 9), (20, 511), (22, 255)][..]),
            (32, &[(0, 6), (4, 0xC3), (6, 0x801F), (16, 1)][..]),
            (64, &[(0, 0x8000)][..]),
        ] {
            for &(offset, value) in words {
                board
                    .write16(crate::vdp1::VRAM + at + offset, value)
                    .unwrap();
            }
        }
        board.write16(crate::vdp1::REGISTERS + 2, 2).unwrap();
        board.write16(crate::vdp1::REGISTERS + 4, 1).unwrap();
        board.vdp1.advance(65).unwrap();
        board.write16(crate::vdp1::REGISTERS + 2, 0).unwrap();
        board.vdp1.vblank_out();
    }
    assert!(queued.enable_video_journal(true));
    for (span, pixel) in [(4, 0), (1, 0x801F), (7, 0x801F)] {
        for board in [&mut reference, &mut queued] {
            board.advance_main_clocks(span, 0).unwrap();
        }
        same_queued_board(&reference, &queued);
        assert_eq!(queued.vdp1.display_pixel(0, 0), pixel);
        if pixel == 0 {
            // This CPU write targets the draw buffer, but the established
            // flush still captures the old front's first dot before the
            // accepted pixel completes on that front at clock five.
            for board in [&mut reference, &mut queued] {
                board
                    .write16(crate::vdp1::FRAMEBUFFER + 0x2000, 0xABCD)
                    .unwrap();
            }
        }
    }
    for board in [&mut reference, &mut queued] {
        board.advance_main_clocks(1280 - 12, 0).unwrap();
    }
    same_queued_board(&reference, &queued);
    assert_eq!(&reference.vdp2.scanning[..4], &[0, 0, 0, 255]);
}

#[test]
fn queued_board_retains_display_and_blank_erase_before_front_swap() {
    for mode in [0, 8, 11] {
        let (mut reference, mut queued) = (Bus::default(), Bus::default());
        for board in [&mut reference, &mut queued] {
            for (address, value) in [
                (VDP2, 0x8000),
                (VDP2 + 0xE0, 0x20),
                (VDP2 + 0xF0, 1),
                (crate::vdp1::REGISTERS, mode),
                (crate::vdp1::REGISTERS + 6, 0x1234),
                (crate::vdp1::REGISTERS + 8, 0),
                (
                    crate::vdp1::REGISTERS + 10,
                    (if mode & 1 == 0 { 64 } else { 32 }) << 9 | 255,
                ),
            ] {
                board.write16(address, value).unwrap();
            }
            board.vdp1.draw_buffer_mut().fill(255);
            board.write16(crate::vdp1::REGISTERS + 2, 3).unwrap();
            board.vdp1.vblank_out();
            board.write16(crate::vdp1::REGISTERS + 2, 2).unwrap();
            if mode == 0 {
                board.vdp1.vblank_out();
            }
        }
        assert!(queued.enable_video_journal(true));
        let mut previous = 0;
        for target in [
            1279,
            1280,
            2988,
            224 * 1708,
            // Sample at 1280, eight row-setup clocks, then the first word.
            224 * 1708 + 1288,
            224 * 1708 + 1289,
            449204,
            450000,
        ] {
            for board in [&mut reference, &mut queued] {
                board.advance_main_clocks(target - previous, 0).unwrap();
            }
            same_queued_board(&reference, &queued);
            if mode == 0 && target == 1280 {
                assert_eq!(queued.vdp1.display_pixel(0, 0), 0x1234);
            }
            if mode != 0 && target == 224 * 1708 + 1288 {
                assert_eq!(
                    queued.vdp1.display_pixel(0, 0),
                    if mode == 8 { 0xFFFF } else { 0xFF }
                );
            }
            if mode != 0 && target == 224 * 1708 + 1289 {
                assert_eq!(
                    queued.vdp1.display_pixel(0, 0),
                    if mode == 8 { 0x1234 } else { 0x12 }
                );
            }
            previous = target;
        }
    }
}

#[test]
fn queued_machine_preserves_original_dual_cpu_pcm_and_complete_fields() {
    let mut bytes = vec![0; crate::bus::BIOS_SIZE];
    for line in include_str!("../../../tests/fixtures/dual-poll.hex")
        .lines()
        .filter(|s| !s.starts_with('#'))
    {
        let mut words = line.split_whitespace();
        let Some(at) = words.next() else { continue };
        let at = usize::from_str_radix(at, 16).unwrap();
        for (i, word) in words.enumerate() {
            bytes[at + i * 2..at + i * 2 + 2]
                .copy_from_slice(&u16::from_str_radix(word, 16).unwrap().to_be_bytes());
        }
    }
    for fast in [false, true] {
        let (mut reference, mut queued) = (crate::Machine::new(), crate::Machine::new());
        for m in [&mut reference, &mut queued] {
            m.reset(crate::Boot::ExternalBios(&bytes)).unwrap();
            m.bus.change_system_clock(fast);
            for (offset, value) in [
                (0, 0x8000),
                (0x10, 0x4444),
                (0x12, 0x4444),
                (0x20, 0x101),
                (0x28, 0x32),
                (0x78, 1),
                (0x7C, 1),
                (0xF8, 1),
            ] {
                m.bus.write16(VDP2 + offset, value).unwrap();
            }
            for word in m.bus.vdp2.vram[..0x40000].as_chunks_mut::<2>().0 {
                word.copy_from_slice(&0x801Fu16.to_be_bytes());
            }
            let sound = &mut m.bus.sound;
            sound.ram[..4].copy_from_slice(&0x70000u32.to_be_bytes());
            sound.ram[4..8].copy_from_slice(&0x100u32.to_be_bytes());
            sound.ram[0x100..0x104].copy_from_slice(&[0x4E, 0x71, 0x60, 0xFC]);
            sound.ram[0x1000..0x1008].copy_from_slice(&[0x10, 0, 0xF0, 0, 0x20, 0, 0xE0, 0]);
            for (offset, value) in [
                (2, 0x1000),
                (6, 4),
                (8, 31),
                (12, 0x100),
                (16, 0),
                (22, 0xE000),
                (0, 0x1820),
                (0x400, 0x20F),
            ] {
                sound.scsp.write16(offset, value).unwrap();
            }
            sound.set_enabled(true).unwrap();
        }
        assert!(queued.enable_video_journal(true));
        let mut heard = false;
        for field in 0..3 {
            reference.advance_frame().unwrap();
            queued.advance_frame().unwrap();
            assert_eq!(reference.cpu, queued.cpu);
            assert_eq!(reference.slave, queued.slave);
            assert_eq!(reference.clocks, queued.clocks);
            assert_eq!(reference.loop_state_hashes(), queued.loop_state_hashes());
            assert_eq!(reference.sound_state(), queued.sound_state());
            assert_eq!(reference.video_dimensions(), queued.video_dimensions());
            assert_eq!(reference.framebuffer(), queued.framebuffer());
            let pcm = reference.drain_audio(8192);
            heard |= pcm.iter().any(|&v| v != 0);
            assert_eq!(pcm, queued.drain_audio(8192));
            assert!(queued.video_journal_enabled());
            assert_eq!(
                queued
                    .bus
                    .video_domain
                    .as_ref()
                    .unwrap()
                    .borrow()
                    .renderer
                    .frames(),
                queued.frames()
            );
            assert!(queued.bus.vdp2.display_fetch.trace.borrow().is_empty());
            for m in [&mut reference, &mut queued] {
                m.bus.write16(0x2100_0000, 0).unwrap();
                m.bus.write16(VDP2 + 0x70, (field * 8) as u16).unwrap();
                m.bus
                    .write32(crate::devices::VRAM + 0x400, 0xFC0083E0)
                    .unwrap();
            }
        }
        assert!(heard);
        assert!(
            !queued.enable_video_journal(false),
            "only reset-boundary changes"
        );
    }
}

fn reg(board: &mut Bus, renderer: &mut Renderer, offset: u32, value: u16) {
    board.write16(VDP2 + offset, value).unwrap();
    renderer
        .apply(Command::Register {
            address: VDP2 + offset,
            value,
        })
        .unwrap();
}
fn same(board: &Bus, renderer: &Renderer) {
    assert_eq!(board.raster.fields, renderer.raster.fields);
    assert_eq!(board.raster.counters(), renderer.raster.counters());
    assert_eq!(board.raster.display_slot(), renderer.raster.display_slot());
    assert_eq!(board.vdp2.hblank, renderer.video.hblank);
    assert_eq!(board.vdp2.vblank, renderer.video.vblank);
    assert_eq!(
        board.vdp2.display_fetch.trace.borrow().as_slice(),
        renderer.video.display_fetch.trace.borrow().as_slice(),
        "physical acquisition trace"
    );
    assert_eq!(board.vdp2.scanning, renderer.video.scanning);
    assert_eq!(board.vdp2.output_dimensions(), renderer.dimensions());
    assert_eq!(board.vdp2.scanout(&board.vdp1), renderer.framebuffer());
}

#[test]
fn serial_video_commands_replay_logical_spans_and_live_writes_on_original_board() {
    fn record_reg(board: &mut Bus, journal: &mut Journal, offset: u32, value: u16) {
        board.write16(VDP2 + offset, value).unwrap();
        journal.push(Command::Register {
            address: VDP2 + offset,
            value,
        });
    }
    for (fast, pal, mode) in [
        (false, false, 0),
        (true, false, 2),
        (false, true, 6),
        (true, true, 0xC0),
    ] {
        for format in [0, 3] {
            let (mut board, mut renderer, mut journal) =
                (Bus::default(), Renderer::default(), Journal::default());
            board.change_system_clock(fast);
            board.set_pal(pal);
            journal.push(Command::Clock(fast));
            journal.push(Command::Pal(pal));
            for (offset, value) in [
                (0, 0x8000 | mode),
                (0x10, 0x4444),
                (0x12, 0x4444),
                (0x20, 0x101),
                (0x28, format << 4 | 2),
                (0x78, 1),
                (0x7C, 1),
                (0xF8, 1),
            ] {
                record_reg(&mut board, &mut journal, offset, value);
            }
            let mut initial = vec![0x11; 0x40000];
            if format == 3 {
                for word in initial.as_chunks_mut::<2>().0 {
                    word.copy_from_slice(&0x801Fu16.to_be_bytes());
                }
            }
            board.vdp2.vram[..initial.len()].copy_from_slice(&initial);
            journal.push(Command::Vram {
                offset: 0,
                bytes: initial,
            });
            board.write16(crate::vdp2::CRAM + 2, 0x801F).unwrap();
            journal.push(Command::Cram {
                offset: 2,
                bytes: 0x801Fu16.to_be_bytes().to_vec(),
            });
            let mut previous = 0;
            let mut acquired = false;
            for target in [
                3, 7, 31, 75, 127, 512, 1023, 1279, 1280, 1340, 1643, 1675, 1716, 3000, 450000,
            ] {
                board.advance_main_clocks(target - previous, 0).unwrap();
                journal.push(Command::Advance {
                    clocks: target - previous,
                    before: Vec::new(),
                    endpoint: Endpoint::None,
                });
                // Delay consumption across later producer writes as well as spans.
                if [3, 75, 1279, 1716, 450000].contains(&target) {
                    journal.drain_into(&mut renderer).unwrap();
                    same(&board, &renderer);
                    acquired |= !board.vdp2.display_fetch.trace.borrow().is_empty();
                }
                if target == 75 {
                    record_reg(&mut board, &mut journal, 0x70, 8);
                }
                if target == 127 {
                    board.write32(crate::devices::VRAM, 0xFC0083E0).unwrap();
                    journal.push(Command::Vram {
                        offset: 0,
                        bytes: 0xFC0083E0u32.to_be_bytes().to_vec(),
                    });
                }
                if target == 512 {
                    record_reg(&mut board, &mut journal, 0x10, 0x4544);
                }
                if target == 1023 {
                    board.write16(crate::vdp2::CRAM + 2, 0x83E0).unwrap();
                    journal.push(Command::Cram {
                        offset: 2,
                        bytes: 0x83E0u16.to_be_bytes().to_vec(),
                    });
                }
                if target == 1340 {
                    board.set_pal(!pal);
                    journal.push(Command::Pal(!pal));
                }
                previous = target;
            }
            assert!(acquired, "actual physical requests must be replayed");
        }
    }
}

fn surface(value: u16) -> DisplaySurface {
    let mut bytes = vec![0; crate::vdp1::BUFFER_SIZE];
    bytes[..2].copy_from_slice(&value.to_be_bytes());
    DisplaySurface { mode: 0, bytes }
}

#[test]
fn front_write_precedes_hblank_scan_and_display_erase_follows_it() {
    let (mut board, mut renderer) = (Bus::default(), Renderer::default());
    for (offset, value) in [(0, 0x8000), (0xE0, 0x20), (0xF0, 1)] {
        reg(&mut board, &mut renderer, offset, value);
    }
    board.vdp1.install_display_surface(surface(0x801F));
    renderer
        .apply(Command::FrontSurface(surface(0x801F)))
        .unwrap();
    // The last VDP1 pixel at HBlank changes red to blue before scanout.
    board
        .vdp1
        .patch_display_surface(0, &0xFC00u16.to_be_bytes());
    board.advance_main_clocks(1280, 0).unwrap();
    // Display erase follows the line; it must not retroactively make it black.
    board.vdp1.patch_display_surface(0, &[0, 0]);
    renderer
        .apply(Command::Advance {
            clocks: 1280,
            before: vec![FrontPatch {
                offset: 0,
                bytes: 0xFC00u16.to_be_bytes().to_vec(),
            }],
            endpoint: Endpoint::HBlankErase(vec![FrontPatch {
                offset: 0,
                bytes: vec![0, 0],
            }]),
        })
        .unwrap();
    same(&board, &renderer);
    assert_eq!(&renderer.video.scanning[..4], &[0, 0, 255, 255]);
    assert_eq!(renderer.sprites.display_pixel(0, 0), 0);
    assert_eq!(&renderer.video.scanning[..4], &[0, 0, 255, 255]);
}

#[test]
fn queued_clock_spans_coalesce_without_crossing_owned_memory_writes_or_reset() {
    let mut q = Journal::default();
    let span = |clocks| Command::Advance {
        clocks,
        before: Vec::new(),
        endpoint: Endpoint::None,
    };
    q.push(span(1));
    q.push(span(3));
    assert_eq!(q.len(), 1);
    let mut live = vec![0x80, 0x1F];
    q.push(Command::Vram {
        offset: 0,
        bytes: live.clone(),
    });
    live.copy_from_slice(&[0xFC, 0]);
    q.push(span(4));
    q.push(span(8));
    assert_eq!(q.len(), 3);
    let mut renderer = Renderer::default();
    q.drain_into(&mut renderer).unwrap();
    assert!(q.is_empty());
    assert_eq!(
        &renderer.video.vram[..2],
        &[0x80, 0x1F],
        "consumer owns historical bytes"
    );
    q.push(Command::Reset { pal: true });
    q.push(Command::Vram {
        offset: 2,
        bytes: vec![0x83, 0xE0],
    });
    q.drain_into(&mut renderer).unwrap();
    assert_eq!(&renderer.video.vram[..4], &[0, 0, 0x83, 0xE0]);
    assert_eq!(renderer.frames(), 0);
    assert!(renderer.video.pal);
}

#[test]
fn quiet_advances_apply_front_changes_in_order_before_the_next_raster_event() {
    let board = Bus::default();
    let to_event = board.raster.clocks_to_event();
    assert!(to_event > 3);
    let patches = |offset: usize, bytes: &[u8]| {
        vec![FrontPatch {
            offset,
            bytes: bytes.to_vec(),
        }]
    };
    let domain = || {
        let mut domain = Domain::new(&board.vdp2, &board.raster, &board.vdp1).unwrap();
        domain.push(Command::LineRendering(true));
        domain
    };
    let (mut joined, mut separate) = (domain(), domain());
    // Overlapping front changes: their order decides the final bytes.
    joined.push_quiet_advance(3, patches(0, &[0x12, 0x34, 0x56, 0x78]));
    joined.push(Command::Advance {
        clocks: to_event - 3,
        before: patches(2, &[0x9A, 0xBC]),
        endpoint: Endpoint::None,
    });
    assert_eq!(
        joined.journal.len(),
        2,
        "one joined advance after LineRendering"
    );
    for (clocks, before) in [
        (3, patches(0, &[0x12, 0x34, 0x56, 0x78])),
        (to_event - 3, patches(2, &[0x9A, 0xBC])),
    ] {
        separate.push_command(Command::Advance {
            clocks,
            before,
            endpoint: Endpoint::None,
        });
    }
    for domain in [&mut joined, &mut separate] {
        domain.drain();
    }
    let (a, b) = (&joined.renderer, &separate.renderer);
    assert_eq!(
        &a.sprites.display_surface().bytes[..4],
        &[0x12, 0x34, 0x9A, 0xBC]
    );
    assert_eq!(
        a.sprites.display_surface().bytes,
        b.sprites.display_surface().bytes
    );
    assert_eq!(a.video.scanning, b.video.scanning);
    assert_eq!(a.raster.counters(), b.raster.counters());
}

#[test]
fn a_mid_field_video_flush_includes_deferred_front_changes() {
    let replay = |eager| {
        let mut image = vec![0; crate::bus::BIOS_SIZE];
        image[..4].copy_from_slice(&0x100u32.to_be_bytes());
        image[4..8].copy_from_slice(&(crate::bus::HIGH_WRAM + 0x1000).to_be_bytes());
        image[0x100..0x102].copy_from_slice(&0x001bu16.to_be_bytes()); // SLEEP
        let mut m = crate::Machine::new();
        assert!(m.enable_video_transport(true));
        m.reset(crate::Boot::ExternalBios(&image)).unwrap();
        m.set_fast_mode(true);
        m.bus.eager_front = eager;
        m.bus.write32(crate::sound::SOUND_RAM + 4, 0x100).unwrap();
        m.bus
            .write16(crate::sound::SOUND_RAM + 0x100, 0x60fe)
            .unwrap(); // BRA.S self
        m.bus.set_sound_enabled(true).unwrap();
        m.set_remote_sound(true);
        m.configure_remote_sound(1, 1);
        let mut renderer = Renderer::default();
        assert_eq!(
            m.advance_remote_sound_field().unwrap(),
            crate::fast::FieldProgress::Yield
        );
        m.bus.vdp1.write_front(16, &[0x87, 0x65]);
        assert_eq!(
            m.advance_remote_sound_field().unwrap(),
            crate::fast::FieldProgress::Yield
        );
        // The field is still in progress. A video write can flush scanout
        // before another raster advance has a chance to attach the patch.
        m.flush_video_output();
        m.bus.write16(VDP2 + 0x70, 0x123).unwrap();
        for chunk in m.take_video_chunks() {
            renderer.replay_bytes(&chunk).unwrap();
        }
        assert!(renderer.sprites.display_surface() == m.bus.vdp1.display_surface());
        renderer
    };
    let (eager, deferred) = (replay(true), replay(false));
    assert!(eager.sprites.display_surface() == deferred.sprites.display_surface());
    assert_eq!(eager.raster.counters(), deferred.raster.counters());
    assert!(eager.video.scanning == deferred.video.scanning);
}

#[test]
fn deferred_front_changes_reach_the_renderer_at_every_raster_event_and_bus_write() {
    // Relaxed line rendering reads an event-free advance's front changes
    // only when the held advance is recorded. A twin reads them after each
    // advance. The renderers must hold the same front whenever they render.
    let twin = |eager| {
        let mut bus = Bus::default();
        assert!(bus.enable_video_journal(true));
        bus.set_fast_video(true);
        bus.eager_front = eager;
        bus
    };
    let (mut lazy, mut eager) = (twin(false), twin(true));
    let mut seed = 0x9E37_79B9u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let (mut deferred, mut events, mut writes) = (0, 0, 0);
    for _ in 0..40_000 {
        let roll = next();
        let render = match roll % 8 {
            0..=3 => {
                let offset = next() as usize % (crate::vdp1::BUFFER_SIZE - 64);
                let bytes: Vec<u8> = (0..1 + next() % 64).map(|_| next() as u8).collect();
                for bus in [&mut lazy, &mut eager] {
                    bus.vdp1.write_front(offset, &bytes);
                }
                false
            }
            4..=6 => {
                let delta = (1 + next() % 300).min(lazy.fast_device_deadline(false));
                let event = lazy.raster.clocks_to_event() <= delta;
                for bus in [&mut lazy, &mut eager] {
                    bus.fast_devices(delta).unwrap();
                }
                let held = |bus: &mut Bus| {
                    bus.video_domain
                        .as_mut()
                        .unwrap()
                        .get_mut()
                        .quiet
                        .as_ref()
                        .map(|(_, held)| held.len())
                };
                if !event && held(&mut lazy) == Some(0) && held(&mut eager) != Some(0) {
                    deferred += 1;
                }
                events += usize::from(event);
                event
            }
            _ => {
                writes += 1;
                for bus in [&mut lazy, &mut eager] {
                    bus.record_video_command(Command::Register {
                        address: VDP2 + 0x70,
                        value: roll as u16 & 0x7FF,
                    });
                }
                true
            }
        };
        if render {
            for bus in [&mut lazy, &mut eager] {
                bus.drain_video_journal();
            }
            let (a, b) = (
                &lazy.video_domain.as_ref().unwrap().borrow().renderer,
                &eager.video_domain.as_ref().unwrap().borrow().renderer,
            );
            assert!(a.sprites.display_surface() == b.sprites.display_surface());
            assert_eq!(a.raster.counters(), b.raster.counters());
            assert!(a.video.scanning == b.video.scanning);
        }
    }
    for bus in [&mut lazy, &mut eager] {
        bus.settle_video_front();
        bus.drain_video_journal();
    }
    let (a, b) = (
        &lazy.video_domain.as_ref().unwrap().borrow().renderer,
        &eager.video_domain.as_ref().unwrap().borrow().renderer,
    );
    assert!(a.sprites.display_surface() == b.sprites.display_surface());
    assert!(a.sprites.display_surface() == lazy.vdp1.display_surface());
    assert!(
        deferred > 1000 && events > 100 && writes > 1000,
        "{deferred} {events} {writes}"
    );
}

#[test]
fn retained_rows_recheck_latches_registers_and_both_video_memories() {
    fn scan(renderer: &mut Renderer, hit: bool) {
        let before = renderer.rows.hits;
        renderer.video.begin_scanline(1);
        renderer
            .video
            .scanline_retained(&renderer.sprites, 1, &mut renderer.rows);
        assert_eq!(renderer.rows.hits, before + usize::from(hit));
    }
    let mut r = Renderer::default();
    r.apply(Command::LineRendering(true)).unwrap();
    r.rows.warm();
    r.apply(Command::Register {
        address: VDP2,
        value: 0x8000,
    })
    .unwrap();
    scan(&mut r, false);
    scan(&mut r, false);
    scan(&mut r, true);
    // Equal bytes preserve the snapshot. A later write outside the
    // currently visible data still invalidates every retained row.
    for (vram, offset) in [(true, 0x70000), (false, 0x40)] {
        for v in [0, 0x7f, 0x7f] {
            let hit = if vram {
                r.video.vram[offset] == v
            } else {
                r.video.cram[offset] == v
            };
            let bytes = vec![v];
            r.apply(if vram {
                Command::Vram { offset, bytes }
            } else {
                Command::Cram { offset, bytes }
            })
            .unwrap();
            scan(&mut r, hit);
            if !hit {
                scan(&mut r, false);
            }
        }
    }
    r.apply(Command::Register {
        address: VDP2 + 0xf8,
        value: 1,
    })
    .unwrap();
    scan(&mut r, false);
    r.sprites.patch_display_surface(1024, &[1, 2]);
    scan(&mut r, false);
    scan(&mut r, false);
    r.sprites.patch_display_surface(2048, &[3, 4]);
    scan(&mut r, true);
    r.apply(Command::FrontMode(1)).unwrap();
    scan(&mut r, false);
    r.apply(Command::FrontMode(0)).unwrap();
    scan(&mut r, true);
    r.apply(Command::Pal(true)).unwrap();
    scan(&mut r, false);
    r.apply(Command::LineRendering(false)).unwrap();
    scan(&mut r, false);
    r.apply(Command::LineRendering(true)).unwrap();
    r.rows.warm();
    scan(&mut r, false);
    scan(&mut r, false);
    scan(&mut r, true);
    r.apply(Command::Clock(true)).unwrap();
    scan(&mut r, false);
}

#[test]
fn presentation_follows_the_interlace_guest_from_boot_and_a_reset_starts_again() {
    let image = original_image(include_str!("../../../tests/fixtures/sprite-interlace.hex"));
    let mut producer = crate::Machine::new();
    let mut consumer = Renderer::default();
    assert!(producer.enable_video_transport(true));
    fn field(producer: &mut crate::Machine, consumer: &mut Renderer) {
        producer.advance_video_field().unwrap();
        for bytes in producer.take_video_chunks() {
            consumer.replay_bytes(&bytes).unwrap();
        }
    }
    // The dots of the presented field that differ from the renderer's.
    fn presented(consumer: &mut Renderer) -> Vec<(usize, usize)> {
        let raw = consumer.framebuffer().unwrap();
        let fresh = consumer.field_rows().unwrap();
        let shown = consumer.presentation().unwrap();
        assert_eq!(consumer.dimensions(), (320, 448));
        let dots: Vec<_> = (0..320 * 448)
            .filter(|i| raw[i * 4..][..4] != shown[i * 4..][..4])
            .map(|i| (i % 320, i / 320))
            .collect();
        assert!(dots.iter().all(|&(_, y)| y & 1 != fresh));
        dots
    }
    let sprite = |rows: &[usize]| -> Vec<_> {
        rows.iter()
            .flat_map(|&y| (10..18).map(move |x| (x, y)))
            .collect()
    };
    for _ in 0..2 {
        producer.reset(crate::Boot::ExternalBios(&image)).unwrap();
        let mut changed = Vec::new();
        for _ in 0..4 {
            field(&mut producer, &mut consumer);
            changed.push(presented(&mut consumer));
        }
        assert_eq!(consumer.frames(), 4);
        // The even field draws the sprite's first rows: the rows between
        // them, of the field before, follow. The odd field then draws its
        // own rows, and the even rows that it encloses follow those.
        assert_eq!(changed[..2], [vec![], vec![]]);
        assert_eq!(changed[2], sprite(&[431, 433, 435]));
        assert_eq!(changed[3], sprite(&[430, 432, 434, 436]));
    }
    // A reset drops the frame before it: field 4 of the next run is not
    // compared with field 3 of this one, though the counts follow.
    producer.reset(crate::Boot::ExternalBios(&image)).unwrap();
    for _ in 0..3 {
        field(&mut producer, &mut consumer);
        assert_eq!(
            presented(&mut consumer).len(),
            [0, 0, 24][consumer.frames() as usize - 1]
        );
    }
    producer.reset(crate::Boot::ExternalBios(&image)).unwrap();
    for _ in 0..4 {
        field(&mut producer, &mut consumer);
    }
    assert_eq!(consumer.frames(), 4);
    assert_eq!(presented(&mut consumer), []);
    // So does a field that was not presented.
    field(&mut producer, &mut consumer);
    field(&mut producer, &mut consumer);
    assert_eq!(presented(&mut consumer), []);
}
