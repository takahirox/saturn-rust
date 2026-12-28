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
fn cd_audio_reaches_remote_sound_from_mains_cd_block() {
    let (mut remote, mut local) = (lab(true), lab(false));
    let mut owner = RemoteOwner::default();
    let mut audible = false;
    for field in 0..120 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        audible |= compare(&mut remote, &mut local, field);
    }
    // The looping CD-DA track plays through an owner that has no CD block,
    // and Main's CD block reads on as local Sound would have moved it.
    assert!(audible);
    assert!(!remote.bus.cd.audio_quiet());
    let stats = remote.remote_sound_stats();
    assert!(stats.handoffs > 0 && stats.replays == 0, "{stats:?}");
    assert!(remote.remote_sound_time().is_some());
}

#[test]
fn an_enable_change_under_cd_audio_returns_sound_to_main() {
    let (mut remote, mut local) = (lab(true), lab(false));
    let mut owner = RemoteOwner::default();
    let mut audible = false;
    for field in 0..120 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        audible |= compare(&mut remote, &mut local, field);
        // SNDOFF and SNDON while the track plays: the 68000's reset takes
        // Sound off the path on which Main counts the samples.
        if field >= 40 && field % 20 < 2 {
            assert!(!remote.bus.cd.audio_quiet(), "field {field}");
            let replays = remote.remote_sound_stats().replays;
            for m in [&mut remote, &mut local] {
                m.bus.set_sound_enabled(field % 20 == 1).unwrap();
            }
            remote.advance_field_with_owner(&mut owner).unwrap();
            local.advance_frame().unwrap();
            compare(&mut remote, &mut local, field);
            // Sound was remote at SNDOFF; a disabled Sound stays local.
            let returned = u64::from(field % 20 == 0);
            assert_eq!(remote.remote_sound_stats().replays, replays + returned);
        }
    }
    assert!(audible);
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

/// How the master meets the 68000's interrupt request to it.
#[derive(Clone, Copy, PartialEq)]
enum Meets {
    /// Reads IST, then clears the request's latch.
    Status,
    /// Opens the request's mask; the handler counts, resets the request
    /// and masks it again.
    Mask,
    /// Sleeps with the request masked; the test reaches the SCU itself.
    Never,
    /// Leaves the mask open and enables the request's source in MCIEB for
    /// a tenth of each pass; the handler counts and resets the request.
    Enable,
    /// As `Enable`, with the request masked throughout.
    EnableMasked,
}

/// Who enables the 68000's request in MCIEB.
#[derive(Clone, Copy, PartialEq)]
enum Enables {
    /// The 68000, before its first request.
    Sound,
    /// The master, before Sound is first handed off.
    Main,
    /// Only the master's program, if it does.
    Nobody,
}

