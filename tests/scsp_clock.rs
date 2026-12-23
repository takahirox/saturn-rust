//! Independent original guest: 68k modifies sound RAM between actual DSP reads.
//! ST-077 §2.2 table2.2, §3.2, §5 fig5.1; ST-228 Reference2.
use saturn_rust::{Boot, Machine, bus::Memory, cpu::CpuStatus};

fn rom() -> Vec<u8> {
    expand(include_str!("fixtures/scsp-clock.hex"))
}
fn expand(text: &str) -> Vec<u8> {
    let mut image = vec![0; 524288];
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut words = line.split_whitespace();
        let at = usize::from_str_radix(words.next().unwrap(), 16).unwrap();
        for (i, word) in words.enumerate() {
            image[at + i * 2..at + i * 2 + 2]
                .copy_from_slice(&u16::from_str_radix(word, 16).unwrap().to_be_bytes());
        }
    }
    image
}

#[cfg(feature = "sound-worker")]
#[test]
fn delayed_owner_pcm_survives_a_save_and_late_replies() {
    use saturn_rust::{FieldProgress, sound::remote::RemoteOwner};

    let bios = rom();
    let boot = || {
        let mut m = Machine::new();
        m.set_fast_mode(true);
        m.reset(Boot::ExternalBios(&bios)).unwrap();
        m
    };
    let (mut local, mut remote) = (boot(), boot());
    remote.set_remote_sound(true);
    let mut owner = RemoteOwner::default();
    let mut expected = Vec::new();
    let mut received = Vec::new();
    for _ in 0..24 {
        local.advance_frame().unwrap();
        expected.extend(local.drain_audio(8192));
        // Let the owner follow every field but withhold its PCM until settlement.
        loop {
            match remote.advance_remote_sound_field().unwrap() {
                FieldProgress::Yield => continue,
                FieldProgress::Done => break,
                FieldProgress::Hold => panic!("unexpected Sound read"),
            }
        }
        owner.receive(&remote.take_remote_sound_messages()).unwrap();
        received.extend(remote.drain_audio(8192));
    }
    let interval = owner.interval();
    let late = owner.take_pcm();
    assert!(late.len() > 2 * 8192);
    remote.settle_remote_sound();
    owner.receive(&remote.take_remote_sound_messages()).unwrap();
    let state = remote.save_state().unwrap();
    let mut restored = remote.prepare_state(&state).unwrap();
    remote.push_remote_sound_pcm(interval, &late);
    restored.push_remote_sound_pcm(interval, &late);
    assert_eq!(received, expected[..received.len()]);
    for chunk in expected[received.len()..].chunks(2 * 8192) {
        assert_eq!(remote.drain_audio(8192), chunk);
        assert_eq!(restored.drain_audio(8192), chunk);
    }
    assert!(remote.drain_audio(8192).is_empty());
    assert!(restored.drain_audio(8192).is_empty());

    restored.set_remote_sound(true);
    let mut restarted = RemoteOwner::default();
    for _ in 0..3 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        restored.advance_field_with_owner(&mut restarted).unwrap();
        assert_ne!(owner.interval(), interval);
        remote.push_remote_sound_pcm(interval, &late);
        let pcm = remote.drain_audio(8192);
        assert!(!pcm.is_empty());
        assert_eq!(restored.drain_audio(8192), pcm);
    }
}

#[test]
fn real_sound_cpu_and_dsp_replace_positive_negative_and_zero_effect_stores() {
    // ST-228 p.31, rather than a captured emulator output, defines last-store
    // behavior. Each signed PCM operand is multiplied by the .5 coefficient.
    let original = expand(include_str!("fixtures/scsp-effects.hex"));
    let operands: Vec<_> = include_str!("fixtures/scsp-effects.tsv")
        .split_whitespace()
        .map(|v| usize::from_str_radix(v, 16).unwrap())
        .collect();
    for (positive, negative, left, right) in [
        (0x4000u16, 0xE000u16, -4096i16, 8192i16),
        (0x2400, 0xA000, -12288, 4608),
        (0x6000, 0xC000, -8192, 12288),
    ] {
        for omit_final in [false, true] {
            let mut image = original.clone();
            image[operands[0]..operands[0] + 2].copy_from_slice(&positive.to_be_bytes());
            image[operands[1]..operands[1] + 2].copy_from_slice(&negative.to_be_bytes());
            assert_eq!(&image[operands[2]..operands[2] + 2], &[0x10, 2]);
            if omit_final {
                image[operands[2]..operands[2] + 2].copy_from_slice(&2u16.to_be_bytes());
            }
            let left = if omit_final { right } else { left };
            let mut m = Machine::new();
            for _ in 0..2 {
                m.reset(Boot::ExternalBios(&image)).unwrap();
                for _ in 0..10 {
                    m.run_steps(10000).unwrap();
                }
                assert_eq!(m.bus().read32(0x0600EB08), Ok(0x600D));
                assert_eq!(
                    m.bus().read32(0x0600EB00),
                    Ok(u32::from(left as u16) << 16 | u32::from(right as u16))
                );
                assert_eq!(m.bus().read32(0x0600EB04), Ok(0));
                assert_eq!(m.cpu_state().status, CpuStatus::Sleeping);
                assert!(m.sound_state().stopped && !m.sound_state().halted);
                assert_eq!(m.cpu_state().exceptions, 0);
                assert_eq!(m.sound_state().exceptions, 0);
                m.drain_audio(8192);
                m.run_steps(10000).unwrap();
                let audio = m.drain_audio(8192);
                assert!(audio.len() >= 128);
                assert!(audio.as_chunks::<2>().0.iter().all(|s| *s == [left, right]));
            }
        }
    }
}
#[test]
fn sound_cpu_observes_early_dsp_result_then_changes_the_later_read_and_real_audio() {
    let original = rom();
    let operand =
        usize::from_str_radix(include_str!("fixtures/scsp-clock.tsv").trim(), 16).unwrap();
    for (value, late) in [(0x2345u16, 0x11A2), (0x3456, 0x1A2B), (0x1234, 0x91A)] {
        let mut image = original.clone();
        assert_eq!(&image[operand..operand + 2], &[0x23, 0x45]);
        image[operand..operand + 2].copy_from_slice(&value.to_be_bytes());
        let mut m = Machine::new();
        for _ in 0..2 {
            m.reset(Boot::ExternalBios(&image)).unwrap();
            for _ in 0..10 {
                m.run_steps(10000).unwrap();
            }
            assert_eq!(m.bus().read32(0x0600EA00), Ok(0x091A0000 | late));
            assert_eq!(m.bus().read32(0x0600EA04), Ok(0x600D));
            assert_eq!(m.cpu_state().status, CpuStatus::Sleeping);
            assert!(m.sound_state().stopped && !m.sound_state().halted);
            assert_eq!(m.cpu_state().exceptions, 0);
            assert_eq!(m.sound_state().exceptions, 0);
            assert_eq!(m.bus().read16(0x05A01000), Ok(value));
            let audio = m.drain_audio(8192);
            assert!(audio.as_chunks::<2>().0.contains(&[late as i16 * 2; 2]));
        }
    }
}
