//! The owner that runs ahead, beside one that only follows the records.
use super::*;
use crate::sound::{SCSP, SOUND_RAM};

/// The owner as it was before it ran ahead.
#[derive(Default)]
struct Follower {
    sound: Sound,
    delta: Delta,
    active: bool,
    pcm: Vec<i16>,
    request: bool,
}
impl Follower {
    fn receive(&mut self, bytes: &[u8]) -> Result<(), String> {
        for record in records(bytes) {
            match record? {
                Record::Handoff(delta) => {
                    if self.active {
                        return Err("remote sound handoff while owned".into());
                    }
                    self.delta
                        .import(&mut self.sound, delta, None)
                        .map_err(str::to_owned)?;
                    self.active = true;
                    self.request = false;
                    self.pcm.clear();
                }
                Record::Abandon => {
                    self.delta.revert(&mut self.sound);
                    self.active = false;
                    self.pcm.clear();
                }
                record => {
                    if !self.active {
                        return Err("remote sound record without ownership".into());
                    }
                    self.sound
                        .replay(&record, &mut self.pcm, &mut self.request)?;
                }
            }
        }
        Ok(())
    }
    fn finish(&mut self, at: u64) -> Result<Vec<u8>, String> {
        if !self.active {
            return Err("remote sound finish without ownership".into());
        }
        self.sound
            .advance_slices(at, &mut self.pcm, &mut self.request)?;
        let mut packet = self.delta.export(&mut self.sound).map_err(str::to_owned)?;
        packet.push(u8::from(self.request));
        self.active = false;
        Ok(packet)
    }
}

fn load(sound: &mut Sound, base: u32, words: &[(u32, u16)]) {
    for &(offset, word) in words {
        sound
            .main_write(base + offset, &word.to_be_bytes())
            .unwrap();
    }
}
/// A 68000 that counts in RAM and copies the word Main writes, and a slot
/// that loops four samples.
fn guest() -> Sound {
    let mut sound = Sound::default();
    let program = [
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
        (0x100, 0x1000),
        (0x102, 0xF000),
        (0x104, 0x2000),
        (0x106, 0xE000),
    ];
    load(&mut sound, SOUND_RAM, &program);
    let slot = [
        (2, 0x100),
        (4, 0),
        (6, 4),
        (12, 0x100),
        (16, 0),
        (22, 0xE000),
        (0x400, 0x20F),
        (0, 0x1820),
    ];
    load(&mut sound, SCSP, &slot);
    sound.set_enabled(true).unwrap();
    sound
}
/// A 68000 that waits and then gives a DSP step a reserved input: Sound
/// faults at the next sample.
fn faulting() -> Sound {
    let mut sound = Sound::default();
    let program = [
        (0, 0x0007),
        (2, 0xFF00),
        (4, 0),
        (6, 0x0400),
        (0x400, 0x303C),
        (0x402, 0x5FFF), // MOVE.W #$5FFF,D0
        (0x404, 0x51C8),
        (0x406, 0xFFFE), // DBRA D0,$404
        (0x408, 0x33FC),
        (0x40A, 0x0C80),
        (0x40C, 0x0010),
        (0x40E, 0x0802), // MOVE.W #$0C80,($100802).L
        (0x410, 0x60FE), // BRA.S $410
    ];
    load(&mut sound, SOUND_RAM, &program);
    sound.set_enabled(true).unwrap();
    sound
}

/// A field of 1,754 slices; every few fields have one more.
const FIELD_SLICES: u64 = 1754;

