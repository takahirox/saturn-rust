//! Relaxed-timing playback scheduler.
//!
//! The ordinary scheduler journals every SH-2 bus phase so the board observes
//! each access at its exact clock. Playback can instead execute each CPU with
//! immediate functional memory for a short slice, then advance every device
//! over the same interval. Instruction and memory-wait clocks still come from
//! the interpreter and the BSC/SCU/VDP2 wait models; only the interleaving of
//! CPU accesses with device time is coarser. This mode is not a conformance
//! oracle: hardware tests keep using the exact scheduler.
use crate::bus::Processor;
use crate::cpu::{Cpu, CpuError, CpuStatus};
use crate::{Machine, MachineError, onchip};

/// Fixed-domain clocks each CPU may run ahead of the devices.
const SLICE: u32 = 256;
// The remote Sound owner must repeat Main's advances exactly.
#[cfg(any(test, feature = "sound-worker"))]
const _: () = assert!(SLICE as u64 == crate::sound::remote::SLICE);

/// Longest single-instruction execution (DIVU/MAC interlocks are shorter).
const MAX_STATES: u32 = 48;
/// Longest single-instruction delay including external bus waits.
const MAX_DELAY: u32 = 256;
/// Longest backward branch treated as a candidate polling loop.
const LOOP_SPAN: u32 = 64;

/// Outcome of a run of the direct tier (`Cpu::step_relaxed`).
enum Relaxed {
    Declined,
    Retired,
    Idle,
    Fault(CpuError),
}

/// How far a relaxed field got before returning to the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldProgress {
    /// The field completed.
    Done,
    /// Remote Sound records are ready for the owner; Main continues.
    Yield,
    /// A CPU read waits for canonical Sound from the owner.
    Hold,
}

