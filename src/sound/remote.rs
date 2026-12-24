//! Relaxed playback's remote Sound owner.
//!
//! Relaxed playback advances Sound by whole board slices, and the main bus
//! only writes to it (RAM, SCSP registers, SMPC sound enable) between those
//! advances. A separate owner can therefore follow Main from a canonical
//! handoff with the same slice advances and the same ordered writes, while
//! Main runs ahead. Main takes the state back before anything reads it.
//! Every record carries the Sound time at which Main applied it.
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
                ABANDON => Record::Abandon,
                _ => return Err("unknown remote sound record".into()),
            })
        })())
    })
}

impl Sound {
    /// Follow Main's relaxed slices from `self.time` to `to`, moving each
    /// slice's output to `pcm` so a long interval keeps all of it.
    pub(crate) fn advance_slices(&mut self, to: u64, pcm: &mut Vec<i16>) -> Result<(), String> {
        if to < self.time || !(to - self.time).is_multiple_of(SLICE) {
            return Err(format!(
                "remote sound time {} is not a slice after {}",
                to, self.time
            ));
        }
        while self.time < to {
            self.advance_fast(SLICE as u32, None)
                .map_err(|error| error.to_string())?;
            pcm.extend(self.scsp.output.drain(..));
        }
        Ok(())
    }