/// Main's side of the protocol, and both owners.
struct Bench {
    main: Sound,
    delta: Delta,
    ahead: RemoteOwner,
    follower: Follower,
    /// The last read, and the time Main's records reach.
    read: u64,
    time: u64,
    audible: bool,
    /// The last returned interval requested Main's interrupt.
    requested: bool,
}
impl Bench {
    fn new(main: Sound) -> Self {
        Self {
            read: main.time,
            time: main.time,
            main,
            delta: Delta::default(),
            ahead: RemoteOwner::default(),
            follower: Follower::default(),
            audible: false,
            requested: false,
        }
    }
    /// Reads a field apart until the owner runs ahead.
    fn trained() -> Self {
        let mut bench = Self::new(guest());
        for _ in 0..3 {
            assert!(!bench.field());
        }
        assert!(bench.field());
        bench
    }
    /// The owners must agree on all that a host sees of them.
    fn agree(&mut self) {
        assert_eq!(self.ahead.time(), self.follower.sound.time);
        assert_eq!(self.ahead.active(), self.follower.active);
        let pcm = self.ahead.take_pcm();
        assert!(pcm == std::mem::take(&mut self.follower.pcm), "output");
        self.audible |= pcm.iter().any(|&sample| sample != 0);
    }
    fn send(&mut self, records: &[u8]) -> Result<(), String> {
        let result = self.ahead.receive(records);
        assert_eq!(result, self.follower.receive(records));
        self.agree();
        result
    }
    /// Main keeps Sound for `gap` slices, then hands it to both owners.
    fn handoff(&mut self, gap: u64) -> u64 {
        self.time = self.main.time + gap * SLICE;
        self.main
            .advance_slices(self.time, &mut Vec::new(), &mut false)
            .unwrap();
        let mut records = Vec::new();
        put_handoff(&mut records, &self.delta.export(&mut self.main).unwrap());
        self.send(&records).unwrap();
        self.time
    }
    /// A frontier every `every` slices up to `to`. The owner runs ahead
    /// by at most `budget` slices before each, as a Worker between
    /// messages, and after the last.
    fn frontiers(&mut self, to: u64, every: u64, budget: u32) {
        while self.time < to {
            self.ahead.run_ahead(budget);
            self.time = (self.time + every * SLICE).min(to);
            let mut records = Vec::new();
            put_frontier(&mut records, self.time);
            self.send(&records).unwrap();
        }
        self.ahead.run_ahead(budget);
    }
    fn write(&mut self, at: u64, offset: u32, word: u16) {
        let mut records = Vec::new();
        put_write(&mut records, at, SOUND_RAM + offset, &word.to_be_bytes());
        self.send(&records).unwrap();
        self.time = at;
    }
    /// Main reads at `at`: both owners return Sound.
    fn finish(&mut self, at: u64) {
        let packet = self.ahead.finish(at).unwrap();
        assert!(packet == self.follower.finish(at).unwrap(), "Sound");
        self.agree();
        let (&request, sound) = packet.split_last().unwrap();
        self.requested = request != 0;
        self.delta.import(&mut self.main, sound, Some(at)).unwrap();
        (self.read, self.time) = (at, at);
    }
    /// An interval that Main's read at `at` ends, with a frontier every
    /// `every` slices and an owner with time to spare. True if it ran ahead.
    fn interval(&mut self, at: u64, every: u64) -> bool {
        let before = self.ahead.stats().ahead;
        self.handoff(64);
        self.frontiers(at - SLICE, every, u32::MAX);
        self.finish(at);
        self.ahead.stats().ahead != before
    }
    fn field(&mut self) -> bool {
        self.interval(self.read + FIELD_SLICES * SLICE, 128)
    }
}

#[test]
fn a_steady_reader_finds_the_owner_a_margin_short_of_every_read() {
    let mut bench = Bench::new(guest());
    for field in 0..60 {
        // Six reads a field apart show the longer period; the seventh
        // then comes a slice before its expected time.
        let slices = FIELD_SLICES + u64::from(field % 7 != 6);
        let before = bench.ahead.stats();
        let ran = bench.interval(bench.read + slices * SLICE, 128);
        assert_eq!(ran, field >= 3, "field {field}");
        if ran {
            // From the handoff, 64 slices after the last read, to two to
            // eight slices before this one, and all of it confirmed.
            let stats = bench.ahead.stats();
            let ahead = stats.ahead - before.ahead;
            assert!((slices - 72..=slices - 66).contains(&ahead), "{ahead}");
            assert_eq!(stats.confirmed - before.confirmed, ahead);
        }
    }
    assert_eq!(bench.ahead.stats().rewinds, 0);
    assert!(bench.audible);
}

#[test]
fn two_reads_a_field_are_both_met_without_a_return() {
    let mut bench = Bench::new(guest());
    for field in 0..24 {
        // A frontier every slice: some arrive within the margin of an
        // expected read, which the owner must still wait for.
        let first = bench.read + 1054 * SLICE;
        let ran = [
            bench.interval(first, 1),
            bench.interval(first + 700 * SLICE, 1),
        ];
        assert!(field < 3 || ran == [true; 2], "field {field}");
    }
    let stats = bench.ahead.stats();
    assert_eq!(stats.rewinds, 0);
    assert_eq!(stats.confirmed, stats.ahead);
}

