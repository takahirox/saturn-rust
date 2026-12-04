//! Event-bounded cached CPU bursts, with real buffered-store acceptance.
//! A peer must have a proven private polling period. Interfering bus masters,
//! UBC comparisons and CPU-visible events bound each burst. Register blocks
//! share the interpreter's ALU semantics. Other instructions use ordinary
//! step(). Local clock/cache/prefetch changes remain
//! private until validated. A final store reuses the actual bus protocol.
use super::poll_cycle::PollCycle;
use super::*;
use crate::cache::{CacheTouch, CachedLines};
use crate::cpu::{
    CachedClass, CachedInstruction, Cpu, CpuStatus, ResidentControl, ResidentMultiplier,
};
pub(super) mod hirq_entry;
mod hirq_refresh;
#[cfg(test)]
mod hirq_refresh_fixture;
mod hirq_window;
mod loop_replay;
use hirq_refresh::PassiveRefresh;

/// A ready peer publishes proven instruction retirements. A pending peer
/// publishes a proven microstate after Master yields or after one ordinary peer issue.
pub(crate) enum PeerSchedule<'a> {
    Retired(&'a PollCycle),
    Pending { mask: u32, span: u32 },
}
impl PeerSchedule<'_> {
    fn mask(&self) -> u32 {
        match self {
            Self::Retired(cycle) => cycle.mask,
            Self::Pending { mask, .. } => *mask,
        }
    }
    fn span(&self) -> u32 {
        match self {
            Self::Retired(_) => u32::MAX,
            Self::Pending { span, .. } => *span,
        }
    }
    fn permits(&self, elapsed: u64) -> bool {
        match self {
            Self::Retired(cycle) => cycle.can_retire_at(elapsed),
            Self::Pending { span, .. } => elapsed != 0 && elapsed <= u64::from(*span),
        }
    }
}

#[derive(Clone, Copy)]
enum Checkpoint {
    Entry,
    Anchor,
    // Loop replay and individual instruction attempts never nest.
    Attempt,
}

#[derive(Default)]
pub(super) struct PassiveCheckpoints(
    RefCell<[Option<PassiveSequence>; Checkpoint::Attempt as usize + 1]>,
);

#[derive(Clone)]
struct Local {
    clock: u64,
    lru: [u8; 64],
    retained: Option<(u32, u16)>,
    epochs: u64,
    checkpoint: Option<Checkpoint>,
    write_len: usize,
    fill_len: usize,
    bus_len: usize,
    write_pc: u32,
    division_read: bool,
}
struct CachedPublication {
    lru: [u8; 64],
    retained: Option<(u32, u16)>,
    epochs: u64,
    reads: Option<PassiveSequence>,
    division_read: bool,
}

