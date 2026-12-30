//! Checked partial Saturn map; devices and cache-through aliases are documented separately.
use crate::backup::{BACKUP_RAM, BACKUP_SELECT, BackupRam};
use crate::cache::{CCR, Cache};
use crate::cartridge::CartridgeSlot;
use crate::devices::{SMPC, Smpc, VDP2, VRAM, Vdp2};
use crate::onchip::OnChip;
use crate::scu::{SCU, Scu, ScuError};
use crate::sound::{SCSP, SOUND_RAM, Sound};
use crate::timing::{Raster, RasterEvent, SystemClock};
use crate::vdp1::{self, Vdp1};
use std::cell::{Cell, RefCell};
use std::fmt;
mod cached;
pub(crate) use cached::PeerSchedule;
mod cached_issue;
#[cfg(test)]
mod dmac_tests;
#[cfg(test)]
mod fast_tests;
#[cfg(test)]
mod hdtv_tests;
mod loop_probe;
#[cfg(any(test, feature = "sound-worker"))]
mod remote_sound;
#[cfg(any(test, feature = "sound-worker"))]
pub use remote_sound::RemoteSoundStats;
#[cfg(any(test, feature = "sound-worker"))]
mod sound_rendezvous;
#[cfg(any(test, feature = "video-worker"))]
pub mod video_queue;
#[cfg(any(test, feature = "kernel-experiment"))]
pub use loop_probe::verify as verify_loop_probe;
mod poll_cycle;
pub(crate) mod private_poll;
#[cfg(test)]
mod slave_raster_tests;
mod transactions;
pub(crate) use cached_issue::{CachedBranch, CachedLoad, CachedStore};

pub const BIOS_SIZE: usize = 512 * 1024;
pub const WRAM_SIZE: usize = 1024 * 1024;
pub const LOW_WRAM: u32 = 0x0020_0000;
pub const HIGH_WRAM: u32 = 0x0600_0000;
/// Clocks each of the two 16-bit B-bus halves of a main-CPU read of sound RAM
/// or an SCSP register takes in relaxed and lean playback.
const SCSP_READ_CLOCKS: u32 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Processor {
    Master = 0,
    Slave = 1,
}

/// A CPU-local view of shared external memory and independent on-chip devices.
/// Lean playback: the master's stores and device accesses between two
/// issues of a CD block query, recorded to tell whether the iteration left
/// everything it can read as it found it (see `fast::wait`).
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct WaitLog {
    /// The Work RAM longword each store changed, with its contents before
    /// the store. Bit 31 selects High Work RAM.
    cells: Vec<(u32, u32)>,
    /// Functional writes recorded: stores and device writes.
    writes: u64,
    /// CD block accesses that count as host accesses there.
    host: Cell<u32>,
    /// The widest stores lean playback otherwise makes directly.
    direct: [u8; 2],
    /// A store or access the record cannot account for.
    foreign: Cell<bool>,
    /// The master read its free-running timer status.
    timer: Cell<bool>,
}
impl WaitLog {
    /// Longest recorded iteration, in stores.
    const CELLS: usize = 4096;
}

pub struct CpuBus<'a> {
    bus: &'a mut Bus,
    processor: Processor,
    cached: bool,
    scheduled: bool,
}

/// SCU DMA/DSP bus-master transactions have physical pins, rather than the
/// CPU-local cache/peripheral view. Both UBCs can monitor these cycles.
#[cfg(test)]
struct ExternalBus<'a>(&'a mut Bus);
#[cfg(test)]
impl ExternalBus<'_> {
    fn observe(&self, address: u32, width: usize, value: u32, write: bool) {
        self.0.release_external_bus();
        for chip in &self.0.onchip {
            chip.observe_access(Bus::physical(address), width, value, write, false, true);
        }
    }
}
#[cfg(test)]
impl Memory for ExternalBus<'_> {
    fn check_exception_access(&self, address: u32, write: Option<u32>) -> Result<(), BusError> {
        self.0.check_exception_access(address, write)
    }
    fn read8(&self, address: u32) -> Result<u8, BusError> {
        let value = self.0.read8(address)?;
        self.observe(address, 1, u32::from(value), false);
        Ok(value)
    }
    fn read16(&self, address: u32) -> Result<u16, BusError> {
        let value = self.0.read16(address)?;
        self.observe(address, 2, u32::from(value), false);
        Ok(value)
    }
    fn read32(&self, address: u32) -> Result<u32, BusError> {
        let value = self.0.read32(address)?;
        self.observe(address, 4, value, false);
        Ok(value)
    }
    fn write8(&mut self, address: u32, value: u8) -> Result<(), BusError> {
        self.0.write8(address, value)?;
        self.observe(address, 1, u32::from(value), true);
        Ok(())
    }
    fn write16(&mut self, address: u32, value: u16) -> Result<(), BusError> {
        self.0.write16(address, value)?;
        self.observe(address, 2, u32::from(value), true);
        Ok(())
    }
    fn write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        self.0.write32(address, value)?;
        self.observe(address, 4, value, true);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BusError {
    Smpc(crate::smpc::diagnostics::AccessFault),
    /// Internal scheduler suspension; never an architectural address error.
    Pending,
    Unaligned {
        address: u32,
        width: usize,
    },
    Unmapped {
        address: u32,
        width: usize,
    },
    ReadOnly {
        address: u32,
        width: usize,
    },
    BiosLength {
        actual: usize,
    },
    BackupLength {
        actual: usize,
    },
    CartridgeBackupLength {
        actual: usize,
    },
    UnsupportedDevice {
        address: u32,
        width: usize,
    },
}

impl fmt::Display for BusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Smpc(fault) => fault.fmt(f),
            Self::Pending => write!(f, "Bus transaction is pending"),
            Self::Unaligned { address, width } => {
                write!(f, "Unaligned {width}-byte access at 0x{address:08X}")
            }
            Self::Unmapped { address, width } => {
                write!(f, "Unmapped {width}-byte access at 0x{address:08X}")
            }
            Self::ReadOnly { address, width } => {
                write!(f, "Read-only BIOS: {width}-byte write at 0x{address:08X}")
            }
            Self::UnsupportedDevice { address, width } => write!(
                f,
                "Unsupported Saturn device/register: {width}-byte access at 0x{address:08X}; this build supports only the documented homebrew hardware subset"
            ),
            Self::BiosLength { actual } => write!(
                f,
                "Select a raw 512 KiB BIOS ({BIOS_SIZE} bytes); received {actual} bytes"
            ),
            Self::CartridgeBackupLength { actual } => write!(
                f,
                "Select a packed 512 KiB backup cartridge file (524288 bytes); received {actual} bytes"
            ),
            Self::BackupLength { actual } => write!(
                f,
                "Select a packed 32 KiB backup RAM file (32768 bytes); received {actual} bytes"
            ),
        }
    }
}

impl std::error::Error for BusError {}

/// How the relaxed tier's side-effect-free instruction peek is completed.
#[derive(Clone, Copy)]
pub struct RelaxedFetch(RelaxedSource);

#[derive(Clone, Copy)]
enum RelaxedSource {
    /// The second word of the previous longword fetch.
    Retained,
    /// A cache hit, already completed.
    Hit,
    /// Ordinary fetch of RAM or BIOS outside the cache.
    Memory,
}

/// The interpreter fetches through this boundary; it owns no memory pointers.
pub trait Memory {
    /// Relaxed playback: the instruction word at an even `pc` without side
    /// effects, when the ordinary fetch would come from the retained word,
    /// the cache or RAM/BIOS. Adapters without relaxed playback decline.
    fn relaxed_peek_fetch(&self, _pc: u32) -> Option<(u16, RelaxedFetch)> {
        None
    }
    /// Complete a peeked fetch exactly as the ordinary fetch would.
    fn relaxed_commit_fetch(&self, pc: u32, _fetch: RelaxedFetch) -> Result<(), BusError> {
        self.fetch16(pc).map(|_| ())
    }
    /// Relaxed playback: one instruction issues, before its operands, as
    /// the ordinary step's issue counts it for on-chip ordering (DIVU).
    fn relaxed_issue(&self) {}
    /// Relaxed playback: an aligned CPU access here reaches only RAM or BIOS
    /// (or the cache), so it has no device effect and cannot fail.
    fn relaxed_memory(&self, _address: u32, _write: bool) -> bool {
        false
    }
    /// Relaxed playback: this device operand must wait for state another
    /// owner holds. The instruction declines and the board stops before it.
    fn relaxed_hold(&self, _address: u32, _width: u32, _write: bool, _value: u32) -> bool {
        false
    }
    /// Relaxed playback: an armed break comparison may match this data
    /// access. The instruction declines, and the ordinary step makes the
    /// access with the comparison.
    fn relaxed_watched(&self, _address: u32, _write: bool) -> bool {
        false
    }
    /// Two aligned MAC.L reads already checked by `relaxed_memory`. A miss leaves
    /// both replacement updates to the normal, ordered bus accesses.
    fn relaxed_mac_pair(&self, _a: u32, _b: u32) -> Option<[i64; 2]> {
        None
    }
    /// A `relaxed_memory` operand read, zero-extended, with no armed break
    /// comparison to observe it.
    fn relaxed_read(&self, address: u32, width: u32) -> Result<u32, BusError> {
        match width {
            1 => self.read8(address).map(u32::from),
            2 => self.read16(address).map(u32::from),
            _ => self.read32(address),
        }
    }
    /// A `relaxed_memory` operand write, with no armed break comparison.
    fn relaxed_write(&mut self, address: u32, width: u32, value: u32) -> Result<(), BusError> {
        match width {
            1 => self.write8(address, value as u8),
            2 => self.write16(address, value as u16),
            _ => self.write32(address, value),
        }
    }
    /// Lean playback: the instruction word at an even `pc` in RAM or BIOS,
    /// read with no cache, bus or prefetch state. Other adapters decline.
    fn lean_fetch(&self, _pc: u32) -> Option<u16> {
        None
    }
    /// Lean playback: a `relaxed_memory` operand read, zero-extended, with
    /// no cache or bus timing.
    fn lean_read(&self, address: u32, width: u32) -> u32 {
        self.relaxed_read(address, width)
            .expect("RAM and BIOS reads cannot fail")
    }
    /// Lean playback begins a run: drop the prefetch state an ordinary step
    /// left and sample what lean stores depend on.
    fn lean_enter(&mut self) {
        self.sh2_discard_prefetch();
    }
    /// Lean playback: clocks each memory operand waits for this CPU's
    /// cycle-steal DMAC block.
    fn lean_penalty(&self) -> u32 {
        0
    }
    /// Lean playback: clocks to refill the cache line of an instruction
    /// whose line the pace map does not hold.
    fn lean_cold(&mut self, _pc: u32) -> u32 {
        0
    }
    /// Lean playback: a `relaxed_memory` operand write with no cache or bus
    /// timing.
    fn lean_write(&mut self, address: u32, width: u32, value: u32) {
        self.relaxed_write(address, width, value)
            .expect("RAM writes cannot fail");
    }
    /// Journaled interrupt-controller effects at the entry microsequence's
    /// defined phases. Architectural fixtures have no board endpoint.
    fn sh2_clear_nmi(&mut self) {}
    fn sh2_interrupt_vector(&mut self, _level: u8, vector: u8) -> Result<u8, BusError> {
        Ok(vector)
    }
    /// Elapsed SH-2 clocks, when this adapter has a clock domain. Replay
    /// adapters journal each observation just like an operand read.
    fn sh2_clock(&self) -> Option<u64> {
        None
    }
    /// Architectural fixtures omit IF/MA contention; the clocked adapter
    /// models the longword IF / retained-word if pairing (P §7.4).
    fn sh2_fetch_slots(&self) -> bool {
        false
    }
    /// Permit an overrun IF only on a side-effect-free instruction route.
    /// MMIO is fetched only if selected architecturally, never speculatively.
    fn sh2_speculative_fetch(&self, _address: u32) -> bool {
        false
    }
    /// Diagnostic provenance for a deferred SH-2 write. This does not make
    /// the BSC buffer part of the architectural exception mechanism.
    fn sh2_write_context(&self, _pc: u32, _vector: Option<u8>) {}
    /// Discard the sequential instruction word on a taken control transfer.
    /// SH7604 §§7.3.1/7.11.2: the external fetch is a longword, including
    /// entry at 4n+2. This register is independent of the data cache.
    fn sh2_discard_prefetch(&self) {}
    /// SH programming manual §7.5: a WB/EX interlock precedes the
    /// dependent instruction's operand cycles. Clocked adapters suspend the
    /// CPU locally; an architectural memory fixture has no clock domain.
    fn sh2_pipeline_wait(&mut self, _clocks: u32) -> Result<(), BusError> {
        Ok(())
    }
    /// Classify an operand's MA phase at this SH-2 completion boundary.
    /// Returns true for a scheduled access whose bus latency can overlap the
    /// pipeline wait. Synchronous accesses wait before their effect; scheduled
    /// writes supply retained data to the write buffer at MA start.
    /// Replay adapters journal the boundary and access classification together.
    fn sh2_schedule_memory_access(&self, _address: u32, _write: bool, _completion: u64) -> bool {
        false
    }
    /// MC68000UM table8-1: internal effective-address calculation clocks
    /// occupy no external data cycle. Clocked adapters suspend before the
    /// following operand access; architectural fixtures need no clock domain.
    fn m68k_internal_wait(&self, _clocks: u32) -> Result<(), BusError> {
        Ok(())
    }
    /// MC68000UM §§6.3.2/6.3.8 and §8: finish an instruction's internal
    /// clocks before retirement, trace processing or the next IRQ boundary.
    /// The argument is the total time since this architectural boundary began,
    /// including completed bus cycles; it is not an additional bus access.
    fn m68k_finish_clocks(&self, _clocks: u32) -> Result<(), BusError> {
        Ok(())
    }
    /// MC68000UM §5.5: RESET holds the external device signal for 124 clocks.
    /// A clocked sound adapter suspends here until the pulse completes; an
    /// architectural-only memory fixture has no external clock domain.
    fn m68k_reset_output(&mut self) -> Result<(), BusError> {
        Ok(())
    }
    /// MC68000UM §§5.1/6.3.2–4: the standard sound board autovectors.
    /// Other architectural fixtures may return a device vector or BERR
    /// (spurious vector24). Pending defers stacking until IACK completes.
    fn m68k_interrupt_acknowledge(&mut self, level: u8) -> Result<u8, BusError> {
        Ok(24 + level)
    }
    /// SH7604 §9.3.4 single-address DMA selects a peripheral by its DACK pin,
    /// not by SAR/DAR. A board adapter supplies these electrical data transfers.
    /// Unconnected/unsupported endpoints never become a second memory access.
    fn dack_read(
        &mut self,
        channel: usize,
        width: usize,
        _active_high: bool,
    ) -> Result<u32, BusError> {
        Err(BusError::UnsupportedDevice {
            address: 0xFFFF_FF8C + channel as u32 * 16,
            width,
        })
    }
    fn dack_write(
        &mut self,
        channel: usize,
        width: usize,
        _active_high: bool,
        _value: u32,
    ) -> Result<(), BusError> {
        Err(BusError::UnsupportedDevice {
            address: 0xFFFF_FF8C + channel as u32 * 16,
            width,
        })
    }
    fn enter_sleep(&mut self) {}
    /// SH7604 §6.3.2: native-mode before/after execution comparison.
    /// SH7000-compatible comparisons belong to the adapter's real IF cycle.
    fn instruction_break(&self, _pc: u32, _after: bool) -> bool {
        false
    }
    fn break_pending(&self) -> bool {
        false
    }
    fn acknowledge_break(&self) {}
    fn read8(&self, address: u32) -> Result<u8, BusError>;
    fn read16(&self, address: u32) -> Result<u16, BusError>;
    fn fetch16(&self, address: u32) -> Result<u16, BusError> {
        self.read16(address)
    }
    fn tas_read8(&self, address: u32) -> Result<u8, BusError> {
        self.read8(address)
    }
    fn read32(&self, address: u32) -> Result<u32, BusError>;
    /// H §9.1.1: the four reads of a 16-byte DMAC unit form one burst.
    fn dma_read32(&self, address: u32, _first: bool, _last: bool) -> Result<u32, BusError> {
        self.read32(address)
    }
    fn write8(&mut self, address: u32, value: u8) -> Result<(), BusError>;
    fn write16(&mut self, address: u32, value: u16) -> Result<(), BusError>;
    fn write32(&mut self, address: u32, value: u32) -> Result<(), BusError>;

    /// Validate the complete exception longword before any invalid-alignment
    /// byte decomposition. Device width restrictions still apply to those
    /// cycles; RAM retains the exact-address policy below.
    fn check_exception_access(&self, _address: u32, _write: Option<u32>) -> Result<(), BusError> {
        Ok(())
    }

