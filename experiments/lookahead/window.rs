//! Paired private cache loops. Only the coordinator touches the board.
use super::*;
use crate::bus::{BusError, Memory, RelaxedFetch};
use crate::cache::CacheTouch;
use serde::{Deserialize, Serialize};
use std::cell::Cell;

#[derive(Serialize, Deserialize)]
struct Code {
    base: u32,
    words: Vec<([u8; 4], CacheTouch)>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Point {
    cpu: Cpu,
    time: u64,
    issued: u64,
    retained: Cell<Option<(u32, u16)>>,
    #[serde(with = "serde_big_array::BigArray")]
    lru: [u8; 64],
}

#[derive(Serialize, Deserialize)]
struct Job {
    tag: u64,
    ends: Vec<u64>,
    code: Code,
    start: Point,
}

struct Private<'a> {
    code: &'a Code,
    retained: Cell<Option<(u32, u16)>>,
    lru: Cell<[u8; 64]>,
}

impl Memory for Private<'_> {
    fn relaxed_peek_fetch(&self, pc: u32) -> Option<(u16, RelaxedFetch)> {
        let fetch = RelaxedFetch::private_hit();
        if let Some((at, word)) = self.retained.take()
            && at == pc
        {
            return Some((word, fetch));
        }
        let ([a, b, c, d], touch) = self.code.words[((pc - self.code.base) / 4) as usize];
        let mut lru = self.lru.get();
        touch.apply(&mut lru);
        self.lru.set(lru);
        let second = u16::from_be_bytes([c, d]);
        let word = if pc & 2 == 0 {
            self.retained.set(Some((pc + 2, second)));
            u16::from_be_bytes([a, b])
        } else {
            second
        };
        Some((word, fetch))
    }
    fn relaxed_commit_fetch(&self, _: u32, _: RelaxedFetch) -> Result<(), BusError> {
        Ok(())
    }
    fn sh2_discard_prefetch(&self) {
        self.retained.set(None);
    }
    fn read8(&self, _: u32) -> Result<u8, BusError> {
        unreachable!()
    }
    fn read16(&self, _: u32) -> Result<u16, BusError> {
        unreachable!()
    }
    fn read32(&self, _: u32) -> Result<u32, BusError> {
        unreachable!()
    }
    fn write8(&mut self, _: u32, _: u8) -> Result<(), BusError> {
        unreachable!()
    }
    fn write16(&mut self, _: u32, _: u16) -> Result<(), BusError> {
        unreachable!()
    }
    fn write32(&mut self, _: u32, _: u32) -> Result<(), BusError> {
        unreachable!()
    }
}

impl Job {
    fn run(self) -> Vec<Point> {
        let Point {
            mut cpu,
            mut time,
            retained,
            lru,
            mut issued,
        } = self.start;
        let mut memory = Private {
            code: &self.code,
            retained,
            lru: Cell::new(lru),
        };
        self.ends
            .into_iter()
            .map(|end| {
                while time < end {
                    issued = time;
                    let (states, device) = cpu.step_relaxed(&mut memory).unwrap().unwrap();
                    assert!(!device);
                    time += u64::from(states.clamp(1, MAX_STATES));
                }
                Point {
                    cpu: cpu.clone(),
                    time,
                    issued,
                    retained: memory.retained.clone(),
                    lru: memory.lru.get(),
                }
            })
            .collect()
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub fn look_execute(input: &[u8]) -> Vec<u8> {
    let job: Job = bincode::deserialize(input).unwrap();
    let tag = job.tag;
    let start = now();
    let points = job.run();
    bincode::serialize(&(tag, start, now(), points)).unwrap()
}

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace=globalThis,js_name=lookNow)]
    fn now() -> f64;
    #[wasm_bindgen(js_namespace=globalThis,js_name=lookSend)]
    fn send(input: &[u8]) -> bool;
    #[wasm_bindgen(js_namespace=globalThis,js_name=lookTake)]
    fn take() -> Vec<u8>;
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::sync::{OnceLock, mpsc::*};
    use std::time::{Duration, Instant};
    pub(super) fn now() -> f64 {
        static EPOCH: OnceLock<Instant> = OnceLock::new();
        EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.
    }
    type Link = (SyncSender<Vec<u8>>, Receiver<Vec<u8>>);
    thread_local! {
        static LINK: Option<Link> = {
            let (tx,rx)=sync_channel::<Vec<u8>>(1);
            let (answer,result)=sync_channel(1);
            std::thread::Builder::new().spawn(move||{
                while let Ok(bytes)=rx.recv(){
                    if answer.send(super::look_execute(&bytes)).is_err(){break;}
                }
            }).ok().map(|_|(tx,result))
        };
    }
    pub(super) fn send(input: &[u8]) -> bool {
        LINK.with(|l| {
            l.as_ref()
                .is_some_and(|(tx, _)| tx.try_send(input.to_vec()).is_ok())
        })
    }
    pub(super) fn take() -> Vec<u8> {
        LINK.with(|l| {
            l.as_ref()
                .unwrap()
                .1
                .recv_timeout(Duration::from_millis(50))
                .unwrap_or_default()
        })
    }
}
#[cfg(not(target_arch = "wasm32"))]
use native::*;

