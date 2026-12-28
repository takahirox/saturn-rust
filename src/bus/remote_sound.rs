//! Main's side of relaxed playback's remote Sound owner (`sound::remote`).
//!
//! While the owner holds Sound, Main's copy stays at the handoff and Main
//! records every write with its Sound time instead. A CPU read stops the
//! board before the instruction issues, so the host can return canonical
//! Sound from the owner. Any other read (DMA, an exception frame, the
//! ordinary step) recomputes the interval locally from the retained copy
//! and records; the owner then discards it.
//!
//! The CD block stays with Main. Each slice, Main takes the external
//! samples the SCSP captures in it from the CD block, as local Sound
//! would, and records those of a playing track for the owner.
//!
//! Sound's interrupt request to Main is not sampled while Sound is remote.
//! With no source enabled in MCIEB there is none. With one, Main hands
//! Sound off only while the SCU masks the request and no DMA channel waits
//! for it, when a raised request does nothing but latch IST bit 6. Before
//! an access that reads or clears that latch, unmasks it or makes a
//! channel wait for it, Main takes Sound back, with whether any slice of
//! the interval ended with the request raised, and signals it. Main's own
//! write to MCIEB, or the one that starts an SCSP DMA, which can write
//! MCIEB, is a record while the SCU hides the request and needs canonical
//! Sound otherwise. Only a 68000 that enables a source itself while Sound
//! is remote can raise a request Main does not expect: Main signals that
//! one when Sound returns.
//!
//! An interval ends when Main reads Sound. A guest that never does would
//! keep one for good, with every record in the log a local recomputation
//! needs, so Main takes Sound back once the log passes `LOG_LIMIT`.
use super::*;
use crate::sound::{delta::Delta, remote};
use std::cell::RefCell;

/// SCSP MCIEB: the sources of Sound's interrupt request to Main.
const MAIN_INTERRUPT_ENABLE: u32 = SCSP + 0x42A;
/// The byte of the SCSP's DMA control that holds DEXE. A DMA from memory
/// to the registers can write MCIEB.
const DMA_EXECUTE: u32 = SCSP + 0x416;
/// Whether a write of `width` bytes at `physical` reaches MCIEB, or can
/// start a DMA that does.
fn reaches_enable(physical: u32, width: u32) -> bool {
    let reaches = |first: u32, last: u32| physical <= last && physical + width > first;
    reaches(MAIN_INTERRUPT_ENABLE, MAIN_INTERRUPT_ENABLE + 1) || reaches(DMA_EXECUTE, DMA_EXECUTE)
}
/// The log of an interval that Main ends itself: 27 fields of CD audio,
/// or 16,384 word writes. It bounds the log, and under CD audio what a
/// local recomputation replays.
const LOG_LIMIT: usize = 1 << 18;

/// A local recomputation of a remote interval.
struct Replayed {
    sound: Sound,
    /// The interval's output.
    pcm: Vec<i16>,
    /// A slice of the interval ended with Main's interrupt requested.
    request: bool,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteSoundStats {
    pub handoffs: u64,
    pub returns: u64,
    pub replays: u64,
}

pub(crate) struct RemoteSound {
    /// The host runs an owner and accepts handoffs.
    pub enabled: bool,
    pub remote: bool,
    /// Sound time while remote. Main's Sound stays at the handoff time.
    pub time: u64,
    /// MCIEB may enable a source: it did at the handoff, or Main wrote it
    /// since. The SCU then hides the request for as long as Sound is remote.
    armed: bool,
    /// Records the owner has not received.
    outbox: Vec<u8>,
    /// Records since the handoff, to recompute the interval locally.
    log: Vec<u8>,
    /// A CPU instruction waits for canonical Sound.
    hold: Cell<bool>,
    /// Sound time of Main's last local read.
    pub last_read: Cell<u64>,
    /// Quiet Sound clocks without Main reads before a handoff.
    pub quiet: u64,
    /// Sound clocks between frontier records the host forwards.
    pub interval: u64,
    frontier: u64,
    delta: Delta,
    /// Locally recomputed Sound for a read Main could not stop before.
    replayed: RefCell<Option<Replayed>>,
    /// Sound's enable as last recorded for the owner.
    recorded_enable: Option<bool>,
    /// Output samples the owner already returned for this interval.
    received: usize,
    pub stats: RemoteSoundStats,
}
impl Default for RemoteSound {
    fn default() -> Self {
        Self {
            enabled: false,
            remote: false,
            time: 0,
            armed: false,
            outbox: Vec::new(),
            log: Vec::new(),
            hold: Cell::new(false),
            last_read: Cell::new(0),
            quiet: 16384,
            interval: 32768,
            frontier: 0,
            delta: Delta::default(),
            replayed: RefCell::new(None),
            recorded_enable: None,
            received: 0,
            stats: RemoteSoundStats::default(),
        }
    }
}

impl Bus {
    /// Sound is remote and no local recomputation has replaced it.
    fn remote_sound_owned(&self) -> bool {
        self.remote_sound.remote && self.remote_sound.replayed.borrow().is_none()
    }

