//! ST-077 §3.2 pp.20–21/fig.3.2: two distinct DRAM reads per slot.
//! In the emulator's numbering even cycles serve PCM, odd cycles DSP (the
//! cycle origin is rotated against fig.3.2's DSP0/PCM1 labels). One slot spans
//! four cycles; absolute MPRO/slot phase is a convention, documented in
//! docs/scsp-synthesis-pipeline.md. Addresses/format/DRAM geometry are latched at each grant, data at
//! completion. This prevents later writes from replacing an earlier operand.
use super::*;

#[derive(Clone)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Slot {
    pub slot: usize,
    pub regs: [u16; 12],
    pub attenuation: u32,
    pub lfo: synthesis::Lfo,
    pub addresses: [usize; 2],
    pub fraction: i64,
    pub samples: [i16; 2],
    pub fetch: bool,
    pub active: bool,
    phase: i64,
    reverse: bool,
    /// The waveform has ended; the EG still runs, but nothing is read.
    stopped: bool,
    envelope: envelope::Envelope,
    value: i16,
    generation: u64,
    // OP1 accepted an active voice, including one whose EG ends at OP4.
    started: bool,
}
// Only these small tokens move through OP1..OP7. Active voices retain
// their operands in a fixed pool; inactive voices still publish their
// captured stack inhibition and DSP routing at the original edges.
#[derive(Clone, Copy)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct PipelineSlot {
    slot: u8,
    inhibit: bool,
    routing: u16,
    work: u8,
}
impl PipelineSlot {
    fn new(i: usize, regs: &[u16; 12]) -> Self {
        Self {
            slot: i as u8,
            inhibit: regs[6] & 0x200 != 0,
            routing: regs[10],
            work: u8::MAX,
        }
    }
}
#[derive(Clone)]
#[cfg_attr(any(test, feature = "kernel-experiment"), derive(Debug))]
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Word {
    operand: usize,
    address: usize,
    control: u16,
    config: RamConfig,
}
pub(super) fn decode(mut sample: i16, control: u16) -> i16 {
    if control & 0x200 != 0 {
        sample ^= 0x7FFF;
    }
    if control & 0x400 != 0 {
        sample ^= i16::MIN;
    }
    sample
}
impl Scsp {
    pub(super) fn pcm_state_valid(&self, tick: u64) -> bool {
        // OP7 is consumed in the same step that shifts the pipeline. Each
        // remaining non-compact token owns exactly one pool entry.
        if self.pcm_pipeline[6].is_some() {
            return false;
        }
        let mut used = 0u8;
        for token in self.pcm_pipeline.iter().flatten() {
            if usize::from(token.slot) >= self.voices.len() {
                return false;
            }
            if token.work == u8::MAX {
                continue;
            }
            let Some(Some(slot)) = self.pcm_slots.get(usize::from(token.work)) else {
                return false;
            };
            if used & (1 << token.work) != 0
                || slot.slot != usize::from(token.slot)
                || token.routing != slot.regs[10]
                || token.inhibit != (slot.regs[6] & 0x200 != 0)
                || !(0..=0xffff).contains(&slot.fraction)
                || slot.addresses.iter().any(|&address| address >= 0x10_0000)
            {
                return false;
            }
            used |= 1 << token.work;
        }
        if self.pcm_free != (0x7f ^ used)
            || self.pcm_slots.iter().flatten().count() != used.count_ones() as usize
        {
            return false;
        }

        // Step zero is tick one. A read granted on an even step survives
        // only until the next step, and always targets OP3's latched data.
        let grant = self.pcm_slot(2).filter(|slot| slot.fetch && tick & 1 != 0);
        match (grant, &self.pcm_word) {
            (None, None) => true,
            (Some(slot), Some(word)) => {
                let operand = (tick as usize & 2) / 2;
                word.operand == operand
                    && word.address == slot.addresses[operand]
                    && word.control == slot.regs[0]
            }
            _ => false,
        }
    }

    #[inline(always)]
    fn begin_pipeline_slot(&mut self, i: usize) -> PipelineSlot {
        let mut token = PipelineSlot::new(i, &self.slots[i]);
        let compact = !self.voices[i].active;
        #[cfg(test)]
        let compact = compact && !self.full_pcm_slots;
        if compact {
            self.lfo[i].advance(self.slots[i][9]);
            return token;
        }
        let slot = self.begin_slot(i);
        let retain = slot.started;
        #[cfg(test)]
        let retain = retain || self.full_pcm_slots;
        if retain {
            assert_ne!(self.pcm_free, 0, "PCM pipeline retains at most seven slots");
            let index = self.pcm_free.trailing_zeros() as usize;
            self.pcm_free &= !(1 << index);
            debug_assert!(self.pcm_slots[index].is_none());
            self.pcm_slots[index] = Some(slot);
            token.work = index as u8;
        }
        token
    }
    pub(super) fn pcm_slot(&self, stage: usize) -> Option<&Slot> {
        let token = self.pcm_pipeline[stage]?;
        self.pcm_slots.get(usize::from(token.work))?.as_ref()
    }

