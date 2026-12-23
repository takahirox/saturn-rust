use saturn_rust::{Boot, Machine, cartridge::Cartridge, media::Media};
use std::time::Instant;

fn lab(audio: &[u8]) -> Media {
    Media::cue(
        include_str!("../web/hardware-lab.cue"),
        &[
            (
                "hardware-lab.iso",
                include_bytes!("../web/hardware-lab.iso"),
            ),
            ("hardware-lab-audio.bin", audio),
        ],
    )
    .unwrap()
}

#[test]
fn mixed_disc_continues_in_every_player_timing_mode() {
    for (fast, lean) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut m = Machine::new();
        m.set_fast_mode(fast);
        m.set_lean_cpu(lean);
        m.set_cartridge(Cartridge::Backup).unwrap();
        m.reset_media(lab(include_bytes!("../web/hardware-lab-audio.bin")))
            .unwrap();
        m.import_backup_ram(&vec![42; 32768]).unwrap();
        m.import_cartridge_backup_ram(&vec![65; 524288]).unwrap();
        for _ in 0..8 {
            m.advance_frame().unwrap();
            m.drain_audio(8192);
        }
        let now = Instant::now();
        let bytes = m.save_state().unwrap();
        let captured = now.elapsed();
        let now = Instant::now();
        let mut restored = m.prepare_state(&bytes).unwrap();
        eprintln!(
            "fast={fast} lean={lean} {} bytes capture {captured:?} restore {:?}",
            bytes.len(),
            now.elapsed()
        );
        for _ in 0..3 {
            m.advance_frame().unwrap();
            restored.advance_frame().unwrap();
            assert_eq!(m.clocks(), restored.clocks());
            assert_eq!(m.cpu_state(), restored.cpu_state());
            assert_eq!(m.slave_state(), restored.slave_state());
            assert!(m.framebuffer().unwrap() == restored.framebuffer().unwrap());
            assert_eq!(m.drain_audio(8192), restored.drain_audio(8192));
        }
        // Include every serialized device, scheduler deadline and RAM byte.
        assert!(m.save_state().unwrap() == restored.save_state().unwrap());
        m.set_cd_cover_open(true);
        let open = m.save_state().unwrap();
        assert!(m.prepare_state(&open).unwrap().bus().cd.cover_open());
        assert!(m.replace_open_media(None));
        assert!(m.prepare_state(&open).is_err());
        assert!(
            m.prepare_state(&m.save_state().unwrap())
                .unwrap()
                .bus()
                .cd
                .media()
                .is_none()
        );
    }
}

#[test]
fn rejects_damaged_and_mismatched_states_without_mutation() {
    let mut m = Machine::new();
    let bios = vec![32; 524288];
    m.reset(Boot::ExternalBios(&bios)).unwrap();
    let mut audio = include_bytes!("../web/hardware-lab-audio.bin").to_vec();
    m.mount_media(lab(&audio));
    let bytes = m.save_state().unwrap();
    for index in [7, 19, 100, bytes.len() - 1] {
        let mut bad = bytes.clone();
        bad[index] ^= 1;
        assert!(m.prepare_state(&bad).is_err());
    }
    assert!(m.prepare_state(&bytes[..bytes.len() - 1]).is_err());
    // Valid integrity checks must not hide truncated or trailing payloads.
    for length in [bytes.len() / 2, bytes.len() - 3] {
        let mut bad = bytes[..length].to_vec();
        let crc = crc::Crc::<u32>::new(&crc::CRC_32_ISO_HDLC).checksum(&bad);
        bad.extend(crc.to_le_bytes());
        assert!(m.prepare_state(&bad).is_err());
    }
    assert!(m.prepare_state(&vec![0; 16 * 1024 * 1024 + 1]).is_err());
    assert!(m.save_state().unwrap() == bytes);
    m.set_fast_mode(true);
    assert!(m.prepare_state(&bytes).is_err());
    m.set_fast_mode(false);
    m.set_cartridge(Cartridge::Ram4MiB).unwrap();
    assert!(m.prepare_state(&bytes).is_err());
    let expanded = m.save_state().unwrap();
    assert!(expanded.len() > bytes.len() + 4_000_000);
    assert!(m.prepare_state(&expanded).unwrap().save_state().unwrap() == expanded);
    m.set_cartridge(Cartridge::None).unwrap();
    audio[0] ^= 1;
    m.mount_media(lab(&audio));
    assert!(m.prepare_state(&bytes).is_err());
    m.mount_media(lab(include_bytes!("../web/hardware-lab-audio.bin")));
    m.reset(Boot::ExternalBios(&vec![33; 524288])).unwrap();
    assert!(m.prepare_state(&bytes).is_err());
}

