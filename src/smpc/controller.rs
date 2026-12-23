//! ST-169 §3.4 table 3.37: TH/TR/TL three-wire protocol.
//! STN-43 (1996-05-16), Analog mode: ID16 X,Y,AR,AL and trigger hysteresis.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) enum Analog {
    // Save only the connected protocol. A packet already sampled on TH
    // belongs to Handshake, while future polls start with neutral input.
    Joystick(#[serde(skip, default = "neutral_joystick")] [u8; 3]),
    Pad {
        #[serde(skip, default = "neutral_pad")]
        axes: [u8; 4],
        #[serde(skip)]
        triggers: [bool; 2],
        #[serde(skip)]
        digital_shoulders: u16,
    },
}
fn neutral_joystick() -> [u8; 3] {
    [128, 128, 0]
}
fn neutral_pad() -> [u8; 4] {
    [128, 128, 0, 0]
}
impl Analog {
    pub(super) fn pad(previous: Option<Self>, axes: [u8; 4]) -> Self {
        let mut triggers = match previous {
            Some(Self::Pad { triggers, .. }) => triggers,
            _ => [false; 2],
        };
        for (i, state) in triggers.iter_mut().enumerate() {
            if axes[2 + i] >= 146 {
                *state = true;
            } else if axes[2 + i] <= 85 {
                *state = false;
            }
        }
        Self::Pad {
            axes,
            triggers,
            digital_shoulders: match previous {
                Some(Self::Pad {
                    digital_shoulders, ..
                }) => digital_shoulders,
                _ => 0,
            },
        }
    }
    pub(super) fn report(self, mut buttons: u16) -> ([u8; 7], usize) {
        if let Self::Pad {
            triggers,
            digital_shoulders,
            ..
        } = self
        {
            buttons &= !0x1800;
            buttons |=
                u16::from(triggers[0]) << 11 | u16::from(triggers[1]) << 12 | digital_shoulders;
        }
        let [a, b] = digital(buttons);
        match self {
            Self::Joystick([x, y, z]) => ([0x15, a, b, x, y, z, 0], 6),
            Self::Pad {
                axes: [x, y, r, l],
                digital_shoulders,
                ..
            } => (
                [
                    0x16,
                    a,
                    b,
                    x,
                    y,
                    if digital_shoulders & 2048 != 0 {
                        255
                    } else {
                        r
                    },
                    if digital_shoulders & 4096 != 0 {
                        255
                    } else {
                        l
                    },
                ],
                7,
            ),
        }
    }
}
pub(super) fn digital(buttons: u16) -> [u8; 2] {
    [
        !(((buttons & 15) << 4) | ((buttons >> 4) & 15)) as u8,
        !(((buttons >> 8) & 15) << 4 | ((buttons >> 9) & 8)) as u8,
    ]
}

/// ST-169 §3.4, table 3.36: the pad multiplexes its input lines after TH/TR
/// selection settles. Preserve the previous bank until the 2 µs deadline.
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct DigitalMux {
    select: u8,
    pending: Option<(u8, u32)>,
}
impl Default for DigitalMux {
    fn default() -> Self {
        Self {
            select: 0x60,
            pending: None,
        }
    }
}
impl DigitalMux {
    /// `lead`: clocks the selecting CPU is ahead of this device, which
    /// relaxed playback advances only after the CPUs' slice.
    pub fn select(&mut self, select: u8, lead: u32) {
        let select = select & 0x60;
        // A selection that settled before this CPU's time is the bank held.
        if let Some((settled, remaining)) = self.pending
            && lead >= remaining
        {
            self.select = settled;
            self.pending = None;
        }
        if self.pending.map_or(self.select, |(s, _)| s) != select {
            self.pending = if select == self.select {
                None
            } else {
                Some((select, 54 + lead))
            };
        }
    }
    pub fn clocks_to_event(&self) -> u32 {
        self.pending.map_or(u32::MAX, |(_, clocks)| clocks)
    }
    pub fn advance(&mut self, clocks: u32) {
        if let Some((select, remaining)) = self.pending {
            if clocks >= remaining {
                self.select = select;
                self.pending = None;
            } else {
                self.pending = Some((select, remaining - clocks));
            }
        }
    }
    /// `lead`: as `select`. A reader that far ahead sees a selection that
    /// settles before its own time.
    pub fn nibble(&self, buttons: u16, lead: u32) -> u8 {
        let select = match self.pending {
            Some((select, remaining)) if lead >= remaining => select,
            _ => self.select,
        };
        match select {
            0x60 => 0x04 | u8::from(buttons & (1 << 12) == 0) << 3,
            0x20 => !buttons as u8 & 15,
            0x40 => !(buttons >> 4) as u8 & 15,
            _ => !(buttons >> 8) as u8 & 15,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Handshake {
    data: [u8; 16],
    length: usize,
    index: usize,
    nibble: u8,
    tl: bool,
    active: bool,
    pending: Option<(u8, bool, u32)>,
}
impl Default for Handshake {
    fn default() -> Self {
        Self {
            data: [0; 16],
            length: 0,
            index: 0,
            nibble: 1,
            tl: true,
            active: false,
            pending: None,
        }
    }
}
impl Handshake {
    pub(super) fn state_valid(&self) -> bool {
        self.index <= self.length
            && (if self.active {
                matches!(self.length, 14 | 16)
            } else {
                self.length == 0
            })
            && self
                .pending
                .is_none_or(|(_, _, clocks)| (1..=Self::RESPONSE_CLOCKS).contains(&clocks))
    }

    pub fn clocks_to_event(&self) -> u32 {
        self.pending.map_or(u32::MAX, |(_, _, clocks)| clocks)
    }
    // 2 µs, rounded up at the NTSC reference clock. This models an emulated
    // device response deadline, without a wall-clock wait or host-injected data.
    pub(super) const RESPONSE_CLOCKS: u32 = 54;
    pub(super) fn pins(&self) -> u8 {
        u8::from(self.tl) << 4 | self.nibble
    }
    pub(super) fn advance(&mut self, clocks: u32) {
        if let Some((nibble, tl, remaining)) = self.pending {
            if clocks >= remaining {
                self.nibble = nibble;
                self.tl = tl;
                self.pending = None;
            } else {
                self.pending = Some((nibble, tl, remaining - clocks));
            }
        }
    }
    pub(super) fn write(&mut self, old: u8, new: u8, analog: Analog, buttons: u16) {
        if new & 0x40 != 0 {
            *self = Self::default();
        } else if old & 0x40 != 0 {
            // Snapshot the complete transaction when TH falls. Later host input
            // changes are visible on the next transaction, never half a packet.
            let (bytes, count) = analog.report(buttons);
            for (i, byte) in bytes[..count].iter().enumerate() {
                self.data[i * 2] = byte >> 4;
                self.data[i * 2 + 1] = byte & 15;
            }
            self.data[count * 2] = 0;
            self.data[count * 2 + 1] = 1;
            self.length = count * 2 + 2;
            self.index = 0;
            self.active = true;
            self.pending = Some((1, true, Self::RESPONSE_CLOCKS));
        } else if self.active && self.pending.is_none() && (old ^ new) & 0x20 != 0 {
            let nibble = self.data[self.index.min(self.length - 1)];
            self.index = (self.index + 1).min(self.length);
            self.pending = Some((nibble, new & 0x20 != 0, Self::RESPONSE_CLOCKS));
        }
    }
}