    pub(super) fn begin_slot(&mut self, i: usize) -> Slot {
        self.pcm_quiescent.set(None);
        let regs = self.slots[i];
        let lfo = self.lfo[i];
        self.lfo[i].advance(regs[9]);
        let mut slot = Slot {
            slot: i,
            regs,
            attenuation: 0,
            lfo,
            addresses: [0; 2],
            fraction: 0,
            samples: [0; 2],
            fetch: false,
            active: false,
            phase: 0,
            reverse: false,
            stopped: false,
            envelope: self.voices[i].envelope,
            value: 0,
            generation: self.voices[i].generation,
            started: false,
        };
        if !self.voices[i].active {
            return slot;
        }
        let voice = &mut self.voices[i];
        let lsa = i64::from(regs[2]) << 16;
        let lea = i64::from(regs[3]) << 16;
        let looping = (regs[0] >> 5) & 3;
        let span = lea - lsa;
        // A stopped waveform keeps its EG running: key-off still releases it
        // and the slot monitor reports that release. Mednafen's SCSP clears
        // only its waveform access at a one-shot's end, keeping KYONB and
        // the EG; drivers poll the monitor to free voices.
        if voice.stopped || lea == 0 || (looping != 0 && span <= 0) {
            voice.stopped = true;
            slot.active = true;
            slot.started = true;
            slot.stopped = true;
            slot.phase = voice.phase;
            return slot;
        }
        // ST-077 figure 4.10: reverse mode skips from the attack's LSA
        // crossing to the loop end; alternative mode first traverses forward.
        if looping == 2 && !voice.reverse && voice.phase >= lsa {
            voice.phase = lea - 1 - (voice.phase - lsa);
            voice.reverse = true;
        }
        if voice.phase >= lea {
            match looping {
                0 => {
                    voice.stopped = true;
                    slot.active = true;
                    slot.started = true;
                    slot.stopped = true;
                    slot.phase = voice.phase;
                    return slot;
                }
                1 => voice.phase = lsa + (voice.phase - lsa).rem_euclid(span),
                3 => {
                    let n = (voice.phase - lea).rem_euclid(2 * span);
                    voice.reverse = n < span;
                    voice.phase = if voice.reverse {
                        lea - 1 - n
                    } else {
                        lsa + n - span
                    };
                }
                _ => unreachable!(),
            }
        }
        if voice.reverse && voice.phase < lsa {
            if looping == 2 {
                voice.phase = lea - 1 - (lsa - 1 - voice.phase).rem_euclid(span);
            } else {
                let n = (lsa - 1 - voice.phase).rem_euclid(2 * span);
                voice.reverse = n >= span;
                voice.phase = if voice.reverse {
                    lea - 1 - (n - span)
                } else {
                    lsa + n
                };
            }
        }
        slot.active = true;
        slot.started = true;
        slot.phase = voice.phase;
        slot.reverse = voice.reverse;
        let oct = ((regs[8] >> 11) & 15) as i8;
        let oct = if oct >= 8 { oct - 16 } else { oct };
        let mut step = i64::from(1024 + (regs[8] & 1023)) << 6;
        if oct >= 0 {
            step <<= oct;
        } else {
            step >>= -oct;
        }
        step = lfo.step(regs[9], step);
        voice.phase += if voice.reverse { -step } else { step };
        slot
    }