    /// SH7604 §4.8.3: exception stacking issues a bus cycle even with an
    /// unaligned SP. The physical write data is undefined. This functional model
    /// writes the big-endian bytes at the exact SP address, without rounding it.
    fn exception_write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        self.check_exception_access(address, Some(value))?;
        if address & 3 == 0 {
            return self.write32(address, value);
        }
        for (i, byte) in value.to_be_bytes().into_iter().enumerate() {
            self.write8(address.wrapping_add(i as u32), byte)?;
        }
        Ok(())
    }

    /// H §4.8.2: an unaligned VBR raises an address error during exception
    /// entry. As with invalid stacking, complete the original entry before
    /// dispatching that error. Use exact-address big-endian bytes as the
    /// deterministic invalid-cycle data policy, without rounding the VBR.
    fn exception_read32(&self, address: u32) -> Result<u32, BusError> {
        self.check_exception_access(address, None)?;
        if address & 3 == 0 {
            return self.read32(address);
        }
        let mut bytes = [0; 4];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = self.read8(address.wrapping_add(i as u32))?;
        }
        Ok(u32::from_be_bytes(bytes))
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Bus {
    #[cfg(any(test, feature = "sound-worker"))]
    #[serde(skip)]
    pub(crate) sound_rendezvous: sound_rendezvous::Rendezvous,
    #[cfg(any(test, feature = "sound-worker"))]
    #[serde(skip)]
    pub(crate) remote_sound: remote_sound::RemoteSound,
    #[serde(skip)]
    loop_probe: Option<Box<loop_probe::LoopProbe>>,
    transactions: transactions::Transactions,
    inline: Option<transactions::InlineProgress>,
    // Retain host retirement-buffer capacity between cached bursts.
    #[serde(skip)]
    cached_retirement_points: Vec<cached::Retirement>,
    #[serde(skip)]
    cached_fill_storage: crate::cache::CachedLines,
    #[serde(skip)]
    cached_bus_events: Vec<cached::BusEvent>,
    #[cfg(test)]
    cached_idle_division_reads: bool,
    #[cfg(test)]
    cached_hirq_window_enabled: bool,
    #[cfg(test)]
    cached_hirq_window_counts: [u64; 5],
    #[cfg(test)]
    hirq_regional_folds: bool,
    #[cfg(test)]
    hirq_regional_fold_counts: [u64; 4],
    #[cfg(test)]
    hirq_window_resident_words: bool,
    #[serde(skip)]
    cached_passive_checkpoints: cached::PassiveCheckpoints,
    #[cfg(test)]
    pub(crate) hirq_early_entry_enabled: bool,
    #[cfg(test)]
    pub(crate) hirq_early_entry_counts: [u64; 4],
    #[serde(skip)]
    hirq_early_entries: [Option<cached::hirq_entry::Hint>; 16],
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) allow_cached_neutral_cd_write: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) cached_neutral_cd_write_crossings: u64,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) reversible_cached_loads: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) reversible_cached_load_counts: [u64; 3],
    #[cfg(test)]
    pub(crate) hirq_refresh_plan: bool,
    #[cfg(test)]
    pub(crate) hirq_refresh_plan_counts: [u64; 3],
    #[cfg(test)]
    pub(crate) hirq_refresh_overlap: bool,
    #[cfg(test)]
    pub(crate) hirq_refresh_delayed_grants: u64,
    #[cfg(test)]
    pub(crate) hirq_refresh_wait: bool,
    #[cfg(test)]
    pub(crate) hirq_refresh_waits: u64,
    #[cfg(test)]
    pub(crate) hirq_two_refreshes: bool,
    #[cfg(test)]
    pub(crate) hirq_second_grants: u64,
    #[cfg(test)]
    pub(crate) hirq_sound_refresh: bool,
    #[cfg(test)]
    pub(crate) hirq_sound_refresh_grants: u64,
    #[cfg(test)]
    pub(crate) hirq_second_grants_with_sound: u64,
    #[cfg(test)]
    cached_sound_event_elisions: u64,
    #[cfg(any(test, feature = "kernel-experiment"))]
    cached_sound_gap_elisions: u64,
    #[cfg(test)]
    inline_resumes: u64,
    #[cfg(test)]
    cached_cycle_skipped: u64,
    #[cfg(test)]
    cached_stores: u64,
    #[cfg(test)]
    cached_read_beats: u64,
    #[cfg(test)]
    cached_private_single_issue_endpoints: u64,
    #[cfg(test)]
    cached_private_first_issue_endpoints: u64,
    #[cfg(test)]
    cached_code_fills: u64,
    #[cfg(test)]
    cached_wb_scalars: u64,
    #[cfg(test)]
    cached_resident_wram_stores: u64,
    #[cfg(test)]
    cached_peer_wram_stores: u64,
    #[cfg(test)]
    enable_resident_peer_wram_stores: bool,
    #[cfg(test)]
    cached_resident_branches: u64,
    #[cfg(test)]
    cached_prepared_loads: u64,
    #[cfg(test)]
    cached_prepared_passive: u64,
    #[cfg(test)]
    cached_prepared_slots: u64,
    #[cfg(test)]
    cached_resident_multiplier: [u64; 3],
    #[cfg(test)]
    cached_resident_multiplier_prefix: u64,
    // Opt-in, first 64 completed legacy-DSTP transactions; no guest reads.
    #[serde(skip)]
    pub(crate) dstp_trace: Option<Vec<String>>,
    #[serde(skip)]
    pub(crate) bios: Option<Vec<u8>>,
    #[serde(with = "serde_bytes")]
    low: Vec<u8>,
    #[serde(with = "serde_bytes")]
    high: Vec<u8>,
    pub(crate) vdp2: Vdp2,
    pub(crate) vdp1: Vdp1,
    #[cfg(test)]
    pub(crate) direct_cd_words: bool,
    #[cfg(test)]
    pub(crate) direct_cd_word_reads: u64,
    #[cfg(test)]
    dmac_read_tail: bool,
    #[cfg(test)]
    dmac_read_tails: u64,
    #[cfg(test)]
    dmac_block_read_words: u64,
    #[cfg(test)]
    dmac_block_write_words: u64,
    #[cfg(test)]
    dmac_queued_reads_reused: u64,
    #[cfg(test)]
    dmac_terminal_blocks: u64,
    #[cfg(test)]
    dmac_word_read: bool,
    #[cfg(test)]
    dmac_direct_word_reads: u64,
    #[cfg(test)]
    dmac_terminal_words: u64,
    #[cfg(test)]
    skip_blocked_local_dma_write: bool,
    /// A running digest of the arbiter at the end of every relaxed slice,
    /// kept when a test sets it (see `fold_slice_digest`).
    #[cfg(test)]
    #[serde(skip)]
    slice_digest: Option<u64>,
    #[cfg(test)]
    skipped_blocked_local_dma_writes: u64,
    #[cfg(test)]
    dmac_terminal_reads: u64,
    /// Reference clocks before the last SYSRES or PLL change reset Sound.
    sound_origin: u64,
    pub sound: Sound,
    pub cd: crate::cd::CdBlock,
    pub(crate) smpc: Smpc,
    pub(crate) scu: Scu,
    pub(crate) raster: Raster,
    cpu_dma_errors: [bool; 2],
    cpu_bus_clocks: [Cell<u32>; 2],
    pub(crate) main_clocks: u64,
    pending_main_clocks: u32,
    display_deadline: u64,
    #[cfg(any(test, feature = "video-worker"))]
    video_domain: Option<Box<RefCell<video_queue::Domain>>>,
    /// Interrupt being accepted by the relaxed playback scheduler.
    fast_vector: Option<InterruptRequest>,
    /// Functional CPU writes, letting relaxed playback recognize side-effect-free polls.
    fast_writes: Cell<u64>,
    /// Lean playback: the widest store each CPU makes straight to the low
    /// and high Work RAM arrays (see `CpuBus::lean_enter`).
    lean_stores: [[u8; 2]; 2],
    /// Lean playback: what the master does while one iteration of a wait
    /// for the CD block is checked (see `WaitLog`).
    wait_log: Option<Box<WaitLog>>,
    /// Lean playback: see `Memory::lean_penalty`.
    lean_penalty: [u32; 2],
    /// Lean playback: see `CpuBus::lean_refill`. The last fetched line, the
    /// purge count the map follows, the map, and unclaimed operand refills.
    lean_line: [u32; 2],
    lean_purges: [u32; 2],
    #[serde(
        serialize_with = "crate::state::matrix::serialize",
        deserialize_with = "crate::state::matrix::boxed"
    )]
    lean_warm: Box<[[Cell<u32>; 256]; 2]>,
    lean_debt: [Cell<u32>; 2],
    /// The CPU whose relaxed run is issuing accesses.
    fast_issuer: Cell<Processor>,
    /// The break comparisons each CPU's direct tier last ran under, which
    /// its operands can meet. Every run of the tier arms it anew from the
    /// UBC, so it is no state.
    #[serde(skip)]
    fast_watch: [Cell<crate::onchip::ubc::DataWatch>; 2],
    /// Lines the master's pace map has refilled.
    lean_refills: Cell<u64>,
    /// Relaxed playback: a write strobed the slave's input capture and the
    /// slave has not yet caught up with it.
    slave_strobed: bool,
    /// Relaxed playback renders whole lines without VRAM access-slot timing.
    fast_video: bool,
    /// Relaxed playback: main clocks that functional CPU accesses and bus
    /// beats held VDP1 VRAM and the drawn framebuffer, not yet charged to
    /// VDP1 drawing. ST-013 §2.1: the system side has priority on each port.
    fast_vdp1_busy: [Cell<u32>; 2],
    /// The relaxed scheduler is running a field. Debugger steps and fields
    /// that fall back to the exact scheduler keep its own accounting.
    fast_running: bool,
    /// Lean playback takes an SH-2 DMAC unit whole even across a device
    /// edge (see `Bus::block_units`). Set with the tier, never restored.
    #[serde(skip)]
    lean_units: bool,
    /// Relaxed playback: the main clock the devices have been advanced to.
    /// Within a slice the bus runs ahead of them by the beats completed
    /// since (`fast_advance`'s lag); the raster is as old as this clock.
    /// Set at each slice's start.
    #[serde(skip)]
    fast_devices_at: u64,
    /// Cache-missing or cache-through direct-tier fetches and reads each CPU
    /// has issued, for relaxed idle loops.
    pub(crate) cpu_external_accesses: [Cell<u64>; 2],
    /// Relaxed playback: main clock at which each CPU issued its current
    /// instruction, and at which its posted external write finishes.
    fast_cpu_time: [Cell<u64>; 2],
    fast_posted_until: [Cell<u64>; 2],
    /// Relaxed playback: the CPU accessed its peripherals during its own
    /// 16-byte cycle-steal block (see `fast_dmac_holds_bus`).
    fast_peripheral_stall: [Cell<bool>; 2],
    #[cfg(test)]
    literal_display: bool,
    #[cfg(test)]
    display_coalesced_spans: u64,
    system_clock: SystemClock,
    pub(crate) backup: BackupRam,
    pub(crate) cartridge: CartridgeSlot,
    onchip: [OnChip; 2],
    cache: [RefCell<Cache>; 2],
    instruction_word: [Cell<Option<(u32, u16)>>; 2],
    #[serde(skip)]
    poll_templates: Vec<poll_cycle::PollTemplate>,
    external_owner: Cell<Option<Processor>>,
    pub(crate) slave_enabled: bool,
    irq_observed: [Option<(InterruptRequest, u64)>; 2],
    #[cfg(any(test, feature = "kernel-experiment"))]
    board_irq_reuses: u64,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) boundary_grant_reuse: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) boundary_grant_reuses: [u64; 2],
    #[cfg(test)]
    pub(crate) dmac_settled_grant: bool,
    /// Tests compare deferred front reads with per-advance reads.
    #[cfg(test)]
    pub(crate) eager_front: bool,
    /// Tests compare merged catch-ups with catch-ups at every VDP1 deadline.
    #[cfg(test)]
    pub(crate) fast_front_events: bool,
    #[cfg(test)]
    pub(crate) fast_front_replays: u64,
    #[cfg(test)]
    pub(crate) dmac_settled_grant_uses: [u64; 2],
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) direct_wram_access: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) direct_wram_reads: Cell<u64>,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) direct_wram_writes: u64,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) cached_cycle_anchor_borrowed: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) cached_cycle_anchor_borrows: u64,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) resident_branch_issues: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) resident_branch_issue_count: u64,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) prepared_cd_load: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) prepared_cd_loads: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum InterruptSource {
    Internal,
    Break,
    // IRL carries a level, not an SCU factor identity (H figs5.2/5.3).
    Scu,
    Slave,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct InterruptRequest {
    pub level: u8,
    pub vector: u8,
    pub source: InterruptSource,
    pub external: bool,
}

/// See `Bus::idle_probe`.
pub(crate) type IdleBus = (u64, [u8; 64], Option<(u32, u16)>, u32, u32);

impl Default for Bus {
    fn default() -> Self {
        Self {
            #[cfg(any(test, feature = "sound-worker"))]
            sound_rendezvous: sound_rendezvous::Rendezvous::production(),
            #[cfg(any(test, feature = "sound-worker"))]
            remote_sound: remote_sound::RemoteSound::default(),
            loop_probe: Some(Box::new(loop_probe::LoopProbe::automatic())),
            transactions: transactions::Transactions::default(),
            inline: None,
            cached_retirement_points: Vec::new(),
            cached_fill_storage: Default::default(),
            cached_bus_events: Vec::new(),
            #[cfg(test)]
            cached_idle_division_reads: false,
            #[cfg(test)]
            cached_hirq_window_enabled: true,
            #[cfg(test)]
            cached_hirq_window_counts: [0; 5],
            #[cfg(test)]
            hirq_regional_folds: true,
            #[cfg(test)]
            hirq_regional_fold_counts: [0; 4],
            #[cfg(test)]
            hirq_window_resident_words: true,
            cached_passive_checkpoints: cached::PassiveCheckpoints::default(),
            #[cfg(test)]
            hirq_early_entry_enabled: false,
            #[cfg(test)]
            hirq_early_entry_counts: [0; 4],
            hirq_early_entries: [None; 16],
            #[cfg(any(test, feature = "kernel-experiment"))]
            allow_cached_neutral_cd_write: false,
            #[cfg(any(test, feature = "kernel-experiment"))]
            cached_neutral_cd_write_crossings: 0,
            #[cfg(any(test, feature = "kernel-experiment"))]
            reversible_cached_loads: false,
            #[cfg(any(test, feature = "kernel-experiment"))]
            reversible_cached_load_counts: [0; 3],
            #[cfg(test)]
            hirq_refresh_plan: false,
            #[cfg(test)]
            hirq_refresh_plan_counts: [0; 3],
            #[cfg(test)]
            hirq_refresh_overlap: false,
            #[cfg(test)]
            hirq_refresh_delayed_grants: 0,
            #[cfg(test)]
            hirq_refresh_wait: false,
            #[cfg(test)]
            hirq_refresh_waits: 0,
            #[cfg(test)]
            hirq_two_refreshes: false,
            #[cfg(test)]
            hirq_second_grants: 0,
            #[cfg(test)]
            hirq_sound_refresh: false,
            #[cfg(test)]
            hirq_sound_refresh_grants: 0,
            #[cfg(test)]
            hirq_second_grants_with_sound: 0,
            #[cfg(test)]
            cached_sound_event_elisions: 0,
            #[cfg(any(test, feature = "kernel-experiment"))]
            cached_sound_gap_elisions: 0,
            #[cfg(test)]
            inline_resumes: 0,
            #[cfg(test)]
            cached_cycle_skipped: 0,
            #[cfg(test)]
            cached_stores: 0,
            #[cfg(test)]
            cached_read_beats: 0,
            #[cfg(test)]
            cached_private_single_issue_endpoints: 0,
            #[cfg(test)]
            cached_private_first_issue_endpoints: 0,
            #[cfg(test)]
            cached_code_fills: 0,
            #[cfg(test)]
            cached_wb_scalars: 0,
            #[cfg(test)]
            cached_resident_wram_stores: 0,
            #[cfg(test)]
            cached_peer_wram_stores: 0,
            #[cfg(test)]
            enable_resident_peer_wram_stores: true,
            #[cfg(test)]
            cached_resident_branches: 0,
            #[cfg(test)]
            cached_prepared_loads: 0,
            #[cfg(test)]
            cached_prepared_passive: 0,
            #[cfg(test)]
            cached_prepared_slots: 0,
            #[cfg(test)]
            cached_resident_multiplier: [0; 3],
            #[cfg(test)]
            cached_resident_multiplier_prefix: 0,
            dstp_trace: None,
            bios: None,
            low: vec![0; WRAM_SIZE],
            high: vec![0; WRAM_SIZE],
            vdp2: Vdp2::clocked(),
            vdp1: Vdp1::default(),
            #[cfg(test)]
            direct_cd_words: true,
            #[cfg(test)]
            direct_cd_word_reads: 0,
            #[cfg(test)]
            dmac_read_tail: true,
            #[cfg(test)]
            dmac_read_tails: 0,
            #[cfg(test)]
            dmac_block_read_words: 0,
            #[cfg(test)]
            dmac_block_write_words: 0,
            #[cfg(test)]
            dmac_queued_reads_reused: 0,
            #[cfg(test)]
            dmac_terminal_blocks: 0,
            #[cfg(test)]
            dmac_word_read: true,
            #[cfg(test)]
            dmac_direct_word_reads: 0,
            #[cfg(test)]
            dmac_terminal_words: 0,
            #[cfg(test)]
            skip_blocked_local_dma_write: false,
            #[cfg(test)]
            slice_digest: None,
            #[cfg(test)]
            skipped_blocked_local_dma_writes: 0,
            #[cfg(test)]
            dmac_terminal_reads: 0,
            sound_origin: 0,
            sound: Sound::default(),
            cd: crate::cd::CdBlock::default(),
            smpc: Smpc::default(),
            scu: Scu::default(),
            raster: Raster::default(),
            cpu_dma_errors: [false; 2],
            cpu_bus_clocks: [Cell::new(0), Cell::new(0)],
            main_clocks: 0,
            pending_main_clocks: 0,
            display_deadline: 0,
            #[cfg(any(test, feature = "video-worker"))]
            video_domain: None,
            fast_vector: None,
            fast_writes: Cell::new(0),
            lean_stores: [[0; 2]; 2],
            wait_log: None,
            lean_penalty: [0; 2],
            lean_line: [u32::MAX; 2],
            lean_purges: [0; 2],
            lean_warm: Box::new(std::array::from_fn(|_| {
                std::array::from_fn(|_| Cell::new(u32::MAX))
            })),
            lean_debt: Default::default(),
            fast_issuer: Cell::new(Processor::Master),
            fast_watch: Default::default(),
            lean_refills: Cell::new(0),
            lean_units: false,
            fast_devices_at: 0,
            slave_strobed: false,
            fast_video: false,
            fast_vdp1_busy: [Cell::new(0), Cell::new(0)],
            fast_running: false,
            cpu_external_accesses: Default::default(),
            fast_cpu_time: [Cell::new(0), Cell::new(0)],
            fast_posted_until: [Cell::new(0), Cell::new(0)],
            fast_peripheral_stall: [Cell::new(false), Cell::new(false)],
            #[cfg(test)]
            literal_display: false,
            #[cfg(test)]
            display_coalesced_spans: 0,
            system_clock: SystemClock::default(),
            backup: BackupRam::default(),
            cartridge: CartridgeSlot::default(),
            onchip: std::array::from_fn(|i| {
                let mut chip = OnChip::default();
                chip.set_slave(i == 1);
                chip
            }),
            cache: std::array::from_fn(|_| RefCell::new(Cache::default())),
            instruction_word: std::array::from_fn(|_| Cell::new(None)),
            poll_templates: Vec::new(),
            external_owner: Cell::new(None),
            slave_enabled: false,
            irq_observed: [None; 2],
            #[cfg(any(test, feature = "kernel-experiment"))]
            board_irq_reuses: 0,
            #[cfg(any(test, feature = "kernel-experiment"))]
            boundary_grant_reuse: false,
            #[cfg(any(test, feature = "kernel-experiment"))]
            boundary_grant_reuses: [0; 2],
            #[cfg(test)]
            dmac_settled_grant: true,
            #[cfg(test)]
            eager_front: false,
            #[cfg(test)]
            fast_front_events: false,
            #[cfg(test)]
            fast_front_replays: 0,
            #[cfg(test)]
            dmac_settled_grant_uses: [0; 2],
            #[cfg(any(test, feature = "kernel-experiment"))]
            direct_wram_access: false,
            #[cfg(any(test, feature = "kernel-experiment"))]
            direct_wram_reads: Cell::new(0),
            #[cfg(any(test, feature = "kernel-experiment"))]
            direct_wram_writes: 0,
            #[cfg(any(test, feature = "kernel-experiment"))]
            cached_cycle_anchor_borrowed: false,
            #[cfg(any(test, feature = "kernel-experiment"))]
            cached_cycle_anchor_borrows: 0,
            #[cfg(any(test, feature = "kernel-experiment"))]
            resident_branch_issues: false,
            #[cfg(any(test, feature = "kernel-experiment"))]
            resident_branch_issue_count: 0,
            #[cfg(any(test, feature = "kernel-experiment"))]
            prepared_cd_load: false,
            #[cfg(any(test, feature = "kernel-experiment"))]
            prepared_cd_loads: 0,
        }
    }
}

#[cfg(test)]
mod cpu_dma_clock_tests {
    use super::*;
    #[test]
    fn onchip_dma_progresses_on_clock_deadlines_without_cpu_issue_and_is_chunk_invariant() {
        let mut reference = None;
        for chunk in [1, 3, 7, 64] {
            let mut bus = Bus::default();
            for i in 0..3 {
                bus.write32(HIGH_WRAM + 0x100 + i * 4, 0x12340000 + i)
                    .unwrap();
            }
            for (offset, value) in [
                (0, HIGH_WRAM + 0x100),
                (4, HIGH_WRAM + 0x200),
                (8, 3),
                (12, 0x5A05),
                (0x30, 1),
            ] {
                bus.onchip[0]
                    .write32(crate::onchip::DMAC + offset, value)
                    .unwrap();
            }
            // Reset BSC: eight-state 32-bit read/write plus two turnaround
            // states (WCR IW3=2), for eighteen states per first unit.
            bus.advance_clocks(17).unwrap();
            assert_eq!(bus.read32(HIGH_WRAM + 0x200), Ok(0));
            bus.advance_clocks(1).unwrap();
            assert_eq!(bus.read32(HIGH_WRAM + 0x200), Ok(0x12340000));
            assert_eq!(bus.onchip[0].read32(crate::onchip::DMAC + 8), Ok(2));
            let mut remaining = 128;
            while remaining != 0 {
                let delta = remaining.min(chunk);
                bus.advance_clocks(delta).unwrap();
                remaining -= delta;
            }
            let trace = (
                (0..3)
                    .map(|i| bus.read32(HIGH_WRAM + 0x200 + i * 4).unwrap())
                    .collect::<Vec<_>>(),
                bus.onchip[0].read32(crate::onchip::DMAC + 8).unwrap(),
                bus.onchip[0].read32(crate::onchip::DMAC + 12).unwrap(),
                bus.take_dma_errors(),
            );
            assert_eq!(trace.0, [0x12340000, 0x12340001, 0x12340002]);
            assert_eq!(trace.1, 0);
            assert_ne!(trace.2 & 2, 0);
            assert_eq!(trace.3, [false; 2]);
            if let Some(ref previous) = reference {
                assert_eq!(&trace, previous);
            }
            reference = Some(trace);
        }
    }
}

impl Bus {
    pub(crate) fn state_memory_valid(&self, clocks: u64, fast: bool) -> bool {
        self.low.len() == WRAM_SIZE
            && self.high.len() == WRAM_SIZE
            && self.cache.iter().all(|c| c.borrow().state_valid())
            && self.sound_origin.checked_add(self.sound.time) == Some(clocks)
            && self.sound.state_valid()
            && self.sound.main_request_valid(self.sound_ram_request())
            && self.onchip.iter().all(|chip| chip.dma.state_valid())
            && self.scu.state_valid()
            && self.transactions.state_valid(&self.scu)
            && self
                .transactions
                .unit_hold_valid(self.main_clocks, self.slave_enabled)
            && self.cd.state_valid()
            && self.backup.bytes().len() == crate::backup::BACKUP_SIZE
            && self.cartridge.state_valid()
            && self.vdp1.state_valid()
            && self.vdp2.state_valid()
            && self.fast_video == fast
            && self.system_clock.matches(&self.raster)
            && self.raster.state_valid()
            && self.vdp2.matches_raster(&self.raster, fast)
            && self.smpc.state_valid()
    }

    fn release_external_bus(&self) {
        self.external_owner.set(None);
        for chip in &self.onchip {
            chip.release_external_bus();
        }
    }
    fn claim_external_bus(&self, processor: Processor) {
        if self.external_owner.get() != Some(processor) {
            // H §7.9: arbitration supplies the empty cycle; an old owner's
            // read must not create a second turnaround on reacquisition.
            self.release_external_bus();
            self.external_owner.set(Some(processor));
        }
    }
    pub fn for_cpu(&mut self, processor: Processor) -> CpuBus<'_> {
        CpuBus {
            bus: self,
            processor,
            cached: true,
            scheduled: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn interrupt(&self, processor: Processor) -> Option<(u8, u8)> {
        self.interrupt_request(processor)
            .map(|r| (r.level, r.vector))
    }

    /// Relaxed playback: the slave was strobed (see the `slave_strobed` field).
    pub(crate) fn slave_strobed(&self) -> bool {
        self.slave_strobed
    }
    pub(crate) fn take_slave_strobe(&mut self) -> bool {
        std::mem::take(&mut self.slave_strobed)
    }
    /// The slave's catch-up was interrupted; finish it before the master.
    #[cfg(any(test, feature = "sound-worker"))]
    pub(crate) fn keep_slave_strobe(&mut self) {
        self.slave_strobed = true;
    }
    /// The lean tier's reads make no bus cycles for the other CPU's
    /// external-bus break monitor to observe.
    pub(crate) fn lean_allowed(&self, processor: Processor) -> bool {
        !self.onchip[1 - processor as usize].monitors_external_bus()
    }
    /// Relaxed playback samples the live request at each instruction boundary.
    /// Lean playback bypasses both CPUs' caches (see `Cache::set_bypass`).
    #[cfg(test)]
    pub(crate) fn caches_bypassed(&self) -> bool {
        self.cache.iter().all(|cache| cache.borrow().bypassed())
    }
    pub(crate) fn lean_refills(&self) -> u64 {
        self.lean_refills.get()
    }
    pub(crate) fn set_fast_issuer(&self, processor: Processor) {
        self.fast_issuer.set(processor);
    }
    /// Relaxed playback: main clocks a CPU's access is ahead of the devices,
    /// which follow the CPUs once per slice.
    fn smpc_lead(&self, issuer: Processor) -> u32 {
        if !self.fast_running {
            return 0;
        }
        self.fast_cpu_time[issuer as usize]
            .get()
            .saturating_sub(self.main_clocks)
            .min(4096) as u32
    }
    pub(crate) fn set_lean(&mut self, lean: bool) {
        self.lean_units = lean;
        for cache in &mut self.cache {
            cache.get_mut().set_bypass(lean);
        }
    }
    pub(crate) fn fast_interrupt(&self, processor: Processor) -> Option<InterruptRequest> {
        self.interrupt_request(processor)
    }
    /// A burst SH-2 DMAC block keeps the external bus until its count ends,
    /// so relaxed playback holds the owning CPU. A cycle-steal block returns
    /// the bus after every unit and the exact scheduler then accepts the
    /// CPU's waiting accesses; Mednafen likewise halts the CPU only in burst.
    ///
    /// One exception follows the exact scheduler: during a 16-byte-unit
    /// cycle-steal block it grants the owning CPU no peripheral-bus access
    /// until the block ends (Machi stops its master for the whole 45-line
    /// portrait copy at the DMAOR write after CHCR). A relaxed CPU that
    /// makes such an access is held from then until the block ends.
    pub(crate) fn fast_dmac_holds_bus(&self, processor: Processor) -> bool {
        let chip = &self.onchip[processor as usize];
        if chip.dma.holds_external_bus(chip.serial_dma_requests()) {
            return true;
        }
        let stalled = &self.fast_peripheral_stall[processor as usize];
        if stalled.get()
            && chip
                .dma
                .sixteen_byte_cycle_steal(chip.serial_dma_requests())
        {
            return true;
        }
        stalled.set(false);
        false
    }
    pub(crate) fn fast_running(&self) -> bool {
        self.fast_running
    }
    pub(crate) fn set_fast_running(&mut self, running: bool) {
        if running && !self.fast_running {
            // Relaxed beats to sound DRAM bypass Sound's memory interface:
            // withdraw a request the exact scheduler posted for a beat that
            // relaxed playback completes, so it is not served again and a
            // later exact beat starts from an idle port. Sound is local here
            // unless it is with a remote owner, which never sees requests.
            #[cfg(any(test, feature = "sound-worker"))]
            let remote = self.remote_sound.remote;
            #[cfg(not(any(test, feature = "sound-worker")))]
            let remote = false;
            if !remote {
                self.sound.main_ram_request(None);
            }
        }
        self.fast_running = running;
        if !running {
            // Exact steps restart from completed bus state.
            self.fast_posted_until.iter().for_each(|until| until.set(0));
            self.fast_vdp1_busy.iter().for_each(|busy| busy.set(0));
            self.fast_peripheral_stall
                .iter()
                .for_each(|stall| stall.set(false));
        }
    }
    /// Relaxed playback: the CPU's issue clock for posted-write accounting.
    pub(crate) fn set_fast_cpu_time(&self, processor: Processor, time: u64) {
        self.fast_cpu_time[processor as usize].set(time);
    }
    pub(crate) fn fast_cpu_time(&self, processor: Processor) -> u64 {
        self.fast_cpu_time[processor as usize].get()
    }
    /// Bus state a relaxed idle-loop iteration must leave unchanged: the
    /// CPU's external accesses, cache replacement state, retained
    /// instruction word, and bus clocks and waits carried to the next
    /// instruction.
    pub(crate) fn idle_probe(&self, processor: Processor) -> IdleBus {
        let i = processor as usize;
        (
            self.cpu_external_accesses[i].get(),
            self.cache[i].borrow().replacement_state(),
            self.instruction_word[i].get(),
            self.cpu_bus_clocks[i].get(),
            self.onchip[i].pending_wait_clocks(),
        )
    }
    pub(crate) fn count_cached_instructions(&self, processor: Processor, count: u64) {
        self.onchip[processor as usize].count_cached_instructions(count);
    }
    pub(crate) fn begin_fast_vector(&mut self, irq: InterruptRequest) {
        self.fast_vector = Some(irq);
    }
    pub(crate) fn end_fast_vector(&mut self) {
        self.fast_vector = None;
    }
    pub(crate) fn fast_writes(&self) -> u64 {
        self.fast_writes.get()
    }
    /// Lean playback: record the master's stores and device accesses from
    /// its next run on.
    pub(crate) fn begin_wait_log(&mut self) {
        let log = self.wait_log.get_or_insert_default();
        log.cells.clear();
        log.writes = 0;
        log.host.set(0);
        log.foreign.set(false);
        log.timer.set(false);
    }
    pub(crate) fn end_wait_log(&mut self) {
        self.wait_log = None;
    }
    /// A restored record names only longwords of Work RAM, and exists
    /// exactly while an iteration is being recorded.
    pub(crate) fn wait_log_valid(&self, recording: bool) -> bool {
        self.wait_log.as_ref().map_or(!recording, |log| {
            recording
                && log.cells.len() <= WaitLog::CELLS
                && log
                    .cells
                    .iter()
                    .all(|&(cell, _)| (cell & 0x7FFF_FFFF) as usize <= WRAM_SIZE - 4)
        })
    }
    /// Tests: a record of a store to `cell`.
    #[cfg(test)]
    pub(crate) fn wait_log_for_test(&mut self, cell: u32) {
        self.wait_log.get_or_insert_default().cells.push((cell, 0));
    }
    /// Whether everything written since `begin_wait_log`, `writes` stores
    /// by any writer, was a recorded store, the device accesses were ones
    /// a wait for the CD block may make (`host` of them changing the
    /// block's host state), and Work RAM holds again what it held then.
    pub(crate) fn wait_log_unchanged(&mut self, writes: u64, host: u32) -> bool {
        let Some(log) = self.wait_log.as_mut() else {
            return false;
        };
        if log.foreign.get() || log.writes != writes || log.host.get() != host {
            return false;
        }
        // The first record of a longword holds its original contents.
        log.cells.sort_by_key(|&(cell, _)| cell);
        let mut last = None;
        log.cells.iter().all(|&(cell, before)| {
            if last.replace(cell) == Some(cell) {
                return true;
            }
            let ram = if cell >> 31 != 0 {
                &self.high
            } else {
                &self.low
            };
            let offset = (cell & 0x7FFF_FFFF) as usize;
            ram[offset..offset + 4] == before.to_be_bytes()
        })
    }
    /// Main clocks in which the CD block's next periodic report cannot
    /// yet fall. The block runs on the reference clock, which the main
    /// clock leads or trails with the TV standard and the dot clock.
    pub(crate) fn wait_clocks_to_report(&mut self) -> u64 {
        let reference = self.cd.clocks_to_report().min(u64::from(u32::MAX)) as u32;
        u64::from(self.system_clock.main_span_limit(reference))
    }
    /// The master's free-running timer status, as it would read it.
    pub(crate) fn wait_timer_status(&self) -> u8 {
        self.onchip[0].ftcsr()
    }
    /// Neither CPU's DMA controller can move data: a transfer writes
    /// memory without the count of writes a held wait watches.
    pub(crate) fn wait_dma_quiet(&self) -> bool {
        self.onchip
            .iter()
            .all(|chip| !chip.dma.active() && !chip.dma.in_progress())
    }
    /// The recorded iteration read that status.
    pub(crate) fn wait_log_read_timer(&self) -> bool {
        self.wait_log.as_ref().is_some_and(|log| log.timer.get())
    }
    /// The recorded iteration made an access the record cannot account for.
    #[cfg(test)]
    pub(crate) fn wait_log_foreign(&self) -> bool {
        self.wait_log.as_ref().is_none_or(|log| log.foreign.get())
    }
    #[cfg(test)]
    pub(crate) fn cache_control(&self, processor: Processor) -> u8 {
        self.cache[processor as usize].borrow().control()
    }
    #[cfg(test)]
    pub(crate) fn instruction_epoch(&self, processor: Processor) -> u64 {
        self.onchip[processor as usize].private_poll_epoch()
    }
    /// Relaxed playback's direct tier for one CPU: no CPU break comparison
    /// can observe its issue, so fetches skip the UBC.
    pub(crate) fn relaxed_tier_allowed(&self, processor: Processor) -> bool {
        self.onchip[processor as usize].relaxed_tier_allowed()
    }
    /// Arm the direct tier for a run of this CPU. `None`: a break
    /// comparison observes every instruction and the tier cannot run.
    /// Otherwise it can: each operand that meets an armed data comparison
    /// declines (see `Memory::relaxed_watched`). `Some(true)`: the
    /// comparisons differ from those of the CPU's last run, so iterations
    /// learned under them may hold an operand that now declines.
    pub(crate) fn arm_direct_tier(&self, processor: Processor) -> Option<bool> {
        let watch = self.onchip[processor as usize].direct_tier_watch()?;
        Some(self.fast_watch[processor as usize].replace(watch) != watch)
    }
    /// Lean playback can issue both CPUs from its tier. While a comparison
    /// observes every instruction of one, or its break is pending, each
    /// takes the ordinary step, whose fetches the bypassed caches would
    /// all send to the bus.
    pub(crate) fn lean_tier_available(&self) -> bool {
        !self.onchip.iter().any(OnChip::break_observes_instructions)
    }
    /// The direct tier can run this CPU under the comparisons of its last
    /// run, so iterations learned then still decline nowhere.
    pub(crate) fn direct_tier_armed(&self, processor: Processor) -> bool {
        self.onchip[processor as usize].direct_tier_watch()
            == Some(self.fast_watch[processor as usize].get())
    }
    pub(crate) fn set_fast_video(&mut self, enabled: bool) {
        if self.fast_video == enabled {
            return;
        }
        self.fast_video = enabled;
        self.fast_vdp1_busy.iter().for_each(|busy| busy.set(0));
        self.fast_posted_until.iter().for_each(|until| until.set(0));
        self.vdp2.set_clocked(!enabled);
        self.display_deadline = 0;
        #[cfg(any(test, feature = "video-worker"))]
        self.record_video_command(video_queue::Command::LineRendering(enabled));
    }
    fn interrupt_request(&self, processor: Processor) -> Option<InterruptRequest> {
        let internal = self.onchip[processor as usize].interrupt();
        let user_break =
            internal == Some((15, 12)) && self.onchip[processor as usize].break_pending();
        let external = if processor == Processor::Master {
            self.scu
                .interrupt()
                .map(|(level, vector)| (level, self.onchip[0].external_vector(level, vector)))
        } else {
            // STN-28 attachment §2.3: DCC supplies live blanking levels,
            // independently of SCU IMS/IST and TVMD.DISP's status override.
            let level = if self.vdp2.vblank {
                Some(6)
            } else if self.vdp2.hblank {
                Some(2)
            } else {
                None
            };
            level.and_then(|level| {
                self.onchip[1]
                    .autovector(level)
                    .map(|vector| (level, vector))
            })
        };
        let selected = match (internal, external) {
            // H table 5.4: UBC precedes IRL15; all other internal sources
            // follow an equal-priority external request.
            (Some(i), Some(e)) => Some(if user_break || i.0 > e.0 { i } else { e }),
            (i, e) => i.or(e),
        }?;
        let is_internal = internal == Some(selected) && (external != Some(selected) || user_break);
        let source = if is_internal {
            if user_break {
                InterruptSource::Break
            } else {
                InterruptSource::Internal
            }
        } else if processor == Processor::Master {
            InterruptSource::Scu
        } else {
            InterruptSource::Slave
        };
        Some(InterruptRequest {
            level: selected.0,
            vector: selected.1,
            source,
            external: matches!(source, InterruptSource::Scu)
                && self.onchip[0].autovector(selected.0).is_none(),
        })
    }

    pub(crate) fn sample_interrupts(&mut self) {
        self.sample_interrupt(Processor::Master);
        self.sample_interrupt(Processor::Slave);
    }
    pub(crate) fn sample_interrupt(&mut self, processor: Processor) {
        let request = self.interrupt_request(processor);
        let observed = &mut self.irq_observed[processor as usize];
        if let (Some((old, since)), Some(new)) = (*observed, request)
            && matches!(old.source, InterruptSource::Scu)
            && matches!(new.source, InterruptSource::Scu)
            && old.level == new.level
            && old.external == new.external
        {
            // SCU source identity is not encoded on IRL pins. A different
            // same-level factor cannot restart the level's recognition.
            *observed = Some((new, since));
        } else if observed.map(|(r, _)| r) != request {
            *observed = request.map(|r| (r, self.main_clocks));
        }
    }
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) fn board_irq_reuses(&self) -> u64 {
        self.board_irq_reuses
    }

    #[cfg(debug_assertions)]
    pub(crate) fn irq_sample_current(&self, processor: Processor) -> bool {
        self.irq_observed[processor as usize].map(|(irq, _)| irq)
            == self.interrupt_request(processor)
    }

    pub(crate) fn recognized_interrupt(&self, processor: Processor) -> Option<InterruptRequest> {
        let (r, since) = self.irq_observed[processor as usize]?;
        (self.main_clocks >= since + 5).then_some(r)
    }
    #[cfg(test)]
    fn complete_interrupt_vector(&mut self, processor: Processor, irq: (u8, u8)) {
        let request = self.interrupt_request(processor).unwrap();
        assert_eq!((request.level, request.vector), irq);
        self.prepare_interrupt(processor, Some(request));
        if request.external {
            assert_eq!(
                self.replay_cpu(processor)
                    .sh2_interrupt_vector(irq.0, irq.1),
                Err(BusError::Pending)
            );
            self.grant_bus_transaction();
            self.advance_clocks(2).unwrap();
        }
        assert_eq!(
            self.replay_cpu(processor)
                .sh2_interrupt_vector(irq.0, irq.1),
            Ok(irq.1)
        );
        self.finish_cpu_transaction(processor);
    }
    pub(crate) fn interrupt_deadline(&self) -> u32 {
        self.irq_observed
            .iter()
            .flatten()
            .filter_map(|(_, since)| {
                let remaining = (since + 5).saturating_sub(self.main_clocks);
                (remaining != 0).then_some(remaining as u32)
            })
            .min()
            .unwrap_or(u32::MAX)
    }
    #[cfg(test)]
    pub(crate) fn advance_scu_dma(&mut self) -> Result<(), ScuError> {
        if !self.scu.dma_pending() {
            return Ok(());
        }
        let mut scu = std::mem::take(&mut self.scu);
        let result = scu.advance_dma(&mut ExternalBus(self));
        self.scu = scu;
        result
    }
    pub(crate) fn can_wake_master(&self) -> bool {
        self.slave_enabled
            || self.vdp1.busy()
            || self.sound_enabled_view()
            || self.cd.active()
            || self.smpc.busy()
            || self.onchip[0].can_request_interrupt()
            || self.scu.can_wake()
    }

    pub(crate) fn set_slave_enabled(&mut self, enabled: bool) {
        if !enabled {
            self.cancel_cpu_transaction(Processor::Slave);
            self.cancel_dmac_transaction(Processor::Slave);
        }
        if enabled != self.slave_enabled {
            self.cpu_dma_errors[1] = false;
            self.cpu_bus_clocks[1].set(0);
        }
        if !enabled {
            self.onchip[1] = OnChip::default();
            self.onchip[1].set_slave(true);
            self.cache[1].get_mut().reset_control();
        }
        self.slave_enabled = enabled;
    }

    #[cfg(test)]
    pub(crate) fn take_wait_clocks(&self) -> u32 {
        let clocks = self.onchip.iter().map(OnChip::take_wait_clocks).sum();
        if clocks == 0 {
            0
        } else {
            self.system_clock.deadline(clocks)
        }
    }
    #[cfg(test)]
    pub(crate) fn cpu_delay(&self, processor: Processor, states: u32) -> u32 {
        self.system_clock
            .deadline(self.cpu_main_delay(processor, states))
            .max(1)
    }
    pub(crate) fn cpu_main_delay(&self, processor: Processor, states: u32) -> u32 {
        let waits = self.onchip[processor as usize].take_wait_clocks();
        let external = self.cpu_bus_clocks[processor as usize].replace(0);
        states.max(external).saturating_add(waits).max(1)
    }
    pub(crate) fn take_dma_errors(&mut self) -> [bool; 2] {
        std::mem::take(&mut self.cpu_dma_errors)
    }
    pub(crate) fn cpu_reset_active(&self, processor: Processor) -> bool {
        self.onchip[processor as usize].reset_active()
    }
    pub(crate) fn take_cpu_reset(
        &mut self,
        processor: Processor,
    ) -> Option<crate::onchip::ResetRequest> {
        if !self.reset_drain_complete(processor) {
            return None;
        }
        let chip = &mut self.onchip[processor as usize];
        let reset = chip.take_reset_request()?;
        chip.finish_watchdog_reset();
        self.cancel_cpu_transaction(processor);
        self.cancel_dmac_transaction(processor);
        self.cache[processor as usize].get_mut().reset_control();
        Some(reset)
    }
    pub(crate) fn signal_nmi(&mut self, processor: Processor) {
        self.onchip[processor as usize].signal_nmi();
    }
    pub(crate) fn nmi_ready(&self, processor: Processor) -> bool {
        self.onchip[processor as usize].nmi_ready()
    }
    #[cfg(test)]
    pub(crate) fn advance_dma(&mut self, processor: Processor) -> bool {
        let index = processor as usize;
        if self.onchip[index].reset_active() || self.onchip[index].dma_stopped() {
            return false;
        }
        let requests = self.onchip[index].serial_dma_requests();
        let mut dma = std::mem::take(&mut self.onchip[index].dma);
        let mut memory = CpuBus {
            bus: self,
            processor,
            cached: false,
            scheduled: false,
        };
        let acknowledged = dma.transfer(&mut memory, requests);
        if let Some(source) = acknowledged {
            self.onchip[index].acknowledge_serial_dma(source);
        }
        let error = std::mem::take(&mut dma.address_error);
        self.onchip[index].dma = dma;
        error
    }
    fn flush_video(&mut self) {
        #[cfg(any(test, feature = "video-worker"))]
        if self.video_domain.is_some() {
            self.record_video_command(video_queue::Command::Flush);
            return;
        }
        if self.raster.line < self.raster.display_lines() {
            let end = self.raster.visible_pixels(self.vdp2.dimensions().0);
            self.vdp2
                .scan_to(&self.vdp1, usize::from(self.raster.line), end);
        }
    }
    fn acquire_display(&mut self) {
        if !self.render_video() {
            return;
        }
        if self.main_clocks < self.display_deadline || !self.vdp2.display_active() {
            return;
        }
        if let Some((field, line, phase, slot)) = self.raster.display_slot() {
            #[cfg(test)]
            if self.literal_display {
                self.vdp2.acquire_literal_display(field, line, phase, slot);
            } else {
                self.vdp2.acquire_display(field, line, phase, slot);
            }
            #[cfg(not(test))]
            self.vdp2.acquire_display(field, line, phase, slot);
        }
        if self.vdp2.rotation_display_active()
            && let Some((field, line, phase, x)) = self.raster.rotation_display_slot()
        {
            self.vdp2
                .acquire_rotation_display(&self.vdp1, field, line, phase, x);
        }
        let next = self
            .clocks_to_display_work()
            .min(self.raster.clocks_to_event());
        self.display_deadline = self.main_clocks + u64::from(next);
    }
    fn clocks_to_display_work(&self) -> u32 {
        if !self.render_video() {
            return u32::MAX;
        }
        let literal = self.raster.clocks_to_display_slot();
        if self.vdp2.rotation_display_active() {
            return literal.min(self.raster.clocks_to_rotation_slot());
        }
        #[cfg(test)]
        if self.literal_display {
            return literal;
        }
        self.raster
            .normal_display_position()
            .and_then(|(field, line, phase)| self.vdp2.clocks_to_normal_work(field, line, phase))
            .map_or(literal, |work| literal.max(work))
    }
    fn clocks_to_cached_display_work(&self) -> u32 {
        if !self.render_video() {
            return u32::MAX;
        }
        // Ordinary advances share board and beam time. Catch-up with an
        // already advanced board must instead query the logical Raster.
        let remaining = self.display_deadline.saturating_sub(self.main_clocks);
        if remaining == 0 {
            self.clocks_to_display_work()
        } else {
            remaining.min(u64::from(u32::MAX)) as u32
        }
    }
    pub(crate) fn main_deadline(&self) -> u32 {
        self.onchip[0]
            .clocks_to_event()
            .min(self.interrupt_deadline())
            .min(self.bus_main_deadline())
            .min(if self.slave_enabled {
                self.onchip[1].clocks_to_event()
            } else {
                u32::MAX
            })
            .min(self.raster.clocks_to_event())
            .min(if self.vdp2.display_active() {
                self.clocks_to_cached_display_work()
            } else {
                u32::MAX
            })
            .min(self.scu.clocks_to_event())
            .min(self.vdp1.clocks_to_event())
    }
    fn render_video(&self) -> bool {
        #[cfg(any(test, feature = "video-worker"))]
        {
            self.video_domain.is_none()
        }
        #[cfg(not(any(test, feature = "video-worker")))]
        {
            true
        }
    }

    fn reference_deadline_with_sound(&self, limit: u32, coalesced: bool) -> u32 {
        let sound = if coalesced && self.cd.media().is_none() && self.sound_ram_request().is_none()
        {
            self.sound.cached_cpu_deadline()
        } else {
            self.sound.clocks_to_event()
        };
        self.cd
            .clocks_to_event_up_to(limit.min(sound))
            .min(self.smpc.clocks_to_event())
    }

    fn advance_fixed_clocks(&mut self, clocks: u32) -> Result<Option<u8>, ScuError> {
        self.advance_fixed_with_sound(clocks, false)
    }
    fn advance_fixed_with_sound(
        &mut self,
        clocks: u32,
        sound_advanced: bool,
    ) -> Result<Option<u8>, ScuError> {
        // The exact scheduler runs Sound locally.
        #[cfg(any(test, feature = "sound-worker"))]
        self.settle_remote_sound();
        #[cfg(test)]
        assert!(
            self.sound_rendezvous.pending.is_empty(),
            "rendezvous advanced after admission"
        );
        #[cfg(any(test, feature = "kernel-experiment"))]
        if self.sound.projected() && self.cd.sound_neutral_query_due_within(clocks) {
            let count = &self.sound_rendezvous.cd_query_counts[2];
            count.set(count.get() + 1);
        }
        #[cfg(any(test, feature = "kernel-experiment"))]
        if self.sound.projected() && self.cd.sound_neutral_data_due_within(clocks) {
            self.sound_rendezvous.cd_neutral_data_completions += 1;
        }
        self.cd.advance(clocks);
        if self.cd.interrupt() {
            self.scu.signal(16);
        }
        if !sound_advanced {
            self.sound.main_ram_request(self.sound_ram_request());
            self.sound.advance_with_cd(clocks, &mut self.cd)?;
        }
        if self.sound.main_interrupt() {
            self.scu.signal(6);
        }
        let command = self.smpc.advance_clocks(clocks);
        if self.smpc.take_irq() {
            self.scu.signal(7);
        }
        Ok(command)
    }

    #[cfg(test)]
    fn advance_main_clocks(
        &mut self,
        remaining: u32,
        reference_clocks: u32,
    ) -> Result<Option<u8>, ScuError> {
        self.advance_main_clocks_with_irq_sample(remaining, reference_clocks, false, false)
    }

    fn advance_main_clocks_with_irq_sample(
        &mut self,
        mut remaining: u32,
        reference_clocks: u32,
        mut irq_samples_current: bool,
        mut grant_current: bool,
    ) -> Result<Option<u8>, ScuError> {
        if remaining == 0 {
            return self.advance_fixed_clocks(reference_clocks);
        }
        let mut reference_clocks = Some(reference_clocks);
        let mut command = None;
        while remaining != 0 {
            if std::mem::take(&mut irq_samples_current) {
                #[cfg(debug_assertions)]
                debug_assert!(
                    self.irq_sample_current(Processor::Master)
                        && self.irq_sample_current(Processor::Slave)
                );
                #[cfg(any(test, feature = "kernel-experiment"))]
                {
                    self.board_irq_reuses += 1;
                }
            } else {
                self.sample_interrupts();
            }
            self.acquire_display();
            // Display acquisition changes only VDP2 fetch state. The prior
            // no-allocation result remains valid until the first clock runs.
            if std::mem::take(&mut grant_current) {
                #[cfg(any(test, feature = "kernel-experiment"))]
                {
                    self.boundary_grant_reuses[1] += 1;
                }
            } else {
                self.grant_bus_transaction();
            }
            let delta = if remaining == 1 {
                debug_assert!(self.main_deadline() > 0);
                1
            } else {
                remaining.min(self.main_deadline())
            };
            #[cfg(test)]
            if self.vdp2.display_active() && delta > self.raster.clocks_to_display_slot() {
                self.display_coalesced_spans += 1;
            }
            self.main_clocks = self.main_clocks.wrapping_add(u64::from(delta));
            self.onchip[0].advance_to_event(delta);
            if self.slave_enabled {
                self.onchip[1].advance_to_event(delta);
            }
            self.scu.advance_clocks(delta)?;
            let (vram_busy, framebuffer_busy) = self.vdp1_bus_ownership();
            if self
                .vdp1
                .advance_with_bus(delta, vram_busy, framebuffer_busy)?
            {
                self.scu.signal(13);
            }
            // Keep the established boundary order: main peripherals, fixed
            // domains, blanking edges, DMA. A PLL conversion can deliver two
            // main ticks at one reference boundary; fixed time advances once.
            if let Some(clocks) = reference_clocks.take() {
                command = self.advance_fixed_clocks(clocks)?;
            }
            #[cfg(any(test, feature = "video-worker"))]
            let video_before = self.vdp1.take_display_journal();
            let raster_event = self.raster.advance(delta);
            self.raster_event(raster_event);
            #[cfg(any(test, feature = "video-worker"))]
            self.record_video_advance(delta, video_before, raster_event);
            // Display samples (including rotation-parameter request reads)
            // precede transaction completion at equal edges. This is the
            // emulator's ordering convention, not measured electrical timing.
            self.acquire_display();
            // Complete the granted data phase before contenders at this edge.
            self.advance_bus_transaction()?;
            self.sample_interrupts();
            for processor in [Processor::Master, Processor::Slave] {
                if self.cpu_reset_active(processor) {
                    self.hold_cpu_reset(processor);
                }
            }
            remaining -= delta;
        }
        Ok(command)
    }

    /// Main clocks that a relaxed playback slice of `reference` clocks yields.
    pub(crate) fn fast_main_span(&self, reference: u32) -> u32 {
        self.system_clock.preview(reference) + self.pending_main_clocks
    }
    /// Relaxed playback: advance the fixed domains (sound, CD, SMPC) once
    /// over the whole slice, then the main-clock devices over the matching
    /// main interval. CPU accesses were already applied functionally.
    pub(crate) fn fast_advance(&mut self, reference: u32) -> Result<Option<u8>, ScuError> {
        let main =
            self.system_clock.advance(reference) + std::mem::take(&mut self.pending_main_clocks);
        // Fixed domains run once over the whole slice. Their own events (68K
        // instructions, SCSP samples, CD sectors) step internally without
        // stopping the board.
        let command = self.advance_fixed_fast(reference)?;
        self.fast_devices_at = self.main_clocks;
        let mut remaining = main;
        // Clocks elapsed on the bus but not yet applied to the other devices.
        // DMA beats complete at their own edges; devices catch up together
        // at their next event or the end of the slice.
        let mut lag = 0;
        // Devices are not advanced while only bus beats complete, so their
        // deadline stays valid until the next catch-up, even if a beat
        // completing after it changes a device.
        // A fresh interval chooses its deadline below, after checking the bus.
        let mut devices = 0;
        // All devices have caught up and no beat has completed since.
        // Only in this case can we take a fresh deadline.
        let mut current = true;
        // `devices` omits VDP1 front changes: while the bus is quiet,
        // nothing observes them before the next device event.
        let mut merged = false;
        while remaining != 0 {
            let quiet = self.fast_bus_quiet();
            // Tests compare with catch-ups at every VDP1 deadline.
            #[cfg(test)]
            let quiet = quiet && !self.fast_front_events;
            if current {
                debug_assert_eq!(lag, 0);
                devices = self.fast_device_deadline(quiet).max(1);
                merged = quiet;
                // No pending grant, port charge or CPU pipeline completion.
                // Relaxed playback already withdrew any stale Sound request
                // at entry. Check the bus again after every device event.
                if quiet && self.fast_running && self.no_pipeline_wait() {
                    let delta = remaining.min(devices);
                    self.main_clocks = self.main_clocks.wrapping_add(u64::from(delta));
                    self.fast_devices(delta)?;
                    remaining -= delta;
                    continue;
                }
            } else if !quiet && merged {
                // Return to the catch-ups that front changes would have
                // made: none of them has been observed yet. Only device
                // catch-ups have changed the devices since the merged read.
                merged = false;
                loop {
                    let deadline = self.fast_device_deadline(false).max(1);
                    if deadline > lag {
                        devices = deadline;
                        break;
                    }
                    self.fast_devices(deadline)?;
                    lag -= deadline;
                    #[cfg(test)]
                    {
                        self.fast_front_replays += 1;
                    }
                }
            }
            current = false;
            let span = self.grant_fast_span(remaining.min(devices - lag))?;
            lag += span;
            remaining -= span;
            let delta = remaining
                .min(devices - lag)
                .min(self.bus_main_deadline().max(1));
            // Devices catch up later; charge this beat's VDP1 port ownership
            // now instead of sampling whichever beat is active at catch-up.
            let ownership = self.vdp1_bus_ownership();
            self.charge_fast_vdp1_busy(ownership, delta);
            self.main_clocks = self.main_clocks.wrapping_add(u64::from(delta));
            lag += delta;
            remaining -= delta;
            if lag == devices || remaining == 0 {
                self.fast_devices(std::mem::take(&mut lag))?;
                // Take a non-quiet deadline before completing the beat.
                if !quiet && remaining != 0 {
                    devices = self.fast_device_deadline(false).max(1);
                }
                merged = false;
                // A quiet iteration completes no beat below, so this
                // reading stays current for the next iteration.
                current = quiet;
            }
            self.advance_bus_transaction()?;
        }
        if let Some(completed @ (0x0E | 0x0F)) = command {
            self.change_system_clock(completed == 0x0E);
        }
        #[cfg(test)]
        self.fold_slice_digest();
        Ok(command)
    }
    fn advance_fixed_fast(&mut self, clocks: u32) -> Result<Option<u8>, ScuError> {
        self.cd.advance(clocks);
        if self.cd.interrupt() {
            self.scu.signal(16);
        }
        #[cfg(any(test, feature = "sound-worker"))]
        let remote = self.advance_remote_sound(clocks);
        #[cfg(not(any(test, feature = "sound-worker")))]
        let remote = false;
        if !remote {
            self.sound.advance_fast(clocks, Some(&mut self.cd))?;
            if self.sound.main_interrupt() {
                self.scu.signal(6);
            }
        }
        let command = self.smpc.advance_clocks(clocks);
        if self.smpc.take_irq() {
            self.scu.signal(7);
        }
        Ok(command)
    }
    /// Advance the main-clock devices together over `delta`, which never
    /// crosses one of their own events.
    fn fast_devices(&mut self, delta: u32) -> Result<(), ScuError> {
        self.fast_devices_at = self.fast_devices_at.wrapping_add(u64::from(delta));
        self.onchip[0].advance_to_event(delta);
        if self.slave_enabled {
            self.onchip[1].advance_to_event(delta);
        }
        self.scu.advance_clocks(delta)?;
        if self.advance_fast_vdp1(delta)? {
            self.scu.signal(13);
        }
        let raster_event = self.raster.advance(delta);
        // An event-free advance in line rendering leaves its front changes
        // marked; they are read when the held advance is next recorded.
        #[cfg(any(test, feature = "video-worker"))]
        let video_before = if raster_event.is_none() && self.video_front_deferred() {
            Vec::new()
        } else {
            self.vdp1.take_display_journal()
        };
        self.raster_event(raster_event);
        #[cfg(any(test, feature = "video-worker"))]
        self.record_video_advance(delta, video_before, raster_event);
        for processor in [Processor::Master, Processor::Slave] {
            if self.cpu_reset_active(processor) {
                self.hold_cpu_reset(processor);
            }
        }
        Ok(())
    }
    fn charge_fast_vdp1_busy(&self, (vram, framebuffer): (bool, bool), clocks: u32) {
        for (busy, held) in self.fast_vdp1_busy.iter().zip([vram, framebuffer]) {
            if held {
                busy.set(busy.get().saturating_add(clocks));
            }
        }
    }
    /// Relaxed playback: VDP1 first spends the charged system-side port
    /// clocks stalled, as the exact scheduler stalls it beat by beat, then
    /// draws freely. Charges beyond `delta` carry into the next catch-up.
    fn advance_fast_vdp1(&mut self, delta: u32) -> Result<bool, BusError> {
        let [vram, framebuffer] = self.fast_vdp1_busy.each_ref().map(|busy| {
            let held = busy.get().min(delta);
            busy.set(busy.get() - held);
            held
        });
        let mut ended = false;
        let mut done = 0;
        for (until, vram_busy, framebuffer_busy) in [
            (vram.min(framebuffer), true, true),
            (
                vram.max(framebuffer),
                vram > framebuffer,
                framebuffer > vram,
            ),
            (delta, false, false),
        ] {
            if until > done {
                ended |= self
                    .vdp1
                    .advance_with_bus(until - done, vram_busy, framebuffer_busy)?;
                done = until;
            }
        }
        Ok(ended)
    }
    /// `quiet`: the bus is quiet, so VDP1 front changes need no catch-up.
    fn fast_device_deadline(&self, quiet: bool) -> u32 {
        self.onchip[0]
            .clocks_to_event()
            .min(if self.slave_enabled {
                self.onchip[1].clocks_to_event()
            } else {
                u32::MAX
            })
            // Line rendering needs no VRAM access-slot edges.
            .min(self.raster.clocks_to_event())
            .min(self.scu.clocks_to_event())
            // VDP1 steps its own pixel and fetch edges inside one advance;
            // only command boundaries are visible to other devices.
            .min(if quiet {
                self.vdp1.clocks_to_relaxed_event()
            } else {
                self.vdp1.clocks_to_observable_event()
            })
    }

    /// Apply one raster edge to the video, SMPC and SCU devices, then publish
    /// the beam counters. Shared by the exact and relaxed schedulers.
    fn raster_event(&mut self, raster_event: Option<RasterEvent>) {
        match raster_event {
            Some(RasterEvent::HBlankIn) => {
                // The first HBlank-in after VBlank-OUT latches FCM/FCT before
                // this line is composed from the resulting front.
                self.vdp1.latch_frame_change();
                if self.raster.line < self.raster.display_lines() {
                    if self.render_video() {
                        self.vdp2
                            .scanline(&self.vdp1, usize::from(self.raster.line));
                    }
                    self.vdp1.erase_display_line(
                        usize::from(self.raster.line),
                        self.vdp2.dimensions().0,
                    );
                }
                self.vdp1.hblank_in();
                self.vdp2.hblank = true;
                self.scu.hblank_in();
            }
            Some(RasterEvent::VBlankIn) => {
                self.vdp1.vblank_in_for(self.raster.vblank_clocks());
                if self.render_video() {
                    self.vdp2.finish_field();
                }
                self.vdp2.hblank = false;
                self.vdp2.vblank = true;
                self.smpc.vblank_in();
                self.scu.signal(0);
            }
            Some(RasterEvent::VBlankOut) => {
                // Normal modes leave VBLANK during horizontal blank.
                self.vdp2.hblank = self.raster.line != 0;
                self.vdp2.vblank = false;
                self.scu.vblank_out();
                let active = self
                    .system_clock
                    .deadline(self.raster.active_clocks() + self.raster.clocks_to_line_zero());
                self.smpc.vblank_out_after(active);
                self.vdp1.begin_field();
                self.vdp2
                    .scan_field(self.raster.odd(), self.raster.status_odd());
                if self.render_video() && self.raster.line == 0 {
                    self.vdp2.begin_scanline(0);
                }
            }
            Some(RasterEvent::LineStart) => {
                self.vdp2.hblank = false;
                if self.render_video() && self.raster.line < self.raster.display_lines() {
                    self.vdp2.begin_scanline(usize::from(self.raster.line));
                }
            }
            None => (),
        }
        let (h, v) = self.raster.counters();
        self.vdp2.counters(h, v);
        self.vdp2
            .scan_field(self.raster.odd(), self.raster.status_odd());
    }

    /// SMPC §§2.3.9–10: PLL change resets the listed LSIs, not work RAM,
    /// the master architectural state, CD block or battery-backed storage.
    fn sound_enabled_view(&self) -> bool {
        #[cfg(any(test, feature = "sound-worker"))]
        {
            self.sound_enabled()
        }
        #[cfg(not(any(test, feature = "sound-worker")))]
        {
            self.sound.enabled
        }
    }
    /// SMPC SNDON/SNDOFF completion.
    pub(crate) fn set_sound_enabled(&mut self, enabled: bool) -> Result<(), BusError> {
        #[cfg(any(test, feature = "sound-worker"))]
        if self.remote_sound_enable(enabled) {
            return Ok(());
        }
        self.sound.set_enabled(enabled)
    }
    fn change_system_clock(&mut self, fast: bool) {
        #[cfg(any(test, feature = "sound-worker"))]
        self.settle_remote_sound();
        self.display_deadline = 0;
        self.system_clock.select(fast);
        self.raster.select_clock(fast);
        // The held advance keeps the replaced front's last changes.
        #[cfg(any(test, feature = "video-worker"))]
        self.settle_video_front();
        self.vdp1 = Vdp1::default();
        #[cfg(any(test, feature = "video-worker"))]
        {
            self.vdp1
                .enable_display_journal(self.video_domain.is_some());
            self.record_video_command(video_queue::Command::Clock(fast));
        }
        self.vdp2 = Vdp2::clocked();
        self.vdp2.set_clocked(!self.fast_video);
        self.vdp2.pal = self.raster.pal;
        self.raster.configure(0);
        self.scu = Scu::default();
        self.cancel_scu_transaction();
        self.sound_origin += self.sound.time;
        self.sound = Sound::default();
        self.set_slave_enabled(false);
    }

    /// Advance attached hardware in reference clocks without issuing CPU
    /// instructions. Machine coordinates command completions with CPU state.
    pub fn advance_clocks(&mut self, clocks: u32) -> Result<Option<u8>, ScuError> {
        self.advance_clocks_with_sound(clocks, false, false, false)
    }

    #[inline]
    fn boundary_grant_reuse_enabled(&self) -> bool {
        #[cfg(any(test, feature = "kernel-experiment"))]
        {
            self.boundary_grant_reuse
        }
        #[cfg(not(any(test, feature = "kernel-experiment")))]
        {
            true
        }
    }

    fn grant_at_advance(&mut self, grant_current: bool) -> bool {
        if grant_current {
            #[cfg(any(test, feature = "kernel-experiment"))]
            {
                self.boundary_grant_reuses[0] += 1;
            }
            true
        } else {
            self.grant_bus_transaction()
        }
    }

    fn advance_clocks_with_sound(
        &mut self,
        clocks: u32,
        coalesced: bool,
        mut irq_samples_current: bool,
        mut grant_current: bool,
    ) -> Result<Option<u8>, ScuError> {
        let mut remaining = clocks;
        let mut command = None;
        while remaining != 0 {
            let quiet_grant = self.grant_at_advance(std::mem::take(&mut grant_current));
            let current = std::mem::take(&mut irq_samples_current) & quiet_grant;
            let delta = self.reference_deadline_with_sound(
                remaining.min(self.system_clock.deadline(self.main_deadline()).max(1)),
                coalesced,
            );
            let main_clocks = self.system_clock.advance(delta);
            if let Some(completed) = self.advance_main_clocks_with_irq_sample(
                main_clocks,
                delta,
                current,
                quiet_grant && self.boundary_grant_reuse_enabled(),
            )? {
                if matches!(completed, 0x0E | 0x0F) {
                    self.change_system_clock(completed == 0x0E);
                }
                command = Some(completed);
            }
            remaining -= delta;
        }
        Ok(command)
    }
    /// Stop at a main-clock boundary even when two PLL ticks share one
    /// reference tick. The CPU can issue between them; fixed domains advance
    /// once. Longer idle intervals retain the existing batched fast path.
    pub(crate) fn advance_cpu_clocks(&mut self, main: u32) -> Result<(u32, Option<u8>), ScuError> {
        self.advance_cpu_clocks_with_sound(main, false)
    }
    pub(crate) fn advance_cpu_clocks_after_irq_sample(
        &mut self,
        main: u32,
        irq_samples_current: bool,
        quiet_grant: bool,
    ) -> Result<(u32, Option<u8>), ScuError> {
        self.advance_cpu_clocks_with_irq_sample(
            main,
            false,
            irq_samples_current,
            quiet_grant && self.boundary_grant_reuse_enabled(),
        )
    }
    pub(crate) fn advance_cpu_clocks_with_sound(
        &mut self,
        main: u32,
        coalesced: bool,
    ) -> Result<(u32, Option<u8>), ScuError> {
        self.advance_cpu_clocks_with_irq_sample(main, coalesced, false, false)
    }
    fn advance_cpu_clocks_with_irq_sample(
        &mut self,
        main: u32,
        coalesced: bool,
        irq_samples_current: bool,
        grant_current: bool,
    ) -> Result<(u32, Option<u8>), ScuError> {
        if coalesced && let Some(result) = self.try_coalesced_wait(main) {
            return result;
        }
        if self.pending_main_clocks == 0 {
            if self.system_clock.is_reference() {
                let reference = self.reference_deadline_with_sound(main, coalesced);
                if reference == 1 {
                    let quiet_grant = self.grant_at_advance(grant_current);
                    let current = irq_samples_current & quiet_grant;
                    let command = self.advance_main_clocks_with_irq_sample(
                        1,
                        1,
                        current,
                        quiet_grant && self.boundary_grant_reuse_enabled(),
                    )?;
                    if let Some(completed @ (0x0E | 0x0F)) = command {
                        self.change_system_clock(completed == 0x0E);
                    }
                    return Ok((1, command));
                }
                return self
                    .advance_clocks_with_sound(
                        reference,
                        coalesced,
                        irq_samples_current,
                        grant_current,
                    )
                    .map(|command| (reference, command));
            }
            // Fixed-domain events can establish a new recognition deadline.
            // Yield to Machine at that reference edge, even inside a longer
            // main-clock idle batch. Bound reference ticks after PLL conversion
            // so fractional phase and two-main-tick edges remain intact.
            let reference = self
                .reference_deadline_with_sound(self.system_clock.deadline(main), coalesced)
                .saturating_sub(1);
            if reference > 0 {
                return self
                    .advance_clocks_with_sound(
                        reference,
                        coalesced,
                        irq_samples_current,
                        grant_current,
                    )
                    .map(|command| (reference, command));
            }
            self.pending_main_clocks = self.system_clock.advance(1);
            if self.pending_main_clocks == 0 {
                return self
                    .advance_main_clocks_with_irq_sample(0, 1, false, false)
                    .map(|command| (1, command));
            }
            self.pending_main_clocks -= 1;
            let command =
                self.advance_main_clocks_with_irq_sample(1, 1, irq_samples_current, grant_current)?;
            if let Some(completed @ (0x0E | 0x0F)) = command {
                self.change_system_clock(completed == 0x0E);
                self.pending_main_clocks = 0;
            }
            return Ok((1, command));
        }
        self.pending_main_clocks -= 1;
        self.advance_main_clocks_with_irq_sample(1, 0, irq_samples_current, grant_current)
            .map(|command| (0, command))
    }
    /// Replaces ROM atomically. Machine reset separately discards old ROM first.
    pub fn load_bios(&mut self, bytes: &[u8]) -> Result<(), BusError> {
        if bytes.len() != BIOS_SIZE {
            return Err(BusError::BiosLength {
                actual: bytes.len(),
            });
        }
        self.bios = Some(bytes.to_vec());
        Ok(())
    }

    /// Completed character from an external SCI adapter. No implicit loopback.
    pub fn supply_serial_character(
        &mut self,
        processor: Processor,
        byte: u8,
        errors: u8,
        multiprocessor: bool,
    ) {
        self.onchip[processor as usize].receive_serial(byte, errors, multiprocessor);
    }
    pub fn take_serial_output(&mut self, processor: Processor) -> Option<u8> {
        self.onchip[processor as usize].take_serial_output()
    }

    pub fn set_reset_button(&mut self, pressed: bool) -> bool {
        self.smpc.set_reset_button(pressed)
    }
    /// Physical video standard strap, independent of software region flags.
    pub fn set_pal(&mut self, pal: bool) {
        #[cfg(any(test, feature = "video-worker"))]
        self.record_video_command(video_queue::Command::Pal(pal));
        self.display_deadline = 0;
        self.raster.pal = pal;
        self.vdp2.pal = pal;
        self.system_clock.set_pal(pal);
    }
    #[cfg(all(target_arch = "wasm32", feature = "kernel-experiment"))]
    pub(crate) fn set_cd_quiet_data(&mut self, enabled: bool) {
        self.cd.set_quiet_data_enabled(enabled);
    }

    #[cfg(all(target_arch = "wasm32", feature = "kernel-experiment"))]
    pub(crate) fn cd_quiet_data(&self) -> (bool, u64) {
        (self.cd.quiet_data_enabled, self.cd.quiet_data_steps)
    }

    pub fn set_region(&mut self, region: crate::smpc::Region) {
        self.smpc.set_region(region);
    }

    #[cfg(all(target_arch = "wasm32", feature = "kernel-experiment"))]
    pub(crate) fn set_smpc_quiet_interval(&mut self, enabled: bool) {
        self.smpc.set_quiet_interval_enabled(enabled);
    }

    #[cfg(all(target_arch = "wasm32", feature = "kernel-experiment"))]
    pub(crate) fn smpc_quiet_interval(&self) -> (bool, u64) {
        (
            self.smpc.quiet_interval_enabled(),
            self.smpc.quiet_interval_steps,
        )
    }
    pub fn set_analog(&mut self, port: usize, axes: Option<[u8; 3]>) {
        self.smpc.set_analog(port, axes);
    }
    pub fn set_3d_pad(&mut self, port: usize, axes: Option<[u8; 4]>) {
        self.smpc.set_3d_pad(port, axes);
    }
    pub fn set_3d_pad_digital(&mut self, port: usize, buttons: u16) {
        self.smpc.set_3d_pad_digital(port, buttons);
    }

    pub(crate) fn set_peripheral_th(&mut self, port: usize, high: bool) {
        if self.smpc.set_th(port, high) {
            self.vdp2.external_latch();
            self.scu.signal(8);
        }
    }
    pub fn set_buttons(&mut self, buttons: u16) {
        self.smpc.set_buttons(buttons);
    }

    pub fn set_port2_buttons(&mut self, buttons: u16) {
        self.smpc.set_port2_buttons(buttons);
    }

    /// Reset volatile hardware while retaining battery-backed bytes, including
    /// when a subsequent boot image is rejected.
    pub(crate) fn reset_volatile(&mut self) {
        #[cfg(any(test, feature = "sound-worker"))]
        let remote_sound = {
            self.settle_remote_sound();
            // Sound restarts at time zero.
            self.remote_sound.last_read.set(0);
            std::mem::take(&mut self.remote_sound)
        };
        let pal = self.raster.pal;
        #[cfg(any(test, feature = "video-worker"))]
        self.settle_video_front();
        #[cfg(any(test, feature = "video-worker"))]
        let video_domain = self.video_domain.take();
        let backup = std::mem::take(&mut self.backup);
        let cartridge = std::mem::take(&mut self.cartridge);
        let mut smpc = std::mem::take(&mut self.smpc);
        smpc.reset_volatile();
        let mut cartridge = cartridge;
        cartridge.power_cycle();
        *self = Self {
            #[cfg(any(test, feature = "sound-worker"))]
            remote_sound,
            #[cfg(any(test, feature = "video-worker"))]
            video_domain,
            backup,
            cartridge,
            smpc,
            ..Self::default()
        };
        #[cfg(any(test, feature = "video-worker"))]
        {
            self.vdp1
                .enable_display_journal(self.video_domain.is_some());
            self.record_video_command(video_queue::Command::Reset { pal });
        }
        self.set_pal(pal);
    }

    /// ST-169 §2.3.8: SYSRES restarts the installed ROM, clears volatile
    /// hardware/memory and retains the physical disc and battery-backed state.
    pub(crate) fn system_reset(&mut self) {
        #[cfg(any(test, feature = "sound-worker"))]
        let sound_rendezvous = std::mem::take(&mut self.sound_rendezvous);
        // The owner discards a remote interval; the next handoff continues
        // the same transfer generations.
        #[cfg(any(test, feature = "sound-worker"))]
        let remote_sound = {
            self.settle_remote_sound();
            // Sound restarts at time zero.
            self.remote_sound.last_read.set(0);
            std::mem::take(&mut self.remote_sound)
        };
        let bios = self.bios.take();
        let media = self.cd.media().cloned();
        let cover_open = self.cd.cover_open();
        let pal = self.raster.pal;
        #[cfg(any(test, feature = "video-worker"))]
        self.settle_video_front();
        #[cfg(any(test, feature = "video-worker"))]
        let video_domain = self.video_domain.take();
        let backup = std::mem::take(&mut self.backup);
        let cartridge = std::mem::take(&mut self.cartridge);
        let mut smpc = std::mem::take(&mut self.smpc);
        smpc.system_reset();
        *self = Self {
            sound_origin: self.sound_origin + self.sound.time,
            #[cfg(any(test, feature = "sound-worker"))]
            sound_rendezvous,
            #[cfg(any(test, feature = "sound-worker"))]
            remote_sound,
            #[cfg(any(test, feature = "video-worker"))]
            video_domain,
            bios,
            backup,
            cartridge,
            smpc,
            ..Self::default()
        };
        #[cfg(any(test, feature = "video-worker"))]
        {
            self.vdp1
                .enable_display_journal(self.video_domain.is_some());
            self.record_video_command(video_queue::Command::Reset { pal });
        }
        self.set_pal(pal);
        if let Some(media) = media {
            self.cd.mount(media);
        }
        self.cd.set_cover_open(cover_open);
    }

    /// Debugger word access bypasses CD CR4-release and FIFO-consume effects.
    /// Other devices retain their existing bus inspection behavior.
    pub fn debug_read16(&self, address: u32) -> Result<u16, BusError> {
        let physical = Self::physical(address);
        if (crate::cd::REGISTERS..crate::cd::REGISTERS + 0x2C).contains(&physical)
            || (crate::cd::DATA..crate::cd::DATA + 4).contains(&physical)
            || physical == crate::cd::WORD_DATA
        {
            return self.cd.peek16(physical);
        }
        self.read16(address)
    }
    /// Preview both CD FIFO words, including a final odd word padded with FFFF.
    /// Architectural Memory reads continue to consume words normally.
    pub fn debug_read32(&self, address: u32) -> Result<u32, BusError> {
        if Self::physical(address) == crate::cd::DATA {
            return Ok(self.cd.peek_data32());
        }
        self.read32(address)
    }

    /// Read-only command observation; no device read or IRQ acknowledgement.
    pub fn smpc_command_state(&self) -> crate::smpc::diagnostics::CommandState {
        self.smpc.command_state()
    }

    fn smpc_error(&self, error: BusError, address: u32) -> BusError {
        match error {
            BusError::Smpc(mut fault) => {
                fault.main_clock = Some(self.main_clocks);
                fault.address = address;
                BusError::Smpc(fault)
            }
            other => other,
        }
    }
    fn check_smpc_width(
        &self,
        address: u32,
        width: usize,
        write: Option<u32>,
    ) -> Result<(), BusError> {
        // ST-169 §1.2/fig1.3: byte-only, before any lane side effects,
        // cache fill or BSC narrow-bus decomposition. Rejection is an emulator
        // boundary, not a claim about undefined electrical bus behavior.
        // Only CS0 addresses within the SMPC decode can map to its registers.
        let base = address & !0x2000_0000;
        if width == 1
            || address >= 0x4000_0000
            || !(SMPC.saturating_sub(width as u32)..SMPC + 0x80000).contains(&base)
        {
            return Ok(());
        }
        if (0..width)
            .any(|i| (SMPC..SMPC + 0x80).contains(&Self::physical(address.wrapping_add(i as u32))))
        {
            return Err(self.smpc_error(
                self.smpc.access_fault(
                    address,
                    width,
                    write,
                    crate::smpc::diagnostics::Rejection::ByteOnly,
                ),
                address,
            ));
        }
        Ok(())
    }

    // SH7604 §2.3: P1 cache-through accesses share the external physical bus.
    #[inline(always)]
    fn physical(address: u32) -> u32 {
        let address = if (0x2000_0000..0x4000_0000).contains(&address) {
            address - 0x2000_0000
        } else {
            address
        };
        // The high RAM chip decodes A19–A0 throughout CS3; A24–A20
        // do not select additional storage (Overview memory map / SCU §1.2).
        if address < 0x0010_0000 {
            address & 0x0007_FFFF
        } else if (SMPC..SMPC + 0x80000).contains(&address) {
            SMPC | (address & 0x7F)
        } else if (HIGH_WRAM..0x0800_0000).contains(&address) {
            HIGH_WRAM | (address & 0x000F_FFFF)
        } else if (LOW_WRAM..0x0040_0000).contains(&address) {
            LOW_WRAM | (address & 0x000F_FFFF)
        } else if (vdp1::VRAM..vdp1::FRAMEBUFFER).contains(&address) {
            vdp1::VRAM | (address & 0x0007_FFFF)
        } else if (vdp1::FRAMEBUFFER..vdp1::REGISTERS).contains(&address) {
            vdp1::FRAMEBUFFER | (address & 0x0003_FFFF)
        } else if (VRAM..crate::vdp2::CRAM).contains(&address) {
            VRAM | (address & 0x0007_FFFF)
        } else {
            address
        }
    }

    fn region(address: u32, width: usize) -> Result<(u8, usize), BusError> {
        if !address.is_multiple_of(width as u32) {
            return Err(BusError::Unaligned { address, width });
        }
        for (id, base, size) in [
            (0, 0, BIOS_SIZE),
            (1, LOW_WRAM, WRAM_SIZE),
            (2, HIGH_WRAM, WRAM_SIZE),
            (3, VRAM, 512 * 1024),
        ] {
            if let Some(offset) = address.checked_sub(base)
                && (offset as usize) < size
                && width <= size - offset as usize
            {
                return Ok((id, offset as usize));
            }
        }
        Err(BusError::Unmapped { address, width })
    }

    /// Unpopulated CPU/A-bus selects on the standard console (ST-097 §1.2,
    /// fig1.3). With no responding device, use pulled-up data pins. Writes
    /// still occupy bus cycles but cannot change storage. This deterministic
    /// policy is confined to absent devices; implemented-chip register holes
    /// continue to report unsupported behavior instead of silently succeeding.
    fn unconnected(address: u32) -> bool {
        (0x0040_0000..0x0100_0000).contains(&address)
            || (0x0100_0004..0x0180_0000).contains(&address)
            || (0x0180_0004..0x0200_0000).contains(&address)
            || (0x0500_0000..0x0580_0000).contains(&address)
            || (0x0590_0000..0x05A0_0000).contains(&address)
    }

    #[inline]
    fn direct_wram_access_enabled(&self) -> bool {
        #[cfg(any(test, feature = "kernel-experiment"))]
        {
            self.direct_wram_access
        }
        #[cfg(not(any(test, feature = "kernel-experiment")))]
        {
            true
        }
    }

    fn wram_port<const N: usize>(address: u32) -> Option<(bool, usize)> {
        // The preceding physical decode has already applied CS0/CS3 mirrors.
        let bank = address & !(WRAM_SIZE as u32 - 1);
        let offset = (address & (WRAM_SIZE as u32 - 1)) as usize;
        (N <= 16
            && offset + N <= WRAM_SIZE
            && address.is_multiple_of(N as u32)
            && matches!(bank, LOW_WRAM | HIGH_WRAM))
        .then_some((bank == HIGH_WRAM, offset))
    }

    fn read<const N: usize>(&self, guest_address: u32) -> Result<[u8; N], BusError> {
        let address = Self::physical(guest_address);
        if self.direct_wram_access_enabled()
            && let Some((high, offset)) = Self::wram_port::<N>(address)
        {
            let ram = if high { &self.high } else { &self.low };
            #[cfg(any(test, feature = "kernel-experiment"))]
            self.direct_wram_reads.set(self.direct_wram_reads.get() + 1);
            return Ok(ram[offset..offset + N].try_into().unwrap());
        }
        self.check_smpc_width(guest_address, N, None)?;
        if !address.is_multiple_of(N as u32) {
            return Err(BusError::Unaligned { address, width: N });
        }
        if (0x0200_0000..0x0500_0000).contains(&address) {
            return Ok(std::array::from_fn(|i| {
                self.cartridge.read(address + i as u32)
            }));
        }
        if Self::unconnected(address)
            || (0x0100_0000..0x0100_0004).contains(&address)
            || (0x0180_0000..0x0180_0004).contains(&address)
        {
            return Ok([255; N]);
        }
        if (crate::cd::REGISTERS..crate::cd::REGISTERS + 0x2C).contains(&address)
            || (crate::cd::DATA..crate::cd::DATA + 4).contains(&address)
            || address == crate::cd::WORD_DATA
        {
            if N != 2 && !(N == 4 && address == crate::cd::DATA) {
                return Err(BusError::UnsupportedDevice { address, width: N });
            }
            let mut bytes = [0; N];
            for pair in bytes.as_chunks_mut::<2>().0 {
                pair.copy_from_slice(&self.cd.read16(address)?.to_be_bytes());
                #[cfg(any(test, feature = "kernel-experiment"))]
                if self.sound.projected() && self.cd.sound_independent_query_access(address, None) {
                    let count = &self.sound_rendezvous.cd_query_counts[0];
                    count.set(count.get() + 1);
                }
            }
            return Ok(bytes);
        }
        if (SOUND_RAM..SCSP + 0x1000).contains(&address) {
            #[cfg(any(test, feature = "sound-worker"))]
            if self.remote_sound.remote {
                return self.remote_sound_read::<N>(address);
            }
            #[cfg(any(test, feature = "sound-worker"))]
            self.remote_sound.last_read.set(self.sound.time);
            return self.sound.main_read::<N>(address);
        }
        for (base, memory) in [
            (vdp1::VRAM, self.vdp1.vram.as_slice()),
            (vdp1::FRAMEBUFFER, self.vdp1.draw_buffer()),
        ] {
            if let Some(offset) = address.checked_sub(base).map(|n| n as usize)
                && offset < memory.len()
                && N <= memory.len() - offset
            {
                let mut bytes = [0; N];
                bytes.copy_from_slice(&memory[offset..offset + N]);
                return Ok(bytes);
            }
        }
        if (crate::vdp2::CRAM..crate::vdp2::CRAM + 0x1000).contains(&address) {
            let offset = self
                .vdp2
                .cram_offset((address - crate::vdp2::CRAM) as usize);
            let mut bytes = [0; N];
            bytes.copy_from_slice(&self.vdp2.cram[offset..offset + N]);
            return Ok(bytes);
        }
        if (vdp1::REGISTERS..vdp1::REGISTERS + 0x18).contains(&address) {
            if N != 2 && N != 4 {
                return Err(BusError::UnsupportedDevice { address, width: N });
            }
            let mut bytes = [0; N];
            for (i, pair) in bytes.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                pair.copy_from_slice(&self.vdp1.read16(address + i as u32 * 2)?.to_be_bytes());
            }
            return Ok(bytes);
        }
        if (SCU..SCU + 0xD0).contains(&address) {
            if N != 4 {
                return Err(BusError::UnsupportedDevice { address, width: N });
            }
            let mut bytes = [0; N];
            #[cfg_attr(not(any(test, feature = "sound-worker")), allow(unused_mut))]
            let mut value = self.scu.read32(address)?;
            #[cfg(any(test, feature = "sound-worker"))]
            if address == SCU + 0xA4 {
                value |= self.remote_sound_request();
            }
            bytes.copy_from_slice(&value.to_be_bytes());
            return Ok(bytes);
        }
        if (BACKUP_RAM..BACKUP_RAM + BACKUP_SELECT).contains(&address) {
            let mut bytes = [0; N];
            for (i, byte) in bytes.iter_mut().enumerate() {
                *byte = self.backup.read8(address + i as u32)?;
            }
            return Ok(bytes);
        }
        if (SMPC..SMPC + 0x80).contains(&address) {
            let mut bytes = [0; N];
            for (i, byte) in bytes.iter_mut().enumerate() {
                let lane = address + i as u32;
                *byte = if lane & 1 == 0 {
                    255
                } else {
                    self.smpc
                        .read_ahead(lane, self.smpc_lead(self.fast_issuer.get()))
                        .map_err(|e| self.smpc_error(e, guest_address))?
                };
            }
            return Ok(bytes);
        }
        if (VDP2..VDP2 + 0x120).contains(&address) {
            if N != 2 && N != 4 {
                return Err(BusError::UnsupportedDevice { address, width: N });
            }
            let mut bytes = [0; N];
            for (i, pair) in bytes.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                pair.copy_from_slice(&self.vdp2.read16(address + i as u32 * 2)?.to_be_bytes());
            }
            return Ok(bytes);
        }
        let (id, offset) = Self::region(address, N)?;
        let memory = match id {
            0 => self
                .bios
                .as_ref()
                .ok_or(BusError::Unmapped { address, width: N })?,
            1 => &self.low,
            2 => &self.high,
            _ => &self.vdp2.vram,
        };
        let mut bytes = [0; N];
        bytes.copy_from_slice(&memory[offset..offset + N]);
        Ok(bytes)
    }

    fn write<const N: usize>(&mut self, address: u32, bytes: [u8; N]) -> Result<(), BusError> {
        self.write_from(Processor::Master, address, bytes)
    }

    #[inline(always)]
    fn write_wram<const N: usize>(&mut self, high: bool, offset: usize, bytes: [u8; N]) {
        let ram = if high { &mut self.high } else { &mut self.low };
        ram[offset..offset + N].copy_from_slice(&bytes);
        #[cfg(any(test, feature = "kernel-experiment"))]
        {
            self.direct_wram_writes += 1;
        }
    }

    fn before_video_write(&mut self) {
        // A deferred physical slot was already empty before this write's
        // completion. Preserve its duplicate-edge marker before a flush
        // or control write invalidates the proof. Other elapsed empty
        // slots have no observable effect and need no replay.
        if let Some((field, line, phase, _)) = self.raster.display_slot() {
            self.vdp2.mark_empty_display_edge(field, line, phase);
        }
        self.flush_video();
        // A flush can discard planned operands before the write. Keep
        // the board prediction conservative for every video mutation.
        self.display_deadline = 0;
    }

    fn write_from<const N: usize>(
        &mut self,
        issuer: Processor,
        guest_address: u32,
        bytes: [u8; N],
    ) -> Result<(), BusError> {
        let address = Self::physical(guest_address);
        if self.direct_wram_access_enabled()
            && let Some((high, offset)) = Self::wram_port::<N>(address)
        {
            self.write_wram(high, offset, bytes);
            return Ok(());
        }
        let value = bytes.iter().fold(0u32, |v, b| v << 8 | u32::from(*b));
        self.check_smpc_width(guest_address, N, Some(value))?;
        if (vdp1::FRAMEBUFFER..vdp1::REGISTERS + 0x18).contains(&address)
            || (VRAM..VDP2 + 0x120).contains(&address)
        {
            self.before_video_write();
        }
        if !address.is_multiple_of(N as u32) {
            return Err(BusError::Unaligned { address, width: N });
        }
        if (0x0200_0000..0x0500_0000).contains(&address) {
            for (i, byte) in bytes.into_iter().enumerate() {
                self.cartridge.write(address + i as u32, byte);
            }
            return Ok(());
        }
        if Self::unconnected(address) {
            return Ok(());
        }
        if (crate::cd::REGISTERS..crate::cd::REGISTERS + 0x2C).contains(&address)
            || (crate::cd::DATA..crate::cd::DATA + 4).contains(&address)
            || address == crate::cd::WORD_DATA
        {
            if N != 2 && !(N == 4 && address == crate::cd::DATA) {
                return Err(BusError::UnsupportedDevice { address, width: N });
            }
            for pair in bytes.as_chunks::<2>().0 {
                self.cd.write16(address, u16::from_be_bytes(*pair))?;
                #[cfg(any(test, feature = "kernel-experiment"))]
                if self.sound.projected()
                    && self.cd.sound_independent_query_access(
                        address,
                        Some(u32::from(u16::from_be_bytes(*pair))),
                    )
                {
                    let count = &self.sound_rendezvous.cd_query_counts[1];
                    count.set(count.get() + 1);
                }
            }
            return Ok(());
        }
        // ST-202 §1.2: word strobes signal slave at 21000000 and master
        // at 21800000. Both cacheable and cache-through aliases share the wire.
        if (0x0100_0000..0x0100_0004).contains(&address)
            || (0x0180_0000..0x0180_0004).contains(&address)
        {
            if N != 2 && N != 4 {
                return Err(BusError::UnsupportedDevice { address, width: N });
            }
            let target = usize::from(address < 0x0180_0000);
            if target == 0 || self.slave_enabled {
                self.onchip[target].capture_strobe();
                self.slave_strobed |= target == 1 && self.fast_running;
            }
            return Ok(());
        }
        if (SOUND_RAM..SCSP + 0x1000).contains(&address) {
            #[cfg(any(test, feature = "sound-worker"))]
            if self.remote_sound_write(address, &bytes) {
                return Ok(());
            }
            return self.sound.main_write(address, &bytes);
        }
        if (vdp1::VRAM..vdp1::VRAM + vdp1::VRAM_SIZE as u32).contains(&address) {
            let offset = (address - vdp1::VRAM) as usize;
            self.vdp1.vram[offset..offset + N].copy_from_slice(&bytes);
            return Ok(());
        }
        if (crate::vdp2::CRAM..crate::vdp2::CRAM + 0x1000).contains(&address) {
            let offset = self
                .vdp2
                .cram_offset((address - crate::vdp2::CRAM) as usize);
            self.vdp2.cram[offset..offset + N].copy_from_slice(&bytes);
            #[cfg(any(test, feature = "video-worker"))]
            if self.video_domain.is_some() {
                self.record_video_command(video_queue::Command::Cram {
                    offset,
                    bytes: bytes.to_vec(),
                });
            }
            return Ok(());
        }
        if (vdp1::FRAMEBUFFER..vdp1::FRAMEBUFFER + vdp1::BUFFER_SIZE as u32).contains(&address) {
            let offset = (address - vdp1::FRAMEBUFFER) as usize;
            self.vdp1.draw_buffer_mut()[offset..offset + N].copy_from_slice(&bytes);
            return Ok(());
        }
        if (vdp1::REGISTERS..vdp1::REGISTERS + 0x18).contains(&address) {
            if N != 2 && N != 4 {
                return Err(BusError::UnsupportedDevice { address, width: N });
            }
            for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
                Vdp1::validate_write(address + i as u32 * 2, u16::from_be_bytes(*pair))?;
            }
            for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
                let target = address + i as u32 * 2;
                let value = u16::from_be_bytes(*pair);
                self.vdp1.write16(target, value)?;
                #[cfg(any(test, feature = "video-worker"))]
                if target == vdp1::REGISTERS {
                    self.record_video_command(video_queue::Command::FrontMode(value));
                }
            }
            return Ok(());
        }
        if (SCU..SCU + 0xD0).contains(&address) {
            if N != 4 {
                return Err(BusError::UnsupportedDevice { address, width: N });
            }
            let value = u32::from_be_bytes(bytes.as_slice().try_into().unwrap());
            #[cfg(any(test, feature = "sound-worker"))]
            self.remote_sound_scu_write(address, value);
            return self.scu.write32(address, value);
        }
        if (BACKUP_RAM..BACKUP_RAM + BACKUP_SELECT).contains(&address) {
            for (i, byte) in bytes.into_iter().enumerate() {
                self.backup.write8(address + i as u32, byte)?;
            }
            return Ok(());
        }
        if (SMPC..SMPC + 0x80).contains(&address) {
            for (i, byte) in bytes.into_iter().enumerate() {
                let lane = address + i as u32;
                if lane & 1 != 0 {
                    let lead = self.smpc_lead(issuer);
                    self.smpc
                        .write_ahead(issuer, lane, byte, lead)
                        .map_err(|e| self.smpc_error(e, guest_address))?;
                }
            }
            return Ok(());
        }
        if (VDP2..VDP2 + 0x120).contains(&address) {
            // A byte write replaces its lane of the register halfword, as for
            // CRAM. An SCU DMA two-byte fringe (ST-097 fig.2.1) thus leaves
            // the halfword that Mednafen writes as one 16-bit unit.
            let (address, bytes) = if N == 1 {
                let even = address & !1;
                let mut pair = self.vdp2.register_word(even).to_be_bytes();
                pair[(address & 1) as usize] = bytes[0];
                (even, pair.to_vec())
            } else {
                (address, bytes.to_vec())
            };
            // Validate the entire access before mutating either halfword.
            for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
                let target = address + i as u32 * 2;
                Vdp2::validate_value(target, u16::from_be_bytes(*pair))?;
            }
            for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
                let target = address + i as u32 * 2;
                let value = u16::from_be_bytes([pair[0], pair[1]]);
                self.vdp2.write16(target, value)?;
                #[cfg(any(test, feature = "video-worker"))]
                self.record_video_command(video_queue::Command::Register {
                    address: target,
                    value,
                });
                if target == VDP2 {
                    self.raster.configure(value);
                }
            }
            return Ok(());
        }
        let (id, offset) = Self::region(address, N)?;
        let memory = match id {
            0 if self.bios.is_some() => return Err(BusError::ReadOnly { address, width: N }),
            0 => return Err(BusError::Unmapped { address, width: N }),
            1 => &mut self.low,
            2 => &mut self.high,
            _ => &mut self.vdp2.vram,
        };
        memory[offset..offset + N].copy_from_slice(&bytes);
        #[cfg(any(test, feature = "video-worker"))]
        if id == 3 && self.video_domain.is_some() {
            self.record_video_command(video_queue::Command::Vram {
                offset,
                bytes: bytes.to_vec(),
            });
        }
        Ok(())
    }
}

