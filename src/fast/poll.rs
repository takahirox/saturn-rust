//! Counted polling loops in lean playback.
//!
//! Guest code waits for a device with a loop that reads a status register,
//! tests it and counts towards a time-out. Devices do not change within a
//! slice, so every iteration a slice still holds reads the same values,
//! takes the same path and differs only in the counter. Such iterations are
//! applied without executing them: the counter, the instruction and clock
//! counts and the CPU's time advance exactly as if each had run, and the
//! loop's own instructions run again from the first iteration whose counter
//! test would change, or whose closing branch the slice does not reach.
//!
//! A loop is learned from one executed iteration, traced instruction by
//! instruction. The trace accepts only instructions whose effects it can
//! account for, so that the counter is known to reach nothing but its own
//! increment and comparisons. A comparison is recorded as an exit, with
//! the result it had, if a branch reads it or if it decides the T that an
//! iteration ends with.
use super::LoopHead;
use crate::bus::{CpuBus, Memory};
use crate::cpu::Cpu;

/// Longest traced iteration, in instructions.
const PATH: usize = 48;
const T: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Compare {
    Eq,
    Hs,
    Ge,
    Hi,
    Gt,
}

/// A comparison of the counter, `offset` after the loop head, with a value
/// that does not change between iterations.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Test {
    compare: Compare,
    /// The counter is the comparison's Rn.
    first: bool,
    other: u32,
    offset: u32,
}
impl Test {
    fn holds(&self, counter: u32) -> bool {
        let value = counter.wrapping_add(self.offset);
        let (n, m) = if self.first {
            (value, self.other)
        } else {
            (self.other, value)
        };
        match self.compare {
            Compare::Eq => n == m,
            Compare::Hs => n >= m,
            Compare::Ge => n as i32 >= m as i32,
            Compare::Hi => n > m,
            Compare::Gt => n as i32 > m as i32,
        }
    }
}

/// What the T bit holds while tracing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flag {
    /// Left by the previous iteration.
    Unknown,
    /// Set from values that repeat every iteration.
    Repeats,
    Counted(Test),
}

enum Uses {
    Keeps,
    Sets,
    Reads,
    Branches,
}

/// Registers an accepted instruction reads and writes, its use of T and
/// the memory operand it loads.
struct Shape {
    reads: u16,
    writes: u16,
    flag: Uses,
    load: Option<(u32, u32)>,
}