    #[inline(always)]
    fn address_slot(&mut self) {
        let Some(token) = self.pcm_pipeline[1] else {
            return;
        };
        let i = usize::from(token.slot);
        self.stack.begin_slot(i);
        self.stack.write(i, 0, token.inhibit);
        if i == 31 {
            self.stack.end_frame();
        }
        let Some(slot) = self
            .pcm_slots
            .get_mut(usize::from(token.work))
            .and_then(Option::as_mut)
        else {
            return;
        };
        if !slot.active {
            return;
        }
        let regs = slot.regs;
        // Preview the retained EG operands for DRAM suppression. Commit the
        // envelope only at OP4; this preview has no consumer-visible output.
        let mut envelope = slot.envelope;
        let attenuation = envelope.advance(
            regs[4],
            regs[5],
            regs[8],
            slot.phase >= (i64::from(regs[2]) << 16),
        );
        slot.attenuation = attenuation.unwrap_or(1023 << 16);
        slot.envelope = envelope;
        slot.active = attenuation.is_some();
        let start = (usize::from(regs[0] & 15) << 16) | usize::from(regs[1]);
        let looping = (regs[0] >> 5) & 3;
        let lfo = slot.lfo;
        let pcm8 = regs[0] & 16 != 0;
        // ST-077 §§2.2/3.1, fig.4.30 OP4: first-order interpolation
        // follows waveform reads. Interpolate decoded signed samples, not
        // addresses or mixed output. Q16 arithmetic rounds towards -infinity.
        let shift = self.stack.displacement(i, regs[7]);
        let position = slot.phase + shift;
        let index = position >> 16;
        // CA counts samples for both PCM widths. The first interpolation
        // address is the current output position, including FM displacement;
        // neither SA nor the pitch step for the next sample is part of CA.
        self.voices[i].call_address = (index as u16 >> 12) & 15;
        // A reverse phase names the upper edge of its sample interval.
        // Measure interpolation distance from that edge toward the previous
        // sample, wrapping only reverse loops and holding ping-pong ends.
        let fraction = if slot.reverse {
            0xFFFF - (position & 0xFFFF)
        } else {
            position & 0xFFFF
        };
        let next = if shift != 0 {
            index + if slot.reverse { -1 } else { 1 }
        } else if slot.reverse {
            if index <= i64::from(regs[2]) {
                if looping == 2 {
                    i64::from(regs[3]) - 1
                } else {
                    index
                }
            } else {
                index - 1
            }
        } else if index + 1 >= i64::from(regs[3]) {
            if looping == 1 {
                i64::from(regs[2])
            } else {
                index
            }
        } else {
            index + 1
        };
        let addresses = [index, next].map(|sample| {
            (start as i64 + sample * if pcm8 { 1 } else { 2 }).rem_euclid(0x10_0000) as usize
        });
        let source = (regs[0] >> 7) & 3;
        let mut samples = [if source == 1 { lfo.noise() } else { 0 }; 2];
        if source != 0 {
            samples = samples.map(|value| decode(value, regs[0]));
        }
        slot.addresses = addresses;
        slot.fraction = fraction;
        slot.samples = samples;
        slot.fetch = source == 0
            && slot.active
            && !slot.stopped
            && (regs[6] & 0x100 != 0 || slot.attenuation < 1023 << 16);
    }
    #[inline(always)]
    fn interpolate_slot(&mut self) {
        let Some(token) = self.pcm_pipeline[3] else {
            return;
        };
        let Some(slot) = self
            .pcm_slots
            .get_mut(usize::from(token.work))
            .and_then(Option::as_mut)
        else {
            return;
        };
        if slot.started && self.voices[slot.slot].generation == slot.generation {
            self.voices[slot.slot].envelope = slot.envelope;
            self.voices[slot.slot].active = slot.active;
        }
        if !slot.active {
            return;
        }
        let [a, b] = slot.samples;
        slot.value =
            ((i64::from(a) * (65536 - slot.fraction) + i64::from(b) * slot.fraction) >> 16) as i16;
    }

    #[inline(always)]
    fn publish_slot(&mut self) {
        let Some(token) = self.pcm_pipeline[6].take() else {
            return;
        };
        if token.work == u8::MAX {
            self.stack.write(usize::from(token.slot), 0, token.inhibit);
            // Adding zero still normalizes MIXS to its signed 20-bit width.
            self.dsp.add_slot(token.routing, 0);
            return;
        }
        let index = usize::from(token.work);
        let slot = self.pcm_slots[index]
            .take()
            .expect("PCM token retains its operands");
        self.pcm_free |= 1 << index;
        let regs = slot.regs;
        let mut value = slot.value;
        if regs[6] & 0x100 == 0 {
            value = synthesis::enveloped(value, slot.attenuation);
            value = synthesis::attenuate(value, regs[6] as u8, slot.lfo.attenuation(regs[9]));
        }
        self.stack.write(slot.slot, value, regs[6] & 0x200 != 0);
        self.dsp.add_slot(regs[10], value);
        mix_sample(
            &mut self.frame_mix,
            value,
            (regs[11] >> 13) & 7,
            (regs[11] >> 8) & 31,
        );
    }

    #[inline(always)]
    fn pipeline_slot(&mut self, i: usize) {
        self.pcm_quiescent.set(None);
        // OP7's completed value is supplied to the existing five-interval
        // stack queue immediately before OP2 commits it. Never delay it twice.
        for stage in (1..7).rev() {
            self.pcm_pipeline[stage] = self.pcm_pipeline[stage - 1].take();
        }
        self.publish_slot();
        self.interpolate_slot();
        self.address_slot();
        self.pcm_pipeline[0] = Some(self.begin_pipeline_slot(i));
    }