/// CCR is a byte register. A word write takes the low byte and a word read
/// returns it in both lanes (Mednafen `sh7095.inc` CCR handling).
fn ccr_word(control: u8) -> u16 {
    u16::from_be_bytes([control, control])
}

impl Memory for Bus {
    fn check_exception_access(&self, address: u32, write: Option<u32>) -> Result<(), BusError> {
        self.check_smpc_width(address, 4, write)
    }
    fn read8(&self, address: u32) -> Result<u8, BusError> {
        if address == CCR {
            return Ok(self.cache[0].borrow().control());
        }
        if address >= 0xFFFF_FE00 {
            return self.onchip[0].read8(address);
        }
        Ok(self.read::<1>(address)?[0])
    }
    fn read16(&self, address: u32) -> Result<u16, BusError> {
        if address == CCR {
            return Ok(ccr_word(self.cache[0].borrow().control()));
        }
        if address >= 0xFFFF_FE00 {
            return self.onchip[0].read16(address);
        }
        Ok(u16::from_be_bytes(self.read(address)?))
    }
    fn read32(&self, address: u32) -> Result<u32, BusError> {
        if address >= 0xFFFF_FE00 {
            return self.onchip[0].read32(address);
        }
        Ok(u32::from_be_bytes(self.read(address)?))
    }
    fn write8(&mut self, address: u32, value: u8) -> Result<(), BusError> {
        if address == CCR {
            self.cache[0].get_mut().set_control(value);
            return Ok(());
        }
        if address >= 0xFFFF_FE00 {
            return self.onchip[0].write8(address, value);
        }
        self.write(address, [value])
    }
    fn write16(&mut self, address: u32, value: u16) -> Result<(), BusError> {
        if address == CCR {
            self.cache[0].get_mut().set_control(value as u8);
            return Ok(());
        }
        if address >= 0xFFFF_FE00 {
            return self.onchip[0].write16(address, value);
        }
        self.write(address, value.to_be_bytes())
    }
    fn write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        if address >= 0xFFFF_FE00 {
            return self.onchip[0].write32(address, value);
        }
        self.write(address, value.to_be_bytes())
    }
}