#[test]
fn a_write_ends_the_run_and_is_applied_once() {
    let mut bench = Bench::trained();
    // Behind the owner: it returns to the handoff and follows from there.
    let origin = bench.handoff(64);
    assert!(!bench.ahead.run_ahead(u32::MAX));
    let ahead = bench.ahead.stats().ahead;
    bench.write(origin + 300 * SLICE, 0x1002, 0x1234);
    assert_eq!(bench.ahead.stats().rewinds, 1);
    assert!(!bench.ahead.run_ahead(u32::MAX));
    assert_eq!(bench.ahead.sound.time, origin + 300 * SLICE);
    // A second write must find the first applied, also by an owner that
    // is asked to run ahead in between.
    bench.frontiers(origin + 600 * SLICE, 128, u32::MAX);
    bench.write(origin + 900 * SLICE, 0x102, 0x0800);
    bench.frontiers(origin + 1000 * SLICE, 128, u32::MAX);
    bench.finish(origin + 1100 * SLICE);
    assert_eq!(bench.ahead.stats().ahead, ahead);
    assert_eq!(bench.ahead.stats().rewinds, 1);
    // It came early in the run, so it is not held against the owner as
    // one late in the run is.
    assert_eq!(bench.ahead.cadence.strikes, 0);
    assert_eq!(held(&mut bench), 5);
    let origin = bench.handoff(64);
    assert!(!bench.ahead.run_ahead(u32::MAX));
    bench.write(origin + 1300 * SLICE, 0x1002, 0x5678);
    bench.finish(bench.read + FIELD_SLICES * SLICE);
    assert_eq!(bench.ahead.stats().rewinds, 2);
    assert_eq!(bench.ahead.cadence.strikes, 1);

    // Ahead of an owner that had little time: nothing to return to.
    assert!(!bench.field());
    let mut bench = Bench::trained();
    let origin = bench.handoff(64);
    assert!(bench.ahead.run_ahead(100));
    bench.write(origin + 300 * SLICE, 0x1002, 0x4321);
    assert!(!bench.ahead.run_ahead(u32::MAX));
    assert_eq!(bench.ahead.sound.time, origin + 300 * SLICE);
    bench.write(origin + 600 * SLICE, 0x102, 0x0800);
    bench.finish(origin + 700 * SLICE);
    assert_eq!(bench.ahead.stats().rewinds, 0);
}

/// The fields up to and including the first that runs ahead again.
fn held(bench: &mut Bench) -> usize {
    (1..100).find(|_| bench.field()).unwrap()
}

#[test]
fn the_owner_follows_for_four_reads_after_an_interval_with_a_write() {
    let mut bench = Bench::trained();
    // A write the owner had not reached costs nothing, and still shows
    // that the guest is talking to its driver.
    let origin = bench.handoff(64);
    bench.frontiers(origin + 256 * SLICE, 128, 0);
    bench.write(origin + 300 * SLICE, 0x1002, 0x1234);
    bench.frontiers(bench.read + (FIELD_SLICES - 1) * SLICE, 128, u32::MAX);
    bench.finish(bench.read + FIELD_SLICES * SLICE);
    assert_eq!(bench.ahead.stats().rewinds, 0);
    assert_eq!(held(&mut bench), 5);
    // Writes that keep coming keep it following.
    for _ in 0..3 {
        let origin = bench.handoff(64);
        bench.write(origin + 300 * SLICE, 0x1002, 0x1234);
        bench.frontiers(bench.read + (FIELD_SLICES - 1) * SLICE, 128, u32::MAX);
        bench.finish(bench.read + FIELD_SLICES * SLICE);
        assert!(!bench.field() && !bench.field());
    }
    assert_eq!(bench.ahead.stats().rewinds, 0);
}

#[test]
fn the_owner_follows_for_four_reads_after_an_interval_main_recomputed() {
    let mut bench = Bench::trained();
    bench.handoff(64);
    bench.frontiers(bench.time + 512 * SLICE, 128, u32::MAX);
    assert!(bench.ahead.sound.time > bench.time + 512 * SLICE);
    // Main resolves the read from its own copy; the owner, which is
    // ahead of the records, reports their time as one that follows does.
    bench.send(&[ABANDON]).unwrap();
    let at = bench.read + FIELD_SLICES * SLICE;
    bench
        .main
        .advance_slices(at, &mut Vec::new(), &mut false)
        .unwrap();
    (bench.read, bench.time) = (at, at);
    assert_eq!(held(&mut bench), 5);
    assert_eq!(bench.ahead.stats().rewinds, 0);
}

