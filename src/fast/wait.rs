//! Waits for the CD block in lean playback.
//!
//! Guest code that waits for the drive asks the CD block again and again.
//! It issues a query (Get Sector Number, Get CD Status), waits for the
//! response, reads it and, while the answer is the same, comes back to
//! issue the query once more with every register and all of Work RAM as
//! they were. Between two sectors such a loop runs thousands of
//! instructions tens of times over, and nothing it does can be seen by
//! anything else: the queries change nothing in the block.
//!
//! One iteration is executed under a record of the master's stores and
//! device accesses. If it returns to the same issue with the same
//! registers, with Work RAM restored, having touched only what a wait may
//! touch, then every further iteration repeats it for as long as nothing
//! the loop can read changes. The master is held at the issue for that
//! long: the CD block and every other device run on, and the first change
//! releases it. On release the query is issued again, so that the loop
//! continues as its next iteration would have, with a present response.
//!
//! Unlike an idle or counted loop, a held wait is not replayed clock for
//! clock: the held master rejoins at the issue, wherever in its iteration
//! execution would be. The guest sees its poll take another phase, never
//! a different answer.
//!
//! One thing the block shows is transient: its periodic report replaces
//! a released response only if it falls between that release and the
//! next response, so a master that met every report at the issue would
//! never read one. A hold therefore ends before a report is due, a
//! pseudo-random part of an iteration early, and the loop executes
//! through the report at the phase execution could have had.
use super::LoopHead;
use crate::Machine;
use crate::bus::Processor;
use crate::cpu::CpuStatus;

/// Issues remembered to recognise a repeating one.
const RECENT: usize = 16;
/// Issues a recorded iteration may span.
const ISSUES: u8 = 8;
/// Main clocks a recorded iteration may span, and within which an issue
/// must have recurred for one to be recorded.
const SPAN: u64 = 1 << 16;
/// Main clocks a wait is held before an iteration is executed and checked
/// again: an unforeseen change is not missed for longer.
const LIMIT: u64 = 1 << 18;

/// What a wait for the CD block reads from devices, apart from the
/// outstanding command's completion.
#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Devices {
    /// The CD block's host and own change counts.
    cd: (u32, u32),
    /// Its interrupt factors other than CMOK.
    factors: u16,
    /// The master's free-running timer status.
    timer: u8,
}
impl Devices {
    /// What a loop that does not read the timer status can read.
    fn without_timer(self) -> Self {
        Self { timer: 0, ..self }
    }
}

/// An iteration being executed under the bus's record.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Track {
    head: LoopHead,
    vbr: u32,
    exceptions: u64,
    at: u64,
    writes: u64,
    devices: Devices,
    issues: u8,
}

/// The master held at the issue of a query.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Held {
    devices: Devices,
    /// The verified iteration read the timer status.
    timer: bool,
    writes: u64,
    until: u64,
}

/// Saved with the machine: a hold shifts the phase of the guest's poll, so
/// a restored machine continues as the saved one only with all of it.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Wait {
    /// Commands the CD block had been issued when the master last ran.
    issued: u32,
    /// The master's registers at recent issues and when, newest first.
    recent: [Option<(LoopHead, u64)>; RECENT],
    track: Option<Track>,
    held: Option<Held>,
    /// Recorded iterations in a row that did not repeat, and candidate
    /// issues still to pass over before recording again.
    failures: u8,
    skip: u8,
    /// Main clocks the last verified iteration took.
    round: u64,
    /// Tests compare with the wait executed, and count holds.
    #[cfg(test)]
    #[serde(skip)]
    pub(super) disabled: bool,
    #[cfg(test)]
    #[serde(skip)]
    pub(super) holds: u64,
    /// Tests: run once when the next record begins.
    #[cfg(test)]
    #[serde(skip)]
    pub(super) on_record: Option<fn(&mut Machine)>,
    /// Tests: the commands issued when the wait was first held.
    #[cfg(test)]
    #[serde(skip)]
    pub(super) first_hold: Option<u32>,
    /// Tests hold without `LIMIT` and through the block's periodic
    /// reports, so that only a change releases.
    #[cfg(test)]
    #[serde(skip)]
    pub(super) unlimited: bool,
}
impl Wait {
    /// A restored hold ends within the bound of one from `clocks`, the
    /// board's main clock, and a restored record began no later and
    /// spans no more issues than one may.
    pub(super) fn state_valid(&self, clocks: u64) -> bool {
        let soon = clocks.saturating_add(2 * LIMIT);
        self.held.is_none_or(|held| held.until <= soon)
            && self
                .track
                .is_none_or(|track| track.at <= soon && track.issues <= ISSUES)
            && !(self.held.is_some() && self.track.is_some())
    }
    pub(super) fn tracking(&self) -> bool {
        self.track.is_some()
    }
}
#[cfg(test)]
impl Wait {
    pub(super) fn holding(&self) -> bool {
        self.held.is_some()
    }
    pub(super) fn recording(&self) -> bool {
        self.track.is_some()
    }
    pub(super) fn hold_for_test(&mut self, until: u64) {
        self.held.as_mut().unwrap().until = until;
    }
    pub(super) fn track_for_test(&mut self, at: Option<u64>, issues: u8) {
        let track = self.track.as_mut().unwrap();
        track.at = at.unwrap_or(track.at);
        track.issues = issues;
    }
}