fn shape(opcode: u16, cpu: &Cpu) -> Option<Shape> {
    let s = cpu.state();
    let (n, m) = (opcode >> 8 & 15, opcode >> 4 & 15);
    let (rn, rm) = (1u16 << n, 1u16 << m);
    let source = s.r[usize::from(m)];
    let low = u32::from(opcode & 0xFF);
    let nibble = u32::from(opcode & 15);
    let shape = |reads, writes, flag, load| {
        Some(Shape {
            reads,
            writes,
            flag,
            load,
        })
    };
    // A literal's address in a delay slot is the branch target's.
    let literal = s.delay_target.is_none();
    match opcode >> 12 {
        0x0 => match opcode & 0xF {
            0x9 if opcode == 0x0009 => shape(0, 0, Uses::Keeps, None),
            0x8 if matches!(opcode, 0x0008 | 0x0018) => shape(0, 0, Uses::Sets, None),
            0x9 if opcode & 0xF0FF == 0x0029 => shape(0, rn, Uses::Reads, None),
            0xB if opcode == 0x000B => shape(0, 0, Uses::Keeps, None),
            0xC..=0xE => shape(
                1 | rm,
                rn,
                Uses::Keeps,
                Some((s.r[0].wrapping_add(source), 1 << (opcode & 3))),
            ),
            _ => None,
        },
        0x2 => match opcode & 0xF {
            0x8 | 0xC => shape(rn | rm, 0, Uses::Sets, None),
            0x9 | 0xA | 0xB | 0xD => shape(rn | rm, rn, Uses::Keeps, None),
            _ => None,
        },
        0x3 => match opcode & 0xF {
            0x0 | 0x2 | 0x3 | 0x6 | 0x7 => shape(rn | rm, 0, Uses::Sets, None),
            0x8 | 0xC => shape(rn | rm, rn, Uses::Keeps, None),
            _ => None,
        },
        0x4 => match opcode & 0xFF {
            0x10 | 0x00 | 0x01 | 0x20 | 0x21 | 0x04 | 0x05 => shape(rn, rn, Uses::Sets, None),
            0x15 | 0x11 => shape(rn, 0, Uses::Sets, None),
            0x24 | 0x25 => shape(rn, rn, Uses::Reads, None),
            0x08 | 0x09 | 0x18 | 0x19 | 0x28 | 0x29 => shape(rn, rn, Uses::Keeps, None),
            0x0B | 0x2B => shape(rn, 0, Uses::Keeps, None),
            _ => None,
        },
        0x5 => shape(
            rm,
            rn,
            Uses::Keeps,
            Some((source.wrapping_add(nibble * 4), 4)),
        ),
        0x6 => match opcode & 0xF {
            0x0..=0x2 => shape(rm, rn, Uses::Keeps, Some((source, 1 << (opcode & 3)))),
            0x3 | 0x7 | 0x8 | 0x9 | 0xB..=0xF => shape(rm, rn, Uses::Keeps, None),
            _ => None,
        },
        0x7 | 0xE => shape(
            if opcode >> 12 == 7 { rn } else { 0 },
            rn,
            Uses::Keeps,
            None,
        ),
        0x8 => match opcode >> 8 & 15 {
            0x4 => shape(rm, 1, Uses::Keeps, Some((source.wrapping_add(nibble), 1))),
            0x5 => shape(
                rm,
                1,
                Uses::Keeps,
                Some((source.wrapping_add(nibble * 2), 2)),
            ),
            0x8 => shape(1, 0, Uses::Sets, None),
            0x9 | 0xB | 0xD | 0xF => shape(0, 0, Uses::Branches, None),
            _ => None,
        },
        0x9 if literal => shape(
            0,
            rn,
            Uses::Keeps,
            Some((s.pc.wrapping_add(4 + low * 2), 2)),
        ),
        0xA | 0xB => shape(0, 0, Uses::Keeps, None),
        0xC => match opcode >> 8 & 15 {
            width @ 0x4..=0x6 => shape(
                0,
                1,
                Uses::Keeps,
                Some((s.gbr.wrapping_add(low << (width & 3)), 1 << (width & 3))),
            ),
            0x7 if literal => shape(0, 1, Uses::Keeps, None),
            0x8 => shape(1, 0, Uses::Sets, None),
            0x9..=0xB => shape(1, 1, Uses::Keeps, None),
            _ => None,
        },
        0xD if literal => shape(
            0,
            rn,
            Uses::Keeps,
            Some(((s.pc & !3).wrapping_add(4 + low * 4), 4)),
        ),
        _ => None,
    }
}

/// What decides an iteration's clocks at its head: the states of the
/// closing branch, whose delay is still to be charged and can include a
/// line lean playback did not hold, then the bus state. The last three
/// entries belong to the device bus, which a loop that reads only memory
/// does not use.
type Timing = [u32; 11];
/// A bus's last access and its clocks, as `CpuBus::poll_held` gives them.
type Held = [Option<([u32; 4], u32)>; 2];

fn timing(bus: &CpuBus, states: u32, device: bool) -> Timing {
    let mut timing = [0; 11];
    timing[0] = states;
    timing[1..].copy_from_slice(&bus.poll_timing());
    if !device {
        timing[8..].fill(0);
    }
    timing
}
/// A trace that could not account for an instruction counts as this many
/// failed ones; a loop head is not traced again after `REFUSED`.
const UNSUPPORTED: u8 = 4;
const REFUSED: u8 = 8;
/// Heads in a row a known loop may stand unsettled before it is traced
/// again. Until a trace replaces it, it stays known and is applied only
/// at a head where it is settled.
const UNSETTLED: u8 = 3;