#[test]
fn a_read_that_costs_most_of_a_run_holds_the_owner_back_longer_each_time() {
    let mut bench = Bench::trained();
    for (miss, fields) in [5, 9, 17, 33, 65, 65].into_iter().enumerate() {
        // Main reads four fifths of the way to the expected read.
        let origin = bench.handoff(64);
        assert!(!bench.ahead.run_ahead(u32::MAX));
        bench.finish(origin + 1300 * SLICE);
        assert_eq!(bench.ahead.stats().rewinds, miss as u64 + 1);
        assert_eq!(held(&mut bench), fields, "miss {miss}");
    }
    // A read early in the run costs little: the owner runs ahead again
    // to the field's ordinary read, as for a second read in some fields.
    let rewinds = bench.ahead.stats().rewinds;
    let read = bench.read + FIELD_SLICES * SLICE;
    let origin = bench.handoff(64);
    assert!(!bench.ahead.run_ahead(u32::MAX));
    bench.finish(origin + 300 * SLICE);
    assert!(bench.interval(read, 128));
    assert!(bench.field());
    assert_eq!(bench.ahead.stats().rewinds, rewinds + 1);
}

#[test]
fn the_owner_runs_no_further_ahead_than_the_longest_period() {
    // A host that settles Sound now and then, as a page that saves a
    // checkpoint, shows no period, however regular.
    let mut bench = Bench::new(guest());
    for _ in 0..8 {
        let at = bench.read + (Cadence::LONGEST + SLICE);
        assert!(!bench.interval(at, 128));
    }
    // The longest period there is: a write late in it costs that much.
    let mut bench = Bench::new(guest());
    for interval in 0..8 {
        let at = bench.read + Cadence::LONGEST;
        assert_eq!(bench.interval(at, 128), interval >= 3);
    }
    let origin = bench.handoff(64);
    assert!(!bench.ahead.run_ahead(u32::MAX));
    assert!(bench.ahead.sound.time - origin < Cadence::LONGEST);
    assert!(bench.ahead.sound.time - origin > Cadence::LONGEST - 80 * SLICE);
    assert_eq!(
        bench.ahead.marks.len() as u64,
        (bench.ahead.sound.time - origin) / SLICE
    );
    assert!(bench.ahead.pcm.len() < 2 * bench.ahead.marks.len());
    bench.write(origin + 4000 * SLICE, 0x1002, 1);
    bench.finish(origin + 4010 * SLICE);
    assert_eq!(bench.ahead.stats().rewinds, 1);
}

#[test]
fn reads_of_a_sound_whose_time_began_again_are_forgotten() {
    let mut bench = Bench::new(guest());
    bench
        .main
        .advance_slices(50_000 * SLICE, &mut Vec::new(), &mut false)
        .unwrap();
    bench.read = bench.main.time;
    for field in 0..6 {
        assert_eq!(bench.field(), field >= 3);
    }
    // A system reset while Main holds Sound: the owner is kept, and the
    // next handoff is of a Sound at an earlier time.
    bench.main = guest();
    bench.read = 0;
    let stats = bench.ahead.stats();
    bench.handoff(64);
    assert!(bench.ahead.cadence.reads.is_empty());
    assert!(!bench.ahead.run_ahead(u32::MAX));
    assert_eq!(bench.ahead.stats(), stats);
    bench.frontiers((FIELD_SLICES - 1) * SLICE, 128, u32::MAX);
    bench.finish(FIELD_SLICES * SLICE);
    for field in 0..5 {
        assert_eq!(bench.field(), field >= 2);
    }
    assert_eq!(bench.ahead.stats().rewinds, 0);
}

