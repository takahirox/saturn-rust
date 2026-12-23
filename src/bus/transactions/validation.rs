//! Reconstruct the suspended access with the ordinary SH-2 and DMAC adapters.
//! Stop before completing the last physical beat, even when its sampled result
//! is already in the journal. This never grants a cycle or repeats device I/O.
use super::*;
use crate::{CachedIssue, Machine, cpu::Cpu, onchip::ResetRequest};

impl Machine {
    pub(crate) fn replay_valid(&mut self) -> bool {
        self.bus.inline.is_none()
            && self.cpu.cached_pipeline_valid()
            && self.slave.cached_pipeline_valid()
            && [Processor::Master, Processor::Slave]
                .into_iter()
                .all(|p| self.journal_valid(p, false) && self.journal_valid(p, true))
    }

    fn journal_valid(&mut self, p: Processor, dmac: bool) -> bool {
        let i = p as usize;
        let index = i + if dmac { 2 } else { 0 };
        let journal = self.bus.transactions.journals[index].get_mut();
        if journal
            .clocks
            .phases
            .last()
            .is_some_and(|&(_, at)| at > self.bus.main_clocks)
            || (!dmac && self.cpu_boundary[i].is_some() && self.cpu_reset_vectors[i].is_some())
        {
            return false;
        }
        let cached = !dmac && self.cached_issue[i].is_some();
        let suspended = if dmac {
            self.bus.onchip[i].dma.in_progress()
        } else {
            self.cpu_boundary[i].is_some() || self.cpu_reset_vectors[i].is_some()
        };
        let accepting = self.bus.transactions.internal[i]
            .as_ref()
            .filter(|a| a.owner == Owner::WriteAccept(p, dmac))
            .map(|a| a.transfer);
        let physical = journal.waiting.is_some()
            || !journal.beats.is_empty()
            || journal.pending_write.is_some()
            || accepting.is_some()
            || journal.write_accepted;
        // A reset can be scheduled before its first vector fetch issues.
        let unissued_reset = !dmac && self.cpu_reset_vectors[i].is_some() && !physical;
        if unissued_reset || (!suspended && !cached) {
            return !physical
                && journal.clocks.observed_through.is_none()
                && journal.operations.is_empty()
                && journal.pipeline_wait.is_none()
                && journal.vector_waiting.is_none();
        }
        // Prepared instructions bypass logical replay. They can retain their
        // initial IF wait while the load/store subsequently uses real beats.
        if cached {
            if !matches!(
                journal.operations.as_slice(),
                [] | [(Operation::PipelineWait(_), Ok(0))]
            ) || journal.vector_waiting.is_some()
            {
                return false;
            }
            if !physical {
                return journal.pipeline_wait.is_some() || !journal.operations.is_empty();
            }
            if journal.pipeline_wait.is_some()
                || matches!(self.cached_issue[i], Some(CachedIssue::Branch(_)))
            {
                return false;
            }
        } else if !matches!(
            journal.current_operation,
            Some(
                Operation::PipelineWait(_)
                    | Operation::InterruptVector(..)
                    | Operation::Read(..)
                    | Operation::DmaRead(..)
                    | Operation::Write(..)
                    | Operation::StackWrite(..)
            )
        ) {
            return false;
        }

        let mut probe = journal.clone();
        probe.replay = Replay::Checking;
        probe.cursor = 0;
        probe.beat_cursor = 0;
        probe.waiting = None;
        probe.vector_waiting = None;
        probe.pipeline_wait = None;
        probe.pending_write = None;
        probe.write_accepted = false;
        // Completed waits and vector acquisitions are appended by the bus
        // before the CPU consumes them. Reconstruct their pending request.
        let mut wait = journal.pipeline_wait.map(|w| w.requested);
        let mut vector = journal.vector_waiting;
        if !cached && journal.cursor < journal.operations.len() {
            match probe.operations.pop() {
                Some((Operation::PipelineWait(n), Ok(0))) => wait = Some(n),
                Some((Operation::InterruptVector(l, v), Ok(0..=255))) => vector = Some((l, v)),
                _ => return false,
            }
        }
        let waiting = journal
            .waiting
            .or_else(|| probe.beats.pop().map(|(t, _)| t));
        let buffered = accepting.is_some() || journal.write_accepted;
        if (!cached && journal.cursor != probe.operations.len())
            || journal.beat_cursor != probe.beats.len()
            || [
                wait.is_some(),
                vector.is_some(),
                waiting.is_some(),
                buffered,
                journal.pending_write.is_some(),
            ]
            .into_iter()
            .filter(|x| *x)
            .count()
                != 1
        {
            return false;
        }
        let saved = std::mem::replace(journal, probe);
        let writes = self.bus.fast_writes.get();
        self.probe_suspension(p, dmac);
        self.bus.fast_writes.set(writes);
        let journal = self.bus.transactions.journals[index].get_mut();
        let probe = std::mem::replace(journal, saved);
        let write_matches = if buffered {
            probe.pending_write.is_some_and(|beats| {
                accepting.is_none_or(|grant| {
                    beats.front() == Some(&grant)
                        && self.bus.transactions.writes[i]
                            .as_ref()
                            .is_some_and(|w| w.dmac == dmac && w.beats == beats)
                })
            })
        } else {
            probe.pending_write == journal.pending_write
        };
        probe.replay == Replay::Checking
            && (cached || probe.cursor == journal.cursor)
            && probe.irq == journal.irq
            && probe.clocks == journal.clocks
            && probe.beat_cursor == journal.beat_cursor
            && probe.waiting == waiting
            && probe.pipeline_wait.map(|w| w.requested) == wait
            && probe.vector_waiting == vector
            && write_matches
    }