/// Field-boundary samples of the master's instruction and miss counts.
/// Sustained cached execution amortizes compilation and the transition into
/// generated code. Isolated bursts among repeated misses or short polling
/// sequences do not.
///
/// Under lean playback the same samples choose the tier. Resident code runs
/// faster compiled over the cache model than interpreted lean, and code that
/// keeps missing the reverse, so the two take turns by workload. Every input
/// is a guest-visible count: the choice replays identically.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Residency {
    previous: Option<(u64, u64)>,
    resident: u16,
    /// Lean playback: fields of resident execution that nominate the cached
    /// tier, and fields it has then held.
    patience: u16,
    held: u16,
    sampled_lean: bool,
}
impl Residency {
    const FIELDS: u16 = 64;
    /// `lean` is `None` without lean playback. Otherwise it tells whether
    /// the field ran the lean tier, where `external` counts pace-map refills
    /// in place of cache misses. Returns whether the workload is resident.
    fn observe(&mut self, retired: u64, external: u64, lean: Option<bool>) -> bool {
        let tier = lean.unwrap_or(false);
        let switched = std::mem::replace(&mut self.sampled_lean, tier) != tier;
        let Some((a, b)) = self.previous.replace((retired, external)) else {
            return false;
        };
        if switched {
            // The tiers count different events: skip the mixed sample.
            return lean == Some(false);
        }
        let instructions = retired.saturating_sub(a);
        let misses = external.wrapping_sub(b);
        // The direct-mapped pace map refills more often than the four-way
        // cache misses: a looser bound nominates, the cache model confirms.
        let bound = if tier { 32 } else { 64 };
        let useful = instructions >= 128 * 1024 && misses < instructions / bound;
        if lean == Some(false) {
            if useful {
                self.held = self.held.saturating_add(1);
                if self.held >= Self::FIELDS {
                    self.patience = Self::FIELDS;
                }
                return true;
            }
            // The cache model disagreed with the pace map: wait longer each
            // time before nominating again. A light field (a load wait) is
            // no disagreement.
            if self.held < Self::FIELDS && instructions >= 128 * 1024 {
                self.patience = (self.patience.max(Self::FIELDS) * 2).min(4096);
            }
            self.held = 0;
            self.resident = 0;
            return false;
        }
        // Require a sustained run before starting the compiler. On a switch
        // to a memory-bound workload, decline by the next field instead of
        // starting compilation for the newly encountered instruction lines.
        self.resident = if useful {
            self.resident.saturating_add(1)
        } else {
            0
        };
        let patience = if tier {
            self.patience.max(Self::FIELDS)
        } else {
            Self::FIELDS
        };
        if self.resident >= patience {
            self.held = 0;
            return true;
        }
        false
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Fast {
    pub(crate) enabled: bool,
    /// See `Machine::set_lean_cpu`.
    lean: bool,
    /// Lean playback: where each CPU last branched back, and the store
    /// count then.
    lean_loop: [(u32, u64); 2],
    /// The lean tier interprets the running field. Chosen when a field
    /// starts and kept across its Sound yields and holds.
    lean_now: bool,
    residency: Residency,
    /// The master's workload is resident (see `Residency`).
    resident: bool,
    /// Hand resident workloads to the default tier although no generated
    /// code exists, to exercise the hand-over the Wasm build makes.
    #[cfg(test)]
    pub(crate) handover: bool,
    #[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
    regions: Box<graph::Graph>,
    #[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
    use_regions: bool,
    /// Main clock at which each CPU issues its next instruction.
    time: [u64; 2],
    idle: [Option<LoopHead>; 2],
    /// One verified iteration of each CPU's idle loop (see `IdleSkip`).
    /// Boxed: the relaxed scheduler's hot state stays compact.
    #[serde(skip)]
    idle_skip: [Option<Box<IdleSkip>>; 2],
    /// The closing instruction of the last idle direct-tier run touched a
    /// device or on-chip register.
    idle_device: bool,
    /// Each CPU's counted polling loop (see `poll`).
    #[serde(skip)]
    poll: [poll::Poll; 2],
    /// The master's wait for the CD block (see `wait`).
    wait: wait::Wait,
    /// A loop head whose iteration was found unrepeatable twice in a row,
    /// and the count so far: probing it again would only cost a CPU copy
    /// per slice.
    unrepeatable: [Option<(LoopHead, u8)>; 2],
    /// A CPU stopped within its slice for remote Sound: its pending
    /// interrupt check, as when it stopped.
    held_irq_check: [Option<bool>; 2],
    /// The host forwards remote Sound records during a field.
    yields: bool,
    /// A field returned to the host part-way at this main clock: each CPU's
    /// issue time, which may trail the board by up to a slice.
    resume: Option<(u64, [u64; 2])>,
    /// Differential tests compare the direct tier with the ordinary step.
    #[cfg(test)]
    step_only: bool,
    #[cfg(test)]
    direct: u64,
    /// Tests compare with idle iterations executed, and count repeats.
    #[cfg(test)]
    no_idle_repeat: bool,
    #[cfg(test)]
    idle_repeats: u64,
    /// Tests compare with counted iterations executed, and count those
    /// applied without executing them.
    #[cfg(test)]
    no_poll_repeat: bool,
    #[cfg(test)]
    poll_repeats: u64,
}

/// Architectural state at a short loop head. Devices do not change within
/// a slice, so an iteration that writes nothing and returns to an identical
/// state repeats until the next device update.
#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct LoopHead {
    pc: u32,
    r: [u32; 16],
    sr: u32,
    gbr: u32,
    pr: u32,
    mach: u32,
    macl: u32,
    writes: u64,
}
impl LoopHead {
    fn capture(cpu: &Cpu, writes: u64) -> Self {
        let s = cpu.state();
        Self {
            pc: s.pc,
            r: s.r,
            sr: s.sr,
            gbr: s.gbr,
            pr: s.pr,
            mach: s.mach,
            macl: s.macl,
            writes,
        }
    }
}

/// A CPU at its idle loop's head before the direct tier runs.
struct IdleProbe {
    cpu: Cpu,
    time: u64,
    head: LoopHead,
    bus: crate::bus::IdleBus,
}

/// An idle loop's iteration that touched no device, on-chip register or
/// external bus: its instruction fetches and reads hit the CPU's cache, which
/// only the CPU itself can change. Each later slice would retire the same
/// iteration from the same state and stop at the loop head again, so it is
/// applied without executing it, while no interrupt or other event intervenes.
#[derive(Clone)]
struct IdleSkip {
    head: LoopHead,
    /// The whole CPU and its bus state at the loop head after the iteration:
    /// a repeat requires the same state, so state that only an executed
    /// iteration would normalize (after exact steps, an interrupt or an
    /// ordinary step) is never carried past it.
    cpu: Cpu,
    bus: crate::bus::IdleBus,
    instructions: u64,
    /// SH-2 clocks of the iteration.
    cpu_clocks: u64,
    /// Main clocks from the iteration's start to the issue of its closing
    /// branch. The direct tier then stops the CPU at the slice end.
    issue: u64,
}

impl Fast {
    pub(crate) fn between_fields(&self) -> bool {
        self.resume.is_none() && self.held_irq_check == [None, None]
    }
    /// A restored wait for the CD block is one this build could have left
    /// at `clocks` of the main clock, and whether it records an iteration
    /// (see `Bus::wait_log_valid`).
    pub(crate) fn wait_state_valid(&self, clocks: u64) -> Option<bool> {
        self.wait.state_valid(clocks).then(|| self.wait.tracking())
    }

    pub(crate) fn reset(&mut self) {
        #[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
        {
            self.use_regions = false;
        }
        self.resident = false;
        self.residency = Residency::default();
        self.idle = [None; 2];
        self.idle_skip = [const { None }; 2];
        self.unrepeatable = [None; 2];
        self.poll.iter_mut().for_each(poll::Poll::clear);
        self.wait = wait::Wait::default();
        self.held_irq_check = [None; 2];
        self.resume = None;
    }
}

impl Machine {
    /// Select relaxed-timing playback. Changing the mode takes effect at the
    /// next field; the exact scheduler remains the default.
    pub fn set_fast_mode(&mut self, enabled: bool) {
        self.fast.enabled = enabled;
        self.bus.set_fast_video(enabled);
    }
    pub fn fast_mode(&self) -> bool {
        self.fast.enabled
    }
    /// Relaxed playback only: run the SH-2s with architectural results and
    /// execution states alone. Cache, bus-wait, prefetch, load-use and
    /// multiplier timing are not modelled, so guest code runs faster than on
    /// hardware and timing-sensitive titles can misbehave.
    pub fn set_lean_cpu(&mut self, enabled: bool) {
        self.fast.lean = enabled;
    }
    pub fn lean_cpu(&self) -> bool {
        self.fast.lean
    }
    /// The lean tier interprets the running relaxed field.
    pub(crate) fn lean_tier(&self) -> bool {
        self.fast.lean_now
    }
    /// Lean playback gives a resident workload to the cache-model tier.
    /// A host whose compiler failed stays lean from the next field on. The
    /// interpreter forced for differential checks follows the same tiers
    /// as generated code would.
    fn hands_over(&self) -> bool {
        #[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
        let host = self.fast.regions.available();
        #[cfg(not(all(target_arch = "wasm32", feature = "sound-worker")))]
        let host = false;
        #[cfg(test)]
        let host = host || self.fast.handover;
        host
    }

