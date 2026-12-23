//! MC68000UM §5.1: a byte/word data cycle takes four sound-CPU clocks.
//! Journal completed accesses so instruction replay cannot repeat MMIO reads
//! or already-published writes. Other clock domains see data at completion.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Operation {
    InternalWait(u32),
    FinishClocks(u32),
    Read(u32, usize),
    Write(u32, usize, u32),
    ResetOutput,
    InterruptAcknowledge(u8),
}
impl Operation {
    /// Lossless journal identity: address/clocks32, write data16, width1,
    /// operation3. The live bus request retains the ordinary typed enum.
    fn key(self) -> u64 {
        match self {
            Self::InternalWait(n) => u64::from(n),
            Self::FinishClocks(n) => u64::from(n) | 1 << 49,
            Self::Read(a, width @ (1 | 2)) => u64::from(a) | u64::from(width == 2) << 48 | 2 << 49,
            Self::Write(a, width @ (1 | 2), v) => {
                debug_assert!(v <= u32::from(u16::MAX));
                u64::from(a) | u64::from(v) << 32 | u64::from(width == 2) << 48 | 3 << 49
            }
            Self::ResetOutput => 4 << 49,
            Self::InterruptAcknowledge(level) => u64::from(level) | 5 << 49,
            _ => unreachable!("68000 bus cycles are byte or word accesses"),
        }
    }
    fn complete(self, memory: &mut impl Memory) -> Result<u32, BusError> {
        match self {
            Self::InternalWait(_) | Self::FinishClocks(_) => Ok(0),
            Self::ResetOutput => Ok(0),
            Self::InterruptAcknowledge(level) => {
                memory.m68k_interrupt_acknowledge(level).map(u32::from)
            }
            Self::Read(a, 1) => memory.read8(a).map(u32::from),
            Self::Read(a, 2) => memory.read16(a).map(u32::from),
            Self::Write(a, 1, v) => memory.write8(a, v as u8).map(|_| v),
            Self::Write(a, 2, v) => memory.write16(a, v as u16).map(|_| v),
            _ => unreachable!("68000 bus cycles are byte or word accesses"),
        }
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
struct Completed {
    key: u64,
    result: Result<u32, u32>,
    #[cfg(test)]
    // Keep the old full-enum equality as an independent replay oracle.
    operation: Operation,
}

#[derive(Default, Clone)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Transactions {
    // Successful replay is the hot path. Keep large diagnostic errors out of
    // each completed access; their original values remain available by index.
    completed: Vec<Completed>,
    errors: Vec<BusError>,
    cursor: usize,
    waiting: Option<Operation>,
    start: u64,
    #[cfg(test)]
    literal_finishes: bool,
    #[cfg(test)]
    elided_finishes: u64,
    stalls: u64,
    reset: Option<ResetSequence>,
    cpu: Option<M68k>,
}
#[derive(Default, Clone)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
struct ResetSequence {
    word: usize,
    high: u16,
}
impl Transactions {
    #[cfg(test)]
    pub(super) fn domain_error_count(&self) -> usize {
        self.errors.len()
    }
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(super) fn domain_diagnostic_state(&self) -> Self {
        #[allow(unused_mut)]
        let mut state = self.clone();
        #[cfg(test)]
        {
            state.literal_finishes = false;
            state.elided_finishes = 0;
        }
        state
    }
    /// A RAM transfer cannot change SCSP configuration or signal the main CPU.
    /// A newly issued control write/reset needs at least four sound CPU clocks.
    pub fn control_write_pending(&self) -> bool {
        matches!(self.waiting, Some(Operation::Write(a, _, _)) if a & 0xFF_FFFF >= SOUND_RAM_SIZE as u32)
            || self.waiting == Some(Operation::ResetOutput)
    }
    /// No replayed instruction or reset sequence is in progress.
    pub(crate) fn at_boundary(&self) -> bool {
        self.waiting.is_none() && self.reset.is_none() && self.cpu.is_none()
    }
    pub(super) fn request_valid(&self, sound: &Sound) -> bool {
        if !sound
            .cpu
            .replay_state_valid(self.reset.as_ref().map(|reset| reset.word))
        {
            return false;
        }
        let first_request = sound.first_cpu_request.is_some();
        let ticks = sound.cpu_ticks;
        let Some(waiting) = self.waiting else {
            // The cursor is scratch after retirement and is reset on the next step.
            return self.cpu.is_none()
                && self.completed.is_empty()
                && self.errors.is_empty()
                && self
                    .reset
                    .as_ref()
                    .is_none_or(|reset| sound.enabled && reset.word < 6)
                && (!first_request || self.reset.as_ref().is_some_and(|reset| reset.word == 0));
        };
        let Some(mut cpu) = self.cpu.clone() else {
            return false;
        };
        if !sound.enabled
            || !cpu.replay_state_valid(None)
            || first_request
            || self.reset.is_some()
            || self.cursor != self.completed.len()
            || self
                .start
                .checked_add(self.stalls)
                .is_none_or(|start| start > ticks)
            || ticks > u64::MAX / REFERENCE_HZ
        {
            return false;
        }
        if waiting == Operation::ResetOutput {
            let Some(begin) = self
                .start
                .checked_add(self.stalls)
                .and_then(|t| t.checked_add(128))
            else {
                return false;
            };
            if ticks != begin || sound.reset_output_end != Some(sound.next_cpu) {
                return false;
            }
            let start = sound.cpu_origin + ((ticks - 124) * REFERENCE_HZ).div_ceil(SOUND_CPU_HZ);
            if sound.reset_output_start != (start > sound.time).then_some(start) {
                return false;
            }
        }
        let mut errors = 0;
        for entry in &self.completed {
            if let Err(index) = entry.result {
                if index as usize != errors
                    || self
                        .errors
                        .get(errors)
                        .is_none_or(|e| *e == BusError::Pending)
                {
                    return false;
                }
                errors += 1;
            }
        }
        if errors != self.errors.len() {
            return false;
        }

        // Replay only against the saved results. No RAM grant or MMIO operation
        // is performed. A waiting finish barrier may already be due at ticks.
        let mut probe = self.clone();
        probe.cursor = 0;
        probe.waiting = None;
        let mut replay = Replay::<true>(RefCell::new(&mut probe), ticks, Some(waiting));
        cpu.step(&mut replay);
        probe.cursor == self.completed.len() && probe.waiting == Some(waiting)
    }

