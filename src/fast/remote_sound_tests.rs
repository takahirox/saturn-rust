//! Relaxed playback with Sound on a separate owner must equal local Sound:
//! same CPUs, clocks, audio, memory and video, every field.
use crate::{
    Machine,
    bus::{LOW_WRAM, Memory, WRAM_SIZE},
    fast::FieldProgress,
    media::Media,
    sound::remote::RemoteOwner,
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

fn remote(mut m: Machine, enabled: bool) -> Machine {
    if enabled {
        m.set_remote_sound(true);
        // Short intervals exercise many handoffs and part-way fields.
        m.configure_remote_sound(512, 384);
    }
    m
}

/// The mixed guest plays its looping CD-DA track through the SCSP.
fn lab(enabled: bool) -> Machine {
    let mut m = Machine::new();
    m.set_fast_mode(true);
    m.reset_media(hardware_lab()).unwrap();
    remote(m, enabled)
}

/// The master polls a 68000 counter in sound RAM between busy waits, echoes
/// it back, rewrites a looping PCM sample and keys the slot on again.
fn duet(enabled: bool) -> Machine {
    duet_with(enabled, Guest::Duet)
}

/// The master sleeps with interrupts masked; Sound keeps playing.
fn solo(enabled: bool) -> Machine {
    duet_with(enabled, Guest::Solo)
}

/// The master reads the 68000 counter after two busy waits of `wait`
/// iterations, as a guest that polls its sound driver once a field. Between
/// the waits, one pass of thirty-two writes the sample word and another
/// reads the counter a second time.
fn poll(enabled: bool, wait: u32) -> Machine {
    duet_with(enabled, Guest::Poll(wait))
}

#[derive(Clone, Copy, PartialEq)]
enum Guest {
    Duet,
    Solo,
    Poll(u32),
}

fn duet_with(enabled: bool, guest: Guest) -> Machine {
    use crate::{
        bus::{BIOS_SIZE, HIGH_WRAM, Processor},
        sound::{SCSP, SOUND_RAM},
    };
    let mut m = Machine::new();
    m.set_fast_mode(true);
    let start = HIGH_WRAM + 0x100;
    let mut rom = vec![0; BIOS_SIZE];
    rom[0..4].copy_from_slice(&start.to_be_bytes());
    rom[4..8].copy_from_slice(&(HIGH_WRAM + 0x10000).to_be_bytes());
    m.bus.load_bios(&rom).unwrap();
    let master: [u16; 18] = [
        0xDA08, // MOV.L @(pool),R10: sample word
        0xDB09, // MOV.L @(pool),R11: 68000 counter
        0xD909, // MOV.L @(pool),R9: slot 0 control
        0xDC0A, // MOV.L @(pool),R12: result in work RAM
        0xD40A, // MOV.L @(pool),R4: KEYON, looping
        0xD10B, // loop: MOV.L @(pool),R1: busy wait
        0x4110, // wait: DT R1
        0x8BFD, // BF wait
        0x7201, // ADD #1,R2
        0x2A21, // MOV.W R2,@R10
        0x63B1, // MOV.W @R11,R3
        0x2C31, // MOV.W R3,@R12
        0x65B3, // MOV R11,R5
        0x7502, // ADD #2,R5
        0x2531, // MOV.W R3,@R5
        0x2941, // MOV.W R4,@R9
        0xAFF3, // BRA loop
        0x0009, // NOP
    ];
    let asleep = [
        0x001B, // SLEEP
        0xAFFD, // BRA $-2
        0x0009, // NOP
    ];
    // Pool entries 0, 1, 3 and 5 as `pool` below, placed after the code.
    let load = |at: u32, register: u16, entry: u32| {
        0xD000 | register << 8 | ((0x40 + 4 * entry - ((at & !3) + 4)) / 4) as u16
    };
    let polling = [
        load(0x00, 11, 1), // MOV.L @(pool),R11: 68000 counter
        load(0x02, 12, 3), // MOV.L @(pool),R12: result in work RAM
        load(0x04, 10, 0), // MOV.L @(pool),R10: sample word
        load(0x06, 1, 5),  // loop: MOV.L @(pool),R1: busy wait
        0x4110,            // first: DT R1
        0x8BFD,            // BF first
        0x7201,            // ADD #1,R2
        0x6023,            // MOV R2,R0
        0xC91F,            // AND #31,R0
        0x8803,            // CMP/EQ #3,R0
        0x8B00,            // BF +1
        0x2A21,            // MOV.W R2,@R10
        0x8806,            // CMP/EQ #6,R0
        0x8B00,            // BF +1
        0x63B1,            // MOV.W @R11,R3
        load(0x1E, 1, 5),  // MOV.L @(pool),R1: busy wait
        0x4110,            // second: DT R1
        0x8BFD,            // BF second
        0x63B1,            // MOV.W @R11,R3
        0x2C31,            // MOV.W R3,@R12
        0xAFED,            // BRA loop
        0x0009,            // NOP
    ];
    let code: &[u16] = match guest {
        Guest::Duet => &master,
        Guest::Solo => &asleep,
        Guest::Poll(_) => &polling,
    };
    for (i, word) in code.iter().enumerate() {
        m.bus.write16(start + 2 * i as u32, *word).unwrap();
    }
    let (pool_at, wait) = match guest {
        Guest::Poll(wait) => (start + 0x40, wait),
        _ => (start + 0x24, 3000),
    };
    let pool = [
        0x25A0_0100,
        0x25A0_1000,
        0x25B0_0000,
        HIGH_WRAM + 0x2000,
        0x1820,
        wait,
    ];
    for (i, word) in pool.into_iter().enumerate() {
        m.bus.write32(pool_at + 4 * i as u32, word).unwrap();
    }
    // The 68000 counts and copies the master's echo.
    let sound: [(u32, u16); 11] = [
        (0, 0x0007),
        (2, 0xFF00), // SSP
        (4, 0),
        (6, 0x0400), // PC
        (0x400, 0x5278),
        (0x402, 0x1000), // ADDQ.W #1,($1000).W
        (0x404, 0x3038),
        (0x406, 0x1002), // MOVE.W ($1002).W,D0
        (0x408, 0x31C0),
        (0x40A, 0x1004), // MOVE.W D0,($1004).W
        (0x40C, 0x60F2), // BRA.S $400
    ];
    for (offset, word) in sound {
        m.bus.write16(SOUND_RAM + offset, word).unwrap();
    }
    for (offset, word) in [
        (0x100, 0x1000),
        (0x102, 0xF000),
        (0x104, 0x2000),
        (0x106, 0xE000),
    ] {
        m.bus.write16(SOUND_RAM + offset, word).unwrap();
    }
    // Slot 0: a four-sample 16-bit loop at 0x100, direct output.
    for (offset, word) in [
        (2, 0x100),
        (4, 0),
        (6, 4),
        (12, 0x100),
        (16, 0),
        (22, 0xE000),
    ] {
        m.bus.write16(SCSP + offset, word).unwrap();
    }
    m.bus.write16(SCSP + 0x400, 0x20F).unwrap();
    if guest != Guest::Duet {
        m.bus.write16(SCSP, 0x1820).unwrap();
    }
    m.bus.set_sound_enabled(true).unwrap();
    m.cpu = crate::cpu::Cpu::power_on(&m.bus.for_cpu(Processor::Master)).unwrap();
    m.cpu_reset_vectors = [None, None];
    remote(m, enabled)
}

fn work_ram(m: &Machine) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(2 * WRAM_SIZE);
    for base in [LOW_WRAM, crate::bus::HIGH_WRAM] {
        for offset in (0..WRAM_SIZE as u32).step_by(4) {
            bytes.extend(m.bus().read32(base + offset).unwrap().to_be_bytes());
        }
    }
    bytes
}