/// A 68000 that requests Main's interrupt for `high` loop passes about
/// every two fields, and a master that meets the request as `meets` after
/// each busy wait of `wait` iterations.
fn requesting(enabled: bool, meets: Meets, wait: u32, high: u16, enables: Enables) -> Machine {
    let main_enables = enables != Enables::Sound;
    use crate::{
        bus::{BIOS_SIZE, HIGH_WRAM, Processor},
        scu::SCU,
        sound::{SCSP, SOUND_RAM},
    };
    let mut m = Machine::new();
    m.set_fast_mode(true);
    let start = HIGH_WRAM + 0x100;
    let handler = HIGH_WRAM + 0x300;
    let mut rom = vec![0; BIOS_SIZE];
    rom[0..4].copy_from_slice(&start.to_be_bytes());
    rom[4..8].copy_from_slice(&(HIGH_WRAM + 0x10000).to_be_bytes());
    // The SCU's vector for the Sound request.
    rom[0x46 * 4..0x46 * 4 + 4].copy_from_slice(&handler.to_be_bytes());
    m.bus.load_bios(&rom).unwrap();
    let load = |at: u32, register: u16, entry: u32| {
        0xD000 | register << 8 | ((0x80 + 4 * entry - ((at & !3) + 4)) / 4) as u16
    };
    let status = [
        load(0x00, 11, 0), // MOV.L @(pool),R11: IST
        load(0x02, 7, 1),  // MOV.L @(pool),R7: all but the request
        load(0x04, 1, 2),  // loop: MOV.L @(pool),R1: busy wait
        0x4110,            // wait: DT R1
        0x8BFD,            // BF wait
        0x63B2,            // MOV.L @R11,R3
        0x363C,            // ADD R3,R6
        0x7201,            // ADD #1,R2
        0x2B72,            // MOV.L R7,@R11
        0xAFF7,            // BRA loop
        0x0009,            // NOP
    ];
    let mask = [
        load(0x00, 11, 3), // MOV.L @(pool),R11: IMS
        load(0x02, 7, 4),  // MOV.L @(pool),R7: all masked but the request
        load(0x04, 9, 5),  // MOV.L @(pool),R9: ICR
        0xE001,            // MOV #1,R0
        0x2901,            // MOV.W R0,@R9: the SCU supplies the vector
        0xE000,            // MOV #0,R0
        0x400E,            // LDC R0,SR
        load(0x0E, 1, 2),  // loop: MOV.L @(pool),R1: busy wait
        0x4110,            // wait: DT R1
        0x8BFD,            // BF wait
        0x2B72,            // MOV.L R7,@R11
        0x7201,            // ADD #1,R2
        0xAFF9,            // BRA loop
        0x0009,            // NOP
    ];
    let asleep = [
        0x001B, // SLEEP
        0xAFFD, // BRA $-2
        0x0009, // NOP
    ];
    let enable = [
        load(0x00, 11, 3), // MOV.L @(pool),R11: IMS
        load(0x02, 7, 4),  // MOV.L @(pool),R7: all masked but the request
        load(0x04, 9, 5),  // MOV.L @(pool),R9: ICR
        0xE001,            // MOV #1,R0
        0x2901,            // MOV.W R0,@R9: the SCU supplies the vector
        load(0x0A, 12, 6), // MOV.L @(pool),R12: MCIEB
        0x2B72,            // MOV.L R7,@R11: the mask stays open
        0xE000,            // MOV #0,R0
        0x400E,            // LDC R0,SR
        0xE000,            // loop: MOV #0,R0
        0x2C01,            // MOV.W R0,@R12: no source
        load(0x16, 1, 2),  // MOV.L @(pool),R1: busy wait
        0x4110,            // wait: DT R1
        0x8BFD,            // BF wait
        0xE020,            // MOV #$20,R0
        0x2C01,            // MOV.W R0,@R12: the 68000's request
        load(0x20, 1, 7),  // MOV.L @(pool),R1: a tenth of the wait
        0x4110,            // enabled: DT R1
        0x8BFD,            // BF enabled
        0x7201,            // ADD #1,R2
        0xAFF3,            // BRA loop
        0x0009,            // NOP
    ];
    let code: &[u16] = match meets {
        Meets::Status => &status,
        Meets::Mask => &mask,
        Meets::Never => &asleep,
        Meets::Enable | Meets::EnableMasked => &enable,
    };
    for (i, word) in code.iter().enumerate() {
        m.bus.write16(start + 2 * i as u32, *word).unwrap();
    }
    let pool = [
        SCU + 0xA4,
        !0x40,
        wait,
        SCU + 0xA0,
        if meets == Meets::EnableMasked {
            0xBFFF
        } else {
            0xBFBF
        },
        0xFFFF_FEE0,
        0x2000_0000 | (SCSP + 0x42A),
        wait / 10,
    ];
    for (i, word) in pool.into_iter().enumerate() {
        m.bus.write32(start + 0x80 + 4 * i as u32, word).unwrap();
    }
    // Only the handler masks the request, at the request's own level: no
    // acceptance is under way when the mask closes.
    for (i, word) in [
        0x7501, // ADD #1,R5
        0xD904, // MOV.L @(pool),R9: MCIRE
        0xEA20, // MOV #$20,R10
        0x29A1, // MOV.W R10,@R9
        0xD903, // MOV.L @(pool),R9: IMS
        0xDA04, // MOV.L @(pool),R10: all masked
        0x29A2, // MOV.L R10,@R9
        0x002B, // RTE
        0x0009, // NOP
    ]
    .into_iter()
    .enumerate()
    {
        // `Meets::Enable` leaves the mask open.
        let word = if meets == Meets::Enable && (4..7).contains(&i) {
            0x0009
        } else {
            word
        };
        m.bus.write16(handler + 2 * i as u32, word).unwrap();
    }
    for (i, word) in [0x25B0_042E, SCU + 0xA0, 0xBFFF].into_iter().enumerate() {
        m.bus.write32(handler + 0x14 + 4 * i as u32, word).unwrap();
    }
    // MCIEB, MCIPD and MCIRE bit 5: the request the 68000 makes by a write.
    let enable = if main_enables { 0x4E71 } else { 0x33FC };
    let sound: [(u32, u16); 22] = [
        (0, 0x0007),
        (2, 0xFF00), // SSP
        (4, 0),
        (6, 0x0400), // PC
        (0x400, enable),
        (0x402, if main_enables { 0x4E71 } else { 0x0020 }),
        (0x404, if main_enables { 0x4E71 } else { 0x0010 }),
        (0x406, if main_enables { 0x4E71 } else { 0x042A }), // MOVE.W #$20,($10042A).L
        (0x408, 0x303C),
        (0x40A, 0x7FFF), // MOVE.W #$7FFF,D0
        (0x40C, 0x51C8),
        (0x40E, 0xFFFE), // DBRA D0,$40C
        (0x410, 0x33FC),
        (0x412, 0x0020),
        (0x414, 0x0010),
        (0x416, 0x042C), // MOVE.W #$20,($10042C).L
        (0x418, 0x303C),
        (0x41A, high), // MOVE.W #high,D0
        (0x41C, 0x51C8),
        (0x41E, 0xFFFE), // DBRA D0,$41C
        (0x420, 0x33FC),
        (0x422, 0x0020),
    ];
    for (offset, word) in sound {
        m.bus.write16(SOUND_RAM + offset, word).unwrap();
    }
    for (offset, word) in [
        (0x424, 0x0010),
        (0x426, 0x042E), // MOVE.W #$20,($10042E).L
        (0x428, 0x60DE), // BRA.S $408
    ] {
        m.bus.write16(SOUND_RAM + offset, word).unwrap();
    }
    if enables == Enables::Main {
        m.bus.write16(SCSP + 0x42A, 0x20).unwrap();
    }
    m.bus.set_sound_enabled(true).unwrap();
    m.cpu = crate::cpu::Cpu::power_on(&m.bus.for_cpu(Processor::Master)).unwrap();
    m.cpu_reset_vectors = [None, None];
    remote(m, enabled)
}