#[test]
fn a_fault_met_ahead_is_left_to_the_record_that_reaches_it() {
    let mut probe = faulting();
    let mut sound = 0;
    while probe.advance_fast(SLICE as u32, None).is_ok() {
        sound += 1;
    }
    // The fifth read would come after the fault.
    let period = sound * 2 / 9;
    let mut bench = Bench::new(faulting());
    for read in 1..=4 {
        assert_eq!(bench.interval(read * period * SLICE, 128), read == 4);
    }
    bench.handoff(64);
    assert!(!bench.ahead.run_ahead(u32::MAX));
    assert_eq!(bench.ahead.stats().rewinds, 1);
    assert_eq!(bench.ahead.sound.time, bench.time);
    // The records stop twenty slices short of the fault, so the one that
    // reaches it computes those first.
    bench.frontiers((sound - 20) * SLICE, 128, u32::MAX);
    assert_eq!(bench.ahead.stats().rewinds, 1);
    // Both owners fail at the same record, with the same output released
    // and the same time, and reject what follows alike.
    let mut records = Vec::new();
    put_frontier(&mut records, (sound + 1) * SLICE);
    assert!(bench.send(&records).is_err());
    assert_eq!(bench.ahead.time(), sound * SLICE);
    assert!(!bench.ahead.run_ahead(u32::MAX));
    assert_eq!(bench.ahead.sound.time, sound * SLICE);
    records.clear();
    put_frontier(&mut records, (sound - 10) * SLICE);
    assert!(bench.send(&records).is_err());
    let at = (sound - 10) * SLICE;
    let error = bench.ahead.finish(at).unwrap_err();
    assert_eq!(error, bench.follower.finish(at).unwrap_err());
    // Sound as the fault left it is returned as a follower returns it.
    let packet = bench.ahead.finish(sound * SLICE).unwrap();
    assert!(packet == bench.follower.finish(sound * SLICE).unwrap());
    bench.agree();

    // An owner with little time has not met the fault and still has its
    // plan when the record that reaches it fails: the plan ends there.
    let mut bench = Bench::new(faulting());
    for read in 1..=4 {
        bench.interval(read * period * SLICE, 128);
    }
    bench.handoff(64);
    assert!(bench.ahead.run_ahead(100));
    bench.frontiers((sound - 20) * SLICE, 128, 0);
    assert!(bench.ahead.expected.is_some());
    assert_eq!(bench.ahead.stats().rewinds, 0);
    records.clear();
    put_frontier(&mut records, (sound + 1) * SLICE);
    assert!(bench.send(&records).is_err());
    assert!(!bench.ahead.run_ahead(u32::MAX));
    assert_eq!(bench.ahead.sound.time, sound * SLICE);
    let packet = bench.ahead.finish(sound * SLICE).unwrap();
    assert!(packet == bench.follower.finish(sound * SLICE).unwrap());
    bench.agree();
}

#[test]
fn a_write_that_is_rejected_is_not_held_against_the_owner() {
    let mut bench = Bench::trained();
    let origin = bench.handoff(64);
    assert!(!bench.ahead.run_ahead(u32::MAX));
    let mut records = Vec::new();
    put_write(
        &mut records,
        origin + 1500 * SLICE + 1,
        SOUND_RAM + 0x1002,
        &[1, 2],
    );
    assert!(bench.send(&records).is_err());
    bench.frontiers(bench.read + (FIELD_SLICES - 1) * SLICE, 128, u32::MAX);
    bench.finish(bench.read + FIELD_SLICES * SLICE);
    assert_eq!(bench.ahead.stats().rewinds, 0);
    assert_eq!(
        (bench.ahead.cadence.hold, bench.ahead.cadence.strikes),
        (0, 0)
    );
    assert!(bench.field());
}

#[test]
fn a_read_before_the_handoff_is_rejected_as_before() {
    let mut bench = Bench::trained();
    let origin = bench.handoff(64);
    bench.ahead.run_ahead(u32::MAX);
    for at in [origin - SLICE, origin + 1, 0] {
        let error = bench.ahead.finish(at).unwrap_err();
        assert_eq!(error, bench.follower.finish(at).unwrap_err());
        assert!(error.starts_with("remote sound time"), "{error}");
        bench.agree();
    }
    bench.finish(origin + 5 * SLICE);
}

struct Random(u64);
impl Random {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) % bound
    }
}

#[test]
fn any_course_of_records_and_any_time_to_spare_leave_the_follower_s_sound() {
    for seed in 1..=24u64 {
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut bench = Bench::new(guest());
        let mut period = 0;
        for interval in 0..60 {
            if interval % 12 == 0 {
                period = [40, 200, 700, FIELD_SLICES][random.below(4) as usize];
            }
            let budget = [0, 1, 7, 300, u32::MAX][random.below(5) as usize];
            let origin = bench.handoff(1 + random.below(4));
            // Mostly the steady read; sometimes early, late or a slice off.
            let steady = (bench.read + period * SLICE).max(origin + SLICE);
            let at = match random.below(10) {
                0 => origin + random.below((steady - origin) / SLICE) * SLICE,
                1 => steady + random.below(period) * SLICE,
                2 => steady + SLICE,
                3 => (steady - SLICE).max(origin),
                _ => steady,
            };
            let every = [1, 5, 32, 128][random.below(4) as usize];
            let mut events = Vec::new();
            for _ in 0..random.below(8).saturating_sub(5) {
                events.push(origin + random.below((at - origin) / SLICE + 1) * SLICE);
            }
            events.sort_unstable();
            for event in events {
                bench.frontiers(
                    event
                        .saturating_sub(random.below(3) * SLICE)
                        .max(bench.time),
                    every,
                    budget,
                );
                let mut records = Vec::new();
                match random.below(4) {
                    0 => put_enable(&mut records, event, random.below(4) != 0),
                    1 => put_write(&mut records, event, SCSP, &[0x18, 0x20]),
                    2 => put_write(
                        &mut records,
                        event,
                        SOUND_RAM + 0x102,
                        &[random.below(256) as u8, 0],
                    ),
                    _ => put_write(
                        &mut records,
                        event,
                        SOUND_RAM + 0x1002,
                        &[random.below(256) as u8, 1],
                    ),
                }
                bench.send(&records).unwrap();
                bench.time = event;
            }
            if random.below(12) == 0 {
                // Main resolves the interval itself and goes on with
                // its own copy.
                bench.frontiers(bench.time + random.below(64) * SLICE, every, budget);
                bench.send(&[ABANDON]).unwrap();
                let time = bench.time;
                bench
                    .main
                    .advance_slices(time, &mut Vec::new(), &mut false)
                    .unwrap();
                continue;
            }
            bench.frontiers(
                at.saturating_sub(random.below(200) * SLICE).max(bench.time),
                every,
                budget,
            );
            bench.finish(at);
        }
        assert!(bench.audible, "seed {seed}");
    }
}