    pub fn ram_request(&self, pc: u32) -> Option<memory::Request> {
        let (address, width, write) = if let Some(reset) = &self.reset {
            let address = if reset.word < 4 {
                reset.word as u32 * 2
            } else {
                pc.wrapping_add((reset.word as u32 - 4) * 2) & 0xFF_FFFF
            };
            (address, 2, None)
        } else {
            match self.waiting? {
                Operation::Read(a, width) => (a, width, None),
                Operation::Write(a, width, value) => (a, width, Some(value)),
                _ => return None,
            }
        };
        (address < SOUND_RAM_SIZE as u32 && (width == 1 || address & 1 == 0)).then_some(
            memory::Request {
                address: address as usize,
                width,
                write,
            },
        )
    }
    pub fn stall(&mut self, clocks: u64) {
        if self.cpu.is_some() {
            self.stalls += clocks;
        }
    }
    pub fn reset() -> Self {
        Self {
            reset: Some(ResetSequence::default()),
            ..Self::default()
        }
    }
}
struct Replay<'a, const CHECK: bool>(RefCell<&'a mut Transactions>, u64, Option<Operation>);
impl<const CHECK: bool> Replay<'_, CHECK> {
    fn access(&self, operation: Operation) -> Result<u32, BusError> {
        let mut journal = self.0.borrow_mut();
        if journal.waiting.is_some() {
            // The core may attempt exception entry after Pending. That entire
            // speculative CPU state is discarded; no extra bus cycle may issue.
            return Err(BusError::Pending);
        }
        if let Some(&entry) = journal.completed.get(journal.cursor) {
            if CHECK {
                let valid = entry.key == operation.key()
                    && match (operation, entry.result) {
                        (Operation::Read(_, 1) | Operation::InterruptAcknowledge(_), Ok(v)) => {
                            v <= 0xff
                        }
                        (Operation::Read(_, 2), Ok(v)) => v <= 0xffff,
                        (Operation::Write(_, _, value), Ok(v)) => value == v,
                        (
                            Operation::Read(..)
                            | Operation::Write(..)
                            | Operation::InterruptAcknowledge(_),
                            Err(_),
                        ) => true,
                        (_, result) => result == Ok(0),
                    };
                #[cfg(test)]
                let valid = valid && entry.operation == operation;
                if !valid {
                    // Stop here with an unconsumed entry, even on exception entry.
                    journal.waiting = Some(operation);
                    return Err(BusError::Pending);
                }
            } else {
                assert_eq!(
                    entry.key,
                    operation.key(),
                    "68k replay changed its bus sequence"
                );
                #[cfg(test)]
                assert_eq!(
                    entry.operation, operation,
                    "packed identity must retain full operation equality"
                );
            }
            journal.cursor += 1;
            return entry.result.map_err(|index| journal.errors[index as usize]);
        }
        journal.waiting = Some(operation);
        Err(BusError::Pending)
    }
}
impl<const CHECK: bool> Memory for Replay<'_, CHECK> {
    fn m68k_finish_clocks(&self, clocks: u32) -> Result<(), BusError> {
        let ready = {
            let journal = self.0.borrow();
            #[cfg(test)]
            let enabled = !journal.literal_finishes;
            #[cfg(not(test))]
            let enabled = true;
            enabled
                && !(CHECK
                    && journal.cursor == journal.completed.len()
                    && self.2 == Some(Operation::FinishClocks(clocks)))
                && journal.waiting.is_none()
                && self.1 >= journal.start + journal.stalls + u64::from(clocks)
                && !journal
                    .completed
                    .get(journal.cursor)
                    .is_some_and(|entry| entry.key == Operation::FinishClocks(clocks).key())
        };
        if ready {
            // This internal barrier has already elapsed. It owns no RAM grant
            // or physical bus phase. A recorded completion still consumes its
            // journal entry above, including when trace replays an older tail.
            #[cfg(test)]
            {
                self.0.borrow_mut().elided_finishes += 1;
            }
            return Ok(());
        }
        self.access(Operation::FinishClocks(clocks)).map(|_| ())
    }
    fn m68k_internal_wait(&self, clocks: u32) -> Result<(), BusError> {
        self.access(Operation::InternalWait(clocks)).map(|_| ())
    }
    fn m68k_interrupt_acknowledge(&mut self, level: u8) -> Result<u8, BusError> {
        self.access(Operation::InterruptAcknowledge(level))
            .map(|v| v as u8)
    }
    fn m68k_reset_output(&mut self) -> Result<(), BusError> {
        self.access(Operation::ResetOutput).map(|_| ())
    }
    fn read8(&self, a: u32) -> Result<u8, BusError> {
        self.access(Operation::Read(a, 1)).map(|v| v as u8)
    }
    fn read16(&self, a: u32) -> Result<u16, BusError> {
        self.access(Operation::Read(a, 2)).map(|v| v as u16)
    }
    fn read32(&self, a: u32) -> Result<u32, BusError> {
        Ok(u32::from(self.read16(a)?) << 16 | u32::from(self.read16(a.wrapping_add(2))?))
    }
    fn write8(&mut self, a: u32, v: u8) -> Result<(), BusError> {
        self.access(Operation::Write(a, 1, u32::from(v)))
            .map(|_| ())
    }
    fn write16(&mut self, a: u32, v: u16) -> Result<(), BusError> {
        self.access(Operation::Write(a, 2, u32::from(v)))
            .map(|_| ())
    }
    fn write32(&mut self, a: u32, v: u32) -> Result<(), BusError> {
        self.write16(a, (v >> 16) as u16)?;
        self.write16(a.wrapping_add(2), v as u16)
    }
}
impl Sound {
    pub(super) fn advance_cpu_cycle(&mut self) {
        if let Some(reset) = &mut self.transactions.reset {
            let address = if reset.word < 4 {
                reset.word as u32 * 2
            } else {
                self.cpu.state.pc.wrapping_add((reset.word as u32 - 4) * 2)
            };
            let value = if (address & 0xFF_FFFF) < SOUND_RAM_SIZE as u32 && address & 1 == 0 {
                Ok(self
                    .memory
                    .take(memory::Owner::Cpu)
                    .expect("reset read completed") as u16)
            } else {
                SoundBus {
                    ram: &mut self.ram,
                    scsp: &mut self.scsp,
                }
                .read16(address & 0xFF_FFFF)
            };
            let Ok(value) = value else {
                // §5.4.2/§5.5: BERR during reset halts, without a stack frame.
                self.cpu.state.halted = true;
                self.transactions.reset = None;
                self.cpu_ticks += 4;
                return;
            };
            match reset.word {
                0 | 2 => reset.high = value,
                1 => {
                    self.cpu.state.a[7] = u32::from(reset.high) << 16 | u32::from(value);
                    self.cpu.state.ssp = self.cpu.state.a[7];
                }
                3 => self.cpu.state.pc = u32::from(reset.high) << 16 | u32::from(value),
                _ => self.cpu.reset_prefetch(address, value),
            }
            reset.word += 1;
            if reset.word < 6 {
                self.cpu_ticks += 4;
                return;
            }
            self.transactions.reset = None;
        }
        let ram_result = self.memory.take(memory::Owner::Cpu);
        assert_eq!(
            ram_result.is_some(),
            self.transactions.ram_request(self.cpu.state.pc).is_some(),
            "every scheduled RAM access must consume exactly one admitted completion"
        );
        let journal = &mut self.transactions;
        if let Some(operation) = journal.waiting.take() {
            let result = ram_result.map_or_else(
                || {
                    operation.complete(&mut SoundBus {
                        ram: &mut self.ram,
                        scsp: &mut self.scsp,
                    })
                },
                Ok,
            );
            let result = result.map_err(|error| {
                let index =
                    u32::try_from(journal.errors.len()).expect("bounded sound replay errors");
                journal.errors.push(error);
                index
            });
            journal.completed.push(Completed {
                key: operation.key(),
                result,
                #[cfg(test)]
                operation,
            });
        } else {
            journal.start = self.cpu_ticks;
            journal.stalls = 0;
            journal.cpu = Some(self.cpu.begin_replay());
        }
        journal.cursor = 0;
        let mut execution = journal.cpu.as_ref().unwrap().clone();
        let clocks = execution.step(&mut Replay::<false>(
            RefCell::new(journal),
            self.cpu_ticks,
            None,
        ));
        let journal = &mut self.transactions;
        if journal.waiting.is_some() {
            if let Some(state) = execution.retired_state() {
                self.cpu.state = state.clone();
            }
            if journal.waiting == Some(Operation::ResetOutput) {
                self.reset_output_start = Some(
                    self.cpu_origin
                        + ((journal.start + journal.stalls + 4) * REFERENCE_HZ)
                            .div_ceil(SOUND_CPU_HZ),
                );
                self.reset_output_end = Some(
                    self.cpu_origin
                        + ((journal.start + journal.stalls + 128) * REFERENCE_HZ)
                            .div_ceil(SOUND_CPU_HZ),
                );
                self.cpu_ticks = journal.start + journal.stalls + 128;
            } else if let Some(Operation::InternalWait(clocks)) = journal.waiting {
                self.cpu_ticks += u64::from(clocks);
            } else if let Some(Operation::FinishClocks(clocks)) = journal.waiting {
                // Data cycles already published remain in the journal. Only
                // the remaining internal clocks delay architectural results;
                // trace stacking cannot begin until this barrier completes.
                self.cpu_ticks = self
                    .cpu_ticks
                    .max(journal.start + journal.stalls + u64::from(clocks));
            } else {
                self.cpu_ticks += 4;
            }
        } else {
            execution.finish_replay(&self.cpu);
            self.cpu = execution;
            self.cpu_ticks = self
                .cpu_ticks
                .max(journal.start + journal.stalls + u64::from(clocks));
            journal.completed.clear();
            journal.errors.clear();
            journal.cpu = None;
        }
    }
}