/// Fields of `guest` with an owner beside local Sound, and of another
/// machine that recomputes the interval itself at every return.
fn requested(guest: impl Fn(bool) -> Machine, fields: usize) -> [Machine; 3] {
    let (mut remote, mut alone, mut local) = (guest(true), guest(true), guest(false));
    let (mut owner, mut other) = (RemoteOwner::default(), RemoteOwner::default());
    for field in 0..fields {
        remote.advance_field_with_owner(&mut owner).unwrap();
        loop {
            let progress = alone.advance_remote_sound_field().unwrap();
            other.receive(&alone.take_remote_sound_messages()).unwrap();
            alone.push_remote_sound_pcm(other.interval(), &other.take_pcm());
            match progress {
                FieldProgress::Done => break,
                FieldProgress::Yield => (),
                FieldProgress::Hold => alone.settle_remote_sound(),
            }
        }
        local.advance_frame().unwrap();
        let audio = local.drain_audio(8192);
        for (m, name) in [(&mut remote, "owner"), (&mut alone, "alone")] {
            assert!(m.cpu == local.cpu, "master, {name}, field {field}");
            assert_eq!(m.clocks(), local.clocks(), "{name}, field {field}");
            assert_eq!(m.drain_audio(8192), audio, "audio, {name}, field {field}");
            if field % 16 == 15 {
                assert!(work_ram(m) == work_ram(&local), "{name}, field {field}");
            }
        }
    }
    // What the SCU latched shows once Sound is back.
    for m in [&mut remote, &mut alone] {
        m.settle_remote_sound();
        assert_eq!(
            m.bus().read32(crate::scu::SCU + 0xA4).unwrap(),
            local.bus().read32(crate::scu::SCU + 0xA4).unwrap()
        );
    }
    [remote, alone, local]
}