/// One iteration being executed from a loop head whose previous iteration
/// changed a single register.
pub(super) struct Trace {
    start: LoopHead,
    counter: usize,
    delta: u32,
    /// Main clock at the head, the previous iteration's length and the
    /// slice end: an iteration that spans slices saw two device states.
    at: u64,
    period: u64,
    end: u64,
    instructions: u64,
    clocks: u64,
    accesses: u64,
    /// The last access on the CPU's bus and on the A-bus at the start.
    held: Held,
    timing: Timing,
    device: bool,
    /// Registers read before the iteration wrote them, and those written.
    /// Bits 16 and 17 stand for PR and GBR.
    live: u32,
    written: u32,
    offset: u32,
    flag: Flag,
    path: Vec<(u32, u16)>,
    loads: Vec<(u32, u32, u32)>,
    exits: Vec<(Test, bool)>,
}

impl Trace {
    /// Account for the instruction at `pc` before it executes.
    fn observe(&mut self, cpu: &Cpu, bus: &CpuBus, pc: u32) -> bool {
        let Some(opcode) = bus.lean_fetch(pc) else {
            return false;
        };
        if self.path.len() == PATH {
            return false;
        }
        self.path.push((pc, opcode));
        let s = cpu.state();
        let (n, m) = (usize::from(opcode >> 8 & 15), usize::from(opcode >> 4 & 15));
        let c = self.counter;
        let immediate = opcode as u8 as i8 as u32;
        let test = |compare, first, other, offset| {
            Flag::Counted(Test {
                compare,
                first,
                other,
                offset,
            })
        };
        // The counter's own forms.
        if n == c && opcode >> 12 == 7 {
            self.offset = self.offset.wrapping_add(immediate);
            return true;
        }
        if n == c && opcode & 0xF0FF == 0x4010 {
            self.offset = self.offset.wrapping_sub(1);
            self.flag = test(Compare::Eq, true, 0, self.offset);
            return true;
        }
        if n == c && opcode & 0xF0FF == 0x4015 {
            self.flag = test(Compare::Gt, true, 0, self.offset);
            return true;
        }
        if n == c && opcode & 0xF0FF == 0x4011 {
            self.flag = test(Compare::Ge, true, 0, self.offset);
            return true;
        }
        if opcode >> 12 == 3 && (n == c) != (m == c) {
            let compare = match opcode & 15 {
                0 => Compare::Eq,
                2 => Compare::Hs,
                3 => Compare::Ge,
                6 => Compare::Hi,
                7 => Compare::Gt,
                _ => return false,
            };
            let other = if n == c { m } else { n };
            self.live |= (1 << other) & !self.written;
            self.flag = test(compare, n == c, s.r[other], self.offset);
            return true;
        }
        if opcode & 0xF00F == 0x2008 && n == c && m == c {
            self.flag = test(Compare::Eq, true, 0, self.offset);
            return true;
        }
        if opcode & 0xFF00 == 0x8800 && c == 0 {
            self.flag = test(Compare::Eq, true, immediate, self.offset);
            return true;
        }
        let Some(shape) = shape(opcode, cpu) else {
            return false;
        };
        if (shape.reads | shape.writes) & (1 << c) != 0 {
            return false;
        }
        // RTS reads PR, which a call writes; a GBR operand reads GBR.
        let special = match opcode {
            0x000B => (1 << 16, 0),
            _ if opcode >> 12 == 0xB || opcode & 0xF0FF == 0x400B => (0, 1 << 16),
            _ if matches!(opcode >> 8, 0xC4..=0xC6) => (1 << 17, 0),
            _ => (0, 0),
        };
        self.live |= (u32::from(shape.reads) | special.0) & !self.written;
        self.written |= u32::from(shape.writes) | special.1;
        match shape.flag {
            Uses::Keeps => (),
            Uses::Sets => self.flag = Flag::Repeats,
            Uses::Reads if self.flag == Flag::Repeats => (),
            Uses::Reads => return false,
            Uses::Branches => match self.flag {
                Flag::Unknown => return false,
                Flag::Repeats => (),
                Flag::Counted(test) => {
                    let value = s.sr & T != 0;
                    if test.holds(s.r[c].wrapping_sub(self.offset)) != value {
                        return false;
                    }
                    self.exits.push((test, value));
                }
            },
        }
        if let Some((address, width)) = shape.load {
            let Some((value, device)) = bus.poll_peek(address, width) else {
                return false;
            };
            self.device |= device;
            self.loads.push((address, width, value));
        }
        true
    }