fn compare(remote: &mut Machine, local: &mut Machine, field: usize) -> bool {
    assert!(remote.cpu == local.cpu, "master, field {field}");
    assert!(remote.slave == local.slave, "slave, field {field}");
    assert_eq!(remote.clocks(), local.clocks(), "field {field}");
    let audio = local.drain_audio(8192);
    assert_eq!(remote.drain_audio(8192), audio, "audio, field {field}");
    if field % 16 == 15 {
        assert!(
            work_ram(remote) == work_ram(local),
            "work RAM, field {field}"
        );
        assert_eq!(
            remote.framebuffer().unwrap(),
            local.framebuffer().unwrap(),
            "field {field}"
        );
    }
    audio.iter().any(|&sample| sample != 0)
}

#[test]
fn remote_sound_owner_matches_local_sound_while_the_cpus_share_sound_ram() {
    let (mut remote, mut local) = (duet(true), duet(false));
    let mut owner = RemoteOwner::default();
    let mut audible = false;
    for field in 0..240 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        audible |= compare(&mut remote, &mut local, field);
    }
    // The master observed the 68000's progress through held reads.
    let echo = local.bus().read16(crate::bus::HIGH_WRAM + 0x2000).unwrap();
    assert!(echo > 1000, "{echo}");
    assert!(audible);
    let stats = remote.remote_sound_stats();
    assert!(stats.handoffs > 1000, "{stats:?}");
    assert!(stats.returns > 1000, "{stats:?}");
}