#[test]
fn a_masked_sound_request_is_latched_when_main_reads_its_status() {
    for enables in [Enables::Sound, Enables::Main] {
        let [remote, alone, local] = requested(
            |enabled| requesting(enabled, Meets::Status, 3000, 0x800, enables),
            240,
        );
        // The master read the latch set and clear, many times a field.
        let (reads, sum) = (local.cpu.state().r[2], local.cpu.state().r[6]);
        assert!(reads > 1000, "{reads}");
        assert!(sum & 0x7F >= 0x40 || sum > 0x40, "{sum:x}");
        for m in [&remote, &alone] {
            let stats = m.remote_sound_stats();
            assert!(stats.handoffs > 200, "{stats:?}");
        }
        assert!(remote.remote_sound_stats().returns > 200);
        assert!(alone.remote_sound_stats().replays > 200);
    }
}

#[test]
fn with_no_source_enabled_the_scu_accesses_leave_sound_with_its_owner() {
    for meets in [Meets::Status, Meets::Mask] {
        let [remote, alone, local] = requested(
            |enabled| requesting(enabled, meets, 3000, 0x800, Enables::Nobody),
            120,
        );
        // The master read and cleared the latch, or opened the mask, many
        // times a field: no request can be behind either.
        assert!(local.cpu.state().r[2] > 500);
        assert_eq!(local.cpu.state().r[5], 0);
        // The one local recomputation is the helper's, after the fields.
        for m in [&remote, &alone] {
            let stats = m.remote_sound_stats();
            assert_eq!((stats.handoffs, stats.returns, stats.replays), (1, 0, 1));
        }
    }
}

#[test]
fn a_source_main_enables_while_the_scu_shows_the_request_returns_sound() {
    for (wait, high) in [(20_000, 0x2000), (3000, 0x800)] {
        let [remote, alone, local] = requested(
            |enabled| requesting(enabled, Meets::Enable, wait, high, Enables::Nobody),
            240,
        );
        // The handler ran for requests that met an enabled source.
        let (passes, taken) = (local.cpu.state().r[2], local.cpu.state().r[5]);
        assert!(
            passes > 300 && (20..=140).contains(&taken),
            "{passes} {taken}"
        );
        // Sound was handed off with no source enabled, the mask open, and
        // came back at the master's enabling write.
        let stats = remote.remote_sound_stats();
        assert!(stats.handoffs > 300 && stats.returns > 300, "{stats:?}");
        assert!(alone.remote_sound_stats().replays > 300);
    }
}

#[test]
fn a_source_main_enables_under_the_mask_is_a_record() {
    let [remote, alone, local] = requested(
        |enabled| requesting(enabled, Meets::EnableMasked, 3000, 0x800, Enables::Nobody),
        120,
    );
    // The master enabled and disabled the source many times a field, and
    // requests met it enabled: the SCU latched them and took none.
    assert!(local.cpu.state().r[2] > 300);
    assert_eq!(local.cpu.state().r[5], 0);
    assert_ne!(
        local.bus().read32(crate::scu::SCU + 0xA4).unwrap() & 0x40,
        0
    );
    // Sound never came back for a write; the one local recomputation is
    // the helper's, after the fields.
    for m in [&remote, &alone] {
        let stats = m.remote_sound_stats();
        assert_eq!((stats.handoffs, stats.returns, stats.replays), (1, 0, 1));
    }
}