    /// The exact scheduler can leave an instruction between bus phases.
    /// Switch only at a completed architectural boundary.
    pub(crate) fn fast_ready(&self) -> bool {
        self.fast.enabled
            && self.fault.is_none()
            && self.cpu_boundary.iter().all(Option::is_none)
            && self.cached_issue.iter().all(Option::is_none)
            && self.bus.fast_bus_idle()
    }

    pub(crate) fn advance_frame_fast(&mut self, target: u64) -> Result<(), MachineError> {
        loop {
            match self.advance_frame_fast_part(target)? {
                FieldProgress::Done => return Ok(()),
                FieldProgress::Yield => (),
                // No owner answers here: recompute the interval locally.
                #[cfg(any(test, feature = "sound-worker"))]
                FieldProgress::Hold => self.bus.settle_remote_sound(),
                #[cfg(not(any(test, feature = "sound-worker")))]
                FieldProgress::Hold => unreachable!("no remote Sound"),
            }
        }
    }

    /// Run the relaxed field until it completes or remote Sound needs the
    /// host. Returning within a slice resumes from the same state.
    pub(crate) fn advance_frame_fast_part(
        &mut self,
        target: u64,
    ) -> Result<FieldProgress, MachineError> {
        // The exact scheduler (debugger steps) may have run since the last
        // relaxed field; resume from its CPU readiness.
        let now = self.bus.main_clocks;
        let resumed = matches!(self.fast.resume, Some((at, _)) if at == now);
        self.fast.time = match self.fast.resume.take() {
            Some((at, time)) if at == now => time,
            _ => [self.cpu_ready[0].max(now), self.cpu_ready[1].max(now)],
        };
        self.bus.set_fast_running(true);
        if !resumed {
            // Generated code runs over the cache model, so a resident
            // workload leaves the lean tier for it.
            // Generated code makes no break comparison: while one is
            // armed, the lean tier keeps the workload. One that the tier
            // cannot run under, or a pending break, leaves every
            // instruction to the ordinary step, which is timed over the
            // cache model.
            let lean = self.fast.lean
                && self.bus.lean_tier_available()
                && !(self.fast.resident
                    && self.hands_over()
                    && self.bus.relaxed_tier_allowed(Processor::Master));
            if std::mem::replace(&mut self.fast.lean_now, lean) != lean {
                // Loop heads and learned idle iterations carry a tier's
                // clocks.
                self.fast.idle = [None; 2];
                self.fast.idle_skip = [const { None }; 2];
                self.fast.unrepeatable = [None; 2];
                self.fast.poll.iter_mut().for_each(poll::Poll::clear);
                self.wait_release();
            }
        }
        // A reset rebuilt the caches, or the exact scheduler restored them.
        self.bus.set_lean(self.fast.lean_now);
        let result = self.run_fast_fields(target);
        if let Ok(progress @ (FieldProgress::Yield | FieldProgress::Hold)) = result {
            // A host can drain video before resuming the field. Attach the
            // pending VDP1 front changes while their quiet advance is held.
            #[cfg(any(test, feature = "video-worker"))]
            self.bus.settle_video_front();
            // The field continues: keep the relaxed bus state and each
            // CPU's issue time, which may trail the board.
            self.fast.resume = Some((self.bus.main_clocks, self.fast.time));
            return Ok(progress);
        }
        // A remote sound yield is not a field boundary. Observe only
        // complete windows and never alter the device or CPU deadline.
        let external = if self.fast.lean_now {
            self.bus.lean_refills()
        } else {
            self.bus.cpu_external_accesses[0].get()
        };
        self.fast.resident = self.fast.residency.observe(
            self.cpu.state().instructions,
            external,
            self.fast.lean.then_some(self.fast.lean_now),
        );
        #[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
        {
            self.fast.use_regions = self.fast.resident && self.fast.regions.usable();
        }
        self.end_fast_run();
        result
    }

    fn end_fast_run(&mut self) {
        self.bus.set_fast_running(false);
        // Front changes are marked only while a relaxed field runs.
        #[cfg(any(test, feature = "video-worker"))]
        self.bus.settle_video_front();
        self.cpu_ready = [
            self.fast.time[0].max(self.bus.main_clocks),
            self.fast.time[1].max(self.bus.main_clocks),
        ];
        #[cfg(any(test, feature = "video-worker"))]
        self.bus.drain_video_journal();
    }