    /// Relaxed direct tier: decline an operand that needs canonical Sound,
    /// and stop the board before the instruction. `value` is a store's.
    pub(crate) fn remote_sound_hold(
        &self,
        address: u32,
        width: u32,
        write: bool,
        value: u32,
    ) -> bool {
        if !self.remote_sound.remote || address >= 0x4000_0000 || !self.remote_sound_owned() {
            return false;
        }
        let physical = Self::physical(address);
        let held = if (SOUND_RAM..SCSP + 0x1000).contains(&physical) {
            // A source enabled while the SCU shows the request can
            // interrupt at once.
            !write || (reaches_enable(physical, width) && !self.scu.sound_request_hidden())
        } else {
            // The SCU decodes longwords only; another width faults.
            self.remote_sound.armed
                && width == 4
                && (SCU..SCU + 0xD0).contains(&physical)
                && self
                    .scu
                    .sound_request_observed(physical, write.then_some(value))
        };
        if held {
            self.remote_sound.hold.set(true);
        }
        held
    }
    pub(crate) fn remote_sound_held(&self) -> bool {
        self.remote_sound.hold.get()
    }
    pub(crate) fn take_remote_sound_hold(&self) -> bool {
        self.remote_sound.hold.replace(false)
    }

    /// At a slice boundary, hand canonical Sound to the owner after a quiet
    /// interval. Main's copy keeps its undelivered output.
    pub(crate) fn admit_remote_sound(&mut self) {
        let link = &self.remote_sound;
        let armed = self.sound.scsp.main_interrupt_enables() != 0;
        // A request raised at the handoff is signalled at each slice: let
        // that settle first. An SCSP transfer in flight could still enable
        // a source: let it finish, so that `armed` holds for the interval.
        if !link.enabled
            || link.remote
            || !self.sound.enabled
            || !self.sound.fast_boundary()
            || self.sound.projected()
            || self.sound_ram_request().is_some()
            || self.sound.main_interrupt()
            || (armed && !self.scu.sound_request_hidden())
            || self.sound.scsp.dma_active()
            || self.sound.time < link.last_read.get().saturating_add(link.quiet)
        {
            return;
        }
        let output = std::mem::take(&mut self.sound.scsp.output);
        let packet = self.remote_sound.delta.export(&mut self.sound);
        self.sound.scsp.output = output;
        let Ok(packet) = packet else {
            return;
        };
        let link = &mut self.remote_sound;
        remote::put_handoff(&mut link.outbox, &packet);
        link.log.clear();
        link.remote = true;
        link.time = self.sound.time;
        link.armed = armed;
        link.frontier = link.time;
        link.received = 0;
        link.stats.handoffs += 1;
    }

    /// Record a main-bus write for the owner instead of applying it.
    pub(crate) fn remote_sound_write(&mut self, address: u32, bytes: &[u8]) -> bool {
        if !self.remote_sound.remote {
            return false;
        }
        if reaches_enable(address, bytes.len() as u32) {
            // An ordinary-step, DMA or exception-frame write, or one the
            // direct tier passed because the SCU hides the request.
            if !self.scu.sound_request_hidden() {
                self.settle_remote_sound();
                return false;
            }
            self.remote_sound.armed = true;
        }
        if !self.remote_sound_owned() {
            self.commit_remote_sound();
            return false;
        }
        let link = &mut self.remote_sound;
        remote::put_write(&mut link.outbox, link.time, address, bytes);
        remote::put_write(&mut link.log, link.time, address, bytes);
        true
    }

    /// SMPC SNDON/SNDOFF completion; true when recorded for the owner.
    pub(crate) fn remote_sound_enable(&mut self, enabled: bool) -> bool {
        if !self.remote_sound.remote {
            return false;
        }
        if !self.remote_sound_owned() {
            self.commit_remote_sound();
            return false;
        }
        let link = &mut self.remote_sound;
        remote::put_enable(&mut link.outbox, link.time, enabled);
        remote::put_enable(&mut link.log, link.time, enabled);
        link.recorded_enable = Some(enabled);
        true
    }

