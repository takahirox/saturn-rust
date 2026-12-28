//! Shared SCSP/sound-CPU bus and independent audio clock domain.
//! Primary references: ST-077 §§1.2, 3, 4.2; M68000PRM §§2–4.
//! PCM, slot modulation/LFO/noise and the effects processor execute here.
mod checkpoint;
#[cfg(any(test, feature = "sound-worker"))]
pub(crate) mod delta;
mod dma;
mod dsp;
mod envelope;
#[cfg(any(test, feature = "sound-worker"))]
pub(crate) mod forecast;
pub(crate) mod memory;
mod pcm;
#[cfg(any(test, feature = "sound-worker"))]
pub mod remote;
mod synthesis;
mod transactions;
use crate::bus::{BusError, Memory};
use crate::m68k::M68k;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

pub const SOUND_RAM: u32 = 0x05A0_0000;
pub const SCSP: u32 = 0x05B0_0000;
pub const SOUND_RAM_SIZE: usize = 512 * 1024;
pub const SAMPLE_RATE: u64 = 44_100;
const REFERENCE_HZ: u64 = 26_874_100;
const SOUND_CPU_HZ: u64 = 11_289_600;
const DSP_HZ: u64 = SAMPLE_RATE * 128;
const BUFFER_FRAMES: usize = 8192;

/// ST-077 §4.2, table 4.32 / fig.4.58: MEM4MB changes the DRAM
/// geometry, including the chip-select bit. The standard board installs only
/// the first chip. Unconnected expansion-chip data pins read high.
#[derive(Clone, Copy)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
struct RamConfig {
    four_mbit: bool,
}
impl RamConfig {
    fn offset(self, address: usize) -> Option<usize> {
        let capacity = if self.four_mbit { 0x80000 } else { 0x20000 };
        let pins = address & (capacity * 2 - 1);
        (pins < capacity).then_some(pins)
    }
    fn read8(self, ram: &[u8], address: usize) -> u8 {
        self.offset(address).map_or(255, |index| ram[index])
    }
    fn read16(self, ram: &[u8], address: usize) -> u16 {
        // An even address and its odd neighbour decode to the same chip.
        if address & 1 == 0 {
            return self.offset(address).map_or(0xFFFF, |index| {
                u16::from_be_bytes([ram[index], ram[index + 1]])
            });
        }
        u16::from_be_bytes([self.read8(ram, address), self.read8(ram, address + 1)])
    }
    fn write8(self, ram: &mut [u8], address: usize, value: u8) {
        if let Some(index) = self.offset(address) {
            ram[index] = value;
        }
    }
    fn write16(self, ram: &mut [u8], address: usize, value: u16) {
        let [high, low] = value.to_be_bytes();
        if address & 1 == 0 {
            if let Some(index) = self.offset(address) {
                ram[index] = high;
                ram[index + 1] = low;
            }
            return;
        }
        self.write8(ram, address, high);
        self.write8(ram, address + 1, low);
    }
}

fn mix_sample(mix: &mut [i64; 2], sample: i16, send: u16, pan: u16) {
    const PAN: [i64; 16] = [
        32768, 23170, 16384, 11585, 8192, 5793, 4096, 2896, 2048, 1448, 1024, 724, 512, 362, 256, 0,
    ];
    if send == 0 {
        return;
    }
    let level = (i64::from(sample) << (send - 1)) / 64;
    mix[0] += level
        * if pan < 16 {
            PAN[usize::from(pan)]
        } else {
            32768
        }
        / 32768;
    mix[1] += level
        * if pan >= 16 {
            PAN[usize::from(pan - 16)]
        } else {
            32768
        }
        / 32768;
}