#[derive(Default)]
pub(super) struct Policy {
    mode: u8,
    min: u32,
    stats: [u64; 24],
}

impl Machine {
    pub fn look_mode(&mut self, mode: u8) {
        self.fast.policy = Policy {
            mode,
            min: 2,
            ..Default::default()
        };
    }
    pub fn look_counts(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.fast.policy.stats).to_vec()
    }

    // Only a complete closed scalar cycle, including a proven delay slot.
    // Exclude short back edges which would update the idle/poll recognizers.
    fn private_job(&self, p: Processor, ends: &[u64]) -> Option<Job> {
        let i = p as usize;
        let cpu = if i == 0 { &self.cpu } else { &self.slave };
        let s = cpu.state();
        let time = self.fast.time[i];
        if s.status != CpuStatus::Running
            || s.address_error_pending
            || s.pc & 1 != 0
            || s.sr & 0xf0 != 0xf0
            || self.cpu_reset_vectors[i].is_some()
            || self.bus.cpu_reset_active(p)
            || !self.bus.nmi_ready(p)
            || !self.bus.relaxed_tier_allowed(p)
            || self.fast.poll[i].tracing()
            || self.fast.idle[i].is_some()
            || self.fast.held_irq_check[i].is_some()
            || self.bus.fast_dmac_holds_bus(p)
            || time >= ends[0]
        {
            return None;
        }
        let (_, lru, retained, bus, wait) = self.bus.idle_probe(p);
        if bus != 0 || wait != 0 {
            return None;
        }
        let peek = |pc| self.bus.look_word(p, pc);
        let branch = if s.delay_target.is_some() {
            s.pc.checked_sub(2)?
        } else {
            let mut pc = s.pc;
            while Cpu::private_scalar(peek(pc)?) {
                pc = pc.checked_add(2)?;
                if pc - s.pc > 192 {
                    return None;
                }
            }
            pc
        };
        let op = peek(branch)?;
        if op >> 12 != 0xa {
            return None;
        }
        let disp = ((op << 4) as i16 >> 4) as i32;
        let head = branch.checked_add_signed(4 + 2 * disp)?;
        if !(65..=192).contains(&branch.checked_sub(head)?)
            || s.pc < head
            || s.delay_target.is_some_and(|target| target != head)
            || !Cpu::private_scalar(peek(branch + 2)?)
        {
            return None;
        }
        for pc in (head..branch).step_by(2) {
            if !Cpu::private_scalar(peek(pc)?) {
                return None;
            }
        }
        if let Some((at, word)) = retained
            && (at != s.pc || peek(at)? != word)
        {
            return None;
        }
        let base = head & !3;
        let words = (base..=branch + 2)
            .step_by(4)
            .map(|pc| self.bus.look_long(p, pc))
            .collect::<Option<_>>()?;
        Some(Job {
            tag: self.clocks,
            ends: ends.to_vec(),
            code: Code { base, words },
            start: Point {
                cpu: cpu.clone(),
                time,
                issued: time,
                retained: Cell::new(retained),
                lru,
            },
        })
    }
}

pub(super) type Batch = std::collections::VecDeque<(u64, Point, Point)>;
impl Machine {
    fn quiet(&self) -> bool {
        self.bus.slave_enabled
            && !self.fast.lean_now
            && !self.nmi_pending
            && !self.bus.slave_strobed()
            && self.bus.fast_bus_quiet()
            && self.bus.wait_dma_quiet()
            && self.bus.scu.dma_idle()
            && self.bus.look_allowed()
    }
    fn plan(&self) -> Option<(Job, Job)> {
        if !self.quiet() {
            return None;
        }
        let deadline = self.bus.look_deadline();
        let mut ends = Vec::new();
        for k in 1..=6 {
            let span = self.bus.fast_main_span(k * SLICE);
            ends.push(self.bus.main_clocks + u64::from(span));
            // An event at the end of the last slice is fine.
            if self.fast.policy.mode == 1 || span >= deadline || self.bus.look_yield(k * SLICE) {
                break;
            }
        }
        Some((
            self.private_job(Processor::Master, &ends)?,
            self.private_job(Processor::Slave, &ends)?,
        ))
    }