/// A guest that reads once a field: a field is not a whole number of
/// slices, so its reads are 1,754 or 1,755 slices apart.
const FIELD: [u64; 2] = [449_024, 449_280];

fn steady(cadence: &mut Cadence, at: u64) {
    let expected = cadence.next(at.saturating_sub(FIELD[0] / 2));
    cadence.read(at, expected, Course::Steady);
}

#[test]
fn a_read_is_expected_one_period_after_each_read_of_the_last_period() {
    let mut cadence = Cadence::default();
    let mut at = 1_000_448;
    for field in 0..2 {
        steady(&mut cadence, at);
        assert_eq!(cadence.next(at), None, "two reads show no period");
        at += FIELD[field % 2];
    }
    for field in 2..40 {
        steady(&mut cadence, at);
        let next = cadence.next(at + 16_384).unwrap();
        at += FIELD[field % 2];
        assert!(next.abs_diff(at) <= SLICE, "{next} {at}");
        // The owner stops before the earlier of the two.
        assert!(cadence.margin() <= 5 * SLICE);
    }
    // A second read in one field is expected again a field later, once.
    let second = at - FIELD[1] + 90_112;
    cadence.read(second, cadence.next(second - 1024), Course::Steady);
    assert!(cadence.next(second + 16_384).unwrap().abs_diff(at) <= SLICE);
    steady(&mut cadence, at);
    let echo = cadence.next(at + 16_384).unwrap();
    assert!(echo.abs_diff(second + FIELD[0]) <= SLICE, "{echo}");
    let next = cadence.next(echo + cadence.margin()).unwrap();
    assert!(next.abs_diff(at + FIELD[0]) <= SLICE, "{next}");
    steady(&mut cadence, at + FIELD[0]);
    let next = cadence.next(at + FIELD[0] + 16_384).unwrap();
    assert!(next.abs_diff(at + 2 * FIELD[0]) <= SLICE, "{next}");
}

#[test]
fn two_reads_a_field_are_both_expected() {
    let mut cadence = Cadence::default();
    let mut at = 5_120;
    for _ in 0..4 {
        cadence.read(at, None, Course::Steady);
        cadence.read(at + 150_016, None, Course::Steady);
        at += FIELD[0];
    }
    assert_eq!(cadence.next(at - 100_096), Some(at));
    assert_eq!(cadence.next(at + 16_384), Some(at + 150_016));
}

#[test]
fn the_margin_follows_the_reads_and_the_owner_follows_when_they_wander() {
    let mut cadence = Cadence::default();
    let mut at = 0;
    for _ in 0..4 {
        at += FIELD[0];
        cadence.read(at, None, Course::Steady);
    }
    assert_eq!(cadence.margin(), 3 * SLICE);
    // Reads 3,000 clocks from the expected time: stop twice that before.
    cadence.read(at + FIELD[0] - 3_000, Some(at + FIELD[0]), Course::Steady);
    assert_eq!(cadence.spread, 3_000);
    assert_eq!(cadence.margin(), 6_912);
    // A read far from the expected one is another read of the field.
    cadence.read(
        at + FIELD[0] + 120_064,
        Some(at + 2 * FIELD[0]),
        Course::Steady,
    );
    assert_eq!(cadence.spread, 2_625);
    // Beyond a quarter of the period the owner only follows, until
    // later reads let the spread decay.
    at += FIELD[0] + 120_064;
    cadence.spread = FIELD[0] / 8;
    assert_eq!(cadence.next(at), None);
    at += FIELD[0] - 120_064;
    cadence.read(at, None, Course::Steady);
    assert!(cadence.next(at).is_some());
}

