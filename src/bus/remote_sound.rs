//! Main's side of relaxed playback's remote Sound owner (`sound::remote`).
//!
//! While the owner holds Sound, Main's copy stays at the handoff and Main
//! records every write with its Sound time instead. A CPU read stops the
//! board before the instruction issues, so the host can return canonical
//! Sound from the owner. Any other read (DMA, an exception frame, the
//! ordinary step) or a CD audio source recomputes the interval locally
//! from the retained copy and records; the owner then discards it.
use super::*;
use crate::sound::{delta::Delta, remote};
use std::cell::RefCell;

/// SCSP MCIEB: only a Main write can enable a Main interrupt while Sound
/// is remote, so that write needs canonical Sound.
const MAIN_INTERRUPT_ENABLE: u32 = SCSP + 0x42A;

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
    /// Locally recomputed Sound for a read Main could not stop before, and
    /// the interval's output.
    replayed: RefCell<Option<(Sound, Vec<i16>)>>,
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
    /// and stop the board before the instruction.
    pub(crate) fn remote_sound_hold(&self, address: u32, width: u32, write: bool) -> bool {
        if !self.remote_sound.remote || address >= 0x4000_0000 || !self.remote_sound_owned() {
            return false;
        }
        let physical = Self::physical(address);
        let held = (SOUND_RAM..SCSP + 0x1000).contains(&physical)
            && (!write
                || (physical < MAIN_INTERRUPT_ENABLE + 2
                    && physical + width > MAIN_INTERRUPT_ENABLE));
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
        if !link.enabled
            || link.remote
            || !self.sound.enabled
            || !self.sound.fast_boundary()
            || self.sound.projected()
            || self.sound_ram_request().is_some()
            || self.sound.main_interrupt()
            || self.sound.scsp.main_interrupt_enables() != 0
            || !self.cd.audio_quiet()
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
        link.frontier = link.time;
        link.received = 0;
        link.stats.handoffs += 1;
    }

    /// Record a main-bus write for the owner instead of applying it.
    pub(crate) fn remote_sound_write(&mut self, address: u32, bytes: &[u8]) -> bool {
        if !self.remote_sound.remote {
            return false;
        }
        // An ordinary-step, DMA or exception-frame write that can enable a
        // Main interrupt needs canonical Sound.
        if address < MAIN_INTERRUPT_ENABLE + 2
            && address + bytes.len() as u32 > MAIN_INTERRUPT_ENABLE
        {
            self.settle_remote_sound();
            return false;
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
        if !self.cd.audio_quiet() {
            // CD-DA reaches the SCSP from Main's CD block.
            self.settle_remote_sound();
            return false;
        }
        if !self.remote_sound_owned() {
            self.commit_remote_sound();
            return false;
        }
        self.remote_sound.time += u64::from(clocks);
        true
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

    fn replay_remote_sound(&self) -> (Sound, Vec<i16>) {
        let mut sound = self.sound.duplicate();
        sound.scsp.output.clear();
        let mut pcm = Vec::new();
        for record in remote::records(&self.remote_sound.log) {
            let record = record.expect("Main's own records parse");
            sound
                .replay(&record, &mut pcm)
                .expect("Main's own records replay as they were issued");
        }
        sound
            .advance_slices(self.remote_sound.time, &mut pcm)
            .expect("remote Sound time follows Main's slices");
        (sound, pcm)
    }

    /// A read Main could not stop before: recompute the interval locally.
    pub(super) fn remote_sound_read<const N: usize>(
        &self,
        address: u32,
    ) -> Result<[u8; N], BusError> {
        let mut replayed = self.remote_sound.replayed.borrow_mut();
        let (sound, _) = replayed.get_or_insert_with(|| self.replay_remote_sound());
        sound.main_read::<N>(address)
    }

    /// Make a local recomputation canonical. The owner discards the interval.
    fn commit_remote_sound(&mut self) {
        let Some((mut sound, pcm)) = self.remote_sound.replayed.get_mut().take() else {
            return;
        };
        let mut output = std::mem::take(&mut self.sound.scsp.output);
        // The owner already returned the start of this interval's output;
        // a read since the replay may have left more in the Sound.
        output.extend(pcm.into_iter().skip(self.remote_sound.received));
        output.extend(sound.scsp.output.drain(..));
        // Local Sound would have been drained during the interval; keep all
        // of it for the host's next drains.
        sound.scsp.output = output;
        self.sound = sound;
        self.end_local_interval();
    }

    /// Main recomputed the interval; the owner discards it.
    fn end_local_interval(&mut self) {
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
        let mut pcm = Vec::new();
        for record in remote::records(&self.remote_sound.log) {
            let record = record.expect("Main's own records parse");
            self.sound
                .replay(&record, &mut pcm)
                .expect("Main's own records replay as they were issued");
        }
        self.sound
            .advance_slices(self.remote_sound.time, &mut pcm)
            .expect("remote Sound time follows Main's slices");
        output.extend(pcm.into_iter().skip(self.remote_sound.received));
        output.extend(self.sound.scsp.output.drain(..));
        self.sound.scsp.output = output;
        self.end_local_interval();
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

    /// The owner's canonical Sound at the remote time, and its last output.
    pub(crate) fn restore_remote_sound(
        &mut self,
        pcm: &[i16],
        packet: &[u8],
    ) -> Result<(), String> {
        if !self.remote_sound_owned() {
            return Err("no remote Sound interval to restore".into());
        }
        let link = &mut self.remote_sound;
        let mut output = std::mem::take(&mut self.sound.scsp.output);
        let result = link.delta.import(&mut self.sound, packet, Some(link.time));
        if result.is_ok() {
            output.extend(pcm);
            output.extend(self.sound.scsp.output.drain(..));
        }
        self.sound.scsp.output = output;
        result.map_err(str::to_owned)?;
        link.log.clear();
        link.remote = false;
        link.recorded_enable = None;
        link.hold.set(false);
        link.last_read.set(link.time);
        link.stats.returns += 1;
        Ok(())
    }
}