    fn probe_suspension(&mut self, p: Processor, dmac: bool) {
        let i = p as usize;
        if dmac {
            let mut dma = self.bus.onchip[i].dma.clone();
            let requests = self.bus.onchip[i].serial_dma_requests();
            dma.transfer(
                &mut ReplayMemory(RefCell::new(ScheduledMemory(CpuBus {
                    bus: &mut self.bus,
                    processor: p,
                    cached: false,
                    scheduled: true,
                }))),
                requests,
            );
        } else if let Some(issue) = &self.cached_issue[i] {
            match issue {
                CachedIssue::Load(load) => {
                    let _ = self.bus.resume_cached_load(p, load);
                }
                CachedIssue::Store(store) => {
                    let pc = if i == 0 {
                        self.cpu.state().pc
                    } else {
                        self.slave.state().pc
                    };
                    let _ = self.bus.resume_cached_store(p, pc, store);
                }
                CachedIssue::Branch(_) => unreachable!(),
            }
        } else if let Some(reset) = self.cpu_reset_vectors[i] {
            let memory = self.bus.replay_cpu(p);
            let _ = match reset {
                ResetRequest::PowerOn => Cpu::power_on(&memory),
                ResetRequest::Manual => Cpu::manual_reset(&memory),
            };
        } else {
            let mut cpu = if i == 0 {
                self.cpu.clone()
            } else {
                self.slave.clone()
            };
            let _ = self.resume_interrupt_boundary(p, &mut cpu, self.cpu_boundary[i].unwrap());
        }
    }
}

#[test]
fn restore_rejects_inconsistent_sh2_replay() {
    let mut m = Machine::new();
    m.reset(crate::Boot::HlePrototype).unwrap();
    let mut operation = false;
    let mut beat = false;
    for _ in 0..128 {
        m.step_hardware_boundary().unwrap();
        let journal = m.bus.transactions.journals[0].borrow();
        if !operation
            && let Some(pos) = journal
                .operations
                .iter()
                .position(|(op, _)| *op == Operation::BreakPending)
        {
            crate::state::assert_rejected_machine(&m, |candidate| {
                candidate.bus.transactions.journals[0].get_mut().operations[pos].0 =
                    Operation::Sleep;
            });
            operation = true;
        }
        if !beat && !journal.beats.is_empty() {
            crate::state::assert_rejected_machine(&m, |candidate| {
                candidate.bus.transactions.journals[0].get_mut().beats[0]
                    .0
                    .address ^= 4;
            });
            beat = true;
        }
        if operation && beat {
            return;
        }
    }
    panic!("missing SH-2 continuation: operation={operation} beat={beat}");
}

#[test]
fn restore_rejects_inconsistent_dmac_replay() {
    let mut m = crate::scheduling_tests::cached_pair(&[0x7001, 0xAFFD, 9], &[0x7001, 0xAFFD, 9]);
    m.mode = Some(crate::BootMode::HlePrototype);
    for (offset, value) in [
        (0, LOW_WRAM),
        (4, HIGH_WRAM + 0x400),
        (8, 8),
        (12, 0x5e01),
        (0x30, 1),
    ] {
        m.bus.onchip[1]
            .write32(crate::onchip::DMAC + offset, value)
            .unwrap();
    }
    let mut checked = false;
    for _ in 0..128 {
        m.step_hardware_boundary_with_idle(true).unwrap();
        assert!(m.replay_valid());
        if !checked
            && !m.bus.transactions.journals[3]
                .borrow()
                .operations
                .is_empty()
        {
            crate::state::assert_rejected_machine(&m, |candidate| {
                candidate.bus.transactions.journals[3].get_mut().operations[0].0 = Operation::Sleep;
            });
            checked = true;
        }
    }
    assert!(checked);
}

#[test]
fn restore_rejects_mismatched_first_half_of_reset_vector() {
    let mut m = Machine::new();
    m.reset(crate::Boot::ExternalBios(&vec![0; BIOS_SIZE]))
        .unwrap();
    for _ in 0..32 {
        m.step_hardware_boundary().unwrap();
        if m.bus.transactions.journals[0].borrow().beats.len() == 2 {
            let before = m.save_state().unwrap();
            assert!(m.prepare_state(&before).unwrap().save_state().unwrap() == before);
            crate::state::assert_rejected_machine(&m, |candidate| {
                let journal = candidate.bus.transactions.journals[0].get_mut();
                journal.beats[0].0.first = false;
            });
            return;
        }
    }
    panic!("expected a split reset vector fetch");
}