#[test]
fn a_write_holds_the_owner_back_for_four_reads_and_misses_for_longer() {
    let mut cadence = Cadence::default();
    let mut at = 0;
    for _ in 0..4 {
        at += FIELD[0];
        cadence.read(at, None, Course::Steady);
    }
    assert_eq!(cadence.next(at), Some(at + FIELD[0]));
    at += FIELD[0];
    cadence.read(at, None, Course::Written);
    for _ in 0..Cadence::HOLD {
        assert_eq!(cadence.next(at), None);
        at += FIELD[0];
        cadence.read(at, None, Course::Steady);
    }
    assert_eq!(cadence.next(at), Some(at + FIELD[0]));
    // Each miss doubles the hold, to sixty-four reads; a write then
    // leaves what is left of it.
    for hold in [4, 8, 16, 32, 64, 64] {
        cadence.read(at, None, Course::Missed);
        assert_eq!(cadence.hold, hold);
        cadence.read(at + FIELD[0], None, Course::Written);
        assert_eq!(cadence.hold, hold);
        at += 2 * FIELD[0];
    }
    // Thirty-two intervals that ran ahead undisturbed take one back, and
    // a miss among them begins the count again.
    cadence.hold = 0;
    for _ in 0..Cadence::CALM - 1 {
        at += FIELD[0];
        cadence.read(at, Some(at), Course::Steady);
    }
    at += FIELD[0];
    cadence.read(at, None, Course::Missed);
    assert_eq!((cadence.strikes, cadence.hold), (4, 64));
    cadence.hold = 0;
    for _ in 0..Cadence::CALM {
        assert_eq!(cadence.strikes, 4);
        at += FIELD[0];
        cadence.read(at, None, Course::Steady);
        at += FIELD[0];
        cadence.read(at, Some(at), Course::Steady);
    }
    assert_eq!(cadence.strikes, 3);
    cadence.read(at + FIELD[0], None, Course::Missed);
    assert_eq!(cadence.hold, 32);
}

#[test]
fn a_spacing_above_the_longest_period_is_no_period() {
    for (spacing, period) in [
        (Cadence::LONGEST, Cadence::LONGEST),
        (Cadence::LONGEST + SLICE, 0),
    ] {
        let mut cadence = Cadence::default();
        for read in 1..=6 {
            cadence.read(read * spacing, None, Course::Steady);
        }
        assert_eq!(cadence.period, period);
        assert_eq!(cadence.next(6 * spacing).is_some(), period != 0);
    }
}

/// `guest` with a 68000 that enables Main's interrupt on its own request
/// and raises that request for about 190 slices in every 3,240.
fn requesting() -> Sound {
    let mut sound = guest();
    let program = [
        (0x400, 0x33FC),
        (0x402, 0x0020),
        (0x404, 0x0010),
        (0x406, 0x042A), // MOVE.W #$20,($10042A).L: MCIEB
        (0x408, 0x303C),
        (0x40A, 0x7FFF), // MOVE.W #$7FFF,D0
        (0x40C, 0x51C8),
        (0x40E, 0xFFFE), // DBRA D0,$40C
        (0x410, 0x33FC),
        (0x412, 0x0020),
        (0x414, 0x0010),
        (0x416, 0x042C), // MOVE.W #$20,($10042C).L: MCIPD
        (0x418, 0x303C),
        (0x41A, 0x0800), // MOVE.W #$800,D0
        (0x41C, 0x51C8),
        (0x41E, 0xFFFE), // DBRA D0,$41C
        (0x420, 0x33FC),
        (0x422, 0x0020),
        (0x424, 0x0010),
        (0x426, 0x042E), // MOVE.W #$20,($10042E).L: MCIRE
        (0x428, 0x60DE), // BRA.S $408
    ];
    load(&mut sound, SOUND_RAM, &program);
    sound.set_enabled(false).unwrap();
    sound.set_enabled(true).unwrap();
    sound
}

/// Whether a slice from Main's Sound to `at` ends with the request raised.
fn requests(main: &Sound, at: u64) -> bool {
    let (mut sound, mut request) = (main.duplicate(), false);
    sound
        .advance_slices(at, &mut Vec::new(), &mut request)
        .unwrap();
    request
}

