//! Relaxed playback's direct instruction tier.
//!
//! Relaxed playback issues CPU accesses functionally, so the unscheduled
//! step already has no bus clock. It still runs the exact interpreter's
//! pipeline machinery for every instruction. This tier retires the common
//! instructions (register operations, branches and MOV loads/stores of RAM
//! or BIOS) with the same fetch, cache and memory accesses, architectural
//! results, load-pipeline and multiplier bookkeeping and execution states.
//! Anything else, including device and on-chip accesses, exceptions and SR
//! updates, is declined before any side effect, for the ordinary step.

use super::{
    Branch, Cpu, CpuError, CpuStatus, T, commit_mac, commit_mov_load, scalar, set_special, special,
    timing,
};
use crate::bus::Memory;

/// Operand addresses are checked to be RAM or BIOS before any effect.
const READ: &str = "RAM, BIOS and cache reads cannot fail";

enum Operation {
    /// Address, width and whether the operand is outside RAM and BIOS.
    Load(u32, u32, bool),
    Store {
        address: u32,
        width: u32,
        value: u32,
        device: bool,
    },
    /// Register multiply, CLRMAC or STS MACH/MACL.
    Multiply,
    /// MAC.W/MAC.L: operand width and the Rn and Rm operand addresses.
    Mac(u32, u32, u32),
    /// LDS.L @Rm+, PR.
    LoadPr(u32, bool),
    /// STC/STS to Rn and LDC/LDS from Rm, except SR and the MAC registers.
    System,
}

/// Ordinary MOV stores: address, width and source value, before execution.
#[inline(always)]
pub(super) fn store(opcode: u16, s: &super::CpuState) -> Option<(u32, u32, u32)> {
    let n = usize::from(opcode >> 8 & 15);
    let m = usize::from(opcode >> 4 & 15);
    let width = 1 << (opcode & 3);
    let disp = u32::from(opcode & 15);
    let imm = u32::from(opcode as u8);
    Some(match opcode >> 12 {
        2 if matches!(opcode & 15, 0..=2) => (s.r[n], width, s.r[m]),
        // Predecrement stores latch the source before updating Rn.
        2 if matches!(opcode & 15, 4..=6) => (s.r[n].wrapping_sub(width), width, s.r[m]),
        0 if matches!(opcode & 15, 4..=6) => (s.r[n].wrapping_add(s.r[0]), width, s.r[m]),
        1 => (s.r[n].wrapping_add(disp * 4), 4, s.r[m]),
        8 if matches!(opcode >> 8 & 15, 0 | 1) => {
            let width = 1 << (opcode >> 8 & 1);
            (s.r[m].wrapping_add(disp * width), width, s.r[0])
        }
        0xC if matches!(opcode >> 8 & 15, 0..=2) => {
            let width = 1 << (opcode >> 8 & 3);
            (s.gbr.wrapping_add(imm * width), width, s.r[0])
        }
        // STS.L PR, @-Rn.
        4 if opcode & 0xFF == 0x22 => (s.r[n].wrapping_sub(4), 4, s.pr),
        _ => return None,
    })
}

/// A device or on-chip operand, through the ordinary memory operations.
/// Kept out of the step: few instructions reach it, and the run loop is
/// faster in Wasm without the bus paths inlined into it.
#[cold]
#[inline(never)]
fn device_read(
    bus: &mut impl Memory,
    address: u32,
    width: u32,
) -> Result<u32, crate::bus::BusError> {
    match width {
        1 => Memory::read8(bus, address).map(u32::from),
        2 => Memory::read16(bus, address).map(u32::from),
        _ => Memory::read32(bus, address),
    }
}
#[cold]
#[inline(never)]
fn device_write(
    bus: &mut impl Memory,
    address: u32,
    width: u32,
    value: u32,
) -> Result<(), crate::bus::BusError> {
    match width {
        1 => bus.write8(address, value as u8),
        2 => bus.write16(address, value as u16),
        _ => bus.write32(address, value),
    }
}

impl Cpu {
    /// SH-2 clocks retired so far, for relaxed playback's idle loops.
    pub(crate) fn retired_clocks(&self) -> u64 {
        self.multiplier.clock
    }
    /// Repeat the counters of one idle-loop iteration that retired
    /// `instructions` in `clocks` SH-2 clocks without changing any register,
    /// memory or cache state.
    pub(crate) fn repeat_idle_iteration(&mut self, instructions: u64, clocks: u64) {
        self.state.instructions += instructions;
        self.multiplier.clock += clocks;
        self.load_pipeline.shift_clock(clocks);
    }