impl Machine {
    /// Before the master's next instruction in lean playback: follow its
    /// CD block queries, and return whether it stays held to `end`.
    #[inline(always)]
    pub(super) fn wait_hold(&mut self, end: u64) -> bool {
        let wait = &self.fast.wait;
        if wait.held.is_none() && wait.track.is_none() && wait.issued == self.bus.cd.issued() {
            return false;
        }
        self.wait_follow(end)
    }

    /// Stop holding and recording, as before any other tier or the exact
    /// scheduler runs the master.
    pub(super) fn wait_release(&mut self) {
        if let Some(held) = self.fast.wait.held.take() {
            self.wait_resume(held);
        }
        self.fast.wait.track = None;
        self.bus.end_wait_log();
    }

    /// The held master runs again: issue its query as the iteration it
    /// would now be finishing had, unless another host used the block.
    fn wait_resume(&mut self, held: Held) {
        if self.bus.cd.wait_state().0 == held.devices.cd.0 {
            self.bus.cd.reissue_query();
        }
        self.fast.wait.issued = self.bus.cd.issued();
    }

    /// A pseudo-random part of the verified iteration's length. It
    /// depends on the guest's clock alone, so a run replays.
    fn wait_part(&self, now: u64) -> u64 {
        (now.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) % self.fast.wait.round.max(1)
    }

    fn wait_devices(&self) -> Devices {
        Devices {
            cd: self.bus.cd.wait_state(),
            factors: self.bus.cd.wait_factors(),
            timer: self.bus.wait_timer_status(),
        }
    }

    /// Nothing but its next instruction awaits the master, and no DMA
    /// can write behind it: no reset, interrupt request at any level,
    /// transfer, bus hold or stopped state.
    fn wait_undisturbed(&self) -> bool {
        let master = Processor::Master;
        !self.bus.cpu_reset_active(master)
            && self.cpu_reset_vectors[0].is_none()
            && self.bus.nmi_ready(master)
            && !self.nmi_pending
            && self.bus.fast_interrupt(master).is_none()
            && self.bus.scu.dma_idle()
            && self.bus.wait_dma_quiet()
            && !self.bus.fast_dmac_holds_bus(master)
            && matches!(self.cpu.state().status, CpuStatus::Running)
            && self.cpu.state().delay_target.is_none()
            && !self.cpu.state().address_error_pending
    }

    fn wait_record(&mut self, head: LoopHead, at: u64) {
        // A transfer of the SCU's or of its DSP writes Work RAM in no
        // count of writes, and may have ended by the time the iteration
        // is verified: none may be under way when the record begins.
        if !(self.bus.scu.dma_idle() && self.bus.wait_dma_quiet()) {
            self.fast.wait.track = None;
            self.bus.end_wait_log();
            return;
        }
        self.bus.begin_wait_log();
        self.fast.wait.track = Some(Track {
            head,
            vbr: self.cpu.state().vbr,
            exceptions: self.cpu.state().exceptions,
            at,
            writes: self.bus.fast_writes(),
            devices: self.wait_devices(),
            issues: 0,
        });
        #[cfg(test)]
        if let Some(event) = self.fast.wait.on_record.take() {
            event(self);
        }
    }

    /// A recorded iteration did not repeat: record the next one from
    /// `head` if given, and after repeated failures look less often.
    fn wait_failed(&mut self, head: Option<(LoopHead, u64)>) {
        let wait = &mut self.fast.wait;
        wait.failures = wait.failures.saturating_add(1);
        match head {
            Some((head, at)) if wait.failures <= 3 => self.wait_record(head, at),
            _ => {
                wait.skip = match wait.failures {
                    0..=3 => 0,
                    failures => 1 << (failures.min(8) - 4),
                };
                wait.track = None;
                self.bus.end_wait_log();
            }
        }
    }