#[cfg(test)]
#[test]
fn restore_rejects_inconsistent_sound_replay() {
    let setup = |bus: &mut crate::bus::Bus| {
        let sound = &mut bus.sound;
        sound.set_enabled(true).unwrap();
        for _ in 0..500 {
            sound.advance(1).unwrap();
            if !sound.transactions.completed.is_empty() && sound.transactions.waiting.is_some() {
                return;
            }
        }
        panic!("missing in-flight sound instruction");
    };
    for corrupt in [
        (|j: &mut Transactions| j.cpu = None) as fn(&mut Transactions),
        |j| j.completed[0].result = Err(0),
        |j| j.completed[0].key ^= 1,
        |j| j.completed[0].result = Ok(u32::MAX),
        |j| j.cpu.as_mut().unwrap().state.instructions = u64::MAX,
        |j| j.cursor = 0,
        |j| j.reset = Some(ResetSequence::default()),
    ] {
        crate::state::assert_rejected_progress(setup, |bus| corrupt(&mut bus.sound.transactions));
    }
}

#[cfg(test)]
#[path = "irq_tests.rs"]
mod irq_tests;

#[cfg(test)]
#[path = "finish_tests.rs"]
mod finish_tests;

#[cfg(test)]
mod key_tests {
    use super::*;
    #[test]
    fn packed_bus_identity_distinguishes_full_addresses_values_widths_and_internal_edges() {
        let mut seen = std::collections::BTreeMap::new();
        let mut check = |op: Operation| {
            if let Some(previous) = seen.insert(op.key(), op) {
                assert_eq!(previous, op);
            }
        };
        check(Operation::ResetOutput);
        for level in 0..=255 {
            check(Operation::InterruptAcknowledge(level));
        }
        for n in [0, 1, 65535, 65536, 0xFF_FFFF, 0xFFFF_FFFF] {
            check(Operation::InternalWait(n));
            check(Operation::FinishClocks(n));
            for width in [1, 2] {
                check(Operation::Read(n, width));
                for value in [0, 1, 255, 256, 0xFFFF] {
                    check(Operation::Write(n, width, value));
                }
            }
        }
    }
}