struct PassiveRead<'a> {
    address: u32,
    bytes: [u8; 4],
    allowed_widths: u8,
    grant_after: u64,
    little: bool,
    rom: Option<&'a [u8]>,
    sequence: RefCell<PassiveSequence>,
}
// Only a passive CD HIRQ read needs A-bus state. Staged WRAM and video
// operations carry the ordinary SH-2 BSC sequence without that extra state.
#[derive(Clone)]
struct PassiveSequence {
    bsc: crate::onchip::ReadSequence,
    abus: Option<crate::scu::Abus>,
    refresh: Option<PassiveRefresh>,
}
impl PassiveSequence {
    fn read(&mut self, address: u32, width: usize, at: u64) -> Option<u64> {
        if let Some(window) = &mut self.refresh {
            return window.read(&mut self.bsc, self.abus.as_mut()?, address, width, at);
        }
        Some(self.bsc.read(address, width, at, self.abus.as_ref()))
    }
    fn repeats(&self, before: &Self, period: u64) -> bool {
        self.refresh.is_none()
            && before.refresh.is_none()
            && self.bsc.repeats(&before.bsc, period)
            && self.abus == before.abus
    }
}
impl PassiveRead<'_> {
    fn response_word(&self) -> bool {
        matches!(
            Bus::physical(self.address).wrapping_sub(crate::cd::REGISTERS),
            0x1C | 0x20
        )
    }

    fn permits(&self, address: u32) -> bool {
        self.rom.map_or(address == self.address, |rom| {
            (address as usize) < rom.len()
        })
    }
}
struct ResidentFetches {
    values: [u16; 3],
    touches: [Option<CacheTouch>; 3],
    retained: Option<(u32, u16)>,
}
struct ResidentMultiplierReads {
    operands: [u32; 2],
    instruction: u16,
    touches: [Option<CacheTouch>; 3],
    retained: Option<(u32, u16)>,
}
#[derive(Default)]
struct ResidentMultiplierPrefix {
    retired: u32,
    at: u64,
    ready: u64,
    #[cfg(test)]
    shapes: [u64; 3],
}
struct CycleAnchor {
    // The entry CPU and local state already live for the whole batch.
    // Only an anchor moved inside the batch needs an owned snapshot.
    snapshot: Option<(Cpu, Local)>,
    pc: u32,
    ready: u64,
    retired_at: u64,
    retired: u32,
}
/// Keep a proven periodic instruction sequence compact. Sound catch-up needs
/// retirement positions, not a host allocation and PLL conversion per skipped
/// instruction. There is at most one repeated cycle in each bounded burst.
#[derive(Clone, Copy)]
pub(super) struct Retirement {
    at: u64,
}
#[derive(Default)]
struct Retirements<'a> {
    points: Vec<Retirement>,
    repeated: Option<(usize, usize, u64, usize)>, // prefix, pattern, period, copies
    recorded: Option<(&'a [u64], u64)>,
    last_reference: u32,
}
impl Retirements<'_> {
    fn recycle_into(mut self, reuse: &mut Vec<Retirement>) {
        self.points.clear();
        *reuse = self.points;
    }
    fn len(&self) -> usize {
        if let Some((clocks, _)) = self.recorded {
            return clocks.len();
        }
        self.points.len() + self.repeated.map_or(0, |(_, n, _, copies)| n * copies)
    }
    fn point(&self, index: usize) -> Retirement {
        if let Some((clocks, shift)) = self.recorded {
            return Retirement {
                at: clocks[index] + shift,
            };
        }
        if let Some((prefix, n, period, copies)) = self.repeated
            && index >= prefix
        {
            let relative = index - prefix;
            if relative < n * copies {
                let point = self.points[prefix - n + relative % n];
                let shift = period * (1 + relative / n) as u64;
                return Retirement {
                    at: point.at + shift,
                };
            }
            return self.points[index - n * copies];
        }
        self.points[index]
    }
    fn at(&self, index: usize) -> u64 {
        self.point(index).at
    }
    fn last(&self) -> u64 {
        self.at(self.len() - 1)
    }
    fn through(&self, clock: u64) -> usize {
        let (mut lo, mut hi) = (0, self.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.at(mid) <= clock {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
    /// Include the initial gap and only endpoints accepted by the peer.
    /// Dense master retirements alone do not prove a usable sound horizon.
    #[cfg(test)]
    fn admissible_gap(&self, limit: usize, origin: u64, permits: impl Fn(u64) -> bool) -> u64 {
        let mut previous = origin;
        let mut gap = 0;
        for index in 0..limit {
            let at = self.at(index);
            if at >= origin && permits(at - origin) {
                gap = gap.max(at - previous);
                previous = at;
            }
        }
        gap
    }
    fn fits_admissible_gap(
        &self,
        limit: usize,
        origin: u64,
        permits: impl Fn(u64) -> bool,
        budget: u64,
    ) -> bool {
        let mut previous = origin;
        let mut fits_next = |at| {
            if at >= origin && permits(at - origin) {
                let fits = at - previous <= budget;
                previous = at;
                fits
            } else {
                true
            }
        };
        if let Some((clocks, shift)) = self.recorded {
            return clocks[..limit].iter().all(|&at| fits_next(at + shift));
        }
        if self.repeated.is_none() {
            return self.points[..limit].iter().all(|point| fits_next(point.at));
        }
        (0..limit).all(|index| fits_next(self.at(index)))
    }
    fn aligned_prefix(&self, limit: usize, origin: u64, poll: Option<&PeerSchedule<'_>>) -> usize {
        let Some(poll) = poll else { return limit };
        (0..limit)
            .rev()
            .find(|&i| {
                let clocks = self.at(i) - origin;
                poll.permits(clocks)
            })
            .map_or(0, |i| i + 1)
    }
}
#[cfg(test)]
mod retirement_view_tests {
    use super::*;

    #[test]
    fn borrowed_timestamps_preserve_every_prefix_and_peer_alignment() {
        let clocks = [0, 0, 2, 5, 5, 7, 12];
        let shift = 17;
        for first in 0..=clocks.len() {
            for last in first..=clocks.len() {
                let times = &clocks[first..last];
                let borrowed = Retirements {
                    recorded: Some((times, shift)),
                    ..Retirements::default()
                };
                let materialized = Retirements {
                    points: times
                        .iter()
                        .map(|&at| Retirement { at: at + shift })
                        .collect(),
                    ..Retirements::default()
                };
                assert_eq!(borrowed.len(), materialized.len());
                for i in 0..times.len() {
                    assert_eq!(borrowed.at(i), materialized.at(i));
                }
                if !times.is_empty() {
                    assert_eq!(borrowed.last(), materialized.last());
                }
                for through in 0..=40 {
                    assert_eq!(borrowed.through(through), materialized.through(through));
                    let peer = PeerSchedule::Pending {
                        mask: 0,
                        span: through as u32,
                    };
                    for limit in 0..=times.len() {
                        assert_eq!(
                            borrowed.aligned_prefix(limit, shift, Some(&peer)),
                            materialized.aligned_prefix(limit, shift, Some(&peer))
                        );
                        assert_eq!(
                            borrowed.aligned_prefix(limit, shift, None),
                            materialized.aligned_prefix(limit, shift, None)
                        );
                    }
                }
                let mut reuse = vec![Retirement { at: 123 }];
                borrowed.recycle_into(&mut reuse);
                assert!(reuse.is_empty());
            }
        }
    }
}
struct WramInstructions<'a> {
    low: &'a [u8],
    high: &'a [u8],
    bus: &'a crate::onchip::OnChip,
    blocked: Option<(u32, u32)>,
}
impl WramInstructions<'_> {
    fn line(&self, address: u32) -> Option<[u8; 16]> {
        let base = address & !15;
        if self
            .blocked
            .is_some_and(|(start, end)| base < end && base + 16 > start)
        {
            return None;
        }
        let bytes = if (LOW_WRAM..LOW_WRAM + WRAM_SIZE as u32).contains(&base) {
            self.low
                .get((base - LOW_WRAM) as usize..(base - LOW_WRAM) as usize + 16)?
        } else if (HIGH_WRAM..HIGH_WRAM + WRAM_SIZE as u32).contains(&base) {
            self.high
                .get((base - HIGH_WRAM) as usize..(base - HIGH_WRAM) as usize + 16)?
        } else {
            return None;
        };
        Some(bytes.try_into().unwrap())
    }
}
struct Cached<'a> {
    cache: &'a Cache,
    code: Option<WramInstructions<'a>>,
    idle_division: Option<&'a crate::onchip::OnChip>,
    division_read: Cell<bool>,
    fills: RefCell<CachedLines>,
    version_count: Cell<usize>,
    refill_count: Cell<usize>,
    bus_events: RefCell<Vec<BusEvent>>,
    scalar_active: Cell<bool>,
    clock: Cell<u64>,
    lru: RefCell<[u8; 64]>,
    retained: Cell<Option<(u32, u16)>>,
    epochs: Cell<u64>,
    end: Cell<u64>,
    fill_end: u64,
    store: Cell<Option<PlannedStore>>,
    store_ready: u64,
    store_origin: u64,
    passive: Option<PassiveRead<'a>>,
    passive_checkpoints: &'a PassiveCheckpoints,
    write_bus: Option<&'a crate::onchip::OnChip>,
    write_protocol: Option<crate::onchip::ReadSequence>,
    idle_vdp1_vram: bool,
    ram_stores: Vec<RamStore>,
    write_pc: Cell<u32>,
}
#[derive(Clone, Copy)]
struct PlannedStore {
    address: u32,
    width: usize,
    value: u32,
    at: u64,
}
#[derive(Clone, Copy)]
struct RamStore {
    store: PlannedStore,
    pc: u32,
    before_event: usize,
}
pub(super) struct BusEvent {
    sequence: crate::onchip::ReadSequence,
    ready: u64,
    read: bool,
    read_beats: u64,
}
fn recycle_bus_events(mut events: Vec<BusEvent>, storage: &mut Vec<BusEvent>) {
    events.clear();
    *storage = events;
}
struct RamPlan {
    stores: Vec<RamStore>,
    before_last: crate::onchip::ReadSequence,
}
pub(super) fn ordinary_memory(address: u32) -> bool {
    address < 0x2000_0000
        && (address < BIOS_SIZE as u32
            || (LOW_WRAM..LOW_WRAM + WRAM_SIZE as u32).contains(&address)
            || (HIGH_WRAM..HIGH_WRAM + WRAM_SIZE as u32).contains(&address))
}
impl Cached<'_> {
    // Inspect each real cache word once, retaining the exact LRU edit and
    // second IF halfword. Publish only after the complete schedule is proven.
    fn resident_control_reads(&self, plan: &ResidentControl) -> Option<ResidentFetches> {
        if self.store.get().is_some() {
            return None;
        }
        let mut result = ResidentFetches {
            values: [0; 3],
            touches: [None; 3],
            retained: self.retained.get(),
        };
        for (i, &(address, _, discard)) in plan.fetches.iter().flatten().enumerate() {
            if discard {
                result.retained = None;
            }
            let (word, touch) = self.peek_resident_instruction(address, &mut result.retained)?;
            result.values[i] = word;
            result.touches[i] = touch;
        }
        Some(result)
    }
    fn peek_resident_instruction(
        &self,
        address: u32,
        retained: &mut Option<(u32, u16)>,
    ) -> Option<(u16, Option<CacheTouch>)> {
        if !ordinary_memory(address) || address & 1 != 0 {
            return None;
        }
        if let Some((at, word)) = *retained
            && at == address
        {
            *retained = None;
            return Some((word, None));
        }
        let (bytes, touch): ([u8; 4], _) = if self.version_count.get() == 0 {
            self.cache.peek_cached_touch(address & !3)?
        } else {
            self.fills.borrow().peek_touch(self.cache, address & !3)?
        };
        if address & 2 == 0 {
            *retained = Some((address + 2, u16::from_be_bytes([bytes[2], bytes[3]])));
            Some((u16::from_be_bytes([bytes[0], bytes[1]]), Some(touch)))
        } else {
            *retained = None;
            Some((u16::from_be_bytes([bytes[2], bytes[3]]), Some(touch)))
        }
    }
    fn peek_resident_data<const N: usize>(&self, address: u32) -> Option<([u8; N], CacheTouch)> {
        if !ordinary_memory(address) || !address.is_multiple_of(N as u32) {
            return None;
        }
        if self.version_count.get() == 0 {
            self.cache.peek_cached_touch(address)
        } else {
            self.fills.borrow().peek_touch(self.cache, address)
        }
    }
    fn peek_resident_long(&self, address: u32) -> Option<(u32, CacheTouch)> {
        self.peek_resident_data(address)
            .map(|(bytes, touch)| (u32::from_be_bytes(bytes), touch))
    }
    fn retire_resident_load(&mut self, cpu: &mut Cpu, plan: CachedInstruction) -> Option<()> {
        let (address, width) = plan.operand?;
        let (value, operand_touch) = match width {
            1 => self
                .peek_resident_data(address)
                .map(|([byte], touch)| (i8::from_ne_bytes([byte]) as i32 as u32, touch)),
            2 => self
                .peek_resident_data(address)
                .map(|(bytes, touch)| (i16::from_be_bytes(bytes) as i32 as u32, touch)),
            4 => self.peek_resident_long(address),
            _ => unreachable!("prepared MOV size"),
        }?;
        let mut retained = self.retained.get();
        let (future, instruction_touch) =
            self.peek_resident_instruction(plan.future, &mut retained)?;
        // Proving a read never edits cache replacement. Apply both receipts in
        // the literal IF then MA order, including two hits in the same set.
        #[cfg(test)]
        let expected = {
            let before = self.snapshot(None);
            let mut literal = cpu.clone();
            literal.execute_cached_instruction(plan.clone(), self);
            let after = self.snapshot(None);
            self.restore(before);
            (literal, after)
        };
        self.instruction_break(cpu.state().pc, false);
        let lru = self.lru.get_mut();
        if let Some(touch) = instruction_touch {
            touch.apply(lru);
        }
        operand_touch.apply(lru);
        self.retained.set(retained);
        self.clock.set(plan.at);
        cpu.retire_prepared_load(plan, future, value, self.clock.get());
        #[cfg(test)]
        {
            let (literal, after) = expected;
            assert_eq!(*cpu, literal);
            let actual = self.snapshot(None);
            assert_eq!(actual.clock, after.clock);
            assert_eq!(actual.lru, after.lru);
            assert_eq!(actual.retained, after.retained);
            assert_eq!(actual.epochs, after.epochs);
            assert_eq!(actual.write_len, after.write_len);
            assert_eq!(actual.fill_len, after.fill_len);
            assert_eq!(actual.bus_len, after.bus_len);
            assert_eq!(actual.write_pc, after.write_pc);
            assert_eq!(actual.division_read, after.division_read);
        }
        Some(())
    }
    fn resident_multiplier_reads(
        &self,
        plan: &ResidentMultiplier,
    ) -> Option<ResidentMultiplierReads> {
        if self.store.get().is_some() {
            return None;
        }
        let mut operands = [0; 2];
        let mut touches = [None; 3];
        let mut retained = self.retained.get();
        if let Some([first, _]) = plan.operands {
            let (value, touch) = self.peek_resident_long(first)?;
            operands[0] = value;
            touches[0] = Some(touch);
        }
        let (instruction, touch) = self.peek_resident_instruction(plan.future, &mut retained)?;
        touches[1] = touch;
        if let Some([_, second]) = plan.operands {
            let (value, touch) = self.peek_resident_long(second)?;
            operands[1] = value;
            touches[2] = Some(touch);
        }
        Some(ResidentMultiplierReads {
            operands,
            instruction,
            touches,
            retained,
        })
    }
    // Keep the Master-only loop separate during Rust's Wasm code generation.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn resident_multiplier_prefix(
        &mut self,
        cpu: &mut Cpu,
        mut opcode: u16,
        limit: u32,
        end: u64,
        mut record: impl FnMut(u64) -> bool,
    ) -> ResidentMultiplierPrefix {
        let mut prefix = ResidentMultiplierPrefix::default();
        while let Some(plan) = cpu.prepare_resident_multiplier(opcode, self.clock.get()) {
            let at = plan.at;
            if at > self.end.get() {
                break;
            }
            let Some(reads) = self.resident_multiplier_reads(&plan) else {
                break;
            };
            if !record(at) {
                break;
            }
            self.instruction_break(cpu.state().pc, false);
            let lru = self.lru.get_mut();
            for touch in reads.touches.into_iter().flatten() {
                touch.apply(lru);
            }
            self.retained.set(reads.retained);
            #[cfg(test)]
            {
                let shape = if opcode == 0x0028 {
                    0
                } else if plan.operands.is_none() {
                    1
                } else {
                    2
                };
                prefix.shapes[shape] += 1;
            }
            cpu.retire_resident_multiplier(plan, reads.instruction, reads.operands);
            prefix.at = at;
            prefix.ready = (cpu.execution_clock().unwrap() + u64::from(cpu.last_clocks())).max(at);
            self.clock.set(prefix.ready.min(end));
            prefix.retired += 1;
            if prefix.retired == limit
                || self.clock.get() >= end
                || !ordinary_memory(cpu.state().pc)
            {
                break;
            }
            let Some(next) = cpu.decoded_opcode().filter(|op| {
                *op == 0x0028 || matches!(*op & 0xF0FF, 0x000A | 0x001A) || *op & 0xF00F == 0x000F
            }) else {
                break;
            };
            opcode = next;
        }
        prefix
    }
    fn idle_division_read(&self, address: u32, before_issue: bool) -> Option<(u32, u32)> {
        self.idle_division?.cached_division_read32(
            address,
            self.epochs.get().wrapping_add(u64::from(before_issue)),
            self.division_read.get(),
        )
    }

    fn division_read_completion(&self, requested: u64, waits: u32) -> Option<u64> {
        // A read occupies the cache-bus determination clock and the internal
        // peripheral phase. Admission proves DIVU and the local bus idle.
        let at = requested + 2 + u64::from(waits);
        (at <= self.end.get().min(self.fill_end)).then_some(at)
    }

    fn prepared_retirement(&self, plan: &CachedInstruction) -> Option<u64> {
        let at = match plan.operand {
            None => plan.at,
            Some((address, _)) if ordinary_memory(address) => {
                if !self.hit(address) {
                    return None;
                }
                plan.at
            }
            Some((address, width)) => {
                if width == 4
                    && let Some((_, waits)) = self.idle_division_read(address, true)
                {
                    let requested =
                        plan.issue_at() + u64::from(plan.load_wait(plan.issue_at(), true));
                    return self.division_read_completion(requested, waits);
                }
                let passive = self.passive.as_ref().filter(|p| {
                    p.rom.is_none() && p.address == address && p.allowed_widths & width as u8 != 0
                })?;
                // Predict with the same scheduled MA boundary and BSC protocol
                // as read(). Execution still consumes the real held operand.
                let start = plan.issue_at() + u64::from(plan.load_wait(plan.issue_at(), true));
                let mut sequence = passive.sequence.borrow().clone();
                sequence
                    .read(
                        address & 0x1FFF_FFFF,
                        width as usize,
                        start.max(passive.grant_after),
                    )?
                    .max(plan.at)
            }
        };
        (at <= self.end.get()).then_some(at)
    }
    fn snapshot(&self, checkpoint: Option<Checkpoint>) -> Local {
        if let (Some(read), Some(slot)) = (&self.passive, checkpoint) {
            self.passive_checkpoints.0.borrow_mut()[slot as usize] =
                Some(read.sequence.borrow().clone());
        }
        debug_assert_eq!(self.version_count.get(), self.fills.borrow().len());
        debug_assert_eq!(self.refill_count.get(), self.fills.borrow().read_count());
        Local {
            clock: self.clock.get(),
            lru: *self.lru.borrow(),
            retained: self.retained.get(),
            epochs: self.epochs.get(),
            checkpoint,
            write_len: self.ram_stores.len(),
            fill_len: self.version_count.get(),
            bus_len: self.bus_events.borrow().len(),
            write_pc: self.write_pc.get(),
            division_read: self.division_read.get(),
        }
    }
    fn restore(&mut self, state: Local) {
        self.store.set(None);
        self.write_pc.set(state.write_pc);
        self.division_read.set(state.division_read);
        self.ram_stores.truncate(state.write_len);
        self.bus_events.get_mut().truncate(state.bus_len);
        self.clock.set(state.clock);
        *self.lru.get_mut() = state.lru;
        self.retained.set(state.retained);
        self.epochs.set(state.epochs);
        self.fills.get_mut().truncate(state.fill_len);
        self.version_count.set(state.fill_len);
        self.refill_count.set(self.fills.get_mut().read_count());
        if let Some(passive) = &mut self.passive {
            let checkpoint = state.checkpoint.expect("passive snapshot slot");
            *passive.sequence.get_mut() = self.passive_checkpoints.0.borrow()[checkpoint as usize]
                .as_ref()
                .expect("populated passive checkpoint")
                .clone();
        }
    }
    fn passive_repeats(&self, before: &Local, period: u64) -> bool {
        self.passive.as_ref().is_none_or(|read| {
            let slot = before.checkpoint.expect("passive cycle checkpoint");
            let snapshots = self.passive_checkpoints.0.borrow();
            read.sequence.borrow().repeats(
                snapshots[slot as usize]
                    .as_ref()
                    .expect("saved passive cycle"),
                period,
            )
        })
    }
    fn repeat_passive(&self, before: &Local, period: u64, repetitions: u64) {
        if let Some(read) = &self.passive {
            let slot = before.checkpoint.expect("passive cycle checkpoint");
            let snapshots = self.passive_checkpoints.0.borrow();
            let sequence = snapshots[slot as usize]
                .as_ref()
                .expect("saved passive cycle");
            read.sequence
                .borrow_mut()
                .bsc
                .repeat(&sequence.bsc, period, repetitions);
        }
    }
    fn sequence_before(&self, count: usize) -> crate::onchip::ReadSequence {
        if count != 0 {
            return self.bus_events.borrow()[count - 1].sequence.clone();
        }
        self.write_protocol.clone().unwrap_or_else(|| {
            self.write_bus
                .or_else(|| self.code.as_ref().map(|code| code.bus))
                .expect("private external protocol")
                .plan_cached_reads(self.store_origin)
        })
    }
    fn bus_ready(&self) -> u64 {
        self.bus_events
            .borrow()
            .last()
            .map_or(self.store_ready, |event| event.ready)
    }
    fn into_parts(
        self,
        storage: &mut Vec<BusEvent>,
    ) -> (CachedPublication, Option<RamPlan>, CachedLines) {
        let before_last = self.ram_stores.last().map(|last| {
            let mut sequence = self.sequence_before(last.before_event);
            sequence.advance(last.store.at);
            sequence
        });
        let reads = if let Some(passive) = self.passive {
            Some(passive.sequence.into_inner())
        } else {
            self.bus_events
                .borrow()
                .last()
                .filter(|event| {
                    event.read
                        && self.ram_stores.last().is_none_or(|last| {
                            self.bus_events.borrow().len() > last.before_event + 1
                        })
                })
                .map(|event| {
                    let mut sequence = event.sequence.clone();
                    sequence.beats = event.read_beats;
                    PassiveSequence {
                        bsc: sequence,
                        abus: None,
                        refresh: None,
                    }
                })
        };
        recycle_bus_events(self.bus_events.into_inner(), storage);
        let fills = self.fills.into_inner();
        let local = CachedPublication {
            lru: self.lru.into_inner(),
            retained: self.retained.get(),
            epochs: self.epochs.get(),
            reads,
            division_read: self.division_read.get(),
        };
        let plan = before_last.map(|before_last| RamPlan {
            stores: self.ram_stores,
            before_last,
        });
        (local, plan, fills)
    }
    fn record_read(&self, sequence: crate::onchip::ReadSequence, at: u64, read_beats: u64) {
        self.bus_events.borrow_mut().push(BusEvent {
            sequence,
            ready: at,
            read: true,
            read_beats,
        });
    }
    fn overlay_physical_line(&self, base: u32, bytes: &mut [u8; 16]) {
        for ram in &self.ram_stores {
            let store = ram.store;
            let address = Bus::physical(store.address);
            if address >= base + 16 || address + store.width as u32 <= base {
                continue;
            }
            let mut value = store.value.to_be_bytes();
            let value = &mut value[4 - store.width..];
            if self
                .write_bus
                .expect("staged data bus")
                .external_little_endian(address)
            {
                value.reverse();
            }
            for (i, byte) in bytes.iter_mut().enumerate() {
                let at = base + i as u32;
                if (address..address + store.width as u32).contains(&at) {
                    *byte = value[(at - address) as usize];
                }
            }
        }
    }
    fn writable(&self, address: u32, width: usize) -> bool {
        let physical = Bus::physical(address);
        if !buffered_memory(address)
            || !address.is_multiple_of(width as u32)
            || self.store.get().is_some()
            || self.ram_stores.len() == 16
            || self.passive.as_ref().is_some_and(|p| {
                let sequence = p.sequence.borrow();
                p.rom.is_some()
                    || sequence.refresh.is_some()
                    || (sequence.bsc.beats != 0
                        && !(sequence.bsc.beats == 1
                            && p.response_word()
                            && width == 2
                            && work_ram(physical)))
            })
        {
            return false;
        }
        let ram = self.write_bus.is_some()
            && (work_ram(physical) || (self.idle_vdp1_vram && vdp1_vram(physical)));
        ram || (self.ram_stores.is_empty() && self.refill_count.get() == 0)
    }
    fn read<const N: usize>(&self, address: u32) -> Result<[u8; N], BusError> {
        if let Some(passive) = &self.passive
            && let Some(rom) = passive.rom
            && let Some(bytes) = rom.get(address as usize..(address as usize).saturating_add(N))
            && address.is_multiple_of(N as u32)
        {
            let at = passive
                .sequence
                .borrow_mut()
                .read(address, N, self.clock.get())
                .ok_or(BusError::Pending)?;
            if at > self.end.get() {
                return Err(BusError::Pending);
            }
            self.clock.set(at);
            return Ok(bytes.try_into().unwrap());
        }
        // A forged address-array tag must not bypass peripheral lane/width
        // validation that CpuBus performs even before a cache hit.
        if !ordinary_memory(address) {
            if N == 4
                && let Some((value, waits)) = self.idle_division_read(address, false)
            {
                let at = self
                    .division_read_completion(self.clock.get(), waits)
                    .ok_or(BusError::Pending)?;
                self.clock.set(at);
                self.division_read.set(true);
                return Ok(value.to_be_bytes().as_slice().try_into().unwrap());
            }
            if let Some(passive) = &self.passive
                && passive.rom.is_none()
                && address == passive.address
                && passive.allowed_widths & N as u8 != 0
            {
                let at = passive
                    .sequence
                    .borrow_mut()
                    .read(
                        address & 0x1FFF_FFFF,
                        N,
                        self.clock.get().max(passive.grant_after),
                    )
                    .ok_or(BusError::Pending)?;
                if at > self.end.get() {
                    return Err(BusError::Pending);
                }
                self.clock.set(at);
                let mut bytes = [0; N];
                bytes.copy_from_slice(&passive.bytes[..N]);
                if passive.little {
                    bytes.reverse();
                }
                return Ok(bytes);
            }
            return Err(BusError::Pending);
        }
        let mut bytes = if self.version_count.get() == 0 {
            self.cache.cached_only(address, &mut self.lru.borrow_mut())
        } else {
            self.fills
                .borrow()
                .read(self.cache, address, &mut self.lru.borrow_mut())
        }
        .ok_or(BusError::Pending)?;
        if let Some(store) = self.store.get()
            && store.address < 0x2000_0000
            && self.cache.read_hit(store.address)
        {
            let value = store.value.to_be_bytes();
            for (i, byte) in bytes.iter_mut().enumerate() {
                let at = address.wrapping_add(i as u32);
                if (store.address..store.address + store.width as u32).contains(&at) {
                    *byte = value[4 - store.width + (at - store.address) as usize];
                }
            }
        }
        Ok(bytes)
    }
    fn opcode(&self, address: u32) -> Option<u16> {
        if let Some((at, word)) = self.retained.get()
            && at == address
        {
            return Some(word);
        }
        if let Some(rom) = self.passive.as_ref().and_then(|p| p.rom) {
            let bytes = rom.get(address as usize..(address as usize).saturating_add(2))?;
            return Some(u16::from_be_bytes(bytes.try_into().unwrap()));
        }
        let bytes = if self.version_count.get() == 0 {
            self.cache.peek_cached::<2>(address)
        } else {
            self.fills.borrow().peek::<2>(self.cache, address)
        };
        bytes.map(u16::from_be_bytes)
    }
    fn hit(&self, address: u32) -> bool {
        if self.version_count.get() == 0 {
            self.cache.read_hit(address)
        } else {
            self.fills.borrow().read_hit(self.cache, address)
        }
    }
    fn readable(&self, address: u32) -> bool {
        self.hit(address)
            || (ordinary_memory(address)
                && self.cache.control() & 5 == 1
                && self.store.get().is_none()
                && self
                    .code
                    .as_ref()
                    .is_some_and(|code| code.line(address).is_some()))
            || self.idle_division_read(address, true).is_some()
    }
    fn read_data<const N: usize>(&self, address: u32) -> Result<[u8; N], BusError> {
        match self.read(address) {
            Err(BusError::Pending)
                if ordinary_memory(address) && address.is_multiple_of(N as u32) =>
            {
                self.refill(address, false)?;
                self.read(address)
            }
            result => result,
        }
    }
    fn refill(&self, address: u32, instruction: bool) -> Result<(), BusError> {
        if self.scalar_active.get()
            || self.cache.control() & (if instruction { 3 } else { 5 }) != 1
            || self.store.get().is_some()
        {
            return Err(BusError::Pending);
        }
        let code = self.code.as_ref().ok_or(BusError::Pending)?;
        let mut bytes = code.line(address).ok_or(BusError::Pending)?;
        self.overlay_physical_line(address & !15, &mut bytes);
        if code.bus.external_little_endian(address) {
            for word in bytes.as_chunks_mut::<4>().0 {
                word.reverse();
            }
        }
        let mut sequence = self.sequence_before(self.bus_events.borrow().len());
        let before = sequence.beats;
        let at = sequence.read_cache_line(address, self.clock.get().max(self.bus_ready()));
        if at > self.end.get().min(self.fill_end) {
            return Err(BusError::Pending);
        }
        self.end.set(self.end.get().min(self.fill_end));
        let mut fills = self.fills.borrow_mut();
        fills.fill(self.cache, address, bytes, &self.lru.borrow());
        self.version_count.set(fills.len());
        self.refill_count.set(fills.read_count());
        let read_beats = self
            .bus_events
            .borrow()
            .last()
            .map_or(0, |event| event.read_beats)
            + sequence.beats
            - before;
        // Publish private protocol state only after every read phase fits
        // strictly inside the observer window.
        self.record_read(sequence, at, read_beats);
        self.clock.set(at);
        Ok(())
    }
    fn stage_data_store<const N: usize, const VERSIONED: bool>(
        &mut self,
        store: PlannedStore,
        bytes: [u8; N],
        physical: u32,
    ) {
        let before_event = self.bus_events.borrow().len();
        let mut sequence = self.sequence_before(before_event);
        let ready = if vdp1_vram(physical) {
            sequence.write_video(physical, N, store.at)
        } else {
            sequence.write(physical, N, store.at)
        };
        let read_beats = self
            .bus_events
            .borrow()
            .last()
            .map_or(0, |event| event.read_beats);
        self.bus_events.get_mut().push(BusEvent {
            sequence,
            ready,
            read: false,
            read_beats,
        });
        if VERSIONED {
            let fills = self.fills.get_mut();
            fills.written(self.cache, store.address, bytes, self.lru.get_mut());
            self.version_count.set(fills.len());
        }
        self.ram_stores.push(RamStore {
            store,
            pc: self.write_pc.get(),
            before_event,
        });
    }

    fn retire_resident_wram_store(&mut self, cpu: &mut Cpu, op: u16) -> Option<u64> {
        if self.passive.is_some()
            || self.write_bus.is_none()
            || self.store.get().is_some()
            || self.ram_stores.len() == 16
        {
            return None;
        }
        let plan = cpu.prepare_cached_store(op, self.clock.get())?;
        let (address, width) = plan.operand?;
        debug_assert!(matches!(width, 2 | 4));
        let physical = Bus::physical(address);
        if address >= 0x4000_0000 || !work_ram(physical) {
            return None;
        }
        let issue = plan.issue_at();
        let ma = issue + u64::from(plan.load_wait(issue, true));
        let acceptance = ma.max(self.bus_ready());
        let at = plan.at.max(acceptance + 1);
        if at > self.end.get() {
            return None;
        }
        let mut retained = self.retained.get();
        let (future, touch) = self.peek_resident_instruction(plan.future, &mut retained)?;
        self.instruction_break(cpu.state().pc, false);
        if let Some(touch) = touch {
            touch.apply(self.lru.get_mut());
        }
        self.retained.set(retained);
        let value = plan.store_value().expect("prepared word or longword store");
        let value = if width == 2 {
            u32::from(value as u16)
        } else {
            value
        };
        let store = PlannedStore {
            address,
            width: width as usize,
            value,
            at: acceptance,
        };
        if width == 4 {
            self.stage_data_store::<4, true>(store, value.to_be_bytes(), physical);
        } else {
            self.stage_data_store::<2, true>(store, (value as u16).to_be_bytes(), physical);
        }
        self.clock.set(at);
        cpu.retire_prepared_store(plan, future, at);
        Some(at)
    }

    fn write<const N: usize, const VERSIONED: bool>(
        &mut self,
        address: u32,
        bytes: [u8; N],
    ) -> Result<(), BusError> {
        if !self.writable(address, N) {
            return Err(BusError::Pending);
        }
        let physical = Bus::physical(address);
        let ram = self.write_bus.is_some()
            && (work_ram(physical) || (self.idle_vdp1_vram && vdp1_vram(physical)));
        self.sh2_pipeline_wait(self.bus_ready().saturating_sub(self.clock.get()) as u32)?;
        let at = self.clock.get();
        self.sh2_pipeline_wait(1)?;
        let store = PlannedStore {
            address,
            width: N,
            value: bytes.into_iter().fold(0, |v, b| v << 8 | u32::from(b)),
            at,
        };
        if ram {
            self.stage_data_store::<N, VERSIONED>(store, bytes, physical);
        } else {
            self.cache
                .plan_written_replacement(address, &mut self.lru.borrow_mut());
            self.store.set(Some(store));
        }
        Ok(())
    }
}