    /// The traced iteration returned to its head at `now`.
    fn finish(
        &self,
        head: &LoopHead,
        cpu: &Cpu,
        bus: &CpuBus,
        states: u32,
        now: u64,
        end: u64,
    ) -> Option<Loop> {
        let main = now.checked_sub(self.at)?;
        let held = bus.poll_held();
        let mut busy = [None; 2];
        for bus in 0..2 {
            if held[bus] != self.held[bus] {
                // A refresh or a configuration write forgets the access.
                let (access, after) = held[bus]?;
                let before = self.held[bus].map_or(0, |(_, busy)| busy);
                busy[bus] = Some((access, after.checked_sub(before)?));
            }
        }
        // A reset replaces the CPU and its counts.
        let instructions = cpu.state().instructions.checked_sub(self.instructions)?;
        let clocks = cpu.retired_clocks().checked_sub(self.clocks)?;
        // If the last instruction to set T compares the counter, T at the
        // head is its result: iterations are the traced one only while it
        // gives what it gave, whether or not a branch reads it.
        let mut exits = self.exits.clone();
        if let Flag::Counted(test) = self.flag {
            exits.push((test, head.sr & T != 0));
        }
        let mut start = self.timing;
        if !self.device {
            start[8..].fill(0);
        }
        (self.start.pc == head.pc
            && self.end == end
            && head.writes == self.start.writes
            && changed(&self.start, head) == Some((self.counter, self.delta))
            && self.offset == self.delta
            && main == self.period
            && main != 0
            && instructions == self.path.len() as u64
            && timing(bus, states, self.device) == start)
            .then(|| Loop {
                start: self.start,
                counter: self.counter,
                delta: self.delta,
                main,
                instructions,
                clocks,
                accesses: bus.poll_accesses() - self.accesses,
                busy,
                timing: start,
                device: self.device,
                touched: self.live | self.written,
                path: self.path.clone(),
                loads: self.loads.clone(),
                exits,
            })
    }
}

/// The one register in which two heads of the same loop differ, and by
/// how much.
fn changed(from: &LoopHead, to: &LoopHead) -> Option<(usize, u32)> {
    if (from.pc, from.sr, from.gbr, from.pr, from.mach, from.macl)
        != (to.pc, to.sr, to.gbr, to.pr, to.mach, to.macl)
    {
        return None;
    }
    let mut differing = (0..16).filter(|&i| from.r[i] != to.r[i]);
    let counter = differing.next()?;
    differing
        .next()
        .is_none()
        .then(|| (counter, to.r[counter].wrapping_sub(from.r[counter])))
}

