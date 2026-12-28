//! Relaxed playback's remote Sound owner.
//!
//! Relaxed playback advances Sound by whole board slices, and the main bus
//! only writes to it (RAM, SCSP registers, SMPC sound enable) between those
//! advances. A separate owner can therefore follow Main from a canonical
//! handoff with the same slice advances and the same ordered writes, while
//! Main runs ahead. Main takes the state back before anything reads it.
//! Every record carries the Sound time at which Main applied it.
//!
//! Sound's interrupt request to Main is a level that Main samples after
//! each slice. While a source of it is enabled, Main hands Sound off only
//! while its SCU can do no more with that level than latch it, so whoever
//! computes the interval reports whether any of its slices ended with the
//! request raised, and Main signals it when it takes Sound back.
//!
//! The SCSP captures one external sample from the CD block at the start of
//! each sample period, which moves the CD block's play position. Main keeps
//! the CD block: it takes the samples of each slice itself, counted from
//! Sound's time alone, and records those of a playing track for the slice.
use super::*;
use delta::Delta;
use std::collections::VecDeque;
use wire::Wire;

/// Main's relaxed scheduler advances Sound by exactly this many reference
/// clocks per board slice; the owner repeats the same advances.
pub(crate) const SLICE: u64 = 256;

pub(crate) const HANDOFF: u8 = 1;
pub(crate) const WRITE: u8 = 2;
pub(crate) const ENABLE: u8 = 3;
pub(crate) const FRONTIER: u8 = 4;
pub(crate) const ABANDON: u8 = 5;
pub(crate) const CD_AUDIO: u8 = 6;

/// The external samples Sound captures while a relaxed slice takes it
/// from `time` to `target`: one at each SCSP tick that begins a sample
/// period. Every advance leaves Sound's tick at the one its time gives,
/// and an interval that changes Sound's enable carries no CD audio.
pub(crate) fn captures(time: u64, target: u64) -> u64 {
    let tick = |time: u64| (time * DSP_HZ / REFERENCE_HZ).div_ceil(128);
    tick(target) - tick(time)
}

fn u64_at(bytes: &[u8], at: &mut usize) -> Result<u64, String> {
    let word = bytes
        .get(*at..*at + 8)
        .ok_or("truncated remote sound record")?;
    *at += 8;
    Ok(u64::from_le_bytes(word.try_into().unwrap()))
}
fn u32_at(bytes: &[u8], at: &mut usize) -> Result<u32, String> {
    let word = bytes
        .get(*at..*at + 4)
        .ok_or("truncated remote sound record")?;
    *at += 4;
    Ok(u32::from_le_bytes(word.try_into().unwrap()))
}
fn byte_at(bytes: &[u8], at: &mut usize) -> Result<u8, String> {
    let byte = *bytes.get(*at).ok_or("truncated remote sound record")?;
    *at += 1;
    Ok(byte)
}

pub(crate) fn put_write(out: &mut Vec<u8>, time: u64, address: u32, bytes: &[u8]) {
    out.push(WRITE);
    out.extend_from_slice(&time.to_le_bytes());
    out.extend_from_slice(&address.to_le_bytes());
    out.push(bytes.len() as u8);
    out.extend_from_slice(bytes);
}
pub(crate) fn put_enable(out: &mut Vec<u8>, time: u64, enabled: bool) {
    out.push(ENABLE);
    out.extend_from_slice(&time.to_le_bytes());
    out.push(u8::from(enabled));
}
pub(crate) fn put_frontier(out: &mut Vec<u8>, time: u64) {
    out.push(FRONTIER);
    out.extend_from_slice(&time.to_le_bytes());
}
/// An external sample Main took from the CD block for the slice at `time`.
pub(crate) fn put_cd_audio(out: &mut Vec<u8>, time: u64, sample: [i16; 2]) {
    out.push(CD_AUDIO);
    out.extend_from_slice(&time.to_le_bytes());
    out.extend_from_slice(&sample[0].to_le_bytes());
    out.extend_from_slice(&sample[1].to_le_bytes());
}
pub(crate) fn put_handoff(out: &mut Vec<u8>, delta: &[u8]) {
    out.push(HANDOFF);
    out.extend_from_slice(&(delta.len() as u32).to_le_bytes());
    out.extend_from_slice(delta);
}