#[test]
fn cd_audio_returns_sound_to_main_on_the_mixed_hardware_guest() {
    let (mut remote, mut local) = (lab(true), lab(false));
    let mut owner = RemoteOwner::default();
    for field in 0..120 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        compare(&mut remote, &mut local, field);
    }
    // The looping CD-DA track keeps Sound local after its first sector.
    let stats = remote.remote_sound_stats();
    assert!(stats.handoffs > 0 && stats.replays > 0, "{stats:?}");
}

#[test]
fn held_reads_without_an_owner_recompute_sound_locally() {
    // `advance_frame` resolves each hold itself, from Main's retained copy.
    let (mut remote, mut local) = (duet(true), duet(false));
    let mut owner = RemoteOwner::default();
    for field in 0..240 {
        if field % 3 == 0 {
            remote.advance_frame().unwrap();
            // The owner discards the intervals Main recomputed.
            owner.receive(&remote.take_remote_sound_messages()).unwrap();
            remote.push_remote_sound_pcm(owner.interval(), &owner.take_pcm());
        } else {
            remote.advance_field_with_owner(&mut owner).unwrap();
        }
        local.advance_frame().unwrap();
        compare(&mut remote, &mut local, field);
    }
    assert!(remote.remote_sound_stats().replays > 10);
}

#[test]
fn a_field_resumes_from_each_part_way_return() {
    let mut m = duet(true);
    let mut owner = RemoteOwner::default();
    let (mut yields, mut holds) = (0, 0);
    for _ in 0..120 {
        loop {
            let progress = m.advance_remote_sound_field().unwrap();
            owner.receive(&m.take_remote_sound_messages()).unwrap();
            m.push_remote_sound_pcm(owner.interval(), &owner.take_pcm());
            match progress {
                FieldProgress::Done => break,
                FieldProgress::Yield => yields += 1,
                FieldProgress::Hold => {
                    holds += 1;
                    let at = m.remote_sound_time().unwrap();
                    let packet = owner.finish(at).unwrap();
                    m.restore_remote_sound(&owner.take_pcm(), &packet).unwrap();
                    // A returned interval accepts no late output.
                    m.push_remote_sound_pcm(owner.interval(), &[1, 2]);
                }
            }
        }
    }
    assert!(yields > 100 && holds > 10, "{yields} {holds}");
    let mut local = duet(false);
    for _ in 0..120 {
        local.advance_frame().unwrap();
    }
    assert!(m.cpu == local.cpu);
    assert_eq!(m.clocks(), local.clocks());
}

#[test]
fn the_owner_rejects_records_out_of_order() {
    let mut m = duet(true);
    let mut owner = RemoteOwner::default();
    // Records before a handoff.
    let mut write = Vec::new();
    crate::sound::remote::put_write(&mut write, 0, crate::sound::SOUND_RAM, &[1, 2]);
    assert!(owner.receive(&write).is_err());
    assert!(owner.receive(&[0xEE]).is_err());
    // Run until Sound is remote, then send a time between slices.
    let mut owner = RemoteOwner::default();
    while m.remote_sound_time().is_none() {
        m.advance_remote_sound_field().unwrap();
    }
    owner.receive(&m.take_remote_sound_messages()).unwrap();
    let mut frontier = Vec::new();
    crate::sound::remote::put_frontier(&mut frontier, m.remote_sound_time().unwrap() + 1);
    assert!(owner.receive(&frontier).is_err());
    // A stale state packet leaves Main's Sound remote.
    assert!(m.restore_remote_sound(&[], b"not a packet").is_err());
    assert!(m.remote_sound_time().is_some());
}