impl CpuBus<'_> {
    /// Lean playback: the Work RAM array and offset an aligned CPU access
    /// decodes to (the masks ignore the cache-through bit and mirrors).
    /// Lean playback keeps no cache lines, but guest code depends on how
    /// long a cold interrupt handler takes (Chaos Seed polls its pads only
    /// when its VBlank-out handler reads VCNT after the line counter wraps).
    /// A direct-mapped map of line addresses, as large as the 4 KiB cache,
    /// stands in for it: these are the clocks of a line it does not hold.
    #[inline(always)]
    fn lean_refill(&self, line: u32) -> u32 {
        let warm = &self.bus.lean_warm[self.processor as usize][(line & 255) as usize];
        if warm.get() == line {
            return 0;
        }
        warm.set(line);
        if self.processor == Processor::Master {
            let refills = &self.bus.lean_refills;
            refills.set(refills.get() + 1);
        }
        LEAN_REFILL
    }
    // Lean playback's accesses outside Work RAM, and stores the bus must
    // see: kept out of the run loop, which is faster in Wasm without them.
    #[cold]
    #[inline(never)]
    fn lean_fetch_bios(&self, pc: u32) -> Option<u16> {
        // The caller passes the ROM and its mirrors alone: none of the
        // general decoder's other selects can match.
        debug_assert_eq!(pc & BIOS_MASK, 0);
        if pc & 1 != 0 {
            return None;
        }
        let offset = pc as usize & (BIOS_SIZE - 1);
        let bios = self.bus.bios.as_ref()?;
        Some(u16::from_be_bytes([bios[offset], bios[offset + 1]]))
    }
    #[cold]
    #[inline(never)]
    fn lean_read_bios(&self, address: u32, width: u32) -> u32 {
        match width {
            1 => u32::from(self.bus.read::<1>(address).expect("BIOS read")[0]),
            2 => u32::from(u16::from_be_bytes(
                self.bus.read::<2>(address).expect("BIOS read"),
            )),
            _ => u32::from_be_bytes(self.bus.read::<4>(address).expect("BIOS read")),
        }
    }
    #[cold]
    #[inline(never)]
    fn lean_write_bus(&mut self, address: u32, width: u32, value: u32) {
        if self.bus.wait_log.is_some() && self.wait_store(address, width, value) {
            return;
        }
        match width {
            1 => self.write(address, [value as u8]),
            2 => self.write(address, (value as u16).to_be_bytes()),
            _ => self.write(address, value.to_be_bytes()),
        }
        .expect("RAM writes cannot fail");
    }
    /// Record the Work RAM longword that a store of the master is about to
    /// change. Returns whether the address is Work RAM, and which.
    fn wait_cell(&mut self, address: u32) -> Option<bool> {
        let high = address & HIGH_MASK == HIGH_WRAM;
        if !high && address & LOW_MASK != LOW_WRAM {
            return None;
        }
        let log = self.bus.wait_log.as_mut().expect("checked by the caller");
        log.writes += 1;
        if log.cells.len() == WaitLog::CELLS {
            log.foreign.set(true);
            return Some(high);
        }
        let ram = if high { &self.bus.high } else { &self.bus.low };
        let cell = (address & (WRAM_SIZE as u32 - 1)) as usize & !3;
        let before = u32::from_be_bytes(ram[cell..cell + 4].try_into().expect("a longword"));
        log.cells
            .push((u32::from(high) << 31 | cell as u32, before));
        Some(high)
    }
    /// A lean store of the master while its wait is recorded: record it,
    /// and make it if lean playback would have made it directly.
    fn wait_store(&mut self, address: u32, width: u32, value: u32) -> bool {
        if self.processor != Processor::Master {
            return false;
        }
        let Some(high) = self.wait_cell(address) else {
            let log = self.bus.wait_log.as_mut().expect("checked by the caller");
            log.writes += 1;
            log.foreign.set(true);
            return false;
        };
        let log = self.bus.wait_log.as_ref().expect("checked by the caller");
        if u32::from(log.direct[usize::from(high)]) < width {
            return false;
        }
        let offset = (address & (WRAM_SIZE as u32 - 1)) as usize;
        let ram = if high {
            &mut self.bus.high
        } else {
            &mut self.bus.low
        };
        match width {
            1 => ram[offset] = value as u8,
            2 => ram[offset..offset + 2].copy_from_slice(&(value as u16).to_be_bytes()),
            _ => ram[offset..offset + 4].copy_from_slice(&value.to_be_bytes()),
        }
        true
    }
    /// An ordinary write of the master while its wait is recorded: a Work
    /// RAM store, or a device write.
    #[cold]
    #[inline(never)]
    fn wait_write(&mut self, address: u32, width: u32) {
        if self.processor != Processor::Master {
            return;
        }
        if self.wait_cell(address).is_none() {
            let log = self.bus.wait_log.as_mut().expect("checked by the caller");
            log.writes += 1;
            self.wait_device(address, width, true);
        }
    }
    /// An ordinary read of the master while its wait is recorded. Work RAM
    /// and the BIOS need no account.
    #[cold]
    #[inline(never)]
    fn wait_read(&self, address: u32, width: u32) {
        let memory = address & HIGH_MASK == HIGH_WRAM
            || address & LOW_MASK == LOW_WRAM
            || (address < 0x4000_0000 && Bus::physical(address) < BIOS_SIZE as u32);
        if self.processor == Processor::Master && !memory {
            self.wait_device(address, width, false);
        }
    }
    /// A wait for the CD block reads its interrupt factors and the
    /// responses to its own commands, acknowledges factors, issues queries
    /// that change nothing in the block, and reads the timer status.
    fn wait_device(&self, address: u32, width: u32, write: bool) {
        let register = Bus::physical(address).wrapping_sub(crate::cd::REGISTERS);
        let allowed = if address >= 0x4000_0000 {
            address == crate::onchip::FRT + 1 && width == 1 && !write
        } else {
            width == 2
                && match register {
                    8 => true,
                    12 => !write,
                    // A response is the block's answer to a command until
                    // CR4 is read; after that a periodic report can
                    // replace it at any time.
                    0x18 | 0x1C | 0x20 => write || self.bus.cd.holds_response(),
                    0x24 if write => self.bus.cd.requests_query(),
                    0x24 => self.bus.cd.holds_response(),
                    _ => false,
                }
        };
        let log = self.bus.wait_log.as_ref().expect("checked by the caller");
        if !allowed {
            log.foreign.set(true);
        } else if address >= 0x4000_0000 {
            log.timer.set(true);
        } else if write || register == 0x24 {
            // As `CdBlock` counts them: every write, and the read of CR4.
            log.host.set(log.host.get().wrapping_add(1));
        }
    }
    /// The Work RAM behind a cacheable or cache-through address.
    #[inline(always)]
    fn lean_ram(&self, address: u32) -> Option<(&[u8; WRAM_SIZE], usize)> {
        let ram = if address & HIGH_MASK == HIGH_WRAM {
            &self.bus.high
        } else if address & LOW_MASK == LOW_WRAM {
            &self.bus.low
        } else {
            return None;
        };
        let ram: &[u8; WRAM_SIZE] = ram.as_slice().try_into().expect("Work RAM size");
        Some((ram, (address & (WRAM_SIZE as u32 - 1)) as usize))
    }
    /// A counted polling loop's operand, read with no effect, and whether
    /// a device holds it: Work RAM, or a CD block register whose read
    /// changes nothing.
    pub(crate) fn poll_peek(&self, address: u32, width: u32) -> Option<(u32, bool)> {
        if address & (width - 1) != 0 {
            return None;
        }
        if let Some((ram, offset)) = self.lean_ram(address) {
            let value = match width {
                1 => u32::from(ram[offset]),
                2 => u32::from(u16::from_be_bytes([ram[offset], ram[offset + 1]])),
                _ => u32::from_be_bytes([
                    ram[offset],
                    ram[offset + 1],
                    ram[offset + 2],
                    ram[offset + 3],
                ]),
            };
            return Some((value, false));
        }
        // HIRQ and its mask; reading CR4 releases the response latch.
        let register = Bus::physical(address).wrapping_sub(crate::cd::REGISTERS);
        if address >= 0x4000_0000 || width != 2 || !matches!(register, 8 | 12) {
            return None;
        }
        let value = self.bus.cd.peek16(Bus::physical(address)).ok()?;
        Some((u32::from(value), true))
    }
    /// The bus state an access's clocks depend on, between instructions.
    pub(crate) fn poll_timing(&self) -> [u32; 10] {
        let i = self.processor as usize;
        let chip = &self.bus.onchip[i];
        let posted = self.bus.fast_posted_until[i]
            .get()
            .saturating_sub(self.bus.fast_cpu_time[i].get());
        let [settling, configured] = self.bus.scu.abus_settling();
        [
            self.bus.cpu_bus_clocks[i].get(),
            chip.pending_wait_clocks(),
            self.bus.lean_debt[i].get(),
            self.bus.lean_penalty[i],
            chip.dma.cycle_steal_penalty(chip.serial_dma_requests()),
            u32::try_from(posted).unwrap_or(u32::MAX),
            chip.register_writes(),
            // The CD block's registers are the only device a loop reads.
            settling,
            configured,
            chip.external_settling(crate::cd::REGISTERS),
        ]
    }
    /// Lean playback holds the instruction or operand line at `address`.
    pub(crate) fn poll_warm(&self, address: u32) -> bool {
        let line = address >> 4;
        self.bus.lean_warm[self.processor as usize][(line & 255) as usize].get() == line
    }
    /// The last access on the CPU's bus and on the A-bus, each with the
    /// clocks it still occupies its bus.
    pub(crate) fn poll_held(&self) -> [Option<([u32; 4], u32)>; 2] {
        [
            self.bus.onchip[self.processor as usize].external_held(),
            self.bus.scu.abus_held(),
        ]
    }
    pub(crate) fn poll_accesses(&self) -> u64 {
        self.bus.cpu_external_accesses[self.processor as usize].get()
    }
    /// Count the instructions and uncached reads of `count` iterations
    /// applied without executing them, and leave each bus held by the
    /// iteration's last access for the `busy` clocks every iteration adds.
    pub(crate) fn poll_account(
        &self,
        count: u64,
        instructions: u64,
        accesses: u64,
        busy: [Option<([u32; 4], u32)>; 2],
    ) {
        let i = self.processor as usize;
        let chip = &self.bus.onchip[i];
        chip.count_cached_instructions(instructions * count);
        let total = &self.bus.cpu_external_accesses[i];
        total.set(total.get().wrapping_add(accesses * count));
        let held = self.poll_held();
        for (bus, (busy, held)) in busy.into_iter().zip(held).enumerate() {
            let Some((access, each)) = busy else {
                continue;
            };
            let added = u32::try_from(u64::from(each) * count).unwrap_or(u32::MAX);
            let busy = held.map_or(0, |(_, busy)| busy).saturating_add(added);
            if bus == 0 {
                chip.hold_external(access, busy);
            } else {
                self.bus.scu.hold_abus(access, busy);
            }
        }
    }
    /// Relaxed playback: the CPU's main clock for posted-store accounting.
    #[inline(always)]
    pub(crate) fn set_fast_time(&self, time: u64) {
        self.bus.fast_cpu_time[self.processor as usize].set(time);
    }
    /// Relaxed playback: main clocks for an instruction's states and waits.
    #[inline(always)]
    pub(crate) fn main_delay(&self, states: u32) -> u32 {
        self.bus.cpu_main_delay(self.processor, states)
    }
    pub(crate) fn fast_writes(&self) -> u64 {
        self.bus.fast_writes.get()
    }
    /// A direct-tier fetch or read that missed the cache or bypassed it.
    /// Stores are counted as writes; device accesses stop the tier.
    fn note_external_access(&self) {
        let accesses = &self.bus.cpu_external_accesses[self.processor as usize];
        accesses.set(accesses.get().wrapping_add(1));
    }
    /// Relaxed playback treats a polling loop as idle only if it wrote nothing.
    fn note_write(&self) {
        let writes = &self.bus.fast_writes;
        writes.set(writes.get().wrapping_add(1));
    }
    fn instruction_prefetchable(address: u32) -> bool {
        let physical = Bus::physical(address);
        address & 1 == 0
            && (physical < BIOS_SIZE as u32
                || (LOW_WRAM..LOW_WRAM + WRAM_SIZE as u32).contains(&physical)
                || (HIGH_WRAM..HIGH_WRAM + WRAM_SIZE as u32).contains(&physical)
                || Cache::partition(address) == 6)
    }
    fn fetch_instruction_word(
        &self,
        address: u32,
        read: impl FnOnce(u32) -> Result<[u8; 4], BusError>,
    ) -> Result<u16, BusError> {
        if address & 1 != 0 {
            return Err(BusError::Unaligned { address, width: 2 });
        }
        let index = self.processor as usize;
        let retained = &self.bus.instruction_word[index];
        if let Some((next, word)) = retained.get()
            && next == address
        {
            retained.set(None);
            return Ok(word);
        }
        let words = read(address & !3)?;
        self.bus.onchip[index].instruction_fetch(address & !3);
        if address & 2 == 0 {
            retained.set(Some((
                address + 2,
                u16::from_be_bytes([words[2], words[3]]),
            )));
            Ok(u16::from_be_bytes([words[0], words[1]]))
        } else {
            retained.set(None);
            Ok(u16::from_be_bytes([words[2], words[3]]))
        }
    }

    // ST-210 §3 item32; ST-097 §3.2 figs3.6–3.8. Only passive
    // memory endpoints are covered: never widen a side-effecting register.
    fn b_bus_memory(address: u32) -> bool {
        let physical = Bus::physical(address);
        (SOUND_RAM..SCSP).contains(&physical) || Self::video_memory(address)
    }
    fn video_memory(address: u32) -> bool {
        let physical = Bus::physical(address);
        (vdp1::VRAM..vdp1::REGISTERS).contains(&physical)
            || (VRAM..crate::vdp2::CRAM + 0x1000).contains(&physical)
    }

    fn external_read<const N: usize>(&self, address: u32) -> Result<[u8; N], BusError> {
        self.external_read_group(address, true, true, false)
    }
    fn external_read_group<const N: usize>(
        &self,
        address: u32,
        first: bool,
        last: bool,
        locked: bool,
    ) -> Result<[u8; N], BusError> {
        // Validate the complete DMA/refill unit before the BSC splits it
        // into narrow transfers. A refill's issuing operand is retained by
        // the cache callback separately from this generated longword.
        self.bus.check_smpc_width(address, N, None)?;
        let chip = &self.bus.onchip[self.processor as usize];
        if self.scheduled && self.cached && Self::b_bus_memory(address) {
            // `cached` selects the CPU adapter (even with CCR.CE=0),
            // distinguishing it from the on-chip DMAC adapter.
            // Architectural alignment was checked before reaching the bridge.
            // Both narrow lanes wait for the entire aligned external longword.
            // The journal retains each independently completed B-bus word.
            let base = address & !3;
            let mut unit = [0; 4];
            for phase in 0..2 {
                let value = self.scheduled_transfer(transactions::Transfer {
                    address: base + phase * 2,
                    width: 2,
                    write: None,
                    first: first && phase == 0,
                    last: last && phase == 1,
                    unit_end: base + 4,
                    locked,
                    bridge_read: true,
                    bridge_write: None,
                })?;
                unit[phase as usize * 2..phase as usize * 2 + 2]
                    .copy_from_slice(&(value as u16).to_be_bytes());
            }
            let lane = (address & 3) as usize;
            let mut result: [u8; N] = unit[lane..lane + N].try_into().unwrap();
            if chip.external_little_endian(Bus::physical(address)) {
                result.reverse();
            }
            return Ok(result);
        }
        let bus_width = chip.external_bus_width(Bus::physical(address));
        let little = chip.external_little_endian(Bus::physical(address));
        // H §7.3.2 figs.7.5/7.6: addresses/byte strobes do not change.
        // Reverse bytes within the operand; a longword on a word-wide bus
        // transfers its low word first. Byte operands are unchanged.
        let width = bus_width.min(N);
        let mut result = [0; N];
        for (i, bytes) in result.chunks_mut(width).enumerate() {
            let at = address + (i * width) as u32;
            let first = first && i == 0;
            let last = last && (i + 1) * width == N;
            if self.scheduled {
                let value = self.scheduled_transfer(transactions::Transfer {
                    address: at,
                    width,
                    write: None,
                    first,
                    last,
                    unit_end: address + N as u32,
                    locked,
                    bridge_read: false,
                    bridge_write: None,
                })?;
                bytes.copy_from_slice(&value.to_be_bytes()[4 - width..]);
            } else {
                match width {
                    1 => bytes.copy_from_slice(&self.bus.read::<1>(at)?),
                    2 => bytes.copy_from_slice(&self.bus.read::<2>(at)?),
                    _ => bytes.copy_from_slice(&self.bus.read::<4>(at)?),
                }
                let value = bytes.iter().fold(0u32, |v, b| v << 8 | u32::from(*b));
                self.observe_external(at, width, value, false, first, last);
            }
        }
        if little {
            result.reverse();
        }
        Ok(result)
    }
    fn external_write<const N: usize>(
        &mut self,
        address: u32,
        mut bytes: [u8; N],
    ) -> Result<(), BusError> {
        let chip = &self.bus.onchip[self.processor as usize];
        let bus_width = chip.external_bus_width(Bus::physical(address));
        let little = chip.external_little_endian(Bus::physical(address));
        let width = bus_width.min(N);
        if little {
            bytes.reverse();
        }
        // TAS keeps the external bus until its write completes. Ordinary CPU
        // and DMAC writes use the SH7604 BSC's single-entry buffer (§7.11.2).
        if self.scheduled && !self.buffered_write_locked() {
            return self.buffered_external_write(address, bytes);
        }
        // H §7.5.7: CKE stays low across an NMI wake. The CPU can
        // enter its handler but SDRAM cannot latch the exception frame.
        // Do not issue a DRAM command or suppress cache hit updates.
        if self.scheduled && self.nmi_stack_in_self_refresh(address) {
            return Ok(());
        }
        for (i, bytes) in bytes.chunks(width).enumerate() {
            let at = address + (i * width) as u32;
            let value = bytes.iter().fold(0u32, |v, b| v << 8 | u32::from(*b));
            if self.scheduled {
                self.scheduled_external(
                    at,
                    width,
                    Some(value),
                    i == 0,
                    (i + 1) * width == N,
                    false,
                )?;
                continue;
            }
            let result = match width {
                1 => self.bus.write_from(self.processor, at, [bytes[0]]),
                2 => self
                    .bus
                    .write_from(self.processor, at, [bytes[0], bytes[1]]),
                _ => self.bus.write_from(
                    self.processor,
                    at,
                    [bytes[0], bytes[1], bytes[2], bytes[3]],
                ),
            };
            // The ROM has no write-enable pin. Keep the checked host loader's
            // ReadOnly error, but a real CPU write completes without changing
            // ROM or manufacturing an SH-2 bus exception.
            match result {
                Ok(()) | Err(BusError::ReadOnly { .. }) => (),
                Err(error) => return Err(error),
            }
            let value = bytes.iter().fold(0u32, |v, b| v << 8 | u32::from(*b));
            self.observe_external(at, width, value, true, i == 0, (i + 1) * width == N);
        }
        Ok(())
    }
    fn observe(&self, address: u32, width: usize, value: u32, write: bool) {
        let index = self.processor as usize;
        self.bus.onchip[index].observe_access(address, width, value, write, self.cached, false);
    }
    fn observe_external(
        &self,
        address: u32,
        width: usize,
        value: u32,
        write: bool,
        first: bool,
        last: bool,
    ) {
        self.reserve_external::<false>(address, width, write, first, last, false);
        self.observe_external_data(address, width, value, write);
    }
    /// Relaxed playback issues peripheral accesses functionally; record one
    /// made while the exact scheduler would withhold the peripheral bus.
    fn note_fast_peripheral_access(&self) {
        let i = self.processor as usize;
        let chip = &self.bus.onchip[i];
        if self.bus.fast_running
            && chip
                .dma
                .sixteen_byte_cycle_steal(chip.serial_dma_requests())
        {
            self.bus.fast_peripheral_stall[i].set(true);
        }
    }
    /// `dmac` marks a scheduled SH-2 DMAC beat. Its duration comes from the
    /// arbiter, which also charges its VDP1 port ownership, so the relaxed
    /// CPU adjustments below (posted stores, the cycle-steal penalty and the
    /// per-access VDP1 charge) apply only to the CPU's own accesses.
    /// WRAM selects the first beat of a relaxed CPU Work RAM access,
    /// after alignment, width and the physical RAM port were checked.
    fn reserve_external<const WRAM: bool>(
        &self,
        address: u32,
        width: usize,
        write: bool,
        first: bool,
        last: bool,
        dmac: bool,
    ) {
        debug_assert!(
            !WRAM
                || (!self.scheduled
                    && self.bus.fast_running
                    && !dmac
                    && first
                    && address < 0x4000_0000
                    && Bus::wram_port::<1>(Bus::physical(address)).is_some())
        );
        if !WRAM && (0xFFFF8000..0xFFFFC000).contains(&address) && write && width == 2 {
            let i = self.processor as usize;
            let states = self.bus.onchip[i]
                .sdram_mode_states(address)
                .expect("validated MRS");
            self.bus.claim_external_bus(self.processor);
            self.bus.cpu_bus_clocks[i].set(self.bus.cpu_bus_clocks[i].get().saturating_add(states));
        } else if WRAM || address < 0x4000_0000 {
            let shared = self.bus.onchip[self.processor as usize]
                .shared_external_access(Bus::physical(address));
            if shared {
                self.bus.claim_external_bus(self.processor);
            }
            // H fig.7.7: ordinary external beats occupy T1/T2 even with no
            // software waits. Keep those clocks separate from Tw and internal
            // execution states; cache hits and on-chip accesses do not enter.
            let clocks = &self.bus.cpu_bus_clocks[self.processor as usize];
            let waits_before = self.bus.onchip[self.processor as usize].pending_wait_clocks();
            let base = self.bus.onchip[self.processor as usize].external_access(
                // Address decoding may mirror the RAM backing store, but
                // BSC row/bank comparators see the actual A26-A0 pins.
                address & 0x1FFF_FFFF,
                width,
                write,
                first,
                last,
            );
            clocks.set(clocks.get().saturating_add(base));
            let relaxed_cpu = WRAM || (self.bus.fast_running && !dmac);
            // CS0/CS3 RAM cannot select the SCU A-bus or a VDP port.
            if !WRAM {
                self.bus.onchip[self.processor as usize].add_external_wait_clocks(
                    self.bus
                        .scu
                        .abus_access(address & 0x1FFF_FFFF, width, write),
                );
                let physical = Bus::physical(address);
                if relaxed_cpu && !write && (SOUND_RAM..SCSP + 0x1000).contains(&physical) {
                    // The SCSP answers a main-CPU read in its own time: the
                    // SCU reads the aligned longword as two 16-bit B-bus
                    // cycles, whatever the operand, and holds the CPU until
                    // both are there. 24 clocks a halfword is the reference
                    // SCU's calibration (Mednafen/Beetle Saturn `BBusRW_DB`,
                    // 48 for a byte, word or longword; Ymir charges 40 an
                    // access). A title that polls a sound RAM mailbox for a
                    // fixed number of reads allows the sound CPU that long
                    // to answer. The exact scheduler keeps its own bridge
                    // phases and SCSP memory cycles.
                    let chip = &self.bus.onchip[self.processor as usize];
                    let own = base + chip.pending_wait_clocks().saturating_sub(waits_before);
                    // One beat carries the operand, unless CS2 is narrower
                    // than a longword and splits it into two.
                    let halves = if width == 4 || (first && last) { 2 } else { 1 };
                    chip.add_external_wait_clocks((SCSP_READ_CLOCKS * halves).saturating_sub(own));
                }
                if (VRAM..VRAM + 0x80000).contains(&physical) {
                    let slots = self.bus.vdp2.cpu_access_slots(physical);
                    self.bus.onchip[self.processor as usize].add_external_wait_clocks(
                        self.bus.raster.vram_wait_clocks(
                            slots,
                            self.bus.onchip[self.processor as usize].pending_wait_clocks(),
                        ),
                    );
                }

                if relaxed_cpu && (vdp1::VRAM..vdp1::REGISTERS).contains(&physical) {
                    // The SCU bridges the access as 16-bit B-bus cycles, each
                    // holding the VDP1 port for the access's cycles and waits.
                    let waits = self.bus.onchip[self.processor as usize]
                        .pending_wait_clocks()
                        .saturating_sub(waits_before);
                    let halves = width.div_ceil(2) as u32;
                    self.bus.charge_fast_vdp1_busy(
                        (physical < vdp1::FRAMEBUFFER, physical >= vdp1::FRAMEBUFFER),
                        base.saturating_add(waits).saturating_mul(halves),
                    );
                }
            }
            if relaxed_cpu {
                if first {
                    // A cycle-steal DMAC block returns the bus after each
                    // unit; relaxed playback charges its share per CPU access.
                    let chip = &self.bus.onchip[self.processor as usize];
                    chip.add_external_wait_clocks(
                        chip.dma.cycle_steal_penalty(chip.serial_dma_requests()),
                    );
                }
                self.post_fast_write(write, first, base, waits_before);
            }
        }
    }
    /// Relaxed playback follows the exact scheduler's buffered CPU writes:
    /// the internal bus accepts a store in one clock and the BSC finishes its
    /// beats while the CPU continues. The next external access waits for them.
    fn post_fast_write(&self, write: bool, first: bool, base: u32, waits_before: u32) {
        let i = self.processor as usize;
        let chip = &self.bus.onchip[i];
        let now = self.bus.fast_cpu_time[i].get();
        let until = &self.bus.fast_posted_until[i];
        let drain = u32::try_from(until.get().saturating_sub(now)).unwrap_or(u32::MAX);
        if write {
            let clocks = &self.bus.cpu_bus_clocks[i];
            let added = chip.pending_wait_clocks().saturating_sub(waits_before);
            clocks.set(clocks.get().saturating_sub(base));
            let accept = u32::from(first);
            chip.set_pending_wait_clocks(waits_before.saturating_add(if first {
                drain.saturating_add(accept)
            } else {
                0
            }));
            let start = until.get().max(now) + u64::from(accept);
            until.set(start + u64::from(base.saturating_add(added)));
        } else if drain != 0 {
            chip.add_wait_clocks(drain);
            until.set(now);
        }
    }
    fn observe_external_data(&self, address: u32, width: usize, value: u32, write: bool) {
        if address < 0x4000_0000
            && self.bus.onchip[self.processor as usize]
                .shared_external_access(Bus::physical(address))
        {
            self.bus.onchip[1 - self.processor as usize].observe_access(
                Bus::physical(address),
                width,
                value,
                write,
                false,
                true,
            );
        }
    }
    /// No scheduler boundary or external data observer can split this
    /// high RAM refill. Reserve the actual first beat for ownership,
    /// posted stores and cycle steal. Only the backing store is mirrored.
    fn relaxed_high_line(&self, address: u32) -> Option<[u8; 16]> {
        let i = self.processor as usize;
        let chip = &self.bus.onchip[i];
        if self.scheduled
            || !self.bus.fast_running
            || !self.bus.direct_wram_access_enabled()
            || !(HIGH_WRAM..0x0800_0000).contains(&address)
            || !chip.longword_sdram(address)
            || self.bus.onchip[1 - i].monitors_external_bus()
        {
            return None;
        }
        let line = address & !15;
        self.reserve_external::<true>(line | ((address + 4) & 12), 4, false, true, false, false);
        let base = chip.finish_relaxed_refill(address & !3);
        let clocks = &self.bus.cpu_bus_clocks[i];
        clocks.set(clocks.get().saturating_add(base));
        Some(self.bus.read::<16>(line).expect("aligned high RAM line"))
    }

    fn read<const N: usize>(&self, address: u32, instruction: bool) -> Result<[u8; N], BusError> {
        self.bus.check_smpc_width(address, N, None)?;
        if !address.is_multiple_of(N as u32) {
            return Err(BusError::Unaligned { address, width: N });
        }
        if self.cached {
            let mut cache = self.bus.cache[self.processor as usize].borrow_mut();
            if let Some(bytes) = cache.array_read(address)? {
                return Ok(bytes);
            }
            let mut index = 0;
            if let Some(bytes) = cache.read_with_line(
                address,
                instruction,
                || self.relaxed_high_line(address),
                |beat| {
                    index += 1;
                    self.external_read_group::<4>(beat, index == 1, index == 4, false)
                        .map_err(|error| match error {
                            BusError::Smpc(mut fault) => {
                                fault.refill = Some(crate::smpc::diagnostics::ReadUnit {
                                    address: beat,
                                    width: 4,
                                });
                                fault.address = address;
                                fault.width = N;
                                BusError::Smpc(fault)
                            }
                            other => other,
                        })
                },
            )? {
                return Ok(bytes);
            }
        }
        self.external_read::<N>(address)
    }
    fn write<const N: usize>(&mut self, address: u32, bytes: [u8; N]) -> Result<(), BusError> {
        let value = bytes.iter().fold(0u32, |v, b| v << 8 | u32::from(*b));
        self.bus.check_smpc_width(address, N, Some(value))?;
        if !address.is_multiple_of(N as u32) {
            return Err(BusError::Unaligned { address, width: N });
        }
        let index = self.processor as usize;
        if self.cached
            && self.bus.cache[index]
                .get_mut()
                .array_write(address, bytes)?
        {
            return Ok(());
        }
        self.external_write(address, bytes)?;
        if self.cached {
            self.bus.cache[index].get_mut().written(address, bytes);
        }
        Ok(())
    }
}
// One decoder for direct operands and the Wasm compiler's guards.
// Ignore the cache-through bit and the mirrors decoded by Bus::physical.
// Retain all other partition bits so device and on-chip accesses decline.
const HIGH_MASK: u32 = 0xde00_0000;
const LOW_MASK: u32 = 0xdfe0_0000;
const BIOS_MASK: u32 = 0xdff0_0000;