    /// The exact scheduler is about to run: finish a part-way relaxed field
    /// as at a field end, and take Sound back from a remote owner.
    pub(crate) fn enter_exact(&mut self) {
        self.wait_release();
        if self.fast.resume.take().is_some() {
            self.end_fast_run();
        }
        // The exact scheduler models the cache.
        self.bus.set_lean(false);
        #[cfg(any(test, feature = "sound-worker"))]
        self.bus.settle_remote_sound();
    }

    fn run_fast_fields(&mut self, target: u64) -> Result<FieldProgress, MachineError> {
        while self.frames() < target {
            #[cfg(any(test, feature = "sound-worker"))]
            if self.fast.yields {
                // Only a host that forwards records hands Sound off.
                self.bus.admit_remote_sound();
                if self.bus.remote_sound_full() {
                    return Ok(FieldProgress::Hold);
                }
                if self.bus.remote_sound_frontier(false) {
                    return Ok(FieldProgress::Yield);
                }
            }
            let end = self.bus.main_clocks + u64::from(self.bus.fast_main_span(SLICE));
            self.fast_run_cpu(Processor::Master, end)?;
            #[cfg(any(test, feature = "sound-worker"))]
            if self.bus.take_remote_sound_hold() {
                return Ok(FieldProgress::Hold);
            }
            // The master stops after strobing the slave's input capture:
            // the slave catches up and can answer before a second strobe
            // within the slice, which one pending capture flag would merge.
            while self.bus.take_slave_strobe() {
                if self.bus.slave_enabled {
                    let at = self.fast.time[0].min(end);
                    self.fast_run_cpu(Processor::Slave, at)?;
                    #[cfg(any(test, feature = "sound-worker"))]
                    if self.bus.take_remote_sound_hold() {
                        // Resume the catch-up: the master returns at once.
                        self.bus.keep_slave_strobe();
                        return Ok(FieldProgress::Hold);
                    }
                }
                self.fast_run_cpu(Processor::Master, end)?;
                #[cfg(any(test, feature = "sound-worker"))]
                if self.bus.take_remote_sound_hold() {
                    return Ok(FieldProgress::Hold);
                }
            }
            if self.bus.slave_enabled {
                self.fast_run_cpu(Processor::Slave, end)?;
                #[cfg(any(test, feature = "sound-worker"))]
                if self.bus.take_remote_sound_hold() {
                    return Ok(FieldProgress::Hold);
                }
            }
            // Devices follow the CPUs over the same interval.
            let slave_was = self.bus.slave_enabled;
            let command = self.bus.fast_advance(SLICE).map_err(MachineError::Scu)?;
            self.clocks += u64::from(SLICE);
            self.complete_hardware_boundary(command)?;
            let now = self.bus.main_clocks;
            if self.bus.slave_enabled && !slave_was {
                self.fast.time[1] = now;
            }
            // A clock change or reset can rewind no CPU behind the board.
            for time in &mut self.fast.time {
                *time = (*time).max(now.saturating_sub(u64::from(self.bus.fast_main_span(SLICE))));
            }
        }
        #[cfg(any(test, feature = "sound-worker"))]
        self.bus.remote_sound_frontier(true);
        Ok(FieldProgress::Done)
    }