/// One input in Main's order, after the owner reached its time.
pub(crate) enum Record<'a> {
    Handoff(&'a [u8]),
    Write {
        time: u64,
        address: u32,
        bytes: &'a [u8],
    },
    Enable {
        time: u64,
        enabled: bool,
    },
    Frontier(u64),
    Abandon,
    CdAudio {
        time: u64,
        sample: [i16; 2],
    },
}
pub(crate) fn records(bytes: &[u8]) -> impl Iterator<Item = Result<Record<'_>, String>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        if at >= bytes.len() {
            return None;
        }
        let tag = bytes[at];
        at += 1;
        Some((|| {
            Ok(match tag {
                HANDOFF => {
                    let length = u32_at(bytes, &mut at)? as usize;
                    let delta = bytes
                        .get(at..at + length)
                        .ok_or("truncated remote sound handoff")?;
                    at += length;
                    Record::Handoff(delta)
                }
                WRITE => {
                    let time = u64_at(bytes, &mut at)?;
                    let address = u32_at(bytes, &mut at)?;
                    let length = byte_at(bytes, &mut at)? as usize;
                    if !matches!(length, 1 | 2 | 4) {
                        return Err("remote sound write width".into());
                    }
                    let data = bytes
                        .get(at..at + length)
                        .ok_or("truncated remote sound write")?;
                    at += length;
                    Record::Write {
                        time,
                        address,
                        bytes: data,
                    }
                }
                ENABLE => Record::Enable {
                    time: u64_at(bytes, &mut at)?,
                    enabled: byte_at(bytes, &mut at)? != 0,
                },
                FRONTIER => Record::Frontier(u64_at(bytes, &mut at)?),
                CD_AUDIO => {
                    let time = u64_at(bytes, &mut at)?;
                    let word = u32_at(bytes, &mut at)?;
                    Record::CdAudio {
                        time,
                        sample: [word as i16, (word >> 16) as i16],
                    }
                }
                ABANDON => Record::Abandon,
                _ => return Err("unknown remote sound record".into()),
            })
        })())
    })
}

impl Sound {
    /// Follow Main's relaxed slices from `self.time` to `to`, moving each
    /// slice's output to `pcm` so a long interval keeps all of it. `request`
    /// becomes true when a slice ends with Main's interrupt requested, which
    /// is where local Sound signals the SCU.
    pub(crate) fn advance_slices(
        &mut self,
        to: u64,
        pcm: &mut Vec<i16>,
        request: &mut bool,
    ) -> Result<(), String> {
        if to < self.time || !(to - self.time).is_multiple_of(SLICE) {
            return Err(format!(
                "remote sound time {} is not a slice after {}",
                to, self.time
            ));
        }
        while self.time < to {
            self.advance_fast(SLICE as u32, None)
                .map_err(|error| error.to_string())?;
            *request |= self.scsp.main_interrupt();
            pcm.extend(self.scsp.output.drain(..));
            if !self.cd_feed.is_empty() {
                self.cd_feed.clear();
                return Err("remote sound CD audio is not of its slice".into());
            }
        }
        Ok(())
    }

    /// Apply one record to a Sound that Main handed off, as Main would have.
    pub(crate) fn replay(
        &mut self,
        record: &Record,
        pcm: &mut Vec<i16>,
        request: &mut bool,
    ) -> Result<(), String> {
        match *record {
            Record::Write {
                time,
                address,
                bytes,
            } => {
                self.advance_slices(time, pcm, request)?;
                self.main_write(address, bytes)
                    .map_err(|error| error.to_string())
            }
            Record::Enable { time, enabled } => {
                self.advance_slices(time, pcm, request)?;
                self.set_enabled(enabled).map_err(|error| error.to_string())
            }
            Record::Frontier(time) => self.advance_slices(time, pcm, request),
            Record::CdAudio { time, sample } => {
                self.advance_slices(time, pcm, request)?;
                self.cd_feed.push_back(sample);
                Ok(())
            }
            Record::Handoff(_) | Record::Abandon => Err("unexpected remote sound record".into()),
        }
    }

    /// An independent copy, including RAM and pending output.
    pub(crate) fn duplicate(&self) -> Sound {
        let mut bytes = Vec::new();
        self.put(&mut bytes);
        let mut input = wire::Input::new(&bytes);
        #[cfg_attr(not(any(test, feature = "kernel-experiment")), allow(unused_mut))]
        let mut copy = Sound::get(&mut input).expect("a Sound round-trips its own state");
        #[cfg(any(test, feature = "kernel-experiment"))]
        {
            copy.domain_trace = self.domain_trace.clone();
        }
        copy
    }
}

