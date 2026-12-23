//! Deferred SCU data phases. Preparing a cycle never reads or writes a device.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct DmaCycle {
    pub channel: usize,
    pub address: u32,
    pub width: usize,
    pub value: Option<u32>,
}
struct Probe {
    cycle: Cell<DmaCycle>,
}
impl Probe {
    fn access(&self, address: u32, width: usize, value: Option<u32>) -> Result<u32, BusError> {
        self.cycle.set(DmaCycle {
            address,
            width,
            value,
            ..self.cycle.get()
        });
        Err(BusError::Pending)
    }
}
impl Memory for Probe {
    fn read8(&self, a: u32) -> Result<u8, BusError> {
        self.access(a, 1, None).map(|v| v as u8)
    }
    fn read16(&self, a: u32) -> Result<u16, BusError> {
        self.access(a, 2, None).map(|v| v as u16)
    }
    fn read32(&self, a: u32) -> Result<u32, BusError> {
        self.access(a, 4, None)
    }
    fn write8(&mut self, a: u32, v: u8) -> Result<(), BusError> {
        self.access(a, 1, Some(u32::from(v))).map(|_| ())
    }
    fn write16(&mut self, a: u32, v: u16) -> Result<(), BusError> {
        self.access(a, 2, Some(u32::from(v))).map(|_| ())
    }
    fn write32(&mut self, a: u32, v: u32) -> Result<(), BusError> {
        self.access(a, 4, Some(v)).map(|_| ())
    }
}
struct Completed {
    cycle: DmaCycle,
    value: Result<u32, BusError>,
    consumed: Cell<bool>,
}
impl Completed {
    fn access(&self, a: u32, width: usize, write: bool) -> Result<u32, BusError> {
        assert!(
            !self.consumed.replace(true),
            "SCU beat issued more than one data cycle"
        );
        assert_eq!(
            (a, width, write),
            (
                self.cycle.address,
                self.cycle.width,
                self.cycle.value.is_some()
            ),
            "SCU cycle changed while granted"
        );
        self.value
    }
}
impl Memory for Completed {
    fn read8(&self, a: u32) -> Result<u8, BusError> {
        self.access(a, 1, false).map(|v| v as u8)
    }
    fn read16(&self, a: u32) -> Result<u16, BusError> {
        self.access(a, 2, false).map(|v| v as u16)
    }
    fn read32(&self, a: u32) -> Result<u32, BusError> {
        self.access(a, 4, false)
    }
    fn write8(&mut self, a: u32, _: u8) -> Result<(), BusError> {
        self.access(a, 1, true).map(|_| ())
    }
    fn write16(&mut self, a: u32, _: u16) -> Result<(), BusError> {
        self.access(a, 2, true).map(|_| ())
    }
    fn write32(&mut self, a: u32, _: u32) -> Result<(), BusError> {
        self.access(a, 4, true).map(|_| ())
    }
}
impl Scu {
    pub(crate) fn prepare_dma_cycle(&mut self, cpu_ab_write_pending: bool) -> Option<DmaCycle> {
        let channel = (0..3)
            .rev()
            .find(|i| {
                self.channels[*i].pending()
                    && !(cpu_ab_write_pending && self.channels[*i].awaiting_abus_start())
            })
            .or_else(|| self.dsp.dma_pending().then_some(3))?;
        if channel == 3 {
            self.dsp.grant_dma_cycle();
        }
        let cycle = self.probe_cycle(channel);
        if channel < 3 && cycle.width != 0 {
            // Preparation is immediately followed by a physical grant. Latch
            // before any part of the first source unit can be sampled; a later
            // CPU write must not requalify its retained bytes or next beats.
            self.channels[channel].grant_data_start();
        }
        Some(cycle)
    }
    // A retained bus grant must still describe the next logical access of
    // its channel, even when a higher priority transfer has preempted it.
    pub(crate) fn cycle_valid(&self, cycle: DmaCycle) -> bool {
        let pending = match cycle.channel {
            0..=2 => self.channels[cycle.channel].pending(),
            3 => self.dsp.dma_pending(),
            _ => false,
        };
        pending && self.probe_cycle(cycle.channel) == cycle
    }

    fn probe_cycle(&self, channel: usize) -> DmaCycle {
        let mut probe = Probe {
            cycle: Cell::new(DmaCycle {
                channel,
                address: 0,
                width: 0,
                value: None,
            }),
        };
        if channel < 3 {
            let _ = self.channels[channel].clone().beat(&mut probe, channel);
        } else {
            let _ = self.dsp.clone().dma_beat(&mut probe);
        }
        probe.cycle.get()
    }

    pub(crate) fn complete_dma_cycle(
        &mut self,
        cycle: DmaCycle,
        value: Result<u32, BusError>,
    ) -> Result<(), ScuError> {
        let mut memory = Completed {
            cycle,
            value,
            consumed: Cell::new(false),
        };
        if cycle.channel < 3 {
            match self.channels[cycle.channel].beat(&mut memory, cycle.channel) {
                Ok(true) => self.signal(11 - cycle.channel as u8),
                Ok(false) => (),
                Err(error) => {
                    let indirect = self.channels[cycle.channel].indirect();
                    self.channels[cycle.channel].cancel();
                    if indirect {
                        return Err(error);
                    }
                    self.signal(12);
                }
            }
        } else {
            self.dsp.dma_beat(&mut memory)?;
        }
        Ok(())
    }
}