#[derive(Default, Clone, Copy)]
#[cfg_attr(test, derive(PartialEq, Eq))]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
struct Voice {
    generation: u64,
    active: bool,
    phase: i64,
    /// ST-077 fig.4.3 / §4.2 p.89: current output address, in 4K samples
    /// relative to SA. Keep the sampled address, not the next phase accumulator.
    call_address: u16,
    reverse: bool,
    /// A one-shot that passed LEA (or a slot with no playable loop) stops
    /// reading its waveform, but its EG keeps running until key-off release
    /// ends, as in the hardware-tested reference SCSP model.
    stopped: bool,
    envelope: envelope::Envelope,
}
#[derive(Clone)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Scsp {
    reset_held: bool,
    dsp: dsp::Dsp,
    slots: [[u16; 12]; 32],
    voices: [Voice; 32],
    pcm_quiescent: Cell<Option<bool>>,
    common: [u16; 24],
    timer_phase: [u16; 3],
    pending: Cell<u16>,
    main_pending: Cell<u16>,
    midi_in: RefCell<VecDeque<u8>>,
    midi_overflow: Cell<bool>,
    midi_out: RefCell<VecDeque<u8>>,
    midi_sent: RefCell<VecDeque<u8>>,
    midi_phase: u64,
    stack: synthesis::Stack,
    lfo: [synthesis::Lfo; 32],
    dma_remaining: u16,
    dma_word: Option<dma::Word>,
    // Retained OP1..OP7 work; frame edges never discard late slots.
    pcm_pipeline: [Option<pcm::PipelineSlot>; 7],
    pcm_slots: [Option<pcm::Slot>; 7],
    pcm_free: u8,
    #[cfg(test)]
    full_pcm_slots: bool,
    pcm_word: Option<pcm::Word>,
    refresh_pending: u32,
    memory_owner: Option<memory::Owner>,
    external: [i16; 2],
    frame_mix: [i64; 2],
    pub generated: u64,
    pub dropped: u64,
    pub(crate) output: VecDeque<i16>,
}
impl Default for Scsp {
    fn default() -> Self {
        Self {
            reset_held: false,
            dsp: dsp::Dsp::default(),
            slots: [[0; 12]; 32],
            voices: [Voice::default(); 32],
            pcm_quiescent: Cell::new(None),
            common: [0; 24],
            timer_phase: [0; 3],
            pending: Cell::new(0),
            main_pending: Cell::new(0),
            midi_in: RefCell::new(VecDeque::new()),
            midi_overflow: Cell::new(false),
            midi_out: RefCell::new(VecDeque::new()),
            midi_sent: RefCell::new(VecDeque::new()),
            midi_phase: 0,
            stack: synthesis::Stack::default(),
            lfo: std::array::from_fn(synthesis::Lfo::new),
            dma_remaining: 0,
            dma_word: None,
            pcm_pipeline: [None; 7],
            pcm_slots: std::array::from_fn(|_| None),
            pcm_free: 0x7F,
            #[cfg(test)]
            full_pcm_slots: false,
            pcm_word: None,
            refresh_pending: 0,
            memory_owner: None,
            external: [0; 2],
            frame_mix: [0; 2],
            generated: 0,
            dropped: 0,
            output: VecDeque::with_capacity(BUFFER_FRAMES * 2),
        }
    }
}
impl Scsp {
    fn pcm_quiescent(&self) -> bool {
        if let Some(quiet) = self.pcm_quiescent.get() {
            return quiet;
        }
        let quiet = !self.voices.iter().any(|v| v.active)
            && !self.pcm_slots.iter().flatten().any(|s| s.fetch || s.active);
        self.pcm_quiescent.set(Some(quiet));
        quiet
    }
    fn set_reset(&mut self, held: bool) {
        // Retain elapsed time and already-produced host audio. RESET affects
        // the device, not sound RAM or samples from before the signal edge.
        let output = std::mem::take(&mut self.output);
        *self = Self {
            reset_held: held,
            #[cfg(test)]
            full_pcm_slots: self.full_pcm_slots,
            generated: self.generated,
            dropped: self.dropped,
            output,
            ..Self::default()
        };
    }
    fn ram_config(&self) -> RamConfig {
        RamConfig {
            four_mbit: self.common[0] & 0x200 != 0,
        }
    }
    fn error(address: u32) -> BusError {
        BusError::UnsupportedDevice {
            address: SCSP + address,
            width: 2,
        }
    }
    pub fn read16(&self, offset: u32) -> Result<u16, BusError> {
        if offset & 1 != 0 {
            return Err(BusError::Unaligned {
                address: SCSP + offset,
                width: 2,
            });
        }
        match offset {
            // ST-077 figs.4.2/4.5 unused slot words and MADRS/MPRO gap.
            // Zero readback is a compatibility policy, not measured bus data.
            0..=0x3FF if offset & 31 >= 24 => Ok(0),
            0x7C0..=0x7FE => Ok(0),
            0..=0x3FF if offset & 31 < 24 => {
                Ok(self.slots[(offset / 32) as usize][(offset as usize & 31) / 2])
            }
            // ST-077 §4.1 fig4.2: last four words of each slot are unused.
            // Scoped compatibility readback, not measured electrical data.
            0..=0x3FF => Ok(0),
            0x400 => Ok(0), // MEM4MB/MVOL/DAC18B are write-only (ST-077 §4.2).
            0x402 => Ok(0), // RBL/RBP are write-only, ST-077 §4.3.
            0x404 => {
                let flags = self.midi_status();
                let mut fifo = self.midi_in.borrow_mut();
                let byte = fifo.pop_front().unwrap_or(0);
                if fifo.is_empty() {
                    self.pending.set(self.pending.get() & !8);
                    self.main_pending.set(self.main_pending.get() & !8);
                }
                Ok(flags | u16::from(byte))
            }
            0x406 => Ok(0), // MIDI output is write-only.
            0x408 => {
                // CA, SGC and EG of the MSLC slot. Sound drivers read the
                // envelope phase and level to allocate voices; an ended voice
                // reports release at the minimum level.
                let slot = ((self.common[4] >> 11) & 31) as usize;
                let voice = &self.voices[slot];
                let regs = &self.slots[slot];
                // A one-shot that reached LEA keeps running its EG; only the
                // waveform address stops.
                let (sgc, level) = voice.envelope.monitor(regs[4] & 0x20 != 0);
                // A slot at maximum attenuation no longer reads its waveform
                // (unless SDIR), so it reports no current address.
                let fetching = voice.active
                    && !voice.stopped
                    && (regs[6] & 0x100 != 0 || voice.envelope.level() < 1023);
                let ca = if fetching { voice.call_address } else { 0 };
                Ok(ca << 7 | sgc << 5 | level >> 5)
            }
            0x412..=0x416 => Ok(if offset == 0x416 {
                self.common[11] & 0x7000
            } else {
                0
            }),
            0x418..=0x41C => Ok(self.common[((offset - 0x400) / 2) as usize] & 255),
            0x41E | 0x42A => Ok(self.common[((offset - 0x400) / 2) as usize]),
            0x420 => Ok(self.pending.get()),
            0x42C => Ok(self.main_pending.get()),
            0x422 | 0x424 | 0x426 | 0x428 | 0x42E => Ok(0),
            0x600..=0x67E => Ok(self.stack.data[((offset - 0x600) / 2) as usize] as u16),
            0x700..=0xEDE => self.dsp.read(offset),
            _ => Err(Self::error(offset)),
        }
    }
    pub fn write16(&mut self, offset: u32, value: u16) -> Result<(), BusError> {
        self.pcm_quiescent.set(None);
        if offset & 1 != 0 {
            return Err(BusError::Unaligned {
                address: SCSP + offset,
                width: 2,
            });
        }
        if self.reset_held {
            return Ok(());
        }
        match offset {
            // Inert stores retain live slots, DSP registers and bus timing.
            0..=0x3FF if offset & 31 >= 24 => (),
            0x7C0..=0x7FE => (),
            0..=0x3FF if offset & 31 < 24 => {
                let slot = (offset / 32) as usize;
                let index = (offset as usize & 31) / 2;
                if index == 0 && (value >> 7) & 3 == 3 {
                    return Err(Self::error(offset));
                }
                let mask = match index {
                    0 => 0x0FFF,
                    5 => 0x7FFF,
                    6 => 0x03FF,
                    8 => 0x7BFF,
                    10 => 0x007F,
                    11 if slot >= 18 => 0xFF00, // No EFREG/EXTS output on these slots.
                    _ => u16::MAX,
                };
                self.slots[slot][index] = value & mask;
                if index == 9 && value & 0x8000 != 0 {
                    self.lfo[slot].reset();
                }
                if index == 0 && value & 0x1000 != 0 {
                    for i in 0..32 {
                        if self.slots[i][0] & 0x800 != 0 {
                            if !self.voices[i].active || self.voices[i].envelope.releasing() {
                                self.voices[i] = Voice {
                                    generation: self.voices[i].generation.wrapping_add(1),
                                    active: true,
                                    phase: 0,
                                    call_address: 0,
                                    reverse: false,
                                    stopped: false,
                                    envelope: envelope::Envelope::key_on(),
                                };
                            }
                        } else {
                            self.voices[i].generation = self.voices[i].generation.wrapping_add(1);
                            self.voices[i]
                                .envelope
                                .release(self.slots[i][4] & 0x20 != 0);
                        }
                    }
                }
            }
            0..=0x3FF => (), // Unused slot padding has no write function.
            0x400 => {
                // ST-077 §4.2: bit 8 selects the DAC interface width.
                // Retain it across byte writes. Our PCM endpoint stays i16.
                if value & !0x30F != 0 {
                    return Err(Self::error(offset));
                }
                self.common[0] = value;
            }
            0x402 => self.common[1] = value & 0x1FF,
            0x406 => {
                let fifo = self.midi_out.get_mut();
                if fifo.len() == 4 {
                    return Err(Self::error(offset));
                }
                fifo.push_back(value as u8);
                self.pending.set(self.pending.get() & !0x200);
                self.main_pending.set(self.main_pending.get() & !0x200);
            }
            0x408 => self.common[4] = value & 0xF800,
            0x412 => self.common[9] = value & 0xFFFE,
            0x414 => self.common[10] = value & 0xFFFE,
            0x416 => {
                // ST-077 §4.2, table4.40: writing DEXE=0 has no effect
                // on execution. Only completion clears a running transfer.
                let executing = self.common[11] & 0x1000;
                self.common[11] = (value & 0x6FFE) | executing;
                if value & 0x1000 != 0 {
                    self.common[11] |= 0x1000;
                    self.dma_remaining = value & 0xFFE;
                }
            }
            0x418..=0x41C => {
                let timer = ((offset - 0x418) / 2) as usize;
                self.common[12 + timer] = value & 0x7FF;
                self.timer_phase[timer] = 0;
            }
            0x41E | 0x42A => self.common[((offset - 0x400) / 2) as usize] = value & 0x7FF,
            0x420 => self.pending.set(self.pending.get() | (value & 0x20)),
            0x42C => self
                .main_pending
                .set(self.main_pending.get() | (value & 0x20)),
            0x422 => self.pending.set(self.pending.get() & !value),
            0x42E => self.main_pending.set(self.main_pending.get() & !value),
            0x424 | 0x426 | 0x428 => self.common[((offset - 0x400) / 2) as usize] = value & 255,
            0x600..=0x67E => self.stack.data[((offset - 0x600) / 2) as usize] = value as i16,
            0x700..=0xEDE => self.dsp.write(offset, value)?,
            _ => return Err(Self::error(offset)),
        }
        Ok(())
    }
    fn request(&self, bit: u16) {
        self.pending.set(self.pending.get() | bit);
        self.main_pending.set(self.main_pending.get() | bit);
    }
    pub fn interrupt_level(&self) -> u8 {
        let sources = self.pending.get() & self.common[15];
        if sources == 0 {
            return 0;
        }
        (0..11)
            .filter(|b| sources & (1 << b) != 0)
            .map(|b| {
                let bit = 1 << b.min(7);
                u8::from(self.common[18] & bit != 0)
                    | (u8::from(self.common[19] & bit != 0) << 1)
                    | (u8::from(self.common[20] & bit != 0) << 2)
            })
            .max()
            .unwrap_or(0)
    }
    pub fn main_interrupt(&self) -> bool {
        self.main_pending.get() & self.common[21] != 0
    }
    pub fn receive_midi(&self, byte: u8) -> bool {
        if self.reset_held {
            return false;
        }
        let mut fifo = self.midi_in.borrow_mut();
        if fifo.len() == 4 {
            self.midi_overflow.set(true);
            return false;
        }
        let empty = fifo.is_empty();
        fifo.push_back(byte);
        if empty {
            self.request(8);
        }
        true
    }
    /// Completed serial characters, never a host-driven FIFO drain. The
    /// standard console leaves these pins unconnected (ST-077 fig.4.59).
    pub fn take_midi_output(&self) -> Option<u8> {
        self.midi_sent.borrow_mut().pop_front()
    }
    fn midi_clocks_to_event(&self) -> u32 {
        if self.midi_out.borrow().is_empty() {
            u32::MAX
        } else {
            (REFERENCE_HZ * 10 - self.midi_phase).div_ceil(31_250) as u32
        }
    }
    fn advance_midi(&mut self, clocks: u32) {
        if self.midi_out.get_mut().is_empty() {
            return;
        }
        // MIDI 8-N-1: one byte occupies ten serial bits at 31.25 kbit/s.
        // Carry the rational phase across characters, including native/Wasm.
        self.midi_phase += u64::from(clocks) * 31_250;
        while self.midi_phase >= REFERENCE_HZ * 10 {
            self.midi_phase -= REFERENCE_HZ * 10;
            if let Some(byte) = self.midi_out.get_mut().pop_front() {
                let sent = self.midi_sent.get_mut();
                if sent.len() == 256 {
                    sent.pop_front();
                }
                sent.push_back(byte);
            }
            if self.midi_out.get_mut().is_empty() {
                self.midi_phase = 0;
                self.request(0x200);
                break;
            }
        }
    }
    /// Frame edges reset output/effects; PCM operands are captured only by
    /// their individually granted DRAM reads (ST-077 §3.2/fig.3.2).
    fn begin_sample(&mut self) {
        self.frame_mix = [0; 2];
        if self.reset_held {
            return;
        }
        self.dsp.begin_sample();
    }
    #[inline(always)]
    fn dsp_step(
        &mut self,
        step: usize,
        ram: &mut [u8],
        undo: Option<&mut checkpoint::RamUndo>,
    ) -> Result<(), BusError> {
        if !self.reset_held && !self.dsp.quiescent() {
            if let Some(undo) = undo {
                self.dsp.step_recorded(
                    step,
                    ram,
                    self.ram_config(),
                    self.common[1],
                    self.external,
                    Some(undo),
                )?;
            } else {
                self.dsp
                    .step(step, ram, self.ram_config(), self.common[1], self.external)?;
            }
        }
        Ok(())
    }
    fn end_sample(&mut self) {
        if self.reset_held {
            self.push_output([0; 2]);
            return;
        }
        for timer in 0..3 {
            let index = 12 + timer;
            let prescale = 1 << ((self.common[index] >> 8) & 7);
            self.timer_phase[timer] += 1;
            if self.timer_phase[timer] >= prescale {
                self.timer_phase[timer] = 0;
                // The 8-bit up-counter wraps and keeps running; each pass
                // through FFh raises its interrupt, whether or not software
                // reloads TIMx (Mednafen's hardware-tested SCSP model).
                let count = (self.common[index] + 1) & 255;
                self.common[index] = (self.common[index] & !255) | count;
                if count == 255 {
                    self.request(1 << (6 + timer));
                }
            }
        }
        self.request(0x400);
        let mut mix = self.frame_mix;
        self.dsp.end_sample();
        for (channel, sample) in self.dsp.effects.into_iter().enumerate() {
            let routing = self.slots[channel][11];
            let send = (routing >> 5) & 7;
            let pan = routing & 31;
            mix_sample(&mut mix, sample, send, pan);
        }
        // ST-077 table 4.31: EXTS0/1 use slot 16/17 EFSDL/EFPAN.
        for (channel, sample) in self.external.into_iter().enumerate() {
            let routing = self.slots[16 + channel][11];
            let send = (routing >> 5) & 7;
            let pan = routing & 31;
            let level = if send == 0 {
                0
            } else {
                i64::from(sample) << (send - 1)
            } / 64;
            const PAN: [i64; 16] = [
                32768, 23170, 16384, 11585, 8192, 5793, 4096, 2896, 2048, 1448, 1024, 724, 512,
                362, 256, 0,
            ];
            mix[0] += level * if pan < 16 { PAN[pan as usize] } else { 32768 } / 32768;
            mix[1] += level
                * if pan >= 16 {
                    PAN[(pan - 16) as usize]
                } else {
                    32768
                }
                / 32768;
        }
        self.push_output(mix);
    }
    /// Keep at most the buffered frames `push_output` keeps, dropping the oldest.
    #[cfg(any(test, feature = "sound-worker"))]
    pub(crate) fn trim_output(&mut self) {
        while self.output.len() > BUFFER_FRAMES * 2 {
            self.output.pop_front();
            self.output.pop_front();
            self.dropped += 1;
        }
    }
    /// MCIEB: the Main interrupt sources that reach the SCU.
    #[cfg(any(test, feature = "sound-worker"))]
    pub(crate) fn main_interrupt_enables(&self) -> u16 {
        self.common[21]
    }
    fn push_output(&mut self, mix: [i64; 2]) {
        if self.output.len() >= BUFFER_FRAMES * 2 {
            self.output.pop_front();
            self.output.pop_front();
            self.dropped += 1;
        }
        // Sega sound FAQ Overview: nominal 3 dB steps for all sources.
        // Model each two steps as binary half amplitude (ST-077 definitions,
        // p.ii), nearest Q15 coefficient; signed division truncates toward zero.
        // These are deterministic model coefficients, not measured DAC values.
        // ST-077 §4.2 p.88: attenuation cannot undo upstream clipping.
        // Full mapping, error bound and latch convention: docs/scsp-mvol.md.
        const GAIN: [i64; 16] = [
            0, 256, 362, 512, 724, 1024, 1448, 2048, 2896, 4096, 5793, 8192, 11585, 16384, 23170,
            32768,
        ];
        let gain = GAIN[(self.common[0] & 15) as usize];
        // DAC18B sends the 16-bit result two bits higher in an 18-bit word,
        // and the console's converter takes the low sixteen: the sound is
        // four times as loud and wraps beyond a quarter of full scale
        // (reference SCSPs: Mednafen/Beetle Saturn and Ymir shift the
        // clamped sample left by two into a 16-bit output). Titles that set
        // the bit mix their sources a quarter as loud.
        let shift = self.common[0] >> 7 & 2;
        for value in mix {
            let value = value.clamp(-32768, 32767) * gain / 32768;
            self.output.push_back((value << shift) as i16);
        }
        self.generated += 1;
    }
    #[cfg(test)]
    fn sample(&mut self, ram: &mut [u8]) -> Result<(), BusError> {
        for step in 0..128 {
            self.sample_cycle(step, ram)?;
        }
        Ok(())
    }
    pub(crate) fn discard_cd_audio(&mut self) {
        // An SCSP sample can straddle the host cover boundary.
        self.external = [0; 2];
        self.output.clear();
    }