impl Memory for Cached<'_> {
    fn sh2_clock(&self) -> Option<u64> {
        Some(self.clock.get())
    }
    fn sh2_fetch_slots(&self) -> bool {
        true
    }
    fn sh2_schedule_memory_access(&self, address: u32, write: bool, _completion: u64) -> bool {
        write || !self.hit(address) || self.passive.as_ref().is_some_and(|p| p.permits(address))
    }
    fn sh2_pipeline_wait(&mut self, clocks: u32) -> Result<(), BusError> {
        if self.clock.get() + u64::from(clocks) > self.end.get() {
            return Err(BusError::Pending);
        }
        self.clock.set(self.clock.get() + u64::from(clocks));
        Ok(())
    }
    fn sh2_speculative_fetch(&self, address: u32) -> bool {
        let physical = Bus::physical(address);
        address & 1 == 0
            && (physical < BIOS_SIZE as u32
                || (LOW_WRAM..LOW_WRAM + WRAM_SIZE as u32).contains(&physical)
                || (HIGH_WRAM..HIGH_WRAM + WRAM_SIZE as u32).contains(&physical))
    }
    fn sh2_discard_prefetch(&self) {
        self.retained.set(None);
    }
    fn instruction_break(&self, pc: u32, after: bool) -> bool {
        if !after {
            self.write_pc.set(pc);
            self.epochs.set(self.epochs.get() + 1);
        }
        false
    }
    fn fetch16(&self, address: u32) -> Result<u16, BusError> {
        let retained = self.retained.get();
        if let Some((at, word)) = retained
            && at == address
        {
            self.retained.set(None);
            return Ok(word);
        }
        let words: [u8; 4] = match self.read(address & !3) {
            Ok(words) => words,
            Err(BusError::Pending) => {
                self.refill(address & !3, true)?;
                self.read(address & !3)?
            }
            Err(error) => return Err(error),
        };
        if address & 2 == 0 {
            self.retained.set(Some((
                address + 2,
                u16::from_be_bytes([words[2], words[3]]),
            )));
            Ok(u16::from_be_bytes([words[0], words[1]]))
        } else {
            self.retained.set(None);
            Ok(u16::from_be_bytes([words[2], words[3]]))
        }
    }
    fn read8(&self, a: u32) -> Result<u8, BusError> {
        self.read_data::<1>(a).map(|b| b[0])
    }
    fn read16(&self, a: u32) -> Result<u16, BusError> {
        self.read_data(a).map(u16::from_be_bytes)
    }
    fn read32(&self, a: u32) -> Result<u32, BusError> {
        self.read_data(a).map(u32::from_be_bytes)
    }
    fn write8(&mut self, a: u32, v: u8) -> Result<(), BusError> {
        self.write::<1, true>(a, [v])
    }
    fn write16(&mut self, a: u32, v: u16) -> Result<(), BusError> {
        self.write::<2, true>(a, v.to_be_bytes())
    }
    fn write32(&mut self, a: u32, v: u32) -> Result<(), BusError> {
        self.write::<4, true>(a, v.to_be_bytes())
    }
}
fn vdp1_vram(address: u32) -> bool {
    (crate::vdp1::VRAM..crate::vdp1::VRAM + crate::vdp1::VRAM_SIZE as u32).contains(&address)
}
fn work_ram(address: u32) -> bool {
    (LOW_WRAM..LOW_WRAM + WRAM_SIZE as u32).contains(&address)
        || (HIGH_WRAM..HIGH_WRAM + WRAM_SIZE as u32).contains(&address)
}
pub(super) fn buffered_memory(address: u32) -> bool {
    if address >= 0x4000_0000 {
        return false;
    }
    let physical = Bus::physical(address);
    work_ram(physical)
        || (crate::vdp1::VRAM..crate::vdp1::REGISTERS + 0x18).contains(&physical)
        || (VRAM..VRAM + 0x80000).contains(&physical)
        || (crate::vdp2::CRAM..crate::vdp2::CRAM + 0x1000).contains(&physical)
        || (VDP2..VDP2 + 0x120).contains(&physical)
        || (SCU..SCU + 0x100).contains(&physical)
        || (SCSP..SCSP + 0x1000).contains(&physical)
}
// ISA classification is independent of guest memory. The literal decoders
// generate this table and remain the exhaustive test oracle.
const fn make_opcodes() -> [u8; 65536] {
    let mut table = [0; 65536];
    let mut op = 0;
    while op < table.len() {
        let width = match store_width_literal(op as u16) {
            Some(width) => width as u8,
            None => 0,
        };
        table[op] = candidate_literal(op as u16) as u8 | width << 1;
        op += 1;
    }
    table
}
static OPCODES: [u8; 65536] = make_opcodes();
fn accepted_opcode(op: u16) -> bool {
    OPCODES[usize::from(op)] != 0
}
fn store_width(op: u16) -> Option<usize> {
    let width = OPCODES[usize::from(op)] >> 1;
    (width != 0).then_some(usize::from(width))
}

const fn store_width_literal(op: u16) -> Option<usize> {
    match op >> 12 {
        0 if matches!(op & 15, 4..=6) => Some(1 << (op & 3)),
        1 => Some(4),
        2 if matches!(op & 15, 0..=2 | 4..=6) => Some(1 << (op & 3)),
        4 if matches!(op & 255, 0x02 | 0x12 | 0x22 | 0x03 | 0x13 | 0x23) => Some(4),
        8 if matches!(op >> 8 & 15, 0 | 1) => Some(1 << (op >> 8 & 1)),
        0xC if matches!(op >> 8 & 15, 0..=2) => Some(1 << (op >> 8 & 3)),
        _ => None,
    }
}
const fn candidate_literal(op: u16) -> bool {
    match op >> 12 {
        0 => {
            matches!(
                op,
                0x0009 | 0x0008 | 0x0018 | 0x0019 | 0x0028 | 0x000B | 0x002B
            ) || matches!(
                op & 0xF0FF,
                0x0002 | 0x0012 | 0x0022 | 0x0003 | 0x0023 | 0x000A | 0x001A | 0x002A | 0x0029
            ) || matches!(op & 15, 7 | 0xC..=0xF)
        }
        2 => op & 15 >= 7,
        3 => !matches!(op & 15, 1 | 9),
        4 => matches!(
            op & 255,
            0x00 | 0x01
                | 0x04
                | 0x05
                | 0x08
                | 0x09
                | 0x10
                | 0x11
                | 0x15
                | 0x18
                | 0x19
                | 0x20
                | 0x21
                | 0x24
                | 0x25
                | 0x28
                | 0x29
                | 0x0B
                | 0x2B
                | 0x0A
                | 0x1A
                | 0x2A
                | 0x06
                | 0x16
                | 0x26
                | 0x07
                | 0x17
                | 0x27
        ),
        5..=7 | 9..=0xB | 0xD | 0xE => true,
        8 => matches!(op >> 8, 0x84 | 0x85 | 0x89 | 0x8B | 0x8D | 0x8F),
        0xC => matches!(op >> 8, 0xC4..=0xCB),
        _ => false,
    }
}
fn cached_operand(op: u16, cpu: &Cpu, memory: &Cached<'_>, store_available: bool) -> bool {
    if op & 0xF00F == 0x000F {
        let n = ((op >> 8) & 15) as usize;
        let m = ((op >> 4) & 15) as usize;
        let first = cpu.state().r[n];
        let second = cpu.state().r[m].wrapping_add(if n == m { 4 } else { 0 });
        return [first, second].into_iter().all(|address| {
            ordinary_memory(address) && address.is_multiple_of(4) && memory.readable(address)
        });
    }
    if let Some(width) = store_width(op) {
        return store_available
            && cpu.cached_store_address(op).is_some_and(|address| {
                buffered_memory(address)
                    && address.is_multiple_of(width as u32)
                    && memory.writable(address, width)
                    && (op >> 12 != 4 || work_ram(Bus::physical(address)))
            });
    }
    cpu.cached_load_address(op)
        .is_none_or(|address| memory.readable(address))
}
pub(crate) struct CachedBatch {
    pub cpu: Cpu,
    pub ready: u64,
    pub reference: u64,
    pub retired: u32,
    pub endpoint_issues: u32,
}
impl Bus {
    /// Retire one register instruction at the current hardware boundary.
    /// A missing IF must fall back before changing CPU or cache state.
    pub(crate) fn issue_cached_scalar(&mut self, processor: Processor, cpu: &mut Cpu) -> bool {
        let index = processor as usize;
        if !self.onchip[index].resident_issue_allowed() {
            return false;
        }
        let clock = self.main_clocks;
        let count = cpu.cached_scalar_block_with_fetch(clock, 1, |_, _, address| {
            self.fetch_resident_instruction(processor, address)
        });
        self.onchip[index].count_cached_instructions(u64::from(count));
        count != 0
    }
    pub(super) fn fetch_resident_instruction(
        &mut self,
        processor: Processor,
        address: u32,
    ) -> Option<u16> {
        if !ordinary_memory(address) {
            return None;
        }
        let memory = self.for_cpu(processor);
        memory
            .fetch_instruction_word(address, |a| {
                memory.bus.cache[processor as usize]
                    .borrow_mut()
                    .read(a, true, |_| Err(BusError::Pending))?
                    .ok_or(BusError::Pending)
            })
            .ok()
    }