/// Where Main will read Sound next, from the times of its latest reads.
///
/// A guest that polls its sound driver reads once a field, and some read
/// a second time in some fields. A read is therefore expected one period
/// after each read of the last period, where the period is the shortest
/// spacing at which three of the latest reads lie.
#[derive(Default)]
struct Cadence {
    /// Times of the latest reads, oldest first.
    reads: VecDeque<u64>,
    period: u64,
    /// The largest recent distance of a read from its expected time.
    spread: u64,
    /// Reads to follow to without running ahead.
    hold: u8,
    /// Doublings of the next hold: the misses that a run of undisturbed
    /// intervals has not yet paid off.
    strikes: u8,
    calm: u8,
}
/// How the interval that a read ends went.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Course {
    /// No write or enable, and no costly return to the handoff.
    Steady,
    /// A write or an enable: the guest is talking to its driver.
    Written,
    /// A record came before the owner's time and cost most of the run.
    Missed,
}
impl Cadence {
    const READS: usize = 6;
    const HOLD: u8 = 4;
    /// A hold is at most `HOLD << STRIKES` reads, and `CALM` undisturbed
    /// intervals that ran ahead take one doubling back.
    const STRIKES: u8 = 4;
    const CALM: u8 = 32;
    /// A field is not a whole number of slices: equal periods differ by one.
    const JITTER: u64 = 2 * SLICE;
    /// No longer spacing is a period, which bounds what one record before
    /// the owner's time can cost and what the owner holds: two PAL fields,
    /// of about 2,105 slices each, and a little more.
    const LONGEST: u64 = 4608 * SLICE;

    /// Two spacings of one period.
    fn same(a: u64, b: u64) -> bool {
        a.abs_diff(b) <= Self::JITTER.max(a / 64)
    }
    /// Sound was handed over at `origin`. Reads after it are of another
    /// machine state, whose Sound time began again: with them gone, a read
    /// is expected within a period of the handoff.
    fn handoff(&mut self, origin: u64) {
        if self.reads.back().is_some_and(|&last| last > origin) {
            self.reads.clear();
            self.period = 0;
        }
    }
    /// A read arrived at `at`, expected at `expected`.
    fn read(&mut self, at: u64, expected: Option<u64>, course: Course) {
        // A read far from the expected one is another read of the field.
        self.spread -= self.spread.div_ceil(8);
        if let Some(expected) = expected
            && at.abs_diff(expected) <= self.period / 8
        {
            self.spread = self.spread.max(at.abs_diff(expected));
        }
        if self.reads.back().is_some_and(|&last| at <= last) {
            self.reads.clear();
        }
        if self.reads.len() == Self::READS {
            self.reads.pop_front();
        }
        self.reads.push_back(at);
        let reads = self.reads.make_contiguous();
        self.period = 0;
        for (n, &last) in reads.iter().enumerate() {
            for (m, &middle) in reads[..n].iter().enumerate() {
                let spacing = last - middle;
                if (Self::JITTER * 4..=Self::LONGEST).contains(&spacing)
                    && (self.period == 0 || spacing < self.period)
                    && reads[..m]
                        .iter()
                        .any(|&first| Self::same(spacing, middle - first))
                {
                    self.period = spacing;
                }
            }
        }
        match course {
            Course::Steady if self.hold != 0 => self.hold -= 1,
            Course::Steady => {
                // Only an interval that ran ahead shows that it may.
                self.calm += u8::from(expected.is_some());
                if self.calm == Self::CALM {
                    self.calm = 0;
                    self.strikes = self.strikes.saturating_sub(1);
                }
            }
            Course::Written => self.disturbed(),
            Course::Missed => {
                self.hold = Self::HOLD << self.strikes;
                self.strikes = (self.strikes + 1).min(Self::STRIKES);
                self.calm = 0;
            }
        }
    }
    /// An interval that running ahead would not have helped.
    fn disturbed(&mut self) {
        self.hold = self.hold.max(Self::HOLD);
    }
    /// Stop this far before an expected read: a read before the owner's
    /// time costs the interval up to it again.
    fn margin(&self) -> u64 {
        (Self::JITTER + SLICE + 2 * self.spread).next_multiple_of(SLICE)
    }
    /// The first read expected later than the margin after `after`.
    fn next(&self, after: u64) -> Option<u64> {
        if self.hold != 0 || self.period == 0 || self.margin() > self.period / 4 {
            return None;
        }
        self.reads
            .iter()
            .map(|read| read + self.period)
            .filter(|&read| read > after + self.margin())
            .min()
    }
}