#[test]
fn a_long_interval_recomputed_locally_keeps_all_of_its_output() {
    // No main read for many fields, and none of the owner's output arrives
    // before Main takes Sound back: the recomputed interval is longer than
    // the SCSP output buffer.
    let (mut remote, mut local) = (solo(true), solo(false));
    let (mut expected, mut actual) = (Vec::new(), Vec::new());
    for _ in 0..24 {
        while remote.advance_remote_sound_field().unwrap() != FieldProgress::Done {}
        remote.take_remote_sound_messages();
        actual.extend(remote.drain_audio(8192));
        local.advance_frame().unwrap();
        expected.extend(local.drain_audio(8192));
    }
    assert_eq!(remote.remote_sound_stats().handoffs, 1);
    remote.settle_remote_sound();
    loop {
        let chunk = remote.drain_audio(8192);
        if chunk.is_empty() {
            break;
        }
        actual.extend(chunk);
    }
    assert!(expected.len() > 2 * 16384, "{}", expected.len());
    assert!(expected.iter().any(|&sample| sample != 0));
    assert!(actual == expected);
    assert!(remote.cpu == local.cpu);
}

/// One field with an owner that runs ahead by `budget()` slices after each
/// batch, beside one that only follows the same records: both must release
/// the same output and return the same Sound.
fn field_ahead(
    m: &mut Machine,
    [ahead, follower]: &mut [RemoteOwner; 2],
    budget: &mut impl FnMut() -> u32,
) {
    loop {
        let progress = m.advance_remote_sound_field().unwrap();
        let records = m.take_remote_sound_messages();
        ahead.receive(&records).unwrap();
        follower.receive(&records).unwrap();
        let pcm = ahead.take_pcm();
        assert!(pcm == follower.take_pcm(), "output");
        assert_eq!(ahead.time(), follower.time());
        m.push_remote_sound_pcm(ahead.interval(), &pcm);
        if progress == FieldProgress::Hold {
            let at = m.remote_sound_time().unwrap();
            let packet = ahead.finish(at).unwrap();
            assert!(packet == follower.finish(at).unwrap(), "Sound");
            let pcm = ahead.take_pcm();
            assert!(pcm == follower.take_pcm(), "last output");
            m.restore_remote_sound(&pcm, &packet).unwrap();
        }
        ahead.run_ahead(budget());
        if progress == FieldProgress::Done {
            return;
        }
    }
}

#[test]
fn an_owner_running_ahead_returns_the_sound_and_output_of_one_that_follows() {
    // A poll a field, a write in one pass of thirty-two and a second read
    // in another. An owner with time to spare has every interval computed
    // when its read arrives; a slower one has part of it.
    let schedules: [&[u32]; 3] = [&[u32::MAX], &[0, 1, 7, 300], &[2]];
    for schedule in schedules {
        let (mut remote, mut local) = (poll(true, 20_000), poll(false, 20_000));
        let mut owners = [RemoteOwner::default(), RemoteOwner::default()];
        let mut step = 0;
        let mut budget = || {
            step += 1;
            schedule[step % schedule.len()]
        };
        let mut audible = false;
        for field in 0..180 {
            field_ahead(&mut remote, &mut owners, &mut budget);
            local.advance_frame().unwrap();
            audible |= compare(&mut remote, &mut local, field);
        }
        assert!(audible);
        // Each write arrives behind the owner, which then follows for
        // longer each time; over half of the slices are computed ahead.
        let stats = owners[0].stats();
        assert!(stats.confirmed > 150_000 && stats.ahead >= stats.confirmed);
        assert!((4..=6).contains(&stats.rewinds), "{stats:?}");
        assert_eq!(owners[1].stats(), Default::default());
    }
}

#[test]
fn an_interval_main_recomputes_ends_the_owners_run_ahead() {
    // `advance_frame` resolves each hold from Main's retained copy and
    // tells the owner to discard the interval, also one it ran ahead in.
    let (mut remote, mut local) = (poll(true, 20_000), poll(false, 20_000));
    let mut owners = [RemoteOwner::default(), RemoteOwner::default()];
    for field in 0..180 {
        if field % 8 == 7 {
            remote.advance_frame().unwrap();
            let records = remote.take_remote_sound_messages();
            for owner in &mut owners {
                owner.receive(&records).unwrap();
            }
            let pcm = owners[0].take_pcm();
            assert!(pcm == owners[1].take_pcm());
            remote.push_remote_sound_pcm(owners[0].interval(), &pcm);
            owners[0].run_ahead(u32::MAX);
        } else {
            field_ahead(&mut remote, &mut owners, &mut || u32::MAX);
        }
        local.advance_frame().unwrap();
        compare(&mut remote, &mut local, field);
    }
    assert!(owners[0].stats().confirmed > 50_000);
    assert!(remote.remote_sound_stats().replays > 10);
}