#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(Transactions { completed, errors, cursor, waiting, start, stalls, reset, cpu } defaults { #[cfg(test)] literal_finishes: false, #[cfg(test)] elided_finishes: 0 });
#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(ResetSequence { word, high });

#[cfg(any(test, feature = "sound-worker"))]
mod sound_wire {
    use super::*;
    use crate::sound::wire::{Error, Input, Wire};
    impl Wire for Operation {
        fn put(&self, out: &mut Vec<u8>) {
            match self {
                Self::InternalWait(n) => {
                    0u8.put(out);
                    n.put(out)
                }
                Self::FinishClocks(n) => {
                    1u8.put(out);
                    n.put(out)
                }
                Self::Read(a, w) => {
                    2u8.put(out);
                    a.put(out);
                    w.put(out)
                }
                Self::Write(a, w, v) => {
                    3u8.put(out);
                    a.put(out);
                    w.put(out);
                    v.put(out)
                }
                Self::ResetOutput => 4u8.put(out),
                Self::InterruptAcknowledge(level) => {
                    5u8.put(out);
                    level.put(out)
                }
            }
        }
        fn get(input: &mut Input<'_>) -> Result<Self, Error> {
            Ok(match u8::get(input)? {
                0 => Self::InternalWait(u32::get(input)?),
                1 => Self::FinishClocks(u32::get(input)?),
                2 => Self::Read(u32::get(input)?, usize::get(input)?),
                3 => Self::Write(u32::get(input)?, usize::get(input)?, u32::get(input)?),
                4 => Self::ResetOutput,
                5 => Self::InterruptAcknowledge(u8::get(input)?),
                _ => return Err("invalid sound transaction operation"),
            })
        }
    }
    impl Wire for Completed {
        fn put(&self, out: &mut Vec<u8>) {
            self.key.put(out);
            self.result.put(out);
        }
        fn get(input: &mut Input<'_>) -> Result<Self, Error> {
            let key = u64::get(input)?;
            let result = Result::<u32, u32>::get(input)?;
            Ok(Self {
                key,
                result,
                #[cfg(test)]
                operation: {
                    let a = key as u32;
                    let w = 1 + ((key >> 48) & 1) as usize;
                    let op = match key >> 49 {
                        0 => Operation::InternalWait(a),
                        1 => Operation::FinishClocks(a),
                        2 => Operation::Read(a, w),
                        3 => Operation::Write(a, w, ((key >> 32) & 65535) as u32),
                        4 => Operation::ResetOutput,
                        5 => Operation::InterruptAcknowledge(a as u8),
                        _ => return Err("invalid packed sound operation"),
                    };
                    if op.key() != key {
                        return Err("noncanonical packed sound operation");
                    }
                    op
                },
            })
        }
    }
}