/// Worker side: idle until a handoff, then follows Main's records.
///
/// An owner that only follows is one batch of records behind when Main
/// reads Sound, and Main waits for it. Between records the owner therefore
/// runs ahead by the same slices, up to the next expected read: Main's
/// frontiers then confirm slices that are already computed, and their
/// output is released as each is confirmed. Sound from the handoff is
/// kept. A write, or a read, before the owner's time returns to it, and
/// the owner computes that part again as the records give it.
#[derive(Default)]
pub struct RemoteOwner {
    sound: Sound,
    delta: Delta,
    active: bool,
    /// Handoffs received; Main tags each interval with the same count.
    interval: u64,
    /// Output since the handoff that the host has not taken.
    pcm: Vec<i16>,
    /// Samples since the handoff that the host took, and that Main's
    /// records confirm.
    taken: usize,
    ready: usize,
    /// Times of the handoff and of the last record.
    origin: u64,
    confirmed: u64,
    /// No write or enable arrived since the handoff.
    quiet: bool,
    /// A record came before the owner's time and cost most of its run.
    missed: bool,
    cadence: Cadence,
    /// The read this interval runs ahead to, and the time to stop at.
    expected: Option<u64>,
    limit: u64,
    /// Sound at the handoff without its RAM, which the delta mirrors;
    /// empty when this interval does not run ahead.
    base: Vec<u8>,
    /// Samples since the handoff at each slice boundary after `confirmed`.
    marks: VecDeque<usize>,
    /// A slice since the handoff ended with Main's interrupt requested.
    /// Slices ahead of the records count until a return to the handoff
    /// drops them, and a return of Sound first reaches its own time.
    request: bool,
    stats: RemoteOwnerStats,
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteOwnerStats {
    /// Slices computed ahead of Main's records, and those of them that the
    /// records confirmed.
    pub ahead: u64,
    pub confirmed: u64,
    /// Returns to the handoff for a record before the owner's time.
    pub rewinds: u64,
}
impl RemoteOwner {
    /// Apply a batch of Main's records in order.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<(), String> {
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
                    self.interval += 1;
                    self.begin();
                }
                Record::Abandon => {
                    // Main recomputed this interval itself.
                    self.delta.revert(&mut self.sound);
                    self.active = false;
                    self.pcm.clear();
                    self.marks.clear();
                    (self.taken, self.ready) = (0, 0);
                    self.cadence.disturbed();
                }
                record => {
                    if !self.active {
                        return Err("remote sound record without ownership".into());
                    }
                    match record {
                        Record::Frontier(time) => self.reach(time, true)?,
                        Record::Write { time, .. }
                        | Record::Enable { time, .. }
                        | Record::CdAudio { time, .. } => {
                            let costly = self.costly(time);
                            self.reach(time, false)?;
                            self.missed |= costly;
                            self.quiet = false;
                            self.sound
                                .replay(&record, &mut self.pcm, &mut self.request)?;
                        }
                        Record::Handoff(_) | Record::Abandon => unreachable!(),
                    }
                }
            }
        }
        Ok(())
    }
    /// A handoff arrived: keep its Sound if this interval may run ahead.
    fn begin(&mut self) {
        self.pcm.clear();
        self.marks.clear();
        (self.taken, self.ready) = (0, 0);
        self.origin = self.sound.time;
        self.confirmed = self.origin;
        (self.quiet, self.missed) = (true, false);
        self.request = false;
        self.base.clear();
        self.cadence.handoff(self.origin);
        self.plan();
        if self.expected.is_some() {
            let ram = std::mem::take(&mut self.sound.ram);
            self.sound.put(&mut self.base);
            self.sound.ram = ram;
        }
    }
    /// Run ahead to the next read expected after the last record.
    fn plan(&mut self) {
        // No read precedes the handoff, so this is within a period of it.
        self.expected = self.cadence.next(self.confirmed);
        self.limit = self.expected.map_or(self.confirmed, |read| {
            let ahead = read - self.cadence.margin() - self.origin;
            self.origin + ahead - ahead % SLICE
        });
    }
    /// A record at `time` returns to the handoff and repeats most of the
    /// planned run: all but one that comes early in it.
    fn costly(&self, time: u64) -> bool {
        time < self.sound.time && 2 * time.saturating_sub(self.origin) >= self.limit - self.origin
    }
    /// Bring Sound to a record's time, which no earlier record precedes.
    /// Only a frontier may leave Sound ahead of it.
    fn reach(&mut self, time: u64, frontier: bool) -> Result<(), String> {
        if time < self.confirmed || !(time - self.confirmed).is_multiple_of(SLICE) {
            return Err(format!(
                "remote sound time {} is not a slice after {}",
                time, self.confirmed
            ));
        }
        if time < self.sound.time && !frontier {
            return self.rewind(time);
        }
        if time <= self.sound.time {
            let slices = ((time - self.confirmed) / SLICE) as usize;
            if slices != 0 {
                self.ready = self.marks[slices - 1];
                self.marks.drain(..slices);
                self.stats.confirmed += slices as u64;
            }
        } else {
            self.stats.confirmed += self.marks.len() as u64;
            self.marks.clear();
            let advanced = self
                .sound
                .advance_slices(time, &mut self.pcm, &mut self.request);
            self.ready = self.taken + self.pcm.len();
            if advanced.is_err() {
                // As an owner that only follows leaves a fault.
                (self.expected, self.limit) = (None, self.sound.time);
                self.confirmed = self.sound.time;
                return advanced;
            }
        }
        self.confirmed = time;
        if !frontier {
            (self.expected, self.limit) = (None, time);
        } else if self
            .expected
            .is_some_and(|read| time > read + self.cadence.margin())
        {
            // Main passed the expected time without a read.
            self.plan();
        }
        Ok(())
    }
    /// Return to the handoff and follow Main's records to `time` instead.
    /// An interval runs ahead only before its first write, so no record is
    /// applied again; the host keeps the output it took, which this repeats.
    fn rewind(&mut self, time: u64) -> Result<(), String> {
        self.delta.revert(&mut self.sound);
        let mut restored = Sound::get(&mut wire::Input::new(&self.base))
            .expect("a Sound round-trips its own state");
        restored.ram = std::mem::take(&mut self.sound.ram);
        #[cfg(any(test, feature = "kernel-experiment"))]
        {
            restored.domain_trace = self.sound.domain_trace.clone();
        }
        self.sound = restored;
        self.marks.clear();
        (self.expected, self.limit) = (None, time);
        self.stats.rewinds += 1;
        let mut pcm = Vec::new();
        self.request = false;
        let advanced = self.sound.advance_slices(time, &mut pcm, &mut self.request);
        pcm.drain(..self.taken.min(pcm.len()));
        self.pcm = pcm;
        self.ready = self.taken + self.pcm.len();
        self.confirmed = if advanced.is_ok() {
            time
        } else {
            self.sound.time
        };
        self.limit = self.confirmed;
        advanced
    }
    /// Compute up to `slices` slices ahead of Main's records. True while
    /// the expected read is further ahead: the host calls again when idle.
    pub fn run_ahead(&mut self, slices: u32) -> bool {
        if !self.active || self.expected.is_none() {
            return false;
        }
        for _ in 0..slices {
            if self.sound.time >= self.limit {
                break;
            }
            if self.sound.advance_fast(SLICE as u32, None).is_err() {
                // The fault belongs to the record that reaches its slice.
                self.rewind(self.confirmed)
                    .expect("the confirmed slices ran before");
                return false;
            }
            self.request |= self.sound.scsp.main_interrupt();
            self.pcm.extend(self.sound.scsp.output.drain(..));
            self.marks.push_back(self.taken + self.pcm.len());
            self.stats.ahead += 1;
        }
        self.sound.time < self.limit
    }
    /// Confirmed output produced since the last call, in Main's order.
    pub fn take_pcm(&mut self) -> Vec<i16> {
        let pcm = self.pcm.drain(..self.ready - self.taken).collect();
        self.taken = self.ready;
        pcm
    }
    pub fn interval(&self) -> u64 {
        self.interval
    }
    pub fn active(&self) -> bool {
        self.active
    }
    /// The time Main's records reach.
    pub fn time(&self) -> u64 {
        self.confirmed
    }
    pub fn stats(&self) -> RemoteOwnerStats {
        self.stats
    }
    /// Return canonical Sound at `at`, followed by one byte: whether a
    /// slice of the interval ended with Main's interrupt requested. Its
    /// output is left for `take_pcm`.
    pub fn finish(&mut self, at: u64) -> Result<Vec<u8>, String> {
        if !self.active {
            return Err("remote sound finish without ownership".into());
        }
        let expected = self.expected;
        let missed = self.missed || self.costly(at);
        self.reach(at, false)?;
        let mut packet = self.delta.export(&mut self.sound).map_err(str::to_owned)?;
        // `reach` left Sound at `at`: no slice ahead of it remains.
        packet.push(u8::from(self.request));
        self.active = false;
        let course = match (missed, self.quiet) {
            (true, _) => Course::Missed,
            (false, false) => Course::Written,
            (false, true) => Course::Steady,
        };
        self.cadence.read(at, expected, course);
        Ok(packet)
    }
}

#[cfg(test)]
#[path = "remote_tests.rs"]
mod tests;
