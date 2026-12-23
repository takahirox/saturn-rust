//! ST-077 §§3.1–3.2: buffered CPU requests share the internal DRAM allocator.
//! See docs/scsp-cpu-memory.md for eligibility and equal-edge conventions.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Request {
    pub address: usize,
    pub width: usize,
    pub write: Option<u32>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Owner {
    Pcm,
    Dsp,
    Refresh,
    Dma,
    Main,
    Cpu,
}
#[derive(Default, Clone)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
struct Port {
    request: Option<Request>,
    result: Option<u32>,
    offset: usize,
    sampled: u32,
}
impl Port {
    fn state_valid(&self, owner: Owner) -> bool {
        let Some(r) = self.request else {
            return self.result.is_none() && self.offset == 0 && self.sampled == 0;
        };
        if !matches!(r.width, 1 | 2 | 4)
            || r.address >= (SCSP - SOUND_RAM) as usize
            || (owner == Owner::Cpu
                && (r.width == 4
                    || r.address >= SOUND_RAM_SIZE
                    || (r.width == 2 && !r.address.is_multiple_of(2))))
        {
            return false;
        }
        match self.offset {
            0 => self.result.is_none() && self.sampled == 0,
            2 if r.width == 4 => {
                self.result.is_none()
                    && self.sampled <= 0xffff
                    && r.write.is_none_or(|v| self.sampled == v >> 16)
            }
            n if n == r.width => {
                self.result == Some(self.sampled) && r.write.is_none_or(|v| self.sampled == v)
            }
            _ => false,
        }
    }

    // A longword is admitted one word at a time. Restore must agree
    // with the same byte lanes and progress that the allocator would use.
    fn next_beat(&self) -> Option<Request> {
        if self.result.is_some() {
            return None;
        }
        let mut request = self.request?;
        if request.width == 4 {
            request.address += self.offset;
            request.width = 2;
            request.write = request
                .write
                .map(|value| (value >> ((2 - self.offset) * 8)) & 65535);
        }
        Some(request)
    }
}
#[derive(Clone)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
struct Admitted {
    owner: Owner,
    request: Request,
    config: RamConfig,
}
#[derive(Default)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Controller {
    main: Port,
    cpu: Port,
    admitted: Option<Admitted>,
    #[cfg(test)]
    // boundary, owner, interval end (CPU/PCM/DMA: memory completion;
    // DSP: ownership release, preserving its existing instruction sampling).
    pub trace: Vec<(u64, Owner, bool)>,
}
impl Controller {
    pub(super) fn state_valid(&self, cpu: Option<Request>) -> bool {
        self.cpu.request == cpu
            && self.cpu.state_valid(Owner::Cpu)
            && self.main.state_valid(Owner::Main)
            && self.admitted.as_ref().is_none_or(|grant| {
                let port = match grant.owner {
                    Owner::Cpu => &self.cpu,
                    Owner::Main => &self.main,
                    _ => return false,
                };
                port.next_beat() == Some(grant.request)
            })
    }