    /// Advance remote Sound's time over a relaxed slice. Returns false when
    /// Sound is local and the caller advances it.
    pub(crate) fn advance_remote_sound(&mut self, clocks: u32) -> bool {
        if !self.remote_sound.remote {
            return false;
        }
        if !self.remote_sound_owned() {
            self.commit_remote_sound();
            return false;
        }
        let target = self.remote_sound.time + u64::from(clocks);
        // CD-DA reaches the SCSP from Main's CD block, whose play position
        // each sample moves. Without a source the sample is zero and moves
        // nothing, which is the owner's input without a record.
        let captures = remote::captures(self.remote_sound.time, target);
        if captures != 0 {
            if self.remote_sound.recorded_enable.is_some() && !self.cd.audio_quiet() {
                // A precaution: the 68000's reset takes Sound off the
                // relaxed path for a while. That path captures in the
                // same slices, but SNDON and SNDOFF are rare enough to
                // keep CD audio out of their intervals.
                self.settle_remote_sound();
                return false;
            }
            let link = &mut self.remote_sound;
            for _ in 0..captures {
                // The track can end at any sample.
                if let Some(sample) = self.cd.audio_capture() {
                    remote::put_cd_audio(&mut link.outbox, link.time, sample);
                    remote::put_cd_audio(&mut link.log, link.time, sample);
                }
            }
        }
        self.remote_sound.time = target;
        true
    }

    /// At a slice boundary: the interval's log is long enough for Main to
    /// take Sound back, as for a read.
    pub(crate) fn remote_sound_full(&self) -> bool {
        let link = &self.remote_sound;
        link.remote && link.log.len() >= LOG_LIMIT && self.remote_sound_owned()
    }
    #[cfg(test)]
    pub(crate) fn remote_sound_log(&self) -> usize {
        self.remote_sound.log.len()
    }

    /// The owner should follow up to here; true when a frontier was added.
    pub(crate) fn remote_sound_frontier(&mut self, force: bool) -> bool {
        let link = &mut self.remote_sound;
        if !link.remote || link.time == link.frontier {
            return false;
        }
        if !force && link.time - link.frontier < link.interval {
            return false;
        }
        remote::put_frontier(&mut link.outbox, link.time);
        link.frontier = link.time;
        true
    }

    fn replay_remote_sound(&self) -> Replayed {
        let mut sound = self.sound.duplicate();
        sound.scsp.output.clear();
        let (mut pcm, mut request) = (Vec::new(), false);
        for record in remote::records(&self.remote_sound.log) {
            let record = record.expect("Main's own records parse");
            sound
                .replay(&record, &mut pcm, &mut request)
                .expect("Main's own records replay as they were issued");
        }
        sound
            .advance_slices(self.remote_sound.time, &mut pcm, &mut request)
            .expect("remote Sound time follows Main's slices");
        Replayed {
            sound,
            pcm,
            request,
        }
    }

    /// A read Main could not stop before: recompute the interval locally.
    pub(super) fn remote_sound_read<const N: usize>(
        &self,
        address: u32,
    ) -> Result<[u8; N], BusError> {
        let mut replayed = self.remote_sound.replayed.borrow_mut();
        let replayed = replayed.get_or_insert_with(|| self.replay_remote_sound());
        replayed.sound.main_read::<N>(address)
    }

    /// IST bit 6 for a read Main could not stop before: the Sound request
    /// the remote interval has not latched yet. Recomputes it locally.
    pub(super) fn remote_sound_request(&self) -> u32 {
        if !self.remote_sound.remote || !self.remote_sound.armed {
            return 0;
        }
        let mut replayed = self.remote_sound.replayed.borrow_mut();
        let replayed = replayed.get_or_insert_with(|| self.replay_remote_sound());
        u32::from(replayed.request) << 6
    }

    /// An SCU write Main could not stop before needs the Sound request's
    /// latch as local Sound would have left it.
    pub(super) fn remote_sound_scu_write(&mut self, address: u32, value: u32) {
        let link = &self.remote_sound;
        if link.remote && link.armed && self.scu.sound_request_observed(address, Some(value)) {
            self.settle_remote_sound();
        }
    }