    /// Apply iterations of a counted polling loop that change one register
    /// by `step` in total and retire `instructions` in `clocks` SH-2 clocks.
    pub(crate) fn repeat_poll_iterations(
        &mut self,
        register: usize,
        step: u32,
        instructions: u64,
        clocks: u64,
    ) {
        self.state.r[register] = self.state.r[register].wrapping_add(step);
        self.repeat_idle_iteration(instructions, clocks);
    }

    /// Retire one instruction directly, returning its execution states and
    /// whether it accessed a device or on-chip register, or decline with no
    /// side effect. A device access fails as in the ordinary step. The caller
    /// has checked that no break is pending and no comparison observes
    /// instruction fetches; an operand an armed comparison can meet
    /// declines.
    #[inline(always)]
    pub(crate) fn step_relaxed(
        &mut self,
        bus: &mut impl Memory,
    ) -> Option<Result<(u32, bool), CpuError>> {
        self.step_tier::<false>(bus)
    }
    /// Lean playback: as `step_relaxed`, with architectural results only.
    /// RAM and BIOS are read and written directly, and an instruction takes
    /// its execution states: no cache, prefetch, bus beat, load-use or
    /// multiplier timing. The caller called `enter_lean` after any ordinary
    /// step.
    #[inline(always)]
    pub(crate) fn step_lean(
        &mut self,
        bus: &mut impl Memory,
    ) -> Option<Result<(u32, bool), CpuError>> {
        self.step_tier::<true>(bus)
    }
    /// Drop the prefetch state an ordinary step left: lean steps keep none.
    pub(crate) fn enter_lean(&mut self, bus: &mut impl Memory) {
        bus.lean_enter();
        self.fetch.clear();
    }
    #[inline(always)]
    fn step_tier<const LEAN: bool>(
        &mut self,
        bus: &mut impl Memory,
    ) -> Option<Result<(u32, bool), CpuError>> {
        let s = &self.state;
        if !matches!(s.status, CpuStatus::Running) || s.address_error_pending {
            return None;
        }
        let pc = s.pc;
        if pc & 1 != 0 {
            return None;
        }
        let (opcode, fetch) = if LEAN {
            (bus.lean_fetch(pc)?, None)
        } else {
            let (opcode, fetch) = bus.relaxed_peek_fetch(pc)?;
            (opcode, Some(fetch))
        };
        let instruction = timing::instruction(opcode);
        let control = instruction.control_flags();
        if control & timing::REWRITES_PC != 0 && s.delay_target.is_some() {
            // Slot-illegal instruction: the ordinary step raises it.
            return None;
        }
        // Register-only ALU operations and branches need neither operand
        // routing nor multiplier issue. Keep the same fetch, interlock and
        // redirect boundaries as instructions that use those paths.
        if let Some(kind) = instruction.prepared_scalar() {
            self.issue_relaxed::<LEAN>(bus, fetch, instruction);
            scalar::execute(kind, opcode, &mut self.state);
            self.retire_relaxed::<LEAN>(bus, opcode, None, false);
            self.multiplier.clock += u64::from(self.last_clocks);
            return Some(Ok((self.last_clocks, false)));
        }
        if control & timing::REWRITES_PC != 0 {
            if opcode == 0x002B {
                return None;
            }
            let branch = Branch::decode(opcode, s)?;
            self.issue_relaxed::<LEAN>(bus, fetch, instruction);
            self.retire_relaxed::<LEAN>(bus, opcode, Some(branch), false);
            self.multiplier.clock += u64::from(self.last_clocks);
            return Some(Ok((self.last_clocks, false)));
        }
        let aligned = |address: u32, width: u32, write| {
            address & (width - 1) == 0
                && bus.relaxed_memory(address, write)
                && !bus.relaxed_watched(address, write)
        };
        // A MOV operand outside RAM and BIOS goes through the ordinary
        // memory operations. Operands the ordinary step latches as address
        // errors, and the SDRAM mode register, decline.
        let route = |address: u32, width: u32, store: Option<u32>, pc_relative| {
            let write = store.is_some();
            if address & (width - 1) != 0 || bus.relaxed_watched(address, write) {
                return None;
            }
            if bus.relaxed_memory(address, write) {
                return Some(false);
            }
            if bus.relaxed_hold(address, width, write, store.unwrap_or(0)) {
                return None;
            }
            let invalid = (address >= 0xFFFF_FF00 && width == 1)
                || ((0xFFFF_FE00..0xFFFF_FF00).contains(&address) && width == 4)
                || (pc_relative && matches!(address >> 29, 2 | 3 | 7))
                || (0xFFFF_8000..0xFFFF_C000).contains(&address);
            (!invalid).then_some(true)
        };
        let operation = if let Some((address, width)) = instruction.prepared_load(opcode, s) {
            let pc_relative = matches!(opcode >> 12, 9 | 0xD);
            Operation::Load(address, width, route(address, width, None, pc_relative)?)
        } else if let Some((address, width, value)) = store(opcode, s) {
            Operation::Store {
                address,
                width,
                value,
                device: route(address, width, Some(value), false)?,
            }
        } else if opcode & 0xF0FF == 0x4026 {
            let address = s.r[usize::from(opcode >> 8 & 15)];
            Operation::LoadPr(address, route(address, 4, None, false)?)
        } else if matches!(opcode & 0xF0FF, 0x0002 | 0x0012 | 0x0022 | 0x002A)
            || matches!(opcode & 0xF0FF, 0x401E | 0x402E | 0x402A)
        {
            Operation::System
        } else if opcode == 0x0028
            || matches!(opcode & 0xF00F, 0x0007 | 0x200E | 0x200F | 0x3005 | 0x300D)
            || matches!(opcode & 0xF0FF, 0x000A | 0x001A)
        {
            Operation::Multiply
        } else if matches!(opcode & 0xF00F, 0x000F | 0x400F) {
            let width = if opcode & 0x4000 == 0 { 4 } else { 2 };
            let n = usize::from(opcode >> 8 & 15);
            let m = usize::from(opcode >> 4 & 15);
            // Rn is read and incremented first, including when n == m.
            let first = s.r[n];
            let second = s.r[m].wrapping_add(if n == m { width } else { 0 });
            if !aligned(first, width, false) || !aligned(second, width, false) {
                return None;
            }
            Operation::Mac(width, first, second)
        } else {
            return None;
        };
        let (ex, interlock) = self.issue_relaxed::<LEAN>(bus, fetch, instruction);
        // Multiplier unit without a bus clock: the stall before its result.
        if !LEAN && matches!(operation, Operation::Multiply | Operation::Mac(..)) {
            self.last_clocks += self
                .multiplier
                .issue_relaxed(opcode, ex + u64::from(self.last_clocks) + 1);
        }
        let s = &mut self.state;
        let mut inhibit = false;
        let mut memory = false;
        let mut device = false;
        let fault = |s: &mut super::CpuState, source| {
            let error = CpuError::Bus { pc, source }.with_instruction(opcode);
            s.status = CpuStatus::Faulted(error.clone());
            Some(Err(error))
        };
        let read = |bus: &mut _, address, width, outside: bool| {
            if !outside {
                return Ok(if LEAN {
                    Memory::lean_read(bus, address, width)
                } else {
                    Memory::relaxed_read(bus, address, width).expect(READ)
                });
            }
            device_read(bus, address, width)
        };
        match operation {
            Operation::Load(address, width, outside) => {
                let value = match read(bus, address, width, outside) {
                    Ok(value) => value,
                    Err(source) => return fault(s, source),
                };
                let value = match width {
                    1 => value as i8 as u32,
                    2 => value as i16 as u32,
                    _ => value,
                };
                commit_mov_load(s, opcode, value);
                memory = true;
                device = outside;
            }
            Operation::Store {
                address,
                width,
                value,
                device: outside,
            } => {
                if outside {
                    if let Err(source) = device_write(bus, address, width, value) {
                        return fault(s, source);
                    }
                } else if LEAN {
                    bus.lean_write(address, width, value);
                } else {
                    bus.relaxed_write(address, width, value)
                        .expect("RAM writes cannot fail");
                }
                if opcode & 0xF004 == 0x2004 || opcode & 0xF0FF == 0x4022 {
                    s.r[usize::from(opcode >> 8 & 15)] = address;
                }
                inhibit = opcode & 0xF0FF == 0x4022;
                memory = true;
                device = outside;
            }
            Operation::LoadPr(address, outside) => {
                let value = match read(bus, address, 4, outside) {
                    Ok(value) => value,
                    Err(source) => return fault(s, source),
                };
                device = outside;
                let n = usize::from(opcode >> 8 & 15);
                s.r[n] = s.r[n].wrapping_add(4);
                s.pr = value;
                inhibit = true;
                memory = true;
            }
            Operation::System => {
                let n = usize::from(opcode >> 8 & 15);
                if opcode >> 12 == 0 {
                    s.r[n] = special(s, opcode & 15 == 2, opcode >> 4 & 3);
                } else {
                    set_special(s, opcode & 15 == 14, opcode >> 4 & 3, s.r[n]);
                }
                inhibit = true;
            }
            Operation::Multiply => {
                let n = usize::from(opcode >> 8 & 15);
                let m = usize::from(opcode >> 4 & 15);
                match opcode & 0xF00F {
                    0x0007 => s.macl = s.r[n].wrapping_mul(s.r[m]),
                    0x200E => s.macl = (s.r[n] & 0xFFFF) * (s.r[m] & 0xFFFF),
                    0x200F => {
                        s.macl = (s.r[n] as i16 as i32).wrapping_mul(s.r[m] as i16 as i32) as u32
                    }
                    0x3005 => s.set_accumulator(s.r[n] as u64 * s.r[m] as u64),
                    0x300D => {
                        s.set_accumulator((s.r[n] as i32 as i64 * s.r[m] as i32 as i64) as u64)
                    }
                    _ if opcode == 0x0028 => {
                        s.mach = 0;
                        s.macl = 0;
                    }
                    _ => {
                        // STS MACH/MACL, Rn (as the ordinary step's STS).
                        s.r[n] = special(s, false, opcode >> 4 & 3);
                        inhibit = true;
                    }
                }
            }
            Operation::Mac(width, first, second) => {
                let read = |bus: &mut _, address| {
                    let value = if LEAN {
                        Memory::lean_read(bus, address, width)
                    } else {
                        Memory::relaxed_read(bus, address, width).expect(READ)
                    };
                    if width == 2 {
                        i64::from(value as i16)
                    } else {
                        i64::from(value as i32)
                    }
                };
                let values = if !LEAN
                    && width == 4
                    && let Some(pair) = bus.relaxed_mac_pair(first, second)
                {
                    pair
                } else {
                    [read(bus, first), read(bus, second)]
                };
                commit_mac(s, opcode, width, values);
            }
        }
        if memory && LEAN {
            // One clock stands for the cache misses, bus beats and load-use
            // stalls that lean playback does not model, so guest code runs
            // near its hardware pace.
            self.last_clocks += 1 + bus.lean_penalty();
        }
        if memory && !LEAN {
            // MovAccess without fetch slots: MA ends two clocks after EX.
            self.load_pipeline.load_split(false);
            self.load_pipeline.retain_ex(ex + u64::from(interlock) + 1);
        }
        self.retire_relaxed::<LEAN>(bus, opcode, None, inhibit);
        self.multiplier.clock += u64::from(self.last_clocks);
        if device {
            // As the ordinary step after retirement: a device read of the
            // last-written UBC register activates queued break conditions,
            // which can match this instruction.
            bus.instruction_break(pc, true);
        }
        Some(Ok((self.last_clocks, device)))
    }