    pub fn drain(&mut self, frames: usize) -> Vec<i16> {
        let count = frames
            .min(BUFFER_FRAMES)
            .saturating_mul(2)
            .min(self.output.len());
        self.output.drain(..count).collect()
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Sound {
    #[cfg(any(test, feature = "kernel-experiment"))]
    #[serde(skip)]
    domain_trace: Option<std::rc::Rc<std::cell::RefCell<domain::Trace>>>,
    #[cfg(any(test, feature = "sound-worker"))]
    #[serde(skip)]
    projection: Option<forecast::Projection>,
    pub cpu: M68k,
    #[serde(with = "serde_bytes")]
    pub ram: Vec<u8>,
    pub scsp: Scsp,
    pub enabled: bool,
    pub(crate) time: u64,
    cpu_ticks: u64,
    cpu_origin: u64,
    next_cpu: u64,
    first_cpu_request: Option<u64>,
    ram_busy_until: u64,
    memory: memory::Controller,
    scsp_tick: u64,
    reset_output_start: Option<u64>,
    reset_output_end: Option<u64>,
    transactions: transactions::Transactions,
    /// Relaxed playback hands over at the next 68K instruction boundary.
    stop_at_boundary: bool,
    /// A remote interval's external input, for the slice that captures it
    /// (`sound::remote`): the samples Main took from the CD block. Not
    /// Sound's own state.
    #[cfg(any(test, feature = "sound-worker"))]
    #[serde(skip)]
    cd_feed: VecDeque<[i16; 2]>,
}
impl Default for Sound {
    fn default() -> Self {
        Self {
            #[cfg(any(test, feature = "kernel-experiment"))]
            domain_trace: None,
            #[cfg(any(test, feature = "sound-worker"))]
            projection: None,
            cpu: M68k::default(),
            ram: vec![0; SOUND_RAM_SIZE],
            scsp: Scsp::default(),
            enabled: false,
            time: 0,
            cpu_ticks: 0,
            cpu_origin: 0,
            next_cpu: u64::MAX,
            first_cpu_request: None,
            ram_busy_until: 0,
            memory: memory::Controller::default(),
            scsp_tick: 0,
            reset_output_start: None,
            reset_output_end: None,
            transactions: transactions::Transactions::default(),
            stop_at_boundary: false,
            #[cfg(any(test, feature = "sound-worker"))]
            cd_feed: VecDeque::new(),
        }
    }
}
struct SoundBus<'a> {
    ram: &'a mut Vec<u8>,
    scsp: &'a mut Scsp,
}
impl Memory for SoundBus<'_> {
    fn read8(&self, address: u32) -> Result<u8, BusError> {
        if address < SOUND_RAM_SIZE as u32 {
            return Ok(self.scsp.ram_config().read8(self.ram, address as usize));
        }
        if (0x100000..0x101000).contains(&address) {
            return self.scsp.read8(address - 0x100000);
        }
        Err(BusError::Unmapped { address, width: 1 })
    }
    fn read16(&self, address: u32) -> Result<u16, BusError> {
        if address & 1 != 0 {
            return Err(BusError::Unaligned { address, width: 2 });
        }
        if address < SOUND_RAM_SIZE as u32 {
            return Ok(self.scsp.ram_config().read16(self.ram, address as usize));
        }
        if (0x100000..0x101000).contains(&address) {
            return self.scsp.read16(address - 0x100000);
        }
        Ok(u16::from(self.read8(address)?) << 8 | u16::from(self.read8(address + 1)?))
    }
    fn read32(&self, address: u32) -> Result<u32, BusError> {
        Ok(u32::from(self.read16(address)?) << 16 | u32::from(self.read16(address + 2)?))
    }
    fn write8(&mut self, address: u32, value: u8) -> Result<(), BusError> {
        if address < SOUND_RAM_SIZE as u32 {
            self.scsp
                .ram_config()
                .write8(self.ram, address as usize, value);
            return Ok(());
        }
        if (0x100000..0x101000).contains(&address) {
            // Byte lane updates preserve the internal register latch, not a read
            // of write-only/status registers (which could pop MIDI or start DMA).
            return self.scsp.write8(address - 0x100000, value);
        }
        Err(BusError::Unmapped { address, width: 1 })
    }
    fn write16(&mut self, address: u32, value: u16) -> Result<(), BusError> {
        if address & 1 != 0 {
            return Err(BusError::Unaligned { address, width: 2 });
        }
        if address < SOUND_RAM_SIZE as u32 {
            self.scsp
                .ram_config()
                .write16(self.ram, address as usize, value);
            return Ok(());
        }
        if (0x100000..0x101000).contains(&address) {
            return self.scsp.write16(address - 0x100000, value);
        }
        self.write8(address, (value >> 8) as u8)?;
        self.write8(address + 1, value as u8)
    }
    fn write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        self.write16(address, (value >> 16) as u16)?;
        self.write16(address + 2, value as u16)
    }
}
impl Scsp {
    fn midi_status(&self) -> u16 {
        let input = self.midi_in.borrow();
        let output = self.midi_out.borrow();
        u16::from(output.len() == 4) << 12
            | u16::from(output.is_empty()) << 11
            | u16::from(self.midi_overflow.get()) << 10
            | u16::from(input.len() == 4) << 9
            | u16::from(input.is_empty()) << 8
    }
    pub fn read8(&self, offset: u32) -> Result<u8, BusError> {
        if offset == 0x404 {
            return Ok((self.midi_status() >> 8) as u8);
        }
        let word = self.read16(offset & !1)?;
        Ok(if offset & 1 == 0 {
            (word >> 8) as u8
        } else {
            word as u8
        })
    }
    pub fn write8(&mut self, offset: u32, value: u8) -> Result<(), BusError> {
        if offset == 0x406 {
            return Ok(());
        } // MIDI data is on the low byte lane.
        let aligned = offset & !1;
        let old = if offset < 0x400 && offset & 31 < 24 {
            self.slots[(offset / 32) as usize][(offset as usize & 31) / 2]
        } else if (0x400..0x430).contains(&offset) {
            self.common[((offset - 0x400) / 2) as usize]
        } else if (0x600..0xEE0).contains(&offset) {
            self.read16(aligned)?
        } else {
            return Err(Self::error(offset));
        };
        let word = if offset & 1 == 0 {
            (old & 255) | (u16::from(value) << 8)
        } else {
            (old & 0xFF00) | u16::from(value)
        };
        self.write16(aligned, word)
    }
}
impl Sound {
    fn scheduler_valid(&self) -> bool {
        // Both paths retire every SCSP slot through the capture time. Leave
        // room for the next advance before multiplying untrusted counters.
        if self.time > u64::MAX / DSP_HZ - u64::from(u32::MAX)
            || self.scsp_tick != self.time * DSP_HZ / REFERENCE_HZ
            || self.ram_busy_until > ((self.scsp_tick + 1) * REFERENCE_HZ).div_ceil(DSP_HZ)
            || self.scsp.midi_phase >= REFERENCE_HZ * 10
            || self.cpu_origin > self.time
            || self.cpu_ticks > u64::MAX / REFERENCE_HZ - u64::from(u32::MAX)
        {
            return false;
        }
        let cpu_edge = |ticks: u64| self.cpu_origin + (ticks * REFERENCE_HZ).div_ceil(SOUND_CPU_HZ);
        if self.enabled {
            if self.cpu_ticks < 20
                || self.next_cpu != cpu_edge(self.cpu_ticks)
                || self.next_cpu <= self.time
                || self.next_cpu - self.time > (256 * REFERENCE_HZ).div_ceil(SOUND_CPU_HZ)
                || self.first_cpu_request != (self.time < cpu_edge(16)).then(|| cpu_edge(16))
                || (self.first_cpu_request.is_some() && self.cpu_ticks != 20)
            {
                return false;
            }
        } else if self.next_cpu != u64::MAX || self.first_cpu_request.is_some() {
            return false;
        }

        // RESET can outlive SNDOFF. Even then the external pulse must end
        // within 124 CPU cycles of assertion and cannot strand the SCSP.
        match (self.reset_output_start, self.reset_output_end) {
            (None, None) => !self.scsp.reset_held,
            (start, Some(end)) => {
                let pulse = 124 * REFERENCE_HZ;
                let from = start.unwrap_or(self.time);
                self.scsp.reset_held == start.is_none()
                    && start.is_none_or(|at| {
                        at > self.time
                            && at - self.time <= (4 * REFERENCE_HZ).div_ceil(SOUND_CPU_HZ)
                            && end >= at + pulse / SOUND_CPU_HZ
                    })
                    && end > from
                    && end - from <= pulse.div_ceil(SOUND_CPU_HZ)
            }
            _ => false,
        }
    }