    fn fast_run_cpu(&mut self, processor: Processor, end: u64) -> Result<(), MachineError> {
        let i = processor as usize;
        self.bus.set_fast_issuer(processor);
        let slave = processor == Processor::Slave;
        let wrap = |error: CpuError| {
            if slave {
                MachineError::SlaveCpu(error)
            } else {
                MachineError::Cpu(error)
            }
        };
        let mut check_irq = self.fast.held_irq_check[i].take().unwrap_or(true);
        // Only a slice's first run of the direct tier can repeat an idle
        // iteration: anything earlier in the slice changed the CPU.
        let mut first = true;
        while self.fast.time[i] < end {
            if !slave && self.bus.slave_strobed() {
                return Ok(());
            }
            if !slave && self.fast.lean_now && self.wait_hold(end) {
                return Ok(());
            }
            if self.bus.cpu_reset_active(processor) {
                self.bus.hold_cpu_reset(processor);
                self.cpu_reset_vectors[i] = None;
                *self.fast_cpu(processor) = Cpu::default();
                self.fast.time[i] = end;
                return Ok(());
            }
            if let Some(reset) = self.cpu_reset_vectors[i].take() {
                let memory = self.bus.for_cpu(processor);
                let cpu = match reset {
                    onchip::ResetRequest::PowerOn => Cpu::power_on(&memory),
                    onchip::ResetRequest::Manual => Cpu::manual_reset(&memory),
                }
                .map_err(|source| wrap(CpuError::Bus { pc: 0, source }))?;
                *self.fast_cpu(processor) = cpu;
                continue;
            }
            if !self.bus.nmi_ready(processor) {
                // Software standby: only NMI (after WDT settling) resumes.
                self.fast.time[i] = end;
                return Ok(());
            }
            self.bus.set_fast_cpu_time(processor, self.fast.time[i]);
            if !slave && self.nmi_pending {
                let mut memory = self.bus.for_cpu(processor);
                if self.cpu.accept_nmi(&mut memory).map_err(wrap)? {
                    self.nmi_pending = false;
                    self.nmi_detected = None;
                    self.fast.time[i] += 1;
                    continue;
                }
            }
            if check_irq {
                check_irq = false;
                if let Some(irq) = self.bus.fast_interrupt(processor) {
                    let mask = (self.fast_cpu(processor).state().sr >> 4) & 15;
                    if u32::from(irq.level) > mask {
                        self.bus.begin_fast_vector(irq);
                        let (cpu, bus) = if slave {
                            (&mut self.slave, &mut self.bus)
                        } else {
                            (&mut self.cpu, &mut self.bus)
                        };
                        let result = cpu.accept_interrupt(
                            &mut bus.for_cpu(processor),
                            irq.level,
                            irq.vector,
                        );
                        self.bus.end_fast_vector();
                        first = false;
                        if result.map_err(wrap)? {
                            self.fast.idle[i] = None;
                            let clocks = self.fast_cpu(processor).last_clocks();
                            self.fast.time[i] += u64::from(self.fast_delay(processor, clocks));
                            continue;
                        }
                        // Entry is deferred (delay slot); retry after the next instruction.
                        check_irq = true;
                    }
                }
            }
            if self.bus.scu.dma_pending() || self.bus.fast_dmac_holds_bus(processor) {
                // SCU DMA owns the board bus, and the CPU's own block DMAC
                // keeps it; CPU external cycles wait for them.
                self.fast.time[i] = end;
                return Ok(());
            }
            let status = self.fast_cpu(processor).state().status.clone();
            match status {
                CpuStatus::Running => (),
                CpuStatus::Sleeping | CpuStatus::Reset | CpuStatus::Halted => {
                    self.fast.time[i] = end;
                    return Ok(());
                }
                CpuStatus::Faulted(error) => return Err(wrap(error)),
            }
            // A deferred IRQ or NMI is retried after the next instruction.
            let deferred = check_irq || (!slave && self.nmi_pending);
            let probe = if first && !deferred {
                if self.repeat_idle(processor, end) {
                    return Ok(());
                }
                self.idle_probe(processor)
            } else {
                None
            };
            #[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
            let compiled = self.fast.use_regions
                && !self.fast.lean_now
                && first
                && !slave
                && !deferred
                && probe.is_none()
                && end - self.fast.time[i] >= 60;
            first = false;
            #[cfg(not(all(target_arch = "wasm32", feature = "sound-worker")))]
            let outcome = self.fast_relaxed_run(processor, end, deferred);
            #[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
            let outcome = if compiled && self.bus.relaxed_tier_allowed(processor) {
                self.graph_slice(end)
            } else {
                self.fast_relaxed_run(processor, end, deferred)
            };
            if let (Relaxed::Idle, Some(probe)) = (&outcome, probe) {
                self.learn_idle(processor, probe);
            }
            #[cfg(any(test, feature = "sound-worker"))]
            if self.bus.remote_sound_held() {
                // The declined instruction issues after the host returns
                // canonical Sound, as if this run had continued.
                self.fast.held_irq_check[i] = Some(check_irq);
                return Ok(());
            }
            match outcome {
                Relaxed::Idle => return Ok(()),
                Relaxed::Retired => continue,
                Relaxed::Fault(error) => return Err(wrap(error)),
                Relaxed::Declined => (),
            }
            let (cpu, bus) = if slave {
                (&mut self.slave, &mut self.bus)
            } else {
                (&mut self.cpu, &mut self.bus)
            };
            first = false;
            let (pc, sr) = (cpu.state().pc, cpu.state().sr);
            let result = cpu.step(&mut bus.for_cpu(processor));
            let clocks = cpu.last_clocks();
            let (next, next_sr) = (cpu.state().pc, cpu.state().sr);
            // Lowering the mask (RTE, LDC) can admit a pending request.
            check_irq |= next_sr & 0xF0 < sr & 0xF0;
            if next < pc && pc - next <= LOOP_SPAN {
                let head = LoopHead::capture(cpu, bus.fast_writes());
                if self.fast.idle[i] == Some(head) {
                    result.map_err(wrap)?;
                    self.fast.time[i] = end;
                    return Ok(());
                }
                self.fast.idle[i] = Some(head);
            }
            result.map_err(wrap)?;
            self.fast.time[i] += u64::from(self.fast_delay(processor, clocks));
        }
        Ok(())
    }

    /// The CPU stands at its idle loop's head: record the state an iteration
    /// starts from.
    #[inline(never)]
    fn idle_probe(&self, processor: Processor) -> Option<IdleProbe> {
        let i = processor as usize;
        let cpu = if processor == Processor::Slave {
            &self.slave
        } else {
            &self.cpu
        };
        // Every slice reaches here: reject a CPU away from its idle head
        // before copying any state.
        if self.fast.idle[i].is_none_or(|head| head.pc != cpu.state().pc)
            || !self.bus.direct_tier_armed(processor)
        {
            return None;
        }
        let head = LoopHead::capture(cpu, self.bus.fast_writes());
        if self.fast.unrepeatable[i].is_some_and(|(at, failures)| at == head && failures >= 2) {
            return None;
        }
        (self.fast.idle[i] == Some(head)).then(|| IdleProbe {
            cpu: cpu.clone(),
            time: self.fast.time[i],
            head,
            bus: self.bus.idle_probe(processor),
        })
    }