    #[inline(always)]
    fn complete_pcm(&mut self, ram: &[u8]) {
        if let Some(word) = self.pcm_word.take() {
            let sample = if word.control & 16 != 0 {
                i16::from(word.config.read8(ram, word.address) as i8) << 8
            } else {
                word.config.read16(ram, word.address & !1) as i16
            };
            let token = self.pcm_pipeline[2].expect("PCM grant retains its slot");
            self.pcm_slots[usize::from(token.work)]
                .as_mut()
                .expect("PCM grant retains its operands")
                .samples[word.operand] = decode(sample, word.control);
        }
    }
    #[inline(always)]
    pub(super) fn grant_pcm(&mut self, step: usize) -> bool {
        if step & 1 != 0 {
            return false;
        }
        let Some(slot) = self.pcm_slot(2) else {
            return false;
        };
        if !slot.fetch {
            return false;
        }
        let operand = (step & 3) / 2;
        self.pcm_word = Some(Word {
            operand,
            address: slot.addresses[operand],
            control: slot.regs[0],
            config: self.ram_config(),
        });
        true
    }
    /// Relaxed playback runs the 68K before this part of a sample. Before
    /// refresh at step 124, PCM has even grants and DSP has odd grants.
    /// With DMA idle there is no other claimant. A fault must still leave
    /// the ordinary memory owner visible at the failing step.
    pub(super) fn relaxed_cycles(
        &mut self,
        mut step: usize,
        end: usize,
        ram: &mut [u8],
    ) -> Result<(), BusError> {
        debug_assert!(step < end && end <= 128);
        if !self.reset_held
            && self.refresh_pending == 0
            && !self.dma_active()
            && self.common[11] & 0x1000 == 0
            && (step & 1 != 0 || self.pcm_word.is_none())
            && self.dsp.program_cannot_fault()
        {
            // No register writes or sample boundary here. PCM updates the
            // slot mixer but cannot wake a quiescent DSP in this range.
            let active = !self.dsp.quiescent();
            let config = self.ram_config();
            let mut zeros = 0;
            while step < end.min(124) {
                if step & 1 != 0 {
                    self.complete_pcm(ram);
                } else {
                    if step == 0 {
                        self.begin_sample();
                    }
                    if step & 3 == 0 {
                        self.pipeline_slot(step / 4);
                    }
                    self.grant_pcm(step);
                }
                if active {
                    if !self.dsp.zero_step(step) {
                        self.dsp
                            .step(step, ram, config, self.common[1], self.external)?;
                        zeros = 0;
                    } else if zeros < 2 {
                        // The first zero fixes ACC from TEMP and the fraction.
                        // Two successive zeros drain both delayed read stages.
                        // Only a live instruction can change those inputs now.
                        self.dsp.execute_zero(step);
                        zeros += 1;
                    }
                }
                step += 1;
            }
            self.memory_owner = None;
        }
        while step < end {
            self.sample_cycle(step, ram)?;
            self.memory_owner = None;
            step += 1;
        }
        Ok(())
    }

    /// Completion precedes the next grant. In particular DMA carried across
    /// the frame edge publishes before the first PCM address is accepted.
    pub(super) fn sample_cycle(&mut self, step: usize, ram: &mut [u8]) -> Result<bool, BusError> {
        self.sample_cycle_recorded(step, ram, None)
    }
    pub(super) fn sample_cycle_recorded(
        &mut self,
        step: usize,
        ram: &mut [u8],
        mut undo: Option<&mut checkpoint::RamUndo>,
    ) -> Result<bool, BusError> {
        self.complete_pcm(ram);
        self.complete_dma(ram, undo.as_deref_mut())?;
        if step == 0 {
            self.begin_sample();
        }
        if !self.reset_held && step & 3 == 0 {
            self.pipeline_slot(step / 4);
        }
        let busy = self.memory_cycle(step)?;
        self.dsp_step(step, ram, undo.as_deref_mut())?;
        if step == 127
            && self.output.len() >= super::BUFFER_FRAMES * 2
            && let Some(undo) = undo
        {
            undo.audio.extend(self.output.iter().take(2).copied());
        }
        if step == 127 {
            self.end_sample();
        }
        Ok(busy)
    }
}

#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(Slot {
    slot,
    regs,
    attenuation,
    lfo,
    addresses,
    fraction,
    samples,
    fetch,
    active,
    phase,
    reverse,
    stopped,
    envelope,
    value,
    generation,
    started
});
#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(PipelineSlot {
    slot,
    inhibit,
    routing,
    work
});
#[cfg(any(test, feature = "sound-worker"))]
crate::sound::wire::structure!(Word {
    operand,
    address,
    control,
    config
});