    /// Apply one record to a Sound that Main handed off, as Main would have.
    pub(crate) fn replay(&mut self, record: &Record, pcm: &mut Vec<i16>) -> Result<(), String> {
        match *record {
            Record::Write {
                time,
                address,
                bytes,
            } => {
                self.advance_slices(time, pcm)?;
                self.main_write(address, bytes)
                    .map_err(|error| error.to_string())
            }
            Record::Enable { time, enabled } => {
                self.advance_slices(time, pcm)?;
                self.set_enabled(enabled).map_err(|error| error.to_string())
            }
            Record::Frontier(time) => self.advance_slices(time, pcm),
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
struct Forecast {
    /// Times of the latest reads, oldest first.
    reads: VecDeque<u64>,
    period: u64,
    /// The largest recent distance of a read from its expected time.
    spread: u64,
    /// Intervals to follow without running ahead: after one with writes,
    /// or one whose read came long before the time the owner had reached.
    hold: u8,
}
impl Forecast {
    const READS: usize = 6;
    const HOLD: u8 = 4;
    /// A field is not a whole number of slices: equal periods differ by one.
    const JITTER: u64 = 2 * SLICE;

    /// Two spacings of one period.
    fn same(a: u64, b: u64) -> bool {
        a.abs_diff(b) <= Self::JITTER.max(a / 64)
    }
    /// A read arrived at `at`, expected at `expected`. `steady`: no write
    /// preceded it since the handoff, and the owner had not run far past it.
    fn read(&mut self, at: u64, expected: Option<u64>, steady: bool) {
        // A read far from the expected one is another read of the field.
        self.spread -= self.spread.div_ceil(8);
        if let Some(expected) = expected
            && at.abs_diff(expected) <= self.period / 8
        {
            self.spread = self.spread.max(at.abs_diff(expected));
        }
        if self.reads.back().is_some_and(|&last| at <= last) {
            // Sound's time went back: another machine state.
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
                let spacing = last.saturating_sub(middle);
                if spacing >= Self::JITTER * 4
                    && (self.period == 0 || spacing < self.period)
                    && reads[..m]
                        .iter()
                        .any(|&first| Self::same(spacing, middle.saturating_sub(first)))
                {
                    self.period = spacing;
                }
            }
        }
        self.hold = if steady {
            self.hold.saturating_sub(1)
        } else {
            Self::HOLD
        };
    }
    /// Stop this far before an expected read: a read before the owner's
    /// time costs the interval again.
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
    forecast: Forecast,
    /// The read this interval runs ahead to, and the time to stop at.
    expected: Option<u64>,
    limit: u64,
    /// Sound at the handoff without its RAM, which the delta mirrors;
    /// empty when this interval does not run ahead.
    base: Vec<u8>,
    /// Samples since the handoff at each slice boundary after `confirmed`.
    marks: VecDeque<usize>,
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
                    self.forecast.hold = Forecast::HOLD;
                }
                record => {
                    if !self.active {
                        return Err("remote sound record without ownership".into());
                    }
                    match record {
                        Record::Frontier(time) => self.reach(time, true)?,
                        Record::Write { time, .. } | Record::Enable { time, .. } => {
                            self.reach(time, false)?;
                            self.quiet = false;
                            self.sound.replay(&record, &mut self.pcm)?;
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
        self.quiet = true;
        self.base.clear();
        self.plan();
        if self.expected.is_some() {
            let ram = std::mem::take(&mut self.sound.ram);
            self.sound.put(&mut self.base);
            self.sound.ram = ram;
        }
    }
    /// Run ahead to the next read expected after the last record.
    fn plan(&mut self) {
        self.expected = self.forecast.next(self.confirmed);
        self.limit = self.expected.map_or(self.confirmed, |read| {
            let ahead = read - self.forecast.margin() - self.origin;
            self.origin + ahead - ahead % SLICE
        });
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
            self.sound.advance_slices(time, &mut self.pcm)?;
            self.ready = self.taken + self.pcm.len();
        }
        self.confirmed = time;
        if !frontier {
            (self.expected, self.limit) = (None, time);
        } else if self
            .expected
            .is_some_and(|read| time > read + self.forecast.margin())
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
        self.sound.advance_slices(time, &mut pcm)?;
        pcm.drain(..self.taken);
        self.pcm = pcm;
        self.ready = self.taken + self.pcm.len();
        self.confirmed = time;
        Ok(())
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
        if self.active {
            self.confirmed
        } else {
            self.sound.time
        }
    }
    pub fn stats(&self) -> RemoteOwnerStats {
        self.stats
    }
    /// Return canonical Sound at `at`. Its output is left for `take_pcm`.
    pub fn finish(&mut self, at: u64) -> Result<Vec<u8>, String> {
        if !self.active {
            return Err("remote sound finish without ownership".into());
        }
        let expected = self.expected;
        // A read before the owner's time costs the interval up to it
        // again: most of the planned run unless it came early.
        let missed = at < self.sound.time && 2 * (at - self.origin) >= self.limit - self.origin;
        self.reach(at, false)?;
        let packet = self.delta.export(&mut self.sound).map_err(str::to_owned)?;
        self.active = false;
        self.forecast.read(at, expected, self.quiet && !missed);
        Ok(packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A guest that reads once a field: a field is not a whole number of
    /// slices, so its reads are 1,754 or 1,755 slices apart.
    const FIELD: [u64; 2] = [449_024, 449_280];

    fn steady(forecast: &mut Forecast, at: u64) {
        let expected = forecast.next(at.saturating_sub(FIELD[0] / 2));
        forecast.read(at, expected, true);
    }

    #[test]
    fn a_read_is_expected_one_period_after_each_read_of_the_last_period() {
        let mut forecast = Forecast::default();
        let mut at = 1_000_448;
        for field in 0..2 {
            steady(&mut forecast, at);
            assert_eq!(forecast.next(at), None, "two reads show no period");
            at += FIELD[field % 2];
        }
        for field in 2..40 {
            steady(&mut forecast, at);
            let next = forecast.next(at + 16_384).unwrap();
            at += FIELD[field % 2];
            assert!(next.abs_diff(at) <= SLICE, "{next} {at}");
            // The owner stops before the earlier of the two.
            assert!(forecast.margin() <= 5 * SLICE);
        }
        // A second read in one field is expected again a field later, once.
        let second = at - FIELD[1] + 90_112;
        forecast.read(second, forecast.next(second - 1024), true);
        assert!(forecast.next(second + 16_384).unwrap().abs_diff(at) <= SLICE);
        steady(&mut forecast, at);
        let echo = forecast.next(at + 16_384).unwrap();
        assert!(echo.abs_diff(second + FIELD[0]) <= SLICE, "{echo}");
        let next = forecast.next(echo + forecast.margin()).unwrap();
        assert!(next.abs_diff(at + FIELD[0]) <= SLICE, "{next}");
        steady(&mut forecast, at + FIELD[0]);
        let next = forecast.next(at + FIELD[0] + 16_384).unwrap();
        assert!(next.abs_diff(at + 2 * FIELD[0]) <= SLICE, "{next}");
    }

    #[test]
    fn two_reads_a_field_are_both_expected() {
        let mut forecast = Forecast::default();
        let mut at = 5_120;
        for _ in 0..4 {
            forecast.read(at, None, true);
            forecast.read(at + 150_016, None, true);
            at += FIELD[0];
        }
        assert_eq!(forecast.next(at - 100_096), Some(at));
        assert_eq!(forecast.next(at + 16_384), Some(at + 150_016));
    }

    #[test]
    fn the_margin_follows_the_reads_and_the_owner_follows_when_they_wander() {
        let mut forecast = Forecast::default();
        let mut at = 0;
        for _ in 0..4 {
            at += FIELD[0];
            forecast.read(at, None, true);
        }
        assert_eq!(forecast.margin(), 3 * SLICE);
        // Reads 3,000 clocks from the expected time: stop twice that before.
        forecast.read(at + FIELD[0] - 3_000, Some(at + FIELD[0]), true);
        assert_eq!(forecast.spread, 3_000);
        assert_eq!(forecast.margin(), 6_912);
        // A read far from the expected one is another read of the field.
        forecast.read(at + FIELD[0] + 120_064, Some(at + 2 * FIELD[0]), true);
        assert_eq!(forecast.spread, 2_625);
        // Beyond a quarter of the period the owner only follows, until
        // later reads let the spread decay.
        at += FIELD[0] + 120_064;
        forecast.spread = FIELD[0] / 8;
        assert_eq!(forecast.next(at), None);
        at += FIELD[0] - 120_064;
        forecast.read(at, None, true);
        assert!(forecast.next(at).is_some());
    }

    #[test]
    fn a_write_or_a_miss_holds_the_owner_back_for_four_reads() {
        let mut forecast = Forecast::default();
        let mut at = 0;
        for _ in 0..4 {
            at += FIELD[0];
            forecast.read(at, None, true);
        }
        assert_eq!(forecast.next(at), Some(at + FIELD[0]));
        at += FIELD[0];
        forecast.read(at, None, false);
        for _ in 0..Forecast::HOLD {
            assert_eq!(forecast.next(at), None);
            at += FIELD[0];
            forecast.read(at, None, true);
        }
        assert_eq!(forecast.next(at), Some(at + FIELD[0]));
    }
}