#[inline(always)]
fn direct_operand(address: u32, write: bool) -> bool {
    (address & HIGH_MASK == HIGH_WRAM)
        | (address & LOW_MASK == LOW_WRAM)
        | (!write && address & BIOS_MASK == 0)
}

/// A lean fetch from the ROM reads what the general decoder reads there:
/// through both partitions and the mirror above the ROM, at its ends, at
/// odd addresses and without a ROM.
#[test]
fn lean_fetches_from_the_rom_as_the_general_decoder() {
    let mut bus = Bus::default();
    for rom in [false, true] {
        if rom {
            let image: Vec<u8> = (0..BIOS_SIZE).map(|i| (i * 7 + i / 251) as u8).collect();
            bus.load_bios(&image).unwrap();
        }
        let mut fetched = 0;
        for partition in [0, 0x2000_0000] {
            // The last is a word that would run into the SMPC's decode.
            for at in [
                0, 2, 0x1234, 0x7_FFFC, 0x7_FFFE, 0x8_0000, 0xF_FFFE, 1, 0x7_FFFF, 0x8_0001,
                0xF_FFFF,
            ] {
                let pc = partition | at;
                let expected = bus.read::<2>(pc).ok().map(u16::from_be_bytes);
                let view = CpuBus {
                    bus: &mut bus,
                    processor: Processor::Master,
                    cached: false,
                    scheduled: false,
                };
                assert_eq!(view.lean_fetch(pc), expected, "{pc:08x}");
                fetched += u32::from(expected.is_some());
            }
        }
        assert_eq!(fetched, if rom { 14 } else { 0 });
    }
}