/// A verified iteration of a counted polling loop.
struct Loop {
    start: LoopHead,
    counter: usize,
    delta: u32,
    /// Main clocks, instructions, SH-2 clocks and uncached reads of one
    /// iteration.
    main: u64,
    instructions: u64,
    clocks: u64,
    accesses: u64,
    /// For the CPU's bus and the A-bus, if the iteration uses it: its
    /// last access there, and the clocks an iteration adds to the time
    /// the bus stays occupied, which only advancing the devices takes off.
    busy: Held,
    timing: Timing,
    device: bool,
    /// Registers an iteration reads or writes, other than the counter;
    /// bits 16 and 17 stand for PR and GBR. The others keep their values.
    touched: u32,
    path: Vec<(u32, u16)>,
    loads: Vec<(u32, u32, u32)>,
    exits: Vec<(Test, bool)>,
}

impl Loop {
    /// The CPU stands at this loop's head with SR and the registers,
    /// instructions and operands of an iteration as they were when it was
    /// traced, so each further iteration leaves them so: an iteration
    /// ends with the T it began with, either untouched or set from values
    /// that repeat or from a counter comparison kept among the exits. No
    /// accepted instruction reads MACH or MACL.
    fn stands(&self, head: &LoopHead, bus: &CpuBus) -> bool {
        let start = &self.start;
        start.sr == head.sr
            && (0..16).all(|i| self.touched & (1 << i) == 0 || start.r[i] == head.r[i])
            && (self.touched & (1 << 16) == 0 || start.pr == head.pr)
            && (self.touched & (1 << 17) == 0 || start.gbr == head.gbr)
            && self
                .path
                .iter()
                .all(|&(pc, opcode)| bus.lean_fetch(pc) == Some(opcode))
            && self.loads.iter().all(|&(address, width, value)| {
                bus.poll_peek(address, width).map(|read| read.0) == Some(value)
            })
    }
    /// The next iteration takes the traced iteration's clocks: the bus is
    /// as that left it and lean playback holds every line it touches. A
    /// device update or an interrupt handler leaves it otherwise until one
    /// iteration has executed.
    fn settled(&self, bus: &CpuBus, states: u32) -> bool {
        timing(bus, states, self.device) == self.timing
            && self.path.iter().all(|&(pc, _)| bus.poll_warm(pc))
            && self
                .loads
                .iter()
                .all(|&(address, ..)| address >> 29 != 0 || bus.poll_warm(address))
    }

    /// Iterations from `counter` at `now` that take the traced path and
    /// whose closing branch issues before `end`.
    fn iterations(&self, counter: u32, now: u64, end: u64) -> u64 {
        let fit = end.saturating_sub(now + 1) / self.main;
        (0..fit)
            .find(|&k| {
                let counter = counter.wrapping_add(self.delta.wrapping_mul(k as u32));
                self.exits
                    .iter()
                    .any(|(test, value)| test.holds(counter) != *value)
            })
            .unwrap_or(fit)
    }
}

/// One CPU's counted polling loop, while it is known or being learned.
#[derive(Default)]
pub(super) struct Poll {
    known: Option<Box<Loop>>,
    /// The iteration being traced, if `tracing`; its buffers are kept.
    trace: Option<Box<Trace>>,
    tracing: bool,
    /// Main clock and slice end of the last loop head seen.
    at: u64,
    end: u64,
    /// The loop head whose traces last failed, and how often.
    failed: (u32, u8),
    /// Heads in a row at which the known loop's clocks were not settled.
    unsettled: u8,
}

impl Poll {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
    pub(super) fn tracing(&self) -> bool {
        self.tracing
    }
    /// A loop with its head at `pc` is known.
    pub(super) fn knows(&self, pc: u32) -> bool {
        self.known
            .as_ref()
            .is_some_and(|known| known.start.pc == pc)
    }
    fn fail(&mut self, weight: u8) {
        self.tracing = false;
        if let Some(trace) = &self.trace {
            let pc = trace.start.pc;
            let failures = if self.failed.0 == pc {
                self.failed.1
            } else {
                0
            };
            self.failed = (pc, failures.saturating_add(weight));
        }
    }
    /// Account for the instruction at `pc` before the lean tier executes
    /// it. Returns whether the trace continues.
    #[inline(never)]
    pub(super) fn observe(&mut self, cpu: &Cpu, bus: &CpuBus, pc: u32) -> bool {
        if self
            .trace
            .as_mut()
            .is_some_and(|trace| !trace.observe(cpu, bus, pc))
        {
            self.fail(UNSUPPORTED);
        }
        self.tracing
    }
    /// An instruction left the lean tier: an iteration is no longer the
    /// traced one.
    #[inline(never)]
    pub(super) fn decline(&mut self) {
        if self.tracing {
            self.fail(UNSUPPORTED);
        }
    }