    /// The direct tier retired one iteration from `probe` and stopped at the
    /// same head: keep it if repeating its counters reproduces the CPU
    /// exactly and it left the bus as it found it.
    #[inline(never)]
    fn learn_idle(&mut self, processor: Processor, probe: IdleProbe) {
        let i = processor as usize;
        let cpu = if processor == Processor::Slave {
            &self.slave
        } else {
            &self.cpu
        };
        let instructions = cpu.state().instructions - probe.cpu.state().instructions;
        let cpu_clocks = cpu.retired_clocks() - probe.cpu.retired_clocks();
        let mut predicted = probe.cpu;
        predicted.repeat_idle_iteration(instructions, cpu_clocks);
        // Only the closing instruction of a run can touch a device (the run
        // stops after one): such an iteration is not repeatable.
        let repeatable = instructions != 0
            && !self.fast.idle_device
            && predicted == *cpu
            && self.fast.idle[i] == Some(probe.head)
            && self.bus.idle_probe(processor) == probe.bus;
        self.fast.unrepeatable[i] = if repeatable {
            None
        } else {
            let failures = match self.fast.unrepeatable[i] {
                Some((at, failures)) if at == probe.head => failures.saturating_add(1),
                _ => 1,
            };
            Some((probe.head, failures))
        };
        self.fast.idle_skip[i] = repeatable.then(|| {
            Box::new(IdleSkip {
                head: probe.head,
                cpu: cpu.clone(),
                bus: probe.bus,
                instructions,
                cpu_clocks,
                issue: self.bus.fast_cpu_time(processor) - probe.time,
            })
        });
    }

    /// Apply the CPU's verified idle iteration for this slice instead of
    /// executing it, if the CPU still stands at that loop's head and the
    /// iteration reaches its closing branch before `end`, as the direct tier
    /// would retire it; the CPU then idles to `end`.
    #[inline(never)]
    fn repeat_idle(&mut self, processor: Processor, end: u64) -> bool {
        let i = processor as usize;
        let Some(skip) = self.fast.idle_skip[i].as_mut() else {
            return false;
        };
        #[cfg(test)]
        if self.fast.step_only || self.fast.no_idle_repeat {
            return false;
        }
        let time = self.fast.time[i];
        if time + skip.issue >= end {
            return false;
        }
        let writes = self.bus.fast_writes();
        let cpu = if processor == Processor::Slave {
            &mut self.slave
        } else {
            &mut self.cpu
        };
        if !self.bus.direct_tier_armed(processor)
            || self.fast.idle[i] != Some(skip.head)
            || LoopHead::capture(cpu, writes) != skip.head
            || *cpu != skip.cpu
            || self.bus.idle_probe(processor) != skip.bus
        {
            self.fast.idle_skip[i] = None;
            return false;
        }
        cpu.repeat_idle_iteration(skip.instructions, skip.cpu_clocks);
        skip.cpu
            .repeat_idle_iteration(skip.instructions, skip.cpu_clocks);
        self.bus
            .count_cached_instructions(processor, skip.instructions);
        self.bus.set_fast_cpu_time(processor, time + skip.issue);
        self.fast.time[i] = end;
        #[cfg(test)]
        {
            self.fast.idle_repeats += 1;
            // The repeated iteration's instructions count as directly issued.
            self.fast.direct += skip.instructions;
        }
        true
    }