#[test]
fn the_host_enabling_a_source_while_the_scu_shows_the_request_takes_sound_back() {
    use crate::{scu::SCU, sound::SCSP};
    let (mut remote, mut local) = (
        requesting(true, Meets::Never, 0, 0x800, Enables::Nobody),
        requesting(false, Meets::Never, 0, 0x800, Enables::Nobody),
    );
    let mut owner = RemoteOwner::default();
    let mut returned = 0;
    for field in 0..120 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        compare(&mut remote, &mut local, field);
        let phase = field % 8;
        for m in [&mut remote, &mut local] {
            match phase {
                // No source, the mask open: Sound is handed off.
                0 => {
                    m.bus.write16(SCSP + 0x42A, 0).unwrap();
                    m.bus.write32(SCU + 0xA4, !0x40).unwrap();
                    m.bus.write32(SCU + 0xA0, 0xBFBF).unwrap();
                }
                // The request's source while the SCU shows the request.
                3 => m.bus.write16(SCSP + 0x42A, 0x20).unwrap(),
                // The mask closes: Sound is handed off with a source.
                5 => m.bus.write32(SCU + 0xA0, 0xBFFF).unwrap(),
                _ => (),
            }
        }
        let is_remote = remote.remote_sound_time().is_some();
        match phase {
            1 | 2 | 6 | 7 => assert!(is_remote, "field {field}"),
            3 | 4 => assert!(!is_remote, "field {field}"),
            _ => (),
        }
        returned += u32::from(phase == 3);
        assert_eq!(
            remote.bus().read32(SCU + 0xA4).unwrap(),
            local.bus().read32(SCU + 0xA4).unwrap(),
            "field {field}"
        );
    }
    // Also at each clearing write and status read under a hidden request.
    assert!(remote.remote_sound_stats().replays >= 2 * returned as u64);
    assert_eq!(returned, 15);
}

#[test]
fn a_sound_request_raised_under_the_mask_interrupts_when_main_opens_it() {
    for (wait, high) in [(3000, 0x800), (40_000, 0x10), (700, 0x2000)] {
        let [remote, alone, local] = requested(
            |enabled| requesting(enabled, Meets::Mask, wait, high, Enables::Sound),
            240,
        );
        // The 68000 requests once in about two fields. The handler ran
        // for the requests, at once or when the master next opened the
        // mask, and each opening returned Sound.
        let taken = local.cpu.state().r[5];
        assert!((40..=140).contains(&taken), "{taken} with wait {wait}");
        let stats = remote.remote_sound_stats();
        assert!(stats.handoffs > 40 && stats.returns > 40, "{stats:?}");
        // Without an owner Main recomputes the interval at the opening.
        assert!(alone.remote_sound_stats().replays > 40);
    }
}

#[test]
fn the_host_reads_and_clears_a_remote_sound_request_between_fields() {
    use crate::scu::SCU;
    // The master sleeps: only these accesses return Sound, and each
    // recomputes the interval, as a DMA or an exception frame would.
    let (mut remote, mut local) = (
        requesting(true, Meets::Never, 0, 0x800, Enables::Sound),
        requesting(false, Meets::Never, 0, 0x800, Enables::Sound),
    );
    let mut owner = RemoteOwner::default();
    let (mut set, mut clear, mut settled) = (0, 0, 0);
    for field in 0..120 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        compare(&mut remote, &mut local, field);
        match field % 5 {
            // Main takes Sound back without the owner: the request of the
            // interval it recomputes is latched as local Sound latched it.
            0 => {
                assert!(remote.remote_sound_time().is_some(), "field {field}");
                remote.settle_remote_sound();
                let status = remote.bus().read32(SCU + 0xA4).unwrap();
                assert_eq!(status, local.bus().read32(SCU + 0xA4).unwrap(), "{field}");
                settled += status >> 6 & 1;
            }
            // A read while Sound is remote sees what local Sound latched.
            1 => {
                assert!(remote.remote_sound_time().is_some(), "field {field}");
                let status = remote.bus().read32(SCU + 0xA4).unwrap();
                assert_eq!(status, local.bus().read32(SCU + 0xA4).unwrap(), "{field}");
                set += status >> 6 & 1;
            }
            // Clearing the latch needs it first; other bits do not.
            3 => {
                for m in [&mut remote, &mut local] {
                    m.bus.write32(SCU + 0xA4, !1).unwrap();
                }
                assert!(remote.remote_sound_time().is_some(), "field {field}");
                for m in [&mut remote, &mut local] {
                    m.bus.write32(SCU + 0xA4, !0x40).unwrap();
                }
                assert!(remote.remote_sound_time().is_none(), "field {field}");
                let status = remote.bus().read32(SCU + 0xA4).unwrap();
                assert_eq!(status, local.bus().read32(SCU + 0xA4).unwrap(), "{field}");
                clear += !status >> 6 & 1;
            }
            _ => (),
        }
    }
    assert!(
        set > 5 && clear > 5 && settled > 5,
        "{set} {clear} {settled}"
    );
    assert!(remote.remote_sound_stats().replays > 30);
}

