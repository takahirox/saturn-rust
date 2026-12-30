//! Resumable SH-2 bus cycles. H §§7.3–7.9, §8.4 and P TAS.B:
//! data is sampled/published at completion, and TAS retains ownership through
//! its write. Replaying an instruction never repeats an already completed I/O.
use super::*;
use std::collections::VecDeque;
#[cfg(test)]
#[path = "bridge_tests.rs"]
mod bridge_tests;
#[cfg(test)]
#[path = "clock_tests.rs"]
mod clock_tests;
#[cfg(test)]
#[path = "cs0_tests.rs"]
mod cs0_tests;
#[cfg(test)]
#[path = "dma_startup_tests.rs"]
mod dma_startup_tests;
#[cfg(test)]
#[path = "dstp_tests.rs"]
mod dstp_tests;
#[cfg(test)]
#[path = "fetch_pipeline_tests.rs"]
mod fetch_pipeline_tests;
#[cfg(test)]
#[path = "fetch_tests.rs"]
mod fetch_tests;
#[cfg(test)]
#[path = "interrupt_tests.rs"]
mod interrupt_tests;
pub(in crate::bus) mod live_write_probe;
#[cfg(test)]
#[path = "load_tests.rs"]
mod load_tests;
#[cfg(test)]
#[path = "monitor_tests.rs"]
mod monitor_tests;
#[cfg(test)]
#[path = "refresh_tests.rs"]
mod refresh_tests;
#[cfg(test)]
#[path = "reset_tests.rs"]
mod reset_tests;
#[cfg(test)]
#[path = "sound_tests.rs"]
mod sound_tests;
#[cfg(test)]
#[path = "store_tests.rs"]
mod store_tests;
mod validation;
#[cfg(test)]
#[path = "vdp1_tests.rs"]
mod vdp1_tests;
#[cfg(test)]
#[path = "video_write_tests.rs"]
mod video_write_tests;
#[cfg(test)]
#[path = "write_buffer_tests.rs"]
mod write_buffer_tests;

#[cfg(test)]
#[path = "vdp2_tests.rs"]
mod vdp2_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Operation {
    ClearNmi,
    InterruptVector(u8, u8), // accepted level, architectural vector
    PipelineWait(u32),
    MemoryAccess(u32, bool, u64), // address, write, earliest MA completion
    Read(u32, usize, bool, bool), // address, width, instruction, TAS
    Write(u32, usize, u32),
    StackWrite(u32, usize, u32),
    DmaRead(u32, bool, bool),
    Sleep,
    BreakPending,
    InstructionBreak(u32, bool),
    AcknowledgeBreak,
    DiscardPrefetch,
    WriteContext(u32, Option<u8>),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Transfer {
    pub(super) address: u32,
    pub(super) width: usize,
    pub(super) write: Option<u32>,
    pub(super) first: bool,
    pub(super) last: bool,
    pub(super) unit_end: u32, // byte/word/longword end, independently of burst end
    pub(super) locked: bool,
    // One of two physical words belonging to an aligned CPU-side longword.
    // UBC external observations describe that longword, not these words.
    pub(super) bridge_read: bool,
    // Retain the CPU-facing longword while publishing its device words.
    pub(super) bridge_write: Option<u32>,
}
/// A buffered SH-2 store is at most one longword, hence at most four
/// physical byte beats. Keep its payload inline through acceptance/drain.
#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct WriteBeats {
    transfers: [Transfer; 4],
    head: usize,
    end: usize,
}
impl WriteBeats {
    fn state_valid(&self) -> bool {
        self.head < self.end
            && self.end <= self.transfers.len()
            && self
                .iter()
                .all(|t| t.write.is_some() && matches!(t.width, 1 | 2 | 4))
    }

    fn len(&self) -> usize {
        self.end - self.head
    }
    fn is_empty(&self) -> bool {
        self.head == self.end
    }
    fn front(&self) -> Option<&Transfer> {
        self.transfers[self.head..self.end].first()
    }
    fn pop_front(&mut self) -> Option<Transfer> {
        let transfer = *self.front()?;
        self.head += 1;
        Some(transfer)
    }
    fn iter(&self) -> std::slice::Iter<'_, Transfer> {
        self.transfers[self.head..self.end].iter()
    }
}
impl FromIterator<Transfer> for WriteBeats {
    fn from_iter<T: IntoIterator<Item = Transfer>>(iter: T) -> Self {
        let mut beats = Self::default();
        for transfer in iter {
            assert!(beats.end < 4, "one buffered store exceeds a longword");
            beats.transfers[beats.end] = transfer;
            beats.end += 1;
        }
        beats
    }
}
#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ClockJournal {
    // An instruction cannot change the board clock between two adjacent
    // operations except by suspending in the journal. Keep a run start only
    // when a newly reached observation sees a different hardware clock.
    phases: Vec<(usize, u64)>,
    observed_through: Option<usize>,
    phase: usize,
}
impl ClockJournal {
    fn state_valid(&self, cursor: usize) -> bool {
        let Some(last) = self.observed_through else {
            return self.phases.is_empty() && self.phase == 0;
        };
        last <= cursor
            && self.phases.len().checked_sub(1) == Some(self.phase)
            && self.phases[self.phase].0 <= last
            && self
                .phases
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0 && pair[0].1 < pair[1].1)
    }

    fn same_shifted(&self, prior: &Self, elapsed: u64) -> bool {
        let Self {
            phases,
            observed_through,
            phase,
        } = self;
        *observed_through == prior.observed_through
            && *phase == prior.phase
            && phases.len() == prior.phases.len()
            && phases
                .iter()
                .zip(&prior.phases)
                .all(|(&(index, at), &(old_index, old_at))| {
                    index == old_index && at == old_at + elapsed
                })
    }

    fn observe(&mut self, operation: usize, now: u64) -> u64 {
        if self.observed_through.is_some_and(|last| operation <= last) {
            while self
                .phases
                .get(self.phase + 1)
                .is_some_and(|&(start, _)| start <= operation)
            {
                self.phase += 1;
            }
            debug_assert!(self.phases[self.phase].0 <= operation);
            return self.phases[self.phase].1;
        }
        self.observed_through = Some(operation);
        if self.phases.last().is_none_or(|&(_, clock)| clock != now) {
            self.phases.push((operation, now));
        }
        self.phase = self.phases.len() - 1;
        now
    }
    fn rewind(&mut self) {
        self.phase = 0;
    }
    fn clear(&mut self) {
        self.phases.clear();
        self.observed_through = None;
        self.phase = 0;
    }
}
fn clocks_until(completes: u64, main: u64) -> u32 {
    // A phase or pipeline wait is at most u32 clocks away when scheduled.
    // A larger forward distance means its completion is already due.
    completes.wrapping_sub(main).try_into().unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PipelineWait {
    requested: u32,
    completes: u64,
}
impl PipelineWait {
    fn new(requested: u32, main: u64) -> Self {
        Self {
            requested,
            completes: main.wrapping_add(u64::from(requested)),
        }
    }

    fn clocks_left(&self, main: u64) -> u32 {
        clocks_until(self.completes, main)
    }

    fn shifted(mut self, elapsed: u64) -> Self {
        self.completes = self.completes.wrapping_add(elapsed);
        self
    }
}

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Journal {
    irq: Option<InterruptRequest>,
    nmi_cleared: bool,
    vector_waiting: Option<(u8, u8)>, // accepted level, architectural vector
    synchronous_stack: bool,
    operations: Vec<(Operation, Result<u32, u32>)>,
    clocks: ClockJournal,
    errors: Vec<BusError>,
    cursor: usize,
    beats: Vec<(Transfer, Result<u32, u32>)>,
    beat_cursor: usize,
    waiting: Option<Transfer>,
    completed: bool,
    pipeline_wait: Option<PipelineWait>,
    operand_completion: Option<u64>,
    pending_write: Option<WriteBeats>,
    write_accepted: bool,
    write_context: (u32, Option<u8>),
    current_operation: Option<Operation>,
    #[serde(skip)]
    replay: Replay,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Replay {
    #[default]
    Live,
    Checking,
    Mismatch,
}
impl Journal {
    fn state_valid(&self) -> bool {
        let valid_result = |r: &Result<u32, u32>| {
            r.as_ref()
                .err()
                .is_none_or(|&i| (i as usize) < self.errors.len())
        };
        self.cursor <= self.operations.len()
            && !self.synchronous_stack
            && !self.errors.contains(&BusError::Pending)
            && self.clocks.state_valid(self.cursor)
            && self.operations.iter().all(|(op, r)| match op {
                Operation::Read(..)
                | Operation::DmaRead(..)
                | Operation::Write(..)
                | Operation::StackWrite(..) => valid_result(r),
                Operation::BreakPending
                | Operation::InstructionBreak(..)
                | Operation::MemoryAccess(..) => matches!(r, Ok(0..=1)),
                Operation::InterruptVector(..) => matches!(r, Ok(0..=255)),
                _ => *r == Ok(0),
            })
            && self
                .beats
                .iter()
                .all(|(t, r)| matches!(t.width, 1 | 2 | 4) && valid_result(r))
            && self.waiting.is_none_or(|t| matches!(t.width, 1 | 2 | 4))
            && self
                .pending_write
                .as_ref()
                .is_none_or(WriteBeats::state_valid)
    }

    fn clone_into_storage(&self, mut storage: Self) -> Self {
        let Self {
            irq,
            nmi_cleared,
            vector_waiting,
            synchronous_stack,
            operations,
            clocks,
            errors,
            cursor,
            beats,
            beat_cursor,
            waiting,
            completed,
            pipeline_wait,
            operand_completion,
            pending_write,
            write_accepted,
            write_context,
            current_operation,
            replay,
        } = self;
        let ClockJournal {
            phases,
            observed_through,
            phase,
        } = clocks;
        storage.operations.clone_from(operations);
        storage.clocks.phases.clone_from(phases);
        storage.errors.clone_from(errors);
        storage.beats.clone_from(beats);
        Self {
            irq: *irq,
            nmi_cleared: *nmi_cleared,
            vector_waiting: *vector_waiting,
            synchronous_stack: *synchronous_stack,
            operations: storage.operations,
            clocks: ClockJournal {
                phases: storage.clocks.phases,
                observed_through: *observed_through,
                phase: *phase,
            },
            errors: storage.errors,
            cursor: *cursor,
            beats: storage.beats,
            beat_cursor: *beat_cursor,
            waiting: *waiting,
            completed: *completed,
            pipeline_wait: *pipeline_wait,
            operand_completion: *operand_completion,
            pending_write: pending_write.clone(),
            write_accepted: *write_accepted,
            write_context: *write_context,
            current_operation: *current_operation,
            replay: *replay,
        }
    }

    #[inline]
    fn replay_operation(&mut self, op: Operation) -> Option<Result<u32, BusError>> {
        if let Some(&(recorded, result)) = self.operations.get(self.cursor) {
            if op != recorded {
                assert!(
                    self.replay != Replay::Live,
                    "instruction replay changed its bus sequence"
                );
                self.replay = Replay::Mismatch;
                return Some(Ok(0));
            }
            self.cursor += 1;
            return Some(self.resolve_result(result));
        }
        if self.replay != Replay::Live
            && (self.replay == Replay::Mismatch || self.current_operation != Some(op))
        {
            // Some local operations are infallible. Return a neutral result
            // and keep the mismatch sticky until the probe exits.
            self.replay = Replay::Mismatch;
            return Some(Ok(0));
        }
        self.beat_cursor = 0;
        self.current_operation = Some(op);
        None
    }

    #[inline]
    fn retain_operation(&mut self, op: Operation, result: Result<u32, BusError>) {
        let retained = self.retain_result(result);
        self.operations.push((op, retained));
        self.cursor += 1;
        self.beats.clear();
    }

    fn same_shifted(&self, prior: &Self, elapsed: u64) -> bool {
        // Name every field: future journal state cannot silently escape proof
        // matching. Timestamp translation does not need cloned vectors.
        let Self {
            irq,
            nmi_cleared,
            vector_waiting,
            synchronous_stack,
            operations,
            clocks,
            errors,
            cursor,
            beats,
            beat_cursor,
            waiting,
            completed,
            pipeline_wait,
            operand_completion,
            pending_write,
            write_accepted,
            write_context,
            current_operation,
            replay,
        } = self;
        debug_assert!(*replay == Replay::Live);
        let shifted = |op| match op {
            Operation::MemoryAccess(address, write, at) => {
                Operation::MemoryAccess(address, write, at + elapsed)
            }
            other => other,
        };
        (
            irq,
            nmi_cleared,
            vector_waiting,
            synchronous_stack,
            errors,
            cursor,
            beats,
        ) == (
            &prior.irq,
            &prior.nmi_cleared,
            &prior.vector_waiting,
            &prior.synchronous_stack,
            &prior.errors,
            &prior.cursor,
            &prior.beats,
        ) && (
            beat_cursor,
            waiting,
            completed,
            pipeline_wait,
            pending_write,
            write_accepted,
            write_context,
        ) == (
            &prior.beat_cursor,
            &prior.waiting,
            &prior.completed,
            &prior.pipeline_wait.map(|wait| wait.shifted(elapsed)),
            &prior.pending_write,
            &prior.write_accepted,
            &prior.write_context,
        ) && *operand_completion == prior.operand_completion.map(|at| at + elapsed)
            && *current_operation == prior.current_operation.map(shifted)
            && clocks.same_shifted(&prior.clocks, elapsed)
            && operations.len() == prior.operations.len()
            && operations
                .iter()
                .zip(&prior.operations)
                .all(|((op, result), (old, old_result))| {
                    *op == shifted(*old) && result == old_result
                })
    }

    fn schedule_beat(&mut self, transfer: Transfer) -> Result<u32, BusError> {
        if let Some(&(recorded, result)) = self.beats.get(self.beat_cursor) {
            if transfer != recorded {
                assert!(
                    self.replay != Replay::Live,
                    "instruction replay changed its physical bus sequence"
                );
                self.replay = Replay::Mismatch;
                return Err(BusError::Pending);
            }
            self.beat_cursor += 1;
            return self.resolve_result(result);
        }
        self.waiting = Some(transfer);
        Err(BusError::Pending)
    }

    // Normal replay records carry four-byte values or indices. Keep the large
    // device diagnostic only on the exceptional path, without changing BusError.
    fn retain_result(&mut self, result: Result<u32, BusError>) -> Result<u32, u32> {
        result.map_err(|error| {
            let index = self.errors.len() as u32;
            self.errors.push(error);
            index
        })
    }
    fn resolve_result(&self, result: Result<u32, u32>) -> Result<u32, BusError> {
        result.map_err(|index| self.errors[index as usize])
    }
}
#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Owner {
    Vector(Processor, u8),
    Cpu(Processor),
    Dmac(Processor),
    Scu,
    Refresh,
    ResetDrain(Processor),
    WriteAccept(Processor, bool), // processor, DMAC
    WriteBuffer(Processor, bool),
    /// The rest of a DMAC unit that lean playback took whole: its beats
    /// are made, the external bus stays occupied until they would end.
    DmacUnit(Processor),
}
#[derive(Clone)]
#[cfg_attr(test, derive(PartialEq))]
#[derive(serde::Serialize, serde::Deserialize)]
struct BufferedWrite {
    dmac: bool,
    beats: WriteBeats,
    context: (u32, Option<u8>),
}
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Active {
    owner: Owner,
    transfer: Transfer,
    completes: u64,
}
impl Active {
    pub(super) fn clocks_left(&self, clock: u64) -> u32 {
        clocks_until(self.completes, clock)
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
struct ScuUnit {
    cycle: crate::scu::DmaCycle,
    width: usize,
    offset: usize,
    sampled: u32,
}
#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct DmacWriteWait {
    unit: crate::onchip::PendingWriteKey,
    operation: Operation,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct DmacReadWait {
    unit: crate::onchip::PendingWriteKey,
    operation: Operation,
    transfer: Transfer,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Transactions {
    journals: [RefCell<Journal>; 4],
    #[cfg(test)]
    single_dma_beat: bool,
    #[cfg(test)]
    fast_dma_clocks: u64,
    /// The reference of a test: an SCU span declines beside any DMAC.
    #[cfg(test)]
    scu_waits_for_dmac: bool,
    /// Longwords of SCU spans taken beside a standing DMAC.
    #[cfg(test)]
    scu_beside_dmac: u64,
    #[cfg(test)]
    scu_vram_words: u64,
    #[cfg(test)]
    scu_vram_waited: u32,
    #[cfg(test)]
    dmac_prefixes: [u64; 9],
    #[cfg(test)]
    dmac_units: u64,
    #[cfg(test)]
    dmac_word_units: u64,
    #[cfg(any(test, feature = "kernel-experiment"))]
    dmac_write_wait_enabled: bool,
    dmac_write_wait: [Option<DmacWriteWait>; 2],
    dmac_read_wait: [Option<DmacReadWait>; 2],
    #[cfg(any(test, feature = "kernel-experiment"))]
    dmac_write_wait_counts: [u64; 2],
    #[cfg(any(test, feature = "kernel-experiment"))]
    local_journal: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    local_journal_counts: [Cell<u64>; 2],
    dmac_owner: Option<Processor>,
    dmac_yield: bool,
    previous_dmac: Option<Processor>,
    active: Option<Active>,
    // H §7.11.3: on-chip peripheral cycles do not drive or acquire the
    // external bus. Each SH7604 has its own internal/peripheral buses.
    internal: [Option<Active>; 2],
    writes: [Option<BufferedWrite>; 2],
    resetting: [bool; 2],
    reset_drains: [VecDeque<Transfer>; 2],
    reset_owner: Option<Processor>,
    reset_context: [(u32, Option<u8>); 2],
    write_errors: [Option<crate::cpu::CpuError>; 2],
    lock: Option<Processor>,
    // H §7.10: narrow operands and cache fills are indivisible even
    // though the adapter completes each physical beat separately.
    cpu_group: Option<Processor>,
    previous: Option<Processor>,
    scu: Option<crate::scu::DmaCycle>,
    // Each channel may be preempted between physical beats of its accepted
    // logical unit. Keep already sampled data and bus width per channel.
    scu_units: [Option<ScuUnit>; 4],
    // B-bus write clocks of each DMA channel's buffered unit that its next
    // High Work RAM read may overlap; see `Bus::scu_read_ahead`.
    scu_read_ahead: [u32; 3],
}

impl ScuUnit {
    fn physical_cycle(&self) -> crate::scu::DmaCycle {
        crate::scu::DmaCycle {
            channel: self.cycle.channel,
            address: self.cycle.address + self.offset as u32,
            width: self.width,
            value: self.cycle.value.map(|v| {
                let shift = (self.cycle.width - self.offset - self.width) * 8;
                (v >> shift)
                    & if self.width == 4 {
                        u32::MAX
                    } else {
                        (1 << (self.width * 8)) - 1
                    }
            }),
        }
    }
}

/// No unit of sixteen beats takes as long, whatever the BSC adds to each.
const UNIT_HOLD_LIMIT: u64 = 1024;

impl Transactions {
    /// A unit that lean playback holds the bus for ends ahead of the main
    /// clock, within the time a unit can take, and belongs to a DMAC that
    /// runs.
    pub(super) fn unit_hold_valid(&self, now: u64, slave: bool) -> bool {
        self.active.as_ref().is_none_or(|a| match a.owner {
            Owner::DmacUnit(p) => {
                (p == Processor::Master || slave)
                    && a.completes.wrapping_sub(now) <= UNIT_HOLD_LIMIT
            }
            _ => true,
        })
    }
    pub(super) fn state_valid(&self, scu: &Scu) -> bool {
        if !self.journals.iter().all(|j| j.borrow().state_valid())
            || !self.writes.iter().flatten().all(|w| w.beats.state_valid())
            || !self
                .reset_drains
                .iter()
                .flatten()
                .all(|t| matches!(t.width, 1 | 2 | 4))
        {
            return false;
        }
        for (channel, unit) in self.scu_units.iter().enumerate() {
            let Some(unit) = unit else { continue };
            if unit.cycle.channel != channel
                || !scu.cycle_valid(unit.cycle)
                || !matches!(unit.width, 1 | 2 | 4)
                || unit.width > unit.cycle.width
                || unit.offset >= unit.cycle.width
                || !unit.offset.is_multiple_of(unit.width)
            {
                return false;
            }
        }
        let valid_grant = |a: &Active| {
            let t = a.transfer;
            match a.owner {
                Owner::Scu => self.scu.is_some_and(|cycle| {
                    t.width == cycle.width
                        && t.address == cycle.address
                        && t.write == cycle.value
                        && if cycle.width == 0 {
                            scu.cycle_valid(cycle)
                        } else {
                            self.scu_units
                                .get(cycle.channel)
                                .and_then(Option::as_ref)
                                .is_some_and(|unit| unit.physical_cycle() == cycle)
                        }
                }),
                Owner::Refresh | Owner::DmacUnit(_) => t.width == 0,
                Owner::Vector(p, level) => {
                    t.width == 0
                        && self.journals[p as usize]
                            .borrow()
                            .vector_waiting
                            .is_some_and(|(accepted, _)| level == accepted)
                }
                Owner::WriteBuffer(p, _) => self.writes[p as usize]
                    .as_ref()
                    .is_some_and(|w| w.beats.front() == Some(&t)),
                Owner::Cpu(p) | Owner::Dmac(p) => {
                    let index = p as usize
                        + if matches!(a.owner, Owner::Dmac(_)) {
                            2
                        } else {
                            0
                        };
                    self.journals[index].borrow().waiting == Some(t)
                }
                Owner::WriteAccept(..) | Owner::ResetDrain(_) => matches!(t.width, 1 | 2 | 4),
            }
        };
        self.scu.is_some() == self.active.as_ref().is_some_and(|a| a.owner == Owner::Scu)
            && self.active.as_ref().is_none_or(valid_grant)
            && self.internal.iter().flatten().all(|a| {
                matches!(
                    a.owner,
                    Owner::Cpu(_) | Owner::Dmac(_) | Owner::WriteAccept(..)
                ) && valid_grant(a)
            })
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct InlineProgress {
    pub reference: u64,
    pub ready: Option<u64>,
    pub error: Option<ScuError>,
    pub write_error: Option<crate::cpu::CpuError>,
    remaining: u32,
}

struct ScheduledMemory<'a>(CpuBus<'a>);
impl ScheduledMemory<'_> {
    // These operations can update UBC or the retained IF word, but never
    // queue a bus beat, contribute a trace sample or drive inline clocks.
    #[inline]
    fn local_operation(&mut self, op: Operation) -> u32 {
        #[cfg(any(test, feature = "kernel-experiment"))]
        if !self.0.bus.transactions.local_journal {
            return self.operation(op).unwrap();
        }
        let transactions = &self.0.bus.transactions;
        let mut journal = transactions.journals[self.0.journal_index()].borrow_mut();
        if let Some(result) = journal.replay_operation(op) {
            #[cfg(any(test, feature = "kernel-experiment"))]
            {
                if journal.replay != Replay::Live {
                    return result.unwrap();
                }
                let count = &transactions.local_journal_counts[1];
                count.set(count.get() + 1);
            }
            return result.unwrap();
        }
        let value = match op {
            Operation::BreakPending => u32::from(self.0.break_pending()),
            Operation::InstructionBreak(pc, after) => {
                u32::from(self.0.instruction_break(pc, after))
            }
            Operation::DiscardPrefetch => {
                self.0.sh2_discard_prefetch();
                0
            }
            Operation::WriteContext(pc, vector) => {
                journal.write_context = (pc, vector);
                0
            }
            _ => unreachable!("nonlocal operation"),
        };
        journal.retain_operation(op, Ok(value));
        #[cfg(any(test, feature = "kernel-experiment"))]
        {
            let count = &transactions.local_journal_counts[0];
            count.set(count.get() + 1);
        }
        value
    }

    fn operation(&mut self, op: Operation) -> Result<u32, BusError> {
        loop {
            let result = self.operation_once(op);
            if result != Err(BusError::Pending) || !self.0.bus.drive_inline(self.0.processor) {
                return result;
            }
        }
    }
    fn operation_once(&mut self, op: Operation) -> Result<u32, BusError> {
        let i = self.0.journal_index();
        if let Some(result) = self.0.bus.transactions.journals[i]
            .borrow_mut()
            .replay_operation(op)
        {
            return result;
        }
        let result = match op {
            Operation::ClearNmi => {
                self.0.bus.transactions.journals[i].borrow_mut().nmi_cleared = true;
                Ok(0)
            }
            Operation::InterruptVector(level, vector) => {
                let irq = self.0.bus.transactions.journals[i].borrow().irq;
                if irq.is_some_and(|r| r.external) {
                    self.0.bus.transactions.journals[i]
                        .borrow_mut()
                        .vector_waiting = Some((level, vector));
                    Err(BusError::Pending)
                } else {
                    if let Some(irq) = irq
                        && irq.source == InterruptSource::Break
                    {
                        self.0.acknowledge_break();
                    }
                    Ok(u32::from(vector))
                }
            }
            Operation::PipelineWait(clocks) => {
                let mut journal = self.0.bus.transactions.journals[i].borrow_mut();
                journal
                    .pipeline_wait
                    .get_or_insert_with(|| PipelineWait::new(clocks, self.0.bus.main_clocks));
                Err(BusError::Pending)
            }
            Operation::MemoryAccess(address, write, completion) => {
                let synchronous = self.0.cached
                    && if write {
                        // CpuBus applies CCR control/purge writes immediately,
                        // just like cache-array writes: wait until MA completes.
                        address == CCR || matches!(Cache::partition(address), 2 | 3 | 6)
                    } else {
                        matches!(Cache::partition(address), 3 | 6)
                            || self.0.bus.cache[self.0.processor as usize]
                                .borrow()
                                .read_hit(address)
                    };
                if !synchronous && !write {
                    self.0.bus.transactions.journals[i]
                        .borrow_mut()
                        .operand_completion = Some(completion);
                }
                Ok(u32::from(!synchronous))
            }
            Operation::DmaRead(a, first, last) => self.0.dma_read32(a, first, last),
            Operation::Read(a, 1, _, true) => self.0.tas_read8(a).map(u32::from),
            Operation::Read(a, 1, _, _) => self.0.read8(a).map(u32::from),
            Operation::Read(a, 2, true, _) => self.0.fetch16(a).map(u32::from),
            Operation::Read(a, 2, _, _) => self.0.read16(a).map(u32::from),
            Operation::Read(a, _, _, _) => self.0.read32(a),
            Operation::Write(a, 1, v) => self.0.write8(a, v as u8).map(|_| 0),
            Operation::Write(a, 2, v) => self.0.write16(a, v as u16).map(|_| 0),
            Operation::Write(a, _, v) => self.0.write32(a, v).map(|_| 0),
            Operation::StackWrite(a, width, value) => {
                self.0.bus.transactions.journals[i]
                    .borrow_mut()
                    .synchronous_stack = true;
                let result = if width == 1 {
                    self.0.write8(a, value as u8)
                } else {
                    self.0.write32(a, value)
                };
                self.0.bus.transactions.journals[i]
                    .borrow_mut()
                    .synchronous_stack = false;
                result.map(|_| 0)
            }
            Operation::Sleep => {
                self.0.enter_sleep();
                Ok(0)
            }
            Operation::BreakPending => Ok(u32::from(self.0.break_pending())),
            Operation::InstructionBreak(pc, after) => {
                Ok(u32::from(self.0.instruction_break(pc, after)))
            }
            Operation::AcknowledgeBreak => {
                self.0.acknowledge_break();
                Ok(0)
            }
            Operation::DiscardPrefetch => {
                self.0.sh2_discard_prefetch();
                Ok(0)
            }
            Operation::WriteContext(pc, vector) => {
                self.0.bus.transactions.journals[i]
                    .borrow_mut()
                    .write_context = (pc, vector);
                Ok(0)
            }
        };
        if self.0.cached
            && self.0.bus.loop_trace_active()
            && let Ok(value) = result
        {
            match op {
                Operation::Read(address, width, instruction, _) => self.0.bus.loop_trace_access(
                    self.0.processor,
                    address,
                    width,
                    false,
                    instruction,
                    value,
                ),
                Operation::Write(address, width, value)
                | Operation::StackWrite(address, width, value) => self.0.bus.loop_trace_access(
                    self.0.processor,
                    address,
                    width,
                    true,
                    false,
                    value,
                ),
                _ => (),
            }
        }
        if result != Err(BusError::Pending) {
            self.0.bus.transactions.journals[i]
                .borrow_mut()
                .retain_operation(op, result);
        }
        result
    }
}
// Memory reads take &self. RefCell contains the adapter, never a memory pointer;
// a resumed interpreter uses exactly the same checked Memory boundary.
pub(crate) struct ReplayMemory<'a>(RefCell<ScheduledMemory<'a>>);
impl Memory for ReplayMemory<'_> {
    fn check_exception_access(&self, address: u32, write: Option<u32>) -> Result<(), BusError> {
        self.0.borrow().0.check_exception_access(address, write)
    }
    fn exception_write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        self.check_exception_access(address, Some(value))?;
        if address & 3 == 0 {
            self.0
                .get_mut()
                .operation(Operation::StackWrite(address, 4, value))
                .map(|_| ())
        } else {
            for (i, byte) in value.to_be_bytes().into_iter().enumerate() {
                self.0.get_mut().operation(Operation::StackWrite(
                    address.wrapping_add(i as u32),
                    1,
                    u32::from(byte),
                ))?;
            }
            Ok(())
        }
    }
    fn sh2_clear_nmi(&mut self) {
        self.0.get_mut().operation(Operation::ClearNmi).unwrap();
    }
    fn sh2_interrupt_vector(&mut self, level: u8, vector: u8) -> Result<u8, BusError> {
        self.0
            .get_mut()
            .operation(Operation::InterruptVector(level, vector))
            .map(|v| v as u8)
    }
    fn sh2_speculative_fetch(&self, address: u32) -> bool {
        self.0.borrow().0.sh2_speculative_fetch(address)
    }
    fn sh2_clock(&self) -> Option<u64> {
        let memory = self.0.borrow();
        let mut journal = memory.0.bus.transactions.journals[memory.0.journal_index()].borrow_mut();
        let cursor = journal.cursor;
        if journal.replay != Replay::Live
            && journal
                .clocks
                .phases
                .first()
                .is_none_or(|&(first, _)| first > cursor)
        {
            journal.replay = Replay::Mismatch;
            return Some(memory.0.bus.main_clocks);
        }
        Some(journal.clocks.observe(cursor, memory.0.bus.main_clocks))
    }
    fn sh2_fetch_slots(&self) -> bool {
        true
    }
    fn sh2_schedule_memory_access(&self, address: u32, write: bool, completion: u64) -> bool {
        self.0
            .borrow_mut()
            .operation(Operation::MemoryAccess(address, write, completion))
            .unwrap()
            != 0
    }
    fn sh2_write_context(&self, pc: u32, vector: Option<u8>) {
        self.0
            .borrow_mut()
            .local_operation(Operation::WriteContext(pc, vector));
    }
    fn sh2_discard_prefetch(&self) {
        self.0
            .borrow_mut()
            .local_operation(Operation::DiscardPrefetch);
    }
    fn sh2_pipeline_wait(&mut self, clocks: u32) -> Result<(), BusError> {
        if clocks == 0 {
            return Ok(());
        }
        self.0
            .get_mut()
            .operation(Operation::PipelineWait(clocks))
            .map(|_| ())
    }
    fn read8(&self, a: u32) -> Result<u8, BusError> {
        self.0
            .borrow_mut()
            .operation(Operation::Read(a, 1, false, false))
            .map(|v| v as u8)
    }
    fn read16(&self, a: u32) -> Result<u16, BusError> {
        self.0
            .borrow_mut()
            .operation(Operation::Read(a, 2, false, false))
            .map(|v| v as u16)
    }
    fn fetch16(&self, a: u32) -> Result<u16, BusError> {
        self.0
            .borrow_mut()
            .operation(Operation::Read(a, 2, true, false))
            .map(|v| v as u16)
    }
    fn tas_read8(&self, a: u32) -> Result<u8, BusError> {
        self.0
            .borrow_mut()
            .operation(Operation::Read(a, 1, false, true))
            .map(|v| v as u8)
    }
    fn read32(&self, a: u32) -> Result<u32, BusError> {
        self.0
            .borrow_mut()
            .operation(Operation::Read(a, 4, false, false))
    }
    fn dma_read32(&self, a: u32, first: bool, last: bool) -> Result<u32, BusError> {
        self.0
            .borrow_mut()
            .operation(Operation::DmaRead(a, first, last))
    }
    fn write8(&mut self, a: u32, v: u8) -> Result<(), BusError> {
        self.0
            .get_mut()
            .operation(Operation::Write(a, 1, u32::from(v)))
            .map(|_| ())
    }
    fn write16(&mut self, a: u32, v: u16) -> Result<(), BusError> {
        self.0
            .get_mut()
            .operation(Operation::Write(a, 2, u32::from(v)))
            .map(|_| ())
    }
    fn write32(&mut self, a: u32, v: u32) -> Result<(), BusError> {
        self.0
            .get_mut()
            .operation(Operation::Write(a, 4, v))
            .map(|_| ())
    }
    fn enter_sleep(&mut self) {
        self.0.get_mut().operation(Operation::Sleep).unwrap();
    }
    fn break_pending(&self) -> bool {
        self.0.borrow_mut().local_operation(Operation::BreakPending) != 0
    }
    fn instruction_break(&self, pc: u32, after: bool) -> bool {
        self.0
            .borrow_mut()
            .local_operation(Operation::InstructionBreak(pc, after))
            != 0
    }
    fn acknowledge_break(&self) {
        self.0
            .borrow_mut()
            .operation(Operation::AcknowledgeBreak)
            .unwrap();
    }
}
#[cfg(any(test, feature = "kernel-experiment"))]
impl crate::Machine {
    pub fn enable_dmac_pending_write_wait(&mut self, enabled: bool) {
        self.bus.transactions.dmac_write_wait_enabled = enabled;
        if !enabled {
            self.bus.transactions.dmac_write_wait = [None; 2];
        }
    }

    pub fn dmac_pending_write_wait_enabled(&self) -> bool {
        self.bus.transactions.dmac_write_wait_enabled
    }

    pub fn dmac_pending_write_wait_counts(&self) -> Vec<u64> {
        self.bus.transactions.dmac_write_wait_counts.to_vec()
    }

    pub fn enable_local_journal(&mut self, enabled: bool) {
        self.bus.transactions.local_journal = enabled;
    }

    pub fn local_journal_enabled(&self) -> bool {
        self.bus.transactions.local_journal
    }

    pub fn local_journal_counts(&self) -> Vec<u64> {
        self.bus
            .transactions
            .local_journal_counts
            .iter()
            .map(Cell::get)
            .collect()
    }
}

impl Bus {
    pub(crate) fn prepare_interrupt(
        &mut self,
        processor: Processor,
        irq: Option<InterruptRequest>,
    ) {
        self.transactions.journals[processor as usize].get_mut().irq = irq;
    }
    pub(crate) fn take_nmi_clear(&mut self, processor: Processor) -> bool {
        std::mem::take(
            &mut self.transactions.journals[processor as usize]
                .get_mut()
                .nmi_cleared,
        )
    }
    /// Post the active beat's sound DRAM request. Sound's memory interface
    /// serves it, so a remote owner returns Sound to Main first.
    ///
    /// Relaxed playback completes main-bus beats to sound DRAM at their bus
    /// timing, as its directly issued CPU writes already do, so they never
    /// wait for the SCSP's DRAM allocator or for a remote owner.
    fn request_sound_ram(&mut self) {
        if self.fast_running {
            return;
        }
        let request = self.sound_ram_request();
        #[cfg(any(test, feature = "sound-worker"))]
        if self.remote_sound.remote {
            if request.is_none() {
                return;
            }
            self.settle_remote_sound();
        }
        self.sound.main_ram_request(request);
    }
    // ST-077 §3.1/§3.2: a buffered main-interface request precedes SCPU
    // memory access. Device/DMA/refresh ownership can still delay this beat.
    pub(super) fn sound_ram_request(&self) -> Option<crate::sound::memory::Request> {
        let active = self.transactions.active.as_ref()?;
        let address = active.transfer.address & 0x1FFF_FFFF;
        if matches!(active.owner, Owner::WriteAccept(_, _))
            || !(crate::sound::SOUND_RAM..crate::sound::SCSP).contains(&address)
        {
            return None;
        }
        Some(crate::sound::memory::Request {
            address: (address - crate::sound::SOUND_RAM) as usize,
            width: active.transfer.width,
            write: active.transfer.write,
        })
    }
    /// H §§4.2.3/7.11.1: power-on reset aborts; manual reset completes
    /// the BSC's current operand, stopping a refill/16-byte DMA at a longword.
    /// Retain physical phases, not an interpreter that could issue more work.
    pub(crate) fn hold_cpu_reset(&mut self, processor: Processor) {
        let i = processor as usize;
        if self.transactions.resetting[i] {
            return;
        }
        let mut active = None;
        let mut drain = VecDeque::new();
        if self.onchip[i].reset_kind() == Some(crate::onchip::ResetRequest::Manual) {
            if self.transactions.active.as_ref().is_some_and(|a| {
                matches!(a.owner, Owner::Cpu(p) | Owner::Dmac(p) | Owner::WriteBuffer(p, _) if p == processor)
            }) {
                active = self.transactions.active.take();
            }
            let admitting = self.transactions.internal[i]
                .as_ref()
                .is_some_and(|a| matches!(a.owner, Owner::WriteAccept(_, _)));
            if let Some(write) = &self.transactions.writes[i]
                && (!admitting || active.is_some())
            {
                drain = write.beats.iter().copied().collect();
                if active.is_some() {
                    drain.pop_front();
                }
            } else {
                let completed = if self.transactions.cpu_group == Some(processor) {
                    self.transactions.journals[i]
                        .borrow()
                        .beats
                        .last()
                        .map(|(t, _)| *t)
                } else if self.transactions.dmac_owner == Some(processor) {
                    self.transactions.journals[i + 2]
                        .borrow()
                        .beats
                        .last()
                        .map(|(t, _)| *t)
                } else {
                    None
                };
                if let Some(t) = active.as_ref().map(|a| a.transfer).or(completed) {
                    let mut address = t.address + t.width as u32;
                    while address < t.unit_end {
                        drain.push_back(Transfer {
                            address,
                            first: false,
                            last: address + t.width as u32 == t.unit_end,
                            locked: false,
                            ..t
                        });
                        address += t.width as u32;
                    }
                }
            }
        }
        let context = self.transactions.writes[i].as_ref().map_or_else(
            || self.transactions.journals[i].borrow().write_context,
            |write| write.context,
        );
        self.cancel_cpu_transaction(processor);
        self.cancel_dmac_transaction(processor);
        self.transactions.reset_context[i] = context;
        if self.transactions.lock == Some(processor) {
            self.transactions.lock = None;
        }
        if self.transactions.cpu_group == Some(processor) {
            self.transactions.cpu_group = None;
        }
        self.transactions.resetting[i] = true;
        self.transactions.reset_drains[i] = drain;
        if let Some(reset) = self.onchip[i].reset_kind() {
            // Initialize modules at assertion, retaining the watchdog pulse.
            // A power reset also immediately releases BSC self-refresh.
            self.onchip[i].reset_from_watchdog(reset);
            self.cache[i].get_mut().reset_control();
        }
        if let Some(mut active) = active {
            active.owner = Owner::ResetDrain(processor);
            self.transactions.active = Some(active);
            self.transactions.reset_owner = Some(processor);
        }
    }
    pub(crate) fn reset_drain_complete(&self, processor: Processor) -> bool {
        self.transactions.reset_drains[processor as usize].is_empty()
            && self.transactions.write_errors[processor as usize].is_none()
            && self.transactions.reset_owner != Some(processor)
    }
    fn grant_reset_drain(&mut self, processor: Processor) {
        let Some(transfer) = self.transactions.reset_drains[processor as usize].pop_front() else {
            self.transactions.reset_owner = None;
            return;
        };
        self.grant_cpu_beat(processor, transfer, false);
        self.transactions.active.as_mut().unwrap().owner = Owner::ResetDrain(processor);
        self.transactions.cpu_group = None;
        self.transactions.reset_owner = Some(processor);
    }
    pub(super) fn vdp1_bus_ownership(&self) -> (bool, bool) {
        let Some(active) = &self.transactions.active else {
            return (false, false);
        };
        if matches!(active.owner, Owner::Refresh | Owner::DmacUnit(_)) {
            return (false, false);
        }
        let address = Bus::physical(active.transfer.address);
        (
            (vdp1::VRAM..vdp1::FRAMEBUFFER).contains(&address),
            (vdp1::FRAMEBUFFER..vdp1::REGISTERS).contains(&address),
        )
    }
    fn external_monitor_owns_internal(&self, processor: Processor) -> bool {
        self.onchip[processor as usize].monitors_external_bus()
            && (self
                .transactions
                .active
                .as_ref()
                .is_some_and(|a| match a.owner {
                    Owner::Cpu(p)
                    | Owner::Dmac(p)
                    | Owner::DmacUnit(p)
                    | Owner::WriteBuffer(p, _)
                    | Owner::ResetDrain(p) => p != processor,
                    Owner::WriteAccept(_, _) => false,
                    Owner::Vector(p, _) => p != processor,
                    Owner::Scu => true,
                    Owner::Refresh => false,
                })
                || [
                    self.transactions.cpu_group,
                    self.transactions.lock,
                    self.transactions.dmac_owner,
                    self.transactions.reset_owner,
                ]
                .into_iter()
                .flatten()
                .any(|p| p != processor))
    }
    fn external_monitor_waits_for_internal(&self) -> bool {
        [Processor::Master, Processor::Slave].into_iter().any(|p| {
            self.onchip[p as usize].monitors_external_bus()
                && self.transactions.internal[p as usize].is_some()
        })
    }
    pub(crate) fn begin_inline(&mut self, enabled: bool) {
        self.inline = (enabled && !self.slave_enabled && self.cached_wait_allowed()).then_some(
            InlineProgress {
                remaining: 128,
                ..InlineProgress::default()
            },
        );
    }
    pub(crate) fn take_inline(&mut self) -> Option<InlineProgress> {
        self.inline.take()
    }
    fn drive_inline(&mut self, processor: Processor) -> bool {
        if processor != Processor::Master || self.inline.is_none() {
            return false;
        }
        loop {
            if self.inline.as_ref().unwrap().remaining == 0 || !self.cached_wait_allowed() {
                return false;
            }
            self.grant_bus_transaction();
            // Shared sound RAM retains every sound/DRAM arbitration edge.
            #[cfg(any(test, feature = "sound-worker"))]
            if self.sound_rendezvous_blocked() {
                return false;
            }
            // Only the host interpreter continuation stays in place; the
            // iteration budget still yields a blocked transaction to Machine.
            let shared_sound_ram = self.sound_ram_request().is_some();
            let fixed = self
                .system_clock
                .preview(self.smpc.clocks_to_event().saturating_sub(1))
                .saturating_add(self.pending_main_clocks);
            let main = self
                .observable_main_deadline()
                .saturating_sub(1)
                .min(self.bus_main_deadline())
                .min(fixed)
                .min(crate::CLOCKS_PER_STEP);
            #[cfg(any(test, feature = "sound-worker"))]
            let main = if self.sound_rendezvous.enabled {
                main.min(1)
            } else {
                main
            };
            if main == 0 {
                return false;
            }
            let progress = self.inline.as_mut().unwrap();
            progress.remaining -= 1;
            // The ordinary interpreter would first publish Pending, then the
            // board would wake it at completion. Retain that readiness on faults.
            progress.ready = Some(u64::MAX);
            match self.advance_cpu_clocks_with_sound(main, !shared_sound_ram) {
                Ok((reference, command)) => {
                    assert!(command.is_none(), "inline cycle crossed SMPC completion");
                    self.inline.as_mut().unwrap().reference += u64::from(reference);
                }
                Err(error) => {
                    self.inline.as_mut().unwrap().error = Some(error);
                    return false;
                }
            }
            if let Some(error) = self.take_cpu_write_error(processor) {
                self.inline.as_mut().unwrap().write_error = Some(error);
                return false;
            }
            if self.take_cpu_transaction_completion(processor) {
                #[cfg(test)]
                {
                    self.inline_resumes += 1;
                }
                self.inline.as_mut().unwrap().ready = Some(self.main_clocks);
                return true;
            }
        }
    }
    fn dmac_quiescent(&self, processor: Processor) -> bool {
        let i = processor as usize;
        if self.onchip[i].dma.active()
            || self.onchip[i].dma.in_progress()
            || self.onchip[i].dma.address_error
            || self.transactions.dmac_owner == Some(processor)
            || self.transactions.writes[i].as_ref().is_some_and(|w| w.dmac)
        {
            return false;
        }
        let journal = self.transactions.journals[i + 2].borrow();
        journal.operations.is_empty()
            && journal.beats.is_empty()
            && journal.waiting.is_none()
            && journal.pending_write.is_none()
            && journal.pipeline_wait.is_none()
    }
    #[inline]
    fn dmac_pending_write_runtime(&self) -> bool {
        #[cfg(any(test, feature = "kernel-experiment"))]
        {
            self.transactions.dmac_write_wait_enabled
        }
        #[cfg(not(any(test, feature = "kernel-experiment")))]
        {
            true
        }
    }

    fn retained_dmac_write_wait(&self, processor: Processor) -> bool {
        self.dmac_pending_write_runtime()
            && self.transactions.dmac_write_wait[processor as usize]
                .is_some_and(|proof| self.dmac_write_wait(processor) == Some(proof))
    }

    fn dmac_write_wait(&self, processor: Processor) -> Option<DmacWriteWait> {
        let i = processor as usize;
        let journal = self.transactions.journals[i + 2].borrow();
        let operation = journal.current_operation?;
        if !matches!(operation, Operation::Write(..))
            || journal.pending_write.is_none()
            || journal.write_accepted
            || journal.synchronous_stack
            || journal.waiting.is_some()
            || journal.cursor != journal.operations.len()
            || journal.beat_cursor != 0
            || self.transactions.lock == Some(processor)
            || self.inline.is_some()
        {
            return None;
        }
        Some(DmacWriteWait {
            unit: self.onchip[i].dma.pending_write_key()?,
            operation,
        })
    }

    fn retain_dmac_read_wait(&mut self, processor: Processor) {
        let i = processor as usize;
        let journal = self.transactions.journals[i + 2].get_mut();
        self.transactions.dmac_read_wait[i] =
            self.onchip[i].dma.pending_write_key().and_then(|unit| {
                Some(DmacReadWait {
                    unit,
                    operation: journal.current_operation?,
                    transfer: journal.waiting?,
                })
            });
    }

    fn retained_dmac_read(&self, processor: Processor, wait: &DmacReadWait) -> bool {
        let i = processor as usize;
        let journal = self.transactions.journals[i + 2].borrow();
        journal.waiting == Some(wait.transfer)
            && journal.current_operation == Some(wait.operation)
            && self.onchip[i].dma.pending_write_key() == Some(wait.unit)
            && self.onchip[i].external_bus_width(Self::physical(wait.transfer.address)) == 2
    }
    fn prepare_dmac(&mut self, processor: Processor) {
        let i = processor as usize;
        if (i == 1 && !self.slave_enabled)
            || self.onchip[i].reset_active()
            || self.onchip[i].dma_stopped()
        {
            return;
        }
        // With no enabled or accepted unit, no error to publish and no
        // retained grant/journal, preparation has no effect. In particular,
        // keep accepted units on the normal path after DME or DREQ changes.
        if self.dmac_quiescent(processor) {
            return;
        }
        // A queued write retains the request already built by the adapter.
        // The arbiter takes that queue, and the real acceptance callback
        // runs preparation before issuing the next operation.
        if self.retained_dmac_write_wait(processor) {
            #[cfg(any(test, feature = "kernel-experiment"))]
            {
                self.transactions.dmac_write_wait_counts[0] += 1;
                self.transactions.dmac_write_wait_counts[1] +=
                    self.transactions.journals[i + 2].get_mut().operations.len() as u64 + 1;
            }
            return;
        }
        if let Some(wait) = &self.transactions.dmac_read_wait[i] {
            if self.retained_dmac_read(processor, wait) {
                // This accepted dual-address unit cannot consume another
                // request while its recorded physical read is still pending.
                #[cfg(test)]
                {
                    self.dmac_queued_reads_reused += 1;
                }
                return;
            }
            self.transactions.dmac_read_wait[i] = None;
        }
        self.transactions.journals[i + 2].get_mut().cursor = 0;
        let requests = self.onchip[i].serial_dma_requests();
        let mut dma = std::mem::take(&mut self.onchip[i].dma);
        let acknowledged = dma.transfer(
            &mut ReplayMemory(RefCell::new(ScheduledMemory(CpuBus {
                bus: self,
                processor,
                cached: false,
                scheduled: true,
            }))),
            requests,
        );
        self.cpu_dma_errors[i] |= std::mem::take(&mut dma.address_error);
        let in_progress = dma.in_progress();
        let burst = dma.burst_requested(requests);
        self.onchip[i].dma = dma;
        if let Some(source) = acknowledged {
            self.onchip[i].acknowledge_serial_dma(source);
        }
        if !in_progress {
            self.finish_dmac_journal(processor, burst, acknowledged.is_some());
        }
        if self.dmac_pending_write_runtime() {
            let next = self.dmac_write_wait(processor);
            self.transactions.dmac_write_wait[i] = next;
        }
    }
    fn finish_dmac_journal(&mut self, processor: Processor, burst: bool, acknowledged: bool) {
        // Keep capacity for the next unit, never the last unit's data.
        let journal = self.transactions.journals[processor as usize + 2].get_mut();
        journal.operations.clear();
        journal.beats.clear();
        let operations = std::mem::take(&mut journal.operations);
        let beats = std::mem::take(&mut journal.beats);
        *journal = Journal {
            operations,
            beats,
            ..Journal::default()
        };
        if self.transactions.dmac_owner == Some(processor) && !burst {
            self.transactions.dmac_owner = None;
            self.transactions.dmac_yield = acknowledged;
        }
    }

    pub(super) fn cancel_dmac_transaction(&mut self, processor: Processor) {
        self.transactions.dmac_write_wait[processor as usize] = None;
        self.transactions.dmac_read_wait[processor as usize] = None;
        if self.transactions.internal[processor as usize]
            .as_ref()
            .is_some_and(|a| matches!(a.owner, Owner::Dmac(p) | Owner::WriteAccept(p, true) if p == processor))
        {
            self.transactions.internal[processor as usize] = None;
        }
        if self.transactions.active.as_ref().is_some_and(|a| {
            matches!(
                a.owner,
                Owner::Dmac(p) | Owner::DmacUnit(p) | Owner::WriteBuffer(p, true) if p == processor
            )
        }) {
            self.transactions.active = None;
        }
        *self.transactions.journals[processor as usize + 2].get_mut() = Journal::default();
        if self.transactions.writes[processor as usize]
            .as_ref()
            .is_some_and(|w| w.dmac)
        {
            self.transactions.writes[processor as usize] = None;
        }
        if self.transactions.dmac_owner == Some(processor) {
            self.transactions.dmac_owner = None;
        }
    }
    fn grant_dmac(&mut self) -> bool {
        let order = if let Some(p) = self.transactions.dmac_owner {
            [p, p]
        } else if self.transactions.previous_dmac == Some(Processor::Master) {
            [Processor::Slave, Processor::Master]
        } else {
            [Processor::Master, Processor::Slave]
        };
        for processor in order {
            if self.dmac_quiescent(processor) {
                continue;
            }
            if self.onchip[processor as usize].reset_active() {
                continue;
            }
            if self.transactions.writes[processor as usize]
                .as_ref()
                .is_some_and(|w| w.dmac)
            {
                return self.grant_buffered_write(processor);
            }
            if self.transactions.internal[processor as usize].is_some()
                || self.transactions.writes[processor as usize].is_some()
            {
                continue;
            }
            self.prepare_dmac(processor);
            let Some(transfer) = self.transactions.journals[processor as usize + 2]
                .borrow()
                .waiting
            else {
                continue;
            };
            if transfer.address >= 0xFFFF_FE00 {
                continue;
            }
            self.transactions.dmac_owner = Some(processor);
            self.transactions.previous_dmac = Some(processor);
            self.grant_cpu_beat(processor, transfer, true);
            return true;
        }
        false
    }
    fn grant_cpu_beat(&mut self, processor: Processor, transfer: Transfer, dmac: bool) {
        if processor == Processor::Master
            && !dmac
            && transfer.write.is_none()
            && self.loop_trace_active()
        {
            self.loop_trace_external_read(processor, dmac);
        }
        if !dmac && !transfer.last {
            self.transactions.cpu_group = Some(processor);
        }
        self.for_cpu(processor).reserve_external::<false>(
            transfer.address,
            transfer.width,
            transfer.write.is_some(),
            transfer.first,
            transfer.last,
            dmac,
        );
        let i = processor as usize;
        let mut remaining = self.cpu_bus_clocks[i]
            .replace(0)
            .saturating_add(self.onchip[i].take_wait_clocks())
            .max(1);
        if !dmac && transfer.last {
            remaining = remaining.max(self.operand_completion_wait(processor));
        }
        self.transactions.active = Some(Active {
            owner: if dmac {
                Owner::Dmac(processor)
            } else {
                Owner::Cpu(processor)
            },
            transfer,
            completes: self.main_clocks.wrapping_add(u64::from(remaining)),
        });
    }
    /// No CPU-owned bus work remains, so the relaxed scheduler can issue
    /// CPU accesses functionally. Device DMA and refresh continue normally.
    pub(crate) fn fast_bus_idle(&self) -> bool {
        let t = &self.transactions;
        let device = |a: &Active| {
            matches!(
                a.owner,
                Owner::Refresh
                    | Owner::Scu
                    | Owner::Dmac(_)
                    | Owner::DmacUnit(_)
                    | Owner::WriteBuffer(_, true)
                    | Owner::WriteAccept(_, true)
            )
        };
        t.active.as_ref().is_none_or(device)
            && t.internal.iter().flatten().all(device)
            && t.writes.iter().all(|w| w.as_ref().is_none_or(|w| w.dmac))
            && t.cpu_group.is_none()
            && t.lock.is_none()
            && t.reset_owner.is_none()
            && t.journals[..2].iter().all(|j| {
                let j = j.borrow();
                j.waiting.is_none()
                    && j.pipeline_wait.is_none()
                    && j.pending_write.is_none()
                    && j.vector_waiting.is_none()
                    && j.operations.is_empty()
            })
    }
    pub(super) fn cached_bus_compatible(&self) -> bool {
        self.cached_bus_compatible_with_private_slave::<false>()
    }
    pub(super) fn cached_private_peer_bus_compatible(&self) -> bool {
        // The private polling path removes exactly these Slave-owned fields
        // before cached_batch admission. Its complete proof still checks them.
        self.cached_bus_compatible_with_private_slave::<true>()
    }
    fn cached_bus_compatible_with_private_slave<const PRIVATE_SLAVE: bool>(&self) -> bool {
        self.transactions.active.as_ref().is_none_or(|a| {
            matches!(a.owner, Owner::Refresh)
                || (matches!(a.owner, Owner::WriteBuffer(Processor::Master, false))
                    && !(crate::sound::SOUND_RAM..crate::sound::SCSP)
                        .contains(&Bus::physical(a.transfer.address)))
        }) && self
            .transactions
            .internal
            .iter()
            .enumerate()
            .all(|(i, active)| {
                (PRIVATE_SLAVE && i == Processor::Slave as usize) || active.is_none()
            })
            && self
                .transactions
                .writes
                .iter()
                .enumerate()
                .all(|(i, w)| w.as_ref().is_none_or(|w| i == 0 && !w.dmac))
            && self.transactions.dmac_owner.is_none()
            && self.transactions.reset_owner.is_none()
            && self
                .transactions
                .reset_drains
                .iter()
                .all(VecDeque::is_empty)
            && self.transactions.lock.is_none()
            && (self.transactions.cpu_group.is_none()
                || (self.transactions.cpu_group == Some(Processor::Master)
                    && self.transactions.writes[0].as_ref().is_some_and(|w| {
                        !w.dmac && (w.beats.len() == 1 || self.cached_isolated_write_pending())
                    })))
            && self.transactions.write_errors.iter().all(Option::is_none)
            && self.transactions.journals.iter().enumerate().all(|(i, j)| {
                if PRIVATE_SLAVE && i == Processor::Slave as usize {
                    return true;
                }
                let j = j.borrow();
                j.waiting.is_none()
                    && j.pipeline_wait.is_none()
                    && j.pending_write.is_none()
                    && j.vector_waiting.is_none()
                    && j.operations.is_empty()
            })
    }
    pub(super) fn cached_transfer_active(&self) -> bool {
        self.transactions.active.is_some()
    }
    pub(super) fn accepted_wram_write_remaining(&self) -> Option<u32> {
        let active = self.transactions.active.as_ref()?;
        let write = self.transactions.writes[0].as_ref()?;
        let address = Self::physical(active.transfer.address);
        (self.external_owner.get() == Some(Processor::Master)
            && self.onchip[1].cached_batch_allowed()
            && self.transactions.writes[1].is_none()
            && active.owner == Owner::WriteBuffer(Processor::Master, false)
            && active.transfer.last
            && write.beats.len() == 1
            && [LOW_WRAM, HIGH_WRAM]
                .into_iter()
                .any(|base| (base..base + WRAM_SIZE as u32).contains(&address)))
        .then_some(active.clocks_left(self.main_clocks))
    }
    pub(super) fn cached_reads_quiet(&self) -> bool {
        self.cached_readonly_bus_quiet() && self.external_owner.get() == Some(Processor::Master)
    }
    pub(super) fn cached_readonly_bus_quiet(&self) -> bool {
        self.transactions.active.is_none()
            && self.transactions.writes.iter().all(Option::is_none)
            && self.onchip[1].cached_batch_allowed()
    }
    pub(super) fn commit_cached_read_sequence(
        &mut self,
        mut sequence: crate::onchip::ReadSequence,
        abus: Option<&crate::scu::Abus>,
    ) {
        sequence.advance_with_abus(self.main_clocks, abus);
        if let Some(abus) = abus {
            self.scu.commit_cached_abus(abus);
        }
        self.onchip[0].commit_cached_reads(sequence, self.main_clocks);
        self.commit_cached_read_arbitration();
    }

    pub(super) fn commit_cached_read_arbitration(&mut self) {
        self.transactions.previous = Some(Processor::Master);
        self.transactions.dmac_yield = false;
    }
    /// Only accepted writes to unobserved data can overlap a cached burst.
    /// Command/texture VRAM is unobserved while VDP1 is stopped; blanking and
    /// other observers remain strict cached_batch horizons.
    pub(super) fn cached_isolated_write_pending(&self) -> bool {
        self.transactions.writes[0].as_ref().is_some_and(|write| {
            !write.dmac
                && !write.beats.is_empty()
                && write.beats.iter().all(|beat| {
                    let address = Self::physical(beat.address);
                    (LOW_WRAM..LOW_WRAM + WRAM_SIZE as u32).contains(&address)
                        || (HIGH_WRAM..HIGH_WRAM + WRAM_SIZE as u32).contains(&address)
                        || (!self.vdp1.busy()
                            && (vdp1::VRAM..vdp1::VRAM + vdp1::VRAM_SIZE as u32).contains(&address))
                })
        })
    }
    pub(super) fn cached_neutral_cd_write_active(&self) -> bool {
        let Some(active) = &self.transactions.active else {
            return false;
        };
        let t = active.transfer;
        if active.owner != Owner::WriteBuffer(Processor::Master, false)
            || t.width != 2
            || !t.first
            || !t.last
            || !(crate::cd::REGISTERS..crate::cd::REGISTERS + 0x24)
                .contains(&Bus::physical(t.address))
            || self.transactions.writes[0]
                .as_ref()
                .is_none_or(|write| write.beats.len() != 1)
            || !self.onchip[1].cached_batch_allowed()
        {
            return false;
        }
        let address = Bus::physical(t.address);
        let Some(value) = t.write else {
            return false;
        };
        #[cfg(any(test, feature = "sound-worker"))]
        if self.sound.projected() && self.sound_input_address(address, Some(value)) {
            return false;
        }
        self.cd.quiet_buffered_register_write(address, value as u16)
    }
    pub(super) fn cached_store_window(&self) -> Option<(u32, Option<crate::onchip::ReadSequence>)> {
        if self.external_monitor_owns_internal(Processor::Master) {
            return None;
        }
        if self.transactions.active.is_none()
            && self.transactions.writes.iter().all(Option::is_none)
        {
            return Some((0, None));
        }
        let active = self.transactions.active.as_ref()?;
        let write = self.transactions.writes[0].as_ref()?;
        if active.owner != Owner::WriteBuffer(Processor::Master, false) {
            return None;
        }
        let address = Self::physical(active.transfer.address);
        if write.beats.len() == 1 {
            return Self::isolated_data_memory(address)
                .then_some((active.clocks_left(self.main_clocks), None));
        }
        if !self.cached_isolated_write_pending() {
            return None;
        }
        // The active phase has already updated BSC protocol state. Advance its
        // remaining clocks, then preview each admitted continuation with its
        // original first/last signals. Real board catch-up still publishes it.
        let mut sequence = self.onchip[0].plan_cached_reads(self.main_clocks);
        let mut ready = active.completes;
        sequence.advance(ready);
        for beat in write.beats.iter().skip(1) {
            ready = sequence.write_phase(
                Self::physical(beat.address),
                beat.width,
                ready,
                beat.first,
                beat.last,
            );
        }
        Some((
            (ready - self.main_clocks)
                .try_into()
                .expect("bounded write buffer"),
            Some(sequence),
        ))
    }
    pub(super) fn cached_pending_write_bounds(&self) -> Option<(u32, u32)> {
        let write = self.transactions.writes[0].as_ref()?;
        let mut bounds = (u32::MAX, 0);
        for beat in write.beats.iter() {
            let physical = Self::physical(beat.address);
            bounds.0 = bounds.0.min(physical);
            bounds.1 = bounds.1.max(physical + beat.width as u32);
        }
        Some(bounds)
    }
    fn isolated_data_memory(address: u32) -> bool {
        (LOW_WRAM..LOW_WRAM + WRAM_SIZE as u32).contains(&address)
            || (HIGH_WRAM..HIGH_WRAM + WRAM_SIZE as u32).contains(&address)
            || (vdp1::VRAM..vdp1::VRAM + vdp1::VRAM_SIZE as u32).contains(&address)
            || (vdp1::FRAMEBUFFER..vdp1::FRAMEBUFFER + vdp1::BUFFER_SIZE as u32).contains(&address)
            || (VRAM..VRAM + 0x80000).contains(&address)
            || (crate::vdp2::CRAM..crate::vdp2::CRAM + 0x1000).contains(&address)
    }
    /// cached_batch has excluded new DMA, refresh and pending CPU requests.
    /// Only an already accepted write can need a grant at this boundary.
    pub(super) fn grant_cached_write_continuation(&mut self) {
        if self.transactions.active.is_none() && self.transactions.writes[0].is_some() {
            self.grant_cached_transaction();
        }
    }
    pub(super) fn grant_cached_transaction(&mut self) {
        self.sound.main_ram_request(None);
        if self.transactions.active.is_none() {
            if self.transactions.writes[0].is_some() {
                self.grant_bus_transaction();
            } else {
                // Preserve the idle cycle-steal opportunity's bookkeeping.
                self.transactions.dmac_yield = false;
            }
        }
    }
    pub(crate) fn replay_cpu(&mut self, processor: Processor) -> ReplayMemory<'_> {
        let journal = self.transactions.journals[processor as usize].get_mut();
        journal.cursor = 0;
        journal.clocks.rewind();
        ReplayMemory(RefCell::new(ScheduledMemory(CpuBus {
            bus: self,
            processor,
            cached: true,
            scheduled: true,
        })))
    }
    pub(super) fn cached_store_memory(
        &mut self,
        processor: Processor,
        pc: u32,
        address: u32,
        width: usize,
        value: u32,
    ) -> CpuBus<'_> {
        let journal = self.transactions.journals[processor as usize].get_mut();
        journal.write_context = (pc, None);
        journal.current_operation = Some(Operation::Write(address, width, value));
        journal.beat_cursor = 0;
        CpuBus {
            bus: self,
            processor,
            cached: true,
            scheduled: true,
        }
    }
    #[cfg(any(test, feature = "sound-worker"))]
    pub(crate) fn master_sleep_journal_is_stable(&self) -> bool {
        let journal = self.transactions.journals[0].borrow();
        let stable = Journal {
            write_context: journal.write_context,
            current_operation: Some(Operation::BreakPending),
            synchronous_stack: journal.synchronous_stack,
            ..Journal::default()
        };
        *journal == stable
            && !self.onchip[0].break_pending()
            && self.cpu_bus_clocks[0].get() == 0
            && self.transactions.lock.is_none()
            && self.transactions.cpu_group.is_none()
            && self.transactions.writes[0].is_none()
            && self.transactions.internal[0].is_none()
    }
    #[cfg(test)]
    pub(crate) fn same_cpu_journals(&self, other: &Self) -> bool {
        self.transactions
            .journals
            .iter()
            .zip(&other.transactions.journals)
            .all(|(a, b)| *a.borrow() == *b.borrow())
    }
    #[cfg(test)]
    pub(crate) fn same_active_cpu_transfers(&self, other: &Self) -> bool {
        let a = &self.transactions;
        let b = &other.transactions;
        a.active == b.active
            && a.internal == b.internal
            && a.cpu_group == b.cpu_group
            && a.writes.iter().zip(&b.writes).all(|(x, y)| match (x, y) {
                (Some(x), Some(y)) => {
                    x.dmac == y.dmac && x.beats == y.beats && x.context == y.context
                }
                (None, None) => true,
                _ => false,
            })
            && a.journals.iter().zip(&b.journals).all(|(x, y)| {
                let x = x.borrow();
                let y = y.borrow();
                x.waiting == y.waiting
                    && x.pending_write == y.pending_write
                    && x.pipeline_wait == y.pipeline_wait
                    && x.completed == y.completed
            })
    }

    pub(crate) fn finish_cpu_transaction(&mut self, processor: Processor) {
        let journal = self.transactions.journals[processor as usize].get_mut();
        journal.operations.clear();
        journal.clocks.clear();
        journal.beats.clear();
        journal.errors.clear();
        journal.cursor = 0;
        journal.beat_cursor = 0;
        journal.waiting = None;
        journal.completed = false;
        journal.pipeline_wait = None;
        journal.operand_completion = None;
        journal.pending_write = None;
        journal.write_accepted = false;
        journal.irq = None;
        journal.nmi_cleared = false;
        journal.vector_waiting = None;
        if self.transactions.lock == Some(processor) {
            self.transactions.lock = None;
        }
        if self.transactions.cpu_group == Some(processor)
            && self.transactions.writes[processor as usize].is_none()
        {
            self.transactions.cpu_group = None;
        }
    }
    pub(super) fn cancel_scu_transaction(&mut self) {
        if self
            .transactions
            .active
            .as_ref()
            .is_some_and(|a| a.owner == Owner::Scu)
        {
            self.transactions.active = None;
        }
        self.transactions.scu = None;
        self.transactions.scu_units = std::array::from_fn(|_| None);
        self.transactions.scu_read_ahead = [0; 3];
    }
    /// The SCU bridges the CPU bus and the B-bus and buffers each DMA unit
    /// between its read and write phases. While a channel writes a buffered
    /// unit to the B-bus, the CPU bus is free for its next source read, so a
    /// High Work RAM read is charged only for the part not hidden behind the
    /// preceding B-bus writes (at least one clock). Any other cycle, or
    /// another channel's, breaks the overlap. This is a reference calibration,
    /// not a measured waveform: Mednafen charges almost nothing for these
    /// reads. The BIOS start-up animation copies up to 23,840 bytes of VDP1
    /// commands from High Work RAM in its VBlank-in handler and must finish
    /// before VDP1 latches the manual frame change; serial phases (14 clocks
    /// per longword) overran the blank by about 11 lines.
    fn scu_read_ahead(&mut self, channel: usize, address: u32, write: bool, clocks: u32) -> u32 {
        let credits = &mut self.transactions.scu_read_ahead;
        for (index, credit) in credits.iter_mut().enumerate() {
            if index != channel {
                *credit = 0;
            }
        }
        let Some(credit) = credits.get_mut(channel) else {
            return clocks;
        };
        if write && (0x05A0_0000..0x05FC_0000).contains(&address) {
            *credit = credit.saturating_add(clocks);
            clocks
        } else if !write && (0x0600_0000..0x0610_0000).contains(&address) {
            // The SCU fetches the next longword while it drives the previous
            // B-bus halfwords, so only one clock of the read remains visible.
            if std::mem::take(credit) != 0 {
                1
            } else {
                clocks
            }
        } else {
            *credit = 0;
            clocks
        }
    }
    pub(crate) fn cancel_cpu_transaction(&mut self, processor: Processor) {
        self.transactions.resetting[processor as usize] = false;
        self.transactions.reset_drains[processor as usize].clear();
        if self.transactions.reset_owner == Some(processor) {
            self.transactions.reset_owner = None;
        }
        self.instruction_word[processor as usize].set(None);
        self.transactions.write_errors[processor as usize] = None;
        if self.transactions.internal[processor as usize]
            .as_ref()
            .is_some_and(|a| matches!(a.owner, Owner::Cpu(p) | Owner::WriteAccept(p, false) if p == processor))
        {
            self.transactions.internal[processor as usize] = None;
        }
        if self.transactions.active.as_ref().is_some_and(
            |a| matches!(a.owner, Owner::Cpu(p) | Owner::Vector(p, _) | Owner::WriteBuffer(p, false) | Owner::ResetDrain(p) if p == processor),
        ) {
            self.transactions.active = None;
        }
        if self.transactions.writes[processor as usize]
            .as_ref()
            .is_some_and(|w| !w.dmac)
        {
            self.transactions.writes[processor as usize] = None;
        }
        self.finish_cpu_transaction(processor);
    }
    fn accept_buffered_write(&mut self, processor: Processor, dmac: bool) -> bool {
        let i = processor as usize;
        let journal = self.transactions.journals[i + if dmac { 2 } else { 0 }].get_mut();
        if self.transactions.writes[i].is_some() || journal.pending_write.is_none() {
            return false;
        }
        // The internal-bus acceptance state precedes notification. The BSC
        // owns the external data until its final physical beat completes.
        self.transactions.internal[i] = Some(Active {
            owner: Owner::WriteAccept(processor, dmac),
            transfer: *journal.pending_write.as_ref().unwrap().front().unwrap(),
            completes: self.main_clocks.wrapping_add(1),
        });
        self.transactions.writes[i] = Some(BufferedWrite {
            dmac,
            beats: journal.pending_write.take().unwrap(),
            context: journal.write_context,
        });
        if processor == Processor::Master && !dmac && self.loop_trace_active() {
            let write = self.transactions.writes[i].as_ref().unwrap();
            let first = write.beats.front().unwrap();
            let width = write.beats.iter().map(|b| b.width).sum();
            let value = write.beats.iter().fold(0u64, |v, b| {
                (v << (b.width * 8)) | u64::from(b.write.unwrap())
            }) as u32;
            self.loop_trace_store_accepted(write.context.0, first.address, width, value);
        }
        true
    }
    fn grant_self_refresh_master(&mut self) {
        let master = Processor::Master;
        let ordinary = |t: &Transfer| Bus::physical(t.address) < 0x0400_0000;
        if let Some(write) = &self.transactions.writes[0] {
            if !write.dmac
                && write.beats.front().is_some_and(ordinary)
                && self.grant_buffered_write(master)
            {
                self.transactions.dmac_yield = false;
            }
            return;
        }
        let waiting = self.transactions.journals[0].borrow().waiting;
        if self.transactions.internal[0].is_none()
            && let Some(t) = waiting.filter(ordinary)
        {
            self.grant_cpu_request(master, t);
        }
    }
    fn grant_cpu_request(&mut self, processor: Processor, transfer: Transfer) {
        if transfer.locked {
            self.transactions.lock = Some(processor);
        }
        self.grant_cpu_beat(processor, transfer, false);
        self.transactions.dmac_yield = false;
        self.transactions.previous = Some(processor);
    }
    fn grant_buffered_write(&mut self, processor: Processor) -> bool {
        if self.transactions.lock.is_some_and(|p| p != processor) {
            return false;
        }
        let Some(write) = &self.transactions.writes[processor as usize] else {
            return false;
        };
        let transfer = *write.beats.front().unwrap();
        let dmac = write.dmac;
        self.grant_cpu_beat(processor, transfer, dmac);
        self.transactions.active.as_mut().unwrap().owner = Owner::WriteBuffer(processor, dmac);
        self.transactions.previous = Some(processor);
        true
    }
    pub(crate) fn take_cpu_transaction_completion(&self, processor: Processor) -> bool {
        std::mem::take(
            &mut self.transactions.journals[processor as usize]
                .borrow_mut()
                .completed,
        )
    }
    // A private branch can only be suspended on its bounded IF wait.
    pub(super) fn cached_branch_window(&self, index: usize) -> Option<(u64, u64)> {
        let journal = self.transactions.journals[index].borrow();
        let (wait, end) = if let Some(wait) = journal.pipeline_wait {
            (wait.requested, wait.completes)
        } else if let [(Operation::PipelineWait(wait), Ok(0))] = journal.operations.as_slice() {
            (*wait, self.main_clocks)
        } else {
            return None;
        };
        let start = end.checked_sub(u64::from(wait))?;
        ((1..=8).contains(&wait) && (start..=end).contains(&self.main_clocks))
            .then_some((start, end))
    }

    pub(super) fn queue_cached_pipeline_wait(&mut self, processor: Processor, clocks: u32) {
        let journal = self.transactions.journals[processor as usize].get_mut();
        debug_assert!(journal.pipeline_wait.is_none() && !journal.completed && clocks != 0);
        journal.operations.clear();
        journal.pipeline_wait = Some(PipelineWait::new(clocks, self.main_clocks));
    }
    pub(crate) fn resume_cached_load(
        &mut self,
        processor: Processor,
        load: &CachedLoad,
    ) -> Result<u32, BusError> {
        let (address, width) = load.plan.operand.unwrap();
        let journal = self.transactions.journals[processor as usize].get_mut();
        journal.beat_cursor = 0;
        journal.operand_completion = load.scheduled.then_some(load.plan.at);
        #[cfg(test)]
        let direct = self.direct_cd_words;
        #[cfg(not(test))]
        let direct = true;
        if direct && load.cd_word {
            let physical = Bus::physical(address);
            let chip = &self.onchip[processor as usize];
            if chip.external_bus_width(physical) >= 2 {
                // Keep MA and the real sampled result in the ordinary beat
                // journal. CD reads can consume data or release CR4 here
                // only through the existing physical completion.
                let value = journal.schedule_beat(Transfer {
                    address,
                    width: 2,
                    first: true,
                    last: true,
                    unit_end: address + 2,
                    ..Transfer::default()
                })? as u16;
                let value = if chip.external_little_endian(physical) {
                    value.swap_bytes()
                } else {
                    value
                };
                self.for_cpu(processor)
                    .observe(address, 2, u32::from(value), false);
                #[cfg(test)]
                {
                    self.direct_cd_word_reads += 1;
                }
                return Ok(u32::from(value));
            }
        }
        let memory = CpuBus {
            bus: self,
            processor,
            cached: true,
            scheduled: true,
        };
        crate::cpu::read_operand(&memory, address, width)
    }
    pub(crate) fn resume_cached_store(
        &mut self,
        processor: Processor,
        pc: u32,
        store: &CachedStore,
    ) -> Result<(), BusError> {
        let (address, width) = store.plan.operand.unwrap();
        self.transactions.journals[processor as usize]
            .get_mut()
            .operand_completion = Some(store.plan.at);
        let mut memory =
            self.cached_store_memory(processor, pc, address, width as usize, store.value);
        crate::cpu::write_operand(&mut memory, address, width, store.value)
    }
    pub(crate) fn take_cpu_write_error(
        &mut self,
        processor: Processor,
    ) -> Option<crate::cpu::CpuError> {
        self.transactions.write_errors[processor as usize].take()
    }
    fn grant_cpu_internal(&mut self) {
        // H §§7.11.2–7.11.3/9.3: CPU and DMAC share this
        // processor's peripheral bus; the DMAC wins a simultaneous request.
        // Peripheral cycles are independent of the external bus unless UBC
        // monitoring reserves their internal bus for an external owner.
        // An already granted access cannot be displaced by a later request.
        for processor in [Processor::Master, Processor::Slave] {
            let i = processor as usize;
            // External operands cannot consume an internal grant. Do not
            // resolve DMA/UBC ownership when neither an internal operand nor
            // a buffered-write acceptance is requesting this bus.
            {
                let journal = self.transactions.journals[i].borrow();
                if journal.pending_write.is_none()
                    && journal.waiting.is_none_or(|t| t.address < 0xFFFF_FE00)
                {
                    continue;
                }
            }
            if self.onchip[i].reset_active()
                || self.transactions.internal[i].is_some()
                || self.external_monitor_owns_internal(processor)
                || (self.transactions.writes[i].is_none()
                    // H §9.3.4: after a cycle-steal unit the DMAC returns the
                    // bus, so a waiting CPU write is accepted before its next
                    // request. Otherwise the CPU could starve for a whole block.
                    && !(self.transactions.dmac_yield
                        && self.transactions.previous_dmac == Some(processor))
                    && !self.onchip[i].dma_stopped()
                    && !self.onchip[i].reset_active()
                    && self.onchip[i]
                        .dma
                        .requests_internal_bus(self.onchip[i].serial_dma_requests()))
                || self.transactions.active.as_ref().is_some_and(
                    |a| matches!(a.owner, Owner::Cpu(p) | Owner::Dmac(p) | Owner::DmacUnit(p) if p == processor),
                )
            {
                continue;
            }
            if self.accept_buffered_write(processor, false) {
                continue;
            }
            let waiting = self.transactions.journals[i].borrow().waiting;
            if let Some(transfer) = waiting.filter(|t| t.address >= 0xFFFF_FE00) {
                self.transactions.internal[i] = Some(Active {
                    owner: Owner::Cpu(processor),
                    transfer,
                    // CPU reads first determine the cycle on the cache bus;
                    // writes and DMAC cycles need no such extra state.
                    completes: self.main_clocks.wrapping_add(u64::from(
                        ((if transfer.write.is_some() { 1 } else { 2 })
                            + self.onchip[i].cpu_peripheral_wait(
                                transfer.address,
                                transfer.width,
                                transfer.write.is_some(),
                            ))
                        .max(self.operand_completion_wait(processor)),
                    )),
                });
            }
        }
    }
    /// Relaxed playback: no bus beat is active or can be granted, and no
    /// on-chip peripheral phase is in flight. Only a device event or a CPU
    /// can change this, so devices may then lag over VDP1 front changes.
    pub(crate) fn fast_bus_quiet(&self) -> bool {
        !self.scu.dma_pending() && self.fast_bus_free()
    }
    /// An SH-2 DMAC that cannot move while the SCU has the bus. Its unit
    /// waits for an external beat, or its last write for the bus, and the
    /// arbiter gives a pending SCU transfer the bus first: the allocator
    /// passes this DMAC by without preparing or accepting anything.
    fn dmac_stands(&self, processor: Processor) -> bool {
        let i = processor as usize;
        if self.transactions.dmac_owner.is_some() || self.onchip[i].reset_active() {
            return false;
        }
        if let Some(write) = &self.transactions.writes[i] {
            if !write.dmac {
                return false;
            }
            if self.retained_dmac_write_wait(processor) {
                return true;
            }
        }
        let journal = self.transactions.journals[i + 2].borrow();
        match journal.waiting {
            Some(transfer) => transfer.address < 0xFFFF_FE00,
            None => {
                journal.pending_write.is_none()
                    && !self.onchip[i]
                        .dma
                        .internal_request(self.onchip[i].serial_dma_requests())
            }
        }
    }
    /// The bus is free for a pending SCU transfer but for an SH-2 DMAC
    /// that stands between two of its beats, which the transfer precedes.
    fn scu_precedes_dmac(&self) -> bool {
        #[cfg(test)]
        if self.transactions.scu_waits_for_dmac {
            return false;
        }
        let stands = [Processor::Master, Processor::Slave]
            .map(|p| !self.dmac_quiescent(p) && self.dmac_stands(p));
        // The rest is `fast_bus_free` without its DMAC conditions.
        (stands[0] || stands[1])
            && self.transactions.active.is_none()
            && self.transactions.internal.iter().all(Option::is_none)
            && self.transactions.cpu_group.is_none()
            && self.transactions.reset_owner.is_none()
            && self
                .transactions
                .reset_drains
                .iter()
                .all(VecDeque::is_empty)
            && !self.onchip[0].refresh_pending()
            && [Processor::Master, Processor::Slave].into_iter().all(|p| {
                let journal = self.transactions.journals[p as usize].borrow();
                journal.pending_write.is_none()
                    && journal.waiting.is_none()
                    && journal.vector_waiting.is_none()
                    && (stands[p as usize]
                        || (self.dmac_quiescent(p)
                            && self.transactions.writes[p as usize].is_none()))
            })
    }
    /// Folds the arbiter, both on-chip units, the SCU and the clock into
    /// `slice_digest`, without the counters of the tests: two machines
    /// that must arbitrate alike are compared at every relaxed slice and
    /// not only where a test stops them.
    #[cfg(test)]
    pub(super) fn fold_slice_digest(&mut self) {
        use std::hash::{Hash, Hasher};
        let Some(digest) = self.slice_digest else {
            return;
        };
        let t = &mut self.transactions;
        let counters = (
            std::mem::take(&mut t.fast_dma_clocks),
            std::mem::take(&mut t.scu_waits_for_dmac),
            std::mem::take(&mut t.scu_beside_dmac),
            std::mem::take(&mut t.dmac_prefixes),
            std::mem::take(&mut t.dmac_units),
            std::mem::take(&mut t.dmac_word_units),
            std::mem::take(&mut t.dmac_write_wait_counts),
            std::mem::take(&mut t.local_journal_counts),
        );
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        digest.hash(&mut hasher);
        bincode::serialize(&*t).unwrap().hash(&mut hasher);
        (
            t.fast_dma_clocks,
            t.scu_waits_for_dmac,
            t.scu_beside_dmac,
            t.dmac_prefixes,
            t.dmac_units,
            t.dmac_word_units,
            t.dmac_write_wait_counts,
            t.local_journal_counts,
        ) = counters;
        bincode::serialize(&self.onchip).unwrap().hash(&mut hasher);
        bincode::serialize(&self.scu).unwrap().hash(&mut hasher);
        self.main_clocks.hash(&mut hasher);
        self.external_owner.get().map(|p| p as u8).hash(&mut hasher);
        self.fast_vdp1_busy
            .each_ref()
            .map(Cell::get)
            .hash(&mut hasher);
        self.sound_rendezvous.next_id.hash(&mut hasher);
        self.slice_digest = Some(hasher.finish());
    }
    /// No active grant or pending request outside the SCU.
    fn fast_bus_free(&self) -> bool {
        self.transactions.active.is_none()
            && self.transactions.internal.iter().all(Option::is_none)
            && !self.transactions.dmac_yield
            && self.transactions.cpu_group.is_none()
            && self.transactions.reset_owner.is_none()
            && self
                .transactions
                .reset_drains
                .iter()
                .all(VecDeque::is_empty)
            && self.transactions.writes.iter().all(Option::is_none)
            && !self.onchip[0].refresh_pending()
            && [Processor::Master, Processor::Slave].into_iter().all(|p| {
                let journal = self.transactions.journals[p as usize].borrow();
                journal.pending_write.is_none()
                    && journal.waiting.is_none()
                    && journal.vector_waiting.is_none()
                    && self.dmac_quiescent(p)
            })
    }

    /// Continue a retained 16-byte unit through as many whole longwords
    /// as fit before the next device edge. The caller excludes local grants
    /// and the other CPU's DMA. The fourth write needs a separate check:
    /// its acceptance can release ownership before the low half drains.
    fn block_prefix(&mut self, p: Processor, limit: u32) -> Option<u32> {
        let i = p as usize;
        let wait = self.transactions.dmac_read_wait[i]?;
        let Operation::DmaRead(addr, first, last) = wait.operation else {
            return None;
        };
        let src = addr & !15;
        let slot = ((addr - src) / 4) as usize;
        if first != (slot == 0) || last != (slot == 3) || !addr.is_multiple_of(4) {
            return None;
        }
        let dst = wait.unit.full_block_destination(src)?;
        if self.transactions.writes[i].is_some()
            || self.inline.is_some()
            || self.transactions.lock.is_some()
            || self.transactions.dmac_write_wait[i].is_some()
            || self.cpu_bus_clocks[i].get() != 0
            || self.external_owner.get() != Some(p)
            || src >= 0x4000_0000
            || dst >= 0x4000_0000
            || self.onchip[i].monitors_external_bus()
            || !self.dmac_pending_write_runtime()
            || !self.retained_dmac_read(p, &wait)
        {
            return None;
        }
        let source = Self::physical(src);
        let destination = Self::physical(dst);
        // VDP1 command and texture RAM has no display-slot waits. Keep
        // mirrored addresses on the ordinary path so the BSC sees its pins.
        let to_vdp1 = self.fast_running
            && destination == dst & 0x1FFF_FFFF
            && (vdp1::VRAM..=vdp1::VRAM + vdp1::VRAM_SIZE as u32 - 16).contains(&destination);
        if !matches!(Self::wram_port::<16>(source), Some((false, _)))
            || (!to_vdp1 && !(VRAM..=VRAM + 0x80000 - 16).contains(&destination))
            || (destination ^ (destination + 15)) & (1 << 18) != 0
            || self.onchip[i].external_bus_width(destination) != 4
            || self.onchip[i].external_little_endian(destination)
            || (!to_vdp1
                && !self
                    .raster
                    .vram_unwaited(self.vdp2.cpu_access_slots(destination), limit))
        {
            return None;
        }
        let journal = self.transactions.journals[i + 2].get_mut();
        let mut values = [0; 4];
        if journal.cursor != slot
            || journal.operations.len() != slot
            || journal.write_accepted
            || journal.pending_write.is_some()
            || journal.synchronous_stack
        {
            return None;
        }
        for (k, &(op, result)) in journal.operations.iter().enumerate() {
            if op != Operation::DmaRead(src + k as u32 * 4, k == 0, false) {
                return None;
            }
            values[k] = result.ok()?;
        }
        let high = Transfer {
            address: addr,
            width: 2,
            first,
            unit_end: addr + 4,
            ..Default::default()
        };
        let low = Transfer {
            address: addr + 2,
            first: false,
            last,
            ..high
        };
        // A slice may resume halfway through the longword. The high
        // half then comes from the bus journal, even if RAM has changed.
        let top = match (journal.beat_cursor, journal.beats.as_slice()) {
            (0, []) if wait.transfer == high => None,
            (1, [(t, Ok(v))]) if *t == high && wait.transfer == low => Some(*v),
            _ => return None,
        };
        let start = 2 * slot as u32 + u32::from(top.is_some());
        // Low RAM and VDP2 use neither the A-bus nor Sound. The owner
        // already holds the shared bus and both halves of the destination
        // port grant every slot. Only the BSC adds wait states here.
        // Refresh and other bus masters may win the arbitration between
        // the two halves of the last write after a cycle-steal release.
        let finish = self.onchip[i].dma.unopposed_block(wait.unit)
            && self.transactions.cpu_group.is_none()
            && !self.transactions.dmac_yield
            && !self.scu.dma_pending()
            && !self.onchip[0].refresh_pending()
            && self
                .transactions
                .reset_drains
                .iter()
                .all(VecDeque::is_empty)
            && !self.onchip[1 - i].monitors_external_bus()
            && self.transactions.writes[1 - i].is_none()
            && self.transactions.journals[..2].iter().all(|j| {
                let j = j.borrow();
                j.waiting.is_none() && j.pending_write.is_none() && j.vector_waiting.is_none()
            });
        let (elapsed, words, [read_end, times @ ..]) =
            self.onchip[i].commit_dmac_prefix(source, destination, limit, start, finish)?;
        let now = self.main_clocks;
        self.transactions.previous_dmac = Some(p);
        for (k, value) in values.iter_mut().enumerate().take(words).skip(slot) {
            let at = src + 4 * k as u32;
            let hi = if let Some(v) = top.filter(|_| k == slot) {
                v
            } else {
                let v = u32::from(u16::from_be_bytes(self.read::<2>(at).unwrap()));
                self.for_cpu(p).observe_external_data(at, 2, v, false);
                v
            };
            let lo = u32::from(u16::from_be_bytes(self.read::<2>(at + 2).unwrap()));
            self.for_cpu(p).observe_external_data(at + 2, 2, lo, false);
            *value = hi << 16 | lo;
            self.onchip[i].observe_access(at, 4, *value, false, false, false);
            self.transactions.journals[i + 2]
                .get_mut()
                .retain_operation(Operation::DmaRead(at, k == 0, k == 3), Ok(*value));
        }
        self.transactions.journals[i + 2].get_mut().completed = true;
        self.transactions.journals[i + 2].get_mut().waiting = None;
        self.transactions.dmac_read_wait[i] = None;
        let writes = words.saturating_sub(4);
        if writes != 0 {
            self.transactions.previous = Some(p);
            // No other request can use the single-entry buffer between
            // acceptance and drain. Publish each physical word at its own
            // clock, then observe the CPU-facing longword at its last phase.
            let offset = if to_vdp1 {
                // fast_advance charges the active beat after this span.
                // Charge only the completed writes to the VDP1 port here.
                self.charge_fast_vdp1_busy((true, false), elapsed - read_end);
                (destination - vdp1::VRAM) as usize
            } else {
                // All VDP2 words have the same raster position. Flush once
                // and send the update before the next video advance.
                self.before_video_write();
                (destination - VRAM) as usize
            };
            for (k, &value) in values.iter().enumerate().take(writes) {
                let at = dst + k as u32 * 4;
                self.for_cpu(p).note_write();
                if to_vdp1 {
                    // Ordinary VDP1 stores mark both the request and its
                    // acceptance for idle detection. Only acceptance notifies
                    // the issuing DMA monitor.
                    self.for_cpu(p).note_write();
                    self.onchip[i].observe_access(at, 4, value, true, false, false);
                }
                if k == 3 {
                    // The internal buffer accepts the fourth word one
                    // clock after the previous word drains, before either
                    // external half becomes visible.
                    self.main_clocks = now.wrapping_add(u64::from(times[5]) + 1);
                    self.finish_dmac_buffered_transfer(p, wait.unit, 16);
                } else {
                    self.transactions.journals[i + 2]
                        .get_mut()
                        .retain_operation(Operation::Write(at, 4, value), Ok(0));
                }
                self.main_clocks = now.wrapping_add(u64::from(times[2 * k]));
                let pos = offset + 4 * k;
                let bytes = value.to_be_bytes();
                let vram = if to_vdp1 {
                    &mut self.vdp1.vram[..]
                } else {
                    &mut self.vdp2.vram[..]
                };
                vram[pos..pos + 2].copy_from_slice(&bytes[..2]);
                self.main_clocks = now.wrapping_add(u64::from(times[2 * k + 1]));
                vram[pos + 2..pos + 4].copy_from_slice(&bytes[2..]);
                self.for_cpu(p).observe_external_data(at, 4, value, true);
            }
            #[cfg(any(test, feature = "video-worker"))]
            if !to_vdp1 && self.video_domain.is_some() {
                self.record_video_command(super::video_queue::Command::Vram {
                    offset,
                    bytes: self.vdp2.vram[offset..offset + 4 * writes].to_vec(),
                });
            }
        }
        self.main_clocks = now.wrapping_add(u64::from(elapsed));
        if words < 4 {
            let next = src + 4 * words as u32;
            let journal = self.transactions.journals[i + 2].get_mut();
            journal.current_operation = Some(Operation::DmaRead(next, false, words == 3));
            journal.beat_cursor = 0;
            journal.waiting = Some(Transfer {
                address: next,
                unit_end: next + 4,
                ..low
            });
            self.retain_dmac_read_wait(p);
        } else if words == 8 {
            // No master could take the offered slot. The ordinary grant
            // clears the yield before draining the last halfword.
            self.transactions.dmac_yield = false;
        } else {
            self.request_dmac_write::<4>(p, dst + 4 * writes as u32, values[writes]);
        }
        #[cfg(test)]
        {
            self.transactions.dmac_prefixes[words] += 1;
        }
        #[cfg(any(test, feature = "sound-worker"))]
        {
            self.sound_rendezvous.next_id += u64::from(2 * words as u32 - start);
            self.sound_rendezvous.active_id = self.sound_rendezvous.next_id;
        }
        #[cfg(test)]
        {
            self.transactions.fast_dma_clocks += u64::from(elapsed);
        }
        Some(elapsed)
    }
    /// At a unit boundary, take the whole 16-byte units from low RAM to
    /// VDP2 VRAM that complete strictly before the next device edge. The
    /// caller has excluded local grants and the other CPU's DMA. Everything
    /// the allocator could admit before the next unit's first read is
    /// excluded here, so it would only start that read, and nothing but the
    /// BSC waits between the beats. Each unit then has the timing and the
    /// effects that the ordinary first read and `block_prefix` give it; the
    /// journal ends each unit as empty as it began.
    fn block_units(&mut self, p: Processor, limit: u32) -> u32 {
        let i = p as usize;
        let serial = self.onchip[i].serial_dma_requests();
        let t = &self.transactions;
        if t.dmac_owner.is_some()
            || t.active.is_some()
            || t.internal.iter().any(Option::is_some)
            || t.writes.iter().any(Option::is_some)
            || t.lock.is_some()
            || t.cpu_group.is_some()
            || t.dmac_yield
            || t.reset_owner.is_some()
            || !t.reset_drains.iter().all(VecDeque::is_empty)
            || t.dmac_read_wait[i].is_some()
            || t.dmac_write_wait[i].is_some()
            || t.journals[..2].iter().any(|j| {
                let j = j.borrow();
                j.waiting.is_some() || j.pending_write.is_some() || j.vector_waiting.is_some()
            })
            || *t.journals[i + 2].borrow() != Journal::default()
            || self.inline.is_some()
            || self.cpu_bus_clocks[i].get() != 0
            || self.scu.dma_pending()
            || self.onchip[0].refresh_pending()
            || self.onchip[i].pending_wait_clocks() != 0
            || self.onchip.iter().any(|c| c.monitors_external_bus())
            || !self.dmac_pending_write_runtime()
        {
            return 0;
        }
        // The reference tail of a test counts its writes by the halfword.
        #[cfg(test)]
        if !self.dmac_read_tail {
            return 0;
        }
        let plan = self.onchip[i].bus_protocol();
        let now = self.main_clocks;
        // The clocks the bus is ahead of the devices, the raster among them.
        let ahead = u32::try_from(now.wrapping_sub(self.fast_devices_at)).unwrap_or(u32::MAX);
        let (mut elapsed, mut units) = (0, 0u32);
        // The beats the units replace: one grant each.
        #[cfg(any(test, feature = "sound-worker"))]
        let mut beats = 0;
        // The access timings of each half of VRAM, read when first needed.
        let mut slots = [None; 2];
        // Consecutive units reach the renderer as one update.
        #[cfg(any(test, feature = "video-worker"))]
        let mut sent = 0..0;
        while let Some((src, dst)) = self.onchip[i].dma.whole_block_unit(serial) {
            // Mirrored addresses stay on the ordinary path, where the BSC
            // sees the pins.
            let (source, destination) = (Self::physical(src), Self::physical(dst));
            if source != src
                || destination != dst & 0x1FFF_FFFF
                || dst >= 0x4000_0000
                // Low Work RAM as a 16-bit area, or High Work RAM as the
                // longword synchronous DRAM the BIOS makes of it.
                || !match Self::wram_port::<16>(source) {
                    Some((false, _)) => self.onchip[i].external_bus_width(source) == 2,
                    Some((true, _)) => self.onchip[i].longword_sdram(source),
                    None => false,
                }
                || !(VRAM..=VRAM + 0x80000 - 16).contains(&destination)
                || (destination ^ (destination + 15)) & (1 << 18) != 0
                || self.onchip[i].external_bus_width(destination) != 4
                || self.onchip[i].external_little_endian(destination)
            {
                break;
            }
            let slots = *slots[(destination >> 18 & 1) as usize]
                .get_or_insert_with(|| self.vdp2.cpu_access_slots(destination));
            if !self.raster.vram_unwaited(slots, limit) {
                break;
            }
            // The first beat on the shared bus claims it, as its grant does.
            let claim = self.external_owner.get() != Some(p);
            let clocks = self.onchip[i].plan_dmac_unit(&plan, source, destination, claim);
            // At a tie devices advance first. Lean playback takes the unit
            // whole all the same and keeps the bus until its last beat,
            // unless a displayed bank could make one of its writes wait:
            // the unit must end inside the blanking interval the raster is
            // in, where no write to the bank waits and no raster edge that
            // the unit crosses ends the interval. The raster is where the
            // devices were last advanced to, which the bus is ahead of by
            // the beats completed since: the unit ends that much later
            // than its own clocks say.
            // A refresh requested meanwhile is served after the unit; with
            // a second request inside the same unit the two would be one.
            let held = clocks >= limit - elapsed;
            if held
                && !(self.lean_units
                    && self.fast_running
                    && self
                        .raster
                        .vram_unwaited(slots, ahead.saturating_add(elapsed + clocks))
                    && u64::from(clocks) <= UNIT_HOLD_LIMIT
                    && self.onchip[0]
                        .refresh_period()
                        .is_none_or(|period| period > clocks))
            {
                break;
            }
            if claim {
                self.claim_external_bus(p);
            }
            self.onchip[i].restore_bus_protocol(&plan);
            let mut values = [0; 4];
            for (k, value) in values.iter_mut().enumerate() {
                // No other SH-2 monitors the shared bus for these halves.
                let at = src + 4 * k as u32;
                let hi = u32::from(u16::from_be_bytes(self.read::<2>(at).unwrap()));
                let lo = u32::from(u16::from_be_bytes(self.read::<2>(at + 2).unwrap()));
                *value = hi << 16 | lo;
                self.onchip[i].observe_access(at, 4, *value, false, false, false);
            }
            let acknowledged = self.onchip[i].dma.complete_whole_block_unit(serial);
            self.onchip[i].acknowledge_serial_dma(acknowledged);
            let offset = (destination - VRAM) as usize;
            if units == 0 {
                // No unit moves the raster: flush once for all of them.
                self.before_video_write();
            }
            self.fast_writes.set(self.fast_writes.get().wrapping_add(4));
            for (k, value) in values.iter().enumerate() {
                self.vdp2.vram[offset + 4 * k..offset + 4 * k + 4]
                    .copy_from_slice(&value.to_be_bytes());
            }
            #[cfg(any(test, feature = "video-worker"))]
            if self.video_domain.is_some() {
                if sent.end != offset {
                    self.send_vram(sent);
                    sent = offset..offset;
                }
                sent.end += 16;
            }
            units += 1;
            #[cfg(any(test, feature = "sound-worker"))]
            {
                beats += 8 + 16 / self.onchip[i].external_bus_width(source) as u64;
            }
            if held {
                self.transactions.active = Some(Active {
                    owner: Owner::DmacUnit(p),
                    transfer: Transfer {
                        first: true,
                        last: true,
                        ..Transfer::default()
                    },
                    completes: now.wrapping_add(u64::from(elapsed + clocks)),
                });
                break;
            }
            elapsed += clocks;
        }
        if units == 0 {
            return 0;
        }
        self.main_clocks = now.wrapping_add(u64::from(elapsed));
        #[cfg(any(test, feature = "video-worker"))]
        self.send_vram(sent);
        self.transactions.previous_dmac = Some(p);
        self.transactions.previous = Some(p);
        #[cfg(any(test, feature = "sound-worker"))]
        {
            self.sound_rendezvous.next_id += beats;
            self.sound_rendezvous.active_id = self.sound_rendezvous.next_id;
        }
        #[cfg(test)]
        {
            self.transactions.dmac_units += u64::from(units);
            self.transactions.fast_dma_clocks += u64::from(elapsed);
        }
        elapsed
    }
    /// At a unit boundary, take the whole word units from Work RAM to VDP2
    /// VRAM that complete strictly before the next device edge: a read, the
    /// buffer's acceptance of the word and its drain to VRAM, each with the
    /// clocks its ordinary grant gives it. The raster stands still until the
    /// devices catch up at `limit`, so every write waits for its access
    /// timing from the same position. The exclusions are those of
    /// `block_units`, but for the slot a finished unit offers: with nothing
    /// to take it, the allocator starts the next unit at once.
    fn word_units(&mut self, p: Processor, limit: u32) -> u32 {
        let i = p as usize;
        let serial = self.onchip[i].serial_dma_requests();
        let t = &self.transactions;
        if t.dmac_owner.is_some()
            || t.active.is_some()
            || t.internal.iter().any(Option::is_some)
            || t.writes.iter().any(Option::is_some)
            || t.lock.is_some()
            || t.cpu_group.is_some()
            || t.reset_owner.is_some()
            || !t.reset_drains.iter().all(VecDeque::is_empty)
            || t.dmac_read_wait[i].is_some()
            || t.dmac_write_wait[i].is_some()
            || t.journals[..2].iter().any(|j| {
                let j = j.borrow();
                j.waiting.is_some() || j.pending_write.is_some() || j.vector_waiting.is_some()
            })
            || *t.journals[i + 2].borrow() != Journal::default()
            || self.inline.is_some()
            || self.cpu_bus_clocks[i].get() != 0
            || self.scu.dma_pending()
            || self.onchip[0].refresh_pending()
            || self.onchip[i].pending_wait_clocks() != 0
            || self.onchip.iter().any(|c| c.monitors_external_bus())
            || !self.dmac_pending_write_runtime()
        {
            return 0;
        }
        // The reference tail of a test counts its writes by the halfword.
        #[cfg(test)]
        if !self.dmac_read_tail {
            return 0;
        }
        let plan = self.onchip[i].bus_protocol();
        let now = self.main_clocks;
        let (mut elapsed, mut units) = (0, 0u32);
        // The access timings of each half of VRAM, read when first needed.
        let mut slots = [None; 2];
        // Consecutive units reach the renderer as one update.
        #[cfg(any(test, feature = "video-worker"))]
        let mut sent = 0..0;
        while let Some((src, dst)) = self.onchip[i].dma.whole_word_unit(serial) {
            // Mirrored addresses stay on the ordinary path, where the BSC
            // sees the pins.
            let (source, destination) = (Self::physical(src), Self::physical(dst));
            if source != src
                || destination != dst & 0x1FFF_FFFF
                || dst >= 0x4000_0000
                // Low Work RAM as a 16-bit area, or High Work RAM as the
                // longword synchronous DRAM the BIOS makes of it.
                || !match Self::wram_port::<2>(source) {
                    Some((false, _)) => self.onchip[i].external_bus_width(source) == 2,
                    Some((true, _)) => self.onchip[i].longword_sdram(source),
                    None => false,
                }
                || !(VRAM..=VRAM + 0x80000 - 2).contains(&destination)
                || self.onchip[i].external_bus_width(destination) != 4
                || self.onchip[i].external_little_endian(destination)
            {
                break;
            }
            let slots = *slots[(destination >> 18 & 1) as usize]
                .get_or_insert_with(|| self.vdp2.cpu_access_slots(destination));
            // The first beat on the shared bus claims it, as its grant does.
            let claim = self.external_owner.get() != Some(p);
            // The drain waits for an access timing after the BSC's own waits.
            let raster = &self.raster;
            let (read, write) =
                self.onchip[i].plan_dmac_word(&plan, source, destination, claim, |waits| {
                    raster.vram_wait_clocks(slots, waits)
                });
            // The buffer accepts the word in the first clock of its drain.
            let clocks = read.max(1) + write.max(1);
            // At a tie devices advance first.
            if clocks >= limit - elapsed {
                break;
            }
            if claim {
                self.claim_external_bus(p);
            }
            self.onchip[i].restore_bus_protocol(&plan);
            let value = self.read::<2>(src).unwrap();
            self.onchip[i].observe_access(
                src,
                2,
                u32::from(u16::from_be_bytes(value)),
                false,
                false,
                false,
            );
            let acknowledged = self.onchip[i].dma.complete_whole_word_unit(serial);
            self.onchip[i].acknowledge_serial_dma(acknowledged);
            let offset = (destination - VRAM) as usize;
            if units == 0 {
                // No unit moves the raster: flush once for all of them.
                self.before_video_write();
            }
            self.fast_writes.set(self.fast_writes.get().wrapping_add(1));
            self.vdp2.vram[offset..offset + 2].copy_from_slice(&value);
            #[cfg(any(test, feature = "video-worker"))]
            if self.video_domain.is_some() {
                if sent.end != offset {
                    self.send_vram(sent);
                    sent = offset..offset;
                }
                sent.end += 2;
            }
            units += 1;
            elapsed += clocks;
        }
        if units == 0 {
            return 0;
        }
        self.main_clocks = now.wrapping_add(u64::from(elapsed));
        #[cfg(any(test, feature = "video-worker"))]
        self.send_vram(sent);
        self.transactions.previous_dmac = Some(p);
        self.transactions.previous = Some(p);
        // The last unit offers its slot as every unit does. Nothing can
        // take it: the caller's grant finds the board as this call did.
        self.transactions.dmac_yield = true;
        #[cfg(any(test, feature = "sound-worker"))]
        {
            self.sound_rendezvous.next_id += u64::from(2 * units);
            self.sound_rendezvous.active_id = self.sound_rendezvous.next_id;
        }
        #[cfg(test)]
        {
            self.transactions.dmac_word_units += u64::from(units);
            self.transactions.fast_dma_clocks += u64::from(elapsed);
        }
        elapsed
    }
    #[cfg(any(test, feature = "video-worker"))]
    fn send_vram(&mut self, range: std::ops::Range<usize>) {
        if !range.is_empty() {
            self.record_video_command(super::video_queue::Command::Vram {
                offset: range.start,
                bytes: self.vdp2.vram[range].to_vec(),
            });
        }
    }
    /// With no competitors, external monitors or intervening events, a
    /// credited high RAM read occupies one clock and the two VDP1 writes
    /// occupy one each (scu_read_ahead). At a tie devices go first.
    fn fast_scu_words(&mut self, limit: u32) -> Option<u32> {
        if limit <= 3 || !self.fast_running {
            return None;
        }
        let alone = self.fast_bus_free();
        if !(alone || self.scu_precedes_dmac())
            || self.transactions.lock.is_some()
            || self.onchip[0].inhibits_external_bus()
            || self.onchip[0].external_bus_width(HIGH_WRAM) != 4
            || self.transactions.scu_units.iter().any(Option::is_some)
            || !self.no_pipeline_wait()
            || self.onchip.iter().any(|c| c.monitors_external_bus())
        {
            return None;
        }
        let (channel, src, dst, words) = self
            .scu
            .take_vdp1_words(self.transactions.scu_read_ahead, (limit - 1) / 3)?;
        if self.external_owner.get().is_some() {
            self.release_external_bus();
        }
        for k in 0..words {
            let at = src + 4 * k;
            // Read-ahead hides waits, but the BSC still sees the address
            // and consumes the wait latch at each grant.
            self.onchip[0].external_access(at, 4, false, true, true);
            self.onchip[0].take_wait_clocks();
            self.main_clocks = self.main_clocks.wrapping_add(1);
            let value = self.read::<4>(at).expect("aligned high RAM");
            let offset = (dst + 4 * k - vdp1::VRAM) as usize;
            self.main_clocks = self.main_clocks.wrapping_add(1);
            self.vdp1.vram[offset..offset + 2].copy_from_slice(&value[..2]);
            self.main_clocks = self.main_clocks.wrapping_add(1);
            self.vdp1.vram[offset + 2..offset + 4].copy_from_slice(&value[2..]);
        }
        self.charge_fast_vdp1_busy((true, false), words * 2);
        // Each read consumes its channel's credit and clears all others.
        // Both halfwords replenish it before the next unit.
        self.transactions.scu_read_ahead = [0; 3];
        self.transactions.scu_read_ahead[channel] = 2;
        #[cfg(any(test, feature = "sound-worker"))]
        {
            self.sound_rendezvous.next_id += u64::from(words * 3);
            self.sound_rendezvous.active_id = self.sound_rendezvous.next_id;
        }
        #[cfg(test)]
        {
            self.transactions.fast_dma_clocks += u64::from(words * 3);
            self.transactions.scu_beside_dmac += u64::from(words) * u64::from(!alone);
        }
        Some(words * 3)
    }
    /// As `fast_scu_words`, into VDP2 VRAM. Each halfword write waits for
    /// a CPU access timing as its grant finds the raster, which stands
    /// still until the devices catch up at `limit`: every write of the
    /// span waits the same clocks, and the renderer is flushed once.
    fn fast_scu_vram_words(&mut self, limit: u32) -> Option<u32> {
        if limit <= 3
            || !self.fast_running
            || !self.fast_bus_free()
            || self.transactions.lock.is_some()
            || self.onchip[0].inhibits_external_bus()
            || self.onchip[0].external_bus_width(HIGH_WRAM) != 4
            || self.transactions.scu_units.iter().any(Option::is_some)
            || !self.no_pipeline_wait()
            || self.onchip.iter().any(|c| c.monitors_external_bus())
        {
            return None;
        }
        let (channel, src, dst, words) = self
            .scu
            .b_bus_words(self.transactions.scu_read_ahead, VRAM..VRAM + 0x80000)?;
        let write = self
            .raster
            .vram_wait_clocks(self.vdp2.cpu_access_slots(dst), 0)
            .saturating_add(1);
        let unit = write.saturating_mul(2).saturating_add(1);
        // The access timings are those of one half of VRAM.
        let words = words
            .min((limit - 1) / unit)
            .min(((dst | 0x3_FFFF) + 1 - dst) / 4);
        if words == 0 {
            return None;
        }
        self.scu.take_b_bus_words(channel, words);
        if self.external_owner.get().is_some() {
            self.release_external_bus();
        }
        // No write moves the raster: flush once for all of them.
        self.before_video_write();
        let offset = (dst - VRAM) as usize;
        for k in 0..words {
            let at = src + 4 * k;
            // Read-ahead hides waits, but the BSC still sees the address
            // and consumes the wait latch at each grant.
            self.onchip[0].external_access(at, 4, false, true, true);
            self.onchip[0].take_wait_clocks();
            self.main_clocks = self.main_clocks.wrapping_add(1);
            let value = self.read::<4>(at).expect("aligned high RAM");
            self.main_clocks = self.main_clocks.wrapping_add(u64::from(2 * write));
            let to = offset + 4 * k as usize;
            self.vdp2.vram[to..to + 4].copy_from_slice(&value);
        }
        #[cfg(any(test, feature = "video-worker"))]
        if self.video_domain.is_some() {
            self.send_vram(offset..offset + 4 * words as usize);
        }
        // Each read consumes its channel's credit and clears all others.
        // Both halfwords replenish it before the next unit.
        self.transactions.scu_read_ahead = [0; 3];
        self.transactions.scu_read_ahead[channel] = 2 * write;
        #[cfg(any(test, feature = "sound-worker"))]
        {
            self.sound_rendezvous.next_id += u64::from(words * 3);
            self.sound_rendezvous.active_id = self.sound_rendezvous.next_id;
        }
        #[cfg(test)]
        {
            self.transactions.fast_dma_clocks += u64::from(words * unit);
            self.transactions.scu_vram_words += u64::from(words);
            self.transactions.scu_vram_waited += u32::from(write > 1);
        }
        Some(words * unit)
    }
    /// SCU DMA from the CD block's data port to High Work RAM: two A-bus
    /// halfword reads and one longword write a unit. With no competitor,
    /// external monitor or intervening event, take the longwords that
    /// complete strictly before `limit`, each beat at its own clock and
    /// with the timing the ordinary grant gives it. At a tie devices go
    /// first.
    fn fast_scu_cd_words(&mut self, limit: u32) -> Option<u32> {
        if !self.fast_running
            || !self.fast_bus_free()
            || self.transactions.lock.is_some()
            || self.external_owner.get().is_some()
            || self.onchip[0].inhibits_external_bus()
            || self.onchip[0].pending_wait_clocks() != 0
            || self.transactions.scu_units.iter().any(Option::is_some)
            || self.transactions.scu_read_ahead != [0; 3]
            || !self.no_pipeline_wait()
            || self.onchip.iter().any(|c| c.monitors_external_bus())
            || self.scu.bus_width(crate::cd::DATA) != Some(2)
        {
            return None;
        }
        let (channel, mut destination, words) = self.scu.cd_words()?;
        if self.scu.bus_width(destination).is_some()
            || self.onchip[0].external_bus_width(destination) != 4
        {
            return None;
        }
        let mut elapsed = 0;
        for _ in 0..words {
            let (bsc, abus) = (self.onchip[0].bus_protocol(), self.scu.plan_cached_abus());
            let mut clocks = [0; 3];
            for (clocks, (address, width, write, first, last)) in clocks.iter_mut().zip([
                (crate::cd::DATA, 2, false, true, false),
                (crate::cd::DATA + 2, 2, false, false, true),
                (destination, 4, true, true, true),
            ]) {
                let base = self.onchip[0].external_access(address, width, write, first, last);
                let extra = self.scu.abus_access(address, width, write);
                self.onchip[0].add_external_wait_clocks(extra);
                *clocks = base
                    .saturating_add(self.onchip[0].take_wait_clocks())
                    .max(1);
            }
            if limit - elapsed <= clocks.iter().sum::<u32>() {
                // The ordinary grant times this longword's beats itself.
                self.onchip[0].restore_bus_protocol(&bsc);
                self.scu.commit_cached_abus(&abus);
                break;
            }
            let mut sampled = 0;
            for (k, clocks) in clocks.into_iter().enumerate() {
                self.main_clocks = self.main_clocks.wrapping_add(u64::from(clocks));
                if k < 2 {
                    let half = self
                        .read::<2>(crate::cd::DATA + 2 * k as u32)
                        .expect("the data port reads halfwords");
                    sampled = sampled << 16 | u32::from(u16::from_be_bytes(half));
                }
                if k == 0 {
                    continue;
                }
                let cycle = crate::scu::DmaCycle {
                    channel,
                    address: if k == 1 { crate::cd::DATA } else { destination },
                    width: 4,
                    value: (k == 2).then_some(sampled),
                };
                if k == 2 {
                    self.write_from(Processor::Master, destination, sampled.to_be_bytes())
                        .expect("High Work RAM stores longwords");
                }
                self.scu
                    .complete_dma_cycle(cycle, Ok(sampled))
                    .expect("a unit before the last raises nothing");
            }
            destination += 4;
            elapsed += clocks.iter().sum::<u32>();
            #[cfg(any(test, feature = "sound-worker"))]
            {
                self.sound_rendezvous.next_id += 3;
                self.sound_rendezvous.active_id = self.sound_rendezvous.next_id;
            }
        }
        #[cfg(test)]
        {
            self.transactions.fast_dma_clocks += u64::from(elapsed);
        }
        (elapsed != 0).then_some(elapsed)
    }
    /// Continue an owned memory unit while no device or CPU can run.
    /// The owner precedes refresh and SCU DMA. Each grant still reserves
    /// the physical bus and each beat completes at its own clock.
    pub(super) fn grant_fast_span(&mut self, limit: u32) -> Result<u32, ScuError> {
        #[cfg(test)]
        if self.transactions.single_dma_beat {
            self.grant_bus_transaction();
            return Ok(0);
        }
        if self.scu.dma_pending()
            && let Some(clocks) = self
                .fast_scu_words(limit)
                .or_else(|| self.fast_scu_vram_words(limit))
                .or_else(|| self.fast_scu_cd_words(limit))
        {
            self.grant_bus_transaction();
            return Ok(clocks);
        }
        let mut elapsed = 0;
        loop {
            elapsed += self.dmac_span(limit - elapsed)?;
            // Complete the granted beat here if only time separates it from
            // its end, and continue from the state the next span would find.
            let Some(clocks) = self.span_beat().filter(|&clocks| clocks < limit - elapsed) else {
                return Ok(elapsed);
            };
            self.main_clocks = self.main_clocks.wrapping_add(u64::from(clocks));
            elapsed += clocks;
            let active = self.transactions.active.take().unwrap();
            #[cfg(test)]
            if !matches!(active.owner, Owner::Refresh | Owner::DmacUnit(_)) {
                self.transactions.fast_dma_clocks += u64::from(clocks);
            }
            self.complete_bus_transaction(active)?;
        }
    }
    /// The SH-2 whose DMAC stands between two units of a block that
    /// `block_units` or `word_units` may take. Most spans find none.
    fn block_boundary(&self) -> Option<Processor> {
        [Processor::Master, Processor::Slave]
            .into_iter()
            .find(|&p| {
                let dma = &self.onchip[p as usize].dma;
                dma.block_ready() || dma.word_ready()
            })
    }
    /// Continue the DMAC units of one SH-2 while no device or other master
    /// can run, then let the allocator grant what comes next.
    fn dmac_span(&mut self, limit: u32) -> Result<u32, ScuError> {
        let mut elapsed = 0;
        let owner = self.transactions.dmac_owner;
        if let Some(p) = owner.or_else(|| self.block_boundary())
            && self.transactions.active.is_none()
            && self.transactions.internal.iter().all(Option::is_none)
            && self.transactions.reset_owner.is_none()
            && !self.onchip[0].inhibits_external_bus()
            && !self.onchip[p as usize].reset_active()
            && !self.onchip[p as usize].dma_stopped()
            && (p == Processor::Master || self.slave_enabled)
            && self.dmac_quiescent(if p == Processor::Master {
                Processor::Slave
            } else {
                Processor::Master
            })
        {
            let i = p as usize;
            if owner.is_none() {
                elapsed = if self.onchip[i].dma.block_ready() {
                    self.block_units(p, limit)
                } else {
                    self.word_units(p, limit)
                };
            } else if let Some(prefix) = self.block_prefix(p, limit) {
                elapsed = prefix + self.block_units(p, limit - prefix);
            }
            while self.transactions.dmac_owner == Some(p) {
                if let Some(wait) = self.transactions.dmac_read_wait[i]
                    && self.transactions.writes[i].is_none()
                    && self.retained_dmac_read(p, &wait)
                {
                    self.transactions.previous_dmac = Some(p);
                    self.grant_cpu_beat(p, wait.transfer, true);
                } else if !self.onchip[i].monitors_external_bus()
                    && self.retained_dmac_write_wait(p)
                {
                    let journal = self.transactions.journals[i + 2].get_mut();
                    let beats = self.transactions.writes[i]
                        .as_ref()
                        .map(|w| &w.beats)
                        .or(journal.pending_write.as_ref())
                        .unwrap();
                    let address = beats.front().unwrap().address;
                    if address >= 0x4000_0000
                        || !(VRAM..VRAM + 0x80000).contains(&Self::physical(address))
                    {
                        break;
                    }
                    self.accept_buffered_write(p, true);
                    assert!(self.grant_buffered_write(p));
                } else {
                    break;
                }
                #[cfg(any(test, feature = "sound-worker"))]
                {
                    self.sound_rendezvous.next_id += 1;
                    self.sound_rendezvous.active_id = self.sound_rendezvous.next_id;
                }
                let clocks = self
                    .transactions
                    .active
                    .as_ref()
                    .unwrap()
                    .clocks_left(self.main_clocks)
                    .max(1);
                // At a tie devices advance first. Leave both the external
                // beat and any internal acceptance to the ordinary path.
                if clocks >= limit - elapsed {
                    return Ok(elapsed);
                }
                #[cfg(test)]
                {
                    self.transactions.fast_dma_clocks += u64::from(clocks);
                }
                if let Some(accept) = self.transactions.internal[i].take() {
                    // The internal acceptance takes one clock. The occupied
                    // buffer prevents another acceptance during this drain.
                    self.main_clocks = self.main_clocks.wrapping_add(1);
                    self.complete_bus_transaction(accept)?;
                    if clocks > 1 && !self.retained_dmac_write_wait(p) {
                        // Acceptance may have finished the unit. Give any
                        // new local request its ordinary grant opportunity.
                        self.grant_bus_transaction();
                        return Ok(elapsed + 1);
                    }
                    self.main_clocks = self.main_clocks.wrapping_add(u64::from(clocks - 1));
                } else {
                    self.main_clocks = self.main_clocks.wrapping_add(u64::from(clocks));
                }
                elapsed += clocks;
                let active = self.transactions.active.take().unwrap();
                self.complete_bus_transaction(active)?;
            }
        }
        self.grant_bus_transaction();
        Ok(elapsed)
    }

    /// The clocks left of the active beat if the span can complete it as
    /// `fast_advance` would: a relaxed DMAC read of Work RAM, a DMAC write
    /// draining to VDP2 VRAM or a refresh, with no other completion due
    /// first and no VDP1 port to charge. At a tie devices advance first,
    /// so the caller takes only a beat that ends before its limit.
    fn span_beat(&self) -> Option<u32> {
        let active = self.transactions.active.as_ref()?;
        let address = Self::physical(active.transfer.address);
        let ours = match active.owner {
            Owner::Refresh | Owner::DmacUnit(_) => true,
            Owner::Dmac(_) => {
                active.transfer.write.is_none()
                    && active.transfer.address < 0x4000_0000
                    && Self::wram_port::<1>(address).is_some()
            }
            Owner::WriteBuffer(_, true) => {
                active.transfer.address < 0x4000_0000 && (VRAM..VRAM + 0x80000).contains(&address)
            }
            _ => false,
        };
        (ours
            && self.fast_running
            && self.transactions.internal.iter().all(Option::is_none)
            && self.no_pipeline_wait())
        .then(|| active.clocks_left(self.main_clocks).max(1))
    }

    /// True if the allocation is settled until another operation or clock
    /// and no live IRQ input changed. With the external bus already owned, a
    /// local CPU grant can settle the allocator without changing an IRQ.
    pub(crate) fn grant_bus_transaction(&mut self) -> bool {
        // Drop canceled DRAM work before allocating a replacement bus beat.
        // A retained manual-reset drain is still active and keeps its grant.
        self.request_sound_ram();
        #[cfg(any(test, feature = "sound-worker"))]
        self.observe_sound_rendezvous();
        if self.transactions.active.is_some()
            && (self.reuse_dmac_boundary_grant()
                || [Processor::Master, Processor::Slave].into_iter().all(|p| {
                    let i = p as usize;
                    let journal = self.transactions.journals[i].borrow();
                    journal.pending_write.is_none()
                        && journal.waiting.is_none_or(|t| t.address < 0xFFFF_FE00)
                        && self.dmac_quiescent(p)
                }))
        {
            return true;
        }
        // Cache hits and internal execution do not queue an external cycle.
        // An accepted group/drain, pending refresh or DMA still needs the
        // arbiter even when neither CPU has issued a request.
        if self.transactions.active.is_none()
            && !self.transactions.dmac_yield
            && self.transactions.cpu_group.is_none()
            && self.transactions.reset_owner.is_none()
            && self
                .transactions
                .reset_drains
                .iter()
                .all(VecDeque::is_empty)
            && self.transactions.writes.iter().all(Option::is_none)
            && !self.onchip[0].refresh_pending()
            && !self.scu.dma_pending()
            && [Processor::Master, Processor::Slave].into_iter().all(|p| {
                let journal = self.transactions.journals[p as usize].borrow();
                journal.pending_write.is_none()
                    && journal.waiting.is_none()
                    && journal.vector_waiting.is_none()
                    && self.dmac_quiescent(p)
            })
        {
            return true;
        }
        #[cfg(any(test, feature = "sound-worker"))]
        let had_active = self.transactions.active.is_some();
        let settled = self.allocate_bus_transaction();
        #[cfg(any(test, feature = "sound-worker"))]
        if !had_active && self.transactions.active.is_some() {
            self.sound_rendezvous.next_id += 1;
            self.sound_rendezvous.active_id = self.sound_rendezvous.next_id;
        }
        self.request_sound_ram();
        #[cfg(any(test, feature = "sound-worker"))]
        self.observe_sound_rendezvous();
        settled
    }
    // A live external DMA beat already owns the shared bus. With no
    // contender on either local peripheral bus, the allocator has no grant
    // to admit. Sound state has already been synchronized before this check.
    pub(crate) fn reuse_dmac_boundary_grant(&mut self) -> bool {
        #[cfg(test)]
        let enabled = self.dmac_settled_grant;
        #[cfg(not(test))]
        let enabled = true;
        if !enabled {
            return false;
        }
        let Some(active) = &self.transactions.active else {
            return false;
        };
        let owner = match active.owner {
            Owner::Dmac(processor) | Owner::DmacUnit(processor) => Some(processor),
            Owner::WriteBuffer(_, true) => None,
            _ => return false,
        };
        let address = Self::physical(active.transfer.address);
        if matches!(active.owner, Owner::DmacUnit(_)) {
            // Its Work RAM reads and VDP2 writes are already made.
        } else if active.transfer.write.is_none() {
            if !(LOW_WRAM..LOW_WRAM + WRAM_SIZE as u32).contains(&address)
                && !(HIGH_WRAM..HIGH_WRAM + WRAM_SIZE as u32).contains(&address)
            {
                return false;
            }
        } else if !(crate::vdp1::VRAM..crate::devices::VDP2 + 0x120).contains(&address) {
            return false;
        }

        for processor in [Processor::Master, Processor::Slave] {
            let i = processor as usize;
            // Both peripheral allocators defer to an already granted local
            // phase or this SH-2's own active, unbuffered external beat.
            if self.transactions.internal[i].is_some() || owner == Some(processor) {
                continue;
            }
            let cpu = self.transactions.journals[i].borrow();
            if cpu.pending_write.is_some() || cpu.waiting.is_some_and(|t| t.address >= 0xFFFF_FE00)
            {
                return false;
            }
            let dmac = self.transactions.journals[i + 2].borrow();
            if dmac.pending_write.is_some()
                || dmac.waiting.map_or_else(
                    || {
                        self.onchip[i]
                            .dma
                            .internal_request(self.onchip[i].serial_dma_requests())
                    },
                    |t| t.address >= 0xFFFF_FE00,
                )
            {
                return false;
            }
        }

        #[cfg(test)]
        {
            self.dmac_settled_grant_uses[usize::from(owner.is_none())] += 1;
        }
        true
    }

    #[cfg(any(test, feature = "sound-worker"))]
    pub(super) fn sound_input_inflight(&self) -> bool {
        self.transactions.active.as_ref().is_some_and(|active| {
            self.sound_input_address(active.transfer.address & 0x1FFF_FFFF, active.transfer.write)
        })
    }
    #[cfg(any(test, feature = "sound-worker"))]
    fn observe_sound_rendezvous(&mut self) {
        if !self.sound_rendezvous.enabled {
            return;
        }
        if let Some(active) = &self.transactions.active {
            let address = active.transfer.address & 0x1FFF_FFFF;
            if self.sound_input_address(address, active.transfer.write) {
                self.sound_rendezvous.last_input = self.sound.domain_reference_time();
                self.sound_rendezvous.last_input_cd = (0x0580_0000..0x0590_0000).contains(&address);
                self.sound_rendezvous
                    .expose(super::sound_rendezvous::Boundary {
                        kind: 0,
                        id: self.sound_rendezvous.active_id,
                        at: self.sound.domain_reference_time(),
                        address,
                        width: active.transfer.width as u32,
                        write: active.transfer.write,
                    });
            }
        }
    }
    fn allocate_bus_transaction(&mut self) -> bool {
        let mut prepared_local_dma = false;
        for processor in [Processor::Master, Processor::Slave] {
            let i = processor as usize;
            #[cfg(test)]
            let skip_blocked = self.skip_blocked_local_dma_write;
            #[cfg(not(test))]
            let skip_blocked = true;
            if skip_blocked
                && self.transactions.writes[i].is_some()
                && self.retained_dmac_write_wait(processor)
            {
                // The existing buffer prevents acceptance. The retained
                // request has no read phase or DMA state update to perform.
                #[cfg(test)]
                {
                    self.skipped_blocked_local_dma_writes += 1;
                }
                continue;
            }
            if self.onchip[i].reset_active()
                || self.transactions.internal[i].is_some()
                || self.external_monitor_owns_internal(processor)
                || self.transactions.active.as_ref().is_some_and(
                    |a| matches!(a.owner, Owner::Cpu(p) | Owner::Dmac(p) | Owner::DmacUnit(p) if p == processor),
                )
            {
                continue;
            }
            let waiting = self.transactions.journals[i + 2].borrow().waiting;
            let pending_write = self.transactions.journals[i + 2]
                .borrow()
                .pending_write
                .is_some();
            if waiting.is_some_and(|t| t.address < 0xFFFF_FE00)
                || (waiting.is_none()
                    && !pending_write
                    && !self.onchip[i]
                        .dma
                        .internal_request(self.onchip[i].serial_dma_requests()))
            {
                // Do not accept a new external request merely to find its
                // address while another master owns the external bus.
                continue;
            }
            prepared_local_dma = true;
            self.prepare_dmac(processor);
            if self.accept_buffered_write(processor, true) {
                continue;
            }
            let transfer = self.transactions.journals[i + 2].borrow().waiting;
            if let Some(transfer) = transfer.filter(|t| t.address >= 0xFFFF_FE00) {
                // H §9.3.5: internal peripheral access is one state, with
                // neither external T1/T2 nor BSC software/turnaround waits.
                self.transactions.internal[i] = Some(Active {
                    owner: Owner::Dmac(processor),
                    transfer,
                    completes: self.main_clocks.wrapping_add(
                        1 + u64::from(
                            self.onchip[i].dma_wait_clocks(transfer.address, transfer.width),
                        ),
                    ),
                });
                if self.transactions.dmac_owner == Some(processor) {
                    self.transactions.dmac_owner = None;
                }
            }
        }
        self.grant_cpu_internal();
        if self.transactions.active.is_some() {
            // Local CPU allocation either leaves each port unchanged or
            // occupies it. Peripheral reads/writes complete only after time
            // advances. DMA preparation can change request and IRQ state.
            return !prepared_local_dma;
        }
        if let Some(processor) = self.transactions.reset_owner {
            if !self.external_monitor_waits_for_internal() {
                self.grant_reset_drain(processor);
            }
            return false;
        }
        if let Some(processor) = self.transactions.cpu_group {
            if self.transactions.writes[processor as usize].is_some() {
                if !self.external_monitor_waits_for_internal() {
                    self.grant_buffered_write(processor);
                }
                return false;
            }
            // The interpreter resumes the same operand to queue the next
            // beat. An empty queue here is not a bus release.
            let transfer = self.transactions.journals[processor as usize]
                .borrow()
                .waiting;
            if let Some(transfer) = transfer
                && !self.external_monitor_waits_for_internal()
            {
                self.grant_cpu_beat(processor, transfer, false);
            }
            self.grant_cpu_internal();
            return false;
        }
        // A narrow operand already accepted by the BSC finishes before
        // self-refresh can inhibit a new external request (§§7.5.7/7.10).
        if self.onchip[0].inhibits_external_bus() {
            // H §§7.2.1, 7.5.7, 7.10: the master retains ownership.
            // CS0 and CS1 cannot select refreshable memory. The master
            // can still fetch ROM and program the SMPC through these areas.
            // Keep the full hold during exit recovery.
            if self.onchip[0].in_self_refresh()
                && !self.onchip[0].reset_active()
                && self.transactions.dmac_owner.is_none()
                && self
                    .transactions
                    .lock
                    .is_none_or(|p| p == Processor::Master)
                && !self.external_monitor_waits_for_internal()
            {
                self.grant_self_refresh_master();
            }
            self.grant_cpu_internal();
            return false;
        }
        if self.transactions.lock.is_none()
            && self.transactions.dmac_owner.is_none()
            && let Some(remaining) = self.onchip[0].grant_refresh()
        {
            // H §7.10: refresh precedes simultaneous external-master,
            // DMAC and CPU requests. A latched request cannot age while
            // waiting for a burst, narrow operand, cache fill or TAS.
            self.release_external_bus();
            self.scu.refresh_abus();
            self.transactions.active = Some(Active {
                owner: Owner::Refresh,
                transfer: Transfer {
                    address: 0,
                    width: 0,
                    write: None,
                    first: true,
                    last: true,
                    unit_end: 0,
                    locked: false,
                    bridge_read: false,
                    bridge_write: None,
                },
                completes: self.main_clocks.wrapping_add(u64::from(remaining)),
            });
            self.grant_cpu_internal();
            return false;
        }
        if self.external_monitor_waits_for_internal() {
            // Do not pass the external bus to a new master until an
            // already accepted peripheral cycle has released its monitor bus.
            // Refresh is BSC-local and does not drive an external data cycle.
            self.grant_cpu_internal();
            return false;
        }
        if self.transactions.lock.is_none()
            && self.transactions.dmac_owner.is_some()
            && self.grant_dmac()
        {
            self.grant_cpu_internal();
            return false;
        }
        if self.transactions.lock.is_none()
            && self.scu.dma_pending()
            && let Some(cycle) = self.scu.prepare_dma_cycle(self.cpu_ab_write_pending())
        {
            let mut first = true;
            let mut last = true;
            let cycle = if cycle.width == 0 {
                cycle
            } else {
                let physical_width = self
                    .scu
                    .bus_width(cycle.address)
                    .unwrap_or_else(|| self.onchip[0].external_bus_width(cycle.address))
                    .min(cycle.width);
                let unit = self.transactions.scu_units[cycle.channel].get_or_insert(ScuUnit {
                    cycle,
                    width: physical_width,
                    offset: 0,
                    sampled: 0,
                });
                first = unit.offset == 0;
                last = unit.offset + unit.width == unit.cycle.width;
                unit.physical_cycle()
            };
            let mut remaining = 2;
            if cycle.width != 0 {
                let write = cycle.value.is_some();
                if self.external_owner.get().is_some() {
                    self.release_external_bus();
                }
                // SCU accesses are physical, with the master BSC driving
                // CPU-bus RAM and the SCU driving A/B-bus selects.
                let vram_waits = if (VRAM..VRAM + 0x80000).contains(&cycle.address) {
                    self.raster
                        .vram_wait_clocks(self.vdp2.cpu_access_slots(cycle.address), 0)
                } else {
                    0
                };
                if write && (0x05C0_0000..0x05FC_0000).contains(&cycle.address) {
                    // The SCU drives VDP1/VDP2 write halfwords on the B-bus
                    // itself: no SH-2 area waits, idle turnaround or refresh
                    // apply. One clock per halfword plus VDP2 access-slot
                    // waits is Mednafen's calibration; see
                    // docs/hardware-conformance.md. Reads keep the BSC model.
                    remaining = 1 + vram_waits;
                } else {
                    let base = self.onchip[0].external_access(
                        cycle.address,
                        cycle.width,
                        write,
                        first,
                        last,
                    );
                    let extra = self
                        .scu
                        .abus_access(cycle.address, cycle.width, write)
                        .saturating_add(vram_waits);
                    self.onchip[0].add_external_wait_clocks(extra);
                    remaining = base
                        .saturating_add(self.onchip[0].take_wait_clocks())
                        .max(1);
                }
                remaining = self.scu_read_ahead(cycle.channel, cycle.address, write, remaining);
            }
            self.transactions.scu = Some(cycle);
            self.transactions.active = Some(Active {
                owner: Owner::Scu,
                transfer: Transfer {
                    address: cycle.address,
                    width: cycle.width,
                    write: cycle.value,
                    first,
                    last,
                    unit_end: 0,
                    locked: false,
                    bridge_read: false,
                    bridge_write: None,
                },
                completes: self.main_clocks.wrapping_add(u64::from(remaining)),
            });
            self.grant_cpu_internal();
            return false;
        }
        if self.transactions.lock.is_none() && !self.transactions.dmac_yield && self.grant_dmac() {
            self.grant_cpu_internal();
            return false;
        }
        self.grant_cpu_internal();
        // Round-robin at beat boundaries; TAS is the only retained CPU lock.
        let order = if self.transactions.previous == Some(Processor::Master) {
            [Processor::Slave, Processor::Master]
        } else {
            [Processor::Master, Processor::Slave]
        };
        for processor in order {
            if !self.transactions.reset_drains[processor as usize].is_empty()
                && self
                    .transactions
                    .lock
                    .is_none_or(|owner| owner == processor)
            {
                self.grant_reset_drain(processor);
                return false;
            }
            if self.onchip[processor as usize].reset_active() {
                continue;
            }
            if self.transactions.writes[processor as usize]
                .as_ref()
                .is_some_and(|w| !w.dmac)
                && self.grant_buffered_write(processor)
            {
                self.transactions.dmac_yield = false;
                return false;
            }
            if self.transactions.internal[processor as usize].is_some()
                || self.transactions.writes[processor as usize].is_some()
            {
                continue;
            }
            if self
                .transactions
                .lock
                .is_some_and(|owner| owner != processor)
            {
                continue;
            }
            if let Some((level, _)) = self.transactions.journals[processor as usize]
                .borrow()
                .vector_waiting
            {
                // H §5.2.3 fig5.4: no CS, no programmable waits or cache
                // accesses. The Saturn endpoint does not assert WAIT.
                self.release_external_bus();
                self.transactions.active = Some(Active {
                    owner: Owner::Vector(processor, level),
                    transfer: Transfer {
                        address: u32::from(level),
                        width: 0,
                        write: None,
                        first: true,
                        last: true,
                        unit_end: 0,
                        locked: false,
                        bridge_read: false,
                        bridge_write: None,
                    },
                    completes: self.main_clocks.wrapping_add(2),
                });
                self.transactions.previous = Some(processor);
                return false;
            }
            let Some(transfer) = self.transactions.journals[processor as usize]
                .borrow()
                .waiting
            else {
                continue;
            };
            if transfer.address >= 0xFFFF_FE00 {
                continue;
            }
            self.grant_cpu_request(processor, transfer);
            return false;
        }
        // Sleeping/cache-only CPUs need no external cycle. Cycle-steal must
        // continue in that case, without introducing a fabricated CPU access.
        if self.transactions.lock.is_none() {
            self.transactions.dmac_yield = false;
            self.grant_dmac();
        }
        false
    }
    fn cpu_ab_write_pending(&self) -> bool {
        // ST-210 §3 item12. Inspect both SH-2 queues at this arbitration
        // opportunity, including a second write waiting for buffer admission.
        // SCU registers, CPU-bus RAM and SH-2 DMAC writes do not qualify.
        let qualifies = |t: &Transfer| {
            t.write.is_some() && (0x0200_0000..0x05FC_0000).contains(&Self::physical(t.address))
        };
        (0..2).any(|i| {
            self.transactions.writes[i]
                .as_ref()
                .is_some_and(|w| !w.dmac && w.beats.iter().any(qualifies))
                || self.transactions.reset_drains[i].iter().any(qualifies)
                || {
                    let journal = self.transactions.journals[i].borrow();
                    journal.waiting.as_ref().is_some_and(qualifies)
                        || journal
                            .pending_write
                            .as_ref()
                            .is_some_and(|w| w.iter().any(qualifies))
                }
        })
    }
    fn operand_completion_wait(&self, processor: Processor) -> u32 {
        self.transactions.journals[processor as usize]
            .borrow()
            .operand_completion
            .unwrap_or(0)
            .saturating_sub(self.main_clocks) as u32
    }
    pub(crate) fn bus_transaction_deadline(&self) -> u32 {
        self.system_clock.deadline(self.bus_main_deadline()).max(1)
    }
    pub(super) fn no_pipeline_wait(&self) -> bool {
        self.transactions.journals[..2]
            .iter()
            .all(|journal| journal.borrow().pipeline_wait.is_none())
    }
    pub(super) fn bus_main_deadline(&self) -> u32 {
        let bus = self
            .transactions
            .active
            .iter()
            .chain(self.transactions.internal.iter().flatten())
            .map(|a| a.clocks_left(self.main_clocks))
            .min()
            .unwrap_or(u32::MAX);
        self.transactions.journals[..2]
            .iter()
            .filter_map(|j| {
                j.borrow()
                    .pipeline_wait
                    .map(|wait| wait.clocks_left(self.main_clocks))
            })
            .fold(bus, u32::min)
    }
    pub(super) fn advance_bus_transaction(&mut self) -> Result<(), ScuError> {
        // All grants use absolute completion clocks. A phase queued by
        // another completion is dated from the new boundary automatically.
        for journal in &mut self.transactions.journals[..2] {
            let journal = journal.get_mut();
            if let Some(wait) = journal.pipeline_wait
                && wait.clocks_left(self.main_clocks) == 0
            {
                journal
                    .operations
                    .push((Operation::PipelineWait(wait.requested), Ok(0)));
                journal.completed = true;
                journal.pipeline_wait = None;
            }
        }
        for i in 0..2 {
            if self.transactions.internal[i]
                .as_ref()
                .is_some_and(|a| a.clocks_left(self.main_clocks) == 0)
            {
                let active = self.transactions.internal[i].take().unwrap();
                self.complete_bus_transaction(active)?;
            }
        }
        if self
            .transactions
            .active
            .as_ref()
            .is_some_and(|a| a.clocks_left(self.main_clocks) == 0)
        {
            let sound_memory = self.transactions.active.as_ref().is_some_and(|active| {
                let physical = active.transfer.address & 0x1FFF_FFFF;
                (crate::sound::SOUND_RAM..crate::sound::SCSP).contains(&physical)
            });
            if sound_memory && !self.fast_running && !self.sound.main_ram_ready() {
                // Keep the accepted beat and sampled halves intact until the
                // retained memory result is ready. Recheck on the next main-clock edge;
                // PLL selection must not convert a reference wait into an
                // incorrect number of main clocks.
                self.transactions.active.as_mut().unwrap().completes =
                    self.main_clocks.wrapping_add(1);
                return Ok(());
            }
            let active = self.transactions.active.take().unwrap();
            self.complete_bus_transaction(active)?;
        }
        Ok(())
    }

    /// In relaxed playback a complete Work RAM word can request its
    /// buffered VDP2 write without replaying the DMAC adapter. The physical
    /// read has already reached external observers. Retain the sampled
    /// value even if the source changes before write acceptance.
    fn complete_dmac_word_read(&mut self, processor: Processor, t: Transfer) -> Option<()> {
        #[cfg(test)]
        if !self.dmac_word_read {
            return None;
        }
        let i = processor as usize;
        if !self.fast_running
            || t.width != 2
            || !t.first
            || !t.last
            || t.write.is_some()
            || t.locked
            || t.bridge_read
            || t.bridge_write.is_some()
            || t.address >= 0x4000_0000
            || t.unit_end != t.address + 2
            || self.inline.is_some()
            || self.transactions.lock == Some(processor)
            || (i == 1 && !self.slave_enabled)
            || self.onchip[i].reset_active()
            || self.onchip[i].dma_stopped()
            || !self.dmac_pending_write_runtime()
            || self.transactions.dmac_write_wait[i].is_some()
        {
            return None;
        }
        let chip = &self.onchip[i];
        let (source, destination) = chip.dma.pending_write_key()?.word_transfer()?;
        let physical = Self::physical(source);
        if source != t.address
            || destination >= 0x4000_0000
            || !(VRAM..VRAM + 0x80000).contains(&Self::physical(destination))
            || Self::wram_port::<2>(physical).is_none()
            || chip.external_bus_width(physical) < 2
            || chip.external_little_endian(physical)
        {
            return None;
        }
        let journal = self.transactions.journals[i + 2].get_mut();
        let read = Operation::Read(source, 2, false, false);
        if journal.current_operation != Some(read)
            || journal.cursor != 0
            || !journal.operations.is_empty()
            || journal.beat_cursor != 0
            || journal.write_accepted
            || journal.synchronous_stack
            || journal.pending_write.is_some()
        {
            return None;
        }
        let &[(beat, Ok(value))] = journal.beats.as_slice() else {
            return None;
        };
        if beat != t {
            return None;
        }
        // As in CpuBus::read16, publish the logical operand once. The
        // ordinary write path still owns byte order, acceptance and drain.
        chip.observe_access(source, 2, value, false, false, false);
        journal.retain_operation(read, Ok(value));
        self.request_dmac_write::<2>(processor, destination, value);
        #[cfg(test)]
        {
            self.dmac_direct_word_reads += 1;
        }
        Some(())
    }

    fn queue_dmac_read_tail(&mut self, processor: Processor, high: Transfer) -> bool {
        let i = processor as usize;
        if high.width != 2
            || high.address & 3 != 0
            || high.address >= 0x4000_0000
            || high.write.is_some()
            || high.last
            || high.locked
            || high.bridge_read
            || high.unit_end != high.address + 4
            || (i == 1 && !self.slave_enabled)
            || self.onchip[i].reset_active()
            || self.onchip[i].dma_stopped()
            || self.inline.is_some()
        {
            return false;
        }
        let address = Self::physical(high.address);
        if Self::wram_port::<2>(address).is_none()
            || self.onchip[i].external_bus_width(address) != 2
        {
            return false;
        }
        let journal = self.transactions.journals[i + 2].get_mut();
        let Some(Operation::DmaRead(base, first, last)) = journal.current_operation else {
            return false;
        };
        let slot = journal.operations.len();
        if base != high.address
            || first != high.first
            || first != (slot == 0)
            || last != (slot == 3)
            || journal.cursor != slot
            || journal.beat_cursor != 0
            || !matches!(journal.beats.as_slice(), [(_, Ok(_))])
            || self.transactions.dmac_write_wait[i].is_some()
            || !self.onchip[i].dma.continues_block_read(base, slot)
        {
            return false;
        }
        // The first physical half is retained in the real journal. The
        // next normal arbitration sees exactly the pending second half.
        journal.beat_cursor = 1;
        journal.waiting = Some(Transfer {
            address: base + 2,
            first: false,
            last,
            ..high
        });
        self.retain_dmac_read_wait(processor);
        #[cfg(test)]
        {
            self.dmac_read_tails += 1;
        }
        true
    }

    // Keep the 16-byte DMA continuation separate during Rust's Wasm code
    // generation. The Web build then applies the standard Binaryen optimizer.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn advance_dmac_block_read(&mut self, processor: Processor, low: Transfer) -> Option<()> {
        let i = processor as usize;
        if low.width != 2
            || low.address & 3 != 2
            || low.address >= 0x4000_0000
            || low.write.is_some()
            || low.first
            || low.locked
            || low.bridge_read
            || low.unit_end != low.address + 2
            || (i == 1 && !self.slave_enabled)
            || self.onchip[i].reset_active()
            || self.onchip[i].dma_stopped()
            || self.inline.is_some()
        {
            return None;
        }
        let journal = self.transactions.journals[i + 2].get_mut();
        let op @ Operation::DmaRead(address, first, last) = journal.current_operation? else {
            return None;
        };
        let slot = journal.operations.len();
        if slot > 3
            || address + 2 != low.address
            || first != (slot == 0)
            || last != (slot == 3)
            || low.last != last
            || journal.cursor != slot
            || journal.beat_cursor != 1
            || self.transactions.dmac_write_wait[i].is_some()
            || !self.onchip[i].dma.continues_block_read(address, slot)
        {
            return None;
        }
        let [(high, Ok(upper)), (sampled_low, Ok(lower))] = journal.beats.as_slice() else {
            return None;
        };
        if high.address != address
            || high.width != 2
            || high.first != first
            || high.last
            || high.unit_end != low.unit_end
            || *sampled_low != low
        {
            return None;
        }
        let physical = Self::physical(address);
        let next_address = address + 4;
        let next_physical = Self::physical(next_address);
        let chip = &self.onchip[i];
        if Self::wram_port::<4>(physical).is_none() || chip.external_bus_width(physical) != 2 {
            return None;
        }
        let first_write = if last {
            if self.transactions.lock == Some(processor)
                || journal.synchronous_stack
                || journal.pending_write.is_some()
                || journal.write_accepted
            {
                return None;
            }
            let (source, destination) = chip.dma.pending_write_key()?.first_block_write(address)?;
            if destination >= 0x4000_0000
                || !(VRAM..VRAM + 0x80000).contains(&Self::physical(destination))
                || !journal
                    .operations
                    .iter()
                    .enumerate()
                    .all(|(index, &(op, result))| {
                        op == Operation::DmaRead(
                            source.wrapping_add(index as u32 * 4),
                            index == 0,
                            false,
                        ) && result.is_ok()
                    })
            {
                return None;
            }
            match journal.operations[0].1 {
                Ok(value) => Some((destination, value)),
                Err(_) => unreachable!(),
            }
        } else {
            if Self::wram_port::<4>(next_physical).is_none()
                || chip.external_bus_width(next_physical) != 2
            {
                return None;
            }
            None
        };
        let mut value = upper << 16 | lower;
        if chip.external_little_endian(physical) {
            value = value.swap_bytes();
        }
        // The physical halves already reached their original observers.
        // Retain the logical word and notify the owning on-chip monitor at
        // the same completion before requesting the next real bus phase.
        chip.observe_access(address, 4, value, false, false, false);
        journal.retain_operation(op, Ok(value));
        if let Some((destination, value)) = first_write {
            self.request_dmac_write::<4>(processor, destination, value);
            #[cfg(test)]
            {
                self.dmac_terminal_reads += 1;
            }
            return Some(());
        }
        journal.current_operation = Some(Operation::DmaRead(next_address, false, slot == 2));
        journal.beat_cursor = 0;
        journal.waiting = Some(Transfer {
            address: next_address,
            unit_end: next_address + 4,
            ..low
        });
        self.retain_dmac_read_wait(processor);
        #[cfg(test)]
        {
            self.dmac_block_read_words += 1;
        }
        Some(())
    }

    fn advance_dmac_buffered_store(&mut self, processor: Processor) -> Option<()> {
        let i = processor as usize;
        let proof = self.transactions.dmac_write_wait[i]?;
        if self.transactions.lock == Some(processor)
            || self.inline.is_some()
            || self.onchip[i].reset_active()
            || self.onchip[i].dma_stopped()
            || (i == 1 && !self.slave_enabled)
            || self.onchip[i].dma.pending_write_key() != Some(proof.unit)
        {
            return None;
        }
        let journal = self.transactions.journals[i + 2].get_mut();
        let Operation::Write(address, width, terminal_value) = proof.operation else {
            return None;
        };
        if !journal.write_accepted
            || journal.current_operation != Some(proof.operation)
            || journal.cursor != journal.operations.len()
            || journal.pending_write.is_some()
            || journal.waiting.is_some()
            || !journal.beats.is_empty()
        {
            return None;
        }
        if width == 2 {
            let (source, destination) = proof.unit.word_transfer()?;
            if destination != address {
                return None;
            }
            // The retained value came from the physical read. The real
            // buffer has accepted the VDP2 write and still owns its drain.
            if journal.operations.as_slice()
                != [(Operation::Read(source, 2, false, false), Ok(terminal_value))]
                || source >= 0x4000_0000
                || Self::wram_port::<2>(Self::physical(source)).is_none()
                || address >= 0x4000_0000
                || !(crate::devices::VRAM..0x05F0_0000).contains(&Self::physical(address))
            {
                return None;
            }
            self.finish_dmac_buffered_transfer(processor, proof.unit, 2);
            #[cfg(test)]
            {
                self.dmac_terminal_words += 1;
            }
            return Some(());
        }
        if width != 4 {
            return None;
        }
        let slot = journal.operations.len().checked_sub(4)?;
        if slot == 3 {
            let (source, destination) = proof.unit.full_block_last_write(address)?;
            let reads = &journal.operations[..4];
            if reads[3].1 != Ok(terminal_value)
                || !reads.iter().enumerate().all(|(index, &(op, result))| {
                    op == Operation::DmaRead(
                        source.wrapping_add(index as u32 * 4),
                        index == 0,
                        index == 3,
                    ) && result.is_ok()
                })
                || !journal.operations[4..]
                    .iter()
                    .enumerate()
                    .all(|(index, &(op, result))| {
                        let Ok(value) = reads[index].1 else {
                            return false;
                        };
                        op == Operation::Write(destination.wrapping_add(index as u32 * 4), 4, value)
                            && result == Ok(0)
                    })
                || Self::wram_port::<4>(Self::physical(source)).is_none()
                || !(VRAM..VRAM + 0x80000).contains(&Self::physical(destination))
                || !(VRAM..VRAM + 0x80000).contains(&Self::physical(address))
            {
                return None;
            }
            // Every prior logical phase is retained and the final write was
            // just accepted by the real buffer. Finish with the same DMAOR,
            // channel, request acknowledgement and cycle-steal bookkeeping.
            self.finish_dmac_buffered_transfer(processor, proof.unit, 16);
            #[cfg(test)]
            {
                self.dmac_terminal_blocks += 1;
            }
            return Some(());
        }
        let (source, destination) = proof.unit.next_block_write(address, slot)?;
        let &(Operation::DmaRead(recorded, false, last), Ok(value)) =
            journal.operations.get(slot + 1)?
        else {
            return None;
        };
        if recorded != source
            || last != (slot == 2)
            || Self::wram_port::<4>(Self::physical(source)).is_none()
            || !(VRAM..VRAM + 0x80000).contains(&Self::physical(address))
            || !(VRAM..VRAM + 0x80000).contains(&Self::physical(destination))
        {
            return None;
        }
        // Consume the actual internal acceptance, then stage the following
        // logical word from the real reads retained in this DMA unit.
        journal.write_accepted = false;
        journal.retain_operation(proof.operation, Ok(0));
        self.request_dmac_write::<4>(processor, destination, value);
        #[cfg(test)]
        {
            self.dmac_block_write_words += 1;
        }
        Some(())
    }

    fn finish_dmac_buffered_transfer(
        &mut self,
        processor: Processor,
        unit: crate::onchip::PendingWriteKey,
        size: u32,
    ) {
        let i = processor as usize;
        let chip = &mut self.onchip[i];
        let serial = chip.serial_dma_requests();
        let acknowledged = chip.dma.complete_buffered_dual(unit, size);
        let burst = chip.dma.burst_requested(serial);
        chip.acknowledge_serial_dma(acknowledged);
        self.finish_dmac_journal(processor, burst, true);
        self.transactions.dmac_write_wait[i] = None;
    }

    fn request_dmac_write<const WIDTH: usize>(
        &mut self,
        processor: Processor,
        destination: u32,
        value: u32,
    ) {
        let i = processor as usize;
        let journal = self.transactions.journals[i + 2].get_mut();
        journal.current_operation = Some(Operation::Write(destination, WIDTH, value));
        journal.beat_cursor = 0;
        let mut memory = CpuBus {
            bus: self,
            processor,
            cached: false,
            scheduled: true,
        };
        let result = match WIDTH {
            2 => memory.write16(destination, value as u16),
            4 => memory.write32(destination, value),
            _ => unreachable!(),
        };
        assert_eq!(result, Err(BusError::Pending));
        self.transactions.dmac_write_wait[i] = self.dmac_write_wait(processor);
    }

    fn complete_bus_transaction(&mut self, active: Active) -> Result<(), ScuError> {
        if let Owner::Vector(processor, level) = active.owner {
            // Only an IVECF transaction reaches the board endpoint. Internal
            // autovector selection supplies no acknowledgement to the SCU.
            let vector = self.scu.acquire_vector(level);
            let journal = self.transactions.journals[processor as usize].get_mut();
            let (accepted_level, architectural_vector) = journal.vector_waiting.unwrap();
            assert_eq!(level, accepted_level);
            journal.operations.push((
                Operation::InterruptVector(level, architectural_vector),
                Ok(u32::from(vector)),
            ));
            // This separate journal record distinguishes acquisition from an
            // ordinary memory read without inventing a memory-mapped address.
            journal.vector_waiting = None;
            journal.completed = true;
            return Ok(());
        }
        if matches!(active.owner, Owner::Refresh | Owner::DmacUnit(_)) {
            return Ok(());
        }
        if let Owner::WriteAccept(processor, dmac) = active.owner {
            let i = processor as usize;
            let journal = self.transactions.journals[i + if dmac { 2 } else { 0 }].get_mut();
            journal.write_accepted = true;
            journal.completed = true;
            if dmac {
                #[cfg(test)]
                let direct = self.dmac_read_tail;
                #[cfg(not(test))]
                let direct = true;
                if !direct || self.advance_dmac_buffered_store(processor).is_none() {
                    self.prepare_dmac(processor);
                }
            }
            return Ok(());
        }
        let t = active.transfer;
        let processor = match active.owner {
            Owner::Cpu(p) | Owner::Dmac(p) | Owner::WriteBuffer(p, _) | Owner::ResetDrain(p) => p,
            Owner::WriteAccept(_, _) | Owner::Vector(_, _) | Owner::DmacUnit(_) => unreachable!(),
            Owner::Scu | Owner::Refresh => Processor::Master,
        };
        let result = if !self.fast_running
            && (crate::sound::SOUND_RAM..crate::sound::SCSP).contains(&(t.address & 0x1FFF_FFFF))
        {
            self.sound.complete_main_ram()
        } else if matches!(active.owner, Owner::Cpu(_)) && t.address >= 0xFFFF_FE00 {
            let mut memory = self.for_cpu(processor);
            if let Some(value) = t.write {
                match t.width {
                    1 => memory.write8(t.address, value as u8),
                    2 => memory.write16(t.address, value as u16),
                    _ => memory.write32(t.address, value),
                }
                .map(|_| value)
            } else {
                match t.width {
                    1 => memory.read8(t.address).map(u32::from),
                    2 => memory.read16(t.address).map(u32::from),
                    _ => memory.read32(t.address),
                }
            }
        } else if matches!(active.owner, Owner::Dmac(_)) && t.address >= 0xFFFF_FE00 {
            let chip = &mut self.onchip[processor as usize];
            if let Some(value) = t.write {
                match t.width {
                    1 => chip.write8(t.address, value as u8),
                    2 => chip.write16(t.address, value as u16),
                    _ => chip.dma_write32(t.address, value),
                }
                .map(|_| value)
            } else {
                match t.width {
                    1 => chip.read8(t.address).map(u32::from),
                    2 => chip.read16(t.address).map(u32::from),
                    _ => chip.dma_read32(t.address),
                }
            }
        } else if t.width == 0 {
            Ok(0)
        } else if t.width == 2 && t.write.is_some() && (0xFFFF8000..0xFFFFC000).contains(&t.address)
        {
            self.onchip[processor as usize]
                .write_sdram_mode(t.address)
                .map(|_| t.write.unwrap())
        } else if let Some(value) = t.write {
            let result = match t.width {
                1 => self.write_from(processor, t.address, [value as u8]),
                2 => self.write_from(processor, t.address, (value as u16).to_be_bytes()),
                _ => self.write_from(processor, t.address, value.to_be_bytes()),
            };
            match result {
                Ok(()) | Err(BusError::ReadOnly { .. }) => Ok(value),
                Err(e) => Err(e),
            }
        } else {
            match t.width {
                1 => self.read::<1>(t.address).map(|b| u32::from(b[0])),
                2 => self
                    .read::<2>(t.address)
                    .map(|b| u32::from(u16::from_be_bytes(b))),
                _ => self.read::<4>(t.address).map(u32::from_be_bytes),
            }
        };
        // Observe only completed physical cycles, never instruction replay or
        // debugger peeks. No memory is read to recover PC, operand or value.
        if Bus::physical(t.address) == SCU + 0x60
            && let Some(trace) = &mut self.dstp_trace
            && trace.len() < 64
        {
            let (source, pc, operand, kind) = match active.owner {
                Owner::Cpu(p) => {
                    let journal = self.transactions.journals[p as usize].borrow();
                    let operand = match journal.current_operation {
                        Some(Operation::Read(a, w, _, _)) => Some((a, w)),
                        Some(Operation::Write(a, w, _) | Operation::StackWrite(a, w, _)) => {
                            Some((a, w))
                        }
                        _ => None,
                    };
                    (
                        format!("{p:?} SH-2"),
                        Some(journal.write_context.0),
                        operand,
                        if t.write.is_none() && (!t.first || !t.last) {
                            "cache line-fill"
                        } else {
                            "direct"
                        },
                    )
                }
                Owner::WriteBuffer(p, false) => (
                    format!("{p:?} SH-2"),
                    Some(
                        self.transactions.writes[p as usize]
                            .as_ref()
                            .unwrap()
                            .context
                            .0,
                    ),
                    Some((t.address, t.width)),
                    "buffered write",
                ),
                Owner::Dmac(p) | Owner::WriteBuffer(p, true) => {
                    (format!("{p:?} SH-2 DMAC"), None, None, "DMA")
                }
                Owner::Scu => ("SCU DMA/DSP".to_owned(), None, None, "DMA"),
                Owner::ResetDrain(p) => (
                    format!("{p:?} reset drain"),
                    Some(self.transactions.reset_context[p as usize].0),
                    None,
                    "reset drain",
                ),
                _ => unreachable!(),
            };
            trace.push(format!("clock={} source={source} PC={pc:08X?} operand={operand:08X?} {kind} {} address=0x{:08X} physical=0x{:08X} width={} value={:08X?} result={result:08X?}",
                self.main_clocks, if t.write.is_some() { "write" } else { "read" },
                t.address, Bus::physical(t.address), t.width, t.write));
        }
        if let Owner::ResetDrain(processor) = active.owner {
            if let Ok(value) = result
                && !t.bridge_read
            {
                self.for_cpu(processor).observe_write_phase(t, value);
            }
            // No architectural instruction or next burst unit resumes on reset.
            if let Err(source) = result {
                let i = processor as usize;
                let (pc, vector) = self.transactions.reset_context[i];
                self.transactions.write_errors[i] = Some(match vector {
                    Some(vector) => crate::cpu::CpuError::ExceptionEntry { pc, vector, source },
                    None => crate::cpu::CpuError::Bus { pc, source },
                });
                self.transactions.reset_drains[i].clear();
            }
            if self.transactions.reset_drains[processor as usize].is_empty() {
                self.transactions.reset_owner = None;
            }
        } else if let Owner::WriteBuffer(processor, dmac) = active.owner {
            // Invalid device accesses remain observable diagnostics even when
            // the issuing CPU has retired; they never become silent no-ops.
            let value = match result {
                Ok(value) => value,
                Err(source) => {
                    let i = processor as usize;
                    let (pc, vector) = self.transactions.writes[i].take().unwrap().context;
                    if dmac {
                        self.onchip[i].dma.buffer_error();
                        self.cpu_dma_errors[i] = true;
                        self.cancel_dmac_transaction(processor);
                    } else {
                        self.transactions.write_errors[i] = Some(match vector {
                            Some(vector) => {
                                crate::cpu::CpuError::ExceptionEntry { pc, vector, source }
                            }
                            None => crate::cpu::CpuError::Bus { pc, source },
                        });
                    }
                    if self.transactions.cpu_group == Some(processor) {
                        self.transactions.cpu_group = None;
                    }
                    return Ok(());
                }
            };
            self.for_cpu(processor).observe_write_phase(t, value);
            let i = processor as usize;
            let write = self.transactions.writes[i].as_mut().unwrap();
            assert_eq!(write.beats.pop_front(), Some(t));
            if write.beats.is_empty() {
                self.transactions.writes[i] = None;
                if self.transactions.cpu_group == Some(processor) {
                    self.transactions.cpu_group = None;
                }
            }
        } else if active.owner == Owner::Scu {
            if let Ok(value) = result
                && t.width != 0
            {
                for chip in &self.onchip {
                    chip.observe_access(
                        Bus::physical(t.address),
                        t.width,
                        value,
                        t.write.is_some(),
                        false,
                        true,
                    );
                }
            }
            let cycle = self.transactions.scu.take().unwrap();
            if cycle.width == 0 {
                self.scu.complete_dma_cycle(cycle, result)?;
            } else {
                let unit = self.transactions.scu_units[cycle.channel].as_mut().unwrap();
                if let Ok(value) = result {
                    unit.sampled = if cycle.width == 4 {
                        value
                    } else {
                        unit.sampled << (cycle.width * 8) | value
                    };
                    unit.offset += cycle.width;
                }
                if result.is_err() || unit.offset == unit.cycle.width {
                    let unit = self.transactions.scu_units[cycle.channel].take().unwrap();
                    self.scu
                        .complete_dma_cycle(unit.cycle, result.map(|_| unit.sampled))?;
                }
            }
        } else {
            if matches!(active.owner, Owner::Cpu(_))
                && (t.last || result.is_err())
                && self.transactions.cpu_group == Some(processor)
            {
                self.transactions.cpu_group = None;
            }
            if let Ok(value) = result {
                if !t.bridge_read {
                    self.for_cpu(processor).observe_external_data(
                        t.address,
                        t.width,
                        value,
                        t.write.is_some(),
                    );
                } else if t.address & 2 != 0 {
                    let (previous, high) = *self.transactions.journals[processor as usize]
                        .borrow()
                        .beats
                        .last()
                        .expect("bridge high word");
                    assert!(previous.bridge_read && previous.address + 2 == t.address);
                    if let Ok(high) = high {
                        self.for_cpu(processor).observe_external_data(
                            t.address - 2,
                            4,
                            high << 16 | value,
                            false,
                        );
                    }
                }
            }
            let index = processor as usize
                + if matches!(active.owner, Owner::Dmac(_)) {
                    2
                } else {
                    0
                };
            let journal = self.transactions.journals[index].get_mut();
            let retained = journal.retain_result(result);
            journal.beats.push((t, retained));
            journal.waiting = None;
            journal.completed = true;
            if matches!(active.owner, Owner::Dmac(_)) {
                self.transactions.dmac_read_wait[processor as usize] = None;
                #[cfg(test)]
                let queue_tail = self.dmac_read_tail;
                #[cfg(not(test))]
                let queue_tail = true;
                if !queue_tail
                    || !(self.complete_dmac_word_read(processor, t).is_some()
                        || self.queue_dmac_read_tail(processor, t)
                        || self.advance_dmac_block_read(processor, t).is_some())
                {
                    self.prepare_dmac(processor);
                }
            }
        }
        Ok(())
    }
}
impl CpuBus<'_> {
    fn observe_write_phase(&self, t: Transfer, value: u32) {
        if let Some(payload) = t.bridge_write {
            if t.address + t.width as u32 == t.unit_end {
                self.observe_external_data(t.unit_end - 4, 4, payload, true);
            }
        } else {
            self.observe_external_data(t.address, t.width, value, t.write.is_some());
        }
    }
    pub(super) fn nmi_stack_in_self_refresh(&self, address: u32) -> bool {
        let physical = Bus::physical(address);
        if self.processor != Processor::Master
            || !(HIGH_WRAM..0x0800_0000).contains(&physical)
            || !self.bus.onchip[0].sdram_asleep(physical)
        {
            return false;
        }
        let journal = self.bus.transactions.journals[0].borrow();
        // The one-shot NMI clear flag may already have been consumed
        // before the first stack MA. The replay log retains its source.
        journal.synchronous_stack
            && journal
                .operations
                .iter()
                .any(|(op, _)| *op == Operation::ClearNmi)
    }
    pub(super) fn buffered_write_locked(&self) -> bool {
        self.bus.transactions.lock == Some(self.processor)
            || self.bus.transactions.journals[self.journal_index()]
                .borrow()
                .synchronous_stack
    }
    pub(super) fn buffered_external_write<const N: usize>(
        &self,
        address: u32,
        bytes: [u8; N],
    ) -> Result<(), BusError> {
        let mut journal = self.bus.transactions.journals[self.journal_index()].borrow_mut();
        if journal.write_accepted {
            journal.write_accepted = false;
            return Ok(());
        }
        let cpu_width = self.bus.onchip[self.processor as usize]
            .external_bus_width(Bus::physical(address))
            .min(N);
        // ST-097 §3.2: memory devices transfer at most one word per phase.
        // ST-210 item32 preserves narrow strobes; item03 excludes VDP1 MMIO.
        let bridge = cpu_width == 4 && Self::video_memory(address);
        let width = if bridge { 2 } else { cpu_width };
        let payload = bridge.then(|| bytes.iter().fold(0, |v, b| v << 8 | u32::from(*b)));
        if self.cached
            && self.processor == Processor::Master
            && journal.pending_write.is_none()
            && self.bus.loop_trace_active()
        {
            let value = bytes.iter().fold(0u32, |v, b| (v << 8) | u32::from(*b));
            self.bus
                .loop_trace_store_request(journal.write_context.0, address, N, value);
        }
        journal.pending_write.get_or_insert_with(|| {
            bytes
                .chunks(width)
                .enumerate()
                .map(|(i, bytes)| Transfer {
                    address: address + (i * width) as u32,
                    width,
                    write: Some(bytes.iter().fold(0, |v, b| v << 8 | u32::from(*b))),
                    first: i == 0,
                    last: (i + 1) * width == N,
                    unit_end: address + N as u32,
                    locked: false,
                    bridge_read: false,
                    bridge_write: payload,
                })
                .collect()
        });
        Err(BusError::Pending)
    }
    fn journal_index(&self) -> usize {
        self.processor as usize + if self.cached { 0 } else { 2 }
    }
    pub(super) fn scheduled_external(
        &self,
        address: u32,
        width: usize,
        write: Option<u32>,
        first: bool,
        last: bool,
        locked: bool,
    ) -> Result<u32, BusError> {
        let transfer = Transfer {
            address,
            width,
            write,
            first,
            last,
            unit_end: address + width as u32,
            locked,
            bridge_read: false,
            bridge_write: None,
        };
        self.scheduled_transfer(transfer)
    }
    pub(super) fn scheduled_transfer(&self, transfer: Transfer) -> Result<u32, BusError> {
        self.bus.transactions.journals[self.journal_index()]
            .borrow_mut()
            .schedule_beat(transfer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(b: &mut Bus, p: Processor, address: u32) -> Result<u8, BusError> {
        b.replay_cpu(p).read8(address)
    }
    fn write(b: &mut Bus, p: Processor, address: u32, value: u8) -> Result<(), BusError> {
        b.replay_cpu(p).write8(address, value)
    }
    fn complete(b: &mut Bus) {
        b.grant_bus_transaction();
        let clocks = b.bus_transaction_deadline();
        assert_ne!(clocks, u32::MAX);
        b.advance_clocks(clocks).unwrap();
    }
    #[test]
    fn a_real_peripheral_transfer_keeps_its_deadline_across_main_clock_wrap() {
        let mut bus = Bus::default();
        let p = Processor::Master;
        let address = crate::onchip::FRT + 1;
        bus.main_clocks = u64::MAX - 1;
        assert_eq!(bus.replay_cpu(p).read8(address), Err(BusError::Pending));
        bus.grant_bus_transaction();
        assert_eq!(bus.bus_main_deadline(), 2);
        bus.main_clocks = bus.main_clocks.wrapping_add(1);
        bus.advance_bus_transaction().unwrap();
        assert_eq!(bus.bus_main_deadline(), 1);
        assert!(!bus.take_cpu_transaction_completion(p));
        bus.main_clocks = bus.main_clocks.wrapping_add(1);
        bus.advance_bus_transaction().unwrap();
        assert_eq!(bus.bus_main_deadline(), u32::MAX);
        assert!(bus.take_cpu_transaction_completion(p));
        assert_eq!(bus.replay_cpu(p).read8(address), Ok(0));
    }

    #[test]
    fn adjacent_clock_observations_replay_the_same_phases_after_late_resume() {
        let mut b = Bus::default();
        let p = Processor::Master;
        let attempt = |b: &mut Bus| {
            let mut memory = b.replay_cpu(p);
            let start = memory.sh2_clock().unwrap();
            assert_eq!(memory.sh2_clock(), Some(start));
            memory.sh2_write_context(HIGH_WRAM, None);
            assert_eq!(memory.sh2_clock(), Some(start));
            memory.sh2_pipeline_wait(5)?;
            let after = memory.sh2_clock().unwrap();
            assert_eq!(memory.sh2_clock(), Some(after));
            Ok((start, after))
        };
        assert_eq!(attempt(&mut b), Err(BusError::Pending));
        b.advance_clocks(3).unwrap();
        assert_eq!(attempt(&mut b), Err(BusError::Pending));
        b.advance_clocks(4).unwrap();
        assert_eq!(attempt(&mut b), Ok((0, 7)));
        b.advance_clocks(10).unwrap();
        assert_eq!(attempt(&mut b), Ok((0, 7)));
        b.finish_cpu_transaction(p);
        assert_eq!(attempt(&mut b), Err(BusError::Pending));
        b.advance_clocks(5).unwrap();
        assert_eq!(attempt(&mut b), Ok((17, 22)));
    }

    #[test]
    fn queued_pipeline_wait_deadlines_are_rebased_with_the_private_cpu() {
        let mut source = Bus::default();
        let mut later = Bus::default();
        for (bus, clock) in [(&mut source, 32), (&mut later, 1024)] {
            bus.set_slave_enabled(true);
            bus.main_clocks = clock;
            assert_eq!(
                bus.replay_cpu(Processor::Slave).sh2_pipeline_wait(5),
                Err(BusError::Pending)
            );
        }
        let origin = source.private_transaction().unwrap();
        assert!(later.private_transaction_matches(&origin, 1024 - 32));
        assert!(!later.private_transaction_matches(&origin, 1024 - 31));
        later.restore_private_transaction(origin.rebase_into_storage(
            PrivateTransaction {
                journal: Journal::default(),
                active: None,
                retained: None,
                clocks: 0,
            },
            1024 - 32,
        ));
        later.main_clocks += 4;
        later.advance_bus_transaction().unwrap();
        assert_eq!(later.bus_main_deadline(), 1);
        assert!(!later.take_cpu_transaction_completion(Processor::Slave));
        later.main_clocks += 1;
        later.advance_bus_transaction().unwrap();
        assert!(later.take_cpu_transaction_completion(Processor::Slave));
        assert_eq!(
            later.replay_cpu(Processor::Slave).sh2_pipeline_wait(5),
            Ok(())
        );
    }

    #[test]
    fn pipeline_waits_are_cpu_local_replayed_once_and_canceled_by_reset() {
        for p in [Processor::Master, Processor::Slave] {
            let other = if p == Processor::Master {
                Processor::Slave
            } else {
                Processor::Master
            };
            let mut b = Bus::default();
            assert_eq!(b.replay_cpu(p).sh2_pipeline_wait(0), Ok(()));
            assert_eq!(b.replay_cpu(p).sh2_pipeline_wait(5), Err(BusError::Pending));
            // The wait has no external/internal bus owner. Another CPU's
            // SCI write finishes in one cycle while this CPU is stalled.
            assert_eq!(
                write(&mut b, other, 0xFFFFFE01, 0x5A),
                Err(BusError::Pending)
            );
            b.grant_bus_transaction();
            assert!(b.transactions.active.is_none());
            assert!(b.transactions.internal[p as usize].is_none());
            b.advance_clocks(1).unwrap();
            assert_eq!(write(&mut b, other, 0xFFFFFE01, 0x5A), Ok(()));
            assert!(!b.take_cpu_transaction_completion(p));
            b.finish_cpu_transaction(other);
            b.advance_clocks(3).unwrap();
            assert!(!b.take_cpu_transaction_completion(p));
            assert_eq!(b.bus_transaction_deadline(), 1);
            b.advance_clocks(1).unwrap();
            assert!(b.take_cpu_transaction_completion(p));
            assert_eq!(b.replay_cpu(p).sh2_pipeline_wait(5), Ok(()));
            b.advance_clocks(100).unwrap();
            assert_eq!(b.replay_cpu(p).sh2_pipeline_wait(5), Ok(()));
            assert!(!b.take_cpu_transaction_completion(p));
            b.finish_cpu_transaction(p);

            assert_eq!(b.replay_cpu(p).sh2_pipeline_wait(5), Err(BusError::Pending));
            b.advance_clocks(2).unwrap();
            b.cancel_cpu_transaction(p);
            b.advance_clocks(20).unwrap();
            assert!(!b.take_cpu_transaction_completion(p));
            assert_eq!(b.replay_cpu(p).sh2_pipeline_wait(5), Err(BusError::Pending));
            b.system_reset();
            b.advance_clocks(20).unwrap();
            assert!(!b.take_cpu_transaction_completion(p));
        }
    }
    #[test]
    fn operand_completion_bounds_are_cpu_local_replayed_and_canceled_by_reset() {
        use crate::onchip;

        fn bounded_read(b: &mut Bus, p: Processor, end: u64) -> Result<u32, BusError> {
            let memory = b.replay_cpu(p);
            assert!(memory.sh2_schedule_memory_access(onchip::DMAC, false, end));
            memory.read32(onchip::DMAC)
        }
        for p in [Processor::Master, Processor::Slave] {
            let other = if p == Processor::Master {
                Processor::Slave
            } else {
                Processor::Master
            };
            let mut b = Bus::default();
            b.set_slave_enabled(true);
            b.for_cpu(p).write32(onchip::DMAC, 3).unwrap();
            assert_eq!(bounded_read(&mut b, p, 5), Err(BusError::Pending));
            assert_eq!(
                write(&mut b, other, 0xFFFFFE01, 0x5A),
                Err(BusError::Pending)
            );
            b.advance_clocks(1).unwrap();
            assert_eq!(write(&mut b, other, 0xFFFFFE01, 0x5A), Ok(()));
            b.finish_cpu_transaction(other);
            b.advance_clocks(3).unwrap();
            assert!(!b.take_cpu_transaction_completion(p));
            assert_eq!(bounded_read(&mut b, p, 5), Err(BusError::Pending));
            b.for_cpu(p).write32(onchip::DMAC, 7).unwrap();
            b.advance_clocks(1).unwrap();
            assert_eq!(bounded_read(&mut b, p, 5), Ok(7));
            b.for_cpu(p).write32(onchip::DMAC, 11).unwrap();
            assert_eq!(bounded_read(&mut b, p, 5), Ok(7));
            b.finish_cpu_transaction(p);

            assert_eq!(bounded_read(&mut b, p, 100), Err(BusError::Pending));
            b.advance_clocks(1).unwrap();
            b.cancel_cpu_transaction(p);
            b.advance_clocks(20).unwrap();
            assert!(!b.take_cpu_transaction_completion(p));
            assert_eq!(b.replay_cpu(p).read32(onchip::DMAC), Err(BusError::Pending));
            b.advance_clocks(2).unwrap();
            assert_eq!(b.replay_cpu(p).read32(onchip::DMAC), Ok(11));
            b.finish_cpu_transaction(p);

            assert_eq!(bounded_read(&mut b, p, 100), Err(BusError::Pending));
            b.system_reset();
            b.set_slave_enabled(true);
            assert_eq!(b.replay_cpu(p).read32(onchip::DMAC), Err(BusError::Pending));
            b.advance_clocks(2).unwrap();
            assert_eq!(b.replay_cpu(p).read32(onchip::DMAC), Ok(0));
        }
    }
    #[test]
    fn queued_reads_sample_at_completion_and_waiting_writes_never_publish_early() {
        let mut b = Bus::default();
        let at = HIGH_WRAM | 0x20000000;
        assert_eq!(
            write(&mut b, Processor::Master, at, 42),
            Err(BusError::Pending)
        );
        assert_eq!(read(&mut b, Processor::Slave, at), Err(BusError::Pending));
        b.grant_bus_transaction();
        b.advance_clocks(7).unwrap();
        assert_eq!(b.read8(at), Ok(0));
        b.advance_clocks(1).unwrap();
        assert_eq!(b.read8(at), Ok(42));
        assert_eq!(write(&mut b, Processor::Master, at, 42), Ok(()));
        b.finish_cpu_transaction(Processor::Master);
        complete(&mut b);
        assert_eq!(read(&mut b, Processor::Slave, at), Ok(42));
        // Completed results are sampled data, never fresh host reads on replay.
        b.write8(at, 99).unwrap();
        assert_eq!(read(&mut b, Processor::Slave, at), Ok(42));
        b.finish_cpu_transaction(Processor::Slave);
        assert_eq!(read(&mut b, Processor::Slave, at), Err(BusError::Pending));
        complete(&mut b);
        assert_eq!(read(&mut b, Processor::Slave, at), Ok(99));
    }
    #[test]
    fn replay_does_not_consume_a_cd_fifo_word_twice_when_a_later_operand_stalls() {
        for data in [crate::cd::DATA, crate::cd::WORD_DATA] {
            let mut b = Bus::default();
            b.cd.mount(
                crate::media::Media::iso(include_bytes!("../../web/star-collector.iso")).unwrap(),
            );
            for (offset, value) in [(0x18, 0x0200), (0x1C, 0), (0x20, 0), (0x24, 0)] {
                b.cd.write16(crate::cd::REGISTERS + offset, value).unwrap();
            }
            b.advance_clocks(1075).unwrap();
            assert_eq!(
                b.replay_cpu(Processor::Master).read16(data),
                Err(BusError::Pending)
            );
            complete(&mut b);
            {
                let m = b.replay_cpu(Processor::Master);
                assert_eq!(m.read16(data), Ok(0x4100));
                assert_eq!(m.read32(HIGH_WRAM | 0x20000000), Err(BusError::Pending));
            }
            complete(&mut b);
            {
                let m = b.replay_cpu(Processor::Master);
                assert_eq!(m.read16(data), Ok(0x4100));
                assert_eq!(m.read32(HIGH_WRAM | 0x20000000), Ok(0));
            }
            b.finish_cpu_transaction(Processor::Master);
            // The next word is still track1's FAD150, not a third FIFO word.
            assert_eq!(b.cd.read16(crate::cd::DATA), Ok(150));
        }
    }
    #[test]
    fn tas_owns_read_write_interval_and_cancellation_releases_a_waiting_peer() {
        let mut b = Bus::default();
        let at = HIGH_WRAM | 0x20000000;
        assert_eq!(
            b.replay_cpu(Processor::Master).tas_read8(at),
            Err(BusError::Pending)
        );
        assert_eq!(read(&mut b, Processor::Slave, at), Err(BusError::Pending));
        complete(&mut b);
        {
            let mut m = b.replay_cpu(Processor::Master);
            assert_eq!(m.tas_read8(at), Ok(0));
            assert_eq!(m.write8(at, 0x80), Err(BusError::Pending));
        }
        complete(&mut b); // round robin cannot hand the locked bus to the slave
        assert_eq!(b.read8(at), Ok(0x80));
        b.cancel_cpu_transaction(Processor::Master);
        complete(&mut b);
        assert_eq!(read(&mut b, Processor::Slave, at), Ok(0x80));
    }
    #[test]
    fn pending_and_granted_writes_are_cancelled_by_cpu_reset_without_later_effects() {
        for grant in [false, true] {
            let mut b = Bus::default();
            let at = HIGH_WRAM | 0x20000000;
            assert_eq!(
                write(&mut b, Processor::Slave, at, 42),
                Err(BusError::Pending)
            );
            if grant {
                b.grant_bus_transaction();
                b.advance_clocks(3).unwrap();
            }
            b.set_slave_enabled(false);
            b.advance_clocks(100).unwrap();
            assert_eq!(b.read8(at), Ok(0));
            assert_eq!(b.bus_transaction_deadline(), u32::MAX);
        }
    }
}

#[cfg(test)]
mod dma_tests {
    use super::*;
    #[test]
    fn scu_cpu_bus_units_use_programmed_byte_word_and_longword_physical_deadlines() {
        // H §§7.2.2/7.3.1; SCU §2.1. Reset ordinary CS3 timing:
        // setup2, N reads of8, N writes of8 plus initial read/write IW=2.
        for (config, width, expected, completion) in [
            (0x7c, 1, 0x11bbccdd, 68),
            (0xbc, 2, 0x1122ccdd, 36),
            (0xfc, 4, 0x11223344, 20),
        ] {
            for index in 0..3 {
                for chunk in [1, 3, 8, 64] {
                    let mut b = Bus::default();
                    b.for_cpu(Processor::Master)
                        .write32(0xffffffe4, 0xa55a0000 | config)
                        .unwrap();
                    b.write32(HIGH_WRAM + 0x100, 0x11223344).unwrap();
                    channel(&mut b, index, false);
                    elapse(&mut b, 10, chunk);
                    b.write32(HIGH_WRAM + 0x100, 0xaabbccdd).unwrap();
                    let first_write = 12 + (4 / width) * 8;
                    elapse(&mut b, first_write - 11, chunk);
                    assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0));
                    elapse(&mut b, 1, chunk);
                    let mask = u32::MAX << ((4 - width) * 8);
                    assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(expected & mask));
                    if width < 4 {
                        assert_eq!(b.read32(SCU + 0xa4), Ok(0));
                        elapse(&mut b, completion - first_write - 1, chunk);
                        assert_eq!(b.read32(SCU + 0xa4), Ok(0));
                        elapse(&mut b, 1, chunk);
                    }
                    assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(expected));
                    assert_eq!(b.read32(SCU + 0xa4), Ok(1 << (11 - index)));
                }
            }
        }
    }
    #[test]
    fn narrow_scu_units_retain_sampled_bytes_across_preemption_and_discard_them_on_reset() {
        for chunk in [1, 3, 8, 64] {
            let mut b = Bus::default();
            b.for_cpu(Processor::Master)
                .write32(0xffffffe4, 0xa55a007c)
                .unwrap();
            b.write32(HIGH_WRAM + 0x100, 0x11223344).unwrap();
            channel(&mut b, 0, false);
            elapse(&mut b, 10, chunk);
            b.write32(HIGH_WRAM + 0x100, 0xaabbccdd).unwrap();
            b.write32(HIGH_WRAM + 0x300, 0x76543210).unwrap();
            for (o, v) in [
                (0, HIGH_WRAM + 0x300),
                (4, HIGH_WRAM + 0x400),
                (8, 4),
                (12, 0x102),
                (20, 7),
                (16, 0x101),
            ] {
                b.write32(SCU + 0x40 + o, v).unwrap();
            }
            elapse(&mut b, 68, chunk);
            assert_eq!(b.read32(HIGH_WRAM + 0x400), Ok(0x76543210));
            assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0));
            assert_eq!(b.read32(SCU + 0xa4), Ok(0x200));
            elapse(&mut b, 57, chunk);
            assert_eq!(b.read32(SCU + 0xa4), Ok(0x200));
            elapse(&mut b, 1, chunk);
            assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0x11bbccdd));
            assert_eq!(b.read32(SCU + 0xa4), Ok(0xa00));

            for reset_at in [9, 10, 17, 18, 33, 34, 43, 44, 67] {
                let mut b = Bus::default();
                b.for_cpu(Processor::Master)
                    .write32(0xffffffe4, 0xa55a007c)
                    .unwrap();
                b.write32(HIGH_WRAM + 0x100, 0x11223344).unwrap();
                channel(&mut b, 0, false);
                elapse(&mut b, reset_at, chunk);
                b.system_reset();
                b.write32(HIGH_WRAM + 0x200, 0xabcdef01).unwrap();
                elapse(&mut b, 100, chunk);
                assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0xabcdef01));
                assert_eq!(b.read32(SCU + 0xa4), Ok(0));
                // Default32-bit width after reset must not resume a stale
                // narrow beat, sampled prefix, width or destination write.
                b.write32(HIGH_WRAM + 0x100, 0x76543210).unwrap();
                channel(&mut b, 0, false);
                elapse(&mut b, 20, chunk);
                assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0x76543210));
                assert_eq!(b.read32(SCU + 0xa4), Ok(0x800));
            }
        }
    }
    #[test]
    fn scu_a_bus_uses_each_selects_physical_width_waits_and_external_address_comparisons() {
        // ST-097 §3.2 tables3.10–24: NW=3 per physical beat. The
        // standard board's unpopulated cartridge/dummy selects read high.
        // H §6.3.4: an external comparison of A+3 distinguishes8-bit
        // A,A+1,A+2,A+3 from16-bit A,A+2 regardless of copied data.
        for (source, register, shift) in [
            (0x02000000, 0xb0, 16),
            (0x04000000, 0xb0, 0),
            (0x05000000, 0xb4, 0),
        ] {
            for (narrow, completion, flag) in [(0, 34, 0), (1, 56, 0x4000)] {
                for chunk in [1, 3, 8, 64] {
                    let mut b = Bus::default();
                    b.scu
                        .write32(SCU + register, (0x30 | narrow) << shift)
                        .unwrap();
                    b.onchip[0].write32(0xffffff40, source + 3).unwrap();
                    b.onchip[0].write16(0xffffff48, 0xa4).unwrap();
                    b.onchip[0].write16(0xffffff78, 0x3000).unwrap();
                    b.onchip[0].read16(0xffffff78).unwrap();
                    for (o, v) in [
                        (0, source),
                        (4, HIGH_WRAM),
                        (8, 4),
                        (12, 0x102),
                        (20, 7),
                        (16, 0x101),
                    ] {
                        b.scu.write32(SCU + o, v).unwrap();
                    }
                    elapse(&mut b, completion - 1, chunk);
                    assert_eq!(b.read32(HIGH_WRAM), Ok(0));
                    assert_eq!(b.read32(SCU + 0xa4), Ok(0));
                    elapse(&mut b, 1, chunk);
                    assert_eq!(b.read32(HIGH_WRAM), Ok(u32::MAX));
                    assert_eq!(b.read32(SCU + 0xa4), Ok(0x800));
                    assert_eq!(b.onchip[0].read16(0xffffff78).unwrap() & 0x4000, flag);
                }
            }
        }
    }
    fn sound_channel(b: &mut Bus, index: u32, read_sound: bool) {
        let (source, destination) = if read_sound {
            (crate::sound::SOUND_RAM + 0x100, HIGH_WRAM + 0x200)
        } else {
            (HIGH_WRAM + 0x100, crate::sound::SOUND_RAM + 0x200)
        };
        b.write32(source, 0x11223344).unwrap();
        for (offset, value) in [
            (0, source),
            (4, destination),
            (8, 4),
            (12, if read_sound { 0x102 } else { 0x101 }),
            (20, 7),
            (16, 0x101),
        ] {
            b.write32(SCU + index * 32 + offset, value).unwrap();
        }
    }
    fn elapse(b: &mut Bus, clocks: u32, chunk: u32) {
        let mut left = clocks;
        while left != 0 {
            let n = left.min(chunk);
            b.advance_clocks(n).unwrap();
            left -= n;
        }
    }
    #[test]
    fn scu_high_ram_reads_overlap_the_preceding_b_bus_writes_of_the_same_channel() {
        // Bus::scu_read_ahead calibration. The first longword keeps the
        // serial phases (halves at 20 and 29). The next High Work RAM read
        // hides behind those writes and costs one clock, so the second
        // longword's halves follow at 29+1+9 and +9. B-bus reads feeding High
        // Work RAM writes keep their serial 26-clock period.
        for (read_sound, published) in [(false, [20, 29, 39, 48]), (true, [28, 28, 54, 54])] {
            for chunk in [1, 3, 8, 64] {
                let mut b = Bus::default();
                let (source, destination) = if read_sound {
                    (crate::sound::SOUND_RAM + 0x100, HIGH_WRAM + 0x200)
                } else {
                    (HIGH_WRAM + 0x100, crate::sound::SOUND_RAM + 0x200)
                };
                b.write32(source, 0x11223344).unwrap();
                b.write32(source + 4, 0x55667788).unwrap();
                for (offset, value) in [
                    (0, source),
                    (4, destination),
                    (8, 8),
                    (12, if read_sound { 0x102 } else { 0x101 }),
                    (20, 7),
                    (16, 0x101),
                ] {
                    b.write32(SCU + offset, value).unwrap();
                }
                let words = [
                    (destination, 0x11220000),
                    (destination, 0x11223344),
                    (destination + 4, 0x55660000),
                    (destination + 4, 0x55667788),
                ];
                let mut now = 0;
                for ((address, value), at) in words.into_iter().zip(published) {
                    if at > now {
                        elapse(&mut b, at - 1 - now, chunk);
                        assert_ne!(b.read32(address), Ok(value), "{read_sound} {at}");
                        elapse(&mut b, 1, 1);
                        now = at;
                    }
                    if !read_sound || value & 0xffff != 0 {
                        assert_eq!(b.read32(address), Ok(value), "{read_sound} {at}");
                    }
                }
            }
        }
    }
    #[test]
    fn scu_b_bus_reads_sample_each_halfword_at_its_deadline_and_hold_the_other_half() {
        // ST-097 §2.1 / figs.3.6–3.8 and ST-077 §3.2:
        // setup2, main DRAM5..10 and15..20, destination20..28.
        // Memory waits already satisfy the intercycle idle requirement.
        for index in 0..3 {
            for chunk in [1, 3, 8, 64] {
                let mut b = Bus::default();
                sound_channel(&mut b, index, true);
                elapse(&mut b, 9, chunk);
                b.write16(crate::sound::SOUND_RAM + 0x100, 0x5566).unwrap();
                elapse(&mut b, 1, chunk); // high word sampled now
                b.write32(crate::sound::SOUND_RAM + 0x100, 0xaabbccdd)
                    .unwrap();
                elapse(&mut b, 9, chunk);
                assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0));
                b.write16(crate::sound::SOUND_RAM + 0x102, 0x7788).unwrap();
                elapse(&mut b, 1, chunk); // low word sampled now
                b.write32(crate::sound::SOUND_RAM + 0x100, 0xdeadbeef)
                    .unwrap();
                elapse(&mut b, 7, chunk);
                assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0));
                assert_eq!(b.read32(SCU + 0xa4).unwrap() & (1 << (11 - index)), 0);
                elapse(&mut b, 1, chunk);
                assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0x55667788));
                assert_ne!(b.read32(SCU + 0xa4).unwrap() & (1 << (11 - index)), 0);
            }
        }
    }
    #[test]
    fn scu_b_bus_writes_publish_separate_halfwords_and_irq_only_after_the_last_one() {
        for index in 0..3 {
            for chunk in [1, 3, 8, 64] {
                let mut b = Bus::default();
                sound_channel(&mut b, index, false);
                let destination = crate::sound::SOUND_RAM + 0x200;
                elapse(&mut b, 19, chunk);
                assert_eq!(b.read32(destination), Ok(0));
                elapse(&mut b, 1, chunk);
                assert_eq!(b.read32(destination), Ok(0x11220000));
                // The accepted buffered longword, not the changed source,
                // supplies the second physical write.
                b.write32(HIGH_WRAM + 0x100, 0xdeadbeef).unwrap();
                elapse(&mut b, 8, chunk);
                assert_eq!(b.read32(destination), Ok(0x11220000));
                assert_eq!(b.read32(SCU + 0xa4).unwrap() & (1 << (11 - index)), 0);
                elapse(&mut b, 1, chunk);
                assert_eq!(b.read32(destination), Ok(0x11223344));
                assert_ne!(b.read32(SCU + 0xa4).unwrap() & (1 << (11 - index)), 0);
            }
        }
    }
    #[test]
    fn scu_partial_b_bus_units_survive_priority_preemption_and_are_canceled_by_system_reset() {
        for chunk in [1, 3, 8, 64] {
            let mut b = Bus::default();
            sound_channel(&mut b, 0, true);
            elapse(&mut b, 10, chunk); // low-priority high word retained
            b.write32(crate::sound::SOUND_RAM + 0x100, 0xaabbccdd)
                .unwrap();
            b.write32(HIGH_WRAM + 0x300, 0x76543210).unwrap();
            for (o, v) in [
                (0, HIGH_WRAM + 0x300),
                (4, HIGH_WRAM + 0x400),
                (8, 4),
                (12, 0x102),
                (20, 7),
                (16, 0x101),
            ] {
                b.write32(SCU + 0x40 + o, v).unwrap();
            }
            elapse(&mut b, 30, chunk); // already granted low halfword drains before priority switch
            assert_eq!(b.read32(HIGH_WRAM + 0x400), Ok(0x76543210));
            assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0));
            assert_eq!(b.read32(SCU + 0xa4).unwrap() & 0xa00, 0x200);
            elapse(&mut b, 40, chunk);
            assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0x1122ccdd));
            assert_eq!(b.read32(SCU + 0xa4).unwrap() & 0xa00, 0xa00);

            for read_sound in [false, true] {
                for reset_at in [9, 10, 17, 18, 19, 20, 27] {
                    let mut b = Bus::default();
                    sound_channel(&mut b, 0, read_sound);
                    elapse(&mut b, reset_at, chunk);
                    b.system_reset();
                    let destination = if read_sound {
                        HIGH_WRAM + 0x200
                    } else {
                        crate::sound::SOUND_RAM + 0x200
                    };
                    b.write32(destination, 0xaabbccdd).unwrap();
                    elapse(&mut b, 100, chunk);
                    assert_eq!(b.read32(destination), Ok(0xaabbccdd));
                    assert_eq!(b.read32(SCU + 0xa4), Ok(0));
                    sound_channel(&mut b, 0, read_sound);
                    elapse(&mut b, if read_sound { 30 } else { 29 }, chunk);
                    assert_eq!(b.read32(destination), Ok(0x11223344));
                    assert_eq!(b.read32(SCU + 0xa4), Ok(0x800));
                }
            }
        }
    }
    fn channel(b: &mut Bus, i: u32, indirect: bool) {
        let base = SCU + i * 32;
        for (offset, value) in [
            (0, HIGH_WRAM + 0x100),
            (
                4,
                if indirect {
                    HIGH_WRAM + 0x80
                } else {
                    HIGH_WRAM + 0x200
                },
            ),
            (8, 4),
            (12, 0x102),
            (20, if indirect { 0x01000107 } else { 7 }),
            (16, 0x101),
        ] {
            b.write32(base + offset, value).unwrap();
        }
    }
    #[test]
    fn all_three_channels_defer_direct_and_indirect_data_and_irqs_through_cpu_bus_waits() {
        // H WCR reset=AAFF: each high-RAM beat has T1/T2+six Tw,
        // and read->write IW3=2. SCU setup=one internal clock (two main).
        for i in 0..3 {
            for indirect in [false, true] {
                for chunk in [1, 3, 17, 64] {
                    let mut b = Bus::default();
                    b.write32(HIGH_WRAM + 0x100, 0x12345678).unwrap();
                    for (n, value) in [4, HIGH_WRAM + 0x200, 0x80000000 | (HIGH_WRAM + 0x100)]
                        .into_iter()
                        .enumerate()
                    {
                        b.write32(HIGH_WRAM + 0x80 + n as u32 * 4, value).unwrap();
                    }
                    channel(&mut b, i, indirect);
                    let completion = if indirect { 44 } else { 20 };
                    let mut elapsed = 0;
                    while elapsed < completion - 1 {
                        let delta = chunk.min(completion - 1 - elapsed);
                        b.advance_clocks(delta).unwrap();
                        elapsed += delta;
                    }
                    assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0));
                    assert_eq!(b.read32(SCU + 0xA4).unwrap() & (1 << (11 - i)), 0);
                    b.advance_clocks(1).unwrap();
                    assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0x12345678));
                    assert_ne!(b.read32(SCU + 0xA4).unwrap() & (1 << (11 - i)), 0);
                }
            }
        }
    }
    #[test]
    fn tas_blocks_dma_grants_until_write_completion_and_instruction_release() {
        let mut b = Bus::default();
        let lock = (HIGH_WRAM + 0x10) | 0x20000000;
        assert_eq!(
            b.replay_cpu(Processor::Master).tas_read8(lock),
            Err(BusError::Pending)
        );
        b.grant_bus_transaction();
        b.advance_clocks(8).unwrap();
        channel(&mut b, 0, false);
        {
            let mut m = b.replay_cpu(Processor::Master);
            assert_eq!(m.tas_read8(lock), Ok(0));
            assert_eq!(m.write8(lock, 0x80), Err(BusError::Pending));
        }
        b.grant_bus_transaction();
        b.advance_clocks(10).unwrap();
        assert_eq!(b.read8(lock), Ok(0x80));
        b.grant_bus_transaction();
        assert_eq!(b.bus_transaction_deadline(), u32::MAX);
        // Neither the SCU's source nor its destination cycle can split TAS.
        assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0));
        b.finish_cpu_transaction(Processor::Master);
        b.grant_bus_transaction();
        assert_eq!(b.bus_transaction_deadline(), 2);
    }
    #[test]
    fn dsp_output_latches_at_grant_before_later_host_writes_and_keeps_both_halves() {
        // Sound RAM keeps the BSC-timed B-bus halfwords, so the host can
        // write after END while the granted word is still in flight.
        let mut b = Bus::default();
        let destination = crate::sound::SOUND_RAM + 0x1000;
        b.write32(SCU + 0x88, 0).unwrap();
        b.write32(SCU + 0x8C, 0x11223344).unwrap();
        for word in [0x9c000000 | (destination >> 2), 0xc0009001, 0xf0000000] {
            b.write32(SCU + 0x84, word).unwrap();
        }
        b.write32(SCU + 0x80, 0x18000).unwrap();
        b.advance_clocks(7).unwrap(); // DMA granted t4; END executes at t6
        assert_eq!(b.read32(destination), Ok(0));
        b.write32(SCU + 0x88, 0).unwrap();
        b.write32(SCU + 0x8C, 0xAABBCCDD).unwrap();
        b.advance_clocks(5).unwrap();
        assert_eq!(b.read32(destination), Ok(0x11220000));
        b.advance_clocks(8).unwrap();
        assert_eq!(b.read32(destination), Ok(0x11223344));
    }
}

#[cfg(test)]
#[path = "vbe_tests.rs"]
mod vbe_tests;

#[cfg(test)]
impl Bus {
    pub(super) fn assert_cached_refresh_arbiter_matches(&self, other: &Self) {
        let active = |b: &Self| {
            b.transactions
                .active
                .as_ref()
                .map(|v| (v.owner, v.transfer, v.clocks_left(b.main_clocks)))
        };
        assert!(
            active(self) == active(other),
            "refresh grant/remaining/transfer changed"
        );
        assert_eq!(self.transactions.dmac_yield, other.transactions.dmac_yield);
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PrivateTransaction {
    journal: Journal,
    active: Option<Active>,
    retained: Option<(u32, u16)>,
    clocks: u32,
}
impl PrivateTransaction {
    pub(super) fn rebase_into_storage(&self, storage: Self, elapsed: u64) -> Self {
        let Self {
            journal,
            active,
            retained,
            clocks,
        } = self;
        let mut result = Self {
            journal: journal.clone_into_storage(storage.journal),
            active: active.clone(),
            retained: *retained,
            clocks: *clocks,
        };
        result.shift_clock(elapsed);
        result
    }

    pub(crate) fn shift_clock(&mut self, clocks: u64) {
        if let Some(active) = &mut self.active {
            active.completes = active.completes.wrapping_add(clocks);
        }
        self.journal.pipeline_wait = self.journal.pipeline_wait.map(|wait| wait.shifted(clocks));
        for (_, at) in &mut self.journal.clocks.phases {
            *at += clocks;
        }
        for (op, _) in &mut self.journal.operations {
            if let Operation::MemoryAccess(_, _, at) = op {
                *at += clocks;
            }
        }
        if let Some(Operation::MemoryAccess(_, _, at)) = &mut self.journal.current_operation {
            *at += clocks;
        }
        if let Some(at) = &mut self.journal.operand_completion {
            *at += clocks;
        }
    }
}
impl Bus {
    fn private_journal(&self) -> Option<std::cell::Ref<'_, Journal>> {
        let t = &self.transactions;
        let j = t.journals[1].borrow();
        let private_read = |transfer: &Transfer| {
            transfer.address == crate::onchip::FRT + 1
                && transfer.width == 1
                && transfer.write.is_none()
        };
        if t.active.as_ref().is_some_and(|a| {
            matches!(
                a.owner,
                Owner::Cpu(Processor::Slave)
                    | Owner::Dmac(Processor::Slave)
                    | Owner::WriteBuffer(Processor::Slave, _)
                    | Owner::WriteAccept(Processor::Slave, _)
                    | Owner::ResetDrain(Processor::Slave)
                    | Owner::Vector(Processor::Slave, _)
            )
        }) || t.internal[1]
            .as_ref()
            .is_some_and(|a| a.owner != Owner::Cpu(Processor::Slave) || !private_read(&a.transfer))
            || t.writes[1].is_some()
            || t.resetting[1]
            || !t.reset_drains[1].is_empty()
            || t.cpu_group == Some(Processor::Slave)
            || t.lock == Some(Processor::Slave)
            || t.write_errors[1].is_some()
            || j.irq.is_some()
            || j.nmi_cleared
            || j.vector_waiting.is_some()
            || j.synchronous_stack
            || j.pending_write.is_some()
            || j.write_accepted
            || !j.errors.is_empty()
            || j.waiting
                .as_ref()
                .is_some_and(|transfer| !private_read(transfer))
            || j.beats
                .iter()
                .any(|(transfer, result)| !private_read(transfer) || result.is_err())
            || j.operations.iter().any(|(op, result)| {
                result.is_err()
                    || !matches!(
                        op,
                        Operation::PipelineWait(_)
                            | Operation::MemoryAccess(_, false, _)
                            | Operation::Read(_, _, true, false)
                            | Operation::Read(0xFFFF_FE11, 1, false, false)
                            | Operation::BreakPending
                            | Operation::InstructionBreak(_, _)
                            | Operation::AcknowledgeBreak
                            | Operation::DiscardPrefetch
                            | Operation::WriteContext(_, _)
                    )
            })
        {
            return None;
        }
        Some(j)
    }
    pub(crate) fn private_transaction(&self) -> Option<PrivateTransaction> {
        Some(PrivateTransaction {
            journal: self.private_journal()?.clone(),
            active: self.transactions.internal[1].clone(),
            retained: self.instruction_word[1].get(),
            clocks: self.cpu_bus_clocks[1].get(),
        })
    }
    pub(super) fn private_transaction_matches(
        &self,
        prior: &PrivateTransaction,
        elapsed: u64,
    ) -> bool {
        let mut shifted_active = prior.active.clone();
        if let Some(active) = &mut shifted_active {
            active.completes = active.completes.wrapping_add(elapsed);
        }
        if self.transactions.internal[1] != shifted_active
            || self.instruction_word[1].get() != prior.retained
            || self.cpu_bus_clocks[1].get() != prior.clocks
        {
            return false;
        }
        let Some(current) = self.private_journal() else {
            return false;
        };
        let same = current.same_shifted(&prior.journal, elapsed);
        #[cfg(test)]
        {
            let mut expected = prior.clone();
            expected.shift_clock(elapsed);
            assert_eq!(
                same,
                *current == expected.journal,
                "borrowed comparison disagrees with full shifted journal"
            );
        }
        same
    }
    pub(crate) fn take_private_transaction(&mut self) -> PrivateTransaction {
        PrivateTransaction {
            journal: std::mem::take(self.transactions.journals[1].get_mut()),
            active: self.transactions.internal[1].take(),
            retained: self.instruction_word[1].get(),
            clocks: self.cpu_bus_clocks[1].replace(0),
        }
    }
    pub(crate) fn restore_private_transaction(&mut self, state: PrivateTransaction) {
        *self.transactions.journals[1].get_mut() = state.journal;
        self.transactions.internal[1] = state.active;
        self.instruction_word[1].set(state.retained);
        self.cpu_bus_clocks[1].set(state.clocks);
    }
}

#[cfg(any(test, feature = "kernel-experiment"))]
#[path = "kernel_port.rs"]
mod kernel_port;

impl Bus {
    /// Retry CPU buffer admission through the canonical scheduled write path.
    /// Accepted stores retain their ordinary physical beat timing.
    pub(crate) fn resume_planned_write(
        &mut self,
        owner: Processor,
        address: u32,
        width: u32,
        value: u32,
        pc: u32,
    ) -> Result<(), BusError> {
        let j = self.transactions.journals[owner as usize].get_mut();
        j.current_operation = Some(Operation::Write(address, width as usize, value));
        j.write_context = (pc, None);
        let mut memory = CpuBus {
            bus: self,
            processor: owner,
            cached: true,
            scheduled: true,
        };
        let result = match width {
            1 => memory.external_write(address, [value as u8]),
            2 => memory.external_write(address, (value as u16).to_be_bytes()),
            4 => memory.external_write(address, value.to_be_bytes()),
            _ => Err(BusError::UnsupportedDevice {
                address,
                width: width as usize,
            }),
        };
        if result.is_ok() {
            let j = self.transactions.journals[owner as usize].get_mut();
            j.current_operation = None;
            j.completed = false;
        }
        result
    }
}

#[cfg(test)]
mod private_peer_admission_tests {
    use super::*;

    #[test]
    fn precheck_matches_actual_slave_removal_through_bus_phase_cuts() {
        let mut accepted = 0;
        let mut rejected = 0;
        for slave_pending in [false, true] {
            for master in 0..5 {
                for cut in 0..=12 {
                    let mut bus = Bus {
                        slave_enabled: true,
                        ..Bus::default()
                    };
                    if slave_pending {
                        let _ = bus
                            .replay_cpu(Processor::Slave)
                            .read8(crate::onchip::FRT + 1);
                    }
                    match master {
                        0 => (),
                        1 => {
                            let _ = bus
                                .replay_cpu(Processor::Master)
                                .read8(crate::onchip::FRT + 1);
                        }
                        2 => {
                            let _ = bus.replay_cpu(Processor::Master).read32(HIGH_WRAM + 0x800);
                        }
                        3 => {
                            let _ = bus
                                .replay_cpu(Processor::Master)
                                .write32(HIGH_WRAM + 0x800, 0x12345678);
                        }
                        4 => {
                            let _ = bus
                                .replay_cpu(Processor::Master)
                                .write16(crate::sound::SOUND_RAM, 0x1234);
                        }
                        _ => unreachable!(),
                    }
                    bus.grant_bus_transaction();
                    bus.advance_clocks(cut).unwrap();
                    let predicted = bus.cached_private_peer_bus_compatible();
                    let saved = bus.take_private_transaction();
                    assert_eq!(
                        predicted,
                        bus.cached_bus_compatible(),
                        "slave={slave_pending} master={master} cut={cut}"
                    );
                    bus.restore_private_transaction(saved);
                    if predicted {
                        accepted += 1;
                    } else {
                        rejected += 1;
                    }
                }
            }
        }
        assert!(accepted > 0 && rejected > 0);
    }
}

#[cfg(test)]
mod dmac_write_wait_tests {
    use super::*;
    use crate::onchip::DMAC;

    #[test]
    fn dmac_pending_write_gate_retains_the_real_acceptance_and_revalidates_dmaor() {
        for processor in [Processor::Master, Processor::Slave] {
            for burst in [false, true] {
                let make = || crate::bus::dmac_tests::setup(processor, 3, 7, burst);
                let (mut reference, mut candidate) = (make(), make());
                candidate.transactions.dmac_write_wait_enabled = true;
                let i = processor as usize;
                let mut saw_wait = false;
                for _ in 0..192 {
                    assert_eq!(candidate.advance_clocks(1), reference.advance_clocks(1));
                    if !saw_wait && candidate.dmac_write_wait(processor).is_some() {
                        saw_wait = true;
                        assert!(candidate.transactions.dmac_write_wait[i].is_some());
                        let before_retry = candidate.transactions.dmac_write_wait_counts;
                        for bus in [&mut reference, &mut candidate] {
                            // Only arbitration preference changes. A retained
                            // unit still resumes, but needs a new proof.
                            bus.onchip[i].write32(DMAC + 0x30, 9).unwrap();
                            bus.prepare_dmac(processor);
                        }
                        assert_eq!(candidate.transactions.dmac_write_wait_counts, before_retry);
                        assert!(candidate.same_cpu_journals(&reference));
                        for _ in 0..16 {
                            reference.prepare_dmac(processor);
                            candidate.prepare_dmac(processor);
                            assert!(candidate.same_cpu_journals(&reference));
                        }
                        assert_eq!(
                            candidate.transactions.dmac_write_wait_counts[0] - before_retry[0],
                            16
                        );
                        assert!(
                            candidate.transactions.dmac_write_wait_counts[1] - before_retry[1]
                                >= 80
                        );
                    }
                    assert!(candidate.same_cpu_journals(&reference));
                    candidate.assert_live_write_active_matches(&reference);
                    assert_eq!(
                        candidate.transactions.dmac_owner,
                        reference.transactions.dmac_owner
                    );
                    assert_eq!(
                        candidate.transactions.dmac_yield,
                        reference.transactions.dmac_yield
                    );
                    assert_eq!(candidate.main_clocks, reference.main_clocks);
                    assert_eq!(
                        candidate.onchip[i].interrupt(),
                        reference.onchip[i].interrupt()
                    );
                    for offset in [0, 4, 8, 12, 0x30] {
                        assert_eq!(
                            candidate.onchip[i].read32(DMAC + offset),
                            reference.onchip[i].read32(DMAC + offset)
                        );
                    }
                    assert_eq!(candidate.high[0x200..0x220], reference.high[0x200..0x220]);
                }
                assert!(saw_wait);
                assert_eq!(candidate.onchip[i].read32(DMAC + 8), Ok(0));
                assert_eq!(candidate.onchip[i].interrupt(), Some((6, 0x44)));
                assert!(candidate.transactions.dmac_write_wait[i].is_none());
                assert_eq!(reference.transactions.dmac_write_wait_counts, [0, 0]);
            }
        }
    }
}

#[cfg(test)]
mod dmac_write_wait_request_tests {
    use super::*;
    use crate::onchip::DMAC;

    #[test]
    fn dmac_pending_write_preserves_a_new_edge_for_the_following_unit() {
        for processor in [Processor::Master, Processor::Slave] {
            for later_edge in [false, true] {
                let i = processor as usize;
                let make = |enabled| {
                    let mut bus = crate::bus::dmac_tests::setup(processor, 3, 8, false);
                    bus.transactions.dmac_write_wait_enabled = enabled;
                    // Sixteen-byte, dual-address, edge-triggered cycle steal.
                    bus.onchip[i].write32(DMAC + 12, 0x5C45).unwrap();
                    bus.advance_clocks(8).unwrap();
                    assert_eq!(bus.onchip[i].read32(DMAC + 8), Ok(8));
                    bus.onchip[i].set_dma_request_pin(0, false);
                    bus
                };
                let (mut reference, mut candidate) = (make(false), make(true));
                let mut during_pending = false;
                for _ in 0..192 {
                    assert_eq!(candidate.advance_clocks(1), reference.advance_clocks(1));
                    if !during_pending && candidate.dmac_write_wait(processor).is_some() {
                        during_pending = true;
                        let skipped = candidate.transactions.dmac_write_wait_counts[0];
                        for bus in [&mut reference, &mut candidate] {
                            if later_edge {
                                bus.onchip[i].set_dma_request_pin(0, true);
                                bus.onchip[i].set_dma_request_pin(0, false);
                            }
                            bus.prepare_dmac(processor);
                        }
                        assert_eq!(
                            candidate.transactions.dmac_write_wait_counts[0],
                            skipped + 1
                        );
                    }
                    assert!(candidate.same_cpu_journals(&reference));
                    candidate.assert_live_write_active_matches(&reference);
                    assert_eq!(
                        candidate.onchip[i].interrupt(),
                        reference.onchip[i].interrupt()
                    );
                    assert_eq!(candidate.high[0x200..0x220], reference.high[0x200..0x220]);
                }
                assert!(during_pending);
                assert_eq!(
                    candidate.onchip[i].read32(DMAC + 8),
                    Ok(if later_edge { 0 } else { 4 })
                );
                assert_eq!(candidate.read32(HIGH_WRAM + 0x200), Ok(0x11223344));
                assert_eq!(
                    candidate.read32(HIGH_WRAM + 0x210),
                    Ok(if later_edge { 0x11223348 } else { 0 })
                );
            }
        }
    }
}

#[cfg(test)]
mod local_journal_tests {
    use super::*;

    #[test]
    fn local_journal_replays_the_latched_ubc_result_once_across_a_real_operand_wait() {
        let pc = HIGH_WRAM + 0x100;
        let address = HIGH_WRAM + 0x230;
        for processor in [Processor::Master, Processor::Slave] {
            for after_match in [false, true] {
                let make = |optimized| {
                    let mut machine = crate::Machine::new();
                    machine.enable_local_journal(optimized);
                    machine.bus.set_slave_enabled(true);
                    let i = processor as usize;
                    let chip = &mut machine.bus.onchip[i];
                    chip.write32(0xFFFF_FF40, pc).unwrap();
                    chip.write16(0xFFFF_FF48, 0x56).unwrap();
                    chip.write16(0xFFFF_FF78, 0x1000 | if after_match { 0x400 } else { 0 })
                        .unwrap();
                    chip.read16(0xFFFF_FF78).unwrap();
                    machine.bus.write8(address, 0xD6).unwrap();
                    machine.bus.instruction_word[i].set(Some((pc + 2, 0x1234)));
                    machine
                };
                let (mut reference, mut candidate) = (make(false), make(true));
                let i = processor as usize;
                let attempt = |machine: &mut crate::Machine| {
                    let adapter = machine.bus.replay_cpu(processor);
                    assert!(
                        !adapter.break_pending(),
                        "did not replay initial sampled UBC result"
                    );
                    adapter.sh2_write_context(pc, Some(0x24));
                    adapter.sh2_discard_prefetch();
                    assert_eq!(adapter.instruction_break(pc, false), !after_match);
                    let value = adapter.read8(address)?;
                    assert!(adapter.instruction_break(pc, true));
                    Ok(value)
                };
                for machine in [&mut reference, &mut candidate] {
                    assert_eq!(attempt(machine), Err(BusError::Pending));
                    assert!(machine.bus.instruction_word[i].get().is_none());
                    assert_eq!(machine.bus.onchip[i].private_poll_epoch(), 1);
                    assert_eq!(machine.bus.onchip[i].break_pending(), !after_match);
                }
                assert!(reference.bus.same_cpu_journals(&candidate.bus));
                let mut results = [Err(BusError::Pending); 2];
                for _ in 0..32 {
                    for (j, machine) in [&mut reference, &mut candidate].into_iter().enumerate() {
                        machine.bus.grant_bus_transaction();
                        machine.bus.advance_clocks(1).unwrap();
                        if machine.bus.take_cpu_transaction_completion(processor) {
                            results[j] = attempt(machine);
                        }
                        assert_eq!(machine.bus.onchip[i].private_poll_epoch(), 1);
                    }
                    assert_eq!(results[0], results[1]);
                    assert!(reference.bus.same_cpu_journals(&candidate.bus));
                    assert_eq!(
                        reference.bus.bus_transaction_deadline(),
                        candidate.bus.bus_transaction_deadline()
                    );
                    assert_eq!(reference.bus.main_clocks, candidate.bus.main_clocks);
                    if results[0].is_ok() {
                        break;
                    }
                }
                assert_eq!(results, [Ok(0xD6); 2]);
                assert!(candidate.bus.onchip[i].break_pending());
                assert!(candidate.local_journal_enabled());
                assert_eq!(candidate.local_journal_counts(), [5, 4]);
                assert_eq!(reference.local_journal_counts(), [0, 0]);
            }
        }
    }
}

#[cfg(test)]
mod private_storage_tests {
    use super::*;

    #[test]
    fn private_transaction_publication_reuses_buffers_and_translates_clock_fields() {
        let expected = PrivateTransaction {
            journal: Journal {
                operations: vec![
                    (Operation::MemoryAccess(0xFFFF_FE11, false, 17), Ok(0)),
                    (Operation::BreakPending, Ok(0)),
                ],
                clocks: ClockJournal {
                    phases: vec![(0, 21), (2, 23)],
                    observed_through: Some(2),
                    phase: 1,
                },
                cursor: 2,
                operand_completion: Some(23),
                current_operation: Some(Operation::MemoryAccess(0xFFFF_FE11, false, 24)),
                waiting: Some(Transfer {
                    address: 0xFFFF_FE11,
                    width: 1,
                    last: true,
                    ..Transfer::default()
                }),
                ..Journal::default()
            },
            active: None,
            retained: Some((0x0600_0120, 0x6000)),
            clocks: 2,
        };
        let mut previous = expected.clone();
        previous
            .journal
            .operations
            .push((Operation::ClearNmi, Ok(0)));
        previous.journal.clocks.phases.push((7, 28));
        previous.journal.cursor = 3;
        previous
            .journal
            .beats
            .push((Transfer::default(), Ok(0xABCD)));
        previous.retained = None;
        previous.clocks = 5;
        let operations = previous.journal.operations.as_ptr();
        let phases = previous.journal.clocks.phases.as_ptr();
        let actual = expected.rebase_into_storage(previous, 11);
        let mut literal = expected.clone();
        literal.shift_clock(11);
        assert!(actual == literal);
        assert_eq!(actual.journal.operations.as_ptr(), operations);
        assert_eq!(actual.journal.clocks.phases.as_ptr(), phases);
        assert_eq!(actual.journal.operand_completion, Some(34));
        assert_eq!(actual.journal.clocks.phases, [(0, 32), (2, 34)]);
    }
}

#[cfg(test)]
mod settled_dmac_grant_tests {
    use super::*;
    use crate::onchip::DMAC;

    #[test]
    fn relaxed_scu_upload_checks_the_next_source_before_writing() {
        let make = |single| {
            let mut bus = Bus::default();
            bus.set_fast_running(true);
            bus.transactions.single_dma_beat = single;
            bus.onchip[0].write32(0xFFFF_FFE4, 0xA55A_00FC).unwrap();
            let source = HIGH_WRAM + WRAM_SIZE as u32 - 8;
            bus.write32(source, 0x1234_5678).unwrap();
            bus.write32(source + 4, 0x89ab_cdef).unwrap();
            for (offset, value) in [
                (0, source),
                (4, vdp1::VRAM),
                (8, 12),
                (12, 0x101),
                (20, 7),
                (16, 0x101),
            ] {
                bus.write32(SCU + offset, value).unwrap();
            }
            bus
        };
        // Channel::beat validates the advanced source again before the
        // first write. Compare the illegal DMA interrupt at every cut.
        for clocks in (1..=16).chain([64]) {
            let (mut candidate, mut reference) = (make(false), make(true));
            assert_eq!(
                candidate.fast_advance(clocks),
                reference.fast_advance(clocks)
            );
            if clocks == 64 {
                assert_eq!(reference.read32(SCU + 0xa4).unwrap() & 0x1000, 0x1000);
                assert_eq!(
                    &reference.vdp1.vram[..8],
                    &[0x12, 0x34, 0x56, 0x78, 0, 0, 0, 0]
                );
            }
            assert_eq!(&candidate.vdp1.vram[..8], &reference.vdp1.vram[..8]);
            assert_eq!(candidate.read32(SCU + 0xa4), reference.read32(SCU + 0xa4));
            assert_eq!(candidate.main_clocks, reference.main_clocks);
            assert_eq!(
                candidate.transactions.scu_read_ahead,
                reference.transactions.scu_read_ahead
            );
            assert_eq!(
                candidate.sound_rendezvous.next_id,
                reference.sound_rendezvous.next_id
            );
        }
    }

    #[test]
    fn relaxed_scu_upload_preserves_each_visible_bus_boundary() {
        for (width, stride, eligible) in [
            (0xfc, 0x101, true),
            (0xbc, 0x101, false),
            (0xfc, 0x102, false),
        ] {
            let make = |single| {
                let mut bus = Bus::default();
                bus.set_fast_running(true);
                bus.transactions.single_dma_beat = single;
                bus.onchip[0]
                    .write32(0xFFFF_FFE4, 0xA55A_0000 | width)
                    .unwrap();
                for k in 0..128 {
                    bus.write32(HIGH_WRAM + 4 * k, 0x5a00_b100 + 0x10001 * k)
                        .unwrap();
                }
                for (offset, value) in [
                    (0, HIGH_WRAM),
                    (4, vdp1::VRAM),
                    (8, 512),
                    (12, stride),
                    (20, 0x10107),
                    (16, 0x101),
                ] {
                    bus.write32(SCU + offset, value).unwrap();
                }
                bus
            };
            let (mut candidate, mut reference) = (make(false), make(true));
            for step in 0..1024 {
                let clocks = [1, 3, 4, 11, 17, 2, 64][step % 7];
                for bus in [&mut candidate, &mut reference] {
                    if step == 3 {
                        // A new, higher-priority channel can preempt the upload.
                        for (offset, value) in [
                            (0, HIGH_WRAM + 256),
                            (4, vdp1::VRAM + 1024),
                            (8, 4),
                            (12, 0x101),
                            (20, 7),
                            (16, 0x101),
                        ] {
                            bus.write32(SCU + 0x40 + offset, value).unwrap();
                        }
                    }
                    bus.fast_advance(clocks).unwrap();
                }
                assert_eq!(candidate.main_clocks, reference.main_clocks);
                assert!(candidate.same_active_cpu_transfers(&reference));
                assert_eq!(candidate.external_owner, reference.external_owner);
                candidate.onchip[0].assert_cached_read_bus_matches(&reference.onchip[0]);
                assert_eq!(candidate.fast_vdp1_busy, reference.fast_vdp1_busy);
                assert_eq!(&candidate.vdp1.vram[..1036], &reference.vdp1.vram[..1036]);
                assert_eq!(
                    candidate.transactions.scu_read_ahead,
                    reference.transactions.scu_read_ahead
                );
                assert_eq!(
                    candidate.sound_rendezvous.next_id,
                    reference.sound_rendezvous.next_id
                );
                for offset in [0, 4, 0x7c, 0xa4] {
                    assert_eq!(
                        candidate.read32(SCU + offset),
                        reference.read32(SCU + offset)
                    );
                }
                if !reference.scu.dma_pending() {
                    break;
                }
            }
            assert!(!candidate.scu.dma_pending());
            assert_eq!(candidate.read32(SCU + 0xa4).unwrap() & 0xa00, 0xa00);
            assert_eq!(candidate.transactions.fast_dma_clocks > 0, eligible);
        }
    }
    /// Everything serialised, without the counters of the tests, and the
    /// longwords that SCU spans took beside a DMAC since the last call.
    fn comparable(bus: &mut Bus) -> (Vec<u8>, u64) {
        let t = &mut bus.transactions;
        t.fast_dma_clocks = 0;
        let taken = std::mem::take(&mut t.scu_beside_dmac);
        let waits = std::mem::take(&mut t.scu_waits_for_dmac);
        t.dmac_prefixes = Default::default();
        t.dmac_units = 0;
        t.dmac_write_wait_counts = Default::default();
        t.local_journal_counts = Default::default();
        bus.dmac_read_tails = Default::default();
        bus.dmac_block_read_words = Default::default();
        bus.dmac_block_write_words = Default::default();
        bus.dmac_queued_reads_reused = Default::default();
        bus.dmac_terminal_blocks = Default::default();
        bus.dmac_direct_word_reads = Default::default();
        bus.dmac_terminal_words = Default::default();
        bus.skipped_blocked_local_dma_writes = Default::default();
        bus.dmac_terminal_reads = Default::default();
        bus.dmac_settled_grant_uses = Default::default();
        let bytes = bincode::serialize(&*bus).unwrap();
        bus.transactions.scu_waits_for_dmac = waits;
        (bytes, taken)
    }
    /// An upload of VDP1 commands takes whole longwords beside an SH-2
    /// DMAC that stands between two of its beats, as it does alone: the
    /// arbiter gives the pending SCU transfer the bus before the DMAC's
    /// next beat. Fighting Vipers sends each command of a field in an
    /// indirect SCU transfer of its own while its master's DMAC copies a
    /// screen. Every set-up runs as a build without tests arbitrates, where
    /// a DMAC whose last write waits in the buffer is passed by, and with
    /// that left off as the other bus tests have it. A relaxed guest
    /// cannot start its DMAC again while an SCU transfer is pending; the
    /// set-ups that do so only reach more states of the arbiter.
    #[test]
    fn relaxed_scu_upload_passes_a_standing_dmac() {
        use crate::onchip::{DMAC, FRT};
        const HIGH: u32 = HIGH_WRAM + 0xC_0000;
        const LOW: u32 = LOW_WRAM + 0x1000;
        const TABLE: u32 = HIGH_WRAM + 0x6_0000;
        // CS3 as the BIOS leaves it; the slave's DMAC; both DMACs; a DMAC
        // started again during every third transfer; SCU transfers through
        // an indirect table of one or two entries.
        const RETAIL: u8 = 1;
        const SLAVE: u8 = 2;
        const BOTH: u8 = 4;
        const AGAIN: u8 = 8;
        const INDIRECT: u8 = 16;
        let mut beside = [0; 2];
        // (DMAC control, source, destination, units, bytes of an SCU
        // transfer, steps between two transfers, set-up)
        for (control, source, destination, units, bytes, gap, with) in [
            // Sixteen-byte units into VDP2 VRAM, longwords into VDP1 VRAM.
            (0x5E01, HIGH, 0x25E4_0000, 0x300, 30, 3, RETAIL),
            (0x5A01, HIGH, 0x25C7_0000, 0x400, 30, 5, RETAIL),
            (0x5E01, HIGH, 0x25E4_0000, 0x300, 30, 3, RETAIL | INDIRECT),
            (0x5A01, HIGH, 0x25C7_0000, 0x400, 30, 0, RETAIL | INDIRECT),
            (0x5E01, LOW, 0x05E4_0000, 0x100, 64, 2, BOTH | INDIRECT),
            (0x5E01, HIGH, 0x05E4_0000, 0x200, 32, 1, 0),
            (0x5E01, LOW, 0x05E4_0000, 0x300, 30, 2, RETAIL),
            (0x5E01, LOW, 0x05C7_0000, 0x200, 64, 4, 0),
            // Burst mode, and word units.
            (0x5E11, HIGH, 0x25E4_0000, 0x100, 30, 3, RETAIL),
            (0x5601, HIGH, 0x25C7_0000, 0x300, 30, 2, 0),
            (0x5E01, HIGH, 0x25E4_0000, 0x40, 30, 3, RETAIL | AGAIN),
            (0x5A01, HIGH, 0x25C7_0000, 0x20, 30, 0, AGAIN),
            (0x5E11, LOW, 0x05E4_0000, 0x40, 62, 1, RETAIL | AGAIN),
            (0x5E01, HIGH, 0x25E4_0000, 0x300, 30, 3, RETAIL | SLAVE),
            (0x5E01, HIGH, 0x25E4_0000, 0x200, 30, 2, RETAIL | BOTH),
            (0x5A01, LOW, 0x05C7_0000, 0x40, 30, 1, BOTH | AGAIN),
            (
                0x5E01,
                HIGH,
                0x25E4_0000,
                0x40,
                30,
                2,
                RETAIL | AGAIN | INDIRECT,
            ),
            // Bytes from and to the free-running timer: an on-chip beat
            // needs no external bus and goes on beside the SCU's.
            (0x4201, FRT + 2, LOW_WRAM + 0x8000, 0x300, 30, 2, RETAIL),
            (0x4201, FRT + 2, LOW_WRAM + 0x8000, 0x40, 30, 1, AGAIN),
            (
                0x4201,
                FRT + 2,
                LOW_WRAM + 0x8000,
                0x100,
                30,
                1,
                RETAIL | INDIRECT,
            ),
            (0x1201, HIGH, FRT + 4, 0x300, 30, 2, 0),
            (0x1201, LOW, FRT + 4, 0x40, 62, 3, RETAIL | BOTH | AGAIN),
        ] {
            for shipped in [true, false] {
                let chips = match with & (SLAVE | BOTH) {
                    0 => 0..1,
                    SLAVE => 1..2,
                    _ => 0..2,
                };
                let program = |bus: &mut Bus| {
                    for i in chips.clone() {
                        let lane =
                            |address: u32| address + 0x2000 * u32::from(i == 1 && address < FRT);
                        for (register, value) in [
                            (12, 0),
                            (0, lane(source)),
                            (4, lane(destination)),
                            (8, units),
                            (12, control),
                            (0x30, 1),
                        ] {
                            bus.onchip[i].write32(DMAC + register, value).unwrap();
                        }
                    }
                };
                let make = |waits| {
                    let mut bus = Bus {
                        slave_enabled: with & (SLAVE | BOTH) != 0,
                        ..Bus::default()
                    };
                    bus.set_fast_running(true);
                    bus.transactions.scu_waits_for_dmac = waits;
                    bus.transactions.dmac_write_wait_enabled = shipped;
                    bus.skip_blocked_local_dma_write = shipped;
                    bus.slice_digest = Some(0);
                    for chip in &mut bus.onchip {
                        chip.write32(BSC + 4, 0xA55A_00FC).unwrap();
                    }
                    if with & RETAIL != 0 {
                        for (register, value) in [
                            (0, 0x03F1),
                            (8, 0x5555),
                            (12, 0x0078),
                            (24, 0x36),
                            (20, 0),
                            (16, 0x08),
                        ] {
                            bus.onchip[0]
                                .write32(BSC + register, 0xA55A_0000 | value)
                                .unwrap();
                        }
                    }
                    for k in 0..0x4000 {
                        bus.write32(HIGH_WRAM + 4 * k, 0x5a00_b100 + 0x10001 * k)
                            .unwrap();
                        if source < FRT {
                            bus.write32(source + 4 * k, 0x1300_0d00 + 0x10003 * k)
                                .unwrap();
                        }
                    }
                    program(&mut bus);
                    bus
                };
                let (mut candidate, mut reference) = (make(false), make(true));
                let (mut transfers, mut wait, mut since, mut taken) = (0u32, 0, 0, 0);
                for step in 0..60_000 {
                    let clocks = [1, 3, 4, 11, 17, 2, 64, 5][step % 8];
                    let start = !reference.scu.dma_pending() && {
                        wait += 1;
                        wait > gap
                    };
                    since += 1;
                    // A CPU stops its DMAC and starts it from the beginning.
                    let again = with & AGAIN != 0
                        && transfers < 36
                        && transfers % 3 == 2
                        && since == 2 + transfers % 5
                        && reference.scu.dma_pending();
                    for bus in [&mut candidate, &mut reference] {
                        // One command table, in a transfer of its own.
                        let from = HIGH_WRAM + 0x100 * (transfers & 0xFF);
                        let to = vdp1::VRAM + 0x40 * (transfers & 0x1FF);
                        if start && with & INDIRECT != 0 {
                            // Count, destination and source; every other
                            // transfer has a second entry.
                            let entries = 1 + (transfers & 1);
                            for k in 0..entries {
                                let last = u32::from(k + 1 == entries) << 31;
                                for (j, long) in [bytes, to + 0x20 * k, (from + 0x40 * k) | last]
                                    .into_iter()
                                    .enumerate()
                                {
                                    bus.write32(TABLE + 12 * k + 4 * j as u32, long).unwrap();
                                }
                            }
                            for (register, value) in
                                [(4, TABLE), (12, 0x101), (20, 0x0100_0007), (16, 0x101)]
                            {
                                bus.write32(SCU + register, value).unwrap();
                            }
                        } else if start {
                            for (register, value) in [
                                (0, from),
                                (4, to),
                                (8, bytes),
                                (12, 0x101),
                                (20, 7),
                                (16, 0x101),
                            ] {
                                bus.write32(SCU + register, value).unwrap();
                            }
                        }
                        if again {
                            // As standby does before a guest starts it again.
                            for p in [Processor::Master, Processor::Slave] {
                                if chips.contains(&(p as usize)) {
                                    bus.cancel_dmac_transaction(p);
                                }
                            }
                            program(bus);
                        }
                        bus.fast_advance(if with & AGAIN != 0 {
                            clocks.min(4)
                        } else {
                            clocks
                        })
                        .unwrap();
                    }
                    if start {
                        transfers += 1;
                        (wait, since) = (0, 0);
                    }
                    assert_eq!(candidate.main_clocks, reference.main_clocks, "{step}");
                    assert_eq!(
                        candidate.transactions.scu_read_ahead,
                        reference.transactions.scu_read_ahead
                    );
                    assert_eq!(
                        candidate.sound_rendezvous.next_id,
                        reference.sound_rendezvous.next_id
                    );
                    assert!(candidate.transactions.active == reference.transactions.active);
                    assert_eq!(
                        candidate.slice_digest, reference.slice_digest,
                        "{control:#x} {source:#x} {with} {shipped} {step} {transfers}"
                    );
                    if step % 16 == 0 || start || again {
                        let (ours, spans) = comparable(&mut candidate);
                        let (theirs, none) = comparable(&mut reference);
                        assert!(
                            ours == theirs,
                            "{control:#x} {source:#x} {with} {shipped} {step} {transfers}"
                        );
                        assert_eq!(none, 0);
                        taken += spans;
                    }
                    // Reading the end flag is part of the state.
                    let ended = chips.clone().all(|i| {
                        let [ours, theirs] =
                            [&candidate, &reference].map(|bus| bus.onchip[i].read32(DMAC + 12));
                        assert_eq!(ours, theirs);
                        ours.unwrap() & 2 != 0
                    });
                    if ended && !reference.scu.dma_pending() && wait == gap && transfers > 40 {
                        break;
                    }
                }
                assert!(
                    candidate.onchip[chips.start].read32(DMAC + 12).unwrap() & 2 != 0,
                    "{control:#x} {source:#x} {with} {shipped}"
                );
                // A DMAC that reads on-chip has a beat of its own to take,
                // unless its last write still waits in the buffer.
                assert_eq!(
                    taken > 0,
                    shipped || source < FRT,
                    "{control:#x} {source:#x} {with} {shipped}"
                );
                beside[usize::from(shipped)] += taken;
            }
        }
        assert!(beside.iter().all(|&taken| taken > 4_000), "{beside:?}");
    }
    /// The same under a running CPU, as a build without tests arbitrates.
    /// An original guest loop starts its DMAC again whenever its block has
    /// ended and stores to High Work RAM and through the B-bus meanwhile,
    /// while a raster edge starts an SCU transfer of one or two command
    /// tables on every line, direct or through an indirect table. The two
    /// machines are compared at the end of every relaxed slice.
    #[test]
    fn relaxed_scu_upload_passes_a_standing_dmac_under_a_running_cpu() {
        type Case = (u32, u32, u32, bool, bool);
        let make = |waits, lean, (control, destination, count, retail, indirect): Case| {
            let mut m = crate::Machine::new();
            m.set_fast_mode(true);
            m.set_lean_cpu(lean);
            let mut rom = vec![0; crate::bus::BIOS_SIZE];
            rom[0..4].copy_from_slice(&0x0000_0200u32.to_be_bytes());
            rom[4..8].copy_from_slice(&(HIGH_WRAM + 0x10000).to_be_bytes());
            let program: [u16; 24] = [
                0xD10B, // mov.l dmac, r1
                0xD20C, // mov.l source, r2
                0xD30C, // mov.l destination, r3
                0xD40D, // mov.l count, r4
                0xD50D, // mov.l control, r5
                0xD70E, // mov.l work, r7
                0xE000, // mov #0, r0
                0x5613, // block: mov.l @(12,r1), r6
                0x1103, // mov.l r0, @(12,r1)
                0x2122, // mov.l r2, @r1
                0x1131, // mov.l r3, @(4,r1)
                0x1142, // mov.l r4, @(8,r1)
                0x1153, // mov.l r5, @(12,r1)
                0xE601, // mov #1, r6
                0x116C, // mov.l r6, @(48,r1)
                0xE840, // mov #64, r8
                0x6672, // work: mov.l @r7, r6
                0x7601, // add #1, r6
                0x2762, // mov.l r6, @r7
                0x2361, // mov.w r6, @r3
                0x4810, // dt r8
                0x8BF9, // bf work
                0xAFEF, // bra block
                0x0009, // nop
            ];
            for (k, word) in program.iter().enumerate() {
                rom[0x200 + 2 * k..0x202 + 2 * k].copy_from_slice(&word.to_be_bytes());
            }
            for (k, long) in [
                crate::onchip::DMAC,
                HIGH_WRAM + 0xC_0000,
                destination,
                count,
                control,
                HIGH_WRAM + 0x8_0000,
            ]
            .into_iter()
            .enumerate()
            {
                rom[0x230 + 4 * k..0x234 + 4 * k].copy_from_slice(&long.to_be_bytes());
            }
            m.reset(crate::Boot::ExternalBios(&rom)).unwrap();
            let bus = &mut m.bus;
            bus.transactions.scu_waits_for_dmac = waits;
            bus.transactions.dmac_write_wait_enabled = true;
            bus.skip_blocked_local_dma_write = true;
            bus.slice_digest = Some(0);
            bus.onchip[0].write32(BSC + 4, 0xA55A_00FC).unwrap();
            if retail {
                for (register, value) in [
                    (0, 0x03F1),
                    (8, 0x5555),
                    (12, 0x0078),
                    (24, 0x36),
                    (20, 0),
                    (16, 0x08),
                ] {
                    bus.onchip[0]
                        .write32(BSC + register, 0xA55A_0000 | value)
                        .unwrap();
                }
            }
            for k in 0..0x1000 {
                bus.write32(HIGH_WRAM + 0x2_0000 + 4 * k, 0x5a00_b100 + 0x10001 * k)
                    .unwrap();
                bus.write32(HIGH_WRAM + 0xC_0000 + 4 * k, 0x1300_0d00 + 0x10003 * k)
                    .unwrap();
            }
            // Thirty bytes into VDP1 VRAM at every H-blank, or twice
            // thirty through a table of count, destination and source.
            let table = HIGH_WRAM + 0x6_0000;
            for (k, long) in [
                30,
                vdp1::VRAM + 0x400,
                HIGH_WRAM + 0x2_0000,
                30,
                vdp1::VRAM + 0x440,
                (HIGH_WRAM + 0x2_0100) | 0x8000_0000,
            ]
            .into_iter()
            .enumerate()
            {
                bus.write32(table + 4 * k as u32, long).unwrap();
            }
            for (register, value) in [
                (0, HIGH_WRAM + 0x2_0000),
                (4, if indirect { table } else { vdp1::VRAM + 0x400 }),
                (8, 30),
                (12, 0x101),
                (20, 2 | u32::from(indirect) << 24),
                (16, 0x100),
            ] {
                bus.write32(SCU + register, value).unwrap();
            }
            m
        };
        let mut beside = 0;
        for lean in [true, false] {
            for case in [
                (0x5E01, 0x25E4_0000, 0x400, true, false),
                (0x5A01, 0x25C7_0000, 0x40, true, false),
                (0x5E01, 0x05E4_0000, 0x20, false, false),
                (0x5E01, 0x25E4_0000, 0x400, true, true),
                (0x5A01, 0x25C7_0000, 0x40, true, true),
            ] {
                let (mut candidate, mut reference) =
                    (make(false, lean, case), make(true, lean, case));
                let mut taken = 0;
                for field in 0..16 {
                    candidate.advance_frame().unwrap();
                    reference.advance_frame().unwrap();
                    assert!(candidate.cpu == reference.cpu, "{lean} {case:x?} {field}");
                    assert_eq!(candidate.clocks, reference.clocks);
                    assert_eq!(
                        candidate.bus.slice_digest, reference.bus.slice_digest,
                        "{lean} {case:x?} {field}"
                    );
                    let (ours, spans) = comparable(&mut candidate.bus);
                    let (theirs, none) = comparable(&mut reference.bus);
                    assert!(ours == theirs, "{lean} {case:x?} {field}");
                    assert_eq!(none, 0);
                    taken += spans;
                }
                assert!(candidate.cpu.state().instructions > 100_000);
                assert!(taken > 0, "{lean} {case:x?}");
                beside += taken;
            }
        }
        assert!(beside > 2_000, "{beside}");
    }
    // Cycle pattern words of banks A0 and B0, one half of VRAM each:
    // E is a CPU timing, 4 and 0 are reads of the displayed bitmap.
    const OPEN: [u16; 4] = [0xEEEE; 4];
    const BUSY: [u16; 4] = [0x0000; 4];
    const MIXED: [u16; 4] = [0x4E4E, 0x44EE, 0xEEE0, 0x0000];
    const HIGH: [u16; 4] = [0x4EE4, 0x0000, 0xEEEE, 0x0000];
    const SHOWN: [u16; 4] = [0x4444, 0xEEEE, 0xEEEE, 0xEEEE];
    const LATE: [u16; 4] = [0x44EE, 0x4444, 0xEEEE, 0xEEEE];
    const RARE: [u16; 4] = [0x4444, 0x444E, 0xEEEE, 0xEEEE];
    const INTO_BUSY: [u16; 4] = [0xEEEE, 0xEEEE, 0x4444, 0x4444];
    // Row 100 of the bitmap, and a place on it ahead of the beam.
    const ROW: u32 = 100 * 1024;
    const AHEAD: u32 = ROW + 480;
    /// (TVMD, cycle patterns, destination offset, starting line, video
    /// transport, stride, refresh timer)
    type Upload = (u16, [u16; 4], u32, u16, bool, u32, Option<(u32, u32)>);
    const BSC: u32 = 0xFFFF_FFE0;
    /// What surrounds an upload.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Board {
        Plain,
        /// CS3 as the BIOS leaves it: synchronous DRAM, refreshed.
        Retail,
        /// The line renderer relaxed playback runs with.
        Lines,
        /// A 16-bit High Work RAM: each longword read is two beats.
        Narrow,
        /// The memory enters self-refresh during the upload, and leaves it.
        SelfRefresh,
        /// A CPU holds the bus lock for stretches of the upload.
        Locked,
        /// A second upload follows on the channel, between two longwords
        /// of VRAM, while the read-ahead of the first still stands.
        Again,
    }
    /// An SCU upload of 3072 bytes from High Work RAM into VDP2 VRAM,
    /// begun in the middle of a line. NBG0 shows the start of VRAM as an
    /// opaque 512-dot RGB bitmap, so each written halfword is one dot.
    fn bitmap_upload(single: bool, case: Upload, board: Board) -> Bus {
        use crate::devices::VDP2;
        let (mode, cycles, offset, line, transport, stride, refresh) = case;
        let mut bus = Bus::default();
        if board == Board::Lines {
            bus.set_fast_video(true);
        }
        if transport {
            assert!(bus.enable_video_transport(true));
        }
        bus.set_fast_running(true);
        bus.transactions.single_dma_beat = single;
        let width = if board == Board::Narrow { 0xBC } else { 0xFC };
        bus.onchip[0].write32(BSC + 4, 0xA55A_0000 | width).unwrap();
        if board == Board::Retail {
            for (register, value) in [
                (0, 0x03F1),
                (8, 0x5555),
                (12, 0x0078),
                (24, 0x36),
                (20, 0),
                (16, 0x08),
            ] {
                bus.onchip[0]
                    .write32(BSC + register, 0xA55A_0000 | value)
                    .unwrap();
            }
        }
        if let Some((control, compare)) = refresh {
            bus.onchip[0].write32(BSC, 0xA55A_0000 | control).unwrap();
            bus.onchip[0].write32(BSC + 12, 0xA55A_0048).unwrap();
            bus.onchip[0]
                .write32(BSC + 24, 0xA55A_0000 | compare)
                .unwrap();
            bus.onchip[0].write32(BSC + 20, 0xA55A_0000).unwrap();
            bus.onchip[0].write32(BSC + 16, 0xA55A_0008).unwrap();
        }
        bus.write16(VDP2, mode).unwrap();
        bus.write16(VDP2 + 0x20, 0x0101).unwrap();
        bus.write16(VDP2 + 0x28, 0x0032).unwrap();
        bus.write16(VDP2 + 0xF8, 7).unwrap();
        bus.write16(VDP2 + 0x78, 1).unwrap();
        bus.write16(VDP2 + 0x7C, 1).unwrap();
        for (k, pattern) in cycles.into_iter().enumerate() {
            // CYCA0 and CYCB0.
            let register = VDP2 + 0x10 + [0, 2, 8, 10][k];
            bus.write16(register, pattern).unwrap();
        }
        // Reach the middle of the chosen line with the display mode
        // latched.
        while bus.raster.fields == 0 || bus.raster.line != line {
            bus.fast_advance(64).unwrap();
        }
        bus.fast_advance(800).unwrap();
        assert_eq!(bus.raster.line, line);
        for k in 0..1024 {
            bus.write32(HIGH_WRAM + 4 * k, 0xda00_b100 + 0x10001 * k)
                .unwrap();
        }
        for (register, value) in [
            (0, HIGH_WRAM),
            (4, VRAM + offset),
            (8, 3072),
            (12, stride),
            (20, 0x10107),
            (16, 0x101),
        ] {
            bus.write32(SCU + register, value).unwrap();
        }
        bus
    }
    /// The flush of a span is the only one before its writes when a CPU
    /// has changed the width of the picture since the last write of the
    /// upload: the dots left of the beam are composed again from the start
    /// of the line, and must not show what the span is about to write. The
    /// slice before ends on a unit, so the span is the first thing the bus
    /// does.
    #[test]
    fn relaxed_scu_vram_upload_composes_the_line_before_its_writes() {
        use crate::devices::VDP2;
        let make = |single, lines, journal| {
            let mut bus = Bus::default();
            if lines {
                bus.set_fast_video(true);
            }
            if journal {
                assert!(bus.enable_video_journal(true));
            }
            bus.set_fast_running(true);
            bus.transactions.single_dma_beat = single;
            bus.onchip[0].write32(BSC + 4, 0xA55A_00FC).unwrap();
            // NBG0 reads its bitmap at T0 to T3 of bank A; the CPU has
            // the rest.
            for (register, value) in [
                (0, 0x8000),
                (0x20, 0x0101),
                (0x28, 0x0032),
                (0xF8, 7),
                (0x78, 1),
                (0x7C, 1),
                (0x10, 0x4444),
                (0x12, 0xEEEE),
                (0x18, 0xEEEE),
                (0x1A, 0xEEEE),
            ] {
                bus.write16(VDP2 + register, value).unwrap();
            }
            while bus.raster.fields == 0 || bus.raster.line != 100 {
                bus.fast_advance(64).unwrap();
            }
            bus.fast_advance(1100).unwrap();
            assert_eq!(bus.raster.line, 100);
            for k in 0..256 {
                bus.write32(HIGH_WRAM + 4 * k, 0xFFFF_FFFF).unwrap();
            }
            for (register, value) in [
                (0, HIGH_WRAM),
                (4, VRAM + ROW),
                (8, 1024),
                (12, 0x101),
                (20, 7),
                (16, 0x101),
            ] {
                bus.write32(SCU + register, value).unwrap();
            }
            bus
        };
        let mut lit = 0;
        for (lines, journal) in [(false, false), (true, false), (true, true), (false, true)] {
            let (mut candidate, mut reference) =
                (make(false, lines, journal), make(true, lines, journal));
            // Single clocks to the end of the third unit: no beat is active.
            let mut units = 0;
            while units < 3 {
                for bus in [&mut candidate, &mut reference] {
                    bus.fast_advance(1).unwrap();
                }
                let transactions = &candidate.transactions;
                units += u32::from(
                    transactions.active.is_none()
                        && candidate
                            .scu
                            .b_bus_words(transactions.scu_read_ahead, VRAM..VRAM + 0x80000)
                            .is_some(),
                );
                assert!(candidate.main_clocks < reference.main_clocks + 200);
            }
            assert_eq!(candidate.transactions.scu_vram_words, 0);
            assert!(candidate.transactions.active == reference.transactions.active);
            // The CPU selects the 352-dot picture between two slices.
            for bus in [&mut candidate, &mut reference] {
                bus.write16(VDP2, 0x8001).unwrap();
                bus.fast_advance(64).unwrap();
            }
            assert!(candidate.transactions.scu_vram_words > 10);
            assert_eq!(candidate.main_clocks, reference.main_clocks);
            // The picture of the field of the upload.
            let fields = reference.raster.fields;
            while reference.raster.line < 230 {
                for bus in [&mut candidate, &mut reference] {
                    bus.fast_advance(256).unwrap();
                }
            }
            assert_eq!(reference.raster.fields, fields);
            assert_eq!(candidate.main_clocks, reference.main_clocks);
            assert_eq!(candidate.raster.counters(), reference.raster.counters());
            assert!(candidate.vdp2.vram == reference.vdp2.vram);
            let [a, b] = [&candidate, &reference].map(|bus| {
                bus.queued_framebuffer()
                    .unwrap_or_else(|| bus.vdp2.scanout(&bus.vdp1))
                    .unwrap()
            });
            assert!(a == b, "line renderer {lines}, journal {journal}");
            lit += b.chunks(4).filter(|dot| dot[..3] != [0, 0, 0]).count();
        }
        assert!(lit > 0);
    }
    /// One upload as whole longwords and as single beats, compared at
    /// every cut. Returns the longwords taken in spans, the spans whose
    /// writes waited and the pictures compared.
    fn compare_upload(case: Upload, board: Board) -> (u64, u64, u32) {
        let (mode, cycles, offset, _, transport, stride, _) = case;
        let (mut candidate, mut reference) = (
            bitmap_upload(false, case, board),
            bitmap_upload(true, case, board),
        );
        let mut renderers = [
            super::super::video_queue::Renderer::default(),
            super::super::video_queue::Renderer::default(),
        ];
        let window = offset as usize & !0xFFF;
        let window = window..(window + 0x2000).min(0x80000);
        let picture = |bus: &Bus| {
            bus.queued_framebuffer()
                .unwrap_or_else(|| bus.vdp2.framebuffer())
                .ok()
        };
        let blank = picture(&candidate);
        // The pictures are compared until the field after the transfer
        // has been composed.
        let shown = offset >> 10 == 100;
        let (mut done, mut pictures) = (None, 0);
        let mut again = board == Board::Again;
        for step in 0..40_000 {
            let clocks = if done.is_some() {
                256
            } else {
                [1, 3, 4, 11, 17, 2, 64, 256][step % 8]
            };
            for (bus, renderer) in [&mut candidate, &mut reference]
                .into_iter()
                .zip(&mut renderers)
            {
                if step == 40 {
                    // A new, higher-priority channel can preempt the upload.
                    for (offset, value) in [
                        (0, HIGH_WRAM + 2048),
                        (4, VRAM + offset + 0x1400),
                        (8, 64),
                        (12, stride),
                        (20, 7),
                        (16, 0x101),
                    ] {
                        bus.write32(SCU + 0x40 + offset, value).unwrap();
                    }
                }
                if step % 23 == 9 {
                    // An SH-2 used the external bus since the last beat.
                    bus.claim_external_bus(Processor::Slave);
                }
                match (board, step % 61) {
                    // MCR: self-refresh, and the refresh of the case again.
                    (Board::SelfRefresh, 20) => {
                        bus.onchip[0].write32(BSC + 12, 0xA55A_004C).unwrap()
                    }
                    (Board::SelfRefresh, 27) => {
                        bus.onchip[0].write32(BSC + 12, 0xA55A_0048).unwrap()
                    }
                    (Board::Locked, 14) => bus.transactions.lock = Some(Processor::Master),
                    (Board::Locked, 33) => bus.transactions.lock = None,
                    _ => {}
                }
                bus.fast_advance(clocks).unwrap();
                for chunk in bus.take_video_chunks() {
                    renderer.replay_bytes(&chunk).unwrap();
                }
                if transport {
                    assert!(renderer.vram()[window.clone()] == bus.vdp2.vram[window.clone()]);
                }
            }
            assert_eq!(candidate.main_clocks, reference.main_clocks, "{step}");
            assert_eq!(candidate.raster.counters(), reference.raster.counters());
            assert!(candidate.transactions.active == reference.transactions.active);
            assert!(candidate.same_active_cpu_transfers(&reference));
            assert_eq!(candidate.external_owner, reference.external_owner);
            candidate.onchip[0].assert_cached_read_bus_matches(&reference.onchip[0]);
            assert_eq!(candidate.fast_vdp1_busy, reference.fast_vdp1_busy);
            assert_eq!(candidate.fast_writes, reference.fast_writes);
            assert!(candidate.vdp2.vram[window.clone()] == reference.vdp2.vram[window.clone()]);
            assert_eq!(
                candidate.transactions.scu_read_ahead,
                reference.transactions.scu_read_ahead
            );
            assert_eq!(
                candidate.sound_rendezvous.next_id,
                reference.sound_rendezvous.next_id
            );
            for offset in [0, 4, 0x40, 0x44, 0x7c, 0xa4] {
                assert_eq!(
                    candidate.read32(SCU + offset),
                    reference.read32(SCU + offset)
                );
            }
            for register in [0, 8, 12, 16, 20, 24] {
                assert_eq!(
                    candidate.onchip[0].read32(BSC + register).ok(),
                    reference.onchip[0].read32(BSC + register).ok()
                );
            }
            if shown && step % 8 == 7 {
                let [a, b] = if transport {
                    [&renderers[0], &renderers[1]].map(|r| r.framebuffer().ok())
                } else {
                    [&candidate, &reference].map(picture)
                };
                assert!(a == b, "{board:?} {mode:#x} {cycles:x?} {offset:#x} {step}");
                pictures += u32::from(a.is_some() && a != blank);
            }
            if again && !reference.scu.dma_pending() {
                again = false;
                assert_ne!(reference.transactions.scu_read_ahead[0], 0);
                for bus in [&mut candidate, &mut reference] {
                    for (register, value) in [
                        (0, HIGH_WRAM + 1024),
                        (4, VRAM + offset + 0x1802),
                        (8, 1024),
                        (16, 0x101),
                    ] {
                        bus.write32(SCU + register, value).unwrap();
                    }
                }
            }
            if !reference.scu.dma_pending() {
                let fields = reference.raster.fields;
                if !shown || *done.get_or_insert(fields) + 2 <= fields {
                    break;
                }
            }
        }
        assert!(!candidate.scu.dma_pending() && !again);
        assert_eq!(candidate.read32(SCU + 0xa4).unwrap() & 0xa00, 0xa00);
        assert!(candidate.vdp2.vram == reference.vdp2.vram);
        if transport {
            assert!(renderers[0].vram() == &candidate.vdp2.vram[..]);
        }
        assert_eq!(reference.transactions.scu_vram_words, 0);
        (
            candidate.transactions.scu_vram_words,
            // A span whose writes wait takes more than three clocks a word.
            u64::from(candidate.transactions.scu_vram_waited),
            pictures,
        )
    }
    /// An SCU transfer from High Work RAM into VDP2 VRAM takes whole
    /// longwords and equals the single beats at every cut: in a bank the
    /// CPU owns, in a displayed bank where each write waits for an access
    /// timing, across the two halves of VRAM and their timings, with and
    /// without the video transport, with a refresh timer, an SH-2 that
    /// owned the external bus, a channel that preempts it and a stride
    /// the path refuses. A bitmap screen shows the destination: the
    /// picture is that of single beats, written behind and ahead of the
    /// beam.
    #[test]
    fn relaxed_scu_vram_upload_preserves_each_visible_bus_boundary() {
        let (mut taken, mut waited, mut pictures) = (0, 0, 0);
        // (TVMD, cycle patterns, destination offset, starting line, video
        // transport, stride, refresh timer, eligible)
        for (mode, cycles, offset, line, transport, stride, refresh, eligible) in [
            (0x8000, BUSY, 0x100, 0, false, 0x101, None, true),
            (0x8000, OPEN, 0x100, 0, true, 0x101, None, true),
            (0x8000, MIXED, 0x3_FE00, 0, false, 0x101, None, true),
            (0x8000, MIXED, 0x3_FE00, 100, true, 0x101, None, true),
            (0x8002, HIGH, 0x3_FF00, 221, true, 0x101, None, true),
            (0x8002, BUSY, 0x7_FC00, 30, false, 0x101, None, true),
            (0x8000, MIXED, 0x100, 0, false, 0x102, None, false),
            (0x8000, BUSY, 0x100, 262, true, 0x101, None, true),
            // The bitmap rows of lines 100 to 102, from the middle of 100.
            (0x8000, SHOWN, ROW, 100, false, 0x101, None, true),
            (0x8000, SHOWN, ROW, 100, true, 0x101, None, true),
            (0x8000, LATE, ROW, 100, false, 0x101, Some((4, 40)), true),
            (0x8000, SHOWN, ROW, 100, true, 0x101, Some((4, 9)), true),
            (
                0x8000,
                OPEN,
                0x100,
                50,
                false,
                0x101,
                Some((0x7F0, 57)),
                true,
            ),
            // From a half the CPU owns into one whose writes wait for
            // the blank.
            (0x8000, INTO_BUSY, 0x3_FF00, 100, false, 0x101, None, true),
            // One access timing in eight: the beam overtakes the writes
            // of line 100, which then show a field later.
            (0x8000, RARE, AHEAD, 100, false, 0x101, None, true),
            (0x8000, RARE, AHEAD, 100, true, 0x101, None, true),
        ] {
            let case = (mode, cycles, offset, line, transport, stride, refresh);
            let (words, waits, shown) = compare_upload(case, Board::Plain);
            assert_eq!(words > 0, eligible, "{mode:#x} {cycles:x?} {offset:#x}");
            taken += words;
            waited += waits;
            pictures += shown;
        }
        assert!(
            taken > 5000 && waited > 0 && pictures > 0,
            "{taken} {waited} {pictures}"
        );
    }
    /// The upload equals the single beats with the memory set-up every
    /// retail title runs under and with the line renderer of relaxed
    /// playback, and its spans decline where a beat would not start as
    /// they assume: a High Work RAM read in two beats, a memory in
    /// self-refresh, a CPU that holds the bus lock, a transfer that does
    /// not stand on a longword.
    #[test]
    fn relaxed_scu_vram_upload_follows_the_board_around_it() {
        for (board, eligible) in [
            (Board::Retail, true),
            (Board::Lines, true),
            (Board::Narrow, false),
            (Board::SelfRefresh, true),
            (Board::Locked, true),
            (Board::Again, true),
        ] {
            let refresh = (board == Board::SelfRefresh).then_some((4, 40));
            let (mut taken, mut pictures) = (0, 0);
            for (cycles, offset, transport) in [
                (SHOWN, ROW, false),
                (SHOWN, ROW, true),
                (RARE, AHEAD, false),
                (MIXED, 0x3_FE00, true),
                (OPEN, 0x100, false),
            ] {
                let case = (0x8000, cycles, offset, 100, transport, 0x101, refresh);
                let (words, _, shown) = compare_upload(case, board);
                assert_eq!(words > 0, eligible, "{board:?} {cycles:x?} {offset:#x}");
                taken += words;
                pictures += shown;
            }
            assert!(
                pictures > 0 && (taken > 1000 || !eligible),
                "{board:?} {taken}"
            );
        }
    }
    /// The whole longwords of an upload stop at the end of VDP1 VRAM: the
    /// framebuffer behind it is another port.
    #[test]
    fn relaxed_scu_upload_stops_at_the_end_of_vdp1_vram() {
        let make = |single| {
            let mut bus = Bus::default();
            bus.set_fast_running(true);
            bus.transactions.single_dma_beat = single;
            bus.onchip[0].write32(0xFFFF_FFE4, 0xA55A_00FC).unwrap();
            for k in 0..32 {
                bus.write32(HIGH_WRAM + 4 * k, 0x5a00_b100 + 0x10001 * k)
                    .unwrap();
            }
            for (offset, value) in [
                (0, HIGH_WRAM),
                (4, vdp1::FRAMEBUFFER - 32),
                (8, 96),
                (12, 0x101),
                (20, 7),
                (16, 0x101),
            ] {
                bus.write32(SCU + offset, value).unwrap();
            }
            bus
        };
        let (mut candidate, mut reference) = (make(false), make(true));
        for step in 0..400 {
            let clocks = [1, 3, 64, 4, 11][step % 5];
            assert_eq!(
                candidate.fast_advance(clocks),
                reference.fast_advance(clocks)
            );
            assert_eq!(candidate.main_clocks, reference.main_clocks);
            assert_eq!(candidate.fast_vdp1_busy, reference.fast_vdp1_busy);
            assert_eq!(candidate.read32(SCU + 0xa4), reference.read32(SCU + 0xa4));
        }
        assert!(!reference.scu.dma_pending() && !candidate.scu.dma_pending());
        assert!(candidate.vdp1.vram == reference.vdp1.vram);
        assert!(candidate.vdp1.draw_buffer_mut()[..64] == reference.vdp1.draw_buffer_mut()[..64]);
        assert!(candidate.transactions.fast_dma_clocks > 0);
    }
    /// An SCU transfer from the CD block's data port takes whole longwords
    /// before the next device edge and equals the single beats at every
    /// cut: with BSC waits, a refresh timer, a channel that preempts it, a
    /// transfer that outlasts the data, an odd tail and the end of RAM.
    #[test]
    fn relaxed_scu_cd_download_preserves_each_visible_bus_boundary() {
        const BSC: u32 = 0xFFFF_FFE0;
        let (mut taken, mut refreshes) = (0, 0);
        for (widths, waits, refresh, bytes, room, preempt, eligible) in [
            (0xfc, 0xaaff, None, 1024, 0x4000, false, true),
            (0xfc, 0, None, 1024, 0x4000, false, true),
            (0xbc, 0xaaff, None, 1024, 0x4000, false, false),
            (0xfc, 0xaaff, Some(40), 1024, 0x4000, false, true),
            (0xfc, 0, Some(7), 600, 0x4000, true, true),
            (0xfc, 0xaaff, None, 1022, 0x4000, true, true),
            (0xfc, 0, Some(40), 1024, 512, false, true),
            (0xfc, 0xaaff, Some(19), 255, 0x4000, false, true),
            (0xfc, 0xaaff, Some(40), 1024, 0x4002, false, false),
        ] {
            let destination = HIGH_WRAM + WRAM_SIZE as u32 - room;
            let make = |single| {
                let mut bus = Bus::default();
                bus.cd.mount(
                    crate::media::Media::iso(include_bytes!("../../web/star-collector.iso"))
                        .unwrap(),
                );
                // Get TOC: 408 bytes wait at the data port.
                for (offset, value) in [(0x18, 0x0200), (0x1C, 0), (0x20, 0), (0x24, 0)] {
                    bus.cd
                        .write16(crate::cd::REGISTERS + offset, value)
                        .unwrap();
                }
                bus.advance_clocks(1075).unwrap();
                bus.set_fast_running(true);
                bus.transactions.single_dma_beat = single;
                bus.onchip[0]
                    .write32(BSC + 4, 0xA55A_0000 | widths)
                    .unwrap();
                bus.onchip[0].write32(BSC + 8, 0xA55A_0000 | waits).unwrap();
                if let Some(compare) = refresh {
                    // Normal refresh on a DRAM-class area, so that requests
                    // are latched and granted between the beats.
                    bus.onchip[0].write32(BSC, 0xA55A_0004).unwrap();
                    bus.onchip[0].write32(BSC + 12, 0xA55A_0048).unwrap();
                    bus.onchip[0]
                        .write32(BSC + 24, 0xA55A_0000 | compare)
                        .unwrap();
                    bus.onchip[0].write32(BSC + 20, 0xA55A_0000).unwrap();
                    bus.onchip[0].write32(BSC + 16, 0xA55A_0008).unwrap();
                }
                for k in 0..64 {
                    bus.write32(HIGH_WRAM + 4 * k, 0x5a00_b100 + 0x10001 * k)
                        .unwrap();
                }
                for (offset, value) in [
                    (0, crate::cd::DATA),
                    (4, destination),
                    (8, bytes),
                    (12, 2),
                    (20, 0x10107),
                    (16, 0x101),
                ] {
                    bus.write32(SCU + offset, value).unwrap();
                }
                bus
            };
            let (mut candidate, mut reference) = (make(false), make(true));
            assert_eq!(candidate.cd.peek16(crate::cd::DATA), Ok(0x4100));
            for step in 0..4096 {
                let clocks = [1, 3, 4, 11, 17, 2, 64, 256, 9][step % 9];
                for bus in [&mut candidate, &mut reference] {
                    if preempt && step == 5 {
                        // A new, higher-priority channel takes the bus.
                        for (offset, value) in [
                            (0, HIGH_WRAM),
                            (4, vdp1::VRAM + 1024),
                            (8, 32),
                            (12, 0x101),
                            (20, 7),
                            (16, 0x101),
                        ] {
                            bus.write32(SCU + 0x40 + offset, value).unwrap();
                        }
                    }
                    bus.fast_advance(clocks).unwrap();
                }
                assert_eq!(candidate.main_clocks, reference.main_clocks, "{step}");
                assert!(candidate.same_active_cpu_transfers(&reference));
                assert_eq!(candidate.external_owner, reference.external_owner);
                candidate.onchip[0].assert_cached_read_bus_matches(&reference.onchip[0]);
                assert_eq!(candidate.scu.abus_held(), reference.scu.abus_held());
                assert_eq!(candidate.fast_writes, reference.fast_writes);
                assert_eq!(
                    candidate.cd.peek16(crate::cd::DATA),
                    reference.cd.peek16(crate::cd::DATA)
                );
                assert_eq!(
                    candidate.transactions.scu_read_ahead,
                    reference.transactions.scu_read_ahead
                );
                assert_eq!(
                    candidate.sound_rendezvous.next_id,
                    reference.sound_rendezvous.next_id
                );
                for offset in [0, 4, 0x7c, 0xa4] {
                    assert_eq!(
                        candidate.read32(SCU + offset),
                        reference.read32(SCU + offset)
                    );
                }
                assert_eq!(
                    candidate.onchip[0].read32(BSC + 16),
                    reference.onchip[0].read32(BSC + 16)
                );
                refreshes += u32::from(reference.onchip[0].refresh_pending());
                if step % 8 == 0 || !reference.scu.dma_pending() {
                    assert!(candidate.high == reference.high);
                    assert!(candidate.vdp1.vram[..2048] == reference.vdp1.vram[..2048]);
                }
                if !reference.scu.dma_pending() {
                    break;
                }
            }
            assert!(!candidate.scu.dma_pending());
            let at = (WRAM_SIZE as u32 - room) as usize;
            if room & 3 == 0 {
                assert_eq!(&candidate.high[at..at + 4], &[0x41, 0, 0, 150]);
            }
            assert_eq!(
                candidate.transactions.fast_dma_clocks > 0,
                eligible,
                "{widths:#x} {waits:#x} {refresh:?} {bytes}"
            );
            taken += candidate.transactions.fast_dma_clocks;
        }
        assert!(taken > 10_000, "{taken}");
        // Requests seen waiting at the end of a step; more are granted
        // inside steps.
        assert!(refreshes > 5, "{refreshes}");
    }
    #[test]
    fn relaxed_memory_spans_keep_physical_dma_boundaries() {
        for (burst, destination) in [
            (false, VRAM),
            (true, VRAM),
            (false, vdp1::VRAM),
            (true, vdp1::VRAM),
        ] {
            for (waits, room, peer) in [
                (0xaaff, true, false),
                (0xaaff, false, false),
                (0, false, false),
                (0, true, false),
                (0, true, true),
            ] {
                let make = |single| {
                    let mut bus = Bus::default();
                    if burst {
                        assert!(bus.enable_video_transport(true));
                    }
                    bus.set_fast_running(true);
                    if destination == vdp1::VRAM {
                        // Make all charges observable even after the device catch-up.
                        bus.fast_vdp1_busy[0].set(20000);
                    }
                    bus.transactions.single_dma_beat = single;
                    // VDP1 previously replayed each accepted store. Use that
                    // path as the reference, including both write markers.
                    bus.dmac_read_tail = !single || destination == VRAM;
                    bus.transactions.dmac_write_wait_enabled = true;
                    bus.onchip[0].write32(0xFFFF_FFE4, 0xA55A_00BC).unwrap();
                    bus.onchip[0]
                        .write32(0xFFFF_FFE8, 0xA55A_0000 | waits)
                        .unwrap();
                    for j in 0..128 {
                        bus.write32(LOW_WRAM + j * 4, 0x2400_0000 + j).unwrap();
                    }
                    if peer {
                        // Enabled second channel waiting for an external edge.
                        bus.onchip[0].write32(DMAC + 0x1c, 0x41).unwrap();
                    }
                    for (offset, value) in [
                        (0, LOW_WRAM),
                        (4, destination),
                        (8, 128),
                        (12, 0x5E05 | if burst { 0x10 } else { 0 }),
                        (0x30, 1),
                    ] {
                        bus.onchip[0].write32(DMAC + offset, value).unwrap();
                    }
                    bus
                };
                let (mut candidate, mut reference) = (make(false), make(true));
                let mut renderers = [
                    super::super::video_queue::Renderer::default(),
                    super::super::video_queue::Renderer::default(),
                ];
                for step in 0..1024 {
                    let clocks = if room {
                        [1, 4, 11, 32, 128, 2, 7][step % 7]
                    } else {
                        12
                    };
                    for bus in [&mut candidate, &mut reference] {
                        bus.fast_advance(clocks).unwrap();
                    }
                    if burst {
                        for (bus, renderer) in [&mut candidate, &mut reference]
                            .into_iter()
                            .zip(&mut renderers)
                        {
                            for chunk in bus.take_video_chunks() {
                                renderer.replay_bytes(&chunk).unwrap();
                            }
                            assert_eq!(&renderer.vram()[..512], &bus.vdp2.vram[..512]);
                        }
                    }
                    assert_eq!(candidate.fast_vdp1_busy, reference.fast_vdp1_busy);
                    assert_eq!(candidate.main_clocks, reference.main_clocks);
                    assert_eq!(candidate.fast_writes, reference.fast_writes);
                    assert!(candidate.transactions.active == reference.transactions.active);
                    assert!(candidate.transactions.internal == reference.transactions.internal);
                    assert!(candidate.transactions.writes == reference.transactions.writes);
                    assert!(
                        *candidate.transactions.journals[2].borrow()
                            == *reference.transactions.journals[2].borrow()
                    );
                    assert_eq!(
                        candidate.sound_rendezvous.next_id,
                        reference.sound_rendezvous.next_id
                    );
                    assert!(candidate.same_active_cpu_transfers(&reference));
                    assert!(candidate.same_cpu_journals(&reference));
                    assert_eq!(
                        candidate.transactions.dmac_owner,
                        reference.transactions.dmac_owner
                    );
                    assert_eq!(
                        candidate.transactions.dmac_yield,
                        reference.transactions.dmac_yield
                    );
                    for offset in [0, 4, 8, 12, 0x30] {
                        assert_eq!(
                            candidate.onchip[0].read32(DMAC + offset),
                            reference.onchip[0].read32(DMAC + offset)
                        );
                    }
                    for j in 0..128 {
                        assert_eq!(
                            candidate.read32(destination + j * 4),
                            reference.read32(destination + j * 4)
                        );
                    }
                }
                assert!(candidate.transactions.fast_dma_clocks > 0);
                let prefixes = candidate.transactions.dmac_prefixes;
                assert_eq!(prefixes[7] + prefixes[8] > 0, room);
                assert_eq!(prefixes[8] > 0, room && !peer);
                assert!(prefixes[1..7].iter().any(|&n| n > 0), "{prefixes:?}");

                assert_eq!(candidate.read32(destination + 127 * 4), Ok(0x2400_007f));
            }
        }
    }

    /// A displayed bank grants the CPU only its own access timings, or
    /// none before blanking. Whole units are taken where no write can wait
    /// and equal the single beats everywhere.
    #[test]
    fn relaxed_vdp2_spans_follow_the_display_access_timings() {
        use crate::devices::VDP2;
        let destination = VRAM + 0x100;
        // (TVMD, cycle pattern words of bank A0, a whole unit is expected)
        for (mode, cycles, whole) in [
            (0x8000, [0x0000, 0x0000], true),
            (0x8002, [0x0000, 0x0000], true),
            (0x8000, [0xEEEE, 0xEEEE], true),
            (0x8002, [0xEEEE, 0x0000], true),
            (0x8000, [0x0E0E, 0x00EE], true),
            (0x8002, [0x0EE0, 0x0000], true),
        ] {
            for (line, burst) in [(0, false), (0, true), (221, false), (221, true)] {
                let make = |single| {
                    let mut bus = Bus::default();
                    if burst {
                        assert!(bus.enable_video_transport(true));
                    }
                    bus.set_fast_running(true);
                    bus.transactions.single_dma_beat = single;
                    bus.dmac_read_tail = true;
                    bus.transactions.dmac_write_wait_enabled = true;
                    bus.onchip[0].write32(0xFFFF_FFE4, 0xA55A_00BC).unwrap();
                    bus.onchip[0].write32(0xFFFF_FFE8, 0xA55A_0000).unwrap();
                    bus.write16(VDP2, mode).unwrap();
                    bus.write16(VDP2 + 0x20, 1).unwrap();
                    bus.write16(VDP2 + 0x10, cycles[0]).unwrap();
                    bus.write16(VDP2 + 0x12, cycles[1]).unwrap();
                    // Reach the chosen line with the display mode latched.
                    while bus.raster.fields == 0 || bus.raster.line != line {
                        bus.fast_advance(64).unwrap();
                    }
                    for j in 0..512 {
                        bus.write32(LOW_WRAM + j * 4, 0x2400_0000 + j).unwrap();
                    }
                    for (offset, value) in [
                        (0, LOW_WRAM),
                        (4, destination),
                        (8, 512),
                        (12, 0x5E05 | if burst { 0x10 } else { 0 }),
                        (0x30, 1),
                    ] {
                        bus.onchip[0].write32(DMAC + offset, value).unwrap();
                    }
                    bus
                };
                let (mut candidate, mut reference) = (make(false), make(true));
                let before = candidate.transactions.dmac_prefixes;
                for step in 0..6000 {
                    let clocks = [1, 4, 11, 32, 128, 2, 7, 256][step % 8];
                    for bus in [&mut candidate, &mut reference] {
                        bus.fast_advance(clocks).unwrap();
                    }
                    if burst {
                        for bus in [&mut candidate, &mut reference] {
                            bus.take_video_chunks();
                        }
                    }
                    assert_eq!(candidate.main_clocks, reference.main_clocks);
                    assert_eq!(candidate.fast_writes, reference.fast_writes);
                    assert_eq!(candidate.raster.counters(), reference.raster.counters());
                    assert!(candidate.transactions.active == reference.transactions.active);
                    assert!(candidate.transactions.internal == reference.transactions.internal);
                    assert!(candidate.transactions.writes == reference.transactions.writes);
                    assert!(
                        *candidate.transactions.journals[2].borrow()
                            == *reference.transactions.journals[2].borrow()
                    );
                    assert_eq!(
                        candidate.sound_rendezvous.next_id,
                        reference.sound_rendezvous.next_id
                    );
                    assert!(candidate.same_active_cpu_transfers(&reference));
                    assert!(candidate.same_cpu_journals(&reference));
                    assert_eq!(
                        candidate.transactions.dmac_owner,
                        reference.transactions.dmac_owner
                    );
                    assert_eq!(
                        candidate.transactions.dmac_yield,
                        reference.transactions.dmac_yield
                    );
                    for offset in [0, 4, 8, 12, 0x30] {
                        assert_eq!(
                            candidate.onchip[0].read32(DMAC + offset),
                            reference.onchip[0].read32(DMAC + offset)
                        );
                    }
                    if step % 16 == 0 {
                        assert!(candidate.vdp2.vram[..0x1000] == reference.vdp2.vram[..0x1000]);
                    }
                }
                assert!(candidate.vdp2.vram[..0x1000] == reference.vdp2.vram[..0x1000]);
                assert_eq!(candidate.read32(destination + 511 * 4), Ok(0x2400_01ff));
                let prefixes = candidate.transactions.dmac_prefixes;
                assert_eq!(
                    prefixes[8] > before[8],
                    whole,
                    "{mode:#x} {cycles:x?} {prefixes:?}"
                );
            }
        }
    }

    /// A block in High Work RAM, where Fighting Vipers keeps its screens.
    const HIGH_BLOCK: u32 = HIGH_WRAM + 0xC_0000;
    /// Longword `j` of the block below. Neither half is zero, so a
    /// written halfword differs from cleared VRAM.
    fn block_long(j: u32) -> u32 {
        0x2401_0001 + 0x0001_0001 * j
    }
    /// A cycle-steal block of 16-byte units from low RAM to VDP2 VRAM,
    /// optionally with a refresh timer whose requests fall between and
    /// inside the units.
    fn vram_block(single: bool, lean: bool, refresh: Option<(u32, u32)>, longs: u32) -> Bus {
        vram_block_from(LOW_WRAM, single, lean, refresh, longs)
    }
    /// The same from any source. High RAM is longword synchronous DRAM
    /// with a refresh set-up, and an ordinary 16-bit area without one.
    fn vram_block_from(
        source: u32,
        single: bool,
        lean: bool,
        refresh: Option<(u32, u32)>,
        longs: u32,
    ) -> Bus {
        const BSC: u32 = 0xFFFF_FFE0;
        let mut bus = Bus::default();
        // The renderer follows VRAM through the recorded updates.
        assert!(bus.enable_video_transport(true));
        bus.set_fast_running(true);
        bus.lean_units = lean;
        bus.transactions.single_dma_beat = single;
        bus.dmac_read_tail = true;
        bus.transactions.dmac_write_wait_enabled = true;
        bus.skip_blocked_local_dma_write = true;
        bus.onchip[0].write32(BSC + 4, 0xA55A_00BC).unwrap();
        bus.onchip[0].write32(BSC + 8, 0xA55A_0000).unwrap();
        if let Some((control, compare)) = refresh {
            bus.onchip[0].write32(BSC, 0xA55A_0000 | control).unwrap();
            bus.onchip[0].write32(BSC + 12, 0xA55A_0048).unwrap();
            bus.onchip[0]
                .write32(BSC + 24, 0xA55A_0000 | compare)
                .unwrap();
            bus.onchip[0].write32(BSC + 20, 0xA55A_0000).unwrap();
            bus.onchip[0].write32(BSC + 16, 0xA55A_0008).unwrap();
        }
        for j in 0..longs {
            bus.write32(source + j * 4, block_long(j)).unwrap();
        }
        for (offset, value) in [
            (0, source),
            (4, VRAM + 0x100),
            (8, longs),
            (12, 0x5E05),
            (0x30, 1),
        ] {
            bus.onchip[0].write32(DMAC + offset, value).unwrap();
        }
        bus
    }

    /// Everything of a block transfer that a later beat, a CPU or a device
    /// can see is the same on both boards.
    fn assert_same_block(candidate: &Bus, reference: &Bus) {
        assert_eq!(candidate.main_clocks, reference.main_clocks);
        assert_eq!(candidate.fast_writes, reference.fast_writes);
        assert_eq!(candidate.external_owner, reference.external_owner);
        candidate.onchip[0].assert_cached_read_bus_matches(&reference.onchip[0]);
        assert!(candidate.transactions.active == reference.transactions.active);
        assert!(candidate.transactions.internal == reference.transactions.internal);
        assert!(candidate.transactions.writes == reference.transactions.writes);
        assert!(
            *candidate.transactions.journals[2].borrow()
                == *reference.transactions.journals[2].borrow()
        );
        assert_eq!(
            candidate.sound_rendezvous.next_id,
            reference.sound_rendezvous.next_id
        );
        assert!(candidate.same_active_cpu_transfers(reference));
        assert!(candidate.same_cpu_journals(reference));
        assert_eq!(
            candidate.transactions.dmac_owner,
            reference.transactions.dmac_owner
        );
        assert_eq!(
            candidate.transactions.dmac_yield,
            reference.transactions.dmac_yield
        );
        assert_eq!(
            candidate.transactions.previous_dmac,
            reference.transactions.previous_dmac
        );
        assert_eq!(
            candidate.transactions.previous,
            reference.transactions.previous
        );
        for offset in [0, 4, 8, 12, 0x30] {
            assert_eq!(
                candidate.onchip[0].read32(DMAC + offset),
                reference.onchip[0].read32(DMAC + offset)
            );
        }
        assert_eq!(
            candidate.onchip[0].refresh_pending(),
            reference.onchip[0].refresh_pending()
        );
        assert!(candidate.vdp2.vram[..0x1000] == reference.vdp2.vram[..0x1000]);
    }

    /// Whole units between two device edges, units begun at a unit
    /// boundary and refreshes completed inside a span equal the single
    /// beats at every step, with refresh requests between and inside units.
    #[test]
    fn relaxed_whole_units_equal_the_single_beats_through_refresh() {
        let mut refreshes = 0;
        // (source, refresh set-up, CS3 as a 32-bit area in BCR2, the
        // source's bus width, whole units taken)
        for (source, refresh, wide, width, whole) in [
            (LOW_WRAM, None, false, 2, true),
            (LOW_WRAM, Some((4, 40)), false, 2, true),
            (LOW_WRAM, Some((4, 9)), false, 2, false),
            (LOW_WRAM, Some((0x7F0, 57)), false, 2, true),
            // High RAM without a refresh set-up is an ordinary 16-bit area.
            (HIGH_BLOCK, None, false, 2, false),
            (HIGH_BLOCK, Some((4, 40)), false, 2, false),
            (HIGH_BLOCK, Some((0x7F0, 57)), false, 2, false),
            // CS3 as the BIOS leaves it: longword synchronous DRAM.
            (HIGH_BLOCK, Some((0x3F1, 54)), false, 4, true),
            (HIGH_BLOCK, Some((0x3F1, 40)), false, 4, true),
            (HIGH_BLOCK, Some((0x3F1, 9)), false, 4, true),
            // Thirty-two bits wide without being synchronous DRAM: the
            // ordinary area a reset leaves, DRAM and pseudo-SRAM. Their
            // units stay on the ordinary path.
            (HIGH_BLOCK, None, true, 4, false),
            (HIGH_BLOCK, Some((0x3F0, 54)), true, 4, false),
            (HIGH_BLOCK, Some((0x3F2, 54)), false, 4, false),
            (HIGH_BLOCK, Some((0x3F3, 54)), false, 4, false),
        ] {
            let make = |single| {
                let mut bus = vram_block_from(source, single, false, refresh, 512);
                if wide {
                    bus.onchip[0].write32(0xFFFF_FFE4, 0xA55A_00FC).unwrap();
                }
                assert_eq!(bus.onchip[0].external_bus_width(source), width);
                bus
            };
            let (mut candidate, mut reference) = (make(false), make(true));
            let mut renderers = [
                super::super::video_queue::Renderer::default(),
                super::super::video_queue::Renderer::default(),
            ];
            for step in 0..4000 {
                let clocks = [1, 4, 11, 32, 128, 2, 7, 256][step % 8];
                for (bus, renderer) in [&mut candidate, &mut reference]
                    .into_iter()
                    .zip(&mut renderers)
                {
                    bus.fast_advance(clocks).unwrap();
                    for chunk in bus.take_video_chunks() {
                        renderer.replay_bytes(&chunk).unwrap();
                    }
                    assert!(renderer.vram()[..0x1000] == bus.vdp2.vram[..0x1000]);
                }
                assert_same_block(&candidate, &reference);
                refreshes += u32::from(refresh.is_some() && reference.onchip[0].refresh_pending());
            }
            assert_eq!(
                candidate.read32(VRAM + 0x100 + 511 * 4),
                Ok(block_long(511))
            );
            assert_eq!(candidate.onchip[0].read32(DMAC + 12).unwrap() & 2, 2);
            // A request inside every unit leaves no boundary without one.
            assert_eq!(
                candidate.transactions.dmac_units > 0,
                whole,
                "{source:#x} {refresh:?}"
            );
        }
        // Requests seen waiting at the end of a step.
        assert!(refreshes > 100, "{refreshes}");
    }

    /// The same with the block in burst mode, with a count that leaves
    /// less than a unit, and with the slave CPU reading the external bus
    /// between the master's units.
    #[test]
    fn relaxed_whole_units_keep_burst_tail_and_peer_order() {
        let refresh = Some((4, 40));
        let retail = Some((0x3F1, 54));
        for (source, control, longs, peer, refresh) in [
            (LOW_WRAM, 0x5E15, 512, false, None),
            (LOW_WRAM, 0x5E15, 512, false, refresh),
            (LOW_WRAM, 0x5E05, 510, false, refresh),
            (LOW_WRAM, 0x5E05, 512, true, refresh),
            (LOW_WRAM, 0x5E15, 512, true, None),
            (HIGH_BLOCK, 0x5E15, 512, false, retail),
            (HIGH_BLOCK, 0x5E05, 510, false, retail),
            (HIGH_BLOCK, 0x5E05, 512, true, retail),
            (HIGH_BLOCK, 0x5E15, 512, true, retail),
        ] {
            let make = |single| {
                let mut bus = vram_block_from(source, single, false, refresh, longs);
                bus.slave_enabled = peer;
                bus.onchip[0].write32(DMAC + 12, control).unwrap();
                bus
            };
            let (mut candidate, mut reference) = (make(false), make(true));
            let (mut completed, mut reading, mut left) = (0, false, false);
            for step in 0..6000 {
                let clocks = [1, 4, 11, 32, 128, 2, 7, 256][step % 8];
                // The slave reads now and then, so that a unit begins with
                // the slave waiting, with the bus left to it, and with
                // neither.
                let mut read = [Ok(0); 2];
                for (bus, read) in [&mut candidate, &mut reference].into_iter().zip(&mut read) {
                    if peer && (reading || step % 5 == 0) {
                        *read = bus.replay_cpu(Processor::Slave).read32(HIGH_WRAM + 0x800);
                        if read.is_ok() {
                            bus.finish_cpu_transaction(Processor::Slave);
                        }
                    }
                    bus.fast_advance(clocks).unwrap();
                    bus.take_video_chunks();
                }
                assert_eq!(read[0], read[1]);
                if peer && (reading || step % 5 == 0) {
                    reading = read[0].is_err();
                    completed += u32::from(!reading);
                }
                left |= candidate.external_owner.get() == Some(Processor::Slave)
                    && candidate.transactions.journals[1]
                        .borrow()
                        .waiting
                        .is_none();
                assert_same_block(&candidate, &reference);
            }
            assert_eq!(candidate.onchip[0].read32(DMAC + 8), Ok(0));
            assert_eq!(candidate.onchip[0].read32(DMAC + 12), Ok(control | 2));
            assert_eq!(completed > 100, peer, "{completed}");
            assert_eq!(left, peer);
            // A burst keeps the bus between its units.
            assert_eq!(
                candidate.transactions.dmac_units > 0,
                control & 0x10 == 0,
                "{control:x}"
            );
        }
    }

    /// Lean playback takes a unit whole even across the next device edge
    /// and keeps the bus until its last beat would end. Against the single
    /// beats it is never behind and at most one unit ahead, and it ends
    /// the block at the same clock; a save state keeps the held bus.
    #[test]
    fn lean_whole_units_cross_device_edges_at_most_one_unit_early() {
        let held = |bus: &Bus| {
            matches!(
                bus.transactions.active,
                Some(Active {
                    owner: Owner::DmacUnit(Processor::Master),
                    ..
                })
            )
        };
        // The halfwords of the block that have reached VRAM.
        let written = |bus: &Bus| {
            (0..1024usize)
                .map(|h| {
                    let half = &bus.vdp2.vram[0x100 + 2 * h..0x102 + 2 * h];
                    let value = block_long(h as u32 / 2).to_be_bytes();
                    assert!(half == &value[2 * (h % 2)..2 * (h % 2) + 2] || half == [0; 2]);
                    half != [0; 2]
                })
                .collect::<Vec<_>>()
        };
        let count = |bus: &Bus| bus.onchip[0].read32(DMAC + 8).unwrap();
        for (source, refresh) in [
            (LOW_WRAM, None),
            (LOW_WRAM, Some((4, 40))),
            (HIGH_BLOCK, Some((0x3F1, 40))),
            (HIGH_BLOCK, Some((0x3F1, 54))),
        ] {
            let (mut candidate, mut reference) = (
                vram_block_from(source, false, true, refresh, 512),
                vram_block_from(source, true, false, refresh, 512),
            );
            let mut restored: Option<Bus> = None;
            let (mut holds, mut ends) = (0, [None; 2]);
            let mut renderer = super::super::video_queue::Renderer::default();
            for step in 0..4000 {
                let clocks = [1, 4, 11, 32, 128, 2, 7, 256][step % 8];
                for bus in [&mut candidate, &mut reference] {
                    bus.fast_advance(clocks).unwrap();
                }
                reference.take_video_chunks();
                for chunk in candidate.take_video_chunks() {
                    renderer.replay_bytes(&chunk).unwrap();
                }
                assert!(renderer.vram()[..0x1000] == candidate.vdp2.vram[..0x1000]);
                if let Some(restored) = &mut restored {
                    restored.fast_advance(clocks).unwrap();
                    restored.take_video_chunks();
                    assert!(restored.transactions.active == candidate.transactions.active);
                    assert_eq!(count(restored), count(&candidate));
                    assert!(restored.vdp2.vram[..0x1000] == candidate.vdp2.vram[..0x1000]);
                }
                assert_eq!(candidate.main_clocks, reference.main_clocks);
                assert!(candidate.transactions.state_valid(&candidate.scu));
                // TCR counts longwords: four to a unit.
                assert!(count(&candidate) <= count(&reference), "{step}");
                assert!(count(&candidate) + 4 >= count(&reference), "{step}");
                let (ours, theirs) = (written(&candidate), written(&reference));
                assert!(
                    ours.iter()
                        .zip(&theirs)
                        .all(|(ours, theirs)| ours >= theirs)
                );
                let ahead =
                    ours.iter().filter(|&&w| w).count() - theirs.iter().filter(|&&w| w).count();
                assert!(ahead <= 8, "{step} {ahead}");
                if held(&candidate) {
                    holds += 1;
                    // The unit is complete but for the time its beats take,
                    // and the bus is the DMAC's also after a refresh.
                    assert_eq!(candidate.external_owner.get(), Some(Processor::Master));
                    assert!(candidate.transactions.dmac_owner.is_none());
                    assert!(*candidate.transactions.journals[2].borrow() == Journal::default());
                    assert!(!candidate.fast_bus_quiet());
                    if holds == 3 {
                        let bytes = bincode::serialize(&candidate).unwrap();
                        let mut bus: Bus = bincode::deserialize(&bytes).unwrap();
                        assert!(bus.transactions.state_valid(&bus.scu));
                        assert!(held(&bus));
                        // The tier is selected again at the next run.
                        assert!(!bus.lean_units);
                        bus.lean_units = true;
                        bus.transactions.dmac_write_wait_enabled = true;
                        bus.dmac_read_tail = true;
                        restored = Some(bus);
                    }
                }
                for (end, bus) in ends.iter_mut().zip([&candidate, &reference]) {
                    if end.is_none() && bus.onchip[0].read32(DMAC + 12).unwrap() & 2 != 0 {
                        *end = Some(bus.main_clocks);
                    }
                }
            }
            assert!(holds > 50, "{holds}");
            // Every unit but the last, which ends the block on the
            // ordinary path.
            assert_eq!(candidate.transactions.dmac_units, 127);
            assert!(ends[0].is_some() && ends[0] == ends[1], "{ends:?}");
            assert!(candidate.vdp2.vram[..0x1000] == reference.vdp2.vram[..0x1000]);
            assert_eq!(
                candidate.read32(VRAM + 0x100 + 511 * 4),
                Ok(block_long(511))
            );
            assert!(restored.is_some());
        }
    }

    /// A write to a displayed bank can wait for its access timing or for
    /// blanking. Lean playback holds a unit across a device edge there only
    /// where the unit ends inside the blanking interval the raster is in,
    /// where no write waits. While it holds one it is at most that unit
    /// ahead of the single beats, and it equals them whenever it holds
    /// none: from start positions across a displayed line, the last
    /// displayed lines, the first lines of vertical blanking and the
    /// field's last line, in slices of several sizes.
    #[test]
    fn lean_whole_units_hold_a_displayed_bank_only_inside_blanking() {
        use crate::devices::VDP2;
        const LONGS: u32 = 64;
        // The line a block starts in: a displayed line, the last displayed
        // lines, vertical blanking, and the field's last line, from which
        // the block runs into the next field's first displayed line.
        const LINES: [u16; 4] = [100, 221, 261, 262];
        // For each setting of the cycle patterns and each start line: the
        // holds seen; of them, those in the horizontal blanking of a
        // displayed line, those across a line's end in vertical blanking
        // and those in the field's last line; the steps at which the
        // single beats stood on a displayed line with the block
        // unfinished; the runs whose block was unfinished at the field's
        // end.
        #[derive(Default, Debug, Clone, Copy)]
        struct Seen {
            holds: u32,
            horizontal: u32,
            across: u32,
            last: u32,
            displayed: u32,
            wrapped: u32,
        }
        let mut seen = [[Seen::default(); 4]; 2];
        for (setting, cycles) in [[0x0000, 0x0000], [0x0E0E, 0x00EE]].into_iter().enumerate() {
            let seed = {
                let mut bus = Bus::default();
                bus.set_fast_running(true);
                bus.lean_units = true;
                bus.dmac_read_tail = true;
                bus.transactions.dmac_write_wait_enabled = true;
                bus.onchip[0].write32(0xFFFF_FFE4, 0xA55A_00BC).unwrap();
                bus.onchip[0].write32(0xFFFF_FFE8, 0xA55A_0000).unwrap();
                bus.write16(VDP2, 0x8000).unwrap();
                bus.write16(VDP2 + 0x20, 1).unwrap();
                bus.write16(VDP2 + 0x10, cycles[0]).unwrap();
                bus.write16(VDP2 + 0x12, cycles[1]).unwrap();
                for j in 0..LONGS {
                    bus.write32(LOW_WRAM + j * 4, 0x2400_0000 + j).unwrap();
                }
                while bus.raster.fields == 0 {
                    bus.fast_advance(64).unwrap();
                }
                bincode::serialize(&bus).unwrap()
            };
            let slots = bincode::deserialize::<Bus>(&seed)
                .unwrap()
                .vdp2
                .cpu_access_slots(VRAM + 0x100);
            assert_ne!(slots, 255, "{cycles:x?}");
            for (place, line) in LINES.into_iter().enumerate() {
                let seen = &mut seen[setting][place];
                for offset in (0..1820).step_by(130) {
                    let make = |single| {
                        let mut bus: Bus = bincode::deserialize(&seed).unwrap();
                        bus.set_fast_running(true);
                        bus.lean_units = true;
                        bus.transactions.single_dma_beat = single;
                        bus.dmac_read_tail = true;
                        bus.transactions.dmac_write_wait_enabled = true;
                        while bus.raster.line != line {
                            bus.fast_advance(1).unwrap();
                        }
                        if offset != 0 {
                            bus.fast_advance(offset).unwrap();
                        }
                        for (at, value) in [
                            (0, LOW_WRAM),
                            (4, VRAM + 0x100),
                            (8, LONGS),
                            (12, 0x5E05),
                            (0x30, 1),
                        ] {
                            bus.onchip[0].write32(DMAC + at, value).unwrap();
                        }
                        bus
                    };
                    let (candidate, reference) = (
                        bincode::serialize(&make(false)).unwrap(),
                        bincode::serialize(&make(true)).unwrap(),
                    );
                    for slices in [
                        &[1, 4, 11, 32, 128, 2, 7, 256][..],
                        &[64],
                        &[256],
                        &[37, 128],
                    ] {
                        let restore = |bytes: &[u8], single| {
                            let mut bus: Bus = bincode::deserialize(bytes).unwrap();
                            bus.lean_units = true;
                            bus.transactions.single_dma_beat = single;
                            bus.dmac_read_tail = true;
                            bus.transactions.dmac_write_wait_enabled = true;
                            bus
                        };
                        let (mut candidate, mut reference) =
                            (restore(&candidate, false), restore(&reference, true));
                        let at = format!("{cycles:x?} line {line} offset {offset} {slices:?}");
                        let count = |bus: &Bus| bus.onchip[0].read32(DMAC + 8).unwrap();
                        let (mut step, field) = (0, reference.raster.fields);
                        // Until the single beats have drained the last
                        // halfword, which can wait for its access timing.
                        let end = 0x100 + 4 * LONGS as usize;
                        let tail = (0x2400_0000 + LONGS - 1).to_be_bytes();
                        while reference.vdp2.vram[end - 4..end] != tail
                            || reference.transactions.active.is_some()
                        {
                            assert!(step < 200_000, "{at}");
                            let clocks = slices[step % slices.len()];
                            step += 1;
                            for bus in [&mut candidate, &mut reference] {
                                bus.fast_advance(clocks).unwrap();
                            }
                            assert_eq!(candidate.main_clocks, reference.main_clocks);
                            assert_eq!(candidate.raster.counters(), reference.raster.counters());
                            if count(&reference) != 0 {
                                seen.displayed +=
                                    u32::from(!reference.raster.vram_unwaited(slots, 1));
                                seen.wrapped += u32::from(
                                    reference.raster.fields != field && reference.raster.line == 0,
                                );
                            }
                            if let Some(Active {
                                owner: Owner::DmacUnit(_),
                                completes,
                                ..
                            }) = candidate.transactions.active
                            {
                                seen.holds += 1;
                                // The rest of the unit lies in the blanking
                                // interval: none of the beats it stands for
                                // would wait. The devices are level with
                                // the bus between slices.
                                let left = completes.wrapping_sub(candidate.main_clocks) as u32;
                                assert!(left != 0, "{at} step {step}");
                                assert!(
                                    candidate.raster.vram_unwaited(slots, left),
                                    "{at} step {step}"
                                );
                                let raster = &candidate.raster;
                                if raster.line < raster.display_lines() {
                                    seen.horizontal += 1;
                                } else {
                                    seen.across +=
                                        u32::from(raster.phase() + left > raster.line_clocks());
                                    seen.last += u32::from(raster.line == LINES[3]);
                                }
                                // The unit is complete but for its time. The
                                // single beats are inside it: TCR counts its
                                // four longwords.
                                assert!(count(&candidate) <= count(&reference), "{at} step {step}");
                                assert!(
                                    count(&candidate) + 4 >= count(&reference),
                                    "{at} step {step}"
                                );
                                assert!(
                                    *candidate.transactions.journals[2].borrow()
                                        == Journal::default(),
                                    "{at} step {step}"
                                );
                                assert!(
                                    candidate.vdp2.vram[..0x400]
                                        .iter()
                                        .zip(&reference.vdp2.vram[..0x400])
                                        .all(|(ours, theirs)| ours == theirs || *theirs == 0),
                                    "{at} step {step}"
                                );
                                continue;
                            }
                            assert!(
                                candidate.transactions.active == reference.transactions.active,
                                "{at} step {step}"
                            );
                            assert!(
                                *candidate.transactions.journals[2].borrow()
                                    == *reference.transactions.journals[2].borrow(),
                                "{at} step {step}"
                            );
                            for register in [0, 4, 8, 12, 0x30] {
                                assert_eq!(
                                    candidate.onchip[0].read32(DMAC + register),
                                    reference.onchip[0].read32(DMAC + register),
                                    "{at} step {step}"
                                );
                            }
                            assert!(
                                candidate.vdp2.vram[..0x400] == reference.vdp2.vram[..0x400],
                                "{at} step {step}"
                            );
                        }
                        assert_eq!(count(&candidate), 0, "{at}");
                        assert_eq!(candidate.vdp2.vram[end - 4..end], tail, "{at}");
                    }
                }
            }
        }
        // Every case occurred, for each setting: from the displayed lines,
        // single beats on a displayed line and units held in horizontal
        // blanking; from vertical blanking, units held across a line's end;
        // from the field's last line, units held there and a block that
        // went on in the next field's first line.
        for seen in seen {
            for place in [0, 1] {
                assert!(seen[place].displayed > 0, "{seen:?}");
                assert!(seen[place].horizontal > 0, "{seen:?}");
            }
            assert!(seen[2].holds > 0 && seen[2].across > 0, "{seen:?}");
            assert!(seen[3].last > 0 && seen[3].wrapped > 0, "{seen:?}");
            assert!(seen[3].displayed > 0, "{seen:?}");
        }
    }

    /// Word units into VDP2 VRAM taken whole equal the single beats at
    /// every step: from High Work RAM as the BIOS sets it up, with its
    /// refresh timer running, and from Low Work RAM; from one word or from
    /// consecutive ones, to rising and to falling addresses, and across
    /// the two halves of VRAM with their own access timings; from start
    /// positions across a displayed line, the last displayed lines,
    /// vertical blanking and the field's last line, in slices of several
    /// sizes. On a displayed line a write waits for its access timing, and
    /// units are taken whole there all the same.
    #[test]
    fn relaxed_whole_word_units_equal_the_single_beats() {
        use crate::devices::VDP2;
        const WORDS: u32 = 120;
        const LINES: [u16; 4] = [100, 221, 261, 262];
        // The second half of VRAM begins here.
        const HALF: u32 = 0x4_0000;
        // For each start line: the units taken whole, in each half of VRAM
        // and while a write to the first word's half waited; the steps at
        // which the single beats stood on a displayed line with the block
        // unfinished, those that found a refresh requested, and the runs
        // whose block was unfinished at the field's end.
        #[derive(Default, Debug, Clone, Copy)]
        struct Seen {
            whole: [u64; 2],
            waited: u64,
            displayed: u32,
            refreshes: u32,
            wrapped: u32,
        }
        // The first setting leaves the first half no access timing in the
        // display, so a write there waits for blanking; the second grants
        // some. The other half has the other setting's.
        for (setting, cycles) in [[0x0000, 0x0000], [0x0E0E, 0x00EE]].into_iter().enumerate() {
            let other = [[0x0E0E, 0x00EE], [0x0000, 0x0000]][setting];
            // (source, CHCR, first destination, lowest destination)
            for (source, mode, first, lowest) in [
                // One word to rising addresses: a fill.
                (HIGH_BLOCK, 0x4601, 0x100, 0x100),
                (HIGH_BLOCK, 0x5601, 0x100, 0x100),
                (LOW_WRAM, 0x5601, 0x100, 0x100),
                (HIGH_BLOCK, 0x5601, HALF - WORDS, HALF - WORDS),
                // To falling addresses.
                (HIGH_BLOCK, 0x9601, 0x100 + 2 * (WORDS - 1), 0x100),
            ] {
                let seed = {
                    let mut bus = Bus::default();
                    bus.set_fast_running(true);
                    bus.lean_units = true;
                    bus.dmac_read_tail = true;
                    bus.transactions.dmac_write_wait_enabled = true;
                    bus.skip_blocked_local_dma_write = true;
                    bus.onchip[0].write32(0xFFFF_FFE4, 0xA55A_00BC).unwrap();
                    bus.onchip[0].write32(0xFFFF_FFE8, 0xA55A_0000).unwrap();
                    if source == HIGH_BLOCK {
                        // CS3 as the BIOS leaves it: longword synchronous
                        // DRAM with its refresh timer.
                        bus.onchip[0].write32(0xFFFF_FFE0, 0xA55A_03F1).unwrap();
                        bus.onchip[0].write32(0xFFFF_FFEC, 0xA55A_0048).unwrap();
                        bus.onchip[0].write32(0xFFFF_FFF8, 0xA55A_0036).unwrap();
                        bus.onchip[0].write32(0xFFFF_FFF4, 0xA55A_0000).unwrap();
                        bus.onchip[0].write32(0xFFFF_FFF0, 0xA55A_0008).unwrap();
                    }
                    bus.write16(VDP2, 0x8000).unwrap();
                    bus.write16(VDP2 + 0x20, 1).unwrap();
                    bus.write16(VDP2 + 0x10, cycles[0]).unwrap();
                    bus.write16(VDP2 + 0x12, cycles[1]).unwrap();
                    bus.write16(VDP2 + 0x18, other[0]).unwrap();
                    bus.write16(VDP2 + 0x1A, other[1]).unwrap();
                    for j in 0..WORDS {
                        bus.write16(source + j * 2, 0x2401 + j as u16).unwrap();
                    }
                    while bus.raster.fields == 0 {
                        bus.fast_advance(64).unwrap();
                    }
                    bincode::serialize(&bus).unwrap()
                };
                let slots = {
                    let bus = bincode::deserialize::<Bus>(&seed).unwrap();
                    let slots = [VRAM, VRAM + HALF].map(|at| bus.vdp2.cpu_access_slots(at));
                    assert!(slots[0] != 255 && slots[1] != 255 && slots[0] != slots[1]);
                    slots[0]
                };
                let range = lowest as usize..(lowest + 2 * WORDS) as usize;
                let mut seen = [Seen::default(); 4];
                for (place, line) in LINES.into_iter().enumerate() {
                    let seen = &mut seen[place];
                    for offset in (0..1820).step_by(364) {
                        let make = |single| {
                            let mut bus: Bus = bincode::deserialize(&seed).unwrap();
                            bus.set_fast_running(true);
                            bus.lean_units = true;
                            bus.transactions.single_dma_beat = single;
                            bus.dmac_read_tail = true;
                            bus.transactions.dmac_write_wait_enabled = true;
                            bus.skip_blocked_local_dma_write = true;
                            while bus.raster.line != line {
                                bus.fast_advance(1).unwrap();
                            }
                            if offset != 0 {
                                bus.fast_advance(offset).unwrap();
                            }
                            for (at, value) in [
                                (0, source),
                                (4, VRAM + first),
                                (8, WORDS),
                                (12, mode),
                                (0x30, 1),
                            ] {
                                bus.onchip[0].write32(DMAC + at, value).unwrap();
                            }
                            bus
                        };
                        let (candidate, reference) = (
                            bincode::serialize(&make(false)).unwrap(),
                            bincode::serialize(&make(true)).unwrap(),
                        );
                        for slices in [
                            &[1, 4, 11, 32, 128, 2, 7, 256][..],
                            &[64],
                            &[256],
                            &[37, 128],
                        ] {
                            let restore = |bytes: &[u8], single| {
                                let mut bus: Bus = bincode::deserialize(bytes).unwrap();
                                bus.lean_units = true;
                                bus.transactions.single_dma_beat = single;
                                bus.dmac_read_tail = true;
                                bus.transactions.dmac_write_wait_enabled = true;
                                bus.skip_blocked_local_dma_write = true;
                                bus
                            };
                            let (mut candidate, mut reference) =
                                (restore(&candidate, false), restore(&reference, true));
                            let at = format!(
                                "{cycles:x?} {source:x} {mode:x} {first:x} line {line} offset {offset} {slices:?}"
                            );
                            let count = |bus: &Bus| bus.onchip[0].read32(DMAC + 8).unwrap();
                            let (mut step, field) = (0, reference.raster.fields);
                            while count(&reference) != 0 || reference.transactions.active.is_some()
                            {
                                assert!(step < 200_000, "{at}");
                                let clocks = slices[step % slices.len()];
                                step += 1;
                                let waits = !reference.raster.vram_unwaited(slots, 1);
                                let before = candidate.transactions.dmac_word_units;
                                let half =
                                    candidate.onchip[0].read32(DMAC + 4).unwrap() >= VRAM + HALF;
                                for bus in [&mut candidate, &mut reference] {
                                    bus.fast_advance(clocks).unwrap();
                                }
                                let taken = candidate.transactions.dmac_word_units - before;
                                seen.whole[usize::from(half)] += taken;
                                if waits && !half && !reference.raster.vram_unwaited(slots, 1) {
                                    seen.waited += taken;
                                }
                                if count(&reference) != 0 {
                                    seen.displayed += u32::from(waits);
                                    seen.refreshes +=
                                        u32::from(reference.onchip[0].refresh_pending());
                                    seen.wrapped += u32::from(
                                        reference.raster.fields != field
                                            && reference.raster.line == 0,
                                    );
                                }
                                let at = format!("{at} step {step}");
                                assert_eq!(candidate.main_clocks, reference.main_clocks, "{at}");
                                assert_eq!(
                                    candidate.raster.counters(),
                                    reference.raster.counters(),
                                    "{at}"
                                );
                                assert_eq!(count(&candidate), count(&reference), "{at}");
                                assert!(
                                    candidate.transactions.active == reference.transactions.active,
                                    "{at}"
                                );
                                assert!(
                                    candidate.vdp2.vram[range.clone()]
                                        == reference.vdp2.vram[range.clone()],
                                    "{at}"
                                );
                                assert_eq!(candidate.fast_writes, reference.fast_writes, "{at}");
                                assert_same_block(&candidate, &reference);
                            }
                            assert_eq!(reference.transactions.dmac_word_units, 0, "{at}");
                            assert!(
                                candidate.vdp2.vram[range.clone()]
                                    .iter()
                                    .all(|&byte| byte != 0),
                                "{at}"
                            );
                        }
                    }
                }
                // Every case occurred: units taken whole from every start
                // line, on the displayed lines also while a write waited
                // for a timing the display grants, in the second half of
                // VRAM if the block reaches it, between refreshes of High
                // Work RAM, and a block that went on in the next field's
                // first line.
                let at = format!("{cycles:x?} {source:x} {mode:x} {first:x} {seen:?}");
                for place in [0, 1] {
                    assert!(seen[place].displayed > 0, "{at}");
                    assert!(seen[place].waited > 0 || slots == 0, "{at}");
                }
                for seen in seen {
                    assert!(seen.whole[0] > 0, "{at}");
                    assert_eq!(seen.whole[1] > 0, lowest + 2 * WORDS > HALF, "{at}");
                    assert_eq!(seen.refreshes > 0, source == HIGH_BLOCK, "{at}");
                }
                assert!(seen[3].wrapped > 0, "{at}");
            }
        }
    }

    /// Beside other activity the units taken whole equal the single beats
    /// too, the arbiter, both on-chip units, the SCU, the raster and all of
    /// VRAM compared after every slice and the video chips whole after the
    /// block: with the picture showing the words as they arrive, composed
    /// dot by dot and line by line; with a renderer following through the
    /// transport, to rising, falling and fixed addresses; with a user break
    /// on the block's read, alone and watching the external bus; beside an
    /// SCU DMA; beside a scheduled read of the other SH-2 and a scheduled
    /// store of the DMAC's own; with the bus locked; and after accesses of
    /// the DMAC's CPU in relaxed playback.
    #[test]
    fn relaxed_whole_word_units_beside_other_activity_equal_the_single_beats() {
        use super::super::video_queue::Renderer;
        use crate::devices::VDP2;
        const BSC: u32 = 0xFFFF_FFE0;
        const UBC: u32 = 0xFFFF_FF40;
        const WORDS: u32 = 96;
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Beside {
            /// The video chips are compared whole after every slice.
            Picture,
            /// The same with relaxed playback's line renderer.
            Lines,
            /// A renderer follows through the transport; the block's CHCR.
            Renderer(u32),
            /// A user break on the block's read, with this BRCR.
            Break(u16),
            /// An SCU DMA into VRAM starts.
            Scu,
            /// A scheduled read of the slave, repeated until it completes.
            SlaveRead,
            /// A scheduled store of the master to VRAM, likewise.
            OwnStore,
            /// The bus is locked for a while.
            Lock,
            /// The master reads and writes in relaxed playback, and the
            /// DMAC stops and goes on.
            OwnAccess,
        }
        /// What two boards that arbitrate alike have in common, without
        /// the counters of the tests; `video` adds the video chips whole.
        fn state(bus: &mut Bus, video: bool) -> Vec<(&'static str, Vec<u8>)> {
            let t = &mut bus.transactions;
            let aside = (
                std::mem::take(&mut t.single_dma_beat),
                std::mem::take(&mut t.fast_dma_clocks),
                std::mem::take(&mut t.scu_waits_for_dmac),
                std::mem::take(&mut t.scu_beside_dmac),
                std::mem::take(&mut t.scu_vram_words),
                std::mem::take(&mut t.scu_vram_waited),
                std::mem::take(&mut t.dmac_prefixes),
                std::mem::take(&mut t.dmac_units),
                std::mem::take(&mut t.dmac_word_units),
                std::mem::take(&mut t.dmac_write_wait_counts),
                std::mem::take(&mut t.local_journal_counts),
            );
            let arbiter = bincode::serialize(&*t).unwrap();
            (
                t.single_dma_beat,
                t.fast_dma_clocks,
                t.scu_waits_for_dmac,
                t.scu_beside_dmac,
                t.scu_vram_words,
                t.scu_vram_waited,
                t.dmac_prefixes,
                t.dmac_units,
                t.dmac_word_units,
                t.dmac_write_wait_counts,
                t.local_journal_counts,
            ) = aside;
            let clocks = format!(
                "{:?}",
                (
                    bus.main_clocks,
                    bus.fast_devices_at,
                    bus.fast_writes.get(),
                    bus.external_owner.get().map(|p| p as u8),
                    bus.cpu_bus_clocks.each_ref().map(Cell::get),
                    bus.sound_rendezvous.next_id,
                    bus.sound_rendezvous.active_id,
                    bus.pending_main_clocks,
                    bus.display_deadline,
                )
            );
            // The memo of a chip's next event is taken when it is asked.
            let chips = bus.onchip.each_ref().map(|chip| {
                let chip = chip.clone();
                chip.clocks_to_event();
                bincode::serialize(&chip).unwrap()
            });
            let [master, slave] = chips;
            let mut parts = vec![
                ("arbiter", arbiter),
                ("master", master),
                ("slave", slave),
                ("SCU", bincode::serialize(&bus.scu).unwrap()),
                ("raster", bincode::serialize(&bus.raster).unwrap()),
                ("clocks", clocks.into_bytes()),
            ];
            if video {
                parts.push(("VDP2", bincode::serialize(&bus.vdp2).unwrap()));
                parts.push(("VDP1", bincode::serialize(&bus.vdp1).unwrap()));
            }
            parts
        }
        // The dots that are not black.
        fn lit(picture: &[u8]) -> usize {
            picture.chunks(4).filter(|dot| dot[..3] != [0; 3]).count()
        }
        for beside in [
            Beside::Picture,
            Beside::Lines,
            Beside::Renderer(0x5601),
            Beside::Renderer(0x9601),
            Beside::Renderer(0x1601),
            Beside::Break(0x1000),
            Beside::Break(0x3000),
            Beside::Scu,
            Beside::SlaveRead,
            Beside::OwnStore,
            Beside::Lock,
            Beside::OwnAccess,
        ] {
            let mode = match beside {
                Beside::Renderer(mode) => mode,
                _ => 0x5601,
            };
            let second = matches!(beside, Beside::SlaveRead | Beside::OwnStore);
            let shown = matches!(
                beside,
                Beside::Picture | Beside::Lines | Beside::Renderer(_)
            );
            // The units taken whole, the slices that found the other
            // activity standing beside the unfinished block, and the lit
            // dots of the pictures.
            let (mut whole, mut beside_block, mut dots) = (0, 0, 0);
            for line in [100, 262] {
                for offset in [0, 1291] {
                    // The words go to the bitmap's row under the beam, or
                    // from its end back.
                    let first = if shown {
                        let (row, dot) = (u32::from(line) % 224, (offset / 4 + 30) % 448);
                        let first = row * 1024 + 2 * dot;
                        first
                            + if mode & 0xC000 == 0x8000 {
                                2 * (WORDS - 1)
                            } else {
                                0
                            }
                    } else {
                        0x100
                    };
                    let make = |single| {
                        let mut bus = Bus::default();
                        match beside {
                            Beside::Lines => bus.set_fast_video(true),
                            Beside::Renderer(_) => assert!(bus.enable_video_transport(true)),
                            _ => {}
                        }
                        bus.set_fast_running(true);
                        bus.set_slave_enabled(second);
                        bus.lean_units = true;
                        bus.transactions.single_dma_beat = single;
                        bus.dmac_read_tail = true;
                        bus.transactions.dmac_write_wait_enabled = true;
                        bus.skip_blocked_local_dma_write = true;
                        for chip in &mut bus.onchip[..1 + usize::from(second)] {
                            // CS3 as the BIOS leaves it.
                            chip.write32(BSC + 4, 0xA55A_00BC).unwrap();
                            chip.write32(BSC + 8, 0xA55A_0000).unwrap();
                            chip.write32(BSC, 0xA55A_03F1).unwrap();
                            chip.write32(BSC + 12, 0xA55A_0048).unwrap();
                            chip.write32(BSC + 24, 0xA55A_0036).unwrap();
                            chip.write32(BSC + 20, 0xA55A_0000).unwrap();
                            chip.write32(BSC + 16, 0xA55A_0008).unwrap();
                        }
                        // NBG0 is an opaque bitmap of 32,768 colours from
                        // the start of VRAM, read in two timings of a line;
                        // the others are the CPU's.
                        bus.write16(VDP2, 0x8000).unwrap();
                        bus.write16(VDP2 + 0x20, 0x0101).unwrap();
                        bus.write16(VDP2 + 0x28, 0x0032).unwrap();
                        bus.write16(VDP2 + 0xF8, 7).unwrap();
                        bus.write16(VDP2 + 0x78, 1).unwrap();
                        bus.write16(VDP2 + 0x7C, 1).unwrap();
                        for bank in 0..4 {
                            let cycles = if shown { 0x4444 } else { 0x0E0E };
                            bus.write16(VDP2 + 0x10 + 4 * bank, cycles).unwrap();
                            bus.write16(VDP2 + 0x12 + 4 * bank, 0xEEEE).unwrap();
                        }
                        for j in 0..WORDS {
                            bus.write16(HIGH_BLOCK + j * 2, 0x2401 + j as u16).unwrap();
                        }
                        while bus.raster.fields == 0 {
                            bus.fast_advance(64).unwrap();
                        }
                        while bus.raster.line != line {
                            bus.fast_advance(1).unwrap();
                        }
                        if offset != 0 {
                            bus.fast_advance(offset).unwrap();
                        }
                        if let Beside::Break(control) = beside {
                            bus.onchip[0].write32(UBC, HIGH_BLOCK + 40).unwrap();
                            bus.onchip[0].write32(UBC + 4, 0).unwrap();
                            bus.onchip[0].write16(UBC + 8, 0xA4).unwrap();
                            bus.onchip[0].write16(UBC + 0x38, control).unwrap();
                        }
                        for (at, value) in [
                            (0, HIGH_BLOCK),
                            (4, VRAM + first),
                            (8, WORDS),
                            (12, mode),
                            (0x30, 1),
                        ] {
                            bus.onchip[0].write32(DMAC + at, value).unwrap();
                        }
                        bus
                    };
                    for slices in [&[1, 4, 11, 32, 128, 2, 7, 256][..], &[16], &[64]] {
                        let at = format!("{beside:x?} line {line} offset {offset} {slices:?}");
                        let (mut candidate, mut reference) = (make(false), make(true));
                        let mut renderers = [Renderer::default(), Renderer::default()];
                        let follow = |bus: &mut Bus, renderer: &mut Renderer| {
                            for chunk in bus.take_video_chunks() {
                                renderer.replay_bytes(&chunk).unwrap();
                            }
                        };
                        let count = |bus: &Bus| bus.onchip[0].read32(DMAC + 8).unwrap();
                        let mut pending = [false; 2];
                        // Some slices after the block, for what it leaves.
                        let (mut step, mut after) = (0u32, 40);
                        while after != 0 {
                            assert!(step < 40_000, "{at}");
                            after -= u32::from(count(&reference) == 0);
                            let clocks = slices[step as usize % slices.len()];
                            step += 1;
                            let before = candidate.transactions.dmac_word_units;
                            for (k, bus) in [&mut candidate, &mut reference].into_iter().enumerate()
                            {
                                let scheduled = match beside {
                                    Beside::SlaveRead if pending[k] || step % 7 == 0 => {
                                        Some(Processor::Slave)
                                    }
                                    Beside::OwnStore if pending[k] || step % 7 == 0 => {
                                        Some(Processor::Master)
                                    }
                                    _ => None,
                                };
                                if let Some(processor) = scheduled {
                                    let result = {
                                        let mut memory = bus.replay_cpu(processor);
                                        if processor == Processor::Slave {
                                            memory.read8(HIGH_WRAM + 0x800).map(|_| ())
                                        } else {
                                            memory.write16(VRAM + 0x2_0000, 0x1234)
                                        }
                                    };
                                    pending[k] = result == Err(BusError::Pending);
                                    if !pending[k] {
                                        bus.finish_cpu_transaction(processor);
                                    }
                                }
                                match (beside, step % 61) {
                                    (Beside::Scu, 30) => {
                                        for (register, value) in [
                                            (0, HIGH_WRAM + 0x1000),
                                            (4, VRAM + 0x3_0000),
                                            (8, 16),
                                            (12, 0x101),
                                            (20, 7),
                                            (16, 0x101),
                                        ] {
                                            bus.write32(crate::scu::SCU + register, value).unwrap();
                                        }
                                    }
                                    (Beside::Lock, 14) => {
                                        bus.transactions.lock = Some(Processor::Master);
                                    }
                                    (Beside::Lock, 33) => bus.transactions.lock = None,
                                    (Beside::OwnAccess, 20) => {
                                        bus.onchip[0].write32(DMAC + 0x30, 0).unwrap();
                                    }
                                    (Beside::OwnAccess, 31) => {
                                        let mut cpu = bus.for_cpu(Processor::Master);
                                        cpu.write16(VRAM + 0x3_0000, 0xBEEF).unwrap();
                                        cpu.read16(LOW_WRAM + 0x100).unwrap();
                                        bus.onchip[0].write32(DMAC + 0x30, 1).unwrap();
                                    }
                                    _ => {}
                                }
                                if beside == Beside::OwnAccess && step == 1 {
                                    let mut cpu = bus.for_cpu(Processor::Master);
                                    cpu.write16(VRAM + 0x3_0000, 0xBEEF).unwrap();
                                    cpu.read16(LOW_WRAM + 0x100).unwrap();
                                }
                            }
                            if count(&candidate) != 0 {
                                let t = &candidate.transactions;
                                beside_block += u32::from(match beside {
                                    Beside::Break(_) => candidate.onchip[0].monitors_external_bus(),
                                    Beside::Scu => candidate.scu.dma_pending(),
                                    Beside::SlaveRead => pending[0],
                                    Beside::OwnStore => {
                                        t.writes[0].is_some() || t.internal[0].is_some()
                                    }
                                    Beside::Lock => t.lock.is_some(),
                                    Beside::OwnAccess => candidate.cpu_bus_clocks[0].get() != 0,
                                    _ => false,
                                });
                            }
                            for (bus, renderer) in [&mut candidate, &mut reference]
                                .into_iter()
                                .zip(&mut renderers)
                            {
                                bus.fast_advance(clocks).unwrap();
                                follow(bus, renderer);
                            }
                            whole += candidate.transactions.dmac_word_units - before;
                            let at = format!("{at} step {step}");
                            let video = matches!(beside, Beside::Picture | Beside::Lines);
                            for ((name, a), (_, b)) in state(&mut candidate, video)
                                .iter()
                                .zip(&state(&mut reference, video))
                            {
                                assert!(a == b, "{at}: {name}");
                            }
                            assert!(candidate.vdp2.vram == reference.vdp2.vram, "{at}");
                            if let Beside::Renderer(_) = beside {
                                assert!(renderers[0].vram() == renderers[1].vram(), "{at}");
                                assert!(renderers[0].vram() == &candidate.vdp2.vram[..], "{at}");
                            }
                        }
                        assert_eq!(reference.transactions.dmac_word_units, 0, "{at}");
                        assert_eq!(count(&candidate), 0, "{at}");
                        // The picture two fields on, and the video chips.
                        let field = reference.raster.fields;
                        while reference.raster.fields < field + 2 {
                            for (bus, renderer) in [&mut candidate, &mut reference]
                                .into_iter()
                                .zip(&mut renderers)
                            {
                                bus.fast_advance(1024).unwrap();
                                follow(bus, renderer);
                            }
                        }
                        let [a, b] = if let Beside::Renderer(_) = beside {
                            [&renderers[0], &renderers[1]].map(Renderer::framebuffer)
                        } else {
                            [&candidate, &reference].map(|bus| {
                                bus.queued_framebuffer()
                                    .unwrap_or_else(|| bus.vdp2.scanout(&bus.vdp1))
                            })
                        };
                        assert!(a == b, "{at}: picture");
                        dots += a.map_or(0, |picture| lit(&picture));
                        for ((name, a), (_, b)) in state(&mut candidate, true)
                            .iter()
                            .zip(&state(&mut reference, true))
                        {
                            assert!(a == b, "{at}: {name} two fields on");
                        }
                    }
                }
            }
            // Units were taken whole in every case, each activity stood
            // beside the block, and a followed picture showed the words.
            let at = format!("{beside:x?}: {whole} whole, {beside_block} beside, {dots} dots");
            assert_eq!(whole > 0, beside != Beside::Break(0x3000), "{at}");
            assert_eq!(
                beside_block > 0,
                !shown && beside != Beside::Break(0x1000),
                "{at}"
            );
            assert!(dots > 0 || !matches!(beside, Beside::Renderer(_)), "{at}");
        }
    }

    /// Clearing DME or stopping the DMAC leaves a held unit complete: no
    /// further unit begins, and a cancelled transaction frees the bus.
    #[test]
    fn a_whole_unit_hold_ends_with_its_dmac() {
        for cancel in [false, true] {
            let mut bus = vram_block(false, true, None, 512);
            let held = |bus: &Bus| {
                matches!(
                    bus.transactions.active,
                    Some(Active {
                        owner: Owner::DmacUnit(_),
                        ..
                    })
                )
            };
            while !held(&bus) {
                bus.fast_advance(7).unwrap();
            }
            let left = bus.onchip[0].read32(DMAC + 8).unwrap();
            assert!(left > 0 && left < 512 && left.is_multiple_of(4));
            if cancel {
                bus.cancel_dmac_transaction(Processor::Master);
                assert!(bus.transactions.active.is_none());
            }
            bus.onchip[0].write32(DMAC + 0x30, 0).unwrap();
            for _ in 0..64 {
                bus.fast_advance(64).unwrap();
            }
            assert!(bus.transactions.active.is_none());
            assert!(bus.fast_bus_quiet());
            assert_eq!(bus.onchip[0].read32(DMAC + 8), Ok(left));
            let done = 512 - left;
            let at = 0x100 + 4 * done as usize;
            assert_eq!(
                &bus.vdp2.vram[at - 4..at],
                &block_long(done - 1).to_be_bytes()
            );
            assert_eq!(&bus.vdp2.vram[at..at + 4], &[0; 4]);
        }
    }

    /// With a refresh request inside every unit, a held unit would let two
    /// requests become one. Lean playback then holds none and equals the
    /// single beats.
    #[test]
    fn lean_whole_units_leave_a_fast_refresh_timer_to_the_single_beats() {
        // Requests every 36 clocks, a unit taking 49.
        let refresh = Some((4, 9));
        let (mut candidate, mut reference) = (
            vram_block(false, true, refresh, 512),
            vram_block(true, false, refresh, 512),
        );
        assert_eq!(candidate.onchip[0].refresh_period(), Some(36));
        for step in 0..4000 {
            let clocks = [1, 4, 11, 32, 128, 2, 7, 256][step % 8];
            for bus in [&mut candidate, &mut reference] {
                bus.fast_advance(clocks).unwrap();
                bus.take_video_chunks();
            }
            assert_same_block(&candidate, &reference);
        }
        assert_eq!(candidate.onchip[0].read32(DMAC + 12).unwrap() & 2, 2);
        // The timer of the other tests leaves three units between requests.
        assert_eq!(
            vram_block(false, true, Some((4, 40)), 4).onchip[0].refresh_period(),
            Some(160)
        );
    }

    /// Against the exact scheduler, lean playback with its held units is
    /// never behind and at most one unit ahead at every step and ends a
    /// block at the same clock, over refresh periods from just above a
    /// unit to 1,012 clocks. The relaxed single beats, which the other
    /// tests compare with, end the same 320 units up to 48 clocks earlier
    /// than the exact scheduler: that drift is theirs.
    #[test]
    fn lean_whole_units_end_a_block_at_the_exact_scheduler_s_clock() {
        let count = |bus: &Bus| bus.onchip[0].read32(DMAC + 8).unwrap();
        let ended = |bus: &Bus| bus.onchip[0].read32(DMAC + 12).unwrap() & 2 != 0;
        let (mut same, mut earliest, mut leads) = (0, 0, 0);
        for pattern in [[1, 4, 11, 32, 128, 2, 7, 256], [3, 5, 64, 7, 100, 9, 31, 2]] {
            for (source, refresh) in (13..=255)
                .step_by(3)
                .map(|compare| (LOW_WRAM, Some((4, compare))))
                .chain([(LOW_WRAM, None)])
                .chain(
                    (13..=255)
                        .step_by(11)
                        .map(|compare| (HIGH_BLOCK, Some((0x3F1, compare)))),
                )
            {
                let mut exact = vram_block_from(source, false, false, refresh, 1280);
                exact.set_fast_running(false);
                let mut lean = vram_block_from(source, false, true, refresh, 1280);
                let mut single = vram_block_from(source, true, false, refresh, 1280);
                let (mut early, mut end) = (None, None);
                for step in 0.. {
                    // Single clocks near the end, to see the clock it ends at.
                    let clocks = if count(&exact) <= 8 {
                        1
                    } else {
                        pattern[step % 8]
                    };
                    exact.advance_clocks(clocks).unwrap();
                    lean.fast_advance(clocks).unwrap();
                    single.fast_advance(clocks).unwrap();
                    for bus in [&mut exact, &mut lean, &mut single] {
                        bus.take_video_chunks();
                    }
                    assert_eq!(lean.main_clocks, exact.main_clocks);
                    assert!(
                        count(&lean) <= count(&exact) && count(&lean) + 4 >= count(&exact),
                        "{refresh:?} {step}"
                    );
                    if end.is_none() && ended(&lean) {
                        end = Some(lean.main_clocks);
                    }
                    if early.is_none() && ended(&single) {
                        early = Some(single.main_clocks);
                    }
                    if ended(&exact) {
                        break;
                    }
                }
                assert_eq!(lean.transactions.dmac_units, 319);
                // The last unit of a block is not a whole one, and its
                // relaxed beats can end before the exact scheduler's. With
                // these set-ups that is one clock from High RAM and none
                // from Low RAM, whose WCR here has no idle cycles.
                let lead = exact.main_clocks - end.expect("lean playback ends no later");
                assert!(lead <= u64::from(source == HIGH_BLOCK), "{refresh:?}");
                leads += lead;
                let early = exact.main_clocks - early.expect("the single beats end no later");
                assert!(early <= 48, "{refresh:?} {early}");
                same += u32::from(early == 0);
                earliest = earliest.max(early);
                for _ in 0..64 {
                    exact.advance_clocks(1).unwrap();
                    lean.fast_advance(1).unwrap();
                }
                assert!(lean.vdp2.vram[..0x2000] == exact.vdp2.vram[..0x2000]);
            }
        }
        // The single beats end with the exact scheduler at about a third
        // of the periods and without a refresh timer.
        assert!(same >= 40 && earliest > 0, "{same} {earliest}");
        assert!(leads <= 1, "{leads}");
    }

    /// The same over a block of the size of a page upload, 9,200 units,
    /// in the 256-clock slices of relaxed playback and in mixed steps.
    #[test]
    fn lean_whole_units_follow_the_exact_scheduler_over_a_page_upload() {
        let count = |bus: &Bus| bus.onchip[0].read32(DMAC + 8).unwrap();
        let ended = |bus: &Bus| bus.onchip[0].read32(DMAC + 12).unwrap() & 2 != 0;
        let mut drift = 0;
        for (source, refresh) in [
            (LOW_WRAM, None),
            (LOW_WRAM, Some((4, 13))),
            (LOW_WRAM, Some((4, 55))),
            (HIGH_BLOCK, Some((0x3F1, 13))),
            (HIGH_BLOCK, Some((0x3F1, 54))),
        ] {
            for pattern in [&[256][..], &[1, 4, 11, 32, 128, 2, 7, 256]] {
                let mut exact = vram_block_from(source, false, false, refresh, 36_800);
                exact.set_fast_running(false);
                let mut lean = vram_block_from(source, false, true, refresh, 36_800);
                let mut single = vram_block_from(source, true, false, refresh, 36_800);
                let mut step = 0;
                while !ended(&exact) {
                    let clocks = if count(&exact) <= 40 {
                        1
                    } else {
                        pattern[step % pattern.len()]
                    };
                    step += 1;
                    exact.advance_clocks(clocks).unwrap();
                    lean.fast_advance(clocks).unwrap();
                    single.fast_advance(clocks).unwrap();
                    for bus in [&mut exact, &mut lean, &mut single] {
                        bus.take_video_chunks();
                    }
                    assert_eq!(lean.main_clocks, exact.main_clocks);
                    assert!(count(&lean) <= count(&exact) && count(&lean) + 4 >= count(&exact));
                    assert_eq!(ended(&lean), ended(&exact), "{refresh:?}");
                    // The single beats run ahead of the exact scheduler.
                    assert!(count(&single) <= count(&exact));
                    drift = drift.max(count(&exact) - count(&single));
                }
            }
        }
        // Over a page they get several units ahead of it.
        assert!(drift > 8, "{drift}");
    }

    /// Three guards of the whole units, each shown by its own case: the
    /// DMAC is recorded as the previous owner when a block's first beats
    /// are whole units; no unit begins while a CPU waits for the external
    /// bus; no beat is completed inside a span while an on-chip access is
    /// in flight.
    #[test]
    fn relaxed_whole_units_keep_the_previous_owner_and_a_waiting_cpu() {
        let (mut candidate, mut reference) = (
            vram_block(false, false, None, 512),
            vram_block(true, false, None, 512),
        );
        for _ in 0..300 {
            for bus in [&mut candidate, &mut reference] {
                bus.fast_advance(100).unwrap();
                bus.take_video_chunks();
            }
            assert_same_block(&candidate, &reference);
        }
        assert!(candidate.transactions.dmac_units > 50);
        // The slave reads High Work RAM, then a byte of its on-chip
        // peripherals.
        for address in [HIGH_WRAM + 0x800, 0xFFFF_FE10] {
            let make = |single| {
                let mut bus = vram_block(single, false, None, 512);
                bus.slave_enabled = true;
                bus
            };
            let (mut candidate, mut reference) = (make(false), make(true));
            let (mut reading, mut completed) = (false, 0);
            for step in 0..600 {
                if reading || step % 3 == 0 {
                    let mut results = [Ok(0); 2];
                    for (bus, result) in [&mut candidate, &mut reference]
                        .into_iter()
                        .zip(&mut results)
                    {
                        *result = bus.replay_cpu(Processor::Slave).read8(address);
                        if *result != Err(BusError::Pending) {
                            bus.finish_cpu_transaction(Processor::Slave);
                        }
                    }
                    assert_eq!(results[0], results[1], "{address:x} step {step}");
                    reading = results[0] == Err(BusError::Pending);
                    completed += u32::from(!reading);
                }
                for bus in [&mut candidate, &mut reference] {
                    bus.fast_advance(256).unwrap();
                    bus.take_video_chunks();
                }
                assert_same_block(&candidate, &reference);
            }
            assert!(completed > 20 && candidate.transactions.dmac_units > 50);
        }
    }

    /// A lean machine whose master runs a guest loop while its DMAC
    /// copies `longs` longwords from `source` with `control`, the refresh
    /// timer running: a page of 9,200 units from Low Work RAM, or a block
    /// from High Work RAM as the BIOS sets it up.
    fn uploading_machine(whole: bool, (source, control, longs): (u32, u32, u32)) -> crate::Machine {
        let high = source >= HIGH_WRAM;
        const BSC: u32 = 0xFFFF_FFE0;
        let mut m = crate::Machine::new();
        m.set_fast_mode(true);
        m.set_lean_cpu(true);
        let mut rom = vec![0; crate::bus::BIOS_SIZE];
        rom[0..4].copy_from_slice(&0x0000_0200u32.to_be_bytes());
        rom[4..8].copy_from_slice(&(HIGH_WRAM + 0x10000).to_be_bytes());
        // BRA to itself, NOP.
        rom[0x200..0x204].copy_from_slice(&[0xAF, 0xFE, 0x00, 0x09]);
        m.reset(crate::Boot::ExternalBios(&rom)).unwrap();
        // Test builds leave the whole units off unless asked.
        m.enable_dmac_pending_write_wait(whole);
        for _ in 0..3 {
            m.advance_frame().unwrap();
        }
        let bus = &mut m.bus;
        for (offset, value) in [
            (4, 0xBC),
            (8, 0),
            (0, if high { 0x3F1 } else { 4 }),
            (12, 0x48),
            (24, 55),
            (20, 0),
            (16, 8),
        ] {
            bus.onchip[0]
                .write32(BSC + offset, 0xA55A_0000 | value)
                .unwrap();
        }
        for j in 0..longs {
            bus.write32(source + j * 4, block_long(j % 0x8000)).unwrap();
        }
        for (offset, value) in [
            (0, source),
            (4, VRAM + 0x100),
            (8, longs),
            (12, control),
            (0x30, 1),
        ] {
            bus.onchip[0].write32(DMAC + offset, value).unwrap();
        }
        m
    }
    /// The page of the upload that #374 measured.
    const PAGE: (u32, u32, u32) = (LOW_WRAM, 0x5E01, 36_800);
    fn unit_held(m: &crate::Machine) -> bool {
        matches!(
            m.bus.transactions.active,
            Some(Active {
                owner: Owner::DmacUnit(_),
                ..
            })
        )
    }

    /// The machine's own run loop takes the units whole and holds them,
    /// from either RAM, ends with the same VRAM as a machine that takes
    /// none, and a state saved through the envelope while a unit holds the
    /// bus continues as the machine it was saved from. A page from High
    /// RAM ends within its first field, so no field ends inside one of its
    /// units; a longer block to one destination does.
    #[test]
    fn a_lean_machine_uploads_a_page_in_whole_units_and_restores_a_hold() {
        let ended = |m: &crate::Machine| m.bus.onchip[0].read32(DMAC + 12).unwrap() & 2 != 0;
        for (block, held) in [
            (PAGE, true),
            ((HIGH_BLOCK, 0x5E01, 36_800), false),
            ((HIGH_WRAM + 0x2_0000, 0x1E01, 200_000), true),
        ] {
            let (mut whole, mut plain) = (
                uploading_machine(true, block),
                uploading_machine(false, block),
            );
            let mut restored: Option<crate::Machine> = None;
            let mut fields = 0;
            while !(ended(&whole) && ended(&plain)) {
                for m in [&mut whole, &mut plain] {
                    m.advance_frame().unwrap();
                }
                if let Some(r) = &mut restored {
                    r.advance_frame().unwrap();
                    assert_eq!(r.bus.main_clocks, whole.bus.main_clocks);
                    assert!(r.bus.transactions.active == whole.bus.transactions.active);
                    assert_eq!(
                        r.bus.onchip[0].read32(DMAC + 8),
                        whole.bus.onchip[0].read32(DMAC + 8)
                    );
                    assert!(r.cpu == whole.cpu);
                }
                fields += 1;
                assert!(fields < 16);
                if unit_held(&whole) && restored.is_none() {
                    let bytes = whole.save_state().unwrap();
                    let mut next = whole.prepare_state(&bytes).unwrap();
                    next.enable_dmac_pending_write_wait(true);
                    assert!(unit_held(&next));
                    restored = Some(next);
                }
            }
            assert!(whole.bus.vdp2.vram == plain.bus.vdp2.vram);
            assert_eq!(restored.is_some(), held, "{block:x?}");
            if let Some(restored) = restored {
                assert!(restored.bus.vdp2.vram == whole.bus.vdp2.vram);
            }
            assert!(whole.bus.transactions.dmac_units > 9000, "{block:x?}");
            assert_eq!(plain.bus.transactions.dmac_units, 0);
        }
    }

    /// A restored hold this build could not have left is rejected: one
    /// that ended before the main clock, one longer than a unit can take,
    /// and one for the DMAC of a slave that is off.
    #[test]
    fn a_restored_whole_unit_hold_is_bounded_by_the_main_clock() {
        let mut live = uploading_machine(true, PAGE);
        while !unit_held(&live) {
            live.advance_frame().unwrap();
        }
        let saved = live.save_state().unwrap();
        let mut restored = live.prepare_state(&saved).unwrap();
        let now = restored.bus.main_clocks;
        let hold = restored.bus.transactions.active.as_ref().unwrap().completes;
        assert!((now + 1..=now + 64).contains(&hold));
        for (completes, owner, valid) in [
            (hold, Processor::Master, true),
            (now + UNIT_HOLD_LIMIT, Processor::Master, true),
            (now + UNIT_HOLD_LIMIT + 1, Processor::Master, false),
            (now - 1, Processor::Master, false),
            (now + 4_000_000_000, Processor::Master, false),
            (hold, Processor::Slave, false),
        ] {
            let active = restored.bus.transactions.active.as_mut().unwrap();
            active.completes = completes;
            active.owner = Owner::DmacUnit(owner);
            let bytes = restored.save_state().unwrap();
            assert_eq!(
                live.prepare_state(&bytes).is_ok(),
                valid,
                "{} {owner:?}",
                completes as i64 - now as i64
            );
        }
    }

    /// The exact scheduler takes over a board whose bus a unit holds: the
    /// hold ends at its clock and the block continues beat by beat.
    #[test]
    fn the_exact_scheduler_continues_after_a_whole_unit_hold() {
        let mut bus = vram_block(false, true, Some((4, 40)), 512);
        let hold = loop {
            bus.fast_advance(7).unwrap();
            if let Some(Active {
                owner: Owner::DmacUnit(_),
                completes,
                ..
            }) = bus.transactions.active
            {
                break completes;
            }
        };
        bus.take_video_chunks();
        bus.set_lean(false);
        bus.set_fast_running(false);
        let left = bus.onchip[0].read32(DMAC + 8).unwrap();
        while bus.main_clocks < hold {
            assert_eq!(bus.onchip[0].read32(DMAC + 8), Ok(left));
            bus.advance_clocks(1).unwrap();
        }
        let mut clocks = 0;
        while bus.onchip[0].read32(DMAC + 12).unwrap() & 2 == 0 {
            bus.advance_clocks(1).unwrap();
            bus.take_video_chunks();
            clocks += 1;
            assert!(clocks < 20_000);
        }
        // The count ends with the last read; its writes follow.
        for _ in 0..64 {
            bus.advance_clocks(1).unwrap();
        }
        assert_eq!(bus.transactions.dmac_units, u64::from((512 - left) / 4));
        for j in 0..512 {
            assert_eq!(bus.read32(VRAM + 0x100 + j * 4), Ok(block_long(j)));
        }
    }

    #[test]
    fn buffered_dmac_words_keep_acceptance_and_vdp2_publication_order() {
        let source = HIGH_WRAM + 0x100;
        let destination = crate::devices::VRAM + 0x200;
        for fast_clock in [false, true] {
            for burst in [false, true] {
                let make = |direct| {
                    let mut bus = Bus {
                        dmac_read_tail: direct,
                        ..Bus::default()
                    };
                    bus.transactions.dmac_write_wait_enabled = true;
                    bus.change_system_clock(fast_clock);
                    bus.onchip[0].write32(0xFFFF_FFE8, 0xA55A_0000).unwrap();
                    for i in 0..4 {
                        bus.write16(source + i * 2, 0x1234 + i as u16).unwrap();
                    }
                    for (offset, value) in [
                        (0, source),
                        (4, destination),
                        (8, 4),
                        (12, 0x5605 | if burst { 0x10 } else { 0 }),
                        (0x20, 0x44),
                        (0x30, 1),
                    ] {
                        bus.onchip[0].write32(DMAC + offset, value).unwrap();
                    }
                    bus
                };
                let mut reference = make(false);
                let mut candidate = make(true);
                for _ in 0..128 {
                    assert_eq!(
                        candidate.advance_cpu_clocks(1),
                        reference.advance_cpu_clocks(1)
                    );
                    assert!(candidate.transactions.active == reference.transactions.active);
                    assert!(candidate.transactions.internal == reference.transactions.internal);
                    assert!(candidate.same_cpu_journals(&reference));
                    for offset in [0, 4, 8, 12, 0x30] {
                        assert_eq!(
                            candidate.onchip[0].read32(DMAC + offset),
                            reference.onchip[0].read32(DMAC + offset)
                        );
                    }
                    for i in 0..4 {
                        let address = destination + i * 2;
                        assert_eq!(candidate.read16(address), reference.read16(address));
                    }
                }
                assert_eq!(candidate.dmac_terminal_words, 4);
                for i in 0..4 {
                    assert_eq!(candidate.read16(destination + i * 2), Ok(0x1234 + i as u16));
                }
            }
        }
    }

    #[test]
    fn relaxed_dmac_word_read_keeps_the_sample_and_real_write_timing() {
        for burst in [false, true] {
            for (source, destination, little, disable, expected) in [
                (HIGH_WRAM, VRAM, false, false, 3),
                (LOW_WRAM, VRAM, true, false, 3),
                (HIGH_WRAM | 0x2000_0000, VRAM | 0x2000_0000, false, false, 3),
                (HIGH_WRAM, LOW_WRAM, false, false, 0),
                (HIGH_WRAM, VRAM, false, true, 0),
            ] {
                for processor in [Processor::Master, Processor::Slave] {
                    let i = processor as usize;
                    let make = |direct| {
                        let mut bus = Bus {
                            // Keep the existing direct write acceptance on both sides.
                            dmac_word_read: direct,
                            slave_enabled: true,
                            ..Bus::default()
                        };
                        bus.set_fast_running(true);
                        bus.transactions.dmac_write_wait_enabled = true;
                        if little {
                            bus.onchip[i].write32(0xFFFF_FFE0, 0xA55A_13F0).unwrap();
                        }
                        for n in 0..3 {
                            bus.write16(source + n * 2, 0x12ab + n as u16).unwrap();
                        }
                        // Channel A matches the first logical DMAC word read only.
                        let chip = &mut bus.onchip[i];
                        chip.write32(0xffff_ff40, source).unwrap();
                        chip.write16(0xffff_ff48, 0xa6).unwrap();
                        chip.write16(0xffff_ff78, 0x1000).unwrap();
                        chip.read16(0xffff_ff78).unwrap();
                        chip.write16(crate::onchip::IPRA, 0x600).unwrap();
                        for (offset, value) in [
                            (0, source),
                            (4, destination),
                            (8, 3),
                            (12, if burst { 0x5615 } else { 0x5605 }),
                            (0x20, 0x44),
                            (0x30, 1),
                        ] {
                            bus.onchip[i].write32(DMAC + offset, value).unwrap();
                        }
                        assert!(!bus.grant_bus_transaction());
                        assert!(bus.transactions.active.as_ref().is_some_and(|a| a.owner
                            == Owner::Dmac(processor)
                            && a.transfer.width == 2));
                        if disable {
                            bus.onchip[i].write32(DMAC + 0x30, 0).unwrap();
                        }
                        bus
                    };
                    let (mut direct, mut reference) = (make(true), make(false));
                    let mut changed = false;
                    for _ in 0..128 {
                        assert_eq!(
                            direct.advance_cpu_clocks(1),
                            reference.advance_cpu_clocks(1)
                        );
                        assert!(direct.same_active_cpu_transfers(&reference));
                        assert!(direct.same_cpu_journals(&reference));
                        assert_eq!(direct.fast_writes(), reference.fast_writes());
                        assert_eq!(
                            direct.transactions.dmac_owner,
                            reference.transactions.dmac_owner
                        );
                        assert_eq!(
                            direct.transactions.dmac_yield,
                            reference.transactions.dmac_yield
                        );
                        assert_eq!(
                            direct.onchip[i].interrupt(),
                            reference.onchip[i].interrupt()
                        );
                        for n in 0..3 {
                            assert_eq!(
                                direct.read16(destination + 2 * n),
                                reference.read16(destination + 2 * n)
                            );
                        }
                        for offset in [0, 4, 8, 12, 0x30] {
                            assert_eq!(
                                direct.onchip[i].read32(DMAC + offset),
                                reference.onchip[i].read32(DMAC + offset)
                            );
                        }
                        if !changed && direct.dmac_direct_word_reads != 0 {
                            assert_eq!(direct.read16(destination), Ok(0));
                            assert_eq!(direct.onchip[i].interrupt(), Some((15, 12)));
                            for b in [&mut direct, &mut reference] {
                                b.onchip[i].acknowledge_break();
                                b.write16(source, 0xfedc).unwrap();
                            }
                            changed = true;
                        }
                    }
                    assert_eq!(direct.dmac_direct_word_reads, expected);
                    assert_eq!(reference.dmac_direct_word_reads, 0);
                    if expected != 0 {
                        assert!(changed);
                        assert_eq!(direct.onchip[i].interrupt(), Some((6, 0x44)));
                        assert_eq!(
                            direct.read16(destination),
                            Ok(if little { 0xab12 } else { 0x12ab })
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn physical_dmac_wram_tail_keeps_bus_order_and_disabled_channel_behavior() {
        for fast in [false, true] {
            for stop_at in 0..=3 {
                let make = |direct| {
                    let mut b = Bus {
                        dmac_read_tail: direct,
                        ..Bus::default()
                    };
                    b.transactions.dmac_write_wait_enabled = true;
                    b.change_system_clock(fast);
                    b.onchip[0].write32(0xFFFF_FFE4, 0xA55A_00BC).unwrap();
                    let source = HIGH_WRAM + 0x100;
                    for j in 0..8 {
                        b.write32(source + j * 4, 0x2400_0000 + j).unwrap();
                    }
                    for (offset, value) in [
                        (0, source),
                        (4, VRAM + 0x200),
                        (8, 8),
                        (12, 0x5E05),
                        (0x30, 1),
                    ] {
                        b.onchip[0].write32(DMAC + offset, value).unwrap();
                    }
                    assert!(!b.grant_bus_transaction());
                    assert!(matches!(b.transactions.active.as_ref(), Some(a)
                        if a.owner == Owner::Dmac(Processor::Master) && a.transfer.width == 2));
                    if stop_at == 1 {
                        b.onchip[0].write32(DMAC + 0x30, 0).unwrap();
                    }
                    b
                };
                let (mut candidate, mut reference) = (make(true), make(false));
                let mut reuses_at_disable = None;
                let mut stopped_at_terminal = false;
                for _ in 0..1024 {
                    assert_eq!(
                        candidate.advance_cpu_clocks(1),
                        reference.advance_cpu_clocks(1)
                    );
                    assert!(candidate.same_cpu_journals(&reference));
                    assert!(candidate.transactions.active == reference.transactions.active);
                    assert!(candidate.transactions.internal == reference.transactions.internal);
                    for offset in [0, 4, 8, 12, 0x30] {
                        assert_eq!(
                            candidate.onchip[0].read32(DMAC + offset),
                            reference.onchip[0].read32(DMAC + offset)
                        );
                    }
                    assert_eq!(
                        candidate.read32(VRAM + 0x200),
                        reference.read32(VRAM + 0x200)
                    );
                    if stop_at == 2
                        && reuses_at_disable.is_none()
                        && candidate.transactions.dmac_read_wait[0].is_some()
                    {
                        reuses_at_disable = Some(candidate.dmac_queued_reads_reused);
                        for bus in [&mut candidate, &mut reference] {
                            bus.onchip[0].write32(DMAC + 0x30, 0).unwrap();
                        }
                    }
                    if stop_at == 3 && !stopped_at_terminal {
                        let last_write_pending = |bus: &mut Bus| {
                            let journal = bus.transactions.journals[2].get_mut();
                            journal.pending_write.is_some()
                                && matches!(journal.current_operation, Some(Operation::Write(at, 4, _)) if at == VRAM + 0x20C)
                        };
                        if last_write_pending(&mut candidate) {
                            assert!(last_write_pending(&mut reference));
                            stopped_at_terminal = true;
                            for bus in [&mut candidate, &mut reference] {
                                bus.onchip[0].write32(DMAC + 0x30, 0).unwrap();
                            }
                        }
                    }
                }
                assert_eq!(reference.dmac_read_tails, 0);
                assert_eq!(reference.dmac_block_read_words, 0);
                assert_eq!(reference.dmac_block_write_words, 0);
                assert_eq!(reference.dmac_queued_reads_reused, 0);
                assert_eq!(reference.dmac_terminal_blocks, 0);
                assert_eq!(reference.dmac_terminal_reads, 0);
                assert_eq!(candidate.dmac_terminal_reads, [2, 0, 0, 1][stop_at]);
                assert_eq!(
                    candidate.dmac_terminal_blocks,
                    if stop_at == 0 { 2 } else { 0 }
                );
                assert_eq!(candidate.dmac_read_tails, [8, 0, 1, 4][stop_at]);
                assert_eq!(candidate.dmac_block_read_words, [6, 0, 0, 3][stop_at]);
                assert_eq!(candidate.dmac_block_write_words, [6, 0, 0, 3][stop_at]);
                match stop_at {
                    0 => assert!(candidate.dmac_queued_reads_reused > 0),
                    1 => assert_eq!(candidate.dmac_queued_reads_reused, 0),
                    2 => assert_eq!(Some(candidate.dmac_queued_reads_reused), reuses_at_disable),
                    _ => assert!(stopped_at_terminal),
                }
                assert_eq!(
                    candidate.read32(VRAM + 0x200),
                    Ok(if stop_at == 0 || stop_at == 3 {
                        0x2400_0000
                    } else {
                        0
                    })
                );
            }
        }
    }

    fn start_external_dma(fast: bool) -> Bus {
        let mut bus = Bus::default();
        if fast {
            bus.change_system_clock(true);
        }
        bus.set_slave_enabled(true);
        let source = HIGH_WRAM + 0x100;
        bus.write16(source, 0x1234).unwrap();
        for (offset, value) in [(0, source), (4, VRAM), (8, 1), (12, 0x605), (0x30, 1)] {
            bus.onchip[0].write32(DMAC + offset, value).unwrap();
        }
        assert!(!bus.grant_bus_transaction());
        assert!(matches!(bus.transactions.active.as_ref(),
            Some(active) if active.owner == Owner::Dmac(Processor::Master)));
        bus
    }

    #[test]
    fn an_occupied_write_buffer_defers_retained_local_dma_without_preparing_it() {
        let source = HIGH_WRAM + 0x100;
        let destination = VRAM + 0x200;
        let make = |reuse| {
            let mut bus = Bus {
                skip_blocked_local_dma_write: reuse,
                dmac_read_tail: true,
                ..Bus::default()
            };
            bus.transactions.dmac_write_wait_enabled = true;
            bus.onchip[0].write32(0xFFFF_FFE4, 0xA55A_00BC).unwrap();
            for i in 0..8 {
                bus.write32(source + i * 4, 0x12340000 + i).unwrap();
            }
            for (offset, value) in [
                (0, source),
                (4, destination),
                (8, 8),
                (12, 0x5E05),
                (0x30, 1),
            ] {
                bus.onchip[0].write32(DMAC + offset, value).unwrap();
            }
            bus
        };
        for disable_after_skip in [false, true] {
            let mut normal = make(false);
            let mut candidate = make(true);
            let mut skips_at_disable = None;
            for _ in 0..512 {
                assert_eq!(
                    candidate.advance_cpu_clocks(1),
                    normal.advance_cpu_clocks(1)
                );
                assert!(candidate.same_active_cpu_transfers(&normal));
                assert!(candidate.same_cpu_journals(&normal));
                for offset in [0, 4, 8, 12, 0x30] {
                    assert_eq!(
                        candidate.onchip[0].read32(DMAC + offset),
                        normal.onchip[0].read32(DMAC + offset)
                    );
                }
                if disable_after_skip
                    && skips_at_disable.is_none()
                    && candidate.skipped_blocked_local_dma_writes > 0
                    && candidate.transactions.dmac_write_wait[0].is_some()
                    && candidate.transactions.writes[0].is_some()
                {
                    skips_at_disable = Some(candidate.skipped_blocked_local_dma_writes);
                    candidate.onchip[0].write32(DMAC + 0x30, 0).unwrap();
                    normal.onchip[0].write32(DMAC + 0x30, 0).unwrap();
                }
            }
            assert!(candidate.skipped_blocked_local_dma_writes > 0);
            match skips_at_disable {
                Some(skips) => {
                    assert_eq!(candidate.skipped_blocked_local_dma_writes, skips);
                    assert_ne!(candidate.onchip[0].read32(DMAC + 8), Ok(0));
                }
                None => {
                    assert!(!disable_after_skip);
                    for i in 0..8 {
                        assert_eq!(candidate.read32(destination + i * 4), Ok(0x12340000 + i));
                    }
                }
            }
            for i in 0..8 {
                assert_eq!(
                    candidate.read32(destination + i * 4),
                    normal.read32(destination + i * 4)
                );
            }
        }
    }

    #[test]
    fn existing_external_grant_settles_after_real_local_cpu_allocation() {
        for fast in [false, true] {
            let peer = Processor::Slave;
            let (mut candidate, mut reference) =
                (start_external_dma(fast), start_external_dma(fast));
            reference.boundary_grant_reuse = false;
            for bus in [&mut candidate, &mut reference] {
                bus.onchip[1].capture_strobe();
                assert_eq!(
                    bus.replay_cpu(peer).read8(crate::onchip::FRT + 1),
                    Err(BusError::Pending)
                );
                assert!(bus.transactions.internal[1].is_none());
            }
            assert!(!candidate.reuse_dmac_boundary_grant());
            let settled = candidate.grant_bus_transaction();
            assert!(
                settled,
                "the completed local grant must settle this arbitration"
            );
            assert!(matches!(candidate.transactions.internal[1].as_ref(),
                Some(active) if active.owner == Owner::Cpu(peer)));
            reference.grant_bus_transaction();
            for n in 0..32 {
                assert_eq!(
                    candidate.advance_cpu_clocks_after_irq_sample(1, false, n == 0 && settled),
                    reference.advance_cpu_clocks(1)
                );
                assert!(candidate.same_cpu_journals(&reference));
                assert!(candidate.transactions.active == reference.transactions.active);
                assert!(candidate.transactions.internal == reference.transactions.internal);
                assert_eq!(candidate.irq_observed, reference.irq_observed);
                assert_eq!(candidate.main_clocks, reference.main_clocks);
                candidate.grant_bus_transaction();
                reference.grant_bus_transaction();
            }
            for bus in [&mut candidate, &mut reference] {
                assert_eq!(bus.replay_cpu(peer).read8(crate::onchip::FRT + 1), Ok(0x80));
                assert_eq!(bus.read16(VRAM), Ok(0x1234));
            }
        }
    }

    #[test]
    fn a_local_dma_preparation_does_not_settle_arbitration() {
        let mut bus = start_external_dma(false);
        bus.onchip[1].write8(0xFFFF_FE00, 0x51).unwrap();
        for (offset, value) in [
            (0, 0xFFFF_FE00),
            (4, 0xFFFF_FE01),
            (8, 1),
            (12, 0x205),
            (0x30, 1),
        ] {
            bus.onchip[1].write32(DMAC + offset, value).unwrap();
        }
        assert!(!bus.grant_bus_transaction());
        assert!(matches!(bus.transactions.internal[1].as_ref(),
            Some(active) if active.owner == Owner::Dmac(Processor::Slave)));
    }

    #[test]
    fn settled_grant_retains_video_dma_and_real_peer_peripheral_arbitration() {
        for fast in [false, true] {
            for owner in [Processor::Master, Processor::Slave] {
                let peer = if owner == Processor::Master {
                    Processor::Slave
                } else {
                    Processor::Master
                };
                let size = if fast { 3 } else { 1 };
                let video_base = if fast { VRAM } else { crate::vdp1::VRAM };
                let video = video_base + 0x210;
                let make = |enabled: bool| {
                    let mut bus = Bus::default();
                    if fast {
                        bus.change_system_clock(true);
                    }
                    bus.set_slave_enabled(true);
                    bus.boundary_grant_reuse = true;
                    if !enabled {
                        bus.dmac_settled_grant = false;
                    }
                    let source = HIGH_WRAM + 0x100;
                    for chip in &mut bus.onchip {
                        chip.write32(0xFFFF_FFE0, 0xA55A_0000).unwrap();
                        chip.write32(0xFFFF_FFE8, 0xA55A_0000).unwrap();
                    }
                    for i in 0..8 {
                        bus.write32(source + 4 * i, 0x1122_3344 + i).unwrap();
                    }
                    let chip = &mut bus.onchip[owner as usize];
                    chip.write16(crate::onchip::IPRA, 0x600).unwrap();
                    for (offset, value) in [
                        (0, source),
                        (4, video),
                        (8, 8),
                        (12, 0x5205 | size << 10),
                        (0x20, 0x44),
                        (0x30, 1),
                    ] {
                        chip.write32(DMAC + offset, value).unwrap();
                    }
                    bus.onchip[peer as usize].capture_strobe();
                    bus
                };
                let (mut candidate, mut reference) = (make(true), make(false));
                for bus in [&mut candidate, &mut reference] {
                    assert!(!bus.grant_bus_transaction());
                    assert!(
                        matches!(bus.transactions.active.as_ref(),Some(a) if a.owner==Owner::Dmac(owner))
                    );
                    assert_eq!(
                        bus.replay_cpu(peer).read8(crate::onchip::FRT + 1),
                        Err(BusError::Pending)
                    );
                }
                assert!(
                    !candidate.reuse_dmac_boundary_grant(),
                    "a newly queued peer peripheral read must get the real allocator"
                );
                for _ in 0..1024 {
                    let same_grant = candidate.grant_bus_transaction();
                    let ref_grant = reference.grant_bus_transaction();
                    assert_eq!(
                        candidate.advance_cpu_clocks_after_irq_sample(1, false, same_grant),
                        reference.advance_cpu_clocks_after_irq_sample(1, false, ref_grant),
                    );
                    assert!(candidate.same_cpu_journals(&reference));
                    assert!(candidate.transactions.active == reference.transactions.active);
                    assert!(candidate.transactions.internal == reference.transactions.internal);
                    assert_eq!(candidate.irq_observed, reference.irq_observed);
                    assert_eq!(candidate.main_clocks, reference.main_clocks);
                    assert_eq!(candidate.pending_main_clocks, reference.pending_main_clocks);
                    assert_eq!(
                        candidate.sound.domain_reference_time(),
                        reference.sound.domain_reference_time()
                    );
                    if candidate.take_cpu_transaction_completion(peer) {
                        assert!(reference.take_cpu_transaction_completion(peer));
                        for bus in [&mut candidate, &mut reference] {
                            assert_eq!(
                                bus.replay_cpu(peer).read8(crate::onchip::FRT + 1),
                                Ok(0x80)
                            );
                            bus.finish_cpu_transaction(peer);
                        }
                    }
                }
                let offset = (video - video_base) as usize;
                let contents = |bus: &Bus| {
                    let ram = if fast { &bus.vdp2.vram } else { &bus.vdp1.vram };
                    <[u8; 16]>::try_from(&ram[offset..offset + 16]).unwrap()
                };
                let a = contents(&candidate);
                let b = contents(&reference);
                assert_eq!(a, b);
                assert!(a.iter().any(|word| *word != 0));
                assert!(
                    candidate.dmac_settled_grant_uses[0] > 0,
                    "a real granted WRAM read must reuse the same-clock allocator"
                );
                assert!(
                    candidate.dmac_settled_grant_uses[1] > 0,
                    "a real granted video write must reuse the same-clock allocator"
                );
                assert_eq!(reference.dmac_settled_grant_uses, [0, 0]);
                assert_eq!(candidate.onchip[owner as usize].read32(DMAC + 8), Ok(0));
                assert_eq!(
                    candidate.onchip[owner as usize].interrupt(),
                    Some((6, 0x44))
                );
            }
        }
    }
}