    pub fn checkpoint_state(&self) -> Self {
        Self {
            main: self.main.clone(),
            cpu: self.cpu.clone(),
            admitted: self.admitted.clone(),
            #[cfg(test)]
            trace: Vec::new(),
        }
    }
    fn port(&mut self, owner: Owner) -> &mut Port {
        match owner {
            Owner::Main => &mut self.main,
            Owner::Cpu => &mut self.cpu,
            _ => unreachable!(),
        }
    }
    pub fn cancel(&mut self, owner: Owner) {
        *self.port(owner) = Port::default();
        if self.admitted.as_ref().is_some_and(|a| a.owner == owner) {
            self.admitted = None;
        }
    }
    pub fn reset_main(&mut self) {
        // RESET drops the unfinished DRAM grant, while the external master
        // still holds its buffered request. Retain its completed halves and
        // re-admit only the unfinished word after release; never replay them.
        if self
            .admitted
            .as_ref()
            .is_some_and(|a| a.owner == Owner::Main)
        {
            self.admitted = None;
        }
    }
    pub fn pending(&self) -> bool {
        self.admitted.is_some()
            || [&self.main, &self.cpu]
                .iter()
                .any(|p| p.request.is_some() && p.result.is_none())
    }
    pub fn submit(&mut self, owner: Owner, request: Request) {
        let port = self.port(owner);
        if let Some(old) = port.request {
            assert_eq!(old, request, "request changed before acknowledgement");
        } else {
            port.request = Some(request);
        }
    }
    pub fn take(&mut self, owner: Owner) -> Option<u32> {
        let port = self.port(owner);
        let value = port.result.take()?;
        *port = Port::default();
        Some(value)
    }
    pub fn ready(&self, owner: Owner) -> bool {
        match owner {
            Owner::Main => self.main.result.is_some(),
            Owner::Cpu => self.cpu.result.is_some(),
            _ => false,
        }
    }
    pub fn complete(&mut self, ram: &mut [u8], tick: u64) {
        self.complete_recorded(ram, tick, None);
    }
    pub fn complete_recorded(
        &mut self,
        ram: &mut [u8],
        tick: u64,
        undo: Option<&mut checkpoint::RamUndo>,
    ) {
        if let Some(a) = self.admitted.take() {
            let r = a.request;
            let result = if let Some(value) = r.write {
                if let Some(undo) = undo {
                    undo.record(ram, a.config, r.address, r.width);
                }
                if r.width == 1 {
                    a.config.write8(ram, r.address, value as u8);
                } else {
                    a.config.write16(ram, r.address, value as u16);
                }
                value
            } else if r.width == 1 {
                u32::from(a.config.read8(ram, r.address))
            } else {
                u32::from(a.config.read16(ram, r.address))
            };
            let port = self.port(a.owner);
            let original = port.request.expect("admitted request retained");
            port.offset += r.width;
            port.sampled = if port.offset == r.width {
                result
            } else {
                (port.sampled << (r.width * 8)) | result
            };
            if port.offset == original.width {
                port.result = Some(original.write.unwrap_or(port.sampled));
            }
            self.record(tick, a.owner, true);
        }
    }
    pub fn grant(&mut self, config: RamConfig, tick: u64) -> Option<Owner> {
        assert!(self.admitted.is_none());
        for owner in [Owner::Main, Owner::Cpu] {
            if let Some(request) = self.port(owner).next_beat() {
                self.admitted = Some(Admitted {
                    owner,
                    request,
                    config,
                });
                self.record(tick, owner, false);
                return Some(owner);
            }
        }
        None
    }
    pub fn record(&mut self, tick: u64, owner: Owner, completion: bool) {
        #[cfg(test)]
        self.trace.push((tick, owner, completion));
        #[cfg(not(test))]
        let _ = (tick, owner, completion);
    }
}

impl Sound {
    pub(crate) fn main_request_valid(&self, active: Option<Request>) -> bool {
        self.memory.main.request.is_none() || self.memory.main.request == active
    }

    #[cfg(test)]
    pub(crate) fn memory_trace(&self) -> &[(u64, Owner, bool)] {
        &self.memory.trace
    }

    #[cfg(any(test, feature = "sound-worker"))]
    pub(crate) fn main_port_idle(&self) -> bool {
        self.memory.main.request.is_none() && self.memory.main.result.is_none()
    }
    pub(crate) fn main_ram_request(&mut self, request: Option<Request>) {
        #[cfg(any(test, feature = "sound-worker"))]
        if self.projection.is_some() {
            return;
        }
        #[cfg(any(test, feature = "kernel-experiment"))]
        if request != self.memory.main.request {
            if let Some(r) = request {
                self.record_domain_event(
                    5,
                    [
                        r.address as u32,
                        r.width as u32,
                        r.write.unwrap_or(0),
                        u32::from(r.write.is_some()),
                    ],
                );
            } else {
                self.record_domain_event(6, [0; 4]);
            }
        }
        if let Some(request) = request {
            self.memory.submit(Owner::Main, request);
        } else {
            self.memory.cancel(Owner::Main);
        }
    }
    pub(crate) fn main_ram_ready(&self) -> bool {
        self.memory.ready(Owner::Main)
    }
    pub(crate) fn complete_main_ram(&mut self) -> Result<u32, BusError> {
        let value = self
            .memory
            .take(Owner::Main)
            .expect("DRAM completion before interface acknowledgement");
        #[cfg(any(test, feature = "kernel-experiment"))]
        self.record_domain_event(7, [0, 0, value, 0]);
        Ok(value)
    }
}

#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(Request {
    address,
    width,
    write
});
#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(Port {
    request,
    result,
    offset,
    sampled
});
#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(Admitted {
    owner,
    request,
    config
});
#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(Controller { main, cpu, admitted } defaults { #[cfg(test)] trace: Vec::new() });

#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::enumeration!(Owner { Pcm=0, Dsp=1, Refresh=2, Dma=3, Main=4, Cpu=5 });