    #[inline(always)]
    fn issue_relaxed<const LEAN: bool>(
        &mut self,
        bus: &mut impl Memory,
        fetch: Option<crate::bus::RelaxedFetch>,
        instruction: timing::Instruction,
    ) -> (u64, u32) {
        if let Some(fetch) = fetch {
            bus.relaxed_commit_fetch(self.state.pc, fetch)
                .expect("RAM, BIOS and cache fetches cannot fail");
        }
        bus.relaxed_issue();
        if LEAN {
            self.last_clocks =
                instruction.states(self.state.sr & T != 0) + bus.lean_cold(self.state.pc);
            self.execution_clock = None;
            return (0, 0);
        }
        // The unscheduled step's issue bookkeeping (no bus clock).
        let states = instruction.states(self.state.sr & T != 0);
        self.load_pipeline.issue_overlap = 0;
        let ex = self.load_pipeline.issue_clock(self.multiplier.clock);
        let interlock = self.load_pipeline.issue_instruction(instruction);
        self.last_clocks = states + interlock;
        self.execution_clock = None;

        (ex, interlock)
    }

    #[inline(always)]
    fn retire_relaxed<const LEAN: bool>(
        &mut self,
        bus: &impl Memory,
        opcode: u16,
        branch: Option<Branch>,
        mut inhibit: bool,
    ) {
        let s = &mut self.state;
        let pc = s.pc;
        let mut sequential = pc.wrapping_add(2);
        let mut next_branch = None;
        let mut direct = false;
        if let Some(branch) = branch {
            if branch.link {
                s.pr = pc.wrapping_add(4);
            }
            inhibit = branch.inhibit;
            if let Some(target) = branch.target {
                if branch.delayed {
                    next_branch = Some(target);
                } else {
                    sequential = target;
                    direct = true;
                }
            }
        }
        if LEAN {
            // No prefetch state exists between lean steps.
        } else if direct || next_branch.is_some() {
            // As the unscheduled redirect, which clears the IF pipeline.
            bus.sh2_discard_prefetch();
            self.fetch.clear();
        } else if s.delay_target.is_some() {
            bus.sh2_discard_prefetch();
        }
        s.pc = s.delay_target.take().unwrap_or(sequential);
        s.delay_target = next_branch;
        s.instructions += 1;
        self.interrupt_inhibited = inhibit;
        self.address_error_inhibited =
            next_branch.is_some() || matches!(opcode & 0xFF00, 0x8D00 | 0x8F00);
    }
}