#[test]
fn a_return_reports_the_request_of_its_interval_and_of_no_slice_ahead() {
    let mut bench = Bench::new(requesting());
    let (mut raised, mut ahead, mut dropped) = (0, 0, 0);
    for field in 0..48 {
        // Every fourth read comes early: the owner returns to the handoff
        // from slices that had run ahead, some with the request raised.
        let origin = bench.handoff(64);
        let at = if field % 4 == 3 {
            origin + (field % 7 + 1) * 97 * SLICE
        } else {
            bench.read + FIELD_SLICES * SLICE
        };
        let ran = bench.ahead.stats().ahead;
        bench.ahead.run_ahead(u32::MAX);
        let beyond = bench.ahead.sound.time > at;
        let expected = requests(&bench.main, at);
        dropped += u32::from(beyond && bench.ahead.request && !expected);
        bench.frontiers(at - SLICE, 128, u32::MAX);
        bench.finish(at);
        assert_eq!(bench.requested, expected, "field {field}");
        raised += u32::from(expected);
        ahead += u32::from(bench.ahead.stats().ahead != ran);
    }
    assert!((8..=40).contains(&raised), "{raised}");
    assert!(ahead > 20 && dropped > 0, "{ahead} {dropped}");
}

#[test]
fn a_slice_captures_the_external_samples_main_counts_for_it() {
    // Main counts from Sound's time alone. Its writes to sound RAM and
    // the SCSP, which take Sound's memory interface and can leave the
    // slice to the exact path, do not move a capture to another slice.
    let mut sound = guest();
    let (mut total, mut slices) = (0, [0u32; 3]);
    for slice in 0..20_000u32 {
        let time = sound.time;
        if slice % 7 == 3 {
            let address = if slice % 2 == 0 {
                SOUND_RAM + 0x7000 + (slice & 0xFE)
            } else {
                SCSP + 0x600 + (slice & 0x3E)
            };
            sound
                .main_write(address, &slice.to_be_bytes()[2..])
                .unwrap();
        }
        sound.cd_feed.extend([[1, 2]; 4]);
        sound.advance_fast(SLICE as u32, None).unwrap();
        let captured = 4 - sound.cd_feed.len() as u64;
        sound.cd_feed.clear();
        assert_eq!(captures(time, sound.time), captured, "slice {slice}");
        assert_eq!(sound.scsp_tick(), sound.time * DSP_HZ / REFERENCE_HZ);
        slices[captured as usize] += 1;
        total += captured;
    }
    // 44,100 samples a second, of 26,874,100 / 256 slices.
    assert!((8401..=8402).contains(&total), "{total}");
    assert!(
        slices[0] > 11_000 && slices[1] > 8000 && slices[2] == 0,
        "{slices:?}"
    );
}

#[test]
fn cd_audio_is_replayed_into_the_slice_it_was_taken_for() {
    let mut bench = Bench::trained();
    let origin = bench.handoff(64);
    // The owner ran ahead on silence: the first sample returns it to the
    // handoff, as a write does, and it follows the records from there.
    assert!(!bench.ahead.run_ahead(u32::MAX));
    let (mut records, mut sent) = (Vec::new(), 0);
    let mut time = origin + 100 * SLICE;
    for slice in 0..600i16 {
        for _ in 0..captures(time, time + SLICE) {
            put_cd_audio(&mut records, time, [slice * 50, -slice * 50]);
            sent += 1;
        }
        time += SLICE;
    }
    bench.send(&records).unwrap();
    assert_eq!(bench.ahead.stats().rewinds, 1);
    assert!(sent > 240, "{sent}");
    bench.time = time - SLICE;
    bench.finish(time + 10 * SLICE);
    // The last sample is the SCSP's external input when Sound returns.
    assert_eq!(bench.main.scsp.external, [0; 2]);
    let mut time = bench.handoff(64);
    let mut records = Vec::new();
    while captures(time, time + SLICE) == 0 {
        time += SLICE;
    }
    put_cd_audio(&mut records, time, [1234, -4321]);
    bench.send(&records).unwrap();
    bench.time = time;
    bench.finish(time + SLICE);
    assert_eq!(bench.main.scsp.external, [1234, -4321]);
    // A sample for a slice that captures none is not Main's.
    let mut time = bench.handoff(64);
    while captures(time, time + SLICE) != 0 {
        time += SLICE;
    }
    let mut records = Vec::new();
    put_cd_audio(&mut records, time, [1, 1]);
    put_frontier(&mut records, time + 2 * SLICE);
    let error = bench.ahead.receive(&records).unwrap_err();
    assert_eq!(error, bench.follower.receive(&records).unwrap_err());
    assert_eq!(error, "remote sound CD audio is not of its slice");
}