    fn passive_read<'a>(&self, initial: &Cpu) -> Option<PassiveRead<'a>> {
        if self.cache[0].borrow().control() & 1 == 0
            && initial.state().pc < BIOS_SIZE as u32
            && self.cached_reads_quiet()
        {
            return Some(PassiveRead {
                address: u32::MAX,
                bytes: [0; 4],
                allowed_widths: 1 | 2 | 4,
                grant_after: self.main_clocks,
                little: false,
                rom: None,
                sequence: RefCell::new(PassiveSequence {
                    bsc: self.onchip[0].plan_cached_reads(self.main_clocks),
                    abus: None,
                    refresh: None,
                }),
            });
        }
        let op = initial.decoded_opcode()?;
        let address = initial.cached_load_address(op)?;
        if op >> 12 == 4 {
            return None;
        }
        self.passive_read_at(address)
    }

    fn passive_read_at<'a>(&self, address: u32) -> Option<PassiveRead<'a>> {
        // WRAM and passive device words remain stable inside this burst.
        // Observer deadlines and the quiet bus exclude intervening writes.
        let physical = Bus::physical(address);
        if !(0x2000_0000..0x4000_0000).contains(&address) {
            return None;
        }
        let delay = if self.cached_reads_quiet() {
            0
        } else if matches!(physical.wrapping_sub(crate::cd::REGISTERS), 0x1C | 0x20) {
            self.accepted_wram_write_remaining()?
        } else {
            return None;
        };
        let ram = if (LOW_WRAM..LOW_WRAM + WRAM_SIZE as u32).contains(&physical) {
            Some((&self.low, LOW_WRAM))
        } else if (HIGH_WRAM..HIGH_WRAM + WRAM_SIZE as u32).contains(&physical) {
            Some((&self.high, HIGH_WRAM))
        } else {
            None
        };
        let cd_offset = physical.wrapping_sub(crate::cd::REGISTERS);
        let cd_response = matches!(cd_offset, 0x1C | 0x20);
        #[cfg(any(test, feature = "sound-worker"))]
        let cd_response = cd_response
            && !(self.sound_rendezvous.enabled && self.sound_input_address(physical, None));
        let cd_word = cd_offset == 8 || cd_response;
        let (bytes, allowed_widths) = if let Some((ram, base)) = ram {
            let remaining = &ram[(physical - base) as usize..];
            let length = remaining.len().min(4);
            let mut bytes = [0; 4];
            bytes[..length].copy_from_slice(&remaining[..length]);
            let widths =
                1 | if physical.is_multiple_of(2) && length >= 2 {
                    2
                } else {
                    0
                } | if physical.is_multiple_of(4) && length >= 4 {
                    4
                } else {
                    0
                };
            (bytes, widths)
        } else if self.onchip[0].external_bus_width(physical) < 2 {
            return None;
        } else if physical == crate::vdp1::REGISTERS + 0x10 {
            let a = self.vdp1.read16(physical).ok()?.to_be_bytes();
            let b = self.vdp1.read16(physical + 2).ok()?.to_be_bytes();
            ([a[0], a[1], b[0], b[1]], 2 | 4)
        } else if cd_word {
            // HIRQ, CR2 and CR3 are nonconsuming A-bus words.
            // CD deadlines still bound the response captured here.
            let word = self.cd.peek16(physical).ok()?.to_be_bytes();
            ([word[0], word[1], 0, 0], 2)
        } else {
            return None;
        };
        let mut sequence = PassiveSequence {
            bsc: self.onchip[0].plan_cached_reads(self.main_clocks),
            abus: cd_word.then(|| self.scu.plan_cached_abus()),
            refresh: None,
        };
        let grant_after = self.main_clocks + u64::from(delay);
        if delay != 0 {
            // The granted physical WRAM write remains live. Wait for its
            // final beat; only the response read uses the private timing model.
            sequence
                .bsc
                .advance_with_abus(grant_after, sequence.abus.as_ref());
        }
        Some(PassiveRead {
            address,
            bytes,
            allowed_widths,
            grant_after,
            rom: None,
            little: self.onchip[0].external_little_endian(Bus::physical(address)),
            sequence: RefCell::new(sequence),
        })
    }
    pub(crate) fn cached_wait_allowed(&self) -> bool {
        self.onchip[0].cached_batch_allowed()
            && (!self.slave_enabled || self.onchip[1].cached_batch_allowed())
            && !self.scu.dma_pending()
    }
    pub(crate) fn coalesced_main_deadline(&self) -> u32 {
        self.observable_main_deadline()
            .min(self.bus_main_deadline())
    }
    pub(super) fn observable_main_deadline(&self) -> u32 {
        self.observable_deadline_with_onchip(self.onchip[0].clocks_to_event())
    }
    fn observable_deadline_with_onchip(&self, onchip: u32) -> u32 {
        onchip
            .min(
                if (self.sound.main_interrupt() && self.scu.device_signal_pending(6))
                    || (self.cd.interrupt() && self.scu.device_signal_pending(16))
                {
                    1
                } else {
                    u32::MAX
                },
            )
            .min(if self.slave_enabled {
                self.onchip[1].clocks_to_event()
            } else {
                u32::MAX
            })
            .min(self.interrupt_deadline())
            .min(self.raster.clocks_to_event())
            .min(self.scu.clocks_to_event())
            // Drawing updates the back buffer; rotation/sprite-window reads
            // use the other buffer. VDP1 retains the exceptional deadline for
            // a pixel captured before a swap that still targets the front.
            .min(self.vdp1.clocks_to_observable_event())
    }
    pub(crate) fn try_retirement_wait(&mut self) -> Option<Result<(u32, Option<u8>), ScuError>> {
        // Ordinary post-retirement work advances one reference tick even if
        // a slow PLL produces no main tick. Retain that partial boundary.
        if self.pending_main_clocks == 0 && self.system_clock.preview(1) == 0 {
            return None;
        }
        self.try_coalesced_wait(1)
    }
    pub(super) fn try_coalesced_wait(
        &mut self,
        requested: u32,
    ) -> Option<Result<(u32, Option<u8>), ScuError>> {
        self.grant_bus_transaction();
        if self.sound_ram_request().is_some() {
            return None;
        }
        let deadline = self
            .cd
            .clocks_to_event()
            .min(self.smpc.clocks_to_event())
            .min(if self.cd.audio_quiet() && !self.cd.interrupt() {
                self.sound.cached_cpu_deadline()
            } else {
                self.sound.clocks_to_event()
            });
        let fixed = self
            .system_clock
            .preview(deadline.saturating_sub(1))
            .saturating_add(self.pending_main_clocks);
        let main = requested
            .min(self.observable_main_deadline().saturating_sub(1))
            .min(self.bus_main_deadline())
            .min(fixed);
        if main == 0 {
            return None;
        }
        Some(
            self.advance_isolated_segment::<false>(main, false, true)
                .map(|r| (r as u32, None)),
        )
    }
    /// No peer CPU or observable device edge intervenes. The display sequencer
    /// and fixed sound microcycles commute with cached work. Buffered data
    /// transfers still publish at their real edges between local segments.
    fn advance_isolated_clocks(
        &mut self,
        main: u32,
        sound_advanced: bool,
        transactions: bool,
    ) -> Result<u64, ScuError> {
        // Buffered data writes may finish inside the interval. Publish each at
        // its real edge before subsequent display/texture acquisition, and
        // recompute VDP1 ownership for the following segment.
        let mut remaining = main;
        let mut reference = 0;
        while remaining != 0 {
            if transactions {
                self.grant_cached_write_continuation();
            }
            let delta = remaining.min(if transactions {
                self.bus_main_deadline().max(1)
            } else {
                u32::MAX
            });
            reference +=
                self.advance_isolated_segment::<false>(delta, sound_advanced, transactions)?;
            remaining -= delta;
        }
        Ok(reference)
    }
    fn advance_readonly_refresh_clocks(
        &mut self,
        main: u32,
        sound_advanced: bool,
    ) -> Result<u64, ScuError> {
        // Admission proved the bus empty with no pending refresh. The prefix
        // before the first BSC event needs neither arbitration nor IRQ polling.
        let first = main.min(self.onchip[0].clocks_to_event());
        let mut reference = self.advance_isolated_segment::<false>(first, sound_advanced, false)?;
        let mut remaining = main - first;
        while remaining != 0 {
            // Refresh requests/grants still run on the actual arbiter. Neither
            // a refresh grant nor completion changes the disabled IRQ source.
            self.grant_bus_transaction();
            let active = self.cached_transfer_active();
            let delta = remaining
                .min(self.onchip[0].clocks_to_event())
                .min(self.bus_main_deadline())
                .max(1);
            reference += self.advance_isolated_segment::<false>(delta, sound_advanced, false)?;
            if active {
                self.advance_bus_transaction()?;
            }
            remaining -= delta;
        }
        Ok(reference)
    }
    pub(super) fn advance_isolated_segment<const CLOCK_ADVANCED: bool>(
        &mut self,
        main: u32,
        sound_advanced: bool,
        transactions: bool,
    ) -> Result<u64, ScuError> {
        self.advance_isolated_segment_mode::<CLOCK_ADVANCED, false>(
            main,
            sound_advanced,
            transactions,
        )
    }
    pub(super) fn advance_isolated_segment_mode<
        const CLOCK_ADVANCED: bool,
        const PLANNED_BSC: bool,
    >(
        &mut self,
        main: u32,
        sound_advanced: bool,
        transactions: bool,
    ) -> Result<u64, ScuError> {
        if main == 0 {
            return Ok(0);
        }
        #[cfg(debug_assertions)]
        let interrupt_sources = (!transactions).then(|| {
            [
                self.interrupt_request(Processor::Master),
                self.interrupt_request(Processor::Slave),
            ]
        });
        let reference = self
            .system_clock
            .deadline(main.saturating_sub(self.pending_main_clocks));
        self.pending_main_clocks =
            self.pending_main_clocks + self.system_clock.advance(reference) - main;
        if PLANNED_BSC {
            self.onchip[0].advance_clocks(main);
        } else {
            self.onchip[0].advance_to_event(main);
        }
        if self.slave_enabled {
            if PLANNED_BSC {
                self.onchip[1].advance_clocks(main);
            } else {
                self.onchip[1].advance_to_event(main);
            }
        }
        self.scu.advance_clocks(main)?;
        let (vram_busy, framebuffer_busy) = self.vdp1_bus_ownership();
        let ended = self
            .vdp1
            .advance_with_bus(main, vram_busy, framebuffer_busy)?;
        assert!(!ended, "cached catch-up crossed VDP1 completion");
        let command = self.advance_fixed_with_sound(reference, sound_advanced)?;
        assert!(command.is_none(), "cached catch-up crossed SMPC completion");
        let mut remaining = main;
        // Buffered WRAM publication can advance board time before this
        // display catch-up. Its intermediate beam positions share that board
        // clock and must each acquire their own physical display operands.
        if CLOCK_ADVANCED {
            self.display_deadline = 0;
        }
        self.acquire_display();
        while remaining != 0 {
            let display = if self.render_video() && self.vdp2.display_active() {
                if CLOCK_ADVANCED {
                    self.clocks_to_display_work()
                } else {
                    self.clocks_to_cached_display_work()
                }
            } else {
                u32::MAX
            };
            let delta = remaining.min(display);
            #[cfg(test)]
            if self.vdp2.display_active() && delta > self.raster.clocks_to_display_slot() {
                self.display_coalesced_spans += 1;
            }
            if !CLOCK_ADVANCED {
                self.main_clocks += u64::from(delta);
            }
            assert!(
                self.raster.advance(delta).is_none(),
                "cached catch-up crossed blanking"
            );
            #[cfg(any(test, feature = "video-worker"))]
            {
                let before = self.vdp1.take_display_journal();
                self.record_video_advance(delta, before, None);
            }
            if CLOCK_ADVANCED {
                self.display_deadline = 0;
            }
            self.acquire_display();
            remaining -= delta;
        }
        let (h, v) = self.raster.counters();
        self.vdp2.counters(h, v);
        self.vdp2
            .scan_field(self.raster.odd(), self.raster.status_odd());
        if transactions {
            self.advance_bus_transaction()?;
            self.sample_interrupts();
        }
        // With no transfer or observable device edge, neither IRQ input can
        // change. Retain its original recognition start instead of polling
        // the same pins again at every independent catch-up segment.
        #[cfg(debug_assertions)]
        if let Some(before) = interrupt_sources {
            debug_assert_eq!(
                before,
                [
                    self.interrupt_request(Processor::Master),
                    self.interrupt_request(Processor::Slave)
                ]
            );
        }
        Ok(u64::from(reference))
    }
    pub(crate) fn cached_master_admissible(&self, initial: &Cpu) -> bool {
        initial.decoded_opcode().is_none_or(accepted_opcode)
            && ordinary_memory(initial.state().pc)
            && self.cached_bus_compatible()
            && self.onchip[0].cached_batch_allowed()
            && !self.scu.dma_pending()
            && self.cpu_dma_errors.iter().all(|&error| !error)
            && initial.state().status == CpuStatus::Running
            && !initial.state().address_error_pending
            && (self.cache[0].borrow().control() & 1 != 0 || initial.state().pc < BIOS_SIZE as u32)
    }
    pub(crate) fn cached_batch(
        &mut self,
        initial: &Cpu,
        count: u32,
        poll: Option<&PeerSchedule<'_>>,
        master_start: u64,
    ) -> Result<Option<CachedBatch>, crate::MachineError> {
        if (self.slave_enabled && poll.is_none()) || !self.cached_master_admissible(initial) {
            return Ok(None);
        }
        // An accepted buffered write, or refresh, can overlap cache hits.
        // Data writes may finish inside a burst; control/refresh edges remain
        // horizons, and no later cached read bypasses an uncached operand.
        self.grant_cached_transaction();
        if !self.cached_bus_compatible() || !self.onchip[0].cached_batch_allowed() {
            return Ok(None);
        }
        let transfer_active = self.cached_transfer_active();
        let store_window = self.cached_store_window();
        let store_available = store_window.is_some();
        let store_ready = self.main_clocks + u64::from(store_window.as_ref().map_or(0, |w| w.0));
        // Host input can establish a request between frame calls. Start its
        // recognition interval at this boundary, as ordinary issue_cpu does.
        self.sample_interrupts();
        if poll.is_some_and(|cycle| {
            self.recognized_interrupt(Processor::Slave)
                .is_some_and(|irq| u32::from(irq.level) > cycle.mask())
        }) {
            return Ok(None);
        }
        if self
            .recognized_interrupt(Processor::Master)
            .is_some_and(|r| u32::from(r.level) > (initial.state().sr >> 4) & 15)
        {
            return Ok(None);
        }
        // Stay strictly before the next CPU-visible event, including recognition,
        // blanking, refresh, DSP, live sound, CD and SMPC deadlines. Pure display
        // acquisition and provably silent sound still run at their normal edges
        // during board catch-up. Convert fixed-domain deadlines through the
        // current PLL phase, including an already admitted second main tick.
        let mut passive = self.passive_read(initial);
        #[cfg(test)]
        let allow_earlier_entry = self.hirq_early_entry_enabled;
        #[cfg(not(test))]
        let allow_earlier_entry = true;
        let entry = allow_earlier_entry
            .then(|| hirq_entry::Entry::new(initial))
            .flatten();
        let was_passive = passive.is_some();
        // A learned entry can plan ahead of the first status load. Actual
        // instruction fetches, addresses and retirement clocks still decide
        // which part of this private window can be committed.
        let used_hint = if let Some(entry) = entry.filter(|_| !was_passive)
            && let Some(hint) = self.hirq_early_entries[entry.slot()].filter(|h| h.entry == entry)
            && let Some(held) = self.passive_read_at(hint.address)
        {
            passive = Some(held);
            #[cfg(test)]
            {
                self.hirq_early_entry_counts[1] += 1;
            }
            true
        } else {
            false
        };
        if let Some(reads) = &mut passive
            && reads.address == u32::MAX
        {
            reads.rom = self.bios.as_deref();
        }
        if self.cache[0].borrow().control() & 1 == 0
            && passive.as_ref().and_then(|p| p.rom).is_none()
        {
            return Ok(None);
        }
        // Uncached IF can compete with a buffered store. Keep every store
        // on the real arbiter instead of modeling a read after its acceptance.
        if passive.as_ref().is_some_and(|p| p.rom.is_some())
            && initial
                .decoded_opcode()
                .is_some_and(|op| store_width(op).is_some())
        {
            return Ok(None);
        }
        // Only already cached instructions/data may cross a refresh request.
        // Do not mix external passive reads, writes or accepted bus work into
        // this interval; each still uses the original strict BSC horizon.
        let readonly_refresh = if passive.is_none()
            && !transfer_active
            && self.cached_readonly_bus_quiet()
            && initial
                .decoded_opcode()
                .is_some_and(|op| store_width(op).is_none())
        {
            self.onchip[0].readonly_refresh_deadline()
        } else {
            None
        };
        // Cache-only work cannot access CD registers. The CD deadline below
        // keeps the whole span before a possible change of audio source.
        let cd_quiet = self.cd.audio_quiet() && !self.cd.interrupt();
        let sound_lookahead =
            self.sound.enabled && cd_quiet && self.sound.cached_lookahead_allowed();
        let track_retirements = sound_lookahead || poll.is_some();
        // External operands can span more than the ordinary sound cutoff's
        // retirement gap. A sound checkpoint permits choosing an earlier CPU
        // prefix without publishing future RAM, synthesis or control effects.
        let mut checkpoint_sound = (passive.is_some() || poll.is_some()) && sound_lookahead;
        let reference_span = self
            .cd
            .clocks_to_event()
            .min(self.smpc.clocks_to_event())
            .min(if sound_lookahead {
                u32::MAX
            } else if cd_quiet {
                self.sound.cached_cpu_deadline()
            } else {
                self.sound.clocks_to_event()
            })
            .saturating_sub(1);
        let fixed_span = self
            .system_clock
            .preview(reference_span)
            .saturating_add(self.pending_main_clocks);
        let observable = self.observable_main_deadline();
        let span = observable
            .min(if store_available {
                u32::MAX
            } else {
                self.bus_main_deadline()
            })
            .saturating_sub(1)
            .min(fixed_span)
            .min(1024);
        let mut readonly_refresh = readonly_refresh
            .map(|local| {
                self.observable_deadline_with_onchip(local)
                    .saturating_sub(1)
                    .min(fixed_span)
                    .min(1024)
            })
            .filter(|&wider| wider > span);
        #[cfg(any(test, feature = "kernel-experiment"))]
        let allow_neutral_cd = self.allow_cached_neutral_cd_write;
        #[cfg(not(any(test, feature = "kernel-experiment")))]
        let allow_neutral_cd = true;
        // Keep the ordinary horizon for learning/replaying physical writes,
        // cache fills and passive reads. Only a cache-only retired prefix may
        // proceed across this already admitted quiet CD write.
        let neutral_cd_span = (allow_neutral_cd
            && transfer_active
            && !store_available
            && passive.is_none()
            && self.cached_neutral_cd_write_active())
        .then(|| observable.saturating_sub(1).min(fixed_span).min(1024))
        .filter(|&wider| wider > span);
        let pending_write_end = self
            .loop_probe
            .as_ref()
            .filter(|p| p.pending_write_runtime)
            .filter(|_| {
                passive.is_none()
                    && neutral_cd_span.is_none()
                    && !sound_lookahead
                    && matches!(poll, None | Some(PeerSchedule::Pending { .. }))
            })
            .and_then(|_| self.onchip[0].readonly_refresh_deadline())
            .map(|local| {
                self.observable_deadline_with_onchip(local)
                    .saturating_sub(1)
                    .min(fixed_span)
                    .min(1024)
                    .min(poll.map_or(u32::MAX, PeerSchedule::span))
            })
            .filter(|&wide| wide > span)
            .map(|wide| self.main_clocks + u64::from(wide));
        let normal_end = self.main_clocks + u64::from(span);
        let peer_span = poll.map_or(u32::MAX, PeerSchedule::span);
        let span = readonly_refresh
            .or(neutral_cd_span)
            .unwrap_or(span)
            .min(peer_span);
        #[cfg(test)]
        let plan_hirq_refresh = self.hirq_refresh_plan;
        #[cfg(not(test))]
        let plan_hirq_refresh = true;
        #[cfg(test)]
        let allow_hirq_sound = self.hirq_sound_refresh;
        #[cfg(not(test))]
        let allow_hirq_sound = true;
        let widened = if plan_hirq_refresh
            && (!sound_lookahead || allow_hirq_sound)
            && matches!(poll, None | Some(PeerSchedule::Pending { .. }))
            && let Some(reads) = passive.as_mut().filter(|read| hirq_window::is_hirq(read))
            && reads.sequence.get_mut().abus.is_some()
            && let Some(local) = self.onchip[0].readonly_refresh_deadline()
            && let Some(window) = self.onchip[0].plan_hirq_refresh(self.main_clocks)
        {
            #[cfg(test)]
            let allow_second = self.hirq_two_refreshes;
            #[cfg(not(test))]
            let allow_second = true;
            let available = self
                .observable_deadline_with_onchip(local)
                .saturating_sub(1)
                .min(fixed_span)
                .min(peer_span)
                .min(1024);
            let length = window.complete - window.start;
            let second = allow_second
                && window.complete < window.next
                && self.main_clocks + u64::from(available) > window.next + length;
            let next = window.next
                + if second {
                    window.next - window.start
                } else {
                    0
                };
            let through = available.min((next - self.main_clocks - 1) as u32);
            if through > span && self.main_clocks + u64::from(through) > window.complete {
                #[cfg(test)]
                let (overlap, wait) = (self.hirq_refresh_overlap, self.hirq_refresh_wait);
                #[cfg(not(test))]
                let (overlap, wait) = (true, true);
                reads.sequence.get_mut().refresh =
                    Some(PassiveRefresh::new(window, overlap, wait, second));
                through
            } else {
                span
            }
        } else {
            span
        };
        let span = widened;
        if span < 2 {
            return Ok(None);
        }
        let mut end = self.main_clocks + u64::from(span);
        if master_start > end {
            return Ok(None);
        }
        // An admitted independent write still drains on the real arbiter.
        // A later refill may follow its predicted BSC sequence if its entire
        // line is unchanged by every remaining accepted write beat.
        let read_after_store = store_available
            && self.external_owner.get() == Some(Processor::Master)
            && self.onchip[1].cached_batch_allowed()
            && self.cached_isolated_write_pending();
        let code = (passive.is_none() && (self.cached_reads_quiet() || read_after_store))
            .then_some(WramInstructions {
                low: &self.low,
                high: &self.high,
                bus: &self.onchip[0],
                blocked: self.cached_pending_write_bounds(),
            });
        #[cfg(test)]
        let allow_idle_division = self.cached_idle_division_reads;
        #[cfg(not(test))]
        let allow_idle_division = true;
        let idle_division = (allow_idle_division
            && passive.is_none()
            && poll.is_none()
            && !transfer_active
            && !sound_lookahead)
            .then_some(&self.onchip[0]);
        let cache = self.cache[0].borrow();
        let mut memory = Cached {
            cache: &cache,
            code,
            idle_division,
            division_read: Cell::new(false),
            fills: RefCell::default(),
            version_count: Cell::new(0),
            refill_count: Cell::new(0),
            bus_events: RefCell::new(Vec::new()),
            scalar_active: Cell::new(false),
            clock: Cell::new(master_start),
            lru: RefCell::new(cache.replacement_state()),
            retained: Cell::new(self.instruction_word[0].get()),
            epochs: Cell::new(0),
            end: Cell::new(end),
            fill_end: normal_end,
            store: Cell::new(None),
            store_ready,
            store_origin: self.main_clocks,
            write_bus: (store_window.is_some()
                && self.external_owner.get() == Some(Processor::Master)
                && self.onchip[1].cached_batch_allowed()
                && passive.is_none())
            .then_some(&self.onchip[0]),
            write_protocol: store_window.and_then(|w| w.1),
            idle_vdp1_vram: !self.vdp1.busy(),
            passive_checkpoints: &self.cached_passive_checkpoints,
            ram_stores: Vec::new(),
            write_pc: Cell::new(0),
            passive,
        };
        let Some(op) = initial
            .decoded_opcode()
            .or_else(|| memory.opcode(initial.state().pc))
        else {
            return Ok(None);
        };
        if (!accepted_opcode(op))
            || !(cached_operand(op, initial, &memory, store_available)
                || memory.passive.as_ref().is_some_and(|p| {
                    initial
                        .cached_load_address(op)
                        .is_some_and(|a| p.permits(a))
                }))
        {
            return Ok(None);
        }
        #[cfg(test)]
        let allow_peer_resident_stores = self.enable_resident_peer_wram_stores;
        #[cfg(not(test))]
        let allow_peer_resident_stores = true;
        *memory.fills.get_mut() = std::mem::take(&mut self.cached_fill_storage);
        *memory.bus_events.get_mut() = std::mem::take(&mut self.cached_bus_events);
        let mut probe_records = Vec::new();
        let origin = memory.snapshot(Some(Checkpoint::Entry));
        let mut points = Retirements {
            points: std::mem::take(&mut self.cached_retirement_points),
            ..Retirements::default()
        };
        debug_assert!(points.points.is_empty());
        let mut cpu = initial.clone();
        let mut ready = self.main_clocks;
        let mut retired_at = self.main_clocks;
        let mut retired = 0;
        #[cfg(any(test, feature = "kernel-experiment"))]
        let borrow_origin = self.cached_cycle_anchor_borrowed;
        #[cfg(not(any(test, feature = "kernel-experiment")))]
        let borrow_origin = true;
        #[cfg(any(test, feature = "kernel-experiment"))]
        if borrow_origin {
            self.cached_cycle_anchor_borrows += 1;
        }
        let mut anchor = Some(CycleAnchor {
            snapshot: (!borrow_origin).then(|| (initial.clone(), origin.clone())),
            pc: initial.state().pc,
            ready,
            retired_at,
            retired,
        });
        let mut cycle_attempts = 0;
        let mut skipped = 0;
        let mut store_pc = 0;
        let mut replay_cpu = false;
        let mut fast_replayed = false;
        let mut replay_key = None;
        let mut recorded_range = None;
        let mut solo_checkpoint: Option<Cpu> = None;
        let mut live_write_plan = None;
        #[cfg(any(test, feature = "kernel-experiment"))]
        let reversible_loads = self.reversible_cached_loads;
        #[cfg(not(any(test, feature = "kernel-experiment")))]
        let reversible_loads = true;
        #[cfg(test)]
        let enabled = self.cached_hirq_window_enabled;
        #[cfg(not(test))]
        let enabled = true;
        #[cfg(test)]
        let retain_instruction_words = self.hirq_window_resident_words;
        #[cfg(not(test))]
        let retain_instruction_words = true;
        #[cfg(test)]
        let mut hirq_window = hirq_window::Window::default();
        #[cfg(test)]
        let fold_regions = self.hirq_regional_folds;
        #[cfg(not(test))]
        let fold_regions = true;
        if enabled
            && memory.passive.as_ref().is_some_and(hirq_window::is_hirq)
            && self
                .loop_probe
                .as_ref()
                .is_none_or(|probe| !probe.observing)
        {
            let timestamps = track_retirements.then_some(&mut points.points);
            let learning = self
                .loop_probe
                .as_deref_mut()
                .filter(|probe| probe.replaying && probe.learning);
            let window = if retain_instruction_words {
                if fold_regions {
                    memory.execute_hirq_window::<true, true>(&mut cpu, count, timestamps, learning)
                } else {
                    memory.execute_hirq_window::<true, false>(&mut cpu, count, timestamps, learning)
                }
            } else {
                memory.execute_hirq_window::<false, false>(&mut cpu, count, timestamps, learning)
            };
            if window.retired != 0 {
                retired = window.retired;
                retired_at = window.at;
                ready = window.ready;
                if track_retirements {
                    points.last_reference = self.system_clock.deadline(
                        ((retired_at - self.main_clocks) as u32)
                            .saturating_sub(self.pending_main_clocks),
                    );
                }
            }
            #[cfg(test)]
            {
                hirq_window = window;
            }
        }
        while retired < count && memory.clock.get() < end {
            if retired == 0
                && let Some(probe) = &self.loop_probe
                && probe.replaying
                && let Some(data) = &probe.captured
            {
                // Reuse a store-bearing period only before the ordinary BSC
                // horizon, even if cache-only execution may cross refresh.
                let original_end = memory.end.get();
                let loop_end = original_end.min(normal_end);
                memory.end.set(loop_end);
                let mut last_reference = points.last_reference;
                if let Some(replayed) = memory.replay_loop(
                    data,
                    &cpu,
                    count - retired,
                    probe.diagnosing.then_some(&probe.mismatches),
                    (!checkpoint_sound && sound_lookahead).then_some(|at| {
                        let reference = self.system_clock.deadline(
                            ((at - self.main_clocks) as u32)
                                .saturating_sub(self.pending_main_clocks),
                        );
                        let allowed = reference.saturating_sub(last_reference) < 9;
                        if allowed {
                            last_reference = reference;
                        }
                        allowed
                    }),
                ) {
                    let replayed = {
                        let write_end = pending_write_end.unwrap_or(original_end);
                        let prepared = (write_end > loop_end
                            && !sound_lookahead
                            && matches!(poll, None | Some(PeerSchedule::Pending { .. })))
                        .then(|| {
                            self.prepare_live_write_runtime(
                                data,
                                super::transactions::live_write_probe::Opportunity {
                                    first: replayed.key.first,
                                    legacy_last: replayed.last,
                                    shift: replayed.key.shift,
                                    count,
                                    end: write_end,
                                },
                            )
                        })
                        .flatten();
                        if let Some(prepared) = prepared {
                            let first = &data.phases[replayed.key.first];
                            let last = &data.phases[prepared.last];
                            let mut cpu = last.cpu.clone();
                            cpu.rebase_loop_prefix(&first.cpu, initial, replayed.key.shift);
                            let ready = last.ready + replayed.key.shift;
                            memory.restore(origin.clone());
                            *memory.lru.get_mut() = prepared.lru;
                            memory.retained.set(last.retained);
                            memory.epochs.set(origin.epochs + last.epoch - first.epoch);
                            memory.end.set(write_end);
                            memory.clock.set(ready.min(write_end));
                            live_write_plan = Some(prepared.plan);
                            loop_replay::Replayed {
                                cpu,
                                ready,
                                at: last.at + replayed.key.shift,
                                retired: (prepared.last - replayed.key.first) as u32,
                                last: prepared.last,
                                key: loop_replay::ReplayKey {
                                    first: replayed.key.first,
                                    shift: replayed.key.shift,
                                    ways: prepared.ways,
                                },
                            }
                        } else {
                            replayed
                        }
                    };
                    #[cfg(any(test, feature = "kernel-experiment"))]
                    if readonly_refresh.is_some() {
                        probe.refresh_clamps.set(probe.refresh_clamps.get() + 1);
                    }
                    #[cfg(any(test, feature = "kernel-experiment"))]
                    if original_end > loop_end
                        && !sound_lookahead
                        && matches!(poll, Some(PeerSchedule::Pending { .. }))
                    {
                        self.observe_live_write_probe(
                            data,
                            super::transactions::live_write_probe::Opportunity {
                                first: replayed.key.first,
                                legacy_last: replayed.last,
                                shift: replayed.key.shift,
                                count,
                                end: original_end,
                            },
                        );
                    }
                    readonly_refresh = None;
                    end = loop_end;
                    if live_write_plan.is_some() {
                        end = pending_write_end.unwrap_or(original_end);
                    }
                    cpu = replayed.cpu;
                    ready = replayed.ready;
                    retired_at = replayed.at;
                    retired += replayed.retired;
                    if track_retirements {
                        let timeline = data.timeline.as_ref().expect("validated replay timeline");
                        recorded_range =
                            Some((replayed.key.first + 1, replayed.last, replayed.key.shift));
                        let clocks = &timeline.clocks[replayed.key.first + 1..=replayed.last];
                        points.last_reference = self.system_clock.deadline(
                            ((retired_at - self.main_clocks) as u32)
                                .saturating_sub(self.pending_main_clocks),
                        );
                        if checkpoint_sound && matches!(poll, Some(PeerSchedule::Pending { .. })) {
                            // Every positive retirement is eligible for this
                            // private peer. Reuse the ordinary no-checkpoint
                            // proof: each reference-clock gap is below nine.
                            let first_at = clocks[0] + replayed.key.shift;
                            let gap = if first_at >= self.main_clocks {
                                timeline
                                    .retirement_gap(replayed.key.first, replayed.last)
                                    .max(first_at - self.main_clocks)
                            } else {
                                // Retain the literal rule if an already elapsed
                                // retirement precedes the live board clock.
                                let mut previous = self.main_clocks;
                                let mut gap = 0;
                                for &at in clocks {
                                    let at = at + replayed.key.shift;
                                    if at > previous {
                                        gap = gap.max(at - previous);
                                        previous = at;
                                    }
                                }
                                gap
                            };
                            if gap != 0 && self.system_clock.reference_span_bound(gap as u32) < 9 {
                                checkpoint_sound = false;
                                probe.sound_elisions.set(probe.sound_elisions.get() + 1);
                            }
                        }
                    }
                    anchor = None;
                    fast_replayed = true;
                    replay_key = Some(replayed.key);
                    break;
                }
                memory.end.set(original_end);
            }
            let Some(op) = cpu
                .decoded_opcode()
                .or_else(|| memory.opcode(cpu.state().pc))
            else {
                break;
            };
            if let Some(probe) = &mut self.loop_probe
                && probe.replaying
                && probe.learning
            {
                probe.discover(cpu.state().pc, op);
            }
            if let Some(probe) = &mut self.loop_probe
                && probe.observing
            {
                probe.discover(cpu.state().pc, op);
                if probe.is_header(cpu.state().pc)
                    && memory.refill_count.get() == 0
                    && let Some(snapshot) = cache
                        .loop_probe_snapshot(*memory.lru.borrow(), |address| {
                            memory.fills.borrow().peek_touch::<16>(&cache, address)
                        })
                {
                    probe_records.push(super::loop_probe::Record {
                        ordinal: retired,
                        at: memory.clock.get(),
                        cpu: cpu.clone(),
                        cache: snapshot,
                        retained: memory.retained.get(),
                        stores: memory.ram_stores.len() as u64,
                        gaps: 0,
                    });
                }
            }
            let class = Cpu::cached_class(op);
            if readonly_refresh.is_some() && store_width(op).is_some() {
                if memory.clock.get() >= normal_end {
                    break;
                }
                // A store discovered before the original refresh horizon can
                // still use the existing mixed read/write path. Narrow both
                // CPU scheduling and bus planning before attempting its edge.
                readonly_refresh = None;
                end = normal_end;
                memory.end.set(end);
            }
            if anchor.as_ref().is_some_and(|a| retired - a.retired > 16) {
                anchor = Some(CycleAnchor {
                    snapshot: Some((cpu.clone(), memory.snapshot(Some(Checkpoint::Anchor)))),
                    pc: cpu.state().pc,
                    ready,
                    retired_at,
                    retired,
                });
            }
            if let Some(previous) = &anchor
                && previous.pc == cpu.state().pc
                && retired > previous.retired
            {
                let (prior_cpu, prior_local) = previous
                    .snapshot
                    .as_ref()
                    .map_or((initial, &origin), |(cpu, local)| (cpu, local));
                let instructions = retired - previous.retired;
                let dt = if instructions == 2
                    && op & 0xF0FF == 0x4010
                    && memory.opcode(cpu.state().pc + 2) == Some(0x8BFD)
                {
                    Some(op)
                } else if instructions == 2 && op == 0x8BFD {
                    memory
                        .opcode(cpu.state().pc.wrapping_sub(2))
                        .filter(|op| op & 0xF0FF == 0x4010)
                } else {
                    None
                };
                let countdown = dt.map(|op| ((op >> 8) & 15) as usize);
                let local = memory.snapshot(None);
                let period = local.clock - prior_local.clock;
                let stable_local = instructions <= 16
                    && period != 0
                    && local.write_len == prior_local.write_len
                    && local.fill_len == prior_local.fill_len
                    && local.bus_len == prior_local.bus_len
                    && local.lru == prior_local.lru
                    && local.retained == prior_local.retained
                    && local.division_read == prior_local.division_read
                    && memory.passive_repeats(prior_local, period)
                    && ready - previous.ready == period
                    && retired_at - previous.retired_at == period;
                if stable_local {
                    let counter_limit = countdown.map_or(u64::MAX, |register| {
                        u64::from(cpu.state().r[register].saturating_sub(1))
                    });
                    let mut repetitions = ((end - local.clock) / period)
                        .min(u64::from((count - retired) / instructions))
                        .min(counter_limit);
                    if sound_lookahead && !checkpoint_sound && repetitions != 0 {
                        let first = previous.retired as usize;
                        let last = retired as usize - 1;
                        let mut gap = points.at(first) + period - points.at(last);
                        for i in first + 1..=last {
                            gap = gap.max(points.at(i) - points.at(i - 1));
                        }
                        if self.system_clock.reference_span_bound(gap as u32) >= 9 {
                            repetitions = 0;
                        }
                    }
                    if repetitions != 0
                        && cpu.repeat_cached_cycle(prior_cpu, period, repetitions, countdown)
                    {
                        if countdown.is_none()
                            && memory.passive.is_none()
                            && let Some(probe) = &mut self.loop_probe
                        {
                            probe.note_short_cycle(previous.pc);
                        }
                        let clocks = period * repetitions;
                        memory.clock.set(memory.clock.get() + clocks);
                        memory.repeat_passive(prior_local, period, repetitions);
                        memory.epochs.set(
                            memory.epochs.get()
                                + (memory.epochs.get() - prior_local.epochs) * repetitions,
                        );
                        ready += clocks;
                        retired_at += clocks;
                        let extra = instructions * repetitions as u32;
                        retired += extra;
                        skipped += extra;
                        if track_retirements {
                            assert!(points.repeated.is_none());
                            points.repeated = Some((
                                points.points.len(),
                                instructions as usize,
                                period,
                                repetitions as usize,
                            ));
                            points.last_reference = self.system_clock.deadline(
                                ((points.last() - self.main_clocks) as u32)
                                    .saturating_sub(self.pending_main_clocks),
                            );
                        }
                        anchor = None;
                        if retired == count || memory.clock.get() == end {
                            break;
                        }
                    } else {
                        cycle_attempts += 1;
                        anchor = if cycle_attempts < 2 {
                            Some(CycleAnchor {
                                snapshot: Some((
                                    cpu.clone(),
                                    memory.snapshot(Some(Checkpoint::Anchor)),
                                )),
                                pc: cpu.state().pc,
                                ready,
                                retired_at,
                                retired,
                            })
                        } else {
                            None
                        };
                    }
                } else {
                    cycle_attempts += 1;
                    anchor = if cycle_attempts < 2 {
                        Some(CycleAnchor {
                            snapshot: Some((
                                cpu.clone(),
                                memory.snapshot(Some(Checkpoint::Anchor)),
                            )),
                            pc: cpu.state().pc,
                            ready,
                            retired_at,
                            retired,
                        })
                    } else {
                        None
                    };
                }
            }
            // A straight register sequence shares ALU semantics with step(),
            // but needs no per-instruction CPU/local snapshot or pipeline setup.
            let scalar_start = memory.clock.get();
            if class == CachedClass::Scalar
                && memory.passive.as_ref().is_none_or(|p| p.rom.is_none())
                && (checkpoint_sound
                    || !sound_lookahead
                    || self
                        .system_clock
                        .deadline(
                            ((scalar_start - self.main_clocks) as u32)
                                .saturating_sub(self.pending_main_clocks),
                        )
                        .saturating_sub(points.last_reference)
                        < 9)
            {
                memory.scalar_active.set(true);
                let scalar_count = cpu.cached_scalar_block(
                    &mut memory,
                    (count - retired).min((end - scalar_start) as u32),
                );
                memory.scalar_active.set(false);
                if scalar_count != 0 {
                    retired_at = scalar_start + u64::from(scalar_count) - 1;
                    ready = retired_at + 1;
                    memory.clock.set(ready);
                    retired += scalar_count;
                    if track_retirements {
                        points
                            .points
                            .extend((scalar_start..=retired_at).map(|at| Retirement { at }));
                        points.last_reference = self.system_clock.deadline(
                            ((retired_at - self.main_clocks) as u32)
                                .saturating_sub(self.pending_main_clocks),
                        );
                    }
                    continue;
                }
            }
            // Prepared register/load plans preserve retained WB/EX and legal
            // delay slots. Prove every actual operand and future IF hit before
            // executing a plan without full CPU/local rollback copies.
            if matches!(class, CachedClass::Scalar | CachedClass::Load)
                && memory.passive.as_ref().is_none_or(|p| p.rom.is_none())
                && let Some(plan) = cpu.prepare_cached_instruction(op, memory.clock.get())
            {
                let direct = plan
                    .operand
                    .is_some_and(|(address, _)| ordinary_memory(address))
                    && memory.passive.is_none()
                    && memory.store.get().is_none();
                let (future, at) = (plan.future, plan.at);
                #[cfg(test)]
                let loading = plan.operand.is_some();
                #[cfg(test)]
                let passive_load = plan
                    .operand
                    .is_some_and(|(address, _)| !ordinary_memory(address));
                #[cfg(test)]
                let slot = cpu.state().delay_target.is_some();
                let committed = if direct {
                    let reference = self.system_clock.deadline(
                        ((at - self.main_clocks) as u32).saturating_sub(self.pending_main_clocks),
                    );
                    (at <= memory.end.get()
                        && (checkpoint_sound
                            || !sound_lookahead
                            || reference.saturating_sub(points.last_reference) < 9)
                        && memory.retire_resident_load(&mut cpu, plan).is_some())
                    .then_some((at, reference))
                } else if let Some(at) = memory.prepared_retirement(&plan) {
                    let reference = self.system_clock.deadline(
                        ((at - self.main_clocks) as u32).saturating_sub(self.pending_main_clocks),
                    );
                    if ordinary_memory(future)
                        && (memory.retained.get().is_some_and(|(a, _)| a == future)
                            || memory.hit(future))
                        && at <= memory.end.get()
                        && (checkpoint_sound
                            || !sound_lookahead
                            || reference.saturating_sub(points.last_reference) < 9)
                    {
                        cpu.execute_cached_instruction(plan, &mut memory);
                        Some((at, reference))
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some((at, reference)) = committed {
                    #[cfg(test)]
                    {
                        if slot {
                            self.cached_prepared_slots += 1;
                        }
                        if loading {
                            self.cached_prepared_loads += 1;
                            self.cached_prepared_passive += u64::from(passive_load);
                        } else {
                            self.cached_wb_scalars += 1;
                        }
                    }
                    debug_assert_eq!(memory.clock.get(), at);
                    retired_at = at;
                    ready = (cpu.execution_clock().unwrap() + u64::from(cpu.last_clocks())).max(at);
                    memory.clock.set(ready.min(end));
                    retired += 1;
                    if track_retirements {
                        points.points.push(Retirement { at });
                        points.last_reference = reference;
                    }
                    continue;
                }
            }
            // Resident branches have a complete, infallible IF schedule. Prove
            // its endpoint and all cache hits before touching LRU/prefetch state,
            // so this path needs neither a local snapshot nor speculative replay.
            if class == CachedClass::Control
                && memory.passive.as_ref().is_none_or(|p| p.rom.is_none())
                && let Some(plan) = cpu.prepare_resident_control(memory.clock.get())
                && plan.at <= memory.end.get()
            {
                let at = plan.at;
                let reference = self.system_clock.deadline(
                    ((at - self.main_clocks) as u32).saturating_sub(self.pending_main_clocks),
                );
                if (checkpoint_sound
                    || !sound_lookahead
                    || reference.saturating_sub(points.last_reference) < 9)
                    && let Some(reads) = memory.resident_control_reads(&plan)
                {
                    memory.instruction_break(cpu.state().pc, false);
                    for touch in reads.touches.into_iter().flatten() {
                        touch.apply(&mut memory.lru.borrow_mut());
                    }
                    memory.retained.set(reads.retained);
                    cpu.retire_cached_control(plan.finish(reads.values));
                    #[cfg(test)]
                    {
                        self.cached_resident_branches += 1;
                    }
                    retired_at = at;
                    ready = (cpu.execution_clock().unwrap() + u64::from(cpu.last_clocks())).max(at);
                    memory.clock.set(ready.min(end));
                    retired += 1;
                    if track_retirements {
                        points.points.push(Retirement { at });
                        points.last_reference = reference;
                    }
                    continue;
                }
            }
            if poll.is_none()
                && class == CachedClass::Other
                && op >> 12 == 0
                && memory.passive.is_none()
                && ordinary_memory(cpu.state().pc)
            {
                let limit = if !sound_lookahead
                    && self
                        .loop_probe
                        .as_ref()
                        .is_none_or(|probe| !probe.observing)
                {
                    count - retired
                } else {
                    1
                };
                let prefix = memory.resident_multiplier_prefix(&mut cpu, op, limit, end, |at| {
                    if !sound_lookahead {
                        return true;
                    }
                    let reference = self.system_clock.deadline(
                        ((at - self.main_clocks) as u32).saturating_sub(self.pending_main_clocks),
                    );
                    if !checkpoint_sound && reference.saturating_sub(points.last_reference) >= 9 {
                        return false;
                    }
                    points.points.push(Retirement { at });
                    points.last_reference = reference;
                    true
                });
                if prefix.retired != 0 {
                    #[cfg(test)]
                    {
                        for (total, count) in self
                            .cached_resident_multiplier
                            .iter_mut()
                            .zip(prefix.shapes)
                        {
                            *total += count;
                        }
                        self.cached_resident_multiplier_prefix += u64::from(prefix.retired - 1);
                    }
                    retired_at = prefix.at;
                    ready = prefix.ready;
                    retired += prefix.retired;
                    continue;
                }
            }
            // These resident MOV.W/MOV.L stores use the saved IF and the
            // real staged WRAM write directly.
            if (op >> 12 == 1 || matches!(op & 0xF00F, 0x2001 | 0x2002 | 0x2005 | 0x2006))
                && (poll.is_none()
                    || (allow_peer_resident_stores
                        && matches!(poll, Some(PeerSchedule::Pending { .. }))))
                && !sound_lookahead
                && store_available
                && let Some(at) = memory.retire_resident_wram_store(&mut cpu, op)
            {
                #[cfg(test)]
                {
                    self.cached_resident_wram_stores += 1;
                    self.cached_peer_wram_stores += u64::from(poll.is_some());
                }
                retired_at = at;
                ready = (cpu.execution_clock().unwrap() + u64::from(cpu.last_clocks())).max(at);
                memory.clock.set(ready.min(end));
                retired += 1;
                if track_retirements {
                    points.points.push(Retirement { at });
                }
                continue;
            }
            // The reference interpreter supplies all remaining pipeline semantics.
            // Keep failed attempts' cache/prefetch/epoch changes private.
            // Scalar blocks and prepared plans have already proved their own
            // legal opcode, operands, real IFs and observer bounds. Only the
            // general replay path needs this broader admission check.
            if (!accepted_opcode(op))
                || !(cached_operand(op, &cpu, &memory, store_available)
                    || memory
                        .passive
                        .as_ref()
                        .is_some_and(|p| cpu.cached_load_address(op).is_some_and(|a| p.permits(a))))
            {
                break;
            }
            let before = memory.snapshot(Some(Checkpoint::Attempt));
            let started = before.clock;
            let instruction_pc = cpu.state().pc;
            let interrupt_mask = cpu.state().sr & 0xF0;
            let mut branch = None;
            if cpu.has_cached_control(op) {
                let Some(plan) = cpu.prepare_cached_control(&mut memory) else {
                    memory.restore(before);
                    break;
                };
                branch = Some(plan);
            } else {
                if poll.is_none() {
                    if let Some(checkpoint) = &mut solo_checkpoint {
                        checkpoint.clone_from(&cpu);
                    } else {
                        solo_checkpoint = Some(cpu.clone());
                    }
                }
                let reversible = (reversible_loads && poll.is_some() && class == CachedClass::Load)
                    .then(|| cpu.step_cached_reversible_load(&mut memory, op))
                    .flatten();
                let completed = if let Some(completed) = reversible {
                    #[cfg(any(test, feature = "kernel-experiment"))]
                    {
                        self.reversible_cached_load_counts[0] += 1;
                        self.reversible_cached_load_counts[1] += u64::from(!completed);
                    }
                    completed
                } else {
                    let instructions = cpu.state().instructions;
                    cpu.step_cached(&mut memory) && cpu.state().instructions == instructions + 1
                };
                if !completed {
                    if reversible.is_none() {
                        if let Some(checkpoint) = &solo_checkpoint {
                            cpu.clone_from(checkpoint);
                        } else {
                            replay_cpu = true;
                        }
                    }
                    memory.restore(before);
                    break;
                }
            }
            let at = memory.clock.get();
            if memory.refill_count.get() != 0 {
                end = memory.end.get();
                readonly_refresh = None;
            }
            checkpoint_sound |= sound_lookahead && memory.refill_count.get() != 0;
            if track_retirements {
                let reference = self.system_clock.deadline(
                    ((at - self.main_clocks) as u32).saturating_sub(self.pending_main_clocks),
                );
                if sound_lookahead
                    && !checkpoint_sound
                    && reference.saturating_sub(points.last_reference) >= 9
                {
                    if branch.is_none() {
                        if let Some(checkpoint) = &solo_checkpoint {
                            cpu.clone_from(checkpoint);
                        } else {
                            replay_cpu = true;
                        }
                    }
                    memory.restore(before);
                    break;
                }
                points.last_reference = reference;
            }
            if let Some(branch) = branch {
                cpu.retire_cached_control(branch);
            }
            retired_at = at;
            ready = (cpu.execution_clock().unwrap_or(started)
                + u64::from(cpu.last_clocks().max(1)))
            .max(memory.clock.get());
            if track_retirements {
                points.points.push(Retirement { at });
            }
            memory.clock.set(ready.min(end));
            retired += 1;
            if memory.store.get().is_some() {
                store_pc = instruction_pc;
                break;
            }
            if cpu.state().address_error_pending {
                break;
            }
            if cpu.state().sr & 0xF0 != interrupt_mask {
                break;
            }
        }
        if let Some((first, last, shift)) = recorded_range {
            // Borrow only after the ordinary-discovery loop is finished.
            // A successful replay breaks without changing its observation.
            let data = self.loop_probe.as_ref().unwrap().captured.as_ref().unwrap();
            let timeline = data.timeline.as_ref().unwrap();
            points.recorded = Some((&timeline.clocks[first..=last], shift));
        }
        let mut selected = points.aligned_prefix(retired as usize, self.main_clocks, poll);
        if live_write_plan.is_some() {
            // This first slice admits an arbitrary private-peer endpoint and
            // has no Sound lookahead, so the full positive prefix is retained.
            assert_eq!(
                selected, retired as usize,
                "live private WRAM endpoint shortened"
            );
        }
        if selected == 0 {
            points.recycle_into(&mut self.cached_retirement_points);
            self.cached_fill_storage = memory.fills.into_inner();
            self.cached_fill_storage.discard();
            recycle_bus_events(memory.bus_events.into_inner(), &mut self.cached_bus_events);
            return Ok(None);
        }
        if sound_lookahead {
            self.sound.main_ram_request(None);
            let desired = self.system_clock.deadline(
                ((points.at(selected - 1) - self.main_clocks) as u32)
                    .saturating_sub(self.pending_main_clocks),
            );
            // Independent SCSP work still executes. Before the existing lower
            // bound on the first possible control write/reset, lookahead cannot
            // force selection behind the requested CPU retirement endpoint.
            if checkpoint_sound && desired < self.sound.cached_cpu_deadline() {
                checkpoint_sound = false;
                #[cfg(test)]
                {
                    self.cached_sound_event_elisions +=
                        u64::from(desired > 0 && desired >= self.sound.clocks_to_event());
                }
            }
            // A control write/reset needs at least four 68000 clocks (nine
            // reference clocks) after lookahead stops. If usable master/peer
            // endpoints have smaller gaps, selection can always reach one at
            // or after advanced without crossing that write. No rollback copy
            // is needed, including a Retired peer and a non-recorded burst.
            if checkpoint_sound {
                let permits = |elapsed| poll.is_none_or(|peer| peer.permits(elapsed));
                let fits = points.fits_admissible_gap(
                    selected,
                    self.main_clocks,
                    permits,
                    u64::from(self.system_clock.main_span_limit(8)),
                );
                if fits {
                    checkpoint_sound = false;
                    #[cfg(any(test, feature = "kernel-experiment"))]
                    {
                        self.cached_sound_gap_elisions += 1;
                    }
                }
            }
            let (advanced, checkpoint) = if checkpoint_sound {
                let (advanced, checkpoint) = self
                    .sound
                    .cached_lookahead_checkpoint(desired)
                    .map_err(ScuError::from)
                    .map_err(crate::MachineError::Scu)?;
                (advanced, Some(checkpoint))
            } else {
                (
                    self.sound
                        .cached_lookahead(desired)
                        .map_err(ScuError::from)
                        .map_err(crate::MachineError::Scu)?,
                    None,
                )
            };
            let through =
                advanced.saturating_add(self.sound.cached_cpu_deadline().saturating_sub(1));
            let main_through = self.main_clocks
                + u64::from(self.pending_main_clocks)
                + u64::from(self.system_clock.preview(through));
            selected = points.aligned_prefix(
                points.through(main_through).min(selected),
                self.main_clocks,
                poll,
            );
            if selected == 0
                && let Some(checkpoint) = checkpoint
            {
                self.sound.restore_cached_lookahead(checkpoint);
                points.recycle_into(&mut self.cached_retirement_points);
                self.cached_fill_storage = memory.fills.into_inner();
                self.cached_fill_storage.discard();
                recycle_bus_events(memory.bus_events.into_inner(), &mut self.cached_bus_events);
                return Ok(None);
            }
            let selected_reference = self.system_clock.deadline(
                ((points.at(selected.saturating_sub(1)) - self.main_clocks) as u32)
                    .saturating_sub(self.pending_main_clocks),
            );
            assert!(
                selected > 0 && (selected_reference >= advanced || checkpoint.is_some()),
                "sound control write preceded the next cache-only retirement"
            );
            let restored = selected_reference < advanced;
            let remainder = if restored {
                self.sound
                    .restore_cached_lookahead(checkpoint.expect("long-read sound checkpoint"));
                selected_reference
            } else {
                selected_reference - advanced
            };
            if remainder != 0 || restored || !self.sound.cached_lookahead_settled() {
                self.sound
                    .advance(remainder)
                    .map_err(ScuError::from)
                    .map_err(crate::MachineError::Scu)?;
            }
        }
        if selected < retired as usize
            && let Some(key) = replay_key
        {
            (cpu, ready, retired_at) = memory.select_loop_prefix(
                self.loop_probe.as_ref().unwrap().captured.as_ref().unwrap(),
                key,
                initial,
                selected as u32,
            );
            retired = selected as u32;
            let probe = self.loop_probe.as_ref().unwrap();
            probe.shortened.set(probe.shortened.get() + 1);
        }
        if replay_cpu || selected < retired as usize {
            // Rebuild a rejected private-peer attempt or a shortened shared
            // prefix. Successful private-peer steps avoid per-instruction copies.
            // A retained cycle checkpoint already proves an earlier prefix.
            let first = if let Some(checkpoint) = &anchor
                && checkpoint.retired as usize <= selected
            {
                let (checkpoint_cpu, checkpoint_local) = checkpoint
                    .snapshot
                    .as_ref()
                    .map_or((initial, &origin), |(cpu, local)| (cpu, local));
                memory.restore(checkpoint_local.clone());
                cpu = checkpoint_cpu.clone();
                retired_at = checkpoint.retired_at;
                ready = checkpoint.ready;
                checkpoint.retired as usize
            } else {
                memory.restore(origin);
                cpu = initial.clone();
                0
            };
            #[cfg(any(test, feature = "kernel-experiment"))]
            {
                self.reversible_cached_load_counts[2] += (selected - first) as u64;
            }
            for _ in first..selected {
                let start = memory.clock.get();
                cpu.step(&mut memory)
                    .expect("prevalidated cache-only prefix");
                retired_at = memory.clock.get();
                ready = (cpu.execution_clock().unwrap_or(start)
                    + u64::from(cpu.last_clocks().max(1)))
                .max(retired_at);
                memory.clock.set(ready.min(end));
            }
            retired = selected as u32;
        }
        #[cfg(test)]
        {
            let mut distinct = 0;
            for (region, bounds) in hirq_window.folded_regions.into_iter().enumerate() {
                if let Some((first, last)) = bounds
                    && retired > first
                {
                    self.hirq_regional_fold_counts[region] += u64::from(retired.min(last) - first);
                    distinct += 1;
                }
            }
            self.hirq_regional_fold_counts[3] += u64::from(distinct >= 2);
        }
        #[cfg(test)]
        if hirq_window.retired != 0 && retired != 0 {
            self.cached_hirq_window_counts[0] += 1;
            self.cached_hirq_window_counts[1] += u64::from(retired.min(hirq_window.retired));
            self.cached_hirq_window_counts[3] +=
                u64::from(matches!(poll, Some(PeerSchedule::Pending { .. })));
            if retired >= hirq_window.retired {
                self.cached_hirq_window_counts[2] += u64::from(hirq_window.loads);
                self.cached_hirq_window_counts[4] += u64::from(hirq_window.reused_fetches);
            }
        }
        let endpoint_issues = if matches!(poll, Some(PeerSchedule::Pending { .. })) {
            let clock = points.at(selected - 1);
            let mut first = selected - 1;
            while first > 0 && points.at(first - 1) == clock {
                first -= 1;
            }
            (selected - first) as u32
        } else {
            1
        };
        points.recycle_into(&mut self.cached_retirement_points);
        let store = memory.store.get();
        if let Some(entry) = entry {
            #[cfg(test)]
            if used_hint {
                let beats = memory.passive.as_ref().unwrap().sequence.borrow().bsc.beats;
                self.hirq_early_entry_counts[2] += u64::from(beats != 0);
                self.hirq_early_entry_counts[3] += beats;
            }
            // Learn only from a committed resident prefix with no external
            // penalty or observer crossing. The next entry remains a hint;
            // every actual opcode, operand and completion is proved afresh.
            if !was_passive
                && !used_hint
                && retired <= 16
                && retired_at <= normal_end
                && !transfer_active
                && store.is_none()
                && memory.version_count.get() == 0
                && memory.ram_stores.is_empty()
                && !memory.division_read.get()
                && let Some(address) = hirq_entry::next_word(&cpu, ready)
                && entry.starts_readonly_prefix()
            {
                self.hirq_early_entries[entry.slot()] = Some(hirq_entry::Hint { entry, address });
                #[cfg(test)]
                {
                    self.hirq_early_entry_counts[0] += 1;
                }
            }
        }
        let probe_eligible = memory.passive.is_none()
            && !memory.division_read.get()
            && memory.refill_count.get() == 0
            && store.is_none()
            && memory
                .ram_stores
                .iter()
                .all(|s| work_ram(Bus::physical(s.store.address)));
        let probe_stores = memory.ram_stores.len() as u64;
        let (mut local, ram_plan, mut fills) = memory.into_parts(&mut self.cached_bus_events);
        debug_assert!(store.is_none() || (ram_plan.is_none() && fills.read_count() == 0));
        drop(cache);
        self.instruction_word[0].set(local.retained);
        self.onchip[0].count_cached_instructions(local.epochs);
        // Display acquisition and silent sound microcycles cannot observe
        // cached CPU registers or cache hits. The ordinary board scheduler
        // still executes every such edge, including all memory acquisitions.
        let live_reference = if let Some(plan) = live_write_plan {
            debug_assert!(ram_plan.is_none() && store.is_none() && local.reads.is_none());
            Some(self.commit_live_write_plan(plan, retired_at))
        } else {
            None
        };
        #[cfg(any(test, feature = "kernel-experiment"))]
        if neutral_cd_span.is_some()
            && retired_at - self.main_clocks > u64::from(self.bus_main_deadline())
        {
            self.cached_neutral_cd_write_crossings += 1;
        }
        let reference = if let Some(reference) = live_reference {
            reference
        } else if let Some(plan) = ram_plan {
            self.commit_ram_plan(plan, retired_at, sound_lookahead, transfer_active)
        } else if let Some(store) = store {
            self.commit_planned_store(
                store,
                store_pc,
                retired_at,
                sound_lookahead,
                transfer_active,
                local.reads.take().filter(|read| read.bsc.beats != 0),
            )
        } else if local.reads.as_ref().is_some_and(|read| {
            read.refresh
                .as_ref()
                .is_some_and(|refresh| retired_at >= refresh.start())
        }) {
            self.commit_hirq_refresh(local.reads.take().unwrap(), retired_at, sound_lookahead)
        } else if readonly_refresh.is_some() {
            self.advance_readonly_refresh_clocks(
                (retired_at - self.main_clocks) as u32,
                sound_lookahead,
            )
        } else {
            self.advance_isolated_clocks(
                (retired_at - self.main_clocks) as u32,
                sound_lookahead,
                transfer_active,
            )
        }
        .map_err(crate::MachineError::Scu)?;
        if let Some(reads) = local.reads
            && reads.bsc.beats != 0
        {
            #[cfg(test)]
            {
                self.cached_read_beats += reads.bsc.beats;
            }
            self.commit_cached_read_sequence(reads.bsc, reads.abus.as_ref());
        }
        #[cfg(test)]
        {
            self.cached_code_fills += fills.read_count() as u64;
        }
        if local.division_read {
            self.onchip[0].commit_cached_division_read();
        }
        fills.commit(self.cache[0].get_mut());
        self.cached_fill_storage = fills;
        self.cache[0].get_mut().commit_replacement_state(local.lru);
        #[cfg(test)]
        {
            self.cached_cycle_skipped += u64::from(skipped);
        }
        #[cfg(not(test))]
        let _ = skipped;
        if let Some(probe) = &mut self.loop_probe {
            if fast_replayed {
                #[cfg(any(test, feature = "kernel-experiment"))]
                probe
                    .longest_replay
                    .set(probe.longest_replay.get().max(retired));
                probe
                    .replayed
                    .set(probe.replayed.get() + u64::from(retired));
            }
            probe.commit(
                probe_records,
                initial.state().instructions,
                cpu.state().instructions,
                retired,
                probe_stores,
                probe_eligible,
            );
        }
        Ok(Some(CachedBatch {
            cpu,
            ready,
            reference,
            retired,
            endpoint_issues,
        }))
    }
    fn publish_ram_store<const N: usize>(&mut self, store: PlannedStore, mut bytes: [u8; N]) {
        self.cache[0].get_mut().written(store.address, bytes);
        if self.onchip[0].external_little_endian(Bus::physical(store.address)) {
            bytes.reverse();
        }
        self.write(store.address, bytes)
            .expect("validated isolated store");
    }
    fn commit_ram_plan(
        &mut self,
        mut plan: RamPlan,
        retired_at: u64,
        sound_advanced: bool,
        transfer_active: bool,
    ) -> Result<u64, ScuError> {
        let last = plan.stores.pop().expect("nonempty WRAM plan");
        let prefix = self.advance_isolated_clocks(
            (last.store.at - self.main_clocks) as u32,
            sound_advanced,
            transfer_active,
        )?;
        // Prior single-entry writes have drained before the last acceptance.
        // No admitted observer can read WRAM during this isolated interval.
        // VDP1 command/texture RAM joins this set only while drawing is idle;
        // blanking/CPU-visible events end the burst before drawing can start.
        // Cache hits and retained IF consumed the private ordered overlay.
        for ram in plan.stores {
            let store = ram.store;
            match store.width {
                1 => self.publish_ram_store(store, [store.value as u8]),
                2 => self.publish_ram_store(store, (store.value as u16).to_be_bytes()),
                _ => self.publish_ram_store(store, store.value.to_be_bytes()),
            }
            #[cfg(test)]
            {
                self.cached_stores += 1;
            }
        }
        self.commit_cached_read_sequence(plan.before_last, None);
        self.commit_planned_store(last.store, last.pc, retired_at, sound_advanced, false, None)
            .map(|reference| prefix + reference)
    }
    fn issue_planned_store(&mut self, store: PlannedStore, pc: u32) -> Result<(), BusError> {
        let mut memory = self.cached_store_memory(
            Processor::Master,
            pc,
            store.address,
            store.width,
            store.value,
        );
        match store.width {
            1 => memory.write8(store.address, store.value as u8),
            2 => memory.write16(store.address, store.value as u16),
            _ => memory.write32(store.address, store.value),
        }
    }
    fn commit_planned_store(
        &mut self,
        store: PlannedStore,
        pc: u32,
        retired_at: u64,
        sound_advanced: bool,
        transfer_active: bool,
        earlier_read: Option<PassiveSequence>,
    ) -> Result<u64, ScuError> {
        assert!(retired_at > store.at);
        let mut reference = self.advance_isolated_clocks(
            (store.at - self.main_clocks) as u32,
            sound_advanced,
            transfer_active,
        )?;
        if let Some(read) = earlier_read {
            // The passive CD word occupied the same bus before the WRAM
            // write. Publish its BSC and A-bus phases before accepting the
            // store, so its wait uses the real address turnaround.
            debug_assert!(read.refresh.is_none() && read.bsc.beats == 1 && read.abus.is_some());
            #[cfg(test)]
            {
                self.cached_read_beats += read.bsc.beats;
            }
            self.commit_cached_read_sequence(read.bsc, read.abus.as_ref());
        }
        let physical = Self::physical(store.address);
        let wram = [LOW_WRAM, HIGH_WRAM].into_iter().any(|base| {
            physical >= base && physical + store.width as u32 <= base + WRAM_SIZE as u32
        });
        if wram && self.cached_reads_quiet() {
            // All peer/DMA/refresh/interrupt and raster events are outside
            // this admitted interval. WRAM has no display or sound reader.
            // Keep each bus acceptance/publication at its absolute edge,
            // then advance the independent devices once over the same span.
            let origin = self.main_clocks;
            assert_eq!(self.issue_planned_store(store, pc), Err(BusError::Pending));
            self.grant_bus_transaction();
            self.main_clocks += 1;
            self.advance_bus_transaction()?;
            assert_eq!(self.issue_planned_store(store, pc), Ok(()));
            let mut tail = (retired_at - self.main_clocks) as u32;
            while tail != 0 {
                self.grant_cached_transaction();
                let delta = tail.min(self.bus_main_deadline().max(1));
                self.main_clocks += u64::from(delta);
                self.advance_bus_transaction()?;
                tail -= delta;
            }
            self.finish_cpu_transaction(Processor::Master);
            reference += self.advance_isolated_segment::<true>(
                (retired_at - origin) as u32,
                sound_advanced,
                false,
            )?;
            #[cfg(test)]
            {
                self.cached_stores += 1;
            }
            return Ok(reference);
        }
        // Reuse the actual acceptance, endian/width splitting, cache update,
        // external owner and buffered publication protocol. Only the cached
        // instruction header avoids the replay journal.
        assert_eq!(self.issue_planned_store(store, pc), Err(BusError::Pending));
        self.grant_bus_transaction();
        reference += self.advance_isolated_clocks(1, sound_advanced, true)?;
        assert_eq!(self.issue_planned_store(store, pc), Ok(()));
        let mut tail = (retired_at - store.at - 1) as u32;
        while tail != 0 {
            self.grant_cached_transaction();
            let delta = tail.min(self.bus_main_deadline().max(1));
            reference += self.advance_isolated_clocks(delta, sound_advanced, true)?;
            tail -= delta;
        }
        self.finish_cpu_transaction(Processor::Master);
        #[cfg(test)]
        {
            self.cached_stores += 1;
        }
        Ok(reference)
    }
}

#[cfg(test)]
#[path = "cached_tests.rs"]
mod tests;

impl Bus {
    pub(crate) fn cached_private_master_candidate(&self, initial: &Cpu) -> bool {
        initial.decoded_opcode().is_some_and(accepted_opcode)
            && ordinary_memory(initial.state().pc)
            && self.onchip[0].cached_batch_allowed()
            && !self.scu.dma_pending()
            && self.cpu_dma_errors.iter().all(|&error| !error)
            && initial.state().status == CpuStatus::Running
            && !initial.state().address_error_pending
            && self.cache[0].borrow().control() & 1 != 0
    }
}

#[cfg(any(test, feature = "kernel-experiment"))]
impl Bus {
    /// Physical WRAM requests/publications and BSC bus aging already ran at
    /// their actual edges. Advance independent devices over the same interval,
    /// preserving the final bus busy/gap state rather than aging it twice.
    pub(crate) fn kernel_catchup_wram(&mut self, main: u32) -> Result<u64, ScuError> {
        let clocks = self.onchip.each_ref().map(|chip| chip.kernel_bus_clock());
        let result = self.advance_isolated_segment::<true>(main, false, false);
        for (chip, clock) in self.onchip.iter().zip(clocks) {
            chip.restore_kernel_bus_clock(clock);
        }
        result
    }
}

#[cfg(test)]
mod sound_gap_tests {
    use super::*;
    #[test]
    fn bounded_sound_gap_matches_literal_scan_at_every_prefix() {
        let clocks = [97, 100, 101, 108, 108, 111, 117, 125, 126, 150];
        let recorded = Retirements {
            recorded: Some((&clocks, 4)),
            ..Retirements::default()
        };
        let ordinary = Retirements {
            points: clocks.into_iter().map(|at| Retirement { at }).collect(),
            ..Retirements::default()
        };
        let repeated = Retirements {
            points: [100, 102, 102, 107, 130, 131]
                .into_iter()
                .map(|at| Retirement { at })
                .collect(),
            repeated: Some((4, 3, 7, 2)),
            ..Retirements::default()
        };
        for points in [&recorded, &ordinary, &repeated] {
            for origin in 96..=108 {
                for limit in 0..=points.len() {
                    for divisor in 1..=8 {
                        let permits = |elapsed| elapsed % divisor <= 1 && elapsed != 0;
                        for budget in 0..=16 {
                            assert_eq!(
                                points.fits_admissible_gap(limit, origin, permits, budget),
                                points.admissible_gap(limit, origin, permits) <= budget,
                                "bounded sound gap lost the literal prefix"
                            );
                        }
                    }
                }
            }
        }
        for pal in [false, true] {
            for fast in [false, true] {
                let mut pll = crate::timing::SystemClock::default();
                pll.set_pal(pal);
                pll.select(fast);
                for gap in 0..32 {
                    assert_eq!(
                        gap <= pll.main_span_limit(8),
                        pll.reference_span_bound(gap) < 9
                    );
                }
            }
        }
    }

    #[test]
    fn sound_gaps_include_origin_and_only_peer_admissible_endpoints() {
        let points = Retirements {
            points: (1..=32).map(|at| Retirement { at: 100 + at }).collect(),
            ..Retirements::default()
        };
        assert_eq!(points.admissible_gap(32, 100, |_| true), 1);
        assert_eq!(
            points.admissible_gap(32, 100, |elapsed| elapsed % 16 == 0),
            16
        );
        assert_eq!(
            points.admissible_gap(32, 100, |elapsed| elapsed == 9 || elapsed == 10),
            9
        );
        assert_eq!(
            points.admissible_gap(32, 100, |elapsed| elapsed == 8 || elapsed == 16),
            8
        );
        let late = Retirements {
            points: vec![Retirement { at: 120 }, Retirement { at: 121 }],
            ..Retirements::default()
        };
        assert_eq!(late.admissible_gap(2, 100, |_| true), 20);
    }
}