#[test]
fn a_transfer_that_waits_for_the_sound_request_keeps_sound_local() {
    use crate::{bus::HIGH_WRAM, scu::SCU};
    let (mut remote, mut local) = (
        requesting(true, Meets::Never, 0, 0x10, Enables::Sound),
        requesting(false, Meets::Never, 0, 0x10, Enables::Sound),
    );
    let mut owner = RemoteOwner::default();
    // Level 0 copies a longword of work RAM to VDP2 VRAM.
    let (source, target) = (HIGH_WRAM + 0x3000, 0x05E0_0000);
    let mut copies = 0;
    for field in 0..160 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        compare(&mut remote, &mut local, field);
        assert_eq!(remote.bus().read32(target), local.bus().read32(target));
        match field % 40 {
            19 => {
                assert!(remote.remote_sound_time().is_some(), "field {field}");
                for m in [&mut remote, &mut local] {
                    m.bus.write32(source, 0x1000 + field as u32).unwrap();
                    m.bus.write32(SCU, source).unwrap();
                    m.bus.write32(SCU + 4, target).unwrap();
                    m.bus.write32(SCU + 8, 4).unwrap();
                    m.bus.write32(SCU + 12, 0x101).unwrap();
                }
                // A mode that waits for the request returns Sound even
                // before the enable. The mode stays: later the enable
                // alone returns it.
                if field < 40 {
                    for m in [&mut remote, &mut local] {
                        m.bus.write32(SCU + 20, 5).unwrap();
                    }
                    assert!(remote.remote_sound_time().is_none(), "field {field}");
                }
                for m in [&mut remote, &mut local] {
                    m.bus.write32(SCU + 16, 0x100).unwrap();
                }
                assert!(remote.remote_sound_time().is_none(), "field {field}");
            }
            // Each request starts the transfer while the channel waits.
            20..=38 => assert!(remote.remote_sound_time().is_none(), "field {field}"),
            39 => {
                let copied = local.bus().read32(target).unwrap();
                copies += u32::from(copied == 0x1000 + field as u32 - 20);
                for m in [&mut remote, &mut local] {
                    m.bus.write32(SCU + 16, 0).unwrap();
                }
            }
            _ => assert!(remote.remote_sound_time().is_some(), "field {field}"),
        }
    }
    assert_eq!(copies, 4);
}

#[test]
fn an_interval_no_read_ends_is_ended_by_the_length_of_its_log() {
    // The mixed guest plays its track and never reads Sound: every sample
    // is a record of one interval, on the owner and in Main's log.
    let (mut remote, mut local) = (lab(true), lab(false));
    let mut owner = RemoteOwner::default();
    let mut longest = 0;
    for field in 0..200 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        compare(&mut remote, &mut local, field);
        longest = longest.max(remote.bus.remote_sound_log());
    }
    // A slice adds one sample of thirteen bytes at most.
    assert!((250_000..(1 << 18) + 13).contains(&longest), "{longest}");
    let stats = remote.remote_sound_stats();
    assert!(
        (6..=9).contains(&stats.returns) && stats.replays == 0,
        "{stats:?}"
    );
    // A machine without the owner recomputes those intervals from the
    // samples it logged.
    let [_, alone, _] = requested(lab, 120);
    assert!(alone.remote_sound_stats().replays >= 3);
}

