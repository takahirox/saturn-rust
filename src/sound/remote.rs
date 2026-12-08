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
use wire::Wire;

/// Main's relaxed scheduler advances Sound by exactly this many reference
/// clocks per board slice; the owner repeats the same advances.
pub(crate) const SLICE: u64 = 128;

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

/// Worker side: idle until a handoff, then follows Main's records.
#[derive(Default)]
pub struct RemoteOwner {
    sound: Sound,
    delta: Delta,
    active: bool,
    /// Handoffs received; Main tags each interval with the same count.
    interval: u64,
    pcm: Vec<i16>,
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
                    self.pcm.clear();
                }
                Record::Abandon => {
                    // Main recomputed this interval itself.
                    self.delta.revert(&mut self.sound);
                    self.active = false;
                    self.pcm.clear();
                }
                record => {
                    if !self.active {
                        return Err("remote sound record without ownership".into());
                    }
                    self.sound.replay(&record, &mut self.pcm)?;
                }
            }
        }
        Ok(())
    }
    /// Output produced since the last call, in Main's order.
    pub fn take_pcm(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.pcm)
    }
    pub fn interval(&self) -> u64 {
        self.interval
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn time(&self) -> u64 {
        self.sound.time
    }
    /// Return canonical Sound at `at`. Its output is left for `take_pcm`.
    pub fn finish(&mut self, at: u64) -> Result<Vec<u8>, String> {
        if !self.active {
            return Err("remote sound finish without ownership".into());
        }
        self.sound.advance_slices(at, &mut self.pcm)?;
        let packet = self.delta.export(&mut self.sound).map_err(str::to_owned)?;
        self.active = false;
        Ok(packet)
    }
}