#[test]
fn region_operand_guards_match_the_physical_decoder() {
    for page in 0..4096u32 {
        for offset in [0, 0x7ffff, 0x80000, 0xfffff] {
            let address = (page << 20) | offset;
            let physical = Bus::physical(address);
            for write in [true, false] {
                let expected = address < 0x4000_0000
                    && ((!write && physical < BIOS_SIZE as u32)
                        || (LOW_WRAM..LOW_WRAM + WRAM_SIZE as u32).contains(&physical)
                        || (HIGH_WRAM..HIGH_WRAM + WRAM_SIZE as u32).contains(&physical));
                assert_eq!(direct_operand(address, write), expected, "{address:08x}");
            }
        }
    }
}

/// Lean playback: CPU clocks charged when `lean_refill` misses. The full
/// cache model adds five to six to a missing work-RAM read.
const LEAN_REFILL: u32 = 6;

impl Memory for CpuBus<'_> {
    #[inline(always)]
    fn relaxed_peek_fetch(&self, pc: u32) -> Option<(u16, RelaxedFetch)> {
        let i = self.processor as usize;
        if let Some((next, word)) = self.bus.instruction_word[i].get()
            && next == pc
        {
            return Some((word, RelaxedFetch(RelaxedSource::Retained)));
        }
        if self.cached {
            let mut cache = self.bus.cache[i].borrow_mut();
            if let Some((bytes, touch)) = cache.relaxed_peek::<4>(pc & !3) {
                // A hit completes now, as `fetch16` would: if the instruction
                // is declined, the ordinary fetch repeats the same touch and
                // retains the same second word.
                cache.publish_touch(touch);
                let [a, b, c, d] = bytes;
                let retained = &self.bus.instruction_word[i];
                return Some(if pc & 2 == 0 {
                    retained.set(Some((pc + 2, u16::from_be_bytes([c, d]))));
                    (u16::from_be_bytes([a, b]), RelaxedFetch(RelaxedSource::Hit))
                } else {
                    retained.set(None);
                    (u16::from_be_bytes([c, d]), RelaxedFetch(RelaxedSource::Hit))
                });
            }
        }
        if !self.relaxed_memory(pc, false) {
            return None;
        }
        let word = u16::from_be_bytes(self.bus.read::<2>(Bus::physical(pc)).ok()?);
        self.note_external_access();
        Some((word, RelaxedFetch(RelaxedSource::Memory)))
    }
    #[inline(always)]
    fn relaxed_commit_fetch(&self, pc: u32, fetch: RelaxedFetch) -> Result<(), BusError> {
        // As `fetch16`; the caller checked that no break comparison
        // observes instruction fetches.
        let retained = &self.bus.instruction_word[self.processor as usize];
        match fetch.0 {
            RelaxedSource::Retained => retained.set(None),
            RelaxedSource::Hit => (),
            RelaxedSource::Memory => {
                self.fetch16(pc)?;
            }
        }
        Ok(())
    }
    #[inline(always)]
    fn relaxed_issue(&self) {
        self.bus.onchip[self.processor as usize].count_cached_instructions(1);
    }
    #[inline(always)]
    fn relaxed_watched(&self, address: u32, write: bool) -> bool {
        self.bus.fast_watch[self.processor as usize]
            .get()
            .meets(address, write)
    }
    #[inline(always)]
    fn relaxed_hold(&self, address: u32, width: u32, write: bool, value: u32) -> bool {
        #[cfg(any(test, feature = "sound-worker"))]
        {
            self.bus.remote_sound_hold(address, width, write, value)
        }
        #[cfg(not(any(test, feature = "sound-worker")))]
        {
            let _ = (address, width, write, value);
            false
        }
    }
    #[inline(always)]
    fn relaxed_memory(&self, address: u32, write: bool) -> bool {
        direct_operand(address, write)
    }
    #[inline(always)]
    fn relaxed_mac_pair(&self, a: u32, b: u32) -> Option<[i64; 2]> {
        if !self.cached || (a | b) >= 0x2000_0000 {
            return None;
        }
        let mut cache = self.bus.cache[self.processor as usize].borrow_mut();
        let (first, left) = cache.peek_cached_touch::<4>(a)?;
        let (second, right) = cache.peek_cached_touch::<4>(b)?;
        cache.publish_touch(left);
        cache.publish_touch(right);
        Some([
            i64::from(i32::from_be_bytes(first)),
            i64::from(i32::from_be_bytes(second)),
        ])
    }
    #[inline(always)]
    fn relaxed_read(&self, address: u32, width: u32) -> Result<u32, BusError> {
        #[inline(always)]
        fn hit<const N: usize>(bus: &CpuBus, address: u32) -> Result<u32, BusError> {
            if bus.cached {
                let mut cache = bus.bus.cache[bus.processor as usize].borrow_mut();
                if let Some((bytes, touch)) = cache.relaxed_peek::<N>(address) {
                    cache.publish_touch(touch);
                    return Ok(bytes.iter().fold(0, |v, b| v << 8 | u32::from(*b)));
                }
            }
            bus.note_external_access();
            let bytes = bus.read::<N>(address, false)?;
            Ok(bytes.iter().fold(0, |v, b| v << 8 | u32::from(*b)))
        }
        match width {
            1 => hit::<1>(self, address),
            2 => hit::<2>(self, address),
            _ => hit::<4>(self, address),
        }
    }
    #[inline(always)]
    fn relaxed_write(&mut self, address: u32, width: u32, value: u32) -> Result<(), BusError> {
        // Aligned Work RAM stores fitting one external beat have no array
        // alias or endian swap. Preserve the guest address for the BSC,
        // break controller and write-through cache.
        #[inline(always)]
        fn store<const N: usize>(
            view: &mut CpuBus,
            address: u32,
            bytes: [u8; N],
        ) -> Result<(), BusError> {
            let i = view.processor as usize;
            let physical = Bus::physical(address);
            if !view.scheduled
                && view.bus.fast_running
                && view.bus.direct_wram_access_enabled()
                && let Some((high, offset)) = Bus::wram_port::<N>(physical)
                && view.bus.onchip[i].external_bus_width(physical) >= N
            {
                view.bus.write_wram(high, offset, bytes);
                let value = bytes.iter().fold(0u32, |v, b| v << 8 | u32::from(*b));
                view.reserve_external::<true>(address, N, true, true, true, false);
                if view.bus.onchip[1 - i].monitors_external_bus() {
                    view.observe_external_data(address, N, value, true);
                }
                if view.cached {
                    view.bus.cache[i].get_mut().written(address, bytes);
                }
                Ok(())
            } else {
                view.write(address, bytes)
            }
        }
        self.note_write();
        match width {
            1 => store(self, address, [value as u8]),
            2 => store(self, address, (value as u16).to_be_bytes()),
            _ => store(self, address, value.to_be_bytes()),
        }
    }
    #[inline(always)]
    fn lean_fetch(&self, pc: u32) -> Option<u16> {
        if let Some((ram, offset)) = self.lean_ram(pc) {
            return Some(u16::from_be_bytes([ram[offset], ram[offset + 1]]));
        }
        if pc & BIOS_MASK != 0 {
            return None;
        }
        self.lean_fetch_bios(pc)
    }
    #[inline(always)]
    fn lean_read(&self, address: u32, width: u32) -> u32 {
        // Unlike a cache hit, this read sees the other CPU's and DMA's
        // stores: an idle loop that polls memory must not be skipped.
        self.note_external_access();
        if address >> 29 == 0 {
            let debt = &self.bus.lean_debt[self.processor as usize];
            debt.set(debt.get() + self.lean_refill(address >> 4));
        }
        let Some((ram, offset)) = self.lean_ram(address) else {
            return self.lean_read_bios(address, width);
        };
        match width {
            1 => u32::from(ram[offset]),
            2 => u32::from(u16::from_be_bytes([ram[offset], ram[offset + 1]])),
            _ => u32::from_be_bytes([
                ram[offset],
                ram[offset + 1],
                ram[offset + 2],
                ram[offset + 3],
            ]),
        }
    }
    #[inline(always)]
    fn lean_write(&mut self, address: u32, width: u32, value: u32) {
        self.note_write();
        let high = address & HIGH_MASK == HIGH_WRAM;
        if u32::from(self.bus.lean_stores[self.processor as usize][usize::from(high)]) >= width {
            let offset = (address & (WRAM_SIZE as u32 - 1)) as usize;
            let ram = if high {
                &mut self.bus.high
            } else {
                &mut self.bus.low
            };
            match width {
                1 => ram[offset] = value as u8,
                2 => ram[offset..offset + 2].copy_from_slice(&(value as u16).to_be_bytes()),
                _ => ram[offset..offset + 4].copy_from_slice(&value.to_be_bytes()),
            }
            return;
        }
        self.lean_write_bus(address, width, value);
    }
    fn lean_enter(&mut self) {
        // Only an on-chip access, which ends a lean run, changes either.
        let i = self.processor as usize;
        let stores = if self.bus.onchip[1 - i].monitors_external_bus() {
            [0; 2]
        } else {
            [LOW_WRAM, HIGH_WRAM]
                .map(|area| self.bus.onchip[i].external_bus_width(area).min(4) as u8)
        };
        // A recorded iteration's stores take the path that records them.
        self.bus.lean_stores[i] = match self.bus.wait_log.as_mut() {
            Some(log) if i == 0 => {
                log.direct = stores;
                [0; 2]
            }
            _ => stores,
        };
        // A cycle-steal DMAC block takes the bus between the CPU's accesses.
        // The CPU must not outrun it: guest code reads a block it has just
        // started. Only an on-chip access or a device advance changes it.
        let chip = &self.bus.onchip[i];
        self.bus.lean_penalty[i] = chip.dma.cycle_steal_penalty(chip.serial_dma_requests());
        let purges = self.bus.cache[i].borrow().purges();
        if self.bus.lean_purges[i] != purges {
            self.bus.lean_purges[i] = purges;
            self.bus.lean_line[i] = u32::MAX;
            for word in &self.bus.lean_warm[i] {
                word.set(u32::MAX);
            }
        }
        self.sh2_discard_prefetch();
    }
    #[inline(always)]
    fn lean_cold(&mut self, pc: u32) -> u32 {
        let i = self.processor as usize;
        let line = pc >> 4;
        if line == self.bus.lean_line[i] {
            return 0;
        }
        self.bus.lean_line[i] = line;
        self.lean_refill(line)
    }
    #[inline(always)]
    fn lean_penalty(&self) -> u32 {
        let i = self.processor as usize;
        self.bus.lean_penalty[i] + self.bus.lean_debt[i].take()
    }
    fn check_exception_access(&self, address: u32, write: Option<u32>) -> Result<(), BusError> {
        self.bus.check_smpc_width(address, 4, write)
    }
    fn sh2_interrupt_vector(&mut self, level: u8, vector: u8) -> Result<u8, BusError> {
        match self.bus.fast_vector {
            Some(irq) if irq.external => Ok(self.bus.scu.acquire_vector(level)),
            Some(irq) if irq.source == InterruptSource::Break => {
                self.bus.onchip[self.processor as usize].acknowledge_break();
                Ok(vector)
            }
            _ => Ok(vector),
        }
    }
    fn sh2_speculative_fetch(&self, address: u32) -> bool {
        Self::instruction_prefetchable(address)
    }
    fn sh2_discard_prefetch(&self) {
        self.bus.instruction_word[self.processor as usize].set(None);
    }
    fn break_pending(&self) -> bool {
        self.bus.onchip[self.processor as usize].break_pending()
    }
    fn enter_sleep(&mut self) {
        self.bus.onchip[self.processor as usize].enter_sleep();
        if !self.bus.onchip[self.processor as usize].nmi_ready() {
            // Standby initializes DMA controls. Discard unsampled phases as
            // well as the controller request, so a later guest restart cannot
            // replay a pre-standby read or buffered write.
            self.bus.cancel_dmac_transaction(self.processor);
        }
    }
    fn instruction_break(&self, pc: u32, after: bool) -> bool {
        self.bus.onchip[self.processor as usize].instruction_break(pc, after)
    }
    fn acknowledge_break(&self) {
        self.bus.onchip[self.processor as usize].acknowledge_break();
    }
    fn read8(&self, address: u32) -> Result<u8, BusError> {
        if self.bus.wait_log.is_some() {
            self.wait_read(address, 1);
        }
        if address == CCR && self.cached {
            return Ok(self.bus.cache[self.processor as usize].borrow().control());
        }
        if address >= 0xFFFF_FE00 {
            if !self.cached && address >= 0xFFFF_FF40 {
                return Err(BusError::UnsupportedDevice { address, width: 1 });
            }
            if self.scheduled {
                return self
                    .scheduled_external(address, 1, None, true, true, false)
                    .map(|v| v as u8);
            }
            self.note_fast_peripheral_access();
            let value = self.bus.onchip[self.processor as usize].read8(address)?;
            self.observe(address, 1, u32::from(value), false);
            return Ok(value);
        }
        let value = self.read::<1>(address, false)?[0];
        self.observe(address, 1, u32::from(value), false);
        Ok(value)
    }
    fn read16(&self, address: u32) -> Result<u16, BusError> {
        if self.bus.wait_log.is_some() {
            self.wait_read(address, 2);
        }
        if address == CCR && self.cached {
            let control = self.bus.cache[self.processor as usize].borrow().control();
            return Ok(ccr_word(control));
        }
        if address >= 0xFFFF_FE00 {
            if !self.cached && address >= 0xFFFF_FF40 {
                return Err(BusError::UnsupportedDevice { address, width: 2 });
            }
            if self.scheduled {
                return self
                    .scheduled_external(address, 2, None, true, true, false)
                    .map(|v| v as u16);
            }
            self.note_fast_peripheral_access();
            let value = self.bus.onchip[self.processor as usize].read16(address)?;
            self.observe(address, 2, u32::from(value), false);
            return Ok(value);
        }
        let value = u16::from_be_bytes(self.read(address, false)?);
        self.observe(address, 2, u32::from(value), false);
        Ok(value)
    }
    fn fetch16(&self, address: u32) -> Result<u16, BusError> {
        self.fetch_instruction_word(address, |a| self.read(a, true))
    }
    fn tas_read8(&self, address: u32) -> Result<u8, BusError> {
        let value = self.external_read_group::<1>(address, true, true, true)?[0];
        self.observe(address, 1, u32::from(value), false);
        Ok(value)
    }
    fn read32(&self, address: u32) -> Result<u32, BusError> {
        if self.bus.wait_log.is_some() {
            self.wait_read(address, 4);
        }
        if address >= 0xFFFF_FE00 {
            if !self.cached && address >= 0xFFFF_FF40 {
                return Err(BusError::UnsupportedDevice { address, width: 4 });
            }
            if self.scheduled {
                return self.scheduled_external(address, 4, None, true, true, false);
            }
            self.note_fast_peripheral_access();
            let value = self.bus.onchip[self.processor as usize].read32(address)?;
            self.observe(address, 4, value, false);
            return Ok(value);
        }
        let value = u32::from_be_bytes(self.read(address, false)?);
        self.observe(address, 4, value, false);
        Ok(value)
    }
    fn dma_read32(&self, address: u32, first: bool, last: bool) -> Result<u32, BusError> {
        if address >= 0xFFFF_FE00 {
            return self.read32(address);
        }
        let value = u32::from_be_bytes(self.external_read_group(address, first, last, false)?);
        self.observe(address, 4, value, false);
        Ok(value)
    }
    fn write8(&mut self, address: u32, value: u8) -> Result<(), BusError> {
        self.note_write();
        if self.bus.wait_log.is_some() {
            self.wait_write(address, 1);
        }
        if address == CCR && self.cached {
            self.bus.cache[self.processor as usize]
                .get_mut()
                .set_control(value);
            return Ok(());
        }
        if address >= 0xFFFF_FE00 {
            if !self.cached && address >= 0xFFFF_FF40 {
                return Err(BusError::UnsupportedDevice { address, width: 1 });
            }
            if self.scheduled {
                return self
                    .scheduled_external(address, 1, Some(u32::from(value)), true, true, false)
                    .map(|_| ());
            }
            self.note_fast_peripheral_access();
            self.bus.onchip[self.processor as usize].write8(address, value)?;
            self.observe(address, 1, u32::from(value), true);
            return Ok(());
        }
        self.write(address, [value])?;
        self.observe(address, 1, u32::from(value), true);
        Ok(())
    }
    fn write16(&mut self, address: u32, value: u16) -> Result<(), BusError> {
        self.note_write();
        if self.bus.wait_log.is_some() {
            self.wait_write(address, 2);
        }
        if (0xFFFF8000..0xFFFFC000).contains(&address) {
            let i = self.processor as usize;
            let states = self.bus.onchip[i].sdram_mode_states(address)?;
            if self.scheduled {
                self.scheduled_external(address, 2, Some(u32::from(value)), true, true, false)?;
            } else {
                self.bus.onchip[i].write_sdram_mode(address)?;
                self.bus.cpu_bus_clocks[i]
                    .set(self.bus.cpu_bus_clocks[i].get().saturating_add(states));
            }
            self.observe(address, 2, u32::from(value), true);
            return Ok(());
        }
        if address == CCR && self.cached {
            self.bus.cache[self.processor as usize]
                .get_mut()
                .set_control(value as u8);
            return Ok(());
        }
        if address >= 0xFFFF_FE00 {
            if !self.cached && address >= 0xFFFF_FF40 {
                return Err(BusError::UnsupportedDevice { address, width: 2 });
            }
            if self.scheduled {
                return self
                    .scheduled_external(address, 2, Some(u32::from(value)), true, true, false)
                    .map(|_| ());
            }
            self.note_fast_peripheral_access();
            self.bus.onchip[self.processor as usize].write16(address, value)?;
            self.observe(address, 2, u32::from(value), true);
            return Ok(());
        }
        self.write(address, value.to_be_bytes())?;
        self.observe(address, 2, u32::from(value), true);
        Ok(())
    }
    fn write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        self.note_write();
        if self.bus.wait_log.is_some() {
            self.wait_write(address, 4);
        }
        if address >= 0xFFFF_FE00 {
            if !self.cached && address >= 0xFFFF_FF40 {
                return Err(BusError::UnsupportedDevice { address, width: 4 });
            }
            if self.scheduled {
                return self
                    .scheduled_external(address, 4, Some(value), true, true, false)
                    .map(|_| ());
            }
            self.note_fast_peripheral_access();
            self.bus.onchip[self.processor as usize].write32(address, value)?;
            self.observe(address, 4, value, true);
            return Ok(());
        }
        self.write(address, value.to_be_bytes())?;
        self.observe(address, 4, value, true);
        Ok(())
    }
}