#[test]
fn a_source_the_host_enables_under_the_mask_arms_the_interval() {
    use crate::{scu::SCU, sound::SCSP};
    // By its word, a longword that straddles it, and its low byte.
    for write in 0..3 {
        let (mut remote, mut local) = (
            requesting(true, Meets::Never, 0, 0x800, Enables::Nobody),
            requesting(false, Meets::Never, 0, 0x800, Enables::Nobody),
        );
        let mut owner = RemoteOwner::default();
        let mut seen = 0;
        for field in 0..80 {
            remote.advance_field_with_owner(&mut owner).unwrap();
            local.advance_frame().unwrap();
            compare(&mut remote, &mut local, field);
            if field == 3 {
                assert!(remote.remote_sound_time().is_some());
                for m in [&mut remote, &mut local] {
                    match write {
                        0 => m.bus.write16(SCSP + 0x42A, 0x20).unwrap(),
                        1 => m.bus.write32(SCSP + 0x428, 0x20).unwrap(),
                        _ => m.bus.write8(SCSP + 0x42B, 0x20).unwrap(),
                    }
                }
                // The SCU hides the request: the write is a record.
                assert!(remote.remote_sound_time().is_some(), "write {write}");
            }
            if field > 3 && field % 4 == 0 {
                let status = remote.bus().read32(SCU + 0xA4).unwrap();
                assert_eq!(status, local.bus().read32(SCU + 0xA4).unwrap(), "{field}");
                seen += status >> 6 & 1;
                for m in [&mut remote, &mut local] {
                    m.bus.write32(SCU + 0xA4, !0x40).unwrap();
                }
            }
        }
        assert!(seen > 3, "{seen} with write {write}");
    }
}

#[test]
fn a_request_a_local_recomputation_showed_stays_latched() {
    use crate::scu::SCU;
    let (mut remote, mut local) = (
        requesting(true, Meets::Never, 0, 0x10, Enables::Sound),
        requesting(false, Meets::Never, 0, 0x10, Enables::Sound),
    );
    let mut owner = RemoteOwner::default();
    let (mut shown, mut kept) = (0, 0);
    for field in 0..160 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        compare(&mut remote, &mut local, field);
        let read = |remote: &Machine, local: &Machine| {
            let status = remote.bus().read32(SCU + 0xA4).unwrap();
            assert_eq!(status, local.bus().read32(SCU + 0xA4).unwrap(), "{field}");
            status >> 6 & 1
        };
        match field % 8 {
            // The host's read recomputes the interval; the fields after
            // it make that recomputation Main's Sound.
            1 => shown += read(&remote, &local),
            2 | 3 => kept += read(&remote, &local),
            5 => {
                for m in [&mut remote, &mut local] {
                    m.bus.write32(SCU + 0xA4, !0x40).unwrap();
                }
            }
            _ => (),
        }
    }
    assert!(shown > 3 && kept > 3, "{shown} {kept}");
}

#[test]
fn an_scsp_transfer_main_starts_can_enable_a_source() {
    use crate::sound::{SCSP, SOUND_RAM};
    // The master opens the mask in a loop; no source is enabled until the
    // host has the SCSP copy one from sound RAM into MCIEB.
    let guest = |enabled| requesting(enabled, Meets::Mask, 3000, 0x800, Enables::Nobody);
    let (mut remote, mut local) = (guest(true), guest(false));
    let mut owner = RemoteOwner::default();
    for field in 0..120 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        compare(&mut remote, &mut local, field);
        if field == 3 {
            assert!(remote.remote_sound_time().is_some());
            for m in [&mut remote, &mut local] {
                m.bus.write16(SOUND_RAM + 0x7000, 0x20).unwrap();
                m.bus.write16(SCSP + 0x412, 0x7000).unwrap();
                m.bus.write16(SCSP + 0x414, 0x042A).unwrap();
                m.bus.write16(SCSP + 0x416, 0x1002).unwrap();
            }
            // The SCU shows the request: the start needs canonical Sound.
            assert!(remote.remote_sound_time().is_none());
        }
    }
    let taken = local.cpu.state().r[5];
    assert!(taken > 20, "{taken}");
}

