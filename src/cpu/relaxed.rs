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
    Branch, Cpu, CpuStatus, T, commit_mac, commit_mov_load, scalar, set_special, special, timing,
};
use crate::bus::Memory;

/// Operand addresses are checked to be RAM or BIOS before any effect.
const READ: &str = "RAM, BIOS and cache reads cannot fail";

enum Operation {
    Scalar(scalar::Kind),
    Load(u32, u32),
    Store {
        address: u32,
        width: u32,
        value: u32,
    },
    Branch(Branch),
    /// Register multiply, CLRMAC or STS MACH/MACL.
    Multiply,
    /// MAC.W/MAC.L: operand width and the Rn and Rm operand addresses.
    Mac(u32, u32, u32),
    /// LDS.L @Rm+, PR.
    LoadPr(u32),
    /// STC/STS to Rn and LDC/LDS from Rm, except SR and the MAC registers.
    System,
}

/// Ordinary MOV stores: address, width and source value, before execution.
fn store(opcode: u16, s: &super::CpuState) -> Option<(u32, u32, u32)> {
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

impl Cpu {
    /// Retire one instruction directly, returning its execution states, or
    /// decline with no side effect. The caller has checked that no break
    /// comparison is armed or pending.
    #[inline]
    pub(crate) fn step_relaxed(&mut self, bus: &mut impl Memory) -> Option<u32> {
        let s = &self.state;
        if s.status != CpuStatus::Running || s.address_error_pending {
            return None;
        }
        let pc = s.pc;
        if pc & 1 != 0 {
            return None;
        }
        let (opcode, fetch) = bus.relaxed_peek_fetch(pc)?;
        let instruction = timing::instruction(opcode);
        let control = instruction.control_flags();
        if control & timing::REWRITES_PC != 0 && s.delay_target.is_some() {
            // Slot-illegal instruction: the ordinary step raises it.
            return None;
        }
        let aligned = |address: u32, width: u32, write| {
            address & (width - 1) == 0 && bus.relaxed_memory(address, write)
        };
        let operation = if let Some(kind) = instruction.prepared_scalar() {
            Operation::Scalar(kind)
        } else if let Some((address, width)) = instruction.prepared_load(opcode, s) {
            if !aligned(address, width, false) {
                return None;
            }
            Operation::Load(address, width)
        } else if let Some((address, width, value)) = store(opcode, s) {
            if !aligned(address, width, true) {
                return None;
            }
            Operation::Store {
                address,
                width,
                value,
            }
        } else if opcode & 0xF0FF == 0x4026 {
            let address = s.r[usize::from(opcode >> 8 & 15)];
            if !aligned(address, 4, false) {
                return None;
            }
            Operation::LoadPr(address)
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
        } else if opcode != 0x002B
            && control & timing::REWRITES_PC != 0
            && let Some(branch) = Branch::decode(opcode, s)
        {
            Operation::Branch(branch)
        } else {
            return None;
        };
        bus.relaxed_commit_fetch(pc, fetch)
            .expect("RAM, BIOS and cache fetches cannot fail");
        // The unscheduled step's issue bookkeeping (no bus clock).
        let states = instruction.states(self.state.sr & T != 0);
        self.load_pipeline.issue_overlap = 0;
        let ex = self.load_pipeline.issue_clock(self.multiplier.clock);
        let interlock = self.load_pipeline.issue_instruction(instruction);
        self.last_clocks = states + interlock;
        self.execution_clock = None;
        // Multiplier unit without a bus clock: the stall before its result.
        let multiplier = matches!(operation, Operation::Multiply | Operation::Mac(..))
            .then(|| {
                let successor = self.state.delay_target.unwrap_or(pc.wrapping_add(2));
                let now = ex + u64::from(interlock);
                let (access, split) = self.multiplier.access(opcode, successor, now, false)?;
                self.last_clocks += split;
                Some(access)
            })
            .flatten();
        let s = &mut self.state;
        let mut sequential = pc.wrapping_add(2);
        let mut next_branch = None;
        let mut direct = false;
        let mut inhibit = false;
        let mut memory = false;
        match operation {
            Operation::Scalar(kind) => scalar::execute(kind, opcode, s),
            Operation::Load(address, width) => {
                let value = match width {
                    1 => bus.relaxed_read(address, 1).expect(READ) as i8 as u32,
                    2 => bus.relaxed_read(address, 2).expect(READ) as i16 as u32,
                    _ => bus.relaxed_read(address, 4).expect(READ),
                };
                commit_mov_load(s, opcode, value);
                memory = true;
            }
            Operation::Store {
                address,
                width,
                value,
            } => {
                bus.relaxed_write(address, width, value)
                    .expect("RAM writes cannot fail");
                if opcode & 0xF004 == 0x2004 || opcode & 0xF0FF == 0x4022 {
                    s.r[usize::from(opcode >> 8 & 15)] = address;
                }
                inhibit = opcode & 0xF0FF == 0x4022;
                memory = true;
            }
            Operation::LoadPr(address) => {
                let value = bus.relaxed_read(address, 4).expect(READ);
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
                    let value = Memory::relaxed_read(bus, address, width).expect(READ);
                    if width == 2 {
                        i64::from(value as i16)
                    } else {
                        i64::from(value as i32)
                    }
                };
                let a = read(bus, first);
                let b = read(bus, second);
                commit_mac(s, opcode, width, [a, b]);
            }
            Operation::Branch(branch) => {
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
        }
        if memory {
            // MovAccess without fetch slots: MA ends two clocks after EX.
            self.load_pipeline.load_split(false);
            self.load_pipeline.retain_ex(ex + u64::from(interlock) + 1);
        }
        if direct || next_branch.is_some() {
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
        if let Some(access) = multiplier {
            self.last_clocks += self
                .multiplier
                .finish_at(access, None, &mut self.load_pipeline);
        }
        self.multiplier.clock += u64::from(self.last_clocks);
        Some(self.last_clocks)
    }
}