    pub(crate) fn state_valid(&self) -> bool {
        self.scheduler_valid()
            && self.ram.len() == SOUND_RAM_SIZE
            // Settling a delayed remote owner can replay several drains of
            // PCM. The state envelope bounds the whole queue, BUFFER_FRAMES
            // only limits a single drain of that backlog.
            && self.scsp.output.len().is_multiple_of(2)
            && self.scsp.stack.state_valid()
            && self.scsp.dma_state_valid()
            && self.scsp.dsp.state_valid()
            && self.scsp.pcm_state_valid(self.scsp_tick)
            && self.transactions.request_valid(self)
            && self
                .memory
                .state_valid(if self.first_cpu_request.is_some() {
                    None // Initial reset cycles precede the first vector fetch.
                } else {
                    self.transactions.ram_request(self.cpu.state.pc)
                })
    }

    #[cfg(all(
        feature = "sound-worker",
        not(any(test, feature = "kernel-experiment"))
    ))]
    pub fn domain_reference_time(&self) -> u64 {
        self.time
    }
    pub(crate) fn main_interrupt(&self) -> bool {
        #[cfg(any(test, feature = "sound-worker"))]
        if let Some(p) = &self.projection {
            return p.irq;
        }
        self.scsp.main_interrupt()
    }
    /// Main CPU/SCU and sound CPU use the same SCSP DRAM controller.
    /// A main-bus read of sound RAM or the SCSP, at the physical address.
    pub(crate) fn main_read<const N: usize>(&self, address: u32) -> Result<[u8; N], BusError> {
        let mut bytes = [0; N];
        if (SOUND_RAM..SCSP).contains(&address) {
            let offset = (address - SOUND_RAM) as usize;
            for (i, byte) in bytes.iter_mut().enumerate() {
                *byte = self.read_ram8(offset + i);
            }
            return Ok(bytes);
        }
        if N == 1 {
            let result = self.scsp.read8(address - SCSP).map(u32::from);
            #[cfg(any(test, feature = "kernel-experiment"))]
            self.record_domain_scsp(false, address - SCSP, 1, &result);
            bytes[0] = result? as u8;
        } else {
            for (i, pair) in bytes.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let offset = address - SCSP + i as u32 * 2;
                let result = self.scsp.read16(offset).map(u32::from);
                #[cfg(any(test, feature = "kernel-experiment"))]
                self.record_domain_scsp(false, offset, 2, &result);
                pair.copy_from_slice(&(result? as u16).to_be_bytes());
            }
        }
        Ok(bytes)
    }
    /// A main-bus write to sound RAM or the SCSP, at the physical address.
    pub(crate) fn main_write(&mut self, address: u32, bytes: &[u8]) -> Result<(), BusError> {
        if (SOUND_RAM..SCSP).contains(&address) {
            let offset = (address - SOUND_RAM) as usize;
            for (i, byte) in bytes.iter().enumerate() {
                self.write_ram8(offset + i, *byte);
            }
            return Ok(());
        }
        if bytes.len() == 1 {
            let result = self.scsp.write8(address - SCSP, bytes[0]);
            #[cfg(any(test, feature = "kernel-experiment"))]
            self.record_domain_scsp(
                true,
                address - SCSP,
                1,
                &result
                    .as_ref()
                    .map(|()| u32::from(bytes[0]))
                    .map_err(Clone::clone),
            );
            return result;
        }
        for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
            let offset = address - SCSP + i as u32 * 2;
            let value = u16::from_be_bytes(*pair);
            let result = self.scsp.write16(offset, value);
            #[cfg(any(test, feature = "kernel-experiment"))]
            self.record_domain_scsp(
                true,
                offset,
                2,
                &result
                    .as_ref()
                    .map(|()| u32::from(value))
                    .map_err(Clone::clone),
            );
            result?;
        }
        Ok(())
    }

    pub fn read_ram8(&self, address: usize) -> u8 {
        let value = self.scsp.ram_config().read8(&self.ram, address);
        #[cfg(any(test, feature = "kernel-experiment"))]
        self.record_domain_event(1, [address as u32, 1, u32::from(value), 0]);
        value
    }
    pub fn write_ram8(&mut self, address: usize, value: u8) {
        self.scsp.ram_config().write8(&mut self.ram, address, value);
        #[cfg(any(test, feature = "kernel-experiment"))]
        self.record_domain_event(2, [address as u32, 1, u32::from(value), 0]);
    }
    /// ST-077 §3.2/fig3.2: PCM, DSP, refresh and internal DMA precede the
    /// main and sound CPU. Each owns one of the 128 DRAM cycles/Fs.
    #[cfg(test)]
    pub(crate) fn ram_busy(&self) -> bool {
        self.time < self.ram_busy_until
    }
    fn next_scsp_tick(&self) -> u64 {
        let mut tick = self.scsp_tick + 1;
        // An untouched DSP executes no instructions. Keep source-capture and
        // output edges, skipping only empty intervening execution slots. A live
        // MPRO write immediately exposes the next slot at the current phase.
        if !self.scsp.dma_active()
            && self.scsp.pcm_quiescent()
            && self.scsp.refresh_pending == 0
            && !self.memory.pending()
            && self.scsp.memory_owner.is_none()
        {
            // Idle OP1/OP2/LFO/stack edges remain distributed. A mid-sample
            // KEYON joins its next slot without replaying or batching work.
            let frame = (tick - 1) & !127;
            let phase = tick - frame;
            // OP/LFO slots are 1,5,...,125, followed by 127 and 128.
            // Round directly to the next slot instead of scanning from 1
            // at every CPU/bus boundary. Keep the two terminal edges distinct.
            let next = if phase <= 125 {
                ((phase + 2) & !3) + 1
            } else {
                phase.max(127)
            };
            let dsp = self.scsp.dsp.idle_zero_steps(((tick - 1) & 127) as usize);
            tick = (tick + u64::from(dsp)).min(frame + next);
        }
        tick
    }
    fn scsp_deadline(&self) -> u64 {
        (self.next_scsp_tick() * REFERENCE_HZ).div_ceil(DSP_HZ)
    }
    /// Validated DSP/PCM work cannot signal or fault the SH-2 with MCIEB and
    /// DMA disabled. Every synthesis, refresh and MIDI edge still executes;
    /// only its independent scheduling within cache-only CPU work is batched.
    pub(crate) fn cached_lookahead_allowed(&self) -> bool {
        #[cfg(any(test, feature = "sound-worker"))]
        if self.projection.is_some() {
            return false;
        }
        self.scsp.common[21] == 0
            && !self.scsp.dma_active()
            && self.scsp.dsp.program_cannot_fault()
            && !self.transactions.control_write_pending()
            && self.reset_output_start.is_none()
            && self.reset_output_end.is_none()
    }
    /// Run until a sound instruction queues its first control write/reset.
    /// The write itself remains behind a four-clock bus phase. Cached SH-2
    /// retirement points let the caller finish strictly before that phase.
    pub(crate) fn cached_lookahead(&mut self, clocks: u32) -> Result<u32, BusError> {
        let start = self.time;
        self.advance_domain_until_control(clocks, None, true)?;
        Ok((self.time - start) as u32)
    }
    /// Only query immediately after lookahead, with no intervening Sound
    /// mutation. A normal completion drained every equal-edge event already.
    pub(crate) fn cached_lookahead_settled(&self) -> bool {
        !self.transactions.control_write_pending()
            && self.reset_output_start.is_none()
            && self.reset_output_end.is_none()
    }
    pub(crate) fn cached_cpu_deadline(&self) -> u32 {
        #[cfg(any(test, feature = "sound-worker"))]
        if let Some(p) = &self.projection {
            return (p.through - self.time).min(u64::from(u32::MAX)) as u32;
        }
        if self.scsp.common[21] == 0
            && !self.scsp.dma_active()
            && self.scsp.dsp.program_cannot_fault()
        {
            let next_write = if self.transactions.control_write_pending() {
                self.next_cpu
            } else {
                self.next_cpu
                    .saturating_add((4 * REFERENCE_HZ) / SOUND_CPU_HZ)
            };
            next_write
                .min(self.reset_output_start.unwrap_or(u64::MAX))
                .min(self.reset_output_end.unwrap_or(u64::MAX))
                .saturating_sub(self.time)
                .min(u64::from(u32::MAX)) as u32
        } else {
            self.clocks_to_event()
        }
    }

    pub(crate) fn clocks_to_event(&self) -> u32 {
        #[cfg(any(test, feature = "sound-worker"))]
        if let Some(p) = &self.projection {
            return (p.through - self.time).min(u64::from(u32::MAX)) as u32;
        }
        (self
            .scsp_deadline()
            .min(self.next_cpu)
            .min(self.first_cpu_request.unwrap_or(u64::MAX))
            .min(self.reset_output_start.unwrap_or(u64::MAX))
            .min(self.reset_output_end.unwrap_or(u64::MAX))
            - self.time)
            .min(u64::from(self.scsp.midi_clocks_to_event())) as u32
    }
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), BusError> {
        #[cfg(any(test, feature = "sound-worker"))]
        assert!(
            self.projection.is_none(),
            "sound control requires canonical ownership"
        );
        #[cfg(any(test, feature = "kernel-experiment"))]
        self.record_domain_event(8, [u32::from(enabled), 0, 0, 0]);
        if enabled && !self.enabled {
            self.cpu.assert_reset();
            self.memory.cancel(memory::Owner::Cpu);
            self.transactions = transactions::Transactions::reset();
            // MC68000UM §5.5 fig.5-30/table8-14: sixteen internal clocks,
            // then six distinct four-clock reads (SSP, PC, two prefetches).
            // No vector is sampled until its bus cycle completes.
            self.first_cpu_request = Some(self.time + (16 * REFERENCE_HZ).div_ceil(SOUND_CPU_HZ));
            self.cpu_ticks = 20;
            self.cpu_origin = self.time;
            self.next_cpu = self.time + (20 * REFERENCE_HZ).div_ceil(SOUND_CPU_HZ);
        } else if !enabled {
            self.cpu.assert_reset();
            self.memory.cancel(memory::Owner::Cpu);
            self.transactions = transactions::Transactions::default();
            self.next_cpu = u64::MAX;
            self.first_cpu_request = None;
            // An already asserted RESET output finishes its external pulse;
            // canceling the CPU must not strand the devices in reset.
        }
        self.enabled = enabled;
        Ok(())
    }
    pub fn advance(&mut self, clocks: u32) -> Result<(), BusError> {
        self.advance_domain(clocks, None)
    }
    pub fn advance_with_cd(
        &mut self,
        clocks: u32,
        cd: &mut crate::cd::CdBlock,
    ) -> Result<(), BusError> {
        #[cfg(any(test, feature = "kernel-experiment"))]
        if self.domain_trace.is_some() && !cd.audio_quiet() {
            self.record_domain_event(0, [2, 0, 0, 0]);
        }
        self.advance_domain(clocks, Some(cd))
    }
    fn advance_domain(
        &mut self,
        clocks: u32,
        cd: Option<&mut crate::cd::CdBlock>,
    ) -> Result<(), BusError> {
        #[cfg(any(test, feature = "sound-worker"))]
        if let Some(p) = &self.projection {
            assert!(
                u64::from(clocks) <= p.through - self.time,
                "main crossed verified sound frontier"
            );
            self.time += u64::from(clocks);
            return Ok(());
        }
        self.advance_domain_until_control(clocks, cd, false)
    }
    fn advance_domain_until_control(
        &mut self,
        clocks: u32,
        cd: Option<&mut crate::cd::CdBlock>,
        stop_control: bool,
    ) -> Result<(), BusError> {
        self.advance_domain_recorded(clocks, cd, stop_control, None)
    }
    fn advance_domain_recorded(
        &mut self,
        clocks: u32,
        cd: Option<&mut crate::cd::CdBlock>,
        stop_control: bool,
        undo: Option<&mut checkpoint::RamUndo>,
    ) -> Result<(), BusError> {
        self.advance_domain_observed(clocks, cd, stop_control, undo, |_, _| {})
    }
    fn advance_domain_observed(
        &mut self,
        clocks: u32,
        mut cd: Option<&mut crate::cd::CdBlock>,
        stop_control: bool,
        mut undo: Option<&mut checkpoint::RamUndo>,
        mut observe: impl FnMut(u64, bool),
    ) -> Result<(), BusError> {
        // Main-CPU MMIO may have changed output since the previous advance.
        self.sample_interrupt_input();
        observe(self.time, self.scsp.main_interrupt());
        let mut target = self.time + u64::from(clocks);
        let mut now = self.time;
        loop {
            let next_midi = now + u64::from(self.scsp.midi_clocks_to_event());
            let tick = self.next_scsp_tick();
            let next_scsp = (tick * REFERENCE_HZ).div_ceil(DSP_HZ);
            let deadline = self
                .next_cpu
                .min(next_scsp)
                .min(self.first_cpu_request.unwrap_or(u64::MAX))
                .min(next_midi)
                .min(self.reset_output_start.unwrap_or(u64::MAX))
                .min(self.reset_output_end.unwrap_or(u64::MAX));
            if deadline > target {
                break;
            }
            self.scsp.advance_midi((deadline - now) as u32);
            // Serial output can change before a CPU boundary at this deadline.
            self.sample_interrupt_input();
            if deadline < next_scsp {
                // Empty slots elapsed before this CPU/MIDI/reset event. A
                // first MPRO write at the edge must not execute them again.
                self.scsp_tick = deadline * DSP_HZ / REFERENCE_HZ;
            } else {
                // Skipped idle ticks are already elapsed. A reset at this
                // deadline can change the schedule before this tick is used.
                self.scsp_tick = tick - 1;
            }
            now = deadline;
            if Some(deadline) == self.reset_output_start {
                self.memory.reset_main();
                self.memory.cancel(memory::Owner::Cpu);
                self.scsp.set_reset(true);
                self.ram_busy_until = 0;
                self.reset_output_start = None;
            } else if Some(deadline) == self.reset_output_end {
                self.scsp.set_reset(false);
                self.reset_output_end = None;
            } else if deadline == next_scsp {
                self.scsp_tick = tick;
                let step = ((tick - 1) & 127) as usize;
                if step == 0 {
                    self.scsp.external = match cd.as_deref_mut() {
                        Some(cd) => cd.audio_sample(),
                        None => self.fed_sample(),
                    };
                }
                if let Some(undo) = undo.as_deref_mut() {
                    self.memory
                        .complete_recorded(&mut self.ram, tick, Some(undo));
                } else {
                    self.memory.complete(&mut self.ram, tick);
                }
                if let Some(owner) = self.scsp.memory_owner.take() {
                    self.memory.record(tick, owner, true);
                }
                let internal = if let Some(undo) = undo.as_deref_mut() {
                    self.scsp
                        .sample_cycle_recorded(step, &mut self.ram, Some(undo))?
                } else {
                    self.scsp.sample_cycle(step, &mut self.ram)?
                };
                let owner = if internal {
                    let owner = self.scsp.memory_owner.unwrap();
                    self.memory.record(tick, owner, false);
                    Some(owner)
                } else if !self.scsp.reset_held {
                    self.memory.grant(self.scsp.ram_config(), tick)
                } else {
                    None
                };
                if owner.is_some() {
                    self.ram_busy_until = ((tick + 1) * REFERENCE_HZ).div_ceil(DSP_HZ);
                }
            } else if Some(deadline) == self.first_cpu_request {
                self.first_cpu_request = None;
                if let Some(request) = self.transactions.ram_request(self.cpu.state.pc) {
                    self.memory.submit(memory::Owner::Cpu, request);
                }
            } else if deadline == self.next_cpu {
                if let Some(request) = self.transactions.ram_request(self.cpu.state.pc) {
                    self.memory.submit(memory::Owner::Cpu, request);
                }
                if self.transactions.ram_request(self.cpu.state.pc).is_some()
                    && !self.memory.ready(memory::Owner::Cpu)
                {
                    // Interface wait states stay on the sound-CPU clock. An
                    // external request is never itself a DRAM grant.
                    self.transactions.stall(1);
                    self.cpu_ticks += 1;
                } else {
                    self.advance_cpu_cycle();
                    self.cpu.reset_output = false;
                    if let Some(request) = self.transactions.ram_request(self.cpu.state.pc) {
                        self.memory.submit(memory::Owner::Cpu, request);
                    }
                }
                self.next_cpu =
                    self.cpu_origin + (self.cpu_ticks * REFERENCE_HZ).div_ceil(SOUND_CPU_HZ);
            }
            // Device events and completed CPU MMIO update pins during replay.
            self.sample_interrupt_input();
            observe(now, self.scsp.main_interrupt());
            if stop_control
                && (self.transactions.control_write_pending()
                    || self.reset_output_start.is_some()
                    || self.reset_output_end.is_some())
            {
                target = now;
                break;
            }
            if self.stop_at_boundary && self.fast_boundary() {
                target = now;
                break;
            }
        }
        self.scsp.advance_midi((target - now) as u32);
        self.sample_interrupt_input();
        self.scsp_tick = target * DSP_HZ / REFERENCE_HZ;
        self.time = target;
        observe(target, self.scsp.main_interrupt());
        Ok(())
    }
    /// Relaxed playback: execute whole 68K instructions with immediate
    /// memory and complete each SCSP sample's remaining slots together.
    /// RAM arbitration between the 68K, SCSP and main bus is not modeled.
    pub(crate) fn advance_fast(
        &mut self,
        clocks: u32,
        mut cd: Option<&mut crate::cd::CdBlock>,
    ) -> Result<(), BusError> {
        #[cfg(any(test, feature = "sound-worker"))]
        if self.projection.is_some() {
            return self.advance_domain(clocks, cd);
        }
        let target = self.time + u64::from(clocks);
        // Finish an instruction or reset sequence begun by the exact path.
        if !self.fast_boundary() {
            self.stop_at_boundary = true;
            let result = self.advance_domain_recorded(clocks, cd.as_deref_mut(), false, None);
            self.stop_at_boundary = false;
            result?;
            if self.time >= target || !self.fast_boundary() {
                return self.advance_domain_recorded((target - self.time) as u32, cd, false, None);
            }
        }
        let clocks = (target - self.time) as u32;
        // As in the exact path, slots up to the current tick have executed.
        let target_tick = target * DSP_HZ / REFERENCE_HZ;
        loop {
            let end_tick = ((self.scsp_tick | 127) + 1).min(target_tick);
            let limit = (end_tick * REFERENCE_HZ).div_ceil(DSP_HZ).min(target);
            while self.next_cpu <= limit {
                self.sample_interrupt_input();
                let cycles = self.cpu.step_unrecorded(&mut SoundBus {
                    ram: &mut self.ram,
                    scsp: &mut self.scsp,
                });
                self.cpu_ticks += u64::from(cycles.max(4));
                self.next_cpu =
                    self.cpu_origin + (self.cpu_ticks * REFERENCE_HZ).div_ceil(SOUND_CPU_HZ);
            }
            if self.scsp_tick >= end_tick {
                break;
            }
            let start = (self.scsp_tick & 127) as usize;
            let end = start + (end_tick - self.scsp_tick) as usize;
            if start == 0 {
                self.scsp.external = match cd.as_deref_mut() {
                    Some(cd) => cd.audio_sample(),
                    None => self.fed_sample(),
                };
            }
            self.scsp.relaxed_cycles(start, end, &mut self.ram)?;
            self.scsp_tick = end_tick;
            self.sample_interrupt_input();
        }
        // CPU cycles past the last slot still precede the target.
        while self.next_cpu <= target {
            self.sample_interrupt_input();
            let cycles = self.cpu.step_unrecorded(&mut SoundBus {
                ram: &mut self.ram,
                scsp: &mut self.scsp,
            });
            self.cpu_ticks += u64::from(cycles.max(4));
            self.next_cpu =
                self.cpu_origin + (self.cpu_ticks * REFERENCE_HZ).div_ceil(SOUND_CPU_HZ);
        }
        self.scsp.advance_midi(clocks);
        self.sample_interrupt_input();
        self.time = target;
        Ok(())
    }
    /// The SCSP tick Sound has reached: 128 to a sample period.
    #[cfg(any(test, feature = "sound-worker"))]
    #[cfg(test)]
    pub(crate) fn scsp_tick(&self) -> u64 {
        self.scsp_tick
    }
    pub(crate) fn fast_boundary(&self) -> bool {
        self.transactions.at_boundary()
            && self.first_cpu_request.is_none()
            && self.reset_output_start.is_none()
            && self.reset_output_end.is_none()
            && !self.memory.pending()
    }
    /// External input without a CD block: what a remote interval's records
    /// supplied for this sample, or silence.
    #[inline]
    fn fed_sample(&mut self) -> [i16; 2] {
        #[cfg(any(test, feature = "sound-worker"))]
        {
            self.cd_feed.pop_front().unwrap_or([0; 2])
        }
        #[cfg(not(any(test, feature = "sound-worker")))]
        {
            [0; 2]
        }
    }
    #[inline(always)]
    fn sample_interrupt_input(&mut self) {
        if self.enabled {
            self.cpu.set_interrupt(self.scsp.interrupt_level());
        }
    }
}
#[cfg(test)]
mod reset_tests;
#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "kernel-experiment"))]
pub(crate) mod domain;
#[cfg(any(test, feature = "sound-worker"))]
pub(crate) mod wire;

#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(RamConfig { four_mbit });
#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(Voice {
    generation,
    active,
    phase,
    call_address,
    reverse,
    stopped,
    envelope
});
#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(Scsp { reset_held, dsp, slots, voices, common, timer_phase, pending, main_pending, midi_in, midi_overflow, midi_out, midi_sent, midi_phase, stack, lfo, dma_remaining, dma_word, pcm_pipeline, pcm_slots, pcm_free, pcm_word, refresh_pending, memory_owner, external, frame_mix, generated, dropped, output } defaults { pcm_quiescent: Cell::new(None), #[cfg(test)] full_pcm_slots: false });
#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(Sound { cpu, scsp, enabled, time, cpu_ticks, cpu_origin, next_cpu, first_cpu_request, ram_busy_until, memory, scsp_tick, reset_output_start, reset_output_end, transactions } bytes { ram } defaults { #[cfg(any(test, feature = "kernel-experiment"))] domain_trace: None, projection: None, stop_at_boundary: false, cd_feed: VecDeque::new() });