#[cfg(test)]
mod scu_timing_tests {
    use super::*;
    #[test]
    fn cs2_endian_follows_manual_data_pins_and_byte_strobes_at_both_bus_widths() {
        // H figs.7.5/7.6. Expected physical bytes and operands are literals;
        // a roundtrip alone would miss a symmetric wrong-lane implementation.
        for select in [2, 3] {
            let mut b = Bus::default();
            b.write32(SOUND_RAM, 0x11223344).unwrap();
            b.for_cpu(Processor::Master)
                .write32(0xFFFF_FFE4, 0xA55A_00CC | select << 4)
                .unwrap();
            b.for_cpu(Processor::Master)
                .write32(0xFFFF_FFE0, 0xA55A_13F0)
                .unwrap();
            let address = SOUND_RAM | 0x20000000;
            assert_eq!(b.for_cpu(Processor::Master).read32(address), Ok(0x44332211));
            assert_eq!(b.for_cpu(Processor::Master).read16(address), Ok(0x2211));
            assert_eq!(b.for_cpu(Processor::Master).read16(address + 2), Ok(0x4433));
            for (i, byte) in [0x11, 0x22, 0x33, 0x44].into_iter().enumerate() {
                assert_eq!(
                    b.for_cpu(Processor::Master).read8(address + i as u32),
                    Ok(byte)
                );
            }
            b.for_cpu(Processor::Master)
                .write32(address, 0xA1B2C3D4)
                .unwrap();
            assert_eq!(b.read32(SOUND_RAM), Ok(0xD4C3B2A1));
            b.for_cpu(Processor::Master)
                .write16(address, 0x1234)
                .unwrap();
            assert_eq!(b.read32(SOUND_RAM), Ok(0x3412B2A1));
            b.for_cpu(Processor::Master).write8(address, 0x56).unwrap();
            assert_eq!(b.read32(SOUND_RAM), Ok(0x5612B2A1));
            // Per-CPU selection does not reconfigure the other CPU or SCSP RAM.
            assert_eq!(b.for_cpu(Processor::Slave).read32(address), Ok(0x5612B2A1));
            b.write32(HIGH_WRAM, 0x11223344).unwrap();
            assert_eq!(
                b.for_cpu(Processor::Master).read32(HIGH_WRAM | 0x20000000),
                Ok(0x11223344)
            );
        }
    }
    #[test]
    fn narrow_bsc_buses_split_data_refills_and_writes_into_actual_ordered_external_beats() {
        for (select, width, waits, refill_waits) in [(1, 1, 24, 96), (2, 2, 12, 48), (3, 4, 6, 24)]
        {
            let mut b = Bus::default();
            b.write32(HIGH_WRAM, 0x12345678).unwrap();
            b.for_cpu(Processor::Master)
                .write32(0xFFFF_FFE4, 0xA55A_003C | select << 6)
                .unwrap();
            assert_eq!(
                b.for_cpu(Processor::Master).read32(HIGH_WRAM | 0x20000000),
                Ok(0x12345678)
            );
            assert_eq!(b.take_wait_clocks(), waits);
            b.for_cpu(Processor::Master)
                .write32(HIGH_WRAM, 0xABCDEF12)
                .unwrap();
            assert_eq!(b.read32(HIGH_WRAM), Ok(0xABCDEF12));
            assert_eq!(b.take_wait_clocks(), waits + 2); // Read->write turnaround.
            b.for_cpu(Processor::Master).write8(CCR, 0x11).unwrap();
            b.for_cpu(Processor::Master).read32(HIGH_WRAM).unwrap();
            assert_eq!(b.take_wait_clocks(), refill_waits);
            b.for_cpu(Processor::Master).read32(HIGH_WRAM).unwrap();
            assert_eq!(b.take_wait_clocks(), 0);
            b.for_cpu(Processor::Master)
                .read16(HIGH_WRAM | 0x20000000)
                .unwrap();
            assert_eq!(b.take_wait_clocks(), if width == 1 { 12 } else { 6 });
            b.for_cpu(Processor::Master)
                .read8(HIGH_WRAM | 0x20000000)
                .unwrap();
            assert_eq!(b.take_wait_clocks(), 6);
            // A sequential external break at byte/word 0 then the next beat
            // proves splitting reaches the other CPU's physical bus monitor.
            if width < 4 {
                let chip = &mut b.onchip[1];
                chip.write32(0xFFFF_FF40, HIGH_WRAM).unwrap();
                chip.write32(0xFFFF_FF60, HIGH_WRAM + width).unwrap();
                chip.write16(0xFFFF_FF48, 0xA4).unwrap();
                chip.write16(0xFFFF_FF68, 0xA4).unwrap();
                chip.write16(0xFFFF_FF78, 0x3010).unwrap();
                chip.read16(0xFFFF_FF78).unwrap();
                b.for_cpu(Processor::Master)
                    .read32(HIGH_WRAM | 0x20000000)
                    .unwrap();
                assert_eq!(b.onchip[1].interrupt(), Some((15, 12)));
            }
        }
    }
    #[test]
    fn ccr_word_access_and_cache_array_partition_mirrors() {
        // Mednafen sh7095.inc: a CCR word write takes the low byte and a word
        // read repeats it; partition 4 decodes as the data array (6) and
        // partition 5 as associative purge (2).
        let mut b = Bus::default();
        for processor in [Processor::Master, Processor::Slave] {
            let mut cpu = b.for_cpu(processor);
            cpu.write16(CCR, 0x0011).unwrap();
            assert_eq!(cpu.read8(CCR), Ok(0x01));
            assert_eq!(cpu.read16(CCR), Ok(0x0101));
            cpu.write16(CCR, 0x0008).unwrap();
            assert_eq!(cpu.read8(CCR), Ok(0x08));
            cpu.write32(0xC000_0010, 0x1234_5678).unwrap();
            assert_eq!(cpu.read32(0x8000_0010), Ok(0x1234_5678));
            assert_eq!(cpu.read16(0x8600_0012), Ok(0x5678));
            cpu.write16(0x8000_0014, 0xABCD).unwrap();
            assert_eq!(cpu.read16(0xC000_0014), Ok(0xABCD));
            // Way 0 of set 0 gets a valid HIGH_WRAM tag via the address array.
            cpu.write32(0x6000_0000 | HIGH_WRAM | 4, 0).unwrap();
            assert_eq!(cpu.read32(0x6000_0000).map(|tag| tag & 4), Ok(4));
            cpu.write32(0xA000_0000 | HIGH_WRAM, 0).unwrap();
            assert_eq!(cpu.read32(0x6000_0000).map(|tag| tag & 4), Ok(0));
        }
    }
    #[test]
    fn bsc_waits_apply_to_external_beats_and_tas_but_never_cache_hits_or_arrays() {
        let mut b = Bus::default();
        b.write32(HIGH_WRAM, 0x12345678).unwrap();
        b.for_cpu(Processor::Master).write8(CCR, 0x11).unwrap();
        assert_eq!(
            b.for_cpu(Processor::Master).read32(HIGH_WRAM),
            Ok(0x12345678)
        );
        assert_eq!(b.take_wait_clocks(), 24); // Four refill beats, six Tw each.
        b.for_cpu(Processor::Master).read32(HIGH_WRAM).unwrap();
        b.for_cpu(Processor::Master).read32(0xC000_0000).unwrap();
        assert_eq!(b.take_wait_clocks(), 0);
        b.for_cpu(Processor::Master).tas_read8(HIGH_WRAM).unwrap();
        assert_eq!(b.take_wait_clocks(), 6);
        b.for_cpu(Processor::Master)
            .read32(HIGH_WRAM | 0x20000000)
            .unwrap();
        assert_eq!(b.take_wait_clocks(), 6);
        b.for_cpu(Processor::Master).write32(HIGH_WRAM, 0).unwrap();
        assert_eq!(b.take_wait_clocks(), 8); // External write + read->write turnaround.
        b.for_cpu(Processor::Master)
            .write32(0xFFFF_FFE8, 0xA55A_AA40)
            .unwrap();
        b.for_cpu(Processor::Master)
            .read32(HIGH_WRAM | 0x20000000)
            .unwrap();
        assert_eq!(b.take_wait_clocks(), 1);
        b.for_cpu(Processor::Slave)
            .read32(HIGH_WRAM | 0x20000000)
            .unwrap();
        assert_eq!(b.take_wait_clocks(), 6); // Independent slave configuration.
        b.reset_volatile();
        b.for_cpu(Processor::Master).read32(HIGH_WRAM).unwrap();
        assert_eq!(b.take_wait_clocks(), 6);
    }
    #[test]
    fn bsc_turnaround_tracks_physical_cpu_beats_cache_hits_and_empty_bus_clocks() {
        let mut b = Bus::default();
        b.for_cpu(Processor::Master)
            .write32(0xFFFF_FFE8, 0xA55A_2100)
            .unwrap();
        b.for_cpu(Processor::Slave)
            .write32(0xFFFF_FFE8, 0xA55A_0000)
            .unwrap();
        // Master CS2 read -> CS3 read uses IW2=2, not destination IW3=0.
        b.for_cpu(Processor::Master)
            .read16(SOUND_RAM | 0x20000000)
            .unwrap();
        b.for_cpu(Processor::Master)
            .read32(HIGH_WRAM | 0x20000000)
            .unwrap();
        assert_eq!(b.take_wait_clocks(), 2);
        // An immediate read->write still takes one idle even with IW3=0.
        b.for_cpu(Processor::Master)
            .write32(HIGH_WRAM | 0x20000000, 0x12345678)
            .unwrap();
        assert_eq!(b.take_wait_clocks(), 1);
        b.for_cpu(Processor::Master)
            .read16(SOUND_RAM | 0x20000000)
            .unwrap();
        // The other CPU's first read has no preceding transaction, and the
        // ownership change ends the master's prior read (H §7.9 arbitration).
        b.for_cpu(Processor::Slave)
            .read16(SOUND_RAM | 0x20000000)
            .unwrap();
        assert_eq!(b.take_wait_clocks(), 0);
        b.for_cpu(Processor::Master)
            .write32(HIGH_WRAM, 0x12345678)
            .unwrap();
        assert_eq!(b.take_wait_clocks(), 0);
        b.advance_clocks(100).unwrap();
        b.for_cpu(Processor::Master).write8(CCR, 0x11).unwrap();
        b.for_cpu(Processor::Master).read32(HIGH_WRAM).unwrap(); // Refill.
        assert_eq!(b.take_wait_clocks(), 0);
        b.advance_clocks(100).unwrap();
        b.for_cpu(Processor::Master)
            .read16(SOUND_RAM | 0x20000000)
            .unwrap();
        b.for_cpu(Processor::Master).read32(HIGH_WRAM).unwrap(); // Cache hit.
        b.for_cpu(Processor::Master).read32(0xC0000000).unwrap(); // Cache array.
        // Neither hit changes the preceding CS2 read. Its IW2 still applies
        // to the actual write-through transaction, even on a cache hit.
        b.for_cpu(Processor::Master)
            .write32(HIGH_WRAM, 0xABCDEF12)
            .unwrap();
        assert_eq!(b.take_wait_clocks(), 2);
        assert_eq!(b.read32(HIGH_WRAM), Ok(0xABCDEF12));
        b.advance_clocks(100).unwrap();
        b.for_cpu(Processor::Master)
            .read16(SOUND_RAM | 0x20000000)
            .unwrap();
        b.advance_clocks(3).unwrap(); // T1/T2 plus one empty clock.
        b.for_cpu(Processor::Master)
            .read32(HIGH_WRAM | 0x20000000)
            .unwrap();
        assert_eq!(b.take_wait_clocks(), 1);
    }
    #[test]
    fn smpc_input_edges_latch_raster_counters_and_raise_pad_irqs_with_independent_enables() {
        // ST-169 §1.2/table1.5; ST-058 §2.5/tables2.3–2.4; SCU table2.1.
        let mut b = Bus::default();
        b.advance_clocks(1708 + 40).unwrap();
        assert_eq!(b.read16(VDP2 + 2), Ok(0)); // software latch
        assert_eq!(b.read32(VDP2 + 8), Ok(0x00140001));
        b.advance_clocks(80).unwrap();
        assert_eq!(b.read32(VDP2 + 8), Ok(0x00140001)); // held until another latch
        b.read16(VDP2 + 2).unwrap();
        assert_eq!(b.read32(VDP2 + 8), Ok(0x003C0001));
        b.write16(VDP2 + 2, 0x200).unwrap();
        b.write8(SMPC + 0x7D, 3).unwrap();
        b.write8(SMPC + 0x7F, 3).unwrap();
        b.advance_clocks(40).unwrap();
        b.set_peripheral_th(0, false);
        assert_eq!(b.read32(VDP2 + 8), Ok(0x00500001));
        assert_eq!(b.read16(VDP2 + 4), Ok(0x20A));
        assert_eq!(b.read16(VDP2 + 4), Ok(10)); // read clears EXLTFG only
        assert_eq!(b.read32(SCU + 0xA4).unwrap() & 0x100, 0x100);
        b.write32(SCU + 0xA0, 0xBEFF).unwrap(); // expose PAD to vector endpoint
        assert_eq!(b.scu.acquire_vector(8), 0x48);
        b.write32(SCU + 0xA0, 0xBFFF).unwrap();
        b.advance_clocks(40).unwrap();
        b.set_peripheral_th(0, false); // no second edge
        assert_eq!(b.read32(SCU + 0xA4).unwrap() & 0x100, 0);
        assert_eq!(b.read32(VDP2 + 8), Ok(0x00500001));
        b.write8(SMPC + 0x7B, 0x40).unwrap();
        b.set_peripheral_th(1, false); // output TH is not a latch input
        assert_eq!(b.read32(SCU + 0xA4).unwrap() & 0x100, 0);
        b.set_peripheral_th(1, true);
        b.write8(SMPC + 0x7B, 0).unwrap();
        b.write16(VDP2 + 2, 0).unwrap();
        b.set_peripheral_th(1, false); // PAD IRQ does not require VDP2 EXLTEN
        assert_eq!(b.read32(SCU + 0xA4).unwrap() & 0x100, 0x100);
        assert_eq!(b.read16(VDP2 + 4), Ok(10));
        // The physical TH input is visible on PDR even with all bits input.
        assert_eq!(b.read8(SMPC + 0x77).unwrap() & 0x40, 0);
        b.reset_volatile();
        assert_eq!(b.read32(VDP2 + 8), Ok(0));
        assert_eq!(b.read16(VDP2 + 4), Ok(10));
    }
    #[test]
    fn cache_refill_wrap_order_is_observable_by_the_other_cpus_sequential_ubc() {
        // H §8.4.1 fig.8.4 + §6.3: a read of offset8 refills C,0,4,8.
        // An external A=C then B=0 sequential break must fire. Ascending
        // line reads would observe B before A and fail to request the break.
        let mut bus = Bus::default();
        for i in 0..4 {
            bus.write32(HIGH_WRAM + i * 4, i + 10).unwrap();
        }
        let observer = &mut bus.onchip[1];
        observer.write32(0xFFFF_FF40, HIGH_WRAM + 12).unwrap();
        observer.write32(0xFFFF_FF60, HIGH_WRAM).unwrap();
        observer.write16(0xFFFF_FF48, 0xA4).unwrap();
        observer.write16(0xFFFF_FF68, 0xA4).unwrap();
        observer.write16(0xFFFF_FF78, 0x3010).unwrap();
        observer.read16(0xFFFF_FF78).unwrap(); // UBC configuration barrier
        bus.for_cpu(Processor::Master).write8(CCR, 0x11).unwrap();
        assert_eq!(bus.for_cpu(Processor::Master).read32(HIGH_WRAM + 8), Ok(12));
        assert_eq!(bus.onchip[1].interrupt(), Some((15, 12)));
        assert_eq!(bus.onchip[1].read16(0xFFFF_FF78), Ok(0x7050));
        bus.onchip[1].acknowledge_break();
        bus.onchip[1].write16(0xFFFF_FF78, 0x3010).unwrap();
        bus.onchip[1].read16(0xFFFF_FF78).unwrap();
        bus.for_cpu(Processor::Master)
            .read32(HIGH_WRAM + 8)
            .unwrap();
        assert_eq!(bus.onchip[1].interrupt(), None); // hit: no external beats
    }
    #[test]
    fn user_breaks_distinguish_cached_cpu_accesses_from_external_bus_transactions() {
        let mut bus = Bus::default();
        // H §6.3.4: external masters have no operand-size qualification.
        for (index, chip) in bus.onchip.iter_mut().enumerate() {
            chip.write32(0xFFFF_FF40, HIGH_WRAM).unwrap();
            chip.write16(0xFFFF_FF48, if index == 0 { 0x67 } else { 0xA5 })
                .unwrap();
            chip.write16(0xFFFF_FF78, 0x3000).unwrap();
            chip.read16(0xFFFF_FF78).unwrap();
        }
        bus.write32(HIGH_WRAM, 0x12345678).unwrap();
        bus.for_cpu(Processor::Master).write8(CCR, 1).unwrap();
        assert_eq!(
            bus.for_cpu(Processor::Master).read32(HIGH_WRAM).unwrap(),
            0x12345678
        );
        assert_eq!(bus.onchip[0].interrupt(), Some((15, 12))); // CPU long read
        assert_eq!(bus.onchip[1].interrupt(), Some((15, 12))); // actual cache fill
        for chip in &bus.onchip {
            chip.acknowledge_break();
        }
        bus.for_cpu(Processor::Master).read32(HIGH_WRAM).unwrap();
        assert_eq!(bus.onchip[0].interrupt(), Some((15, 12)));
        assert_eq!(bus.onchip[1].interrupt(), None); // cached data has no external cycle
        bus.for_cpu(Processor::Master)
            .read32(HIGH_WRAM | 0x20000000)
            .unwrap();
        assert_eq!(bus.onchip[1].interrupt(), Some((15, 12)));
        bus.scu.write32(SCU + 0xA0, 0xBFFE).unwrap();
        bus.scu.signal(0); // VBlank-in asserts external level 15.
        assert_eq!(bus.interrupt(Processor::Master), Some((15, 12)));
        bus.complete_interrupt_vector(Processor::Master, (15, 12));
        assert_eq!(bus.interrupt(Processor::Master), Some((15, 71)));
    }
    #[test]
    fn external_scu_bus_and_local_dmac_have_separate_user_break_sources() {
        let mut bus = Bus::default();
        for chip in &mut bus.onchip {
            chip.write32(0xFFFF_FF60, HIGH_WRAM + 0x100).unwrap();
            chip.write16(0xFFFF_FF68, 0xA8).unwrap(); // peripheral/data/write
            chip.write16(0xFFFF_FF78, 0x3000).unwrap();
            chip.read16(0xFFFF_FF78).unwrap();
        }
        bus.write32(HIGH_WRAM, 0x12345678).unwrap();
        for (offset, value) in [
            (0, HIGH_WRAM),
            (4, HIGH_WRAM + 0x100),
            (8, 4),
            (12, 0x102),
            (20, 7),
            (16, 0x101),
        ] {
            bus.write32(SCU + offset, value).unwrap();
        }
        for _ in 0..4 {
            bus.advance_scu_dma().unwrap();
        }
        assert_eq!(bus.read32(HIGH_WRAM + 0x100).unwrap(), 0x12345678);
        for chip in &bus.onchip {
            assert_eq!(chip.interrupt(), Some((15, 12)));
            assert_eq!(chip.read16(0xFFFF_FF78).unwrap(), 0x3040);
        }
        // H §6.3.7: DMAC cannot program UBC registers as ordinary memory.
        let dma_view = CpuBus {
            bus: &mut bus,
            processor: Processor::Master,
            cached: false,
            scheduled: false,
        };
        assert!(dma_view.read32(0xFFFF_FF40).is_err());
    }
    #[test]
    fn vdp1_end_interrupt_and_draw_end_dma_trigger_obey_clock_deadlines() {
        for chunk in [1, 3, 8, 17, 32] {
            let mut b = Bus::default();
            b.onchip[0].write16(crate::onchip::ICR, 1).unwrap(); // IVECF acknowledges SCU
            b.write32(HIGH_WRAM, 0x12345678).unwrap();
            b.write16(vdp1::VRAM, 0x8000).unwrap();
            for (off, value) in [
                (0, HIGH_WRAM),
                (4, VRAM),
                (8, 4),
                (12, 0x101),
                (20, 6),
                (16, 0x100),
            ] {
                b.write32(SCU + off, value).unwrap();
            }
            b.write32(SCU + 0xA0, 0x9FFF).unwrap();
            b.write16(vdp1::REGISTERS + 4, 1).unwrap();
            assert!(b.can_wake_master());
            let mut elapsed = 0;
            while elapsed < 31 {
                let n = chunk.min(31 - elapsed);
                b.advance_clocks(n).unwrap();
                elapsed += n;
            }
            assert_eq!(b.interrupt(Processor::Master), None);
            assert_eq!(b.read16(vdp1::REGISTERS + 0x10).unwrap(), 0);
            b.advance_clocks(1).unwrap();
            assert_eq!(b.interrupt(Processor::Master), Some((2, 0x4D)));
            assert_eq!(b.read16(vdp1::REGISTERS + 0x10).unwrap(), 2);
            // Setup2 + RAM read8 + one SCU-driven B-bus clock per halfword.
            b.advance_clocks(10).unwrap();
            assert_eq!(b.read32(VRAM).unwrap(), 0);
            b.advance_clocks(1).unwrap();
            assert_eq!(b.read32(VRAM).unwrap(), 0x12340000);
            b.advance_clocks(1).unwrap();
            assert_eq!(b.read32(VRAM).unwrap(), 0x12345678);
            b.complete_interrupt_vector(Processor::Master, (2, 0x4D));
            assert_eq!(b.interrupt(Processor::Master), None);
            b.reset_volatile();
            assert_eq!(b.read32(vdp1::VRAM).unwrap(), 0);
            assert_eq!(b.read32(vdp1::FRAMEBUFFER).unwrap(), 0);
            assert_eq!(b.read16(vdp1::REGISTERS + 0x10).unwrap(), 0);
            assert!(!b.can_wake_master());
        }
    }
    #[test]
    fn scu_dma_and_dsp_progress_by_hardware_clocks_independent_of_cpu_issue() {
        fn result(chunk: u32) -> (u32, u32, u64) {
            let mut b = Bus::default();
            b.write32(HIGH_WRAM, 0x12345678).unwrap();
            for (off, value) in [
                (0, HIGH_WRAM),
                (4, VRAM),
                (8, 4),
                (12, 0x101),
                (20, 7),
                (16, 0x101),
            ] {
                b.write32(SCU + off, value).unwrap();
            }
            b.write32(SCU + 0x80, 0x8000).unwrap();
            b.write32(SCU + 0x84, 0x8000002A).unwrap(); // MVI #42,MC0
            b.write32(SCU + 0x84, 0xF8000000).unwrap(); // ENDI
            b.write32(SCU + 0x80, 0x8000).unwrap();
            b.write32(SCU + 0x80, 0x10000).unwrap();
            let mut elapsed = 0;
            while elapsed < 100 {
                let n = chunk.min(100 - elapsed);
                b.advance_clocks(n).unwrap();
                elapsed += n;
            }
            b.write32(SCU + 0x88, 0).unwrap();
            assert_eq!(b.read32(SCU + 0x8C).unwrap(), 42);
            (
                b.read32(VRAM).unwrap(),
                b.read32(SCU + 0xA4).unwrap(),
                b.raster.fields,
            )
        }
        let expected = (0x12345678, (1 << 11) | (1 << 5), 0);
        for chunk in [1, 3, 8, 17, 100] {
            assert_eq!(result(chunk), expected);
        }
    }
    #[test]
    fn dsp_b_bus_halfwords_progress_on_separate_deadlines_and_reset_cancels_the_tail() {
        for chunk in [1, 3, 8, 17] {
            let mut b = Bus::default();
            b.write32(SCU + 0x88, 0).unwrap();
            b.write32(SCU + 0x8c, 0x11223344).unwrap();
            for word in [0x9d700400, 0xc0009001, 0xf8000000] {
                b.write32(SCU + 0x84, word).unwrap();
            }
            b.write32(SCU + 0x80, 0x18000).unwrap();
            let mut elapsed = 0;
            // Each VDP1 halfword takes one SCU-driven B-bus clock.
            for (deadline, value, pending) in
                [(4, 0, true), (5, 0x11220000, true), (6, 0x11223344, false)]
            {
                while elapsed < deadline {
                    let clocks = chunk.min(deadline - elapsed);
                    b.advance_clocks(clocks).unwrap();
                    elapsed += clocks;
                }
                assert_eq!(b.read32(vdp1::VRAM + 0x1000).unwrap(), value);
                assert_eq!(b.read32(SCU + 0x80).unwrap() & 0x800000 != 0, pending);
            }
            // Start again, reset after the first half, and prove the old low
            // half is not delivered into freshly reset video memory.
            b.write32(SCU + 0x88, 1).unwrap();
            b.write32(SCU + 0x8c, 0xdeadbeef).unwrap();
            b.write32(SCU + 0x80, 0x18000).unwrap();
            b.advance_clocks(5).unwrap();
            assert_eq!(b.read32(vdp1::VRAM + 0x1000).unwrap(), 0xdead3344);
            b.reset_volatile();
            b.advance_clocks(32).unwrap();
            assert_eq!(b.read32(vdp1::VRAM + 0x1000).unwrap(), 0);
            assert_eq!(b.read32(SCU + 0x80).unwrap() & 0x810000, 0);
        }
    }
    #[test]
    fn sleeping_master_can_wait_for_future_scu_timer_and_blanking_interrupts() {
        let mut b = Bus::default();
        assert!(!b.can_wake_master());
        b.write32(SCU + 0xA0, 0xBFF7).unwrap();
        b.write32(SCU + 0x98, 1).unwrap();
        assert!(b.can_wake_master());
        b.write32(SCU + 0x98, 0).unwrap();
        assert!(!b.can_wake_master());
        b.write32(SCU + 0xA0, 0xBFFE).unwrap();
        assert!(b.can_wake_master());
        b.reset_volatile();
        assert!(!b.can_wake_master());
        assert_eq!(b.raster.fields, 0);
        assert!(!b.vdp2.hblank);
        assert!(!b.vdp2.vblank);
    }
}

#[cfg(test)]
mod system_clock_tests {
    use super::*;

    #[test]
    fn restore_accounts_for_sound_restarts_at_pll_change_and_sysres() {
        let mut m = crate::Machine::new();
        m.reset(crate::Boot::ExternalBios(&vec![0; BIOS_SIZE]))
            .unwrap();
        for reset in [false, true] {
            m.bus.advance_clocks(1234).unwrap();
            m.clocks += 1234;
            if reset {
                m.bus.system_reset();
            } else {
                m.bus.change_system_clock(true);
            }
            m.bus.advance_clocks(321).unwrap();
            m.clocks += 321;
            assert_eq!(m.bus.sound.time, 321);
            crate::state::assert_rejected_machine(&m, |bad| bad.bus.sound_origin -= 1);
            m = m.prepare_state(&m.save_state().unwrap()).unwrap();
        }
    }

    #[test]
    fn changed_pll_clocks_frt_and_raster_but_not_the_sample_rate() {
        for fast in [false, true] {
            for chunk in [3, 8, 607, 268741] {
                let mut bus = Bus::default();
                bus.change_system_clock(fast);
                let mut left = 268741; // 10 ms in the independent reference domain
                while left != 0 {
                    let n = chunk.min(left);
                    bus.advance_clocks(n).unwrap();
                    left -= n;
                }
                let counter = u16::from_be_bytes([
                    bus.read8(0xFFFF_FE12).unwrap(),
                    bus.read8(0xFFFF_FE13).unwrap(),
                ]);
                assert_eq!(counter, if fast { 35795 } else { 33592 });
                assert_eq!(bus.sound.scsp.generated, 441);
                assert_eq!(bus.raster.line, 157);
            }
        }
    }

