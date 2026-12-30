//! SH7604 §§9.2–9.3. Two independent channels with bounded transfer quanta.
use crate::bus::{BusError, Memory};
use std::cell::Cell;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Channel {
    source: u32,
    destination: u32,
    count: u32,
    control: u32,
    vector: u32,
    request: u8,
    observed: Cell<bool>,
    external_level: bool,
    external_edge: bool,
    burst: bool,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            source: 0,
            destination: 0,
            count: 0,
            control: 0,
            vector: 0,
            request: 0,
            observed: Cell::new(false),
            external_level: true,
            external_edge: false,
            burst: false,
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Dma {
    channels: [Channel; 2],
    operation: u32,
    observed: Cell<u32>,
    next: usize,
    pub address_error: bool,
    selected: Option<usize>,
    cycle_previous: bool,
}
impl Default for Dma {
    fn default() -> Self {
        Self {
            channels: std::array::from_fn(|_| Channel::default()),
            operation: 0,
            observed: Cell::new(0),
            // H §9.2.6 DMAOR PR description and fig9.5 specify channel 1
            // first; the conflicting sentence in §9.3.3 says channel 0.
            next: 1,
            address_error: false,
            selected: None,
            cycle_previous: false,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PendingWriteKey {
    selected: usize,
    operation: u32,
    source: u32,
    destination: u32,
    count: u32,
    control: u32,
}

impl PendingWriteKey {
    pub(crate) fn word_transfer(self) -> Option<(u32, u32)> {
        (self.control >> 10 & 3 == 1
            && self.control >> 12 & 3 != 3
            && self.control >> 14 & 3 != 3
            && self.source.is_multiple_of(2)
            && self.destination.is_multiple_of(2))
        .then_some((self.source, self.destination))
    }

    fn matches_block_write(self, address: u32, slot: usize) -> bool {
        self.control >> 10 & 3 == 3
            && self.control >> 12 & 3 != 3
            && self.control >> 14 & 3 != 3
            && self.source.is_multiple_of(16)
            && self.destination.is_multiple_of(4)
            && address == self.destination.wrapping_add(slot as u32 * 4)
    }

    pub(crate) fn next_block_write(self, address: u32, slot: usize) -> Option<(u32, u32)> {
        if slot >= 3
            || !self.matches_block_write(address, slot)
            || (self.count != 0 && self.count <= slot as u32 + 1)
        {
            return None;
        }
        Some((
            self.source.wrapping_add((slot + 1) as u32 * 4),
            address.wrapping_add(4),
        ))
    }

    pub(crate) fn first_block_write(self, last_read: u32) -> Option<(u32, u32)> {
        (self.source.wrapping_add(12) == last_read && self.matches_block_write(self.destination, 0))
            .then_some((self.source, self.destination))
    }

    pub(crate) fn full_block_destination(self, source: u32) -> Option<u32> {
        (self.source == source
            && self.matches_block_write(self.destination, 0)
            && (self.count == 0 || self.count >= 4))
            .then_some(self.destination)
    }

    pub(crate) fn full_block_last_write(self, address: u32) -> Option<(u32, u32)> {
        (self.matches_block_write(address, 3) && (self.count == 0 || self.count >= 4))
            .then_some((self.source, self.destination))
    }
}

impl Dma {
    pub(crate) fn state_valid(&self) -> bool {
        self.next < self.channels.len()
            && self
                .selected
                .is_none_or(|index| index < self.channels.len())
    }

    /// Only an auto-request with more units to follow can release the
    /// buffer without asserting TE, acknowledging an external request
    /// or handing the internal bus to a second channel.
    pub(crate) fn unopposed_block(&self, key: PendingWriteKey) -> bool {
        key.count > 4
            && key.control & 0x200 != 0
            && self.channels[1 - key.selected].control & 3 != 1
    }
    pub(crate) fn pending_write_key(&self) -> Option<PendingWriteKey> {
        let selected = self.selected?;
        let channel = &self.channels[selected];
        // Only an accepted dual-address unit with DME and DE still set.
        // DREQ and DACK do not act again before this unit finishes.
        if self.address_error || self.operation & 1 == 0 || channel.control & 0xB != 1 {
            return None;
        }
        Some(PendingWriteKey {
            selected,
            operation: self.operation,
            source: channel.source,
            destination: channel.destination,
            count: channel.count,
            control: channel.control,
        })
    }

    pub(crate) fn buffer_error(&mut self) {
        self.operation |= 4;
        self.address_error = true;
        self.selected = None;
    }
    /// H table 14.3: address/count/vector registers survive software standby;
    /// CHCR0/1 and DMAOR initialize, aborting any outstanding request.
    pub fn standby(&mut self) {
        for channel in &mut self.channels {
            channel.control = 0;
            channel.observed.set(false);
            channel.external_edge = false;
            channel.burst = false;
        }
        self.operation = 0;
        self.observed.set(0);
        self.address_error = false;
        self.selected = None;
        self.cycle_previous = false;
        self.next = 1;
    }
    pub fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            0..=0x1F => {
                let c = &self.channels[(offset / 16) as usize];
                match offset & 15 {
                    0 => c.source,
                    4 => c.destination,
                    8 => c.count,
                    12 => {
                        c.observed.set(c.control & 2 != 0);
                        c.control
                    }
                    _ => return None,
                }
            }
            0x20 => self.channels[0].vector,
            0x28 => self.channels[1].vector,
            0x30 => {
                self.observed.set(self.operation & 6);
                self.operation
            }
            _ => return None,
        })
    }
    pub fn write(&mut self, offset: u32, value: u32) -> bool {
        match offset {
            0..=0x1F => {
                let c = &mut self.channels[(offset / 16) as usize];
                match offset & 15 {
                    0 => c.source = value,
                    4 => c.destination = value,
                    8 => c.count = value & 0xFF_FFFF,
                    12 => {
                        let te = c.control & 2 & if c.observed.get() { value } else { u32::MAX };
                        c.control = (value & 0xFFFD) | te;
                        c.observed.set(false);
                        if c.control & 3 != 1 {
                            c.burst = false;
                        }
                    }
                    _ => return false,
                }
            }
            0x20 => self.channels[0].vector = value & 0x7F,
            0x28 => self.channels[1].vector = value & 0x7F,
            0x30 => {
                let flags = self.operation & 6 & !(self.observed.get() & !value);
                self.operation = (value & 9) | flags;
                if value & 1 == 0 {
                    self.cycle_previous = false;
                    for channel in &mut self.channels {
                        channel.burst = false;
                    }
                }
                self.observed.set(0);
            }
            _ => return false,
        }
        true
    }
    pub fn read_request(&self, channel: usize) -> u8 {
        self.channels[channel].request
    }
    pub fn write_request(&mut self, channel: usize, value: u8) {
        self.channels[channel].request = value & 3;
    }
    pub fn set_request_pin(&mut self, channel: usize, level: bool) {
        let c = &mut self.channels[channel];
        let rising = !c.external_level && level;
        let falling = c.external_level && !level;
        if (c.control & 0x20 != 0 && rising) || (c.control & 0x20 == 0 && falling) {
            c.external_edge = true;
        }
        c.external_level = level;
    }
    pub fn nmi(&mut self) {
        self.operation |= 2;
    }
    pub fn interrupt(&self) -> Option<u8> {
        self.channels
            .iter()
            .find(|c| c.control & 6 == 6)
            .map(|c| c.vector as u8)
    }
    pub fn active(&self) -> bool {
        self.operation & 7 == 1 && self.channels.iter().any(|c| c.control & 3 == 1)
    }
    fn requested(c: &Channel, serial: [bool; 2]) -> bool {
        c.burst
            || c.control & 0x200 != 0
            || match c.request {
                0 => {
                    if c.control & 0x40 != 0 {
                        c.external_edge
                    } else {
                        c.external_level == (c.control & 0x20 != 0)
                    }
                }
                1 => serial[0],
                2 => serial[1],
                _ => false,
            }
    }
    pub(crate) fn continues_block_read(&self, address: u32, slot: usize) -> bool {
        let Some(selected) = self.selected else {
            return false;
        };
        let c = &self.channels[selected];
        !self.address_error
            && self.operation & 1 != 0
            && c.control & 3 == 1
            && c.control & 8 == 0
            && c.control >> 10 & 3 == 3
            && c.control >> 12 & 3 != 3
            && c.control >> 14 & 3 != 3
            && c.source.is_multiple_of(16)
            && c.destination.is_multiple_of(4)
            && slot < 4
            && address == c.source.wrapping_add(slot as u32 * 4)
    }
    pub(crate) fn in_progress(&self) -> bool {
        self.selected.is_some()
    }
    /// An enabled burst block (auto-request or requested) keeps the
    /// external bus until its count ends. A cycle-steal block returns the
    /// bus after every unit (H §9.3.4), so the CPU keeps executing.
    pub(crate) fn holds_external_bus(&self, serial: [bool; 2]) -> bool {
        self.operation & 7 == 1
            && self.channels.iter().any(|c| {
                c.control & 3 == 1
                    && c.control & 0x10 != 0
                    && (c.control & 0x200 != 0 || Self::requested(c, serial))
            })
    }
    /// Relaxed playback's cost per CPU external access while a cycle-steal
    /// block transfers. Mednafen adds 23 clocks for 16-byte units outside
    /// high work RAM and 19 otherwise to every CPU external access while a
    /// channel runs; the exact scheduler arbitrates each unit instead.
    pub(crate) fn cycle_steal_penalty(&self, serial: [bool; 2]) -> u32 {
        if self.operation & 7 != 1 {
            return 0;
        }
        self.channels
            .iter()
            .filter(|c| {
                c.control & 3 == 1
                    && c.control & 0x10 == 0
                    && (c.control & 0x200 != 0 || Self::requested(c, serial))
            })
            .map(|c| {
                if c.control >> 10 & 3 == 3 && c.source & c.destination & 0x0600_0000 != 0x0600_0000
                {
                    23
                } else {
                    19
                }
            })
            .max()
            .unwrap_or(0)
    }
    /// An enabled cycle-steal block of 16-byte units (auto-request or
    /// requested). The exact scheduler grants the owning CPU no peripheral
    /// access until such a block ends; see `Bus::fast_dmac_holds_bus`.
    pub(crate) fn sixteen_byte_cycle_steal(&self, serial: [bool; 2]) -> bool {
        self.operation & 7 == 1
            && self.channels.iter().any(|c| {
                c.control & 0x13 == 1
                    && c.control >> 10 & 3 == 3
                    && (c.control & 0x200 != 0 || Self::requested(c, serial))
            })
    }
    pub(crate) fn burst_requested(&self, serial: [bool; 2]) -> bool {
        self.operation & 7 == 1
            && self
                .channels
                .iter()
                .any(|c| c.control & 0x13 == 0x11 && Self::requested(c, serial))
    }
    fn requested_channel(&self, serial: [bool; 2]) -> Option<usize> {
        if let Some(selected) = self.selected {
            return Some(selected);
        }
        if self.operation & 7 != 1 {
            return None;
        }
        let [lane0, lane1] = &self.channels;
        let lane1_first = (self.operation & 8 != 0 || self.cycle_previous) && self.next == 1;
        let (first, second) = if lane1_first {
            (lane1, lane0)
        } else {
            (lane0, lane1)
        };
        if Self::channel_requested(first, serial) {
            Some(usize::from(lane1_first))
        } else if Self::channel_requested(second, serial) {
            Some(usize::from(!lane1_first))
        } else {
            None
        }
    }
    pub(crate) fn internal_request(&self, serial: [bool; 2]) -> bool {
        self.requested_channel(serial).is_some_and(|i| {
            let c = &self.channels[i];
            c.control & 8 == 0 && c.source >= 0xFFFF_FE00
        })
    }
    pub(crate) fn requests_internal_bus(&self, serial: [bool; 2]) -> bool {
        // Either lane can contend with the CPU. Only the actual grant needs
        // priority order. An accepted unit retains its request until release.
        self.selected.is_some()
            || (self.operation & 7 == 1
                && (Self::channel_requested(&self.channels[0], serial)
                    || Self::channel_requested(&self.channels[1], serial)))
    }
    fn channel_requested(channel: &Channel, serial: [bool; 2]) -> bool {
        channel.control & 3 == 1 && Self::requested(channel, serial)
    }
    /// Returns the SCI request acknowledged, if any. Errors abort DMA and latch
    /// AE; they are not propagated as a host CPU bus failure.
    pub fn transfer(&mut self, memory: &mut impl Memory, serial: [bool; 2]) -> Option<u8> {
        // H §9.3.8: finish the accepted unit on NMI, but DME=0 aborts
        // at the current bus boundary. A negated DREQ cannot discard a read
        // already accepted for this unit.
        if self.operation & 7 != 1 && self.selected.is_none() {
            self.selected = None;
            return None;
        }
        let resuming = self.selected.is_some();
        let selected = self.requested_channel(serial)?;
        self.selected = Some(selected);
        let c = &mut self.channels[selected];
        if c.control & 3 != 1 && !resuming {
            self.selected = None;
            return None;
        }
        if !resuming {
            // Consume only the accepted edge. A later edge must survive the
            // current unit; a burst edge starts the entire block (H fig9.2).
            c.external_edge = false;
            c.burst = c.control & 0x50 == 0x50 && c.request == 0;
        }
        let can_continue = self.operation & 1 != 0 && c.control & 3 == 1;
        let size = match (c.control >> 10) & 3 {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => 16,
        };
        // H §9.3.8 fig9.52: always four reads, but the final unit may
        // write only one, two or three longwords. TCR=0 represents 16M.
        let count = if size == 16 && c.count != 0 {
            c.count.min(4)
        } else if size == 16 {
            4
        } else {
            1
        };
        let width = size.min(4);
        let single = c.control & 8 != 0;
        let input = c.control & 0x100 != 0;
        let address = if input { c.destination } else { c.source };
        // H §§9.2.4/9.3.4 table9.7: single-address transfers use external
        // DREQ, no SCI/auto requests, no 16-byte bursts or on-chip endpoints.
        // The register/address mode on the DACK side is completely ignored.
        let valid = if single {
            c.control & 0x200 == 0
                && c.request == 0
                && size != 16
                && address < 0x4000_0000
                && address.is_multiple_of(width)
                && (c.control >> if input { 14 } else { 12 }) & 3 != 3
        } else {
            (c.control >> 12) & 3 != 3
                && (c.control >> 14) & 3 != 3
                && c.source.is_multiple_of(if size == 16 { 16 } else { width })
                && c.destination.is_multiple_of(width)
        };
        let result = if !valid {
            Err(BusError::Unaligned {
                address: c.source,
                width: width as usize,
            })
        } else if single {
            let active_high = c.control & 0x80 != 0;
            if input {
                memory
                    .dack_read(selected, width as usize, active_high)
                    .and_then(|value| match width {
                        1 => memory.write8(address, value as u8),
                        2 => memory.write16(address, value as u16),
                        _ => memory.write32(address, value),
                    })
            } else {
                let value = match width {
                    1 => memory.read8(address).map(u32::from),
                    2 => memory.read16(address).map(u32::from),
                    _ => memory.read32(address),
                };
                value.and_then(|value| {
                    memory.dack_write(selected, width as usize, active_high, value)
                })
            }
        } else {
            (|| {
                let mut values = [0u32; 4];
                for i in 0..if size == 16 { 4 } else { 1 } {
                    let src = c.source.wrapping_add(i * width);
                    values[i as usize] = match width {
                        1 => u32::from(memory.read8(src)?),
                        2 => u32::from(memory.read16(src)?),
                        _ if size == 16 => memory.dma_read32(src, i == 0, i == 3)?,
                        _ => memory.read32(src)?,
                    };
                }
                for i in 0..count {
                    let dst = c.destination.wrapping_add(i * width);
                    let value = values[i as usize];
                    match width {
                        1 => memory.write8(dst, value as u8)?,
                        2 => memory.write16(dst, value as u16)?,
                        _ => memory.write32(dst, value)?,
                    }
                }
                Ok(())
            })()
        };
        if result == Err(BusError::Pending) {
            if !can_continue {
                self.selected = None;
                c.burst = false;
            }
            return None;
        }
        self.selected = None;
        if result.is_err() {
            self.operation |= 4;
            self.address_error = true;
            return None;
        }
        Some(self.complete_transfer(selected, size, count, single, input))
    }

    /// The source and destination of the next 16-byte unit, if `transfer`
    /// would accept it now and `unopposed_block` would let it finish alone:
    /// no unit in progress, one enabled dual-address auto-request channel
    /// in cycle-steal mode with more units to follow, and no second enabled
    /// channel.
    pub(crate) fn whole_block_unit(&self, serial: [bool; 2]) -> Option<(u32, u32)> {
        if !self.block_ready() {
            return None;
        }
        let selected = self.requested_channel(serial)?;
        let c = &self.channels[selected];
        // DE without TE, dual address, cycle steal, auto-request, 16 bytes.
        (c.control & 0x0E1B == 0x0E01
            && self.channels[1 - selected].control & 3 != 1
            && c.count > 4
            && (c.control >> 12) & 3 != 3
            && (c.control >> 14) & 3 != 3
            && c.source.is_multiple_of(16)
            && c.destination.is_multiple_of(4))
        .then_some((c.source, c.destination))
    }
    /// A quick necessary condition of `whole_block_unit`: no unit is in
    /// progress and a channel is programmed as it requires.
    pub(crate) fn block_ready(&self) -> bool {
        self.selected.is_none()
            && !self.address_error
            && self.operation & 7 == 1
            && self.channels.iter().any(|c| c.control & 0x0E1B == 0x0E01)
    }
    /// Accept and complete the unit that `whole_block_unit` described.
    /// Returns the request to acknowledge, as `transfer` does.
    pub(crate) fn complete_whole_block_unit(&mut self, serial: [bool; 2]) -> u8 {
        debug_assert!(self.whole_block_unit(serial).is_some());
        let selected = self.requested_channel(serial).unwrap();
        let c = &mut self.channels[selected];
        c.external_edge = false;
        c.burst = false;
        self.complete_transfer(selected, 16, 4, false, false)
    }

    /// The source and destination of the next word unit, if `transfer`
    /// would accept it now and it finishes as every unit before it did: no
    /// unit in progress, one enabled dual-address auto-request channel in
    /// cycle-steal mode with more units to follow, and no second enabled
    /// channel. The unit that ends the block and sets TE is left to
    /// `transfer`.
    pub(crate) fn whole_word_unit(&self, serial: [bool; 2]) -> Option<(u32, u32)> {
        if !self.word_ready() {
            return None;
        }
        let selected = self.requested_channel(serial)?;
        let c = &self.channels[selected];
        // DE without TE, dual address, cycle steal, auto-request, words.
        (c.control & 0x0E1B == 0x0601
            && self.channels[1 - selected].control & 3 != 1
            && c.count != 1
            && (c.control >> 12) & 3 != 3
            && (c.control >> 14) & 3 != 3
            && c.source.is_multiple_of(2)
            && c.destination.is_multiple_of(2))
        .then_some((c.source, c.destination))
    }
    /// A quick necessary condition of `whole_word_unit`: no unit is in
    /// progress and a channel is programmed as it requires.
    pub(crate) fn word_ready(&self) -> bool {
        self.selected.is_none()
            && !self.address_error
            && self.operation & 7 == 1
            && self.channels.iter().any(|c| c.control & 0x0E1B == 0x0601)
    }
    /// Accept and complete the unit that `whole_word_unit` described.
    /// Returns the request to acknowledge, as `transfer` does.
    pub(crate) fn complete_whole_word_unit(&mut self, serial: [bool; 2]) -> u8 {
        debug_assert!(self.whole_word_unit(serial).is_some());
        let selected = self.requested_channel(serial).unwrap();
        let c = &mut self.channels[selected];
        c.external_edge = false;
        c.burst = false;
        self.complete_transfer(selected, 2, 1, false, false)
    }

    pub(crate) fn complete_buffered_dual(&mut self, key: PendingWriteKey, size: u32) -> u8 {
        debug_assert!(self.pending_write_key() == Some(key));
        self.selected = None;
        self.complete_transfer(
            key.selected,
            size,
            if size == 16 { 4 } else { 1 },
            false,
            false,
        )
    }

    fn complete_transfer(
        &mut self,
        selected: usize,
        size: u32,
        count: u32,
        single: bool,
        input: bool,
    ) -> u8 {
        let c = &mut self.channels[selected];
        let update = |address: u32, mode: u32| match mode {
            1 => address.wrapping_add(size),
            2 => address.wrapping_sub(size),
            _ => address,
        };
        c.source = if single && input {
            c.source
        } else if size == 16 {
            c.source.wrapping_add(16)
        } else {
            update(c.source, (c.control >> 12) & 3)
        };
        if !single || input {
            c.destination = update(c.destination, (c.control >> 14) & 3);
        }
        c.count = c.count.wrapping_sub(count) & 0xFF_FFFF;
        if c.count == 0 {
            c.control |= 2;
            c.burst = false;
        }
        self.cycle_previous = c.control & 0x10 == 0;
        self.next = 1 - selected;
        if c.control & 0x200 != 0 { 0 } else { c.request }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_dma_request_routing_retains_priority_and_accepted_units() {
        let fixed = |control, source, request, external_level, external_edge, burst| Channel {
            source,
            control,
            request,
            external_level,
            external_edge,
            burst,
            ..Channel::default()
        };
        let lanes = [
            fixed(0, 0x0600_0000, 0, false, false, false),
            fixed(3, 0x0600_0000, 0, false, true, true),
            fixed(0x201, 0x0600_0000, 0, false, false, false),
            fixed(0x201, 0xFFFF_FE10, 0, false, false, false),
            fixed(0x209, 0xFFFF_FE10, 0, false, false, false),
            fixed(0x021, 0xFFFF_FE10, 0, true, false, false),
            fixed(0x061, 0xFFFF_FE10, 0, true, false, false),
            fixed(0x041, 0xFFFF_FE10, 0, false, true, false),
            fixed(1, 0x0600_0000, 1, false, false, false),
            fixed(1, 0xFFFF_FE10, 2, false, false, false),
            fixed(1, 0xFFFF_FE10, 3, false, false, false),
            fixed(1, 0xFFFF_FE10, 3, false, false, true),
        ];
        for (first, lane0) in lanes.iter().enumerate() {
            for (second, lane1) in lanes.iter().enumerate() {
                for operation in 0..16 {
                    for (cycle_previous, next) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
                        for selected in [None, Some(0), Some(1)] {
                            let dma = Dma {
                                channels: [lane0.clone(), lane1.clone()],
                                operation,
                                cycle_previous,
                                next,
                                selected,
                                ..Dma::default()
                            };
                            for serial in
                                [[false, false], [true, false], [false, true], [true, true]]
                            {
                                let order = if operation & 8 == 0 && !cycle_previous {
                                    [0, 1]
                                } else {
                                    [next, 1 - next]
                                };
                                let expected = selected.or_else(|| {
                                    (operation & 7 == 1).then_some(())?;
                                    order.into_iter().find(|&lane| {
                                        let channel = &dma.channels[lane];
                                        channel.control & 3 == 1 && Dma::requested(channel, serial)
                                    })
                                });
                                let context = (
                                    first,
                                    second,
                                    operation,
                                    cycle_previous,
                                    next,
                                    selected,
                                    serial,
                                );
                                assert_eq!(dma.requested_channel(serial), expected, "{context:?}");
                                assert_eq!(
                                    dma.requests_internal_bus(serial),
                                    expected.is_some(),
                                    "{context:?}"
                                );
                                assert_eq!(
                                    dma.internal_request(serial),
                                    expected.is_some_and(|lane| {
                                        let channel = &dma.channels[lane];
                                        channel.control & 8 == 0 && channel.source >= 0xFFFF_FE00
                                    }),
                                    "{context:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    use std::collections::VecDeque;

    struct Pins {
        memory: Vec<u8>,
        input: VecDeque<u32>,
        output: Vec<(usize, usize, bool, u32)>,
        reads: Vec<(usize, usize, bool)>,
    }
    impl Default for Pins {
        fn default() -> Self {
            Self {
                memory: vec![0; 128],
                input: VecDeque::from([0x12345678, 0x89ABCDEF]),
                output: Vec::new(),
                reads: Vec::new(),
            }
        }
    }
    impl Memory for Pins {
        fn read8(&self, a: u32) -> Result<u8, BusError> {
            self.memory
                .get(a as usize)
                .copied()
                .ok_or(BusError::Unmapped {
                    address: a,
                    width: 1,
                })
        }
        fn read16(&self, a: u32) -> Result<u16, BusError> {
            Ok(u16::from_be_bytes([self.read8(a)?, self.read8(a + 1)?]))
        }
        fn read32(&self, a: u32) -> Result<u32, BusError> {
            Ok(u32::from(self.read16(a)?) << 16 | u32::from(self.read16(a + 2)?))
        }
        fn write8(&mut self, a: u32, v: u8) -> Result<(), BusError> {
            *self.memory.get_mut(a as usize).ok_or(BusError::Unmapped {
                address: a,
                width: 1,
            })? = v;
            Ok(())
        }
        fn write16(&mut self, a: u32, v: u16) -> Result<(), BusError> {
            self.write8(a, (v >> 8) as u8)?;
            self.write8(a + 1, v as u8)
        }
        fn write32(&mut self, a: u32, v: u32) -> Result<(), BusError> {
            self.write16(a, (v >> 16) as u16)?;
            self.write16(a + 2, v as u16)
        }
        fn dack_read(&mut self, channel: usize, width: usize, high: bool) -> Result<u32, BusError> {
            self.reads.push((channel, width, high));
            Ok(self.input.pop_front().unwrap())
        }
        fn dack_write(
            &mut self,
            channel: usize,
            width: usize,
            high: bool,
            value: u32,
        ) -> Result<(), BusError> {
            self.output.push((channel, width, high, value));
            Ok(())
        }
    }

    #[test]
    fn single_address_dack_uses_one_memory_endpoint_and_selected_pin_polarity() {
        // H §9.2.4 and table9.7. Independent DACK data, not an invented second
        // memory-mapped endpoint; the unused address is deliberately unmapped.
        for channel in 0..2 {
            for input in [false, true] {
                for size in 0..3 {
                    for high in [false, true] {
                        for mode in 0..3u32 {
                            let width = 1usize << size;
                            let mut pins = Pins::default();
                            pins.memory[0x18..0x30]
                                .copy_from_slice(&[0x12, 0x34, 0x56, 0x78].repeat(6));
                            let mut d = Dma::default();
                            let base = channel as u32 * 16;
                            d.write(base, if input { u32::MAX } else { 0x20 });
                            d.write(base + 4, if input { 0x20 } else { u32::MAX });
                            d.write(base + 8, 2);
                            d.write(0x20 + channel as u32 * 8, 0x44);
                            let modes = if input {
                                (3 << 12) | (mode << 14)
                            } else {
                                (mode << 12) | (3 << 14)
                            };
                            let control = modes
                                | (size << 10)
                                | (u32::from(input) * 0x100)
                                | (u32::from(high) * 0x80)
                                | 0x4D;
                            d.write(base + 12, control);
                            d.write(0x30, 1);
                            assert_eq!(d.transfer(&mut pins, [true, true]), None); // SCI cannot request DACK
                            for n in 0..2 {
                                d.set_request_pin(channel, false); // active-low DREQ falling edge
                                assert_eq!(d.transfer(&mut pins, [false, false]), Some(0));
                                assert_eq!(d.read(base + 8), Some(1 - n));
                                assert_eq!(d.transfer(&mut pins, [false, false]), None); // consume one edge
                                d.set_request_pin(channel, true);
                            }
                            assert_eq!(d.interrupt(), Some(0x44));
                            let address = match mode {
                                0 => 0x20,
                                1 => 0x20 + width as u32 * 2,
                                _ => 0x20 - width as u32 * 2,
                            };
                            assert_eq!(d.read(base + if input { 0 } else { 4 }), Some(u32::MAX));
                            assert_eq!(d.read(base + if input { 4 } else { 0 }), Some(address));
                            if input {
                                assert_eq!(pins.reads, vec![(channel, width, high); 2]);
                                assert!(pins.output.is_empty());
                                let at = match mode {
                                    0 => 0x20,
                                    1 => 0x20 + width,
                                    _ => 0x20 - width,
                                };
                                assert_eq!(
                                    &pins.memory[at..at + width],
                                    &0x89ABCDEFu32.to_be_bytes()[4 - width..]
                                );
                            } else {
                                assert!(pins.reads.is_empty());
                                let first = [0x12, 0x1234, 0x12345678][size as usize];
                                let second = match (size, mode) {
                                    (0, 1) => 0x34,
                                    (0, 2) => 0x78,
                                    (1, 1 | 2) => 0x5678,
                                    _ => first,
                                };
                                assert_eq!(
                                    pins.output,
                                    vec![
                                        (channel, width, high, first),
                                        (channel, width, high, second)
                                    ]
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn illegal_single_address_modes_latch_error_without_counting_or_acknowledging() {
        for control in [0x020D, 0x0C0D, 0x010D] {
            // auto request, sixteen bytes, on-chip DAR
            let mut d = Dma::default();
            let mut pins = Pins::default();
            d.write(0, 0x20);
            d.write(4, 0xFFFF_FE00);
            d.write(8, 1);
            d.write(12, control);
            d.write(0x30, 1);
            d.set_request_pin(0, false);
            assert_eq!(d.transfer(&mut pins, [false, false]), None);
            assert!(d.address_error);
            assert_eq!(d.read(8), Some(1));
            assert!(pins.output.is_empty() && pins.reads.is_empty());
        }
    }
}