#[test]
fn an_scsp_transfer_main_starts_under_the_mask_arms_the_interval() {
    use crate::{
        scu::SCU,
        sound::{SCSP, SOUND_RAM},
    };
    // The start by its word, by a longword with the address, and by bytes.
    for write in 0..3 {
        let (mut remote, mut local) = (
            requesting(true, Meets::Never, 0, 0x800, Enables::Nobody),
            requesting(false, Meets::Never, 0, 0x800, Enables::Nobody),
        );
        let mut owner = RemoteOwner::default();
        let mut seen = 0;
        for field in 0..80 {
            remote.advance_field_with_owner(&mut owner).unwrap();
            local.advance_frame().unwrap();
            compare(&mut remote, &mut local, field);
            if field == 3 {
                assert!(remote.remote_sound_time().is_some());
                for m in [&mut remote, &mut local] {
                    m.bus.write16(SOUND_RAM + 0x7000, 0x20).unwrap();
                    m.bus.write16(SCSP + 0x412, 0x7000).unwrap();
                    match write {
                        0 => {
                            m.bus.write16(SCSP + 0x414, 0x042A).unwrap();
                            m.bus.write16(SCSP + 0x416, 0x1002).unwrap();
                        }
                        1 => m.bus.write32(SCSP + 0x414, 0x042A_1002).unwrap(),
                        _ => {
                            m.bus.write16(SCSP + 0x414, 0x042A).unwrap();
                            m.bus.write8(SCSP + 0x417, 0x02).unwrap();
                            m.bus.write8(SCSP + 0x416, 0x10).unwrap();
                        }
                    }
                }
                // The SCU hides the request: the start is a record.
                assert!(remote.remote_sound_time().is_some(), "write {write}");
            }
            if field > 3 && field % 4 == 0 {
                let status = remote.bus().read32(SCU + 0xA4).unwrap();
                assert_eq!(status, local.bus().read32(SCU + 0xA4).unwrap(), "{field}");
                seen += status >> 6 & 1;
                for m in [&mut remote, &mut local] {
                    m.bus.write32(SCU + 0xA4, !0x40).unwrap();
                }
            }
        }
        assert!(seen > 3, "{seen} with write {write}");
    }
}

#[test]
fn sound_is_not_handed_off_under_an_scsp_transfer_in_flight() {
    use crate::sound::{SCSP, SOUND_RAM};
    // The master opens the mask in a loop and no source is enabled. The
    // host starts a transfer into MCIEB on local Sound and gives Sound an
    // owner before the transfer has run.
    let guest = || requesting(false, Meets::Mask, 3000, 0x800, Enables::Nobody);
    let (mut remote, mut local) = (guest(), guest());
    let mut owner = RemoteOwner::default();
    for field in 0..120 {
        remote.advance_field_with_owner(&mut owner).unwrap();
        local.advance_frame().unwrap();
        compare(&mut remote, &mut local, field);
        if field == 3 {
            for m in [&mut remote, &mut local] {
                m.bus.write16(SOUND_RAM + 0x7000, 0x20).unwrap();
                m.bus.write16(SCSP + 0x412, 0x7000).unwrap();
                m.bus.write16(SCSP + 0x414, 0x042A).unwrap();
                m.bus.write16(SCSP + 0x416, 0x1002).unwrap();
            }
            remote.set_remote_sound(true);
        }
    }
    let taken = local.cpu.state().r[5];
    assert!(taken > 20, "{taken}");
    assert!(remote.remote_sound_stats().handoffs > 20);
}
