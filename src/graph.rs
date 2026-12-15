//! Private SH-2 region compiler experiment. Only active during relaxed
//! playback. CPU and bus borrows remain scoped to a synchronous Wasm call.
//! The compiler Worker receives copied instruction metadata and layout
//! constants. It has no access to live memory or the host function table.
//! No dynamic code or guest data is persisted.
use super::*;
use crate::bus::{CpuBus, Memory};
const SIZE: usize = 32768;
#[derive(Default)]
pub(super) struct Graph {
    map: Vec<[u32; 2]>,
    history: Vec<u16>,
    pub stats: [u32; 12],
    unavailable: bool,
    pub(super) interpret_only: bool,
    previous: Option<(u64, u64)>,
    resident: u8,
}
// Only the leading words are exposed to Wasm. The callback borrows and
// start clock stay private. Slots 0–7 are GPR address and control registers,
// 8–15 deadline/issue state, 16–18 prefetch and link map, 19–20 cache,
// 21–27 idle, counts and waits, 28–34 posted writes and row reservation.
// A store witness in 31 guards the RAM and revision pointers in 29–30.
// Slot 35 is unused. No slot is retained by the compiler worker.
#[repr(C)]
struct Port<'a, 'b> {
    w: [u32; 36],
    bus: &'a mut CpuBus<'b>,
    idle: &'a mut Option<LoopHead>,
    start: u64,
}
#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen::prelude::wasm_bindgen(js_name=compileRegion)]
    fn compile(
        mem: wasm_bindgen::JsValue,
        table: wasm_bindgen::JsValue,
        base: u32,
        ops: &[u32],
        layout: &[u32],
        access: u32,
        idle: u32,
    ) -> u32;
    #[wasm_bindgen::prelude::wasm_bindgen(js_name=runRegion)]
    fn execute_wasm(id: u32, port: u32);
}
// SAFETY: Only passed to a trusted generated module during execute(). Port
// lives on that call's stack. No callback may retain it or re-enter the CPU.
// Operand alignment and writable address space are checked before issue.
unsafe extern "C" fn access(port: *mut Port, a: u32, width: u32, v: u32, flags: u32) -> u32 {
    let p = unsafe { &mut *port };
    let w = &mut p.w;
    let b = &mut *p.bus;
    b.discharge(p.start, w);
    w[31] = 0;
    b.set_fast_time(p.start + w[8] as u64);
    if w[22] < w[10] + 1 {
        b.graph_count(w[10] + 1 - w[22]);
        w[22] = w[10] + 1;
    }
    let value = if flags & 255 == 1 {
        b.relaxed_write(a, width, v).expect("aligned Work RAM");
        b.row_after_store(a, p.start, w);
        0
    } else {
        let x = b.relaxed_read(a, width).expect("aligned memory");
        match width {
            1 => x as i8 as u32,
            2 => x as i16 as u32,
            _ => x,
        }
    };
    if flags >> 8 != 0 {
        w[25] = b.main_delay((flags >> 8).min(48)).min(256);
    }
    // End every mutable RAM/cache borrow before generated code resumes.
    // inspect() uses clocks and write counts only, never RAM or cache.
    b.bind_region(w);
    value
}
// SAFETY: Same single-call lifetime as access(). The register pointer in
// slot zero is the current CPU register array set by graph_begin.
unsafe extern "C" fn inspect(port: *mut Port, op: u32) -> u32 {
    let p = unsafe { &mut *port };
    let w = &mut p.w;
    if op != 0 {
        return p.bus.main_delay(op.min(48)).min(256);
    }
    p.bus.discharge(p.start, w);
    let head = LoopHead {
        pc: w[1],
        r: unsafe { *(w[0] as usize as *const [u32; 16]) },
        sr: w[2],
        pr: w[3],
        gbr: w[4],
        mach: w[5],
        macl: w[6],
        writes: p.bus.fast_writes(),
    };
    if *p.idle == Some(head) {
        w[21] = 1;
        return 1;
    }
    *p.idle = Some(head);
    0
}
impl Graph {
    pub(super) fn clear_history(&mut self) {
        self.previous = None;
        self.resident = 0;
    }

    // Sample existing counters at field boundaries. Sustained cached execution
    // amortizes compilation and the transition into generated code. Isolated
    // bursts among repeated misses or short polling sequences do not.
    pub(super) fn observe(&mut self, retired: u64, external: u64) -> bool {
        let Some((a, b)) = self.previous.replace((retired, external)) else {
            return false;
        };
        let instructions = retired.saturating_sub(a);
        let misses = external.wrapping_sub(b);
        let useful = instructions >= 128 * 1024 && misses < instructions / 64;
        // Require a sustained run before starting the compiler. On a switch
        // to a memory-bound workload, decline by the next field instead of
        // starting compilation for the newly encountered instruction lines.
        self.resident = if useful {
            self.resident.saturating_add(1)
        } else {
            0
        };
        !self.interpret_only && !self.unavailable && self.resident >= 32
    }