    #[inline(never)]
    fn wait_follow(&mut self, end: u64) -> bool {
        let master = Processor::Master;
        let now = self.fast.time[0];
        let allowed = self.bus.relaxed_tier_allowed(master) && self.bus.lean_allowed(master);
        #[cfg(test)]
        let allowed = allowed && !self.fast.step_only && !self.fast.wait.disabled;
        if !allowed {
            self.wait_release();
            self.fast.wait.issued = self.bus.cd.issued();
            return false;
        }
        if let Some(held) = self.fast.wait.held {
            let devices = self.wait_devices();
            let devices = if held.timer {
                devices
            } else {
                devices.without_timer()
            };
            if now < held.until
                && self.wait_undisturbed()
                && self.bus.fast_writes() == held.writes
                && devices == held.devices
            {
                self.bus.set_fast_cpu_time(master, now);
                self.fast.time[0] = end;
                return true;
            }
            self.fast.wait.held = None;
            self.wait_resume(held);
            // The loop stands where it was verified: check its next
            // iteration at once.
            let head = LoopHead::capture(&self.cpu, 0);
            self.wait_record(head, now);
            return false;
        }
        let issued = self.bus.cd.issued();
        if issued != self.fast.wait.issued {
            self.fast.wait.issued = issued;
            let head = LoopHead::capture(&self.cpu, 0);
            if let Some(track) = self.fast.wait.track {
                if head == track.head && self.cpu.state().vbr == track.vbr {
                    let devices = self.wait_devices();
                    let timer = self.bus.wait_log_read_timer();
                    let unchanged = self.cpu.state().exceptions == track.exceptions
                        && devices.cd.1 == track.devices.cd.1
                        && devices.factors == track.devices.factors
                        && (!timer || devices.timer == track.devices.timer)
                        && self.bus.cd.awaits_query()
                        && self.bus.wait_log_unchanged(
                            self.bus.fast_writes().wrapping_sub(track.writes),
                            devices.cd.0.wrapping_sub(track.devices.cd.0),
                        );
                    if !unchanged {
                        self.wait_failed(Some((head, now)));
                    } else if !self.wait_undisturbed() {
                        // Verified, but something awaits the master or
                        // can write behind it. If that lasts, look less
                        // often.
                        self.wait_failed(Some((head, now)));
                    } else {
                        let devices = if timer {
                            devices
                        } else {
                            devices.without_timer()
                        };
                        self.fast.wait.failures = 0;
                        self.fast.wait.round = now.saturating_sub(track.at).max(1);
                        // Execute through the block's next periodic
                        // report, from an iteration or two before it.
                        let report = self
                            .bus
                            .main_clocks
                            .saturating_add(self.bus.wait_clocks_to_report());
                        let before = self.fast.wait.round + self.wait_part(now);
                        let limit = now + LIMIT;
                        #[cfg(test)]
                        let (limit, report) = if self.fast.wait.unlimited {
                            (u64::MAX, u64::MAX)
                        } else {
                            (limit, report)
                        };
                        let until = limit.min(report.saturating_sub(before));
                        if until <= now {
                            self.wait_record(head, now);
                            return false;
                        }
                        self.fast.wait.track = None;
                        self.bus.end_wait_log();
                        self.fast.wait.held = Some(Held {
                            devices,
                            timer,
                            writes: self.bus.fast_writes(),
                            until,
                        });
                        self.bus.set_fast_cpu_time(master, now);
                        self.fast.time[0] = end;
                        #[cfg(test)]
                        {
                            self.fast.wait.holds += 1;
                            self.fast.wait.first_hold.get_or_insert(issued);
                        }
                        return true;
                    }
                } else if track.issues >= ISSUES {
                    self.wait_failed(None);
                } else if let Some(track) = &mut self.fast.wait.track {
                    track.issues += 1;
                }
            } else if self
                .fast
                .wait
                .recent
                .iter()
                .flatten()
                .any(|&(seen, at)| seen == head && now.saturating_sub(at) <= SPAN)
            {
                if self.fast.wait.skip == 0 {
                    self.wait_record(head, now);
                } else {
                    self.fast.wait.skip -= 1;
                }
            }
            let recent = &mut self.fast.wait.recent;
            recent.rotate_right(1);
            recent[0] = Some((head, now));
        }
        if self
            .fast
            .wait
            .track
            .is_some_and(|track| now.saturating_sub(track.at) > SPAN)
        {
            self.wait_failed(None);
        }
        false
    }
}
