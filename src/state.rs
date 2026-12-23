//! Whole-machine state at a settled scheduler boundary.
pub(crate) mod matrix {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_big_array::Array;
    pub fn serialize<S: Serializer, T: Serialize, const N: usize, const M: usize>(
        rows: &[[T; N]; M],
        s: S,
    ) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeTuple;
        let mut tuple = s.serialize_tuple(M)?;
        for row in rows {
            tuple.serialize_element(&Array(row.each_ref()))?;
        }
        tuple.end()
    }
    pub fn deserialize<
        'de,
        D: Deserializer<'de>,
        T: Deserialize<'de>,
        const N: usize,
        const M: usize,
    >(
        d: D,
    ) -> Result<[[T; N]; M], D::Error>
    where
        [Array<T, N>; M]: Deserialize<'de>,
    {
        Ok(<[Array<T, N>; M]>::deserialize(d)?.map(|row| row.0))
    }
    pub fn boxed<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize, const M: usize>(
        d: D,
    ) -> Result<Box<[[T; N]; M]>, D::Error>
    where
        [Array<T, N>; M]: Deserialize<'de>,
    {
        deserialize(d).map(Box::new)
    }
}

use crate::Machine;
use bincode::Options;
use sha2::{Digest, Sha256};

const LIMIT: usize = 16 * 1024 * 1024;
const MACHINE_TAG: &[u8; 8] = b"SRMACH05";
const CRC: crc::Crc<u32> = crc::Crc::<u32>::new(&crc::CRC_32_ISO_HDLC);
const INVALID: &str = "Invalid or incompatible Saturn state";

// Prevent even a pathological guest from growing the output past the cap.
struct StateWriter(Vec<u8>);
impl std::io::Write for StateWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > LIMIT - 4 - self.0.len() {
            return Err(std::io::Error::other("state size limit"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn encode(
    tag: &[u8; 8],
    identity: &[u8; 32],
    value: &impl serde::Serialize,
) -> Result<Vec<u8>, &'static str> {
    let mut bytes = Vec::with_capacity(6 * 1024 * 1024);
    bytes.extend(tag);
    bytes.extend(identity);
    let mut writer = StateWriter(bytes);
    // Write once, without a size pass over the machine.
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .serialize_into(&mut writer, value)
        .map_err(|_| "Could not encode state within size limit")?;
    let mut bytes = writer.0;
    bytes.extend(CRC.checksum(&bytes).to_le_bytes());
    Ok(bytes)
}

fn decode<T: serde::de::DeserializeOwned>(
    tag: &[u8; 8],
    identity: &[u8; 32],
    bytes: &[u8],
) -> Result<T, &'static str> {
    if !(44..=LIMIT).contains(&bytes.len()) || &bytes[..8] != tag {
        return Err(INVALID);
    }
    let (body, sum) = bytes.split_at(bytes.len() - 4);
    if CRC.checksum(body).to_le_bytes() != sum {
        return Err("Damaged Saturn state");
    }
    if &body[8..40] != identity {
        return Err("Select the matching disc, BIOS, cartridge and timing mode");
    }
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(LIMIT as u64)
        .reject_trailing_bytes()
        .deserialize(&body[40..])
        .map_err(|_| INVALID)
}

impl Machine {
    fn state_config(&self) -> [u8; 10] {
        #[cfg(any(test, feature = "video-worker"))]
        let external = self.video_transport_enabled();
        #[cfg(not(any(test, feature = "video-worker")))]
        let external = false;
        [
            self.mode.map_or(255, |m| m as u8),
            self.cartridge() as u8,
            self.fast_mode() as u8,
            self.lean_cpu() as u8,
            self.bus.raster.pal as u8,
            self.bus.smpc.region() as u8,
            u8::from(cfg!(test))
                | (u8::from(cfg!(feature = "kernel-experiment")) << 1)
                | (u8::from(cfg!(feature = "sound-worker")) << 2),
            external as u8,
            cfg!(target_arch = "wasm32") as u8,
            cfg!(any(test, feature = "video-worker")) as u8,
        ]
    }

    pub fn state_identity(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(self.state_config());
        // Lean playback hands resident loops to the cache model until
        // compilation fails. The destination may discover missing tail
        // calls only after restore, so bind both variants before playback.
        #[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
        if self.lean_cpu() {
            hash.update([u8::from(cfg!(target_feature = "tail-call"))]);
        }
        if let Some(bios) = &self.bus.bios {
            hash.update(Sha256::digest(bios));
        }
        if let Some(media) = self.bus.cd.media() {
            hash.update(media.fingerprint());
        }
        hash.finalize().into()
    }