    /// Make a local recomputation canonical. The owner discards the interval.
    fn commit_remote_sound(&mut self) {
        let Some(Replayed {
            mut sound,
            pcm,
            request,
        }) = self.remote_sound.replayed.get_mut().take()
        else {
            return;
        };
        let mut output = std::mem::take(&mut self.sound.scsp.output);
        // The owner already returned the start of this interval's output;
        // a read since the replay may have left more in the Sound.
        output.extend(pcm.into_iter().skip(self.remote_sound.received));
        output.append(&mut sound.scsp.output);
        // Local Sound would have been drained during the interval; keep all
        // of it for the host's next drains.
        sound.scsp.output = output;
        self.sound = sound;
        self.end_local_interval(request);
    }

    /// A slice of the returned interval ended with Sound's request raised.
    /// An armed interval kept it hidden: the signal only latches IST bit 6,
    /// as each of those slices would have.
    fn signal_remote_request(&mut self, request: bool) {
        debug_assert!(!self.remote_sound.armed || self.scu.sound_request_hidden());
        if request {
            self.scu.signal(6);
        }
    }

    /// Main recomputed the interval; the owner discards it.
    fn end_local_interval(&mut self, request: bool) {
        self.signal_remote_request(request);
        let link = &mut self.remote_sound;
        link.outbox.push(remote::ABANDON);
        link.log.clear();
        link.remote = false;
        link.recorded_enable = None;
        link.hold.set(false);
        link.last_read.set(self.sound.time);
        link.stats.replays += 1;
    }

    /// Canonical Sound without the owner: recompute the interval locally.
    pub(crate) fn settle_remote_sound(&mut self) {
        if !self.remote_sound.remote {
            return;
        }
        if !self.remote_sound_owned() {
            self.commit_remote_sound();
            return;
        }
        // As `replay_remote_sound` and `commit_remote_sound`, in place: Main's
        // copy is not needed once the interval is recomputed.
        let mut output = std::mem::take(&mut self.sound.scsp.output);
        let (mut pcm, mut request) = (Vec::new(), false);
        for record in remote::records(&self.remote_sound.log) {
            let record = record.expect("Main's own records parse");
            self.sound
                .replay(&record, &mut pcm, &mut request)
                .expect("Main's own records replay as they were issued");
        }
        self.sound
            .advance_slices(self.remote_sound.time, &mut pcm, &mut request)
            .expect("remote Sound time follows Main's slices");
        output.extend(pcm.into_iter().skip(self.remote_sound.received));
        output.append(&mut self.sound.scsp.output);
        self.sound.scsp.output = output;
        self.end_local_interval(request);
    }

    /// Sound's enable as Main's board sees it.
    pub(crate) fn sound_enabled(&self) -> bool {
        self.remote_sound
            .recorded_enable
            .unwrap_or(self.sound.enabled)
    }

    /// The host replaced its owner: take Sound back and restart transfers.
    pub(crate) fn reset_remote_sound(&mut self) {
        self.settle_remote_sound();
        let link = &self.remote_sound;
        self.remote_sound = RemoteSound {
            enabled: link.enabled,
            quiet: link.quiet,
            interval: link.interval,
            ..RemoteSound::default()
        };
    }

    /// Records for the owner, in order.
    pub(crate) fn take_remote_sound_messages(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.remote_sound.outbox)
    }

    /// Output the owner produced for the current interval.
    pub(crate) fn push_remote_sound_pcm(&mut self, pcm: &[i16]) {
        if !self.remote_sound_owned() {
            return;
        }
        self.remote_sound.received += pcm.len();
        self.sound.scsp.output.extend(pcm);
        self.sound.scsp.trim_output();
    }

    /// The owner's canonical Sound at the remote time with whether the
    /// interval requested Main's interrupt, and its last output.
    pub(crate) fn restore_remote_sound(
        &mut self,
        pcm: &[i16],
        packet: &[u8],
    ) -> Result<(), String> {
        if !self.remote_sound_owned() {
            return Err("no remote Sound interval to restore".into());
        }
        let (request, packet) = match packet.split_last() {
            Some((&request @ (0 | 1), packet)) => (request != 0, packet),
            _ => return Err("remote Sound return without its request".into()),
        };
        let link = &mut self.remote_sound;
        let mut output = std::mem::take(&mut self.sound.scsp.output);
        let result = link.delta.import(&mut self.sound, packet, Some(link.time));
        if result.is_ok() {
            output.extend(pcm);
            output.append(&mut self.sound.scsp.output);
        }
        self.sound.scsp.output = output;
        result.map_err(str::to_owned)?;
        link.log.clear();
        link.remote = false;
        link.recorded_enable = None;
        link.hold.set(false);
        link.last_read.set(link.time);
        link.stats.returns += 1;
        self.signal_remote_request(request);
        Ok(())
    }
}