    fn dispatch(&mut self) -> Option<Batch> {
        let t = now();
        let jobs = self.plan();
        let policy = &mut self.fast.policy;
        let s = &mut policy.stats;
        let planned = now();
        s[4] += ns(planned - t);
        let (master, slave) = jobs?;
        let n = master.ends.len();
        s[12 + n] += 1;
        if policy.mode == 2 && n < policy.min as usize {
            s[11] += 1;
            return None;
        }
        let ends = master.ends.clone();
        let bytes = bincode::serialize(&slave).unwrap();
        if !send(&bytes) {
            s[10] += 1;
            policy.mode = 0;
            return None;
        }
        s[1] += 1;
        let a = now();
        let local = master.run();
        let b = now();
        let result = take();
        let c = now();
        s[5] += ns(a - planned);
        s[6] += ns(b - a);
        s[7] += ns(c - b);
        s[9] += (bytes.len() + result.len()) as u64;
        let decoded = bincode::deserialize::<(u64, f64, f64, Vec<Point>)>(&result);
        s[8] += ns(now() - c);
        let Ok((tag, x, y, remote)) = decoded else {
            s[10] += 1;
            policy.mode = 0;
            return None;
        };
        if tag != self.clocks
            || remote.len() != n
            || remote.iter().zip(&ends).any(|(r, &end)| {
                r.issued >= end || r.time < end || r.time - end >= u64::from(MAX_STATES)
            })
        {
            s[10] += 1;
            policy.mode = 0;
            return None;
        }
        s[19] += ns(y - x);
        s[20] += ns(b.min(y) - a.max(x));
        s[21] += u64::from(y < b);
        s[22] += u64::from(b.min(y) > a.max(x));
        // Amortize high turnaround over longer proven stretches. Relax
        // after a cheap join. The choice never extends the device horizon.
        if policy.mode == 2 {
            if c - b + a - planned > b - a {
                policy.min = (policy.min + 1).min(4);
            } else if c - b < (b - a) * 0.25 {
                policy.min = policy.min.saturating_sub(1).max(2);
            }
        }
        Some(
            ends.into_iter()
                .zip(local)
                .zip(remote)
                .map(|((end, a), b)| (end, a, b))
                .collect(),
        )
    }

    pub(super) fn publish(&mut self, end: u64, batch: &mut Batch) -> bool {
        self.fast.policy.stats[0] += 1;
        if self.fast.lean_now {
            self.fast.policy.stats[23] += 1;
        }
        if batch.is_empty()
            && self.fast.policy.mode != 0
            && self.bus.slave_enabled
            && !self.fast.lean_now
            && let Some(next) = self.dispatch()
        {
            *batch = next;
        }
        let Some((at, a, b)) = batch.pop_front() else {
            return false;
        };
        if at != end
            || !self.quiet()
            || self.cpu_reset_vectors.iter().any(Option::is_some)
            || [Processor::Master, Processor::Slave]
                .iter()
                .any(|&p| self.bus.cpu_reset_active(p) || !self.bus.nmi_ready(p))
        {
            batch.clear();
            return false;
        }
        self.fast.policy.stats[2] += 1;
        self.fast.policy.stats[3] += b.cpu.state().instructions - self.slave.state().instructions;
        self.publish_cpu(Processor::Master, a);
        self.publish_cpu(Processor::Slave, b);
        true
    }
    fn publish_cpu(&mut self, p: Processor, point: Point) {
        let count = point.cpu.state().instructions - self.fast_cpu(p).state().instructions;
        #[cfg(test)]
        {
            // The test build also serializes its direct-tier retirement count.
            self.fast.direct += count;
        }
        self.bus.set_fast_issuer(p);
        self.bus.count_cached_instructions(p, count);
        self.bus.set_fast_cpu_time(p, point.issued);
        self.bus.look_commit(p, point.retained.get(), point.lru);
        self.fast.time[p as usize] = point.time;
        *self.fast_cpu(p) = point.cpu;
    }
}
fn ns(ms: f64) -> u64 {
    (ms * 1e6) as u64
}