    /// With an external renderer, deliver all video chunks flushed by this call
    /// before saving the renderer at the same boundary. Restoring the board
    /// starts with an empty delivery queue.
    pub fn save_state(&self) -> Result<Vec<u8>, &'static str> {
        if !self.fast.between_fields() {
            return Err("Complete the current Sound field before saving");
        }
        if self.fault.is_some() || self.mode.is_none() {
            return Err("Start a working session first");
        }
        #[cfg(any(test, feature = "sound-worker"))]
        if self.bus.remote_sound.remote
            || self.bus.sound.projected()
            || self.bus.sound_rendezvous.target.is_some()
        {
            return Err("Settle Sound before saving");
        }
        #[cfg(any(test, feature = "video-worker"))]
        {
            if self.video_journal_enabled() && !self.video_transport_enabled() {
                return Err("Unsupported local video journal");
            }
            self.flush_video_output();
        }
        encode(MACHINE_TAG, &self.state_identity(), self)
    }

    /// Prepare a replacement without touching the running board or remounting media.
    pub fn prepare_state(&self, bytes: &[u8]) -> Result<Self, &'static str> {
        let mut next: Self = decode(MACHINE_TAG, &self.state_identity(), bytes)?;
        // Validate pending drive work against the retained medium. Only the
        // candidate gets a reference, without mounting or resetting the drive.
        next.bus.cd.reattach(self.bus.cd.media());
        if self.mode.is_none()
            || next.state_config() != self.state_config()
            || !next.fast.between_fields()
            || next
                .fast
                .wait_state_valid(next.bus.main_clocks)
                .is_none_or(|recording| !next.bus.wait_log_valid(recording))
            || !next.bus.state_memory_valid(next.clocks, next.fast_mode())
            || !next.cached_issue.iter().enumerate().all(|(i, issue)| {
                issue.as_ref().is_none_or(|issue| {
                    let cpu = if i == 0 { &next.cpu } else { &next.slave };
                    next.cpu_boundary[i].is_none()
                        && next.cpu_reset_vectors[i].is_none()
                        && next.bus.cached_issue_valid(i, cpu, issue)
                })
            })
        {
            return Err(INVALID);
        }
        #[cfg(any(test, feature = "video-worker"))]
        if !next.bus.video_mode_valid() {
            return Err(INVALID);
        }
        next.bus.bios.clone_from(&self.bus.bios);
        if !next.replay_valid() {
            return Err(INVALID);
        }
        Ok(next)
    }
}

#[cfg(any(test, feature = "video-worker"))]
impl crate::bus::video_queue::Renderer {
    pub fn save_state(&self) -> Result<Vec<u8>, &'static str> {
        encode(b"SRVIDE01", &[0; 32], self)
    }
    pub fn prepare_state(bytes: &[u8]) -> Result<Self, &'static str> {
        let next: Self = decode(b"SRVIDE01", &[0; 32], bytes)?;
        if !next.state_valid() {
            return Err(INVALID);
        }
        Ok(next)
    }
}

/// Exercise the real envelope with a valid CRC and a different native save.
/// The original in-flight work must be accepted before the targeted mutation.
#[cfg(test)]
pub(crate) fn assert_rejected_progress(
    setup: impl FnOnce(&mut crate::bus::Bus),
    corrupt: impl FnOnce(&mut crate::bus::Bus),
) {
    let mut live = Machine::new();
    live.reset(crate::Boot::ExternalBios(&vec![0; crate::bus::BIOS_SIZE]))
        .unwrap();
    setup(&mut live.bus);
    // Device fixtures advance Sound directly, without running the CPUs.
    live.clocks = live.bus.sound.time;
    assert_rejected_machine(&live, |candidate| corrupt(&mut candidate.bus));
}

#[cfg(test)]
pub(crate) fn assert_rejected_machine(live: &Machine, corrupt: impl FnOnce(&mut Machine)) {
    let before = live.save_state().unwrap();
    let mut candidate = live.prepare_state(&before).unwrap();
    candidate
        .import_backup_ram(&vec![42; crate::backup::BACKUP_SIZE])
        .unwrap();
    corrupt(&mut candidate);
    let malformed = candidate.save_state().unwrap();
    assert_eq!(live.prepare_state(&malformed).err(), Some(INVALID));
    assert!(live.save_state().unwrap() == before);
}