    #[cold]
    fn install(&mut self, base: u32, bus: &mut CpuBus) -> u32 {
        let Some(line) = bus.graph_line(base) else {
            return 0;
        };
        let Some(layout) = bus.graph_layout() else {
            return 0;
        };
        let data: [_; 8] = std::array::from_fn(|j| {
            crate::cpu::graph_word(u16::from_be_bytes([line[j * 2], line[j * 2 + 1]]))
        });
        let id = compile(
            wasm_bindgen::memory(),
            wasm_bindgen::function_table(),
            base,
            data.as_flattened(),
            &layout,
            access as *const () as u32,
            inspect as *const () as u32,
        );

        if id == u32::MAX {
            self.unavailable = true;
            return 0;
        }
        if id != 0 {
            self.stats[0] = self.stats[0].saturating_add(1);
        }
        id
    }
    #[inline(always)]
    pub(super) fn enter(
        &mut self,
        cpu: &mut Cpu,
        bus: &mut CpuBus,
        time: &mut u64,
        end: u64,
        idle: &mut Option<LoopHead>,
    ) -> u32 {
        let pc = cpu.state().pc;
        if self.unavailable || pc > 0x1fffffff || pc & 1 != 0 || end - *time < 3 {
            return 0;
        }
        if self.map.is_empty() {
            self.map.resize(SIZE, [1, 0]);
            self.history.resize(65536, 0);
        }
        let base = pc & !15;
        let j = (((base >> 4) ^ (base >> 19)) as usize) & (SIZE - 1);
        let [key, id] = self.map[j];
        if key != base {
            if key != base | 1 {
                self.map[j] = [base | 1, 1];
                return 0;
            }
            if id < 22 {
                self.map[j][1] += 1;
                return 0;
            }
            let ptr = self.install(base, bus);
            self.map[j] = if ptr != 0 { [base, ptr] } else { [base | 1, 0] };
            return 0;
        }
        let at = (((pc >> 1) ^ (pc >> 17)) as usize) & 65535;
        let flag = self.history[at];
        if flag > 255 {
            self.history[at] = flag - 256;
            return 0;
        }
        let n = self.execute(cpu, bus, time, end, idle, id);
        if n != 0 && n >> 31 == 0 && *time < end {
            let target = cpu.state().pc;
            let b = target & !15;
            let k = (((b >> 4) ^ (b >> 19)) as usize) & (SIZE - 1);
            let [prior, age] = self.map[k];
            if prior != b && b < 0x20000000 {
                self.map[k] = if prior != b | 1 {
                    [b | 1, 1]
                } else if age < 2 {
                    [prior, age + 1]
                } else {
                    let ptr = self.install(b, bus);
                    if ptr != 0 { [b, ptr] } else { [b | 1, 0] }
                };
            }
        }
        let length = n & 0x7fffffff;
        let limit = 65;
        let next = (i32::from(flag) + limit - length as i32).clamp(0, 96);
        self.history[at] = if next >= 72 {
            (120 << 8) | 32
        } else {
            next as u16
        };
        n
    }
    #[inline(never)]
    fn execute(
        &mut self,
        cpu: &mut Cpu,
        bus: &mut CpuBus,
        time: &mut u64,
        end: u64,
        idle: &mut Option<LoopHead>,
        id: u32,
    ) -> u32 {
        let mut p = Port {
            w: [0; 36],
            bus,
            idle,
            start: *time,
        };
        if !cpu.graph_begin(&mut p.w) || !p.bus.graph_begin(&mut p.w) {
            return 0;
        }
        p.w[9] = (end - *time) as u32;
        p.w[18] = self.map.as_ptr() as usize as u32;
        execute_wasm(id, (&raw mut p) as usize as u32);
        p.bus.discharge(p.start, &mut p.w);
        let w = &p.w;
        self.stats[9] = self.stats[9].saturating_add(w[24]);
        self.stats[1] = self.stats[1].saturating_add(1);
        self.stats[2] = self.stats[2].saturating_add(w[10]);
        self.stats[3] = self.stats[3].saturating_add(u32::from(w[10] < 9));

        self.stats[5] = self.stats[5].saturating_add(u32::from(w[10] >= 24));
        self.stats[10] = self.stats[10].saturating_add(w[23]);
        self.stats[11] = self.stats[11].saturating_add(w[33]);
        if w[26] == 1 {
            self.stats[4] = self.stats[4].saturating_add(1);
            let a = w[1] & !15;
            self.map[(((a >> 4) ^ (a >> 19)) as usize) & (SIZE - 1)] = [a | 1, 0];
        }
        if w[10] == 0 {
            self.stats[6] = self.stats[6].saturating_add(1);
            return 0;
        }
        if w[8] >= w[9] || w[21] != 0 {
            self.stats[7] = self.stats[7].saturating_add(1);
        }
        self.stats[8] = self.stats[8].max(w[10]);

        cpu.graph_done(w);
        p.bus.graph_publish(w);
        p.bus.set_fast_time(*time + w[27] as u64);
        *time += w[8] as u64;
        w[10] | (w[21] << 31)
    }
}