    /// Retire directly issued instructions until one needs the ordinary step,
    /// with the same per-instruction delay and idle-loop rule. A `single`
    /// run returns after one instruction.
    fn fast_relaxed_run(&mut self, processor: Processor, end: u64, single: bool) -> Relaxed {
        #[cfg(test)]
        if self.fast.step_only {
            return Relaxed::Declined;
        }
        // A title can leave a data break armed on addresses its program
        // never reaches. The tier still runs: an operand that meets the
        // comparison declines to the ordinary step.
        let Some(changed) = self.bus.arm_direct_tier(processor) else {
            return Relaxed::Declined;
        };
        if changed {
            // An idle or counted iteration is repeated without making its
            // reads: one learned under other comparisons may hold a read
            // that these would stop.
            let i = processor as usize;
            self.fast.idle_skip[i] = None;
            self.fast.unrepeatable[i] = None;
            self.fast.poll[i].clear();
        }
        // One copy of the run loop a tier: each inlines its own step.
        if self.fast.lean_now && self.bus.lean_allowed(processor) {
            self.fast_tier_run::<true>(processor, end, single)
        } else {
            self.fast_tier_run::<false>(processor, end, single)
        }
    }
    #[inline(never)]
    fn fast_tier_run<const LEAN: bool>(
        &mut self,
        processor: Processor,
        end: u64,
        single: bool,
    ) -> Relaxed {
        let i = processor as usize;
        let cpu = if processor == Processor::Slave {
            &mut self.slave
        } else {
            &mut self.cpu
        };
        let lean = LEAN;
        let mut bus = self.bus.for_cpu(processor);
        let time = &mut self.fast.time[i];
        let mut retired = 0;
        let mut outcome = Relaxed::Retired;
        if lean {
            cpu.enter_lean(&mut bus);
        }
        #[cfg(test)]
        let poll = lean && !single && !self.fast.no_poll_repeat;
        #[cfg(not(test))]
        let poll = lean && !single;
        // A traced iteration runs one instruction a run, so that this
        // loop does not ask every instruction whether a trace is running.
        let mut single = single;
        if self.fast.poll[i].tracing() {
            bus.set_fast_time(*time);
            single |= self.fast.poll[i].observe(cpu, &bus, cpu.state().pc);
        }
        loop {
            bus.set_fast_time(*time);
            let pc = cpu.state().pc;
            let step = if LEAN {
                cpu.step_lean(&mut bus)
            } else {
                cpu.step_relaxed(&mut bus)
            };
            let (states, device) = match step {
                None => {
                    self.fast.poll[i].decline();
                    break;
                }
                Some(Ok(retired)) => retired,
                Some(Err(error)) => {
                    outcome = Relaxed::Fault(error);
                    break;
                }
            };
            retired += 1;
            let next = cpu.state().pc;
            if next < pc && pc - next <= LOOP_SPAN {
                let writes = bus.fast_writes();
                // A loop that stores every iteration (a copy or fill) can
                // never repeat a head: lean playback records only where it
                // branched and compares full heads from the next iteration.
                if lean
                    && !matches!(&self.fast.idle[i], Some(head) if head.pc == next && head.writes == writes)
                    && self.fast.lean_loop[i] != (next, writes)
                {
                    self.fast.lean_loop[i] = (next, writes);
                    self.fast.idle[i] = None;
                    // A known counted loop is applied from its first head.
                    if poll && !device && self.fast.poll[i].knows(next) {
                        let _repeats = Self::poll_head(
                            &mut self.fast.poll[i],
                            &mut self.fast.idle[i],
                            cpu,
                            &bus,
                            true,
                            states,
                            time,
                            end,
                        );
                        single |= self.fast.poll[i].tracing();
                        #[cfg(test)]
                        {
                            self.fast.poll_repeats += _repeats;
                        }
                    }
                    *time += u64::from(bus.main_delay(states.min(MAX_STATES)).min(MAX_DELAY));
                    if single || device || *time >= end {
                        break;
                    }
                    continue;
                }
                let head = LoopHead::capture(cpu, writes);
                if self.fast.idle[i] == Some(head) {
                    // A device access stops the run after it, so only this
                    // closing instruction of an idle run can have made one.
                    self.fast.idle_device = device;
                    // As the ordinary step: the idle branch's bus clocks are
                    // charged to the next instruction.
                    outcome = Relaxed::Idle;
                    break;
                }
                // The closing branch of a counted polling loop reaches no
                // device, so the bus is as every iteration leaves it.
                if poll && !device {
                    let _repeats = Self::poll_head(
                        &mut self.fast.poll[i],
                        &mut self.fast.idle[i],
                        cpu,
                        &bus,
                        false,
                        states,
                        time,
                        end,
                    );
                    single |= self.fast.poll[i].tracing();
                    #[cfg(test)]
                    {
                        self.fast.poll_repeats += _repeats;
                    }
                } else {
                    self.fast.idle[i] = Some(head);
                }
            }
            *time += u64::from(bus.main_delay(states.min(MAX_STATES)).min(MAX_DELAY));
            // A device or on-chip access can start DMA, a reset or a
            // peripheral hold, which the ordinary loop checks before the
            // next instruction.
            if single || device || *time >= end {
                break;
            }
        }
        if retired == 0 && !matches!(outcome, Relaxed::Fault(_)) {
            return Relaxed::Declined;
        }
        #[cfg(test)]
        {
            self.fast.direct += retired;
        }
        if matches!(outcome, Relaxed::Idle) {
            *time = end;
        }
        outcome
    }

    /// The lean tier branched back to a loop head, by an instruction of
    /// `states` whose delay is not yet in `time`: apply the iterations of a
    /// known counted polling loop that the slice still holds, or learn the
    /// loop. The idle record is left as executing the iterations leaves
    /// it, which at a `fresh` head (one that follows another loop) records
    /// nothing. Returns the iterations applied. Kept out of the run loop,
    /// which is the hottest code in playback.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn poll_head(
        poll: &mut poll::Poll,
        idle: &mut Option<LoopHead>,
        cpu: &mut Cpu,
        bus: &crate::bus::CpuBus,
        fresh: bool,
        states: u32,
        time: &mut u64,
        end: u64,
    ) -> u64 {
        let writes = bus.fast_writes();
        let mut head = LoopHead::capture(cpu, writes);
        let previous = idle.as_ref().filter(|idle| idle.pc == head.pc);
        let repeats = poll.arrive(cpu, bus, previous, &head, states, time, end);
        if repeats != 0 {
            bus.set_fast_time(*time);
            head = LoopHead::capture(cpu, writes);
        }
        if !fresh || repeats != 0 {
            *idle = Some(head);
        }
        repeats
    }

    /// Instruction states plus accumulated bus waits. Without a clock domain,
    /// the interpreter's multiplier/pipeline interlocks are not meaningful, and
    /// waits recorded by device DMA are not this instruction's; bound both.
    fn fast_delay(&mut self, processor: Processor, states: u32) -> u32 {
        self.bus
            .cpu_main_delay(processor, states.min(MAX_STATES))
            .min(MAX_DELAY)
    }

    fn fast_cpu(&mut self, processor: Processor) -> &mut Cpu {
        match processor {
            Processor::Master => &mut self.cpu,
            Processor::Slave => &mut self.slave,
        }
    }
}