#[cfg(feature = "sound-worker")]
#[test]
fn ordered_renderer_and_sound_restart_from_one_field() {
    use saturn_rust::{bus::video_queue::Renderer, sound::remote::RemoteOwner};
    let mut m = Machine::new();
    assert!(m.enable_video_transport(true));
    m.set_fast_mode(true);
    m.set_remote_sound(true);
    m.reset_media(lab(include_bytes!("../web/hardware-lab-audio.bin")))
        .unwrap();
    let mut owner = RemoteOwner::default();
    let mut renderer = Renderer::default();
    for _ in 0..5 {
        m.advance_field_with_owner(&mut owner).unwrap();
        m.drain_audio(8192);
    }
    m.settle_remote_sound();
    owner.receive(&m.take_remote_sound_messages()).unwrap();
    let chunks = m.take_video_chunks();
    assert!(!chunks.is_empty());
    for chunk in chunks {
        renderer.replay_bytes(&chunk).unwrap();
    }
    assert_eq!(m.frames(), renderer.frames());
    let mut next = m.prepare_state(&m.save_state().unwrap()).unwrap();
    let mut video = renderer.save_state().unwrap();
    let mut screen = Renderer::prepare_state(&video).unwrap();
    video[70] ^= 1;
    assert!(Renderer::prepare_state(&video).is_err());
    let mut new_owner = RemoteOwner::default();
    next.set_remote_sound(true);
    for _ in 0..3 {
        m.advance_field_with_owner(&mut owner).unwrap();
        next.advance_field_with_owner(&mut new_owner).unwrap();
        for chunk in m.take_video_chunks() {
            renderer.replay_bytes(&chunk).unwrap();
        }
        for chunk in next.take_video_chunks() {
            screen.replay_bytes(&chunk).unwrap();
        }
        assert_eq!(m.frames(), screen.frames());
        assert!(renderer.framebuffer().unwrap() == screen.framebuffer().unwrap());
        assert_eq!(m.drain_audio(8192), next.drain_audio(8192));
        assert_eq!(m.cpu_state(), next.cpu_state());
        assert_eq!(m.slave_state(), next.slave_state());
    }
}

#[test]
fn identity_covers_subchannel_data_and_never_embeds_the_disc() {
    let mut m = Machine::new();
    m.reset(Boot::ExternalBios(&vec![32; 524288])).unwrap();
    let cue = "FILE a BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n";
    let media = Media::cue(cue, &[("a", &vec![5; 2352 * 4096])]).unwrap();
    m.mount_media(media.clone());
    let plain = m.save_state().unwrap();
    assert!(plain.len() < 2352 * 4096);
    let mut companion = b"SRW1".to_vec();
    companion.extend(150u32.to_be_bytes());
    companion.extend(1u32.to_be_bytes());
    companion.extend([0; 96]);
    m.mount_media(media.clone().with_subchannel(&companion).unwrap());
    assert!(m.prepare_state(&plain).is_err());
    let state = m.save_state().unwrap();
    companion[12] = 1;
    m.mount_media(media.with_subchannel(&companion).unwrap());
    assert!(m.prepare_state(&state).is_err());
}

#[test]
fn cue_identity_is_independent_of_picker_order_and_extra_files() {
    let audio = include_bytes!("../web/hardware-lab-audio.bin");
    let data = include_bytes!("../web/hardware-lab.iso");
    let mut m = Machine::new();
    m.reset_media(lab(audio)).unwrap();
    let identity = m.state_identity();
    let start = audio.len() + 3;
    let combined = Media::cue_owned(
        include_str!("../web/hardware-lab.cue"),
        &[
            ("extra", 0..3),
            ("hardware-lab-audio.bin", 3..start),
            ("hardware-lab.iso", start..start + data.len()),
        ],
        [b"xyz".as_slice(), audio, data].concat(),
    )
    .unwrap();
    m.reset_media(combined).unwrap();
    assert_eq!(identity, m.state_identity());
}