    /// The CPU branched back to `head` at `time`, after the loop head
    /// `previous`, with an instruction of `states` whose delay is not yet
    /// in `time`. Returns the iterations applied without executing them.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    pub(super) fn arrive(
        &mut self,
        cpu: &mut Cpu,
        bus: &CpuBus,
        previous: Option<&LoopHead>,
        head: &LoopHead,
        states: u32,
        time: &mut u64,
        end: u64,
    ) -> u64 {
        let now = *time;
        if self.tracing {
            let known = self
                .trace
                .as_ref()
                .and_then(|trace| trace.finish(head, cpu, bus, states, now, end));
            if known.is_some() {
                self.tracing = false;
                self.failed = (head.pc, 0);
                self.unsettled = 0;
                self.known = known.map(Box::new);
            } else {
                self.fail(1);
            }
        }
        let previous_at = (self.at, self.end);
        (self.at, self.end) = (now, end);
        if let Some(known) = &self.known
            && known.start.pc == head.pc
            && known.stands(head, bus)
        {
            // Unsettled for good, or standing on other values: the loop
            // is traced again below and replaces this one.
            let settled = known.settled(bus, states);
            self.unsettled = if settled {
                0
            } else {
                self.unsettled.saturating_add(1)
            };
            if !settled && self.unsettled < UNSETTLED {
                return 0;
            }
            if settled {
                let count = known.iterations(head.r[known.counter], now, end);
                if count != 0 {
                    cpu.repeat_poll_iterations(
                        known.counter,
                        known.delta.wrapping_mul(count as u32),
                        known.instructions * count,
                        known.clocks * count,
                    );
                    bus.poll_account(count, known.instructions, known.accesses, known.busy);
                    *time += known.main * count;
                    self.at = *time;
                }
                return count;
            }
        }
        if let Some(previous) = previous
            && previous.writes == head.writes
            && previous_at.1 == end
            && self.failed != (head.pc, self.failed.1.max(REFUSED))
            && let Some((counter, delta)) = changed(previous, head)
        {
            let trace = self.trace.get_or_insert_with(|| {
                Box::new(Trace {
                    start: *head,
                    counter: 0,
                    delta: 0,
                    at: 0,
                    period: 0,
                    end: 0,
                    instructions: 0,
                    clocks: 0,
                    accesses: 0,
                    held: [None; 2],
                    timing: Timing::default(),
                    device: false,
                    live: 0,
                    written: 0,
                    offset: 0,
                    flag: Flag::Unknown,
                    path: Vec::with_capacity(PATH),
                    loads: Vec::new(),
                    exits: Vec::new(),
                })
            });
            trace.start = *head;
            (trace.counter, trace.delta) = (counter, delta);
            (trace.at, trace.period, trace.end) = (now, now - previous_at.0, end);
            trace.instructions = cpu.state().instructions;
            trace.clocks = cpu.retired_clocks();
            trace.accesses = bus.poll_accesses();
            trace.held = bus.poll_held();
            trace.timing = timing(bus, states, true);
            (trace.device, trace.offset, trace.flag) = (false, 0, Flag::Unknown);
            (trace.live, trace.written) = (0, 0);
            trace.path.clear();
            trace.loads.clear();
            trace.exits.clear();
            self.tracing = true;
        }
        0
    }
}