mod poll;
#[cfg(test)]
mod poll_tests;
#[cfg(test)]
mod remote_sound_tests;
#[cfg(test)]
mod tier_tests;
mod wait;
#[cfg(test)]
mod wait_tests;
#[cfg(test)]
mod watch_tests;

/// Relaxed playback with Sound on a separate owner (`sound::remote`).
#[cfg(any(test, feature = "sound-worker"))]
impl Machine {
    /// Allow handoffs to a host-run owner. Disabling takes Sound back by
    /// recomputing any remote interval locally.
    pub fn set_remote_sound(&mut self, enabled: bool) {
        if !enabled {
            self.bus.settle_remote_sound();
        }
        self.bus.remote_sound.enabled = enabled;
    }
    /// Sound clocks without Main reads before a handoff, and between the
    /// frontier records a field yields to the host.
    pub fn configure_remote_sound(&mut self, quiet: u64, interval: u64) {
        // A read's own time is never quiet: no handoff before it reissues.
        self.bus.remote_sound.quiet = quiet.max(1);
        self.bus.remote_sound.interval = interval.max(1);
    }
    /// Advance the current field until it completes, records are ready for
    /// the owner, or a CPU read needs canonical Sound at `remote_sound_time`.
    pub fn advance_remote_sound_field(&mut self) -> Result<FieldProgress, MachineError> {
        if let Some(error) = &self.fault {
            return Err(error.clone());
        }
        if !self.fast_ready() {
            self.enter_exact();
            self.advance_video_field()?;
            return Ok(FieldProgress::Done);
        }
        self.fast.yields = true;
        let result = self.advance_frame_fast_part(self.frames() + 1);
        self.fast.yields = false;
        result.inspect_err(|error| self.fault = Some(error.clone()))
    }
    /// Records for the owner, in order.
    pub fn take_remote_sound_messages(&mut self) -> Vec<u8> {
        self.bus.take_remote_sound_messages()
    }
    /// The Sound time a held read needs, while Sound is remote.
    pub fn remote_sound_time(&self) -> Option<u64> {
        self.bus
            .remote_sound
            .remote
            .then_some(self.bus.remote_sound.time)
    }
    /// Handoffs so far; the owner tags its output with the same count.
    pub fn remote_sound_interval(&self) -> u64 {
        self.bus.remote_sound.stats.handoffs
    }
    pub fn remote_sound_stats(&self) -> crate::bus::RemoteSoundStats {
        self.bus.remote_sound.stats
    }
    /// Output the owner produced during handoff `interval`. Output for an
    /// interval Main has since recomputed or returned is ignored.
    pub fn push_remote_sound_pcm(&mut self, interval: u64, pcm: &[i16]) {
        if interval == self.remote_sound_interval() {
            self.bus.push_remote_sound_pcm(pcm);
        }
    }
    /// The owner's canonical Sound at `remote_sound_time` and its last output.
    pub fn restore_remote_sound(&mut self, pcm: &[i16], packet: &[u8]) -> Result<(), String> {
        self.bus.restore_remote_sound(pcm, packet)
    }
    /// Take Sound back without the owner.
    pub fn settle_remote_sound(&mut self) {
        self.bus.settle_remote_sound();
    }
    /// The host replaced its owner: transfers restart from the beginning.
    pub fn reset_remote_sound(&mut self) {
        self.bus.reset_remote_sound();
    }
    /// Run one field with an in-process owner, as the browser host does.
    pub fn advance_field_with_owner(
        &mut self,
        owner: &mut crate::sound::remote::RemoteOwner,
    ) -> Result<(), MachineError> {
        let transport = |error: String| MachineError::RemoteSound(error);
        loop {
            let progress = self.advance_remote_sound_field()?;
            owner
                .receive(&self.take_remote_sound_messages())
                .map_err(transport)?;
            self.push_remote_sound_pcm(owner.interval(), &owner.take_pcm());
            match progress {
                FieldProgress::Done => return Ok(()),
                FieldProgress::Yield => (),
                FieldProgress::Hold => {
                    let at = self.bus.remote_sound.time;
                    let packet = owner.finish(at).map_err(transport)?;
                    let pcm = owner.take_pcm();
                    self.restore_remote_sound(&pcm, &packet)
                        .map_err(transport)?;
                }
            }
        }
    }
}

#[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
#[path = "graph.rs"]
mod graph;
#[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
impl Machine {
    pub(crate) fn region_probe(&self) -> [u32; 12] {
        self.fast.regions.stats
    }

    pub(crate) fn set_interpreted(&mut self, force: bool) {
        self.fast.regions.interpret_only = force;
        if force {
            self.fast.use_regions = false;
        }
    }

    #[inline(never)]
    fn graph_slice(&mut self, end: u64) -> Relaxed {
        let processor = Processor::Master;
        let mut bus = self.bus.for_cpu(processor);
        let time = &mut self.fast.time[0];
        let n = self
            .fast
            .regions
            .enter(&mut self.cpu, &mut bus, time, end, &mut self.fast.idle[0]);
        if n >> 31 != 0 {
            self.fast.idle_device = false;
            *time = end;
            return Relaxed::Idle;
        }
        if *time >= end {
            return Relaxed::Retired;
        }
        match self.fast_relaxed_run(processor, end, false) {
            Relaxed::Declined if n != 0 => Relaxed::Retired,
            result => result,
        }
    }
}