    #[test]
    fn clock_reset_cancels_scu_work_and_slave_without_discarding_master_or_cd_domains() {
        let mut bus = Bus::default();
        bus.set_slave_enabled(true);
        bus.write8(CCR, 1).unwrap();
        bus.onchip[0].write8(0xFFFF_FE12, 0x34).unwrap();
        bus.onchip[0].write8(0xFFFF_FE13, 0x56).unwrap();
        bus.scu.write32(SCU + 0xA0, 0).unwrap();
        bus.scu.signal(11);
        assert!(bus.interrupt(Processor::Master).is_some());
        bus.write16(crate::cd::REGISTERS + 12, 0x56).unwrap();
        bus.cd
            .mount(crate::media::Media::iso(&vec![0x69; 2048]).unwrap());
        bus.write32(HIGH_WRAM, 0x12345678).unwrap();
        bus.write32(LOW_WRAM, 0x2468ACE0).unwrap();
        bus.write8(BACKUP_RAM + 1, 0xA5).unwrap();
        bus.vdp2.vram[0] = 0x69;
        bus.vdp1.vram[0] = 0x42;
        bus.sound.ram[0] = 0x53;
        bus.advance_clocks(crate::timing::CLOCKS_PER_FIELD as u32)
            .unwrap();
        let fields = bus.raster.fields;
        bus.change_system_clock(true);
        assert_eq!(bus.read8(CCR), Ok(1));
        assert_eq!(bus.read8(0xFFFF_FE12), Ok(0x0F)); // FRC retained and clocked
        assert_eq!(bus.read32(HIGH_WRAM), Ok(0x12345678));
        assert_eq!(bus.read32(LOW_WRAM), Ok(0x2468ACE0));
        assert_eq!(bus.read8(BACKUP_RAM + 1), Ok(0xA5));
        assert_eq!(bus.read16(crate::cd::REGISTERS + 12), Ok(0x56));
        assert_eq!(
            bus.cd.media().unwrap().cooked_sector(150).unwrap(),
            [0x69; 2048]
        );
        assert!(!bus.slave_enabled);
        assert_eq!(bus.cache[1].borrow().control(), 0);
        bus.scu.signal(11);
        assert_eq!(bus.scu.interrupt(), None); // reset masks DMA IRQ
        bus.scu.write32(SCU + 0xA0, 0).unwrap();
        assert_eq!(bus.scu.interrupt(), Some((5, 0x4B)));
        assert_eq!(bus.scu.acquire_vector(5), 0x4B);
        assert_eq!(bus.vdp1.vram[0], 0);
        assert_eq!(bus.vdp2.vram[0], 0);
        assert_eq!(bus.sound.ram[0], 0);
        assert_eq!(bus.raster.fields, fields);
        assert_eq!(bus.raster.line, 0);
        assert_eq!(bus.raster.clocks_to_event(), 1408);
        assert_eq!(bus.interrupt(Processor::Master), None);
        bus.advance_clocks(1321).unwrap();
        assert!(!bus.vdp2.hblank);
        bus.advance_clocks(1).unwrap();
        assert!(bus.vdp2.hblank);
    }
}

#[cfg(test)]
mod pal_fixed_domain_tests {
    use super::*;
    #[test]
    fn pal_reference_ticks_without_main_edges_still_produce_every_audio_sample() {
        for chunk in [1, 3, 73, 1708, 10000] {
            let mut b = Bus::default();
            b.set_pal(true);
            let mut reference = 0u64;
            while reference < 100_000 {
                let n = chunk.min((100_000 - reference) as u32);
                b.advance_clocks(n).unwrap();
                reference += u64::from(n);
                assert_eq!(b.sound.scsp.generated, reference * 44_100 / 26_874_100);
            }
            b.reset_volatile();
            assert!(b.raster.pal);
            assert_eq!(b.read16(VDP2 + 4).unwrap() & 1, 1);
            b.system_reset();
            assert!(b.raster.pal);
            assert_eq!(b.read16(VDP2 + 4).unwrap() & 1, 1);
        }
    }
}

#[cfg(test)]
mod vram_grant_tests;

#[cfg(test)]
mod bsc_memory_tests {
    use super::*;

    #[test]
    fn direct_wram_port_preserves_raw_sdram_timing_mirrors_and_device_errors() {
        let mut normal = Bus::default();
        let mut direct = Bus {
            direct_wram_access: true,
            ..Bus::default()
        };
        for bus in [&mut normal, &mut direct] {
            for (at, configuration) in [
                (0xFFFFFFE8, 0xA55A0000),
                (0xFFFFFFE0, 0xA55A0401),
                (0xFFFFFFEC, 0xA55A0240),
            ] {
                bus.for_cpu(Processor::Master)
                    .write32(at, configuration)
                    .unwrap();
            }
            for (at, expected_clocks) in [(0x26000000, 2), (0x26000004, 1), (0x26200000, 2)] {
                bus.for_cpu(Processor::Master)
                    .write32(at, 0x12345678)
                    .unwrap();
                assert_eq!(bus.cpu_delay(Processor::Master, 1), expected_clocks);
            }
            for (alias, physical) in [(0x203FFFFC, LOW_WRAM), (0x27FFFFFC, HIGH_WRAM)] {
                bus.write32(alias, 0x11223344).unwrap();
                assert_eq!(bus.read16(physical + WRAM_SIZE as u32 - 2), Ok(0x3344));
                assert_eq!(bus.read8(alias + 1), Ok(0x22));
                assert!(matches!(
                    bus.read32(alias + 1),
                    Err(BusError::Unaligned { width: 4, .. })
                ));
            }
        }
        assert_eq!(direct.low, normal.low);
        assert_eq!(direct.high, normal.high);
        let read_count = direct.direct_wram_reads.get();
        let write_count = direct.direct_wram_writes;
        assert!(read_count >= 4 && write_count >= 2);
        assert_eq!(direct.read16(SMPC + 0x81), normal.read16(SMPC + 0x81));
        assert_eq!(
            direct.write32(SMPC + 0x9F, 0x01020304),
            normal.write32(SMPC + 0x9F, 0x01020304)
        );
        assert_eq!(direct.direct_wram_reads.get(), read_count);
        assert_eq!(direct.direct_wram_writes, write_count);
    }

    #[test]
    fn cached_mac_hits_preserve_operand_order_and_decline_before_a_miss() {
        let a = HIGH_WRAM;
        // Same set, different ways. Touching both in the wrong order
        // changes which line is selected on a subsequent miss.
        let b = a + 0x400;
        for processor in [Processor::Master, Processor::Slave] {
            let mut bus = Bus::default();
            bus.set_fast_running(true);
            let mut view = bus.for_cpu(processor);
            view.write32(a, 0xffff_fffd).unwrap();
            view.write32(b, 5).unwrap();
            view.write8(CCR, 0x11).unwrap();
            for address in [a, b, a + 0x800, a + 0xc00] {
                view.read32(address).unwrap();
            }
            let initial = bus.idle_probe(processor);
            for (x, y) in [(a, a + 0x1000), (a + 0x1000, b), (a, b | 0x2000_0000)] {
                assert_eq!(bus.for_cpu(processor).relaxed_mac_pair(x, y), None);
                assert_eq!(bus.idle_probe(processor), initial);
            }
            for (x, y) in [(a, b), (b, a), (a, a)] {
                let view = bus.for_cpu(processor);
                let pair = view.relaxed_mac_pair(x, y).unwrap();
                let paired = bus.idle_probe(processor);
                bus.cache[processor as usize]
                    .get_mut()
                    .commit_replacement_state(initial.1);
                let view = bus.for_cpu(processor);
                let ordinary = [x, y].map(|at| i64::from(view.relaxed_read(at, 4).unwrap() as i32));
                assert_eq!(pair, ordinary);
                assert_eq!(paired, bus.idle_probe(processor));
                bus.cache[processor as usize]
                    .get_mut()
                    .commit_replacement_state(initial.1);
            }
        }
    }

    #[test]
    fn relaxed_work_ram_store_respects_shared_bus_monitor() {
        for shared in [false, true] {
            let mut bus = Bus {
                direct_wram_access: true,
                ..Bus::default()
            };
            bus.set_fast_running(true);
            let observer = &mut bus.onchip[1];
            observer.write32(0xffff_ff60, HIGH_WRAM + 4).unwrap();
            observer.write16(0xffff_ff68, 0xa8).unwrap();
            observer.write16(0xffff_ff78, 0x3000).unwrap();
            observer.read16(0xffff_ff78).unwrap();
            // The master's partial-share setting keeps CS3 private.
            let mut view = bus.for_cpu(Processor::Master);
            view.write32(0xffff_ffe0, if shared { 0xa55a_0000 } else { 0xa55a_0400 })
                .unwrap();
            view.relaxed_write(0x2620_0004, 4, 0xfeed_face).unwrap();
            assert_eq!(bus.read32(HIGH_WRAM + 4), Ok(0xfeed_face));
            assert_eq!(bus.onchip[1].interrupt(), shared.then_some((15, 12)));
        }
    }
    #[test]
    fn relaxed_work_ram_stores_keep_cache_updates_and_external_timing() {
        for p in [Processor::Master, Processor::Slave] {
            for mcr in [0, 0x240] {
                let mut reference = Bus::default();
                let mut candidate = Bus {
                    direct_wram_access: true,
                    ..Bus::default()
                };
                for bus in [&mut reference, &mut candidate] {
                    bus.set_fast_running(true);
                    let mut cpu = bus.for_cpu(p);
                    cpu.write32(0xFFFFFFE8, 0xA55A5540).unwrap();
                    cpu.write32(0xFFFFFFE0, 0xA55A0401).unwrap();
                    cpu.write32(0xFFFFFFEC, 0xA55A0000 | mcr).unwrap();
                    cpu.write8(CCR, 0x11).unwrap();
                }
                for at in [
                    HIGH_WRAM, 0x06200000, 0x26000400, 0x27fffff0, LOW_WRAM, 0x203ffff0,
                ] {
                    for b in [&mut reference, &mut candidate] {
                        b.for_cpu(p).read32(at).unwrap();
                        b.cpu_delay(p, 1);
                    }
                    for (width, offset) in [(4, 0), (1, 3), (2, 0), (2, 6), (1, 8), (4, 12)] {
                        let value = 0xdeadbeef ^ at;
                        let address = at + offset;
                        for b in [&mut reference, &mut candidate] {
                            b.for_cpu(p).relaxed_write(address, width, value).unwrap();
                        }
                        assert_eq!(candidate.fast_writes, reference.fast_writes);
                        assert_eq!(candidate.fast_posted_until, reference.fast_posted_until);
                        assert_eq!(candidate.external_owner, reference.external_owner);
                        assert_eq!(candidate.cpu_bus_clocks, reference.cpu_bus_clocks);
                        assert_eq!(candidate.cpu_delay(p, 1), reference.cpu_delay(p, 1));
                        let aligned = address & !3;
                        assert_eq!(candidate.read32(aligned), reference.read32(aligned));
                        assert_eq!(
                            candidate.for_cpu(p).read32(aligned),
                            reference.for_cpu(p).read32(aligned)
                        );
                        assert_eq!(candidate.cpu_delay(p, 1), reference.cpu_delay(p, 1));
                        assert_eq!(
                            candidate.cache[p as usize].borrow().replacement_state(),
                            reference.cache[p as usize].borrow().replacement_state()
                        );
                    }
                }
                assert_eq!(candidate.direct_wram_writes, if mcr == 0 { 48 } else { 40 });
            }
        }
    }

    #[test]
    fn relaxed_high_ram_misses_preserve_wrap_mirrors_and_posted_stores() {
        for p in [Processor::Master, Processor::Slave] {
            for offset in [0, 4, 8, 12] {
                let mut reference = Bus::default();
                let mut candidate = Bus {
                    direct_wram_access: true,
                    ..Bus::default()
                };
                for b in [&mut reference, &mut candidate] {
                    b.set_fast_running(true);
                    let mut view = b.for_cpu(p);
                    view.write32(0xFFFFFFE8, 0xA55A5540).unwrap();
                    view.write32(0xFFFFFFE0, 0xA55A0401).unwrap();
                    view.write32(0xFFFFFFEC, 0xA55AC240).unwrap();
                    view.write8(CCR, 0x11).unwrap();
                    for k in 0..4 {
                        view.write32(0x26000000 + k * 4, 0x12340000 + k).unwrap();
                    }
                    b.direct_wram_reads.set(0);
                }
                for delta in [offset, 12, 4, 0, 8] {
                    let at = 0x06200000 + delta;
                    for b in [&mut reference, &mut candidate] {
                        assert_eq!(b.for_cpu(p).read32(at), Ok(0x12340000 + delta / 4));
                    }
                    assert_eq!(candidate.fast_posted_until, reference.fast_posted_until);
                    assert_eq!(candidate.external_owner, reference.external_owner);
                    assert_eq!(candidate.cpu_bus_clocks, reference.cpu_bus_clocks);
                    assert_eq!(candidate.cpu_delay(p, 1), reference.cpu_delay(p, 1));
                }
                assert_eq!(candidate.direct_wram_reads.get(), 1);
            }
        }
    }

    #[test]
    fn cache_line_is_one_sdram_burst_and_hits_issue_no_external_cycles_on_either_cpu() {
        // H §§7.5.3/7.5.4, fig8.4: four longword refill callbacks
        // constitute one burst, not four single uncached reads.
        for processor in [Processor::Master, Processor::Slave] {
            for (mcr, expected) in [(0x40, 7), (0, 11)] {
                let mut b = Bus::default();
                let mut view = b.for_cpu(processor);
                view.write32(0xFFFFFFE8, 0xA55A0000).unwrap();
                view.write32(0xFFFFFFE0, 0xA55A0401).unwrap();
                view.write32(0xFFFFFFEC, 0xA55A0000 | mcr).unwrap();
                b.write32(HIGH_WRAM, 0x12345678).unwrap();
                assert_eq!(
                    b.for_cpu(processor).read32(HIGH_WRAM + 0x20000000),
                    Ok(0x12345678)
                );
                assert_eq!(b.cpu_delay(processor, 1), expected);
                b.for_cpu(processor).write8(CCR, 0x11).unwrap();
                assert_eq!(b.for_cpu(processor).read32(HIGH_WRAM), Ok(0x12345678));
                assert_eq!(b.cpu_delay(processor, 1), expected);
                assert_eq!(b.for_cpu(processor).read32(HIGH_WRAM), Ok(0x12345678));
                assert_eq!(b.cpu_delay(processor, 1), 1);
            }
        }
    }
    #[test]
    fn sdram_bank_comparators_see_actual_pins_before_work_ram_mirror_decode() {
        let mut b = Bus::default();
        let p = Processor::Master;
        let mut view = b.for_cpu(p);
        view.write32(0xFFFFFFE8, 0xA55A0000).unwrap();
        view.write32(0xFFFFFFE0, 0xA55A0401).unwrap();
        view.write32(0xFFFFFFEC, 0xA55A0240).unwrap();
        for (at, value, clocks) in [
            (0x26000000, 0x11111111, 2),
            (0x26000004, 0x22222222, 1),
            (0x26200000, 0x33333333, 2),
            (0x26000008, 0x44444444, 1),
            (0x26000400, 0x55555555, 3),
        ] {
            b.for_cpu(p).write32(at, value).unwrap();
            assert_eq!(b.cpu_delay(p, 1), clocks, "{at:X}");
        }
        assert_eq!(b.read32(HIGH_WRAM), Ok(0x33333333)); // same actual RAM chip
        b.onchip[0].reset_from_watchdog(crate::onchip::ResetRequest::Manual);
        assert_eq!(b.for_cpu(p).read32(0xFFFFFFEC), Ok(0x240));
        b.for_cpu(p).write32(0x26000404, 0x66666666).unwrap();
        assert_eq!(b.cpu_delay(p, 1), 1); // H §7.11.1: retained mode and open row
    }
    #[test]
    fn indirect_dma_table_reads_have_separate_deadlines_and_reset_cancels_a_partial_descriptor() {
        // ST-210 #25 and ST-097 §3.2: descriptor count/write/read each
        // owns a grant. No source/destination transaction precedes them.
        for chunk in [1, 3, 8, 17] {
            let mut b = Bus::default();
            for (i, v) in [4, HIGH_WRAM + 0x200, 0x80000000 | (HIGH_WRAM + 0x100)]
                .into_iter()
                .enumerate()
            {
                b.write32(HIGH_WRAM + i as u32 * 4, v).unwrap();
            }
            b.write32(HIGH_WRAM + 0x100, 0x12345678).unwrap();
            for (off, value) in [(4, HIGH_WRAM), (12, 0x102), (20, 0x01000107), (16, 0x101)] {
                b.write32(SCU + off, value).unwrap();
            }
            let mut elapsed = 0;
            // One SCU setup clock (two main), five eight-main-clock data
            // phases, plus IW3's two read-to-write turnaround clocks.
            for deadline in [2, 10, 18, 26, 34, 43, 44] {
                while elapsed < deadline {
                    let n = chunk.min(deadline - elapsed);
                    b.advance_clocks(n).unwrap();
                    elapsed += n;
                }
                assert_eq!(
                    b.read32(HIGH_WRAM + 0x200).unwrap(),
                    if deadline == 44 { 0x12345678 } else { 0 }
                );
                assert_eq!(
                    b.scu.read32(SCU + 0xA4).unwrap() & 0x800,
                    if deadline == 44 { 0x800 } else { 0 }
                );
            }
            b.write32(SCU + 4, HIGH_WRAM).unwrap();
            b.write32(SCU + 16, 0x101).unwrap();
            b.advance_clocks(16).unwrap(); // one descriptor word latched
            b.reset_volatile();
            b.advance_clocks(100).unwrap();
            assert_eq!(b.read32(HIGH_WRAM + 0x200), Ok(0));
            assert_eq!(b.scu.read32(SCU + 0xA4).unwrap(), 0);
        }
    }
}

#[cfg(test)]
mod raster_write_tests {
    use super::*;
    fn finish(bus: &mut Bus) -> Vec<u8> {
        while !bus.vdp2.vblank {
            bus.advance_clocks(bus.raster.clocks_to_event()).unwrap();
        }
        bus.vdp2.scanout(&bus.vdp1).unwrap()
    }
    #[test]
    fn line_start_back_color_fetch_is_held_until_the_next_line_at_every_density() {
        // ST-058 §§2.1/2.4/7.2. No instruction timing assumptions: the bus
        // writes take place at literal main-clock boundaries.
        for (mode, width, period) in [
            (0x8000, 320, 1280),
            (0x8002, 640, 1280),
            (0x8004, 320, 640),
            (0x8006, 640, 640),
        ] {
            for split in [1, 17, 63, 127] {
                let mut b = Bus::default();
                b.write16(VDP2, mode).unwrap();
                b.write32(VDP2 + 0xAC, 0x00030000).unwrap();
                b.write16(VRAM + 0x60000, 0x801F).unwrap();
                b.advance_clocks(split * period / width).unwrap();
                b.write16(VRAM + 0x60000, 0x83E0).unwrap();
                let frame = finish(&mut b);
                for x in 0..width {
                    assert_eq!(
                        &frame[x as usize * 4..][..4],
                        [255, 0, 0, 255],
                        "mode={mode:X}, split={split}, x={x}"
                    );
                }
                assert_eq!(&frame[width as usize * 4..][..4], [0, 255, 0, 255]);
            }
        }
    }
    #[test]
    fn palette_vram_and_color_offset_changes_cannot_repaint_the_scanned_prefix() {
        // ST-058 §§3.4/4.2/13.1: independent live palette/RAM/offset changes.
        let mut b = Bus::default();
        for (offset, value) in [
            (0, 0x8000),
            (0x10, 0x44FF),
            (0x12, 0xEEEE),
            (0x20, 0x101),
            (0x28, 0x12),
            (0x78, 1),
            (0x7C, 1),
            (0xF8, 1),
        ] {
            b.write16(VDP2 + offset, value).unwrap();
        }
        for x in 0..320 {
            b.write8(VRAM + x, 1).unwrap();
        }
        b.write16(crate::vdp2::CRAM + 2, 0x801F).unwrap();
        b.advance_clocks(256).unwrap(); // first 64 dots
        b.write16(crate::vdp2::CRAM + 2, 0x83E0).unwrap();
        b.advance_clocks(256).unwrap();
        b.write16(VDP2 + 0x110, 1).unwrap();
        b.write16(VDP2 + 0x118, 31).unwrap(); // +blue on NBG0
        b.advance_clocks(256).unwrap();
        for x in 192..320 {
            b.write8(VRAM + x, 0).unwrap();
        }
        let frame = finish(&mut b);
        for x in 0..320 {
            let expected = match x {
                0..64 => [255, 0, 0, 255],
                64..128 => [0, 255, 0, 255],
                // §3.3 table3.3: on the initial unprimed reset line,
                // the 32-bit 8bpp T0 access at phase768 has retained
                // x192..195. The T1 access at772 has not happened.
                128..196 => [0, 255, 31, 255],
                _ => [0, 0, 31, 255],
            };
            assert_eq!(&frame[x * 4..][..4], expected, "x={x}");
        }
    }
}

#[cfg(test)]
mod abus_dma_tests {
    use super::*;
    #[test]
    fn a_bus_waits_delay_scu_data_publication_and_reset_cancels_the_next_beat() {
        // ST-097 §3.2 and H §7.4: setup2, two separate CS0/CS1 halfword
        // reads of8+NW3, then RAM write8+IW2. Later units repeat22+10.
        // Publication is at the END (34/66), never before the second read.
        use crate::cartridge::Cartridge;
        for (kind, source, first_word, second_word) in [
            (Cartridge::None, 0x0200_0000, u32::MAX, u32::MAX),
            (Cartridge::Ram1MiB, 0x0240_0000, 0x1234_5678, 0xABCD_EF91),
            (Cartridge::Backup, 0x0400_0000, 0xFF34_FF78, 0xFFCD_FF91),
        ] {
            for chunk in [1, 3, 8, 17, 64] {
                let mut b = Bus::default();
                b.cartridge.insert(kind);
                b.write32(source, 0x12345678).unwrap();
                b.write32(source + 4, 0xABCDEF91).unwrap();
                b.write32(SCU + 0xB0, 0x0030_0030).unwrap();
                for (off, value) in [
                    (0, source),
                    (4, HIGH_WRAM),
                    (8, 8),
                    (12, 0x102),
                    (20, 7),
                    (16, 0x101),
                ] {
                    b.write32(SCU + off, value).unwrap();
                }
                let mut elapsed = 0;
                for (deadline, first, second) in [
                    (33, 0, 0),
                    (34, first_word, 0),
                    (65, first_word, 0),
                    (66, first_word, second_word),
                ] {
                    while elapsed < deadline {
                        let n = (deadline - elapsed).min(chunk);
                        b.advance_clocks(n).unwrap();
                        elapsed += n;
                    }
                    assert_eq!(
                        b.read32(HIGH_WRAM),
                        Ok(first),
                        "{kind:?},chunk={chunk},time={deadline}"
                    );
                    assert_eq!(b.read32(HIGH_WRAM + 4), Ok(second));
                }
                b.write32(SCU + 16, 0x101).unwrap();
                b.advance_clocks(8).unwrap();
                b.system_reset();
                b.write32(HIGH_WRAM, 0x12345678).unwrap();
                b.advance_clocks(100).unwrap();
                assert_eq!(b.read32(HIGH_WRAM), Ok(0x12345678));
            }
        }
    }
}

#[cfg(test)]
impl crate::Machine {
    pub fn enable_cached_hirq_window(&mut self, enabled: bool) {
        self.bus.cached_hirq_window_enabled = enabled;
        self.bus.cached_hirq_window_counts = [0; 5];
    }
    pub fn cached_hirq_window_enabled(&self) -> bool {
        self.bus.cached_hirq_window_enabled
    }
    pub fn enable_hirq_window_resident_words(&mut self, enabled: bool) {
        self.bus.hirq_window_resident_words = enabled;
        self.bus.cached_hirq_window_counts = [0; 5];
    }
    pub fn hirq_window_resident_words_enabled(&self) -> bool {
        self.bus.hirq_window_resident_words
    }
    pub fn cached_hirq_window_counts(&self) -> Vec<u64> {
        self.bus.cached_hirq_window_counts.to_vec()
    }
}

#[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
impl CpuBus<'_> {
    pub(crate) fn graph_line(&self, base: u32) -> Option<[u8; 16]> {
        if !self.cached || !self.relaxed_memory(base, false) {
            return None;
        }
        self.bus.cache[self.processor as usize]
            .borrow()
            .peek_cached(base)
    }
    #[inline(always)]
    pub(crate) fn graph_begin(&mut self, w: &mut [u32; 36]) -> bool {
        let i = self.processor as usize;
        if !self.cached
            || self.bus.cpu_bus_clocks[i].get() != 0
            || self.bus.onchip[i].pending_wait_clocks() != 0
        {
            return false;
        }
        if self.graph_layout().is_none() {
            return false;
        }
        if !self.scheduled
            && self.bus.fast_running
            && self.bus.direct_wram_access_enabled()
            && !self.bus.onchip[1 - i].monitors_external_bus()
        {
            w[34] = self.bus.onchip[i].row_clocks(HIGH_WRAM);
        }
        if let Some((a, v)) = self.bus.instruction_word[i].get()
            && a == w[1]
        {
            w[16] = v as u32 + 1;
        }
        self.bind_region(w);
        true
    }
    pub(crate) fn graph_layout(&self) -> Option<[u32; 8]> {
        let [stride, tags, data] = self.bus.cache[self.processor as usize]
            .borrow()
            .graph_layout()?;
        Some([
            stride, tags, data, HIGH_WRAM, HIGH_MASK, LOW_WRAM, LOW_MASK, BIOS_MASK,
        ])
    }
    pub(crate) fn bind_region(&mut self, w: &mut [u32; 36]) {
        if w[31] != 0 {
            w[29] = self.bus.high.as_mut_ptr() as usize as u32;
        }
        self.bus.cache[self.processor as usize]
            .get_mut()
            .bind_region(w);
    }
    pub(crate) fn graph_publish(&self, w: &[u32; 36]) {
        self.bus.instruction_word[self.processor as usize].set(if w[16] == 0 {
            None
        } else {
            Some((w[1], (w[16] - 1) as u16))
        });
        self.bus
            .count_cached_instructions(self.processor, (w[10] - w[22]) as u64);
    }
    pub(crate) fn graph_count(&self, n: u32) {
        self.bus.count_cached_instructions(self.processor, n as u64);
    }
}

#[cfg(all(target_arch = "wasm32", feature = "sound-worker"))]
impl CpuBus<'_> {
    #[inline(always)]
    pub(crate) fn row_after_store(&mut self, a: u32, start: u64, w: &mut [u32; 36]) {
        let i = self.processor as usize;
        let b = &mut *self.bus;
        let phys = a & 0x1fffffff;
        if w[34] == 0 || !(0x06000000..0x08000000).contains(&phys) {
            return;
        }
        let Some(until) = b.fast_posted_until[i]
            .get()
            .checked_sub(start)
            .filter(|n| *n < 512)
        else {
            return;
        };
        w[31] = phys & !1023;
        w[32] = until as u32;
    }
    #[inline(always)]
    pub(crate) fn discharge(&self, start: u64, w: &mut [u32; 36]) {
        if w[28] != 0 {
            let i = self.processor as usize;
            self.bus.fast_posted_until[i].set(start + w[32] as u64);
            self.bus
                .fast_writes
                .set(self.bus.fast_writes.get().wrapping_add(w[28] as u64));
            self.bus.onchip[i].extend_row(w[28] * w[34]);
            w[28] = 0;
        }
    }
}
