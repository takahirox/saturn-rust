//! Runtime CD block: register protocol, drive, stream selectors and sector pool.
//! Primary reference: ST-162-062094, CD Communication Interface §§3–8
//! (not ST-162-R1, which describes the peripheral library).
use crate::bus::BusError;
use crate::media::{Media, RAW_SECTOR, Track, TrackMode};
use std::cell::{Cell, RefCell};

pub const REGISTERS: u32 = 0x0589_0000;
pub const DATA: u32 = 0x0581_8000;
/// A19-selected halfword DATATRNS window, sharing the same host FIFO.
pub const WORD_DATA: u32 = 0x0589_8000;

fn data_port(address: u32) -> bool {
    matches!(address, DATA | WORD_DATA) || address == DATA + 2
}
const HZ: u64 = 26_874_100;
// Three stopped report intervals allow the guest to observe BUSY and WAIT.
const RECOGNITION_CLOCKS: u32 = (HZ / 20) as u32;
const COMMAND_CLOCKS: u32 = 1075;
const SEEK_CLOCKS: u32 = 26_875;
const AUTH_CLOCKS: u32 = (HZ * 2 / 75) as u32;
const CMOK: u16 = 1;
const DRDY: u16 = 2;
const CSCT: u16 = 4;
const BFUL: u16 = 8;
const PEND: u16 = 16;
const DCHG: u16 = 32;
const ESEL: u16 = 64;
const EHST: u16 = 128;
const ECPY: u16 = 256;
const EFLS: u16 = 512;
const SCDQ: u16 = 1024;
const POOL: usize = 200;
const SELECTORS: usize = 24;
// Functional selector engine bandwidth: one complete raw sector per 2352
// reference clocks. ST-162 specifies asynchronous completion, not a physical
// copy-clock count; retain this explicit deterministic timing policy.
const COPY_CLOCKS: u32 = RAW_SECTOR as u32;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Filter {
    start: u32,
    count: u32,
    subheader: [u8; 4],
    mask: [u8; 2],
    mode: u8,
    yes: u8,
    no: u8,
}
impl Filter {
    fn reset(index: usize) -> Self {
        Self {
            start: 0,
            count: 0,
            subheader: [0; 4],
            mask: [0; 2],
            mode: 0,
            yes: index as u8,
            no: 255,
        }
    }
    fn accepts(&self, fad: u32, sub: [u8; 4]) -> bool {
        let checks = [
            sub[0] == self.subheader[0],
            sub[1] == self.subheader[1],
            (sub[2] & self.mask[0]) == self.subheader[2],
            (sub[3] & self.mask[1]) == self.subheader[3],
        ];
        let subheader = checks
            .into_iter()
            .enumerate()
            .all(|(i, v)| self.mode & (1 << i) == 0 || v);
        let range = self.mode & 0x40 == 0
            || (fad >= self.start && fad < self.start.saturating_add(self.count));
        range && (subheader ^ (self.mode & 0x10 != 0))
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Sector {
    id: u64,
    fad: u32,
    #[serde(with = "serde_big_array::BigArray")]
    raw: [u8; RAW_SECTOR],
}
impl Sector {
    fn is_disc_derived(&self) -> bool {
        self.fad != 0 // Put Sector Data creates sectors with FAD 0.
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct SectorSearch {
    words: [u16; 3],
    matched_sector: Option<(usize, u64)>,
}

impl SectorSearch {
    const NO_MATCH: Self = Self {
        words: [0xFFFF; 3],
        matched_sector: None,
    };
}

#[derive(serde::Serialize, serde::Deserialize)]
enum TransferKind {
    Drive,
    DiscSectors,
    HostSectors,
}

impl TransferKind {
    // ST-162 §3.2 table3.2: EHST belongs to sector-buffer I/O.
    fn is_sector_io(&self) -> bool {
        matches!(self, Self::DiscSectors | Self::HostSectors)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Transfer {
    #[serde(with = "serde_bytes")]
    bytes: Vec<u8>,
    position: usize,
    put: Option<(usize, usize, usize)>, // filter, count, retained sector length
    delete: Option<(usize, Vec<u64>)>,
    kind: TransferKind,
    rw: Option<u64>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SelectorTransfer {
    source: usize,
    sectors: std::collections::VecDeque<u64>,
    destination: u8,
    moving: bool,
    uses_disc_sectors: bool,
    clocks: u32,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct QuietClocks {
    next_event: u32,
    elapsed: u32,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct CdBlock {
    #[serde(skip)]
    media: Option<Media>,
    audio_track_at: Cell<Option<(u32, bool)>>,
    request: [u16; 4],
    response: Cell<[u16; 4]>,
    hirq: Cell<u16>,
    mask: u16,
    response_latched: Cell<bool>,
    /// CR1 to CR4 hold a report the block wrote by itself, not the
    /// response to a command.
    reported: Cell<bool>,
    pending: Option<([u16; 4], u32)>,
    pending_cancelled: bool,
    /// Commands the host has issued, and its accesses that changed the
    /// block: neither is hardware state. Relaxed playback compares them
    /// (see `wait_state`).
    issued: u32,
    host: Cell<u32>,
    /// Changes the block made by itself, other than completing a command.
    edges: Cell<u32>,
    status: u8,
    fad: u32,
    // Seek Home has no public position. Keep its origin separate from the
    // retained pickup/range/repeat state (ST-162 §4.2, §7.2.4(5)).
    at_home: bool,
    end: u32,
    play_start: u32,
    repeat: u8,
    repeats: u8,
    speed: u32,
    phase: u64,
    report_phase: u64,
    pause_clocks: u64,
    quiet_clocks: Option<QuietClocks>,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) quiet_clock_enabled: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) quiet_clock_steps: u64,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) quiet_data_enabled: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) quiet_data_steps: u64,
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) sound_data_commands: bool,
    standby_seconds: u16,
    init_flags: u8,
    rw: crate::cd_rw::Decoder,
    rw_active: bool,
    ecc: u8,
    retry: u8,
    retry_attempts: u8,
    // Scan speed is not specified by ST-162; advance ten frames per 75 Hz
    // drive tick. Preserve direction and whether scan began during playback.
    scan: Option<(bool, bool)>,
    buffer_paused: bool,
    // The existing software tray command models an automatic tray. A host
    // cover opening additionally requires a physical close before recognition.
    software_tray_open: bool,
    cover_open: bool,
    recognition: Option<u32>,
    deferred_drive: Option<[u16; 4]>,
    seeking: u32,
    authentication: Option<(u32, u16)>,
    authenticated: u16,
    playing: bool,
    enabled: bool,
    audio_index: usize,
    deemphasis: crate::cd_audio::Deemphasis,
    connection: u8,
    last: u8,
    filters: [Filter; SELECTORS],
    partitions: [Vec<Sector>; SELECTORS],
    transfer: RefCell<Option<Transfer>>,
    get_length: usize,
    put_length: usize,
    actual_size: u32,
    search: SectorSearch,
    copy_error: u16,
    copying: Option<SelectorTransfer>,
    next_sector_id: u64,
    directory: Option<File>,
    volume_end: u32,
    files: Vec<File>,
    file_read: Option<FileRead>,
    directory_read: Option<DirectoryRead>,
}
// One reserved pool sector is reused at each drive deadline. Only the bounded
// 256-entry public table and a parsed primary record survive a sector read.
#[derive(serde::Serialize, serde::Deserialize)]
struct DirectoryRead {
    selector: usize,
    extent: Option<File>,
    volume_end: u32,
    primary: Option<(File, u32)>,
    next: u32,
    first: u32,
    fid: u32,
    files: Vec<File>,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct FileRead {
    file: File,
    logical_sector: u32,
    selector: u8,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct File {
    fad: u32,
    size: u32,
    flags: u8,
    id: u32,
    unit: u8,
    gap: u8,
    number: u8,
    is_directory: bool,
}
impl File {
    // ISO9660 §§6.4.3/9.1.7–9.1.8: file size excludes interleave gaps.
    fn sector(&self, logical: u32) -> Option<u32> {
        let offset = if self.unit == 0 {
            logical
        } else {
            let unit = u32::from(self.unit);
            (logical / unit)
                .checked_mul(unit + u32::from(self.gap))?
                .checked_add(logical % unit)?
        };
        self.fad.checked_add(offset)
    }
    // ISO9660 §9.1 / ST-162 §6.2: both-endian numbers must agree. Validate
    // before converting LBA to FAD or publishing any new directory state.
    fn from_record(record: &[u8], media: &Media, limit: u32, id: u32) -> Option<Self> {
        if record.len() < 34
            || !record.len().is_multiple_of(2)
            || usize::from(record[0]) != record.len()
        {
            return None;
        }
        let name_length = usize::from(record[32]);
        let minimum = 33 + name_length + usize::from(name_length.is_multiple_of(2));
        if name_length == 0
            || minimum > record.len()
            || (record[26] == 0 && record[27] != 0)
            || record[25] & !3 != 0
            || record[28..32] != [1, 0, 0, 1]
        {
            return None;
        }
        let dual = |offset| {
            let little = u32::from_le_bytes(record[offset..offset + 4].try_into().ok()?);
            let big = u32::from_be_bytes(record[offset + 4..offset + 8].try_into().ok()?);
            (little == big).then_some(little)
        };
        let fad = dual(2)?
            .checked_add(150)?
            .checked_add(u32::from(record[1]))?;
        let size = dual(10)?;
        // CD-ROM XA system use is a 14-byte record after the padded name.
        // Its high attribute byte supplies public bits 3–7; the ISO directory
        // bit is retained for records without XA information (ST-162 §6.8).
        let xa = record
            .get(minimum..minimum + 14)
            .filter(|s| &s[6..8] == b"XA");
        let is_directory = xa.map_or(record[25] & 2 != 0, |s| s[4] & 0x80 != 0);
        if is_directory && record[26..28] != [0, 0] {
            return None;
        }
        let file = Self {
            fad,
            size,
            id,
            flags: record[25] & 2 | xa.map_or(0, |s| s[4] & 0xF8),
            unit: record[26],
            gap: record[27],
            number: xa.map_or(0, |s| s[8]),
            is_directory,
        };
        let end = if size == 0 {
            fad
        } else {
            file.sector(size.div_ceil(2048) - 1)?.checked_add(1)?
        };
        if fad > limit || end > limit || end > media.leadout {
            return None;
        }
        if size != 0 {
            // A record may name a CD-DA track: Saturn discs list their audio
            // tracks in the root directory (for example `CDDA2;1`). Only the
            // extent bounds are checked; Mednafen's CD block checks none.
            let track = media.track(fad)?;
            if fad < track.start || end > track.end {
                return None;
            }
        }
        Some(file)
    }
}
impl Default for CdBlock {
    fn default() -> Self {
        Self {
            media: None,
            audio_track_at: Cell::new(None),
            request: [0; 4],
            response: Cell::new([0x0043, 0x4442, 0x4C4F, 0x434B]),
            hirq: Cell::new(0xBE1),
            mask: 0,
            response_latched: Cell::new(false),
            reported: Cell::new(true),
            pending: None,
            pending_cancelled: false,
            status: 7,
            fad: 150,
            at_home: false,
            end: u32::MAX,
            play_start: 150,
            repeat: 0,
            repeats: 0,
            speed: 2,
            phase: 0,
            report_phase: 0,
            pause_clocks: 0,
            quiet_clocks: None,
            issued: 0,
            host: Cell::new(0),
            edges: Cell::new(0),
            #[cfg(any(test, feature = "kernel-experiment"))]
            quiet_clock_enabled: false,
            #[cfg(any(test, feature = "kernel-experiment"))]
            quiet_clock_steps: 0,
            #[cfg(any(test, feature = "kernel-experiment"))]
            quiet_data_enabled: false,
            #[cfg(any(test, feature = "kernel-experiment"))]
            quiet_data_steps: 0,
            #[cfg(any(test, feature = "kernel-experiment"))]
            sound_data_commands: false,
            standby_seconds: 180,
            init_flags: 0,
            rw: crate::cd_rw::Decoder::default(),
            rw_active: false,
            ecc: 0,
            retry: 0,
            retry_attempts: 0,
            scan: None,
            buffer_paused: false,
            software_tray_open: false,
            cover_open: false,
            recognition: None,
            deferred_drive: None,
            seeking: 0,
            authentication: None,
            authenticated: 0,
            playing: false,
            enabled: true,
            audio_index: 0,
            deemphasis: crate::cd_audio::Deemphasis::default(),
            connection: 255,
            last: 255,
            filters: std::array::from_fn(Filter::reset),
            partitions: std::array::from_fn(|_| Vec::new()),
            transfer: RefCell::new(None),
            get_length: 2048,
            put_length: 2048,
            actual_size: 0,
            search: SectorSearch::default(),
            copy_error: 0,
            copying: None,
            next_sector_id: 0,
            directory: None,
            volume_end: 0,
            files: Vec::new(),
            file_read: None,
            directory_read: None,
        }
    }
}

impl CdBlock {
    fn drive_work_valid(&self) -> bool {
        // Drive commands may wait behind an open cover even with no disc.
        // Closing an empty drive discards them instead of starting recognition.
        if let Some(packet) = self.deferred_drive
            && (!(self.cover_open || self.recognition.is_some())
                || !matches!(packet[0] >> 8, 0x04 | 0x10..=0x12))
        {
            return false;
        }
        let pickup_active = self.playing
            || self.seeking != 0
            || self.scan.is_some()
            || self.authentication.is_some()
            || self.directory_read.is_some()
            || self.file_read.is_some();
        if let Some(left) = self.recognition {
            return (1..=RECOGNITION_CLOCKS).contains(&left)
                && self.media.is_some()
                && !self.tray_open()
                && !pickup_active;
        }
        !pickup_active || (self.media.is_some() && !self.tray_open())
    }

    fn copy_valid(&self, job: &SelectorTransfer) -> bool {
        if job.source >= SELECTORS
            || usize::from(job.destination) >= SELECTORS
            || !(1..=COPY_CLOCKS).contains(&job.clocks)
            || !(1..=POOL).contains(&job.sectors.len())
        {
            return false;
        }
        // A concurrent delete or selector clear can remove queued sectors.
        // Those IDs produce COPY_NG at their deadline. Surviving sectors
        // must still occur in source order, with no repeated or future IDs.
        let mut source = self.partitions[job.source].iter();
        let mut seen = std::collections::HashSet::new();
        job.sectors.iter().all(|&id| {
            if id >= self.next_sector_id || !seen.insert(id) {
                return false;
            }
            if !self.partitions.iter().flatten().any(|s| s.id == id) {
                return true;
            }
            source
                .find(|s| s.id == id)
                .is_some_and(|s| job.uses_disc_sectors || !s.is_disc_derived())
        })
    }

    fn transfer_valid(&self, t: &Transfer) -> bool {
        let bytes = t.bytes.len();
        if bytes == 0
            || bytes > POOL * RAW_SECTOR
            || t.position > bytes
            || !t.position.is_multiple_of(2)
        {
            return false;
        }
        if let Some((filter, count, size)) = t.put {
            return matches!(t.kind, TransferKind::HostSectors)
                && t.delete.is_none()
                && t.rw.is_none()
                && filter < SELECTORS
                && (1..=POOL).contains(&count)
                && matches!(size, 2048 | 2336 | 2340 | 2352)
                && bytes == count * size;
        }
        if matches!(t.kind, TransferKind::Drive) {
            return t.delete.is_none()
                && match t.rw {
                    Some(seq) => bytes == 24 && seq < u64::MAX,
                    None => bytes == 10 || (bytes <= 256 * 12 && bytes.is_multiple_of(12)),
                };
        }
        if t.rw.is_some() {
            return false;
        }
        // GET latches its bytes even if the sector length changes. In
        // 2048 mode each Form 2 sector contributes another 276 bytes.
        let valid_size = |count: usize| {
            [2336, 2340, 2352].iter().any(|size| bytes == count * size)
                || ((count * 2048..=count * 2324).contains(&bytes)
                    && (bytes - count * 2048).is_multiple_of(276))
        };
        if let Some((index, ids)) = &t.delete {
            let mut seen = std::collections::HashSet::new();
            *index < SELECTORS
                && (1..=POOL).contains(&ids.len())
                && ids
                    .iter()
                    .all(|&id| id < self.next_sector_id && seen.insert(id))
                && valid_size(ids.len())
        } else {
            (1..=POOL).any(valid_size)
        }
    }

    fn timing_valid(&self) -> bool {
        let standby = u64::from(self.standby_seconds) * HZ;
        self.phase < HZ
            && self.report_phase < HZ
            && standby != 0
            && self.pause_clocks <= standby
            && self.seeking <= SEEK_CLOCKS + crate::cd_rw::PREROLL
            && self
                .authentication
                .is_none_or(|(left, _)| (1..=AUTH_CLOCKS).contains(&left))
            && self
                .pending
                .is_none_or(|(_, left)| self.enabled && (1..=COMMAND_CLOCKS).contains(&left))
            && (!self.pending_cancelled || self.pending.is_some())
            && self.rw.timing_valid()
            && self.quiet_clocks.is_none_or(|quiet| {
                // Deferred clocks must stop strictly before the first real edge.
                self.enabled
                    && self.can_defer_clocks()
                    && quiet.elapsed > 0
                    && quiet.elapsed < quiet.next_event
                    && quiet.next_event
                        == self.phase_deadline(
                            self.command_deadline(u32::MAX),
                            75 * u64::from(self.drive_speed()),
                        )
            })
    }

    pub(crate) fn state_valid(&self) -> bool {
        let length = |n| matches!(n, 2048 | 2336 | 2340 | 2352);
        let connector = |n| n == 255 || usize::from(n) < SELECTORS;
        self.drive_work_valid()
            && self.audio_index < 588
            && matches!(self.speed, 1 | 2)
            && self.timing_valid()
            && length(self.get_length)
            && length(self.put_length)
            && self.filters.iter().all(|f| connector(f.yes) && connector(f.no))
            && self.files.len() <= 256
            && self
                .directory_read
                .as_ref()
                .is_none_or(|d| d.selector < SELECTORS && d.files.len() <= 256)
            && self.transfer.borrow().as_ref().is_none_or(|t| self.transfer_valid(t))
            // Check the bounded PUT count before adding the host and
            // directory reservations to the occupied partitions.
            && self.used() <= POOL
            && self.copying.as_ref().is_none_or(|job| self.copy_valid(job))
    }

    // Reattach without mounting: mount would reset the pickup and timed work.
    pub(crate) fn reattach(&mut self, media: Option<&Media>) {
        self.media = media.cloned();
    }

    pub fn mount(&mut self, media: Media) {
        self.edge();
        if self.cover_open {
            self.replace_open_media(Some(media));
            return;
        }
        self.settle_quiet_clocks();
        self.search = SectorSearch::default();
        self.copying = None;
        self.copy_error = 0;
        *self.transfer.get_mut() = None;
        self.invalidate_medium();
        self.pending = None;
        self.pending_cancelled = false;
        self.response_latched.set(false);
        self.raise(CMOK);
        self.software_tray_open = false;
        self.media = Some(media);
        self.recognize_medium();
        self.report(false);
        self.raise(DCHG);
    }

    pub fn cover_open(&self) -> bool {
        self.cover_open
    }

    fn tray_open(&self) -> bool {
        self.cover_open || self.software_tray_open
    }

    pub fn set_cover_open(&mut self, open: bool) {
        if self.cover_open == open {
            return;
        }
        self.edge();
        self.settle_quiet_clocks();
        self.cover_open = open;
        self.software_tray_open = false;
        if open {
            self.pending_cancelled |= self
                .pending
                .is_some_and(|(command, _)| self.command_uses_old_medium(command));
            let interrupted = self.invalidate_medium();
            self.status = 6;
            self.raise(DCHG | EFLS | interrupted);
        } else if self.media.is_some() {
            self.status = 0;
            self.recognition = Some(RECOGNITION_CLOCKS);
        } else {
            self.deferred_drive = None;
            self.status = 7;
        }
        self.report_drive_change();
    }

    /// Exchange physical media only while the host cover is open.
    pub fn replace_open_media(&mut self, media: Option<Media>) -> bool {
        if !self.cover_open {
            return false;
        }
        self.edge();
        self.settle_quiet_clocks();
        self.media = media;
        self.audio_track_at.set(None);
        true
    }

    fn report_drive_change(&self) {
        // Preserve command timing and any response awaiting CR4 acknowledgement.
        if self.pending.is_none() && !self.response_latched.get() {
            self.report(false);
        }
    }

    fn recognize_medium(&mut self) {
        let media = self.media.as_ref().expect("recognition requires media");
        self.fad = media.tracks[0].start;
        self.audio_track_at.set(None);
        self.at_home = false;
        // The initial whole-disc range is fixed by the first recognized
        // medium. Removing the disc later does not discard host play settings.
        if self.end == u32::MAX {
            self.play_start = self.fad;
            self.end = media.leadout;
        }
        self.status = 1;
    }

    fn stop_pickup(&mut self) {
        self.recognition = None;
        self.deferred_drive = None;
        self.cancel_rw_transfer();
        self.rw = crate::cd_rw::Decoder::default();
        self.rw_active = false;
        self.directory_read = None;
        self.retry_attempts = 0;
        self.files.clear();
        self.directory = None;
        self.volume_end = 0;
        self.file_read = None;
        self.playing = false;
        self.seeking = 0;
        self.authentication = None;
        self.authenticated = 0;
        self.audio_index = 0;
        self.deemphasis = crate::cd_audio::Deemphasis::default();
        self.scan = None;
        self.buffer_paused = false;
        self.pause_clocks = 0;
    }

    fn command_uses_old_medium(&self, command: [u16; 4]) -> bool {
        match command[0] >> 8 {
            0x02 | 0x03 | 0x10..=0x12 | 0x20 | 0x70..=0x75 | 0xE0..=0xE1 => true,
            // Eviction can change which sectors these offsets select.
            0x52 | 0x54..=0x55 | 0x61..=0x63 | 0x65..=0x66 => self
                .partitions
                .get(usize::from(command[2] >> 8))
                .is_some_and(|partition| partition.iter().any(Sector::is_disc_derived)),
            _ => false,
        }
    }

    fn invalidate_medium(&mut self) -> u16 {
        self.stop_pickup();
        let mut interrupted = 0;
        // ST-162 §5.5 retains host buffer state and copy/move results.
        if self
            .copying
            .as_ref()
            .is_some_and(|job| job.uses_disc_sectors)
        {
            self.copying = None;
            self.copy_error = 1;
            interrupted |= ECPY;
        }
        let transfer = self.transfer.get_mut();
        match transfer.as_ref().map(|t| &t.kind) {
            Some(TransferKind::HostSectors) => (),
            kind => {
                if matches!(kind, Some(TransferKind::DiscSectors)) {
                    interrupted |= EHST;
                }
                *transfer = None;
                self.hirq.set(self.hirq.get() & !DRDY);
            }
        }
        // Disc sectors, including copies of them, must not cross the exchange.
        for (selector, partition) in self.partitions.iter_mut().enumerate() {
            let before = partition.len();
            partition.retain(|sector| !sector.is_disc_derived());
            // ST-162 §5.5 retains the host's search result. If eviction
            // removes or displaces the match, report the usual no-match result.
            if partition.len() != before
                && let Some((matched_selector, id)) = self.search.matched_sector
                && matched_selector == selector
                && partition
                    .get(usize::from(self.search.words[0]))
                    .is_none_or(|sector| sector.id != id)
            {
                self.search = SectorSearch::NO_MATCH;
            }
        }
        self.last = 255;
        self.hirq.set(self.hirq.get() & !(CSCT | BFUL | PEND));
        interrupted
    }
    pub fn media(&self) -> Option<&Media> {
        self.media.as_ref()
    }
    pub fn set_enabled(&mut self, enabled: bool) {
        self.edge();
        if self.enabled && !enabled {
            self.settle_quiet_clocks();
            let media = self.media.take();
            *self = Self {
                end: media.as_ref().map_or(u32::MAX, |m| m.leadout),
                media,
                enabled: false,
                cover_open: self.cover_open,
                recognition: self.recognition,
                #[cfg(any(test, feature = "kernel-experiment"))]
                quiet_clock_enabled: self.quiet_clock_enabled,
                #[cfg(any(test, feature = "kernel-experiment"))]
                quiet_clock_steps: self.quiet_clock_steps,
                #[cfg(any(test, feature = "kernel-experiment"))]
                quiet_data_enabled: self.quiet_data_enabled,
                #[cfg(any(test, feature = "kernel-experiment"))]
                quiet_data_steps: self.quiet_data_steps,
                ..Self::default()
            };
        } else if !self.enabled && enabled {
            self.enabled = true;
            self.status = if self.cover_open {
                6
            } else if self.recognition.is_some() {
                0
            } else if self.media.is_some() {
                1
            } else {
                7
            };
            self.report(false);
        }
    }
    fn error(address: u32, width: usize) -> BusError {
        BusError::UnsupportedDevice { address, width }
    }
    fn raise(&self, bits: u16) {
        if bits & !CMOK & !self.hirq.get() != 0 {
            self.edge();
        }
        self.hirq.set(self.hirq.get() | bits);
    }
    #[cfg(test)]
    pub(crate) fn raise_for_test(&self, bits: u16) {
        self.raise(bits);
    }
    #[cfg(test)]
    pub(crate) fn edge_for_test(&self) {
        self.edge();
    }
    fn edge(&self) {
        self.edges.set(self.edges.get().wrapping_add(1));
    }
    fn host_access(&self) {
        self.host.set(self.host.get().wrapping_add(1));
    }
    /// Commands issued so far, modulo 2^32.
    pub(crate) fn issued(&self) -> u32 {
        self.issued
    }
    /// Two counts that both stand still while the host can read nothing new
    /// from the block but the completion of the outstanding command: the
    /// host's own accesses that changed the block, and the block's own
    /// changes (a sector, a drive or status transition, an interrupt
    /// factor other than CMOK).
    pub(crate) fn wait_state(&self) -> (u32, u32) {
        (self.host.get(), self.edges.get())
    }
    /// The interrupt factors other than the command's completion.
    pub(crate) fn wait_factors(&self) -> u16 {
        self.hirq.get() & !CMOK
    }
    /// The host has just issued a query that changes nothing in the block:
    /// Get CD Status or Get Sector Number, still outstanding, after it read
    /// the previous response.
    pub(crate) fn awaits_query(&self) -> bool {
        self.enabled
            && !self.response_latched.get()
            && self
                .pending
                .is_some_and(|(command, _)| Self::plain_query(command))
    }
    /// CR1 to CR4 hold the response to a command of the host's: one it
    /// has yet to release by reading CR4, or one no report of the block's
    /// own has replaced since.
    pub(crate) fn holds_response(&self) -> bool {
        self.response_latched.get() || !self.reported.get()
    }
    /// Clocks to the block's next periodic report, which replaces a
    /// released response with no other sign.
    pub(crate) fn clocks_to_report(&mut self) -> u64 {
        self.settle_quiet_clocks();
        if !self.enabled {
            return u64::MAX;
        }
        let hz = self.report_hz(75 * u64::from(self.drive_speed()));
        (HZ - self.report_phase).div_ceil(hz)
    }
    /// The request registers hold such a query.
    pub(crate) fn requests_query(&self) -> bool {
        Self::plain_query(self.request)
    }
    fn plain_query(command: [u16; 4]) -> bool {
        matches!(command[0] >> 8, 0x00 | 0x51)
    }
    /// Relaxed playback held the host at the issue of a query while the
    /// block ran on. Issue it again now, as the host's next identical
    /// iteration would have: the response is the present one. A query
    /// still outstanding is left to complete.
    pub(crate) fn reissue_query(&mut self) {
        if !self.enabled || self.pending.is_some() || !self.requests_query() {
            return;
        }
        self.settle_quiet_clocks();
        self.hirq.set(self.hirq.get() & !CMOK);
        self.response_latched.set(false);
        self.pending = Some((self.request, COMMAND_CLOCKS));
    }
    pub fn interrupt(&self) -> bool {
        self.enabled && self.hirq.get() & self.mask != 0
    }
    pub fn active(&self) -> bool {
        self.enabled
            && (self.playing
                || self.scan.is_some()
                || self.pending.is_some()
                || self.recognition.is_some()
                || self.seeking != 0
                || self.copying.is_some())
    }
    pub fn clocks_to_event(&self) -> u32 {
        self.clocks_to_event_up_to(u32::MAX)
    }
    pub(crate) fn clocks_to_event_up_to(&self, limit: u32) -> u32 {
        if let Some(quiet) = self.quiet_clocks {
            return limit.min(quiet.next_event - quiet.elapsed);
        }
        if !self.enabled {
            return limit;
        }
        // Most board steps are a handful of clocks. Neither rational phase
        // needs a division or a track lookup when even double speed cannot
        // cross its edge within the requested interval.
        let limit = self.command_deadline(limit);
        if u64::from(limit) * 150 < (HZ - self.phase).min(HZ - self.report_phase) {
            return limit;
        }
        self.phase_deadline(limit, 75 * u64::from(self.drive_speed()))
    }
    fn command_deadline(&self, limit: u32) -> u32 {
        self.non_command_deadline(limit)
            .min(self.pending.map_or(u32::MAX, |(_, n)| n))
    }
    fn non_command_deadline(&self, limit: u32) -> u32 {
        let standby = if self.status == 1 && !self.playing {
            (u64::from(self.standby_seconds) * HZ - self.pause_clocks).min(u64::from(u32::MAX))
                as u32
        } else {
            u32::MAX
        };
        limit
            .min(standby)
            .min(self.recognition.unwrap_or(u32::MAX))
            .min(self.copying.as_ref().map_or(u32::MAX, |job| job.clocks))
            .min(self.authentication.map_or(u32::MAX, |(clocks, _)| clocks))
            .min(self.rw.clocks())
            .min(if self.seeking == 0 {
                u32::MAX
            } else {
                self.seeking
            })
    }
    fn phase_deadline(&self, limit: u32, drive_hz: u64) -> u32 {
        let report_hz = self.report_hz(drive_hz);
        let before = |phase: u64, rate: u64| {
            let remaining = HZ - phase;
            if u64::from(limit) * rate < remaining {
                limit
            } else {
                remaining.div_ceil(rate) as u32
            }
        };
        before(self.phase, drive_hz).min(before(self.report_phase, report_hz))
    }
    fn drive_speed(&self) -> u32 {
        if self.scan.is_some() || self.speed == 1 || self.at_audio_track() {
            1
        } else {
            self.speed
        }
    }
    fn at_audio_track(&self) -> bool {
        let Some(media) = &self.media else {
            return false;
        };
        if let Some((fad, audio)) = self.audio_track_at.get()
            && fad == self.fad
        {
            return audio;
        }
        let audio = media
            .track(self.fad)
            .is_some_and(|track| track.mode == TrackMode::Audio);
        self.audio_track_at.set(Some((self.fad, audio)));
        audio
    }
    fn report_hz(&self, drive_hz: u64) -> u64 {
        // ST-162 §3.4: 75/150 Hz during play, 60 Hz while stopped/paused.
        if self.playing || self.scan.is_some() {
            drive_hz
        } else {
            60
        }
    }
    fn report(&self, periodic: bool) {
        if periodic && self.response_latched.get() {
            return;
        }
        self.reported.set(true);
        // Invalid public bytes must never replace retained recovery state.
        // ST-162 §7.2.4(4), later manual §7.2.5(4).
        if self.invalid_report() {
            self.response.set([
                u16::from(self.status | if periodic { 0x20 } else { 0 }) << 8 | 0xFF,
                0xFFFF,
                0xFFFF,
                0xFFFF,
            ]);
            return;
        }
        let (ctrl, track, index, _) = self.track_report().unwrap_or((255, 255, 255, 0));
        let flags = if ctrl != 255 && ctrl & 0x40 != 0 && self.status != 4 && self.scan.is_none() {
            0x80
        } else {
            0
        };
        self.response.set([
            u16::from(self.status | if periodic { 0x20 } else { 0 }) << 8
                | flags
                | u16::from(self.repeats),
            u16::from(ctrl) << 8 | u16::from(track),
            u16::from(index) << 8 | ((self.fad >> 16) as u16 & 255),
            self.fad as u16,
        ]);
    }
    fn invalid_report(&self) -> bool {
        self.cover_open
            || self.recognition.is_some()
            || matches!(self.status, 6 | 7 | 9)
            || (self.status == 2 && self.at_home)
    }
    fn track_report(&self) -> Option<(u8, u8, u8, u32)> {
        let media = self.media.as_ref().filter(|_| !self.tray_open())?;
        if self.fad == media.leadout {
            // §4.2: completion at disc end reports the lead-out area.
            // §7.2.5: TNO=AA, relative time starts at the lead-out boundary.
            return Some((media.tracks.last()?.control_adr(), 0xAA, 1, 0));
        }
        let track = media.track(self.fad)?;
        Some((
            track.control_adr(),
            track.number,
            track.index_at(self.fad),
            self.fad.abs_diff(track.start),
        ))
    }
    fn pause_position(&self) -> u32 {
        if self.at_home { 150 } else { self.fad }
    }
    pub fn read16(&self, address: u32) -> Result<u16, BusError> {
        let value = self.peek16(address)?;
        if data_port(address) {
            self.host_access();
            if let Some(t) = self
                .transfer
                .borrow_mut()
                .as_mut()
                .filter(|t| t.put.is_none())
                && t.position + 2 <= t.bytes.len()
            {
                t.position += 2;
            }
        } else if address == REGISTERS + 0x24 {
            self.host_access();
            self.response_latched.set(false);
        }
        Ok(value)
    }
    /// Passive debugger word access: neither release CR4 nor consume DATATRNS.
    pub fn peek16(&self, address: u32) -> Result<u16, BusError> {
        if address & 1 != 0 {
            return Err(BusError::Unaligned { address, width: 2 });
        }
        if data_port(address) {
            return Ok(self.peek_data(0));
        }
        match address.wrapping_sub(REGISTERS) {
            8 => Ok(self.hirq.get()),
            12 => Ok(self.mask),
            n @ (0x18 | 0x1C | 0x20 | 0x24) => Ok(self.response.get()[((n - 0x18) / 4) as usize]),
            _ => Err(Self::error(address, 2)),
        }
    }
    fn peek_data(&self, offset: usize) -> u16 {
        let transfer = self.transfer.borrow();
        let Some(t) = transfer.as_ref().filter(|t| t.put.is_none()) else {
            return 0xFFFF;
        };
        let position = t.position + offset;
        let bytes: &[u8] = t.rw.map_or(t.bytes.as_slice(), |seq| self.rw.bytes(seq));
        bytes
            .get(position..position + 2)
            .map_or(0xFFFF, |word| u16::from_be_bytes([word[0], word[1]]))
    }
    /// Preview the next two FIFO words without advancing the transfer.
    pub(crate) fn peek_data32(&self) -> u32 {
        u32::from(self.peek_data(0)) << 16 | u32::from(self.peek_data(2))
    }
    pub(crate) fn quiet_buffered_register_write(&self, address: u32, value: u16) -> bool {
        match address.wrapping_sub(REGISTERS) {
            // HIRQ acknowledge can cross only if the CD IRQ line keeps its level.
            8 => self.interrupt() == (self.enabled && (self.hirq.get() & self.mask & value != 0)),
            // Request parameters have no deadline, response or clock effect.
            // An outstanding packet makes these addresses fault.
            0x18 | 0x1C | 0x20 => self.enabled && self.pending.is_none(),
            _ => false,
        }
    }
    pub fn write16(&mut self, address: u32, value: u16) -> Result<(), BusError> {
        if address & 1 != 0 {
            return Err(BusError::Unaligned { address, width: 2 });
        }
        self.host_access();
        if data_port(address) {
            if let Some(t) = self.transfer.get_mut().as_mut().filter(|t| t.put.is_some())
                && t.position + 2 <= t.bytes.len()
            {
                t.bytes[t.position..t.position + 2].copy_from_slice(&value.to_be_bytes());
                t.position += 2;
            }
            return Ok(());
        }
        match address.wrapping_sub(REGISTERS) {
            8 => self.hirq.set(self.hirq.get() & value),
            12 => self.mask = value & 0x3FFF,
            n @ (0x18 | 0x1C | 0x20 | 0x24) => {
                if self.pending.is_some() || !self.enabled {
                    return Err(Self::error(address, 2));
                }
                self.request[((n - 0x18) / 4) as usize] = value;
                if n == 0x24 {
                    self.settle_quiet_clocks();
                    self.hirq.set(self.hirq.get() & !CMOK);
                    // Bounded functional command latency within the documented
                    // command response envelope; no instantaneous host callback.
                    self.pending = Some((self.request, COMMAND_CLOCKS));
                    self.issued = self.issued.wrapping_add(1);
                }
            }
            _ => return Err(Self::error(address, 2)),
        }
        Ok(())
    }
    #[cfg(any(test, all(target_arch = "wasm32", feature = "kernel-experiment")))]
    pub(crate) fn set_quiet_clock_enabled(&mut self, enabled: bool) {
        self.settle_quiet_clocks();
        self.quiet_clock_enabled = enabled;
    }

    #[cfg(any(test, all(target_arch = "wasm32", feature = "kernel-experiment")))]
    pub(crate) fn set_quiet_data_enabled(&mut self, enabled: bool) {
        self.settle_quiet_clocks();
        self.quiet_data_enabled = enabled;
    }

    fn settle_quiet_clocks(&mut self) {
        if let Some(quiet) = self.quiet_clocks.take() {
            self.advance_exact(quiet.elapsed);
        }
    }

    pub fn advance(&mut self, clocks: u32) {
        if clocks == 0 || !self.enabled {
            return;
        }
        if let Some(quiet) = &mut self.quiet_clocks {
            if clocks < quiet.next_event - quiet.elapsed {
                quiet.elapsed += clocks;
                #[cfg(any(test, feature = "kernel-experiment"))]
                {
                    self.quiet_clock_steps += 1;
                    self.quiet_data_steps += u64::from(self.playing);
                }
                return;
            }
            self.settle_quiet_clocks();
        } else if self.can_defer_clocks() {
            let next_event = self.clocks_to_event();
            if clocks < next_event {
                self.quiet_clocks = Some(QuietClocks {
                    next_event,
                    elapsed: clocks,
                });
                return;
            }
        }
        self.advance_exact(clocks);
    }

    fn can_defer_clocks(&self) -> bool {
        #[cfg(any(test, feature = "kernel-experiment"))]
        if !self.quiet_clock_enabled {
            return false;
        }
        #[cfg(any(test, feature = "kernel-experiment"))]
        let defer_data = self.quiet_data_enabled;
        #[cfg(not(any(test, feature = "kernel-experiment")))]
        let defer_data = true;
        // Sector, report and command clocks can age together up to their
        // first edge. While a data track owns the pickup, neither CD-DA nor
        // R-W starts before a drive or command transition.
        (!self.playing || (defer_data && !self.at_audio_track()))
            && self.scan.is_none()
            && self.seeking == 0
            && self.copying.is_none()
            && self.authentication.is_none()
            && !self.rw_active
            && self.rw.is_idle()
    }

    fn advance_exact(&mut self, mut clocks: u32) {
        if !self.enabled {
            return;
        }
        while clocks != 0 {
            self.sync_rw();
            let drive_hz = 75 * u64::from(self.drive_speed());
            let report_hz = self.report_hz(drive_hz);
            let delta = self.phase_deadline(self.command_deadline(clocks), drive_hz);
            if self.rw_active || !self.rw.is_idle() {
                self.edge();
            }
            self.rw.advance(delta, self.media.as_ref());
            if self.status == 1 && !self.playing {
                self.pause_clocks += u64::from(delta);
                if self.pause_clocks >= u64::from(self.standby_seconds) * HZ {
                    self.status = 2;
                    self.edge();
                }
            } else {
                self.pause_clocks = 0;
            }
            let was_seeking = self.seeking != 0;
            self.seeking = self.seeking.saturating_sub(delta);
            if was_seeking && self.seeking == 0 {
                self.status = if self.playing { 3 } else { 1 };
                self.edge();
            }
            if let Some((left, result)) = self.authentication {
                if delta >= left {
                    self.edge();
                    self.authentication = None;
                    self.authenticated = result;
                    self.status = 1;
                    self.fad = self.media.as_ref().map_or(150, |m| m.tracks[0].start);
                    self.report(true);
                    self.raise(CSCT | EFLS);
                } else {
                    self.authentication = Some((left - delta, result));
                }
            }
            self.phase += u64::from(delta) * drive_hz;
            while self.phase >= HZ {
                self.phase -= HZ;
                if let Some((reverse, _)) = self.scan {
                    self.edge();
                    // As with playback, replacement media bounds movement
                    // without overwriting retained host settings. The old
                    // lower bound can also be beyond the new disc's end.
                    let end = self.play_end();
                    // An empty retained range can end at disc start. Its
                    // exclusive end must not put either scan bound in lead-in.
                    let upper = end.saturating_sub(1).max(150);
                    let lower = self.play_start.max(150).min(upper);
                    let next = if reverse {
                        self.fad.saturating_sub(10)
                    } else {
                        self.fad.saturating_add(10)
                    };
                    self.fad = next.clamp(lower, upper);
                    self.audio_index = 0;
                    self.deemphasis = crate::cd_audio::Deemphasis::default();
                    if next < lower || next >= end {
                        self.scan = None;
                        self.status = 1;
                        self.raise(PEND);
                    }
                } else if self.playing && self.seeking == 0 {
                    self.edge();
                    self.drive_frame();
                }
            }
            self.report_phase += u64::from(delta) * report_hz;
            if self.report_phase >= HZ {
                self.report_phase -= HZ;
                self.raise(SCDQ);
                if self.pending.is_none() {
                    self.report(true);
                }
            }
            // Drive input wins a simultaneous free-sector race. A copy sees
            // that allocation before its own deadline; newly accepted jobs
            // never consume time preceding command completion.
            if let Some(job) = &mut self.copying {
                job.clocks -= delta;
                if job.clocks == 0 {
                    self.edge();
                    self.copy_sector();
                }
            }
            // A completed command takes effect at the end of this interval,
            // never retroactively on the drive clocks preceding its deadline.
            if let Some((cmd, left)) = self.pending {
                if delta >= left {
                    self.pending = None;
                    if std::mem::take(&mut self.pending_cancelled) {
                        self.edge();
                        self.report(false);
                        self.wait();
                    } else if !self.execute(cmd) {
                        let mut r = self.response.get();
                        r[0] = 0xFF00;
                        self.response.set(r);
                    }
                    self.response_latched.set(true);
                    self.reported.set(false);
                    self.raise(CMOK);
                } else {
                    self.pending = Some((cmd, left - delta));
                }
            }
            if let Some(left) = self.recognition {
                if delta < left {
                    self.recognition = Some(left - delta);
                } else if let Some((packet, remaining)) = self.pending
                    && matches!(packet[0] >> 8, 0x04 | 0x05 | 0x10..=0x12)
                {
                    // A drive command already submitted via CR4 takes
                    // priority over the older deferred command.
                    self.recognition = Some(remaining);
                } else {
                    self.edge();
                    self.recognition = None;
                    self.recognize_medium();
                    if let Some(packet) = self.deferred_drive.take() {
                        // A command invalid for the new disc leaves it paused.
                        self.execute_drive(packet, false);
                    }
                    self.report_drive_change();
                }
            }
            clocks -= delta;
            self.sync_rw();
        }
    }
    fn cancel_rw_transfer(&mut self) {
        if self
            .transfer
            .get_mut()
            .as_ref()
            .is_some_and(|t| t.rw.is_some())
        {
            *self.transfer.get_mut() = None;
            self.hirq.set(self.hirq.get() & !DRDY);
        }
    }
    fn stop_rw(&mut self) {
        self.rw.stop();
        self.rw_active = false;
    }
    fn sync_rw(&mut self) {
        let active = self.init_flags & 2 != 0
            && self.playing
            && !self.buffer_paused
            && self.seeking == 0
            && self.scan.is_none()
            && !self.tray_open()
            && self
                .media
                .as_ref()
                .and_then(|m| m.track(self.fad))
                .is_some_and(|t| t.mode == TrackMode::Audio);
        if active && !self.rw_active {
            self.cancel_rw_transfer();
            self.rw
                .start(self.fad, self.play_end(), self.media.as_ref());
        } else if !active && self.rw_active {
            self.rw.stop();
        }
        self.rw_active = active;
    }
    fn drive_frame(&mut self) {
        let Some(media) = &self.media else {
            self.playing = false;
            self.status = 7;
            return;
        };
        let acquiring_directory = self
            .directory_read
            .as_ref()
            .is_some_and(|j| j.next == self.fad);
        if self.fad >= media.leadout {
            if acquiring_directory {
                self.status = 9;
                self.finish_directory(false);
                return;
            }
            self.finish_play();
            return;
        }
        if self.fad >= self.end {
            // A host-selected play range can obstruct filesystem progress
            // without making its next required sector unreadable.
            self.finish_play();
            return;
        }
        // A full-buffer pause also owns the pickup across a data-to-audio
        // transition. Resume at this drive deadline before the audio return.
        if self.buffer_paused && (acquiring_directory || self.used() < POOL) {
            self.buffer_paused = false;
            self.status = 3;
        }
        let audio = media
            .track(self.fad)
            .is_some_and(|t| t.mode == TrackMode::Audio);
        if audio {
            if acquiring_directory {
                // Audio cannot supply a filesystem sector. Fail at this read
                // deadline only when acquiring the job's required sector;
                // concurrent CD Play may have moved to an unrelated audio track.
                self.status = 9;
                self.finish_directory(false);
            }
            return;
        } // CD-DA advances exactly every 588 sample frames.
        if !acquiring_directory && self.used() >= POOL {
            self.buffer_paused = true;
            self.status = 1;
            self.raise(BFUL);
            return;
        }
        let passes = if self.ecc == 0x80 { 0 } else { self.ecc + 1 };
        match media.decode_sector(self.fad, passes, self.init_flags & 4 == 0) {
            Ok((raw, valid)) => {
                // ST-162 §8.2.1, CDC_CdInit: Form 2 errors are delivered
                // immediately unless Form 2 retry is enabled. Each failed read
                // consumes one drive deadline, never an unbounded host loop.
                let form2 = raw[15] == 2 && raw[18] & 0x20 != 0;
                if !valid && (!form2 || self.init_flags & 8 != 0) {
                    if self.retry & 0x80 != 0 || self.retry_attempts < self.retry & 15 {
                        self.retry_attempts = self.retry_attempts.saturating_add(1);
                        self.status = 8;
                        return;
                    }
                    if self.retry & 0x40 == 0 {
                        self.playing = false;
                        self.status = 9;
                        if acquiring_directory {
                            self.finish_directory(false);
                        }
                        return;
                    }
                }
                self.retry_attempts = 0;
                self.status = 3;
                // Drive commands remain executable and may obstruct the
                // filesystem by moving away from its next required sector.
                if acquiring_directory {
                    match self.directory_sector(&raw) {
                        Some(done) => {
                            // Directory workspace replaces stream routing, but
                            // retains normal CD Play range/repeat processing.
                            self.finish_play();
                            if done {
                                self.finish_directory(true);
                            }
                        }
                        None => {
                            self.status = 9;
                            self.finish_directory(false);
                        }
                    }
                    return;
                }
                let selected = self
                    .file_read
                    .as_ref()
                    .is_none_or(|r| r.file.sector(r.logical_sector) == Some(self.fad));
                if selected {
                    let sector = self.new_sector(self.fad, raw);
                    self.route(sector);
                    self.raise(CSCT);
                    if let Some(r) = &mut self.file_read {
                        r.logical_sector += 1;
                    }
                }
                self.fad += 1;
                // ST-162 §4.2 (printed p38): filling the buffer causes
                // PAUSE/BFUL. Publish at the allocation that fills it, not
                // at a later failed read (which never occurs at range end).
                // Keep playing armed so freeing a slot resumes this FAD at
                // the next existing drive deadline, without a new Play.
                if self.used() >= POOL {
                    self.buffer_paused = true;
                    self.status = 1;
                    self.raise(BFUL);
                }
                if self
                    .file_read
                    .as_ref()
                    .is_some_and(|r| r.logical_sector >= r.file.size.div_ceil(2048))
                {
                    self.file_read = None;
                    self.playing = false;
                    self.status = 1;
                    self.raise(EFLS | PEND);
                }
                self.finish_play();
            }
            Err(_) => {
                self.playing = false;
                self.status = 9;
                if acquiring_directory {
                    self.finish_directory(false);
                }
            }
        }
    }
    fn finish_play(&mut self) {
        let end = self.play_end();
        if self.fad >= end {
            if self.play_start < end && (self.repeats < self.repeat || self.repeat == 15) {
                self.repeats = (self.repeats + 1).min(14);
                // Start is separately preserved in the play range, not the filter.
                self.fad = self.play_start;
                self.stop_rw();
            } else {
                self.playing = false;
                self.status = 1;
                self.raise(PEND);
            }
        }
    }
    fn play_end(&self) -> u32 {
        // ST-162 §5.5 / §7.2.6: retain host settings across tray changes,
        // but bound their effective end to the currently inserted disc.
        self.media
            .as_ref()
            .map_or(self.end, |m| self.end.min(m.leadout))
    }
    fn used(&self) -> usize {
        self.partitions.iter().map(Vec::len).sum::<usize>()
            + usize::from(self.directory_read.is_some())
            + self
                .transfer
                .borrow()
                .as_ref()
                .and_then(|t| t.put)
                .map_or(0, |(_, n, _)| n)
    }
    fn new_sector(&mut self, fad: u32, raw: [u8; RAW_SECTOR]) -> Sector {
        let id = self.next_sector_id;
        self.next_sector_id = self.next_sector_id.wrapping_add(1);
        Sector { id, fad, raw }
    }
    fn copy_sector(&mut self) {
        let mut job = self.copying.take().unwrap();
        let id = job.sectors.pop_front().unwrap();
        let source = self.partitions[job.source].iter().position(|s| s.id == id);
        let target = source.map_or(255, |at| {
            self.route_target(&self.partitions[job.source][at], job.destination)
        });
        if target == 255 || (!job.moving && self.used() >= POOL) {
            self.copy_error = 1;
            self.raise(ECPY);
            return;
        }
        let at = source.unwrap();
        let sector = if job.moving {
            self.partitions[job.source].remove(at)
        } else {
            let sector = &self.partitions[job.source][at];
            self.new_sector(sector.fad, sector.raw)
        };
        self.partitions[target as usize].push(sector);
        if job.sectors.is_empty() {
            self.copy_error = 0;
            self.raise(ECPY);
        } else {
            job.clocks = COPY_CLOCKS;
            self.copying = Some(job);
        }
    }
    fn route(&mut self, sector: Sector) {
        let mut selector = self.connection;
        if let Some(r) = &self.file_read {
            selector = r.selector;
        }
        self.last = self.route_from(sector, selector);
    }
    fn route_from(&mut self, sector: Sector, selector: u8) -> u8 {
        let target = self.route_target(&sector, selector);
        if let Some(partition) = self.partitions.get_mut(target as usize) {
            partition.push(sector);
        }
        target
    }
    fn route_target(&self, sector: &Sector, mut selector: u8) -> u8 {
        for _ in 0..SELECTORS {
            let Some(f) = self.filters.get(selector as usize) else {
                return 255;
            };
            let sub = if sector.raw[15] == 2 {
                sector.raw[16..20].try_into().unwrap()
            } else {
                [0; 4]
            };
            let matched = f.accepts(sector.fad, sub);
            if matched {
                return f.yes;
            }
            selector = f.no;
        }
        255 // finite cyclic selector networks drop rather than hang host
    }
    fn audio_source(&self) -> Option<(&Media, &Track)> {
        let media = self.media.as_ref()?;
        if !self.enabled
            || (!self.playing && !self.scan.is_some_and(|(_, audible)| audible))
            || self.seeking != 0
            || self.buffer_paused
        {
            return None;
        }
        let track = media
            .track(self.fad)
            .filter(|t| t.mode == TrackMode::Audio)?;
        Some((media, track))
    }

    /// audio_source() requires an Audio track. Media metadata is immutable
    /// between serialized host replacement operations with canonical Sound.
    #[cfg(any(test, feature = "sound-worker"))]
    pub(crate) fn sound_can_receive_cd_audio(&self) -> bool {
        self.media.as_ref().is_some_and(|media| {
            media
                .tracks()
                .iter()
                .any(|track| track.mode == TrackMode::Audio)
        })
    }
    /// Ordinary forward reads can only move within their active range,
    /// stop, or repeat at its start. Directory jobs and scan are separate
    /// pickup drivers. Main continues to execute every clock and disk event.
    #[cfg(any(test, feature = "sound-worker"))]
    fn sound_data_play_range(&self) -> bool {
        if !self.playing
            || self.scan.is_some()
            || self.authentication.is_some()
            || self.directory_read.is_some()
            || self.rw_active
            || !self.rw.is_idle()
        {
            return false;
        }
        let end = self.play_end();
        self.fad >= self.play_start
            && self.fad < end
            && self.media.as_ref().is_some_and(|media| {
                !media.tracks().iter().any(|track| {
                    track.mode == TrackMode::Audio
                        && track.index0 < end
                        && self.play_start < track.end
                })
            })
    }

    #[cfg(any(test, feature = "sound-worker"))]
    pub(crate) fn sound_source_deadline(
        &self,
        strict_inputs: bool,
        independent_queries: bool,
    ) -> u32 {
        // Media is immutable between canonical, serialized host replacements.
        // audio_source() requires an Audio track even for audible scanning.
        if self.active() && (strict_inputs || self.sound_can_receive_cd_audio()) {
            let independent_command = independent_queries
                && !strict_inputs
                && self
                    .pending
                    .is_some_and(|(command, _)| self.sound_neutral_query(command));
            if !strict_inputs && self.sound_data_play_range() {
                // Keep the first command that could redirect the pickup, even
                // when it was already pending before Sound acquired this range.
                return self.pending.map_or(u32::MAX, |(_, remaining)| {
                    if independent_command {
                        u32::MAX
                    } else {
                        remaining.saturating_sub(self.quiet_clocks.map_or(0, |quiet| quiet.elapsed))
                    }
                });
            }
            if independent_command {
                // This command's completion is irrelevant to silent CD-DA.
                // Retain every drive/report, seek, copy, R-W and other deadline.
                // The main CD scheduler always uses command_deadline unchanged.
                return self
                    .phase_deadline(
                        self.non_command_deadline(u32::MAX),
                        75 * u64::from(self.drive_speed()),
                    )
                    .saturating_sub(self.quiet_clocks.map_or(0, |quiet| quiet.elapsed));
            }
            self.clocks_to_event()
        } else {
            u32::MAX
        }
    }

    #[cfg(any(test, feature = "sound-worker"))]
    fn sound_neutral_query(&self, command: [u16; 4]) -> bool {
        #[cfg(any(test, feature = "kernel-experiment"))]
        let data_commands = self.sound_data_commands;
        #[cfg(not(any(test, feature = "kernel-experiment")))]
        let data_commands = true;
        // Status, selector reports, GET and DELETE affect only responses,
        // buffer/FIFO data and the CD IRQ. A freed buffer can resume the
        // drive only at its existing next event, which still bounds Sound.
        matches!(command[0] >> 8, 0x00 | 0x51)
            || (data_commands && Self::sound_neutral_data_command(command))
    }

    #[cfg(any(test, feature = "sound-worker"))]
    fn sound_neutral_data_command(command: [u16; 4]) -> bool {
        matches!(command[0] >> 8, 0x50 | 0x52 | 0x53 | 0x61 | 0x62)
    }

    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) fn sound_neutral_data_due_within(&self, clocks: u32) -> bool {
        self.sound_data_commands
            && self.enabled
            && self.pending.is_some_and(|(command, remaining)| {
                Self::sound_neutral_data_command(command)
                    && remaining.saturating_sub(self.quiet_clocks.map_or(0, |quiet| quiet.elapsed))
                        <= clocks
            })
    }

    #[cfg(any(test, feature = "sound-worker"))]
    pub(crate) fn sound_independent_query_access(&self, address: u32, write: Option<u32>) -> bool {
        let offset = address.wrapping_sub(REGISTERS);
        if write.is_none() {
            // CR4 releases only the response latch; FIFO reads only its cursor.
            return data_port(address) || matches!(offset, 8 | 12 | 0x18 | 0x1C | 0x20 | 0x24);
        }
        // IRQ controls and request parameters do not start a command. CR4 is
        // independent only for proven commands, using the live request.
        matches!(offset, 8 | 12 | 0x18 | 0x1C | 0x20)
            || (offset == 0x24 && self.sound_neutral_query(self.request))
    }

    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) fn sound_neutral_query_due_within(&self, clocks: u32) -> bool {
        self.enabled
            && self.pending.is_some_and(|(command, n)| {
                n.saturating_sub(self.quiet_clocks.map_or(0, |quiet| quiet.elapsed)) <= clocks
                    && self.sound_neutral_query(command)
            })
    }

    /// Audio is constant zero until a CD event or a guest CD register access.
    pub(crate) fn audio_quiet(&self) -> bool {
        self.audio_source().is_none()
    }

    /// External SCSP input: signed stereo, 588 frames per Red Book sector.
    pub fn audio_sample(&mut self) -> [i16; 2] {
        self.audio_capture().unwrap_or([0; 2])
    }

    /// `audio_sample` of an audio source; without one nothing changes.
    pub(crate) fn audio_capture(&mut self) -> Option<[i16; 2]> {
        let scanning = self.scan.is_some();
        let (media, track) = self.audio_source()?;
        let preemphasis = track.control & 1 != 0;
        let Ok(raw) = media.raw_sector(self.fad) else {
            self.status = 9;
            self.playing = false;
            self.edge();
            return Some([0; 2]);
        };
        let i = self.audio_index * 4;
        // CDRWIN BINARY audio is little endian signed PCM, not SH-2 bus order.
        let sample = [
            i16::from_le_bytes([raw[i], raw[i + 1]]),
            i16::from_le_bytes([raw[i + 2], raw[i + 3]]),
        ];
        let sample = if preemphasis {
            self.deemphasis.sample(sample)
        } else {
            self.deemphasis = crate::cd_audio::Deemphasis::default();
            sample
        };
        let sample = if scanning {
            // -12 dB is two binary amplitude halvings (ST-162 §8.2.2).
            sample.map(|s| s / 4)
        } else {
            sample
        };
        self.audio_index += 1;
        if self.audio_index == 588 {
            self.audio_index = 0;
            if !scanning {
                self.edge();
                self.fad += 1;
                self.finish_play();
            }
        }
        Some(sample)
    }
    fn range(&self, partition: usize, start: u16, count: u16) -> Option<(usize, usize)> {
        let n = self.partitions.get(partition)?.len();
        let start = if start == 0xFFFF {
            n.checked_sub(1)?
        } else {
            usize::from(start)
        };
        let count = if count == 0xFFFF {
            n.checked_sub(start)?
        } else {
            usize::from(count)
        };
        if start >= n || count == 0 || count > n - start {
            None
        } else {
            Some((start, count))
        }
    }
    fn data<'a>(&self, s: &'a Sector) -> &'a [u8] {
        match self.get_length {
            2352 => &s.raw,
            2340 => &s.raw[12..],
            2336 => &s.raw[16..],
            _ => {
                if s.raw[15] != 1 {
                    &s.raw[24..if s.raw[18] & 0x20 != 0 { 2348 } else { 2072 }]
                } else {
                    &s.raw[16..2064]
                }
            }
        }
    }
    fn begin_get(
        &mut self,
        bytes: Vec<u8>,
        delete: Option<(usize, Vec<u64>)>,
        kind: TransferKind,
    ) -> bool {
        if self.transfer.borrow().is_some() {
            return false;
        }
        *self.transfer.get_mut() = Some(Transfer {
            bytes,
            position: 0,
            put: None,
            delete,
            kind,
            rw: None,
        });
        let mut r = self.response.get();
        r[0] |= 0x4000;
        self.response.set(r);
        self.raise(DRDY);
        true
    }
    fn position(&self, field: u32, current: u32) -> Option<u32> {
        if field == 0xFF_FFFF {
            Some(current)
        } else if field & 0x80_0000 != 0 {
            Some(field & 0x7F_FFFF)
        } else if field == 0 {
            Some(150)
        } else {
            let track = (field >> 8) as u8;
            self.media
                .as_ref()?
                .tracks
                .iter()
                .find(|t| t.number == track)
                .and_then(|t| t.index(field as u8))
        }
    }
    fn play(&mut self, c: [u16; 4]) -> bool {
        let field1 = (u32::from(c[0] & 255) << 16) | u32::from(c[1]);
        let field2 = (u32::from(c[2] & 255) << 16) | u32::from(c[3]);
        let Some(m) = &self.media else {
            return false;
        };
        let Some(start) = self.position(field1, self.pause_position()) else {
            return false;
        };
        let end = if field2 == 0xFF_FFFF {
            self.end
        } else if field2 & 0x80_0000 != 0 {
            start.saturating_add(field2 & 0x7F_FFFF)
        } else if field2 == 0 {
            m.leadout
        } else {
            // A track/index end plays through that index. Games end a track
            // with index 99, which names its last index (reference CD
            // blocks: Mednafen/Beetle Saturn ends once the position passes
            // the end pair; Ymir clamps the index and takes its last frame).
            let Some(end) = m.index_end((field2 >> 8) as u8, field2 as u8) else {
                return false;
            };
            end
        };
        if start < 150
            || (field1 != 0xFF_FFFF && start >= end.min(m.leadout))
            || (field2 != 0xFF_FFFF && end > m.leadout)
        {
            return false;
        }
        let repeat = if c[2] >> 8 & 0x7F == 0x7F {
            self.repeat
        } else {
            (c[2] >> 8 & 15) as u8
        };
        // ST-162 §8.2.2 play mode bit7 leaves the pickup where it is. A
        // drive already reading sectors only takes the new range and repeat
        // count; it neither seeks back nor rereads buffered sectors (reference
        // CD block: Mednafen/Beetle Saturn `StartSeek` no_pickup_change). Games
        // extend a running read this way while consuming its sectors.
        if c[2] & 0x8000 != 0 && self.playing && self.seeking == 0 && self.scan.is_none() {
            if self.rw_active {
                self.rw.set_end(end);
            }
            if field1 != 0xFF_FFFF {
                self.play_start = start;
            }
            self.end = end;
            self.repeat = repeat;
            self.repeats = 0;
            return true;
        }
        self.software_tray_open = false;
        self.scan = None;
        self.buffer_paused = false;
        self.pause_clocks = 0;
        let from_home = self.at_home;
        let continuing = field1 == 0xFF_FFFF && self.rw_active && !from_home;
        if continuing {
            self.rw.set_end(end);
        } else {
            self.stop_rw();
        }
        self.at_home = false;
        if (field1 != 0xFF_FFFF && start != self.play_start)
            || end != self.end
            || repeat != self.repeat
        {
            self.repeats = 0;
        }
        self.fad = start;
        self.end = end;
        // ST-162 §8.2.2: an unchanged start cancels pause without
        // replaying the current sector or restarting the loop range.
        if field1 != 0xFF_FFFF {
            self.play_start = start;
        }
        if field1 != 0xFF_FFFF || from_home {
            self.audio_index = 0;
            self.deemphasis = crate::cd_audio::Deemphasis::default();
        }
        // ST-162 §4.2 p.37: canceling pause outside either retained
        // range bound stays paused; it must not read or repeat a sector.
        self.playing = (self.play_start..self.play_end()).contains(&start);
        if !self.playing {
            self.raise(PEND);
        }
        self.retry_attempts = 0;
        self.seeking = if !self.playing || (field1 == 0xFF_FFFF && !from_home) {
            0
        } else {
            if self.init_flags & 2 != 0
                && self
                    .media
                    .as_ref()
                    .and_then(|m| m.track(start))
                    .is_some_and(|t| t.mode == TrackMode::Audio)
            {
                crate::cd_rw::PREROLL + SEEK_CLOCKS
            } else {
                SEEK_CLOCKS
            }
        };
        if self.init_flags & 2 != 0 && self.seeking > crate::cd_rw::PREROLL {
            self.rw.prepare(start, self.seeking - crate::cd_rw::PREROLL);
        }
        self.status = if self.seeking != 0 {
            4
        } else if self.playing {
            3
        } else {
            1
        };
        self.repeat = repeat;
        true
    }
    fn wait(&self) -> bool {
        let mut r = self.response.get();
        r[0] |= 0x8000;
        self.response.set(r);
        true
    }
    fn execute(&mut self, c: [u16; 4]) -> bool {
        self.report(false);
        let command = (c[0] >> 8) as u8;
        let software_reset = command == 4 && c[0] & 0x81 == 1;
        // ST-162 §3.2 table3.6: ESEL/EHST/ECPY/EFLS are independent
        // engines. DATATRNS is shared by the commands that actually use it;
        // an active host transfer must not block drive/selector/query commands.
        let transfer = self.transfer.borrow();
        let transfer_busy = transfer.as_ref().is_some_and(|t| {
            matches!(command, 0x02 | 0x20 | 0x61 | 0x63 | 0x64 | 0x73)
                || (t.kind.is_sector_io() && command == 0x62)
        });
        drop(transfer);
        if !software_reset
            && (transfer_busy || (self.copying.is_some() && matches!(command, 0x65 | 0x66)))
        {
            return self.wait();
        }
        let field1 = (u32::from(c[0] & 255) << 16) | u32::from(c[1]);
        let field2 = (u32::from(c[2] & 255) << 16) | u32::from(c[3]);
        let selector = (c[2] >> 8) as usize;
        let response = |this: &Self, a: u16, b: u16, d: u16| {
            let mut r = this.response.get();
            r[1] = a;
            r[2] = b;
            r[3] = d;
            this.response.set(r);
        };
        let transfer_size = |this: &Self, words: u32, flags: u16| {
            // Transfer-size responses use CR1's low byte for the high count,
            // not the CD report's data/repeat flags.
            let status = this.response.get()[0] & 0xFF00;
            this.response.set([
                status | ((words >> 16) as u16 & 255),
                words as u16,
                0,
                flags,
            ]);
        };
        // ST-162 §8.2.1 functions1.5/1.6: TOC/session wait for a closed
        // drive and recognized disc. File reads and authentication also
        // wait while the manual cover is open or the TOC is being read.
        if (matches!(command, 0x02 | 0x03)
            && (self.tray_open() || self.recognition.is_some() || self.media.is_none()))
            || ((self.cover_open || self.recognition.is_some())
                && matches!(command, 0x70 | 0x71 | 0x74 | 0xE0))
        {
            return self.wait();
        }
        match command {
            0x00 => (),
            0x01 => response(self, 0x0002, 0, 0),
            0x02 => {
                let Some(m) = &self.media else {
                    return false;
                };
                let toc = m.toc();
                transfer_size(self, 204, 0);
                return self.begin_get(toc, None, TransferKind::Drive);
            }
            0x03 => {
                let Some(m) = &self.media else {
                    return false;
                };
                let value = match c[0] & 255 {
                    0 => 0x0100_0000 | m.leadout,
                    // Session location is the first track's logical offset;
                    // the host adds the 150-frame FAD bias exactly once.
                    1 => 0x0100_0000 | (m.tracks[0].start - 150),
                    _ => 0xFFFF_FFFF,
                };
                response(self, 0, (value >> 16) as u16, value as u16);
                let mut r = self.response.get();
                r[0] &= 0xFF00;
                self.response.set(r);
            }
            0x04 | 0x10..=0x12 => {
                if !self.execute_drive(c, software_reset) {
                    return false;
                }
                self.report(false);
            }
            0x05 => {
                if !self.cover_open {
                    self.stop_pickup();
                    self.software_tray_open = true;
                    self.raise(DCHG | EFLS);
                }
                self.deferred_drive = None;
                self.status = 6;
                self.report(false);
            }
            0x06 => {
                let Some(t) = self.transfer.get_mut().take() else {
                    let mut r = self.response.get();
                    r[0] = (r[0] & 0xFF00) | 255;
                    r[1] = 0xFFFF;
                    r[2] = 0;
                    r[3] = 0;
                    self.response.set(r);
                    return true;
                };
                // ST-162 §8.2.1 function1.10, transfer-count table: every
                // interrupted GET reports more CD-side than host-side words;
                // PUT reports exactly the host count. Model one offered FIFO
                // word for all GET classes, bounded by the accepted payload.
                // This accounting never advances the host cursor or consumes
                // a byte from a subsequent transfer.
                let words = (t.position / 2 + usize::from(t.put.is_none())).min(t.bytes.len() / 2);
                if let Some(sequence) = t.rw {
                    self.rw.end(sequence);
                }
                if let Some((partition, ids)) = t.delete {
                    // Another engine may move/remove earlier sectors while
                    // DATATRNS is active. Never delete a shifted neighbour.
                    self.partitions[partition].retain(|s| !ids.contains(&s.id));
                }
                if let Some((selector, count, length)) = t.put {
                    // ST-162 §8.2.7 function7.5: all reserved sectors are
                    // written even when the host ends early. Untransferred
                    // bytes are unspecified; this model deterministically
                    // retains the zero initialization of the reservation.
                    for n in 0..count {
                        let mut raw = [0; RAW_SECTOR];
                        raw[15] = 0;
                        let offset = if length == 2048 {
                            24
                        } else {
                            RAW_SECTOR - length
                        };
                        raw[offset..offset + length]
                            .copy_from_slice(&t.bytes[n * length..(n + 1) * length]);
                        // Host writes enter the selected filter, just like
                        // CD/copy input; they do not bypass its connectors.
                        let sector = self.new_sector(0, raw);
                        self.route_from(sector, selector as u8);
                    }
                }
                self.hirq.set(self.hirq.get() & !DRDY);
                if t.kind.is_sector_io() {
                    self.raise(EHST);
                }
                let mut r = self.response.get();
                r[0] = (r[0] & 0xFF00) | ((words >> 16) as u16 & 255);
                r[1] = words as u16;
                self.response.set(r);
            }
            0x20 => {
                if c[0] & 255 == 1 {
                    let Some((sequence, flags)) = self.rw.front() else {
                        return self.wait();
                    };
                    transfer_size(self, 12, flags);
                    if !self.begin_get(vec![0; 24], None, TransferKind::Drive) {
                        return false;
                    }
                    self.transfer.get_mut().as_mut().unwrap().rw = Some(sequence);
                    return true;
                }
                if c[0] & 255 != 0 {
                    return false;
                }
                // §4.3 allows Q in every drive state, including OPEN/NODISC.
                // §7.2.5 applies report validity to Q too. Invalid ADR=FF has
                // no meaningful position; preserve the fixed separator byte.
                let mut bytes = vec![0xFF; 10];
                bytes[6] = 0;
                if !self.invalid_report()
                    && let Some((ctrl, track, index, relative)) = self.track_report()
                {
                    bytes[..3].copy_from_slice(&[ctrl, track, index]);
                    bytes[3..6].copy_from_slice(&relative.to_be_bytes()[1..]);
                    bytes[7..10].copy_from_slice(&self.fad.to_be_bytes()[1..]);
                }
                transfer_size(self, 5, 0);
                return self.begin_get(bytes, None, TransferKind::Drive);
            }
            0x30 => {
                // ST-162 §5.3 table5.1: a filter input has one source;
                // true outputs alone permit multiple sources per partition.
                if selector != 255
                    && (selector >= SELECTORS
                        || self.filters.iter().any(|f| usize::from(f.no) == selector))
                {
                    return false;
                }
                self.connection = selector as u8;
                self.raise(ESEL);
            }
            0x31 => response(self, 0, u16::from(self.connection) << 8, 0),
            0x32 => response(self, 0, u16::from(self.last) << 8, 0),
            0x40..=0x47 => {
                if command == 0x46 {
                    let yes = usize::from(c[1] >> 8);
                    let no = usize::from(c[1] as u8);
                    let valid = |n| n < SELECTORS || n == 255;
                    // Validate the entire command before either connection
                    // changes. Unselected bytes have no effect, even if invalid.
                    if (c[0] & 1 != 0 && !valid(yes))
                        || (c[0] & 2 != 0
                            && (!valid(no)
                                || (no != 255
                                    && (usize::from(self.connection) == no
                                        || self.filters.iter().enumerate().any(|(i, f)| {
                                            i != selector && usize::from(f.no) == no
                                        })))))
                    {
                        return false;
                    }
                }
                let Some(f) = self.filters.get_mut(selector) else {
                    return false;
                };
                match command {
                    0x40 => {
                        f.start = field1;
                        f.count = field2;
                        self.raise(ESEL);
                    }
                    0x41 => {
                        let (start, count) = (f.start, f.count);
                        let mut r = self.response.get();
                        r[0] |= (start >> 16) as u16 & 255;
                        r[1] = start as u16;
                        r[2] = (count >> 16) as u16 & 255;
                        r[3] = count as u16;
                        self.response.set(r);
                    }
                    0x42 => {
                        f.subheader = [c[2] as u8, c[0] as u8, (c[3] >> 8) as u8, c[3] as u8];
                        f.mask = [(c[1] >> 8) as u8, c[1] as u8];
                        self.raise(ESEL);
                    }
                    0x43 => {
                        let (s, m) = (f.subheader, f.mask);
                        let mut r = self.response.get();
                        r[0] = (r[0] & 0xFF00) | u16::from(s[1]);
                        r[1] = u16::from(m[0]) << 8 | u16::from(m[1]);
                        r[2] = u16::from(s[0]);
                        r[3] = u16::from(s[2]) << 8 | u16::from(s[3]);
                        self.response.set(r);
                    }
                    0x44 => {
                        if c[0] & 0x80 != 0 {
                            let (yes, no) = (f.yes, f.no);
                            *f = Filter::reset(selector);
                            f.yes = yes;
                            f.no = no;
                        } else {
                            f.mode = c[0] as u8 & 0x5F;
                        }
                        self.raise(ESEL);
                    }
                    0x45 => {
                        let mode = f.mode;
                        let mut r = self.response.get();
                        r[0] |= u16::from(mode);
                        self.response.set(r);
                    }
                    0x46 => {
                        if c[0] & 1 != 0 {
                            f.yes = (c[1] >> 8) as u8;
                        }
                        if c[0] & 2 != 0 {
                            f.no = c[1] as u8;
                        }
                        self.raise(ESEL);
                    }
                    _ => {
                        let (yes, no) = (f.yes, f.no);
                        response(self, u16::from(yes) << 8 | u16::from(no), 0, 0);
                    }
                }
            }
            0x48 => {
                if c[0] & 255 == 0 {
                    if selector >= SELECTORS {
                        return false;
                    }
                    self.partitions[selector].clear();
                } else {
                    for i in 0..SELECTORS {
                        if c[0] & 1 != 0 {
                            self.partitions[i].clear();
                        }
                        if c[0] & 4 != 0 {
                            let (yes, no) = (self.filters[i].yes, self.filters[i].no);
                            self.filters[i] = Filter::reset(i);
                            self.filters[i].yes = yes;
                            self.filters[i].no = no;
                        }
                        if c[0] & 16 != 0 {
                            self.filters[i].yes = i as u8;
                        }
                        if c[0] & 32 != 0 {
                            self.filters[i].no = 255;
                        }
                    }
                    if c[0] & 8 != 0 {
                        self.connection = 255;
                    }
                }
                self.raise(ESEL);
            }
            0x50 => response(self, (POOL - self.used()) as u16, 0x1800, POOL as u16),
            0x51 => {
                let Some(p) = self.partitions.get(selector) else {
                    return false;
                };
                response(self, 0, 0, p.len() as u16);
            }
            0x52 | 0x61..=0x63 | 0x65..=0x66 => {
                if selector >= SELECTORS {
                    return false;
                }
                let Some((start, count)) = self.range(selector, c[1], c[3]) else {
                    return self.wait();
                };
                match command {
                    0x52 => {
                        self.actual_size = self.partitions[selector][start..start + count]
                            .iter()
                            .map(|s| self.data(s).len() as u32 / 2)
                            .sum();
                        self.raise(ESEL);
                    }
                    0x61 | 0x63 => {
                        let sectors = &self.partitions[selector][start..start + count];
                        let bytes = sectors
                            .iter()
                            .flat_map(|s| self.data(s).iter().copied())
                            .collect();
                        let delete = (command == 0x63)
                            .then(|| (selector, sectors.iter().map(|s| s.id).collect()));
                        let kind = if sectors.iter().any(Sector::is_disc_derived) {
                            TransferKind::DiscSectors
                        } else {
                            TransferKind::HostSectors
                        };
                        return self.begin_get(bytes, delete, kind);
                    }
                    0x62 => {
                        self.partitions[selector].drain(start..start + count);
                        self.raise(EHST);
                    }
                    0x65 | 0x66 => {
                        let destination = (c[0] & 255) as usize;
                        if destination >= SELECTORS {
                            return false;
                        }
                        if command == 0x65 && self.used() + count > POOL {
                            return self.wait();
                        }
                        let sectors = &self.partitions[selector][start..start + count];
                        self.copying = Some(SelectorTransfer {
                            source: selector,
                            sectors: sectors.iter().map(|s| s.id).collect(),
                            destination: destination as u8,
                            moving: command == 0x66,
                            uses_disc_sectors: sectors.iter().any(Sector::is_disc_derived),
                            clocks: COPY_CLOCKS,
                        });
                        self.copy_error = 255;
                    }
                    _ => unreachable!(),
                }
            }
            0x53 => {
                let mut r = [self.response.get()[0] & 0xFF00, 0, 0, 0];
                r[0] = (r[0] & 0xFF00) | ((self.actual_size >> 16) as u16 & 255);
                r[1] = self.actual_size as u16;
                self.response.set(r);
            }
            0x54 => {
                let Some(p) = self.partitions.get(selector) else {
                    return false;
                };
                let index = if c[1] == 0xFFFF {
                    p.len().saturating_sub(1)
                } else {
                    c[1] as usize
                };
                let Some(s) = p.get(index) else {
                    return self.wait();
                };
                let sub = if s.raw[15] == 2 {
                    s.raw[16..20].try_into().unwrap()
                } else {
                    [0; 4]
                };
                let mut r = self.response.get();
                r[0] = (r[0] & 0xFF00) | ((s.fad >> 16) as u16 & 255);
                r[1] = s.fad as u16;
                r[2] = u16::from(sub[0]) << 8 | u16::from(sub[1]);
                r[3] = u16::from(sub[2]) << 8 | u16::from(sub[3]);
                self.response.set(r);
            }
            0x55 => {
                let Some(p) = self.partitions.get(selector) else {
                    return false;
                };
                self.search = p
                    .iter()
                    .enumerate()
                    .skip(c[1] as usize)
                    .find(|(_, s)| s.fad >= field2)
                    .map_or(SectorSearch::NO_MATCH, |(i, s)| SectorSearch {
                        words: [i as u16, (s.fad >> 16) as u16, s.fad as u16],
                        matched_sector: Some((selector, s.id)),
                    });
                self.raise(ESEL);
            }
            0x56 => {
                let [index, fad_hi, fad_lo] = self.search.words;
                response(self, index, fad_hi, fad_lo);
            }
            0x60 => {
                let sizes = [2048, 2336, 2340, 2352];
                let a = c[0] & 255;
                let b = c[1] >> 8;
                if a != 255 && a > 3 || b != 255 && b > 3 {
                    return false;
                }
                if a != 255 {
                    self.get_length = sizes[a as usize];
                }
                if b != 255 {
                    self.put_length = sizes[b as usize];
                }
                self.raise(ESEL);
            }
            0x64 => {
                let n = usize::from(c[3]);
                if selector >= SELECTORS || n == 0 || n > POOL {
                    return false;
                }
                if n > POOL - self.used() {
                    return self.wait();
                }
                *self.transfer.get_mut() = Some(Transfer {
                    bytes: vec![0; n * self.put_length],
                    position: 0,
                    put: Some((selector, n, self.put_length)),
                    delete: None,
                    kind: TransferKind::HostSectors,
                    rw: None,
                });
                self.raise(DRDY);
                let mut r = self.response.get();
                r[0] |= 0x4000;
                self.response.set(r);
            }
            0x67 => {
                let mut r = self.response.get();
                r[0] = (r[0] & 0xFF00) | self.copy_error;
                self.response.set(r);
            }
            0x70 | 0x71 => {
                if selector >= SELECTORS || self.media.is_none() || self.tray_open() {
                    return false;
                }
                if self.directory_read.is_some() {
                    return self.wait();
                }
                let id = if command == 0x70 { field2 } else { 0 };
                let first = if command == 0x70 || field2 == 0xFF_FFFF {
                    2
                } else {
                    field2.max(2)
                };
                let extent = if id == 0xFF_FFFF {
                    None
                } else {
                    let Some(file) = self.files.iter().find(|f| f.id == id && f.is_directory)
                    else {
                        return false;
                    };
                    Some(file.clone())
                };
                // Clearing the work partition can free a sector, but a full
                // pool owned by other selectors/host reservations returns WAIT
                // without changing either table or selector settings.
                if self.used() - self.partitions[selector].len() >= POOL {
                    return self.wait();
                }
                let next = extent.as_ref().map_or(166, |f| f.fad);
                let count = extent.as_ref().map_or(1, |f| f.size.div_ceil(2048));
                // Directory access interrupts PLAY even during pre-roll, when
                // acquisition is prepared but rw_active is still false.
                self.stop_rw();
                self.prepare_file_filter(selector, next, count, None);
                self.directory_read = Some(DirectoryRead {
                    selector,
                    extent,
                    volume_end: self.volume_end,
                    primary: None,
                    next,
                    first,
                    fid: 0,
                    files: Vec::new(),
                });
                self.files.clear();
                self.directory = None;
                self.file_read = None;
                self.scan = None;
                self.buffer_paused = false;
                self.fad = next;
                self.at_home = false;
                self.audio_index = 0;
                self.deemphasis = crate::cd_audio::Deemphasis::default();
                self.play_start = self.media.as_ref().unwrap().tracks[0].start;
                self.end = self.media.as_ref().unwrap().leadout;
                self.repeat = 0;
                self.repeats = 0;
                self.phase = 0;
                self.seeking = SEEK_CLOCKS;
                self.playing = true;
                self.retry_attempts = 0;
                self.status = 4;
            }
            0x72 => {
                if self.directory.is_none() {
                    return false;
                }
                let first = self.files.get(2).map_or(2, |f| f.id);
                response(
                    self,
                    self.files.len().saturating_sub(2) as u16,
                    0x0100 | (first >> 16) as u16,
                    first as u16,
                );
            }
            0x73 => {
                let fid = field2;
                let selected: Vec<_> = if fid == 0xFF_FFFF {
                    self.files.clone()
                } else {
                    self.files.iter().filter(|f| f.id == fid).cloned().collect()
                };
                if selected.is_empty() {
                    return false;
                }
                let mut bytes = Vec::new();
                for f in selected {
                    bytes.extend(f.fad.to_be_bytes());
                    bytes.extend(f.size.to_be_bytes());
                    bytes.extend([f.unit, f.gap, f.number, f.flags]);
                }
                transfer_size(self, (bytes.len() / 2) as u32, 0);
                return self.begin_get(bytes, None, TransferKind::Drive);
            }
            0x74 => {
                let Some(f) = self
                    .files
                    .iter()
                    .find(|f| f.id == field2 && !f.is_directory)
                else {
                    return false;
                };
                if selector >= SELECTORS {
                    return false;
                }
                let Some(start) = f.sector(field1) else {
                    return false;
                };
                let Some(end) = f
                    .size
                    .div_ceil(2048)
                    .checked_sub(1)
                    .and_then(|last| f.sector(last))
                    .and_then(|last| last.checked_add(1))
                else {
                    return false;
                };
                if start >= end {
                    return false;
                }
                let file = f.clone();
                // ReadFile interrupts PLAY even while pre-roll acquisition is
                // prepared and rw_active has not become true yet.
                self.stop_rw();
                self.prepare_file_filter(selector, start, end - start, Some(file.number));
                self.file_read = Some(FileRead {
                    file,
                    logical_sector: field1,
                    selector: selector as u8,
                });
                self.fad = start;
                self.at_home = false;
                self.end = end;
                self.play_start = start;
                self.playing = true;
                self.retry_attempts = 0;
                self.status = 3;
            }
            0x75 => {
                self.stop_rw();
                self.finish_directory(false);
                self.fad = self.pause_position();
                self.at_home = false;
                self.seeking = 0;
                self.scan = None;
                self.retry_attempts = 0;
                self.file_read = None;
                self.playing = false;
                if !matches!(self.status, 0 | 6 | 7) {
                    self.status = 1;
                }
                self.raise(EFLS);
            }
            0xE0 => {
                // Stock disc authentication only; no MPEG cartridge is modeled.
                if c[0] & 255 != 0 || c[1] != 0 || self.tray_open() {
                    return false;
                }
                let Some(media) = &self.media else {
                    return false;
                };
                if self.authentication.is_some() {
                    return self.wait();
                }
                // Ordinary image formats do not retain the physical security
                // ring. This functional media policy recognizes the Saturn
                // system identifier, not a game name or firmware instruction.
                let result = if media.tracks[0].mode == TrackMode::Audio {
                    1
                } else if media
                    .cooked_sector(media.tracks[0].start)
                    .is_ok_and(|sector| sector.starts_with(b"SEGA SEGASATURN "))
                {
                    4
                } else {
                    2
                };
                self.stop_rw();
                self.finish_directory(false);
                self.file_read = None;
                self.playing = false;
                self.scan = None;
                self.seeking = 0;
                self.buffer_paused = false;
                self.at_home = false;
                self.authenticated = 0;
                // Two 75 Hz frames are a bounded model latency, not a measured
                // security-ring seek. Completion is separate from CMOK.
                self.authentication = Some((AUTH_CLOCKS, result));
                self.status = 0;
                self.report(false);
            }
            0xE1 => {
                if c[0] & 255 != 0 || c[1] != 0 {
                    return false;
                }
                let status = self.response.get()[0] & 0xFF00;
                self.response.set([status, self.authenticated, 0, 0]);
            }
            _ => return false,
        }
        true
    }
    // Apply a drive command without touching the command response registers.
    // Recognition can replay the deferred command while a response is latched.
    fn execute_drive(&mut self, c: [u16; 4], software_reset: bool) -> bool {
        let command = c[0] >> 8;
        let flags = c[0] as u8;
        let ecc = (c[3] >> 8) as u8;
        let retry = c[3] as u8;
        // A software reset ignores the other initialization arguments.
        if (command == 0x04
            && !software_reset
            && (!matches!(ecc, 0..=5 | 0x80 | 0xFF)
                || !matches!(retry, 0..=15 | 0x40..=0x4F | 0x80 | 0xFF)))
            || (command == 0x12 && flags > 1)
        {
            return false;
        }
        // ST-162 §4.1: the latest drive command waits for the manual cover
        // to close and the TOC to be read. Soft reset runs independently.
        if !software_reset && (self.cover_open || self.recognition.is_some()) {
            self.deferred_drive = Some(c);
            self.status = 0;
            return true;
        }
        match command {
            0x04 => {
                if software_reset {
                    self.init_flags = 0;
                    self.ecc = 0;
                    self.retry = 0;
                    self.standby_seconds = 180;
                } else {
                    if flags & 0x80 == 0 {
                        self.init_flags = flags & 0x1E;
                    }
                    if ecc != 0xFF {
                        self.ecc = ecc;
                    }
                    if retry != 0xFF {
                        self.retry = retry;
                    }
                }
                if !software_reset && c[1] != 0xFFFF {
                    self.standby_seconds = if c[1] == 0 { 180 } else { c[1] };
                }
                self.pause_clocks = 0;
                self.stop_rw();
                self.fad = self.pause_position();
                self.at_home = false;
                self.software_tray_open = false;
                self.scan = None;
                self.buffer_paused = false;
                self.playing = false;
                self.deferred_drive = None;
                self.seeking = 0;
                self.authentication = None;
                self.audio_index = 0;
                self.deemphasis = crate::cd_audio::Deemphasis::default();
                self.finish_directory(false);
                self.file_read = None;
                self.retry_attempts = 0;
                self.speed = if self.init_flags & 0x10 != 0 { 1 } else { 2 };
                if software_reset {
                    self.rw = crate::cd_rw::Decoder::default();
                    self.filters = std::array::from_fn(Filter::reset);
                    for p in &mut self.partitions {
                        p.clear();
                    }
                    self.connection = 255;
                    *self.transfer.get_mut() = None;
                    self.get_length = 2048;
                    self.put_length = 2048;
                    self.actual_size = 0;
                    self.search = SectorSearch::default();
                    self.copy_error = 0;
                    self.copying = None;
                    self.last = 255;
                    self.play_start = 150;
                    self.end = self.media.as_ref().map_or(u32::MAX, |m| m.leadout);
                    self.repeat = 0;
                    self.repeats = 0;
                    self.files.clear();
                    self.directory = None;
                    self.volume_end = 0;
                    self.hirq
                        .set(self.hirq.get() & !(DRDY | CSCT | BFUL | PEND));
                }
                self.status = if self.cover_open {
                    6
                } else if self.recognition.is_some() {
                    0
                } else if self.media.is_some() {
                    1
                } else {
                    7
                };
                if software_reset {
                    self.raise(ESEL | EHST | ECPY | EFLS | 0x800);
                }
            }
            0x10 => return self.play(c),
            0x11 => {
                let field1 = (u32::from(flags) << 16) | u32::from(c[1]);
                if field1 == 0 {
                    if self.media.is_none() {
                        return false;
                    }
                    self.software_tray_open = false;
                    self.stop_rw();
                    self.playing = false;
                    self.retry_attempts = 0;
                    self.scan = None;
                    self.buffer_paused = false;
                    self.seeking = 0;
                    self.at_home = true;
                    self.status = 2;
                    return true;
                }
                let Some(fad) = self.position(field1, self.pause_position()) else {
                    return false;
                };
                if self
                    .media
                    .as_ref()
                    .is_none_or(|m| fad > m.leadout || (fad == m.leadout && field1 != 0xFF_FFFF))
                {
                    return false;
                }
                self.software_tray_open = false;
                self.stop_rw();
                self.scan = None;
                self.buffer_paused = false;
                self.pause_clocks = 0;
                self.fad = fad;
                self.playing = false;
                self.retry_attempts = 0;
                if field1 != 0xFF_FFFF || self.at_home {
                    self.audio_index = 0;
                    self.deemphasis = crate::cd_audio::Deemphasis::default();
                }
                self.at_home = false;
                self.status = 4;
                self.seeking = SEEK_CLOCKS;
            }
            0x12 => {
                if self.media.is_none() {
                    return false;
                }
                let audible = self.scan.map_or(self.playing, |(_, audible)| audible);
                self.stop_rw();
                self.scan = Some((c[0] & 1 != 0, audible));
                self.fad = self.pause_position();
                self.at_home = false;
                self.software_tray_open = false;
                self.playing = false;
                self.buffer_paused = false;
                self.seeking = 0;
                self.status = 5;
            }
            _ => unreachable!(),
        }
        true
    }
    fn prepare_file_filter(&mut self, selector: usize, start: u32, count: u32, number: Option<u8>) {
        // ST-162 §6.2.3/table6.1: file access owns the selected filter and
        // partition; AbortFile deliberately leaves these settings intact.
        let mut filter = Filter::reset(selector);
        filter.start = start;
        filter.count = count;
        filter.mode = 0x40 | u8::from(number.is_some());
        filter.subheader[0] = number.unwrap_or(0);
        self.filters[selector] = filter;
        self.partitions[selector].clear();
        self.connection = selector as u8;
    }
    fn finish_directory(&mut self, success: bool) {
        let Some(job) = self.directory_read.take() else {
            return;
        };
        if success {
            self.files = job.files;
            self.directory = job.extent;
            self.volume_end = job.volume_end;
            self.status = 1;
        }
        self.playing = false;
        self.seeking = 0;
        self.retry_attempts = 0;
        // Never replace a retained command response with an asynchronous result.
        self.raise(EFLS);
    }
    fn directory_sector(&mut self, raw: &[u8; RAW_SECTOR]) -> Option<bool> {
        let media = self.media.as_ref()?;
        let job = self.directory_read.as_mut()?;
        let bytes = match raw[15] {
            1 => &raw[16..2064],
            2 if raw[18] & 0x20 == 0 => &raw[24..2072],
            _ => return None,
        };
        if job.extent.is_none() {
            let track = media.track(job.next)?;
            if job.next >= track.end || &bytes[1..7] != b"CD001\x01" {
                return None;
            }
            match bytes[0] {
                0 | 2 | 3 => (),
                1 if job.primary.is_none() => {
                    if bytes[128..132] != [0, 8, 8, 0]
                        || bytes[156] != 34
                        || bytes[181] != 2
                        || bytes[188..190] != [1, 0]
                    {
                        return None;
                    }
                    let blocks = u32::from_le_bytes(bytes[80..84].try_into().ok()?);
                    if blocks != u32::from_be_bytes(bytes[84..88].try_into().ok()?) {
                        return None;
                    }
                    let limit = blocks.checked_add(150).filter(|&n| n <= media.leadout)?;
                    let root = File::from_record(&bytes[156..190], media, limit, 0)?;
                    job.primary = Some((root, limit));
                }
                255 => {
                    let (root, limit) = job.primary.take()?;
                    if limit <= job.next
                        || root.fad <= job.next
                        || root.size == 0
                        || root.size > crate::disc::MAX_DIRECTORY_BYTES
                    {
                        return None;
                    }
                    job.next = root.fad;
                    self.filters[job.selector].start = root.fad;
                    self.filters[job.selector].count = root.size.div_ceil(2048);
                    job.extent = Some(root);
                    job.volume_end = limit;
                    self.fad = job.next;
                    // Same deterministic seek policy as CD play/seek. No claim
                    // of measured head movement or console seek timing.
                    self.seeking = SEEK_CLOCKS;
                    self.status = 4;
                    return Some(false);
                }
                _ => return None,
            }
            job.next += 1;
            if job.next >= track.end {
                return None;
            }
        } else {
            let extent = job.extent.as_ref()?;
            if extent.size == 0 || extent.size > crate::disc::MAX_DIRECTORY_BYTES {
                return None;
            }
            let remaining = extent.size.checked_sub((job.next - extent.fad) * 2048)?;
            let length = remaining.min(2048) as usize;
            let mut offset = 0;
            while offset < length {
                let len = bytes[offset] as usize;
                if len == 0 {
                    break;
                }
                if len < 34 || offset + len > length {
                    return None;
                }
                let r = &bytes[offset..offset + len];
                let file = File::from_record(r, media, job.volume_end, job.fid)?;
                if job.fid < 2 && (r[32..34] != [1, job.fid as u8] || !file.is_directory) {
                    return None;
                }
                if job.fid == 0 && (file.fad != extent.fad || file.size != extent.size) {
                    return None;
                }
                if job.fid < 2 || (job.fid >= job.first && job.files.len() < 256) {
                    job.files.push(file);
                }
                job.fid += 1;
                offset += len;
            }
            job.next += 1;
            if remaining <= 2048 {
                if job.fid < 2 || (job.first > 2 && job.first >= job.fid) {
                    return None;
                }
                self.fad = job.next;
                return Some(true);
            }
        }
        self.fad = job.next;
        Some(false)
    }
}

#[cfg(test)]
mod wait_tests {
    use super::*;

    fn playing() -> CdBlock {
        let data = [0; 2048 * 8];
        let media = Media::cue(
            "FILE \"data.bin\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n",
            &[("data.bin", &data)],
        )
        .unwrap();
        let mut cd = CdBlock::default();
        cd.mount(media);
        cd.playing = true;
        cd.status = 3;
        cd.fad = 150;
        cd.play_start = 150;
        cd.end = 158;
        cd
    }
    fn issue(cd: &mut CdBlock, command: u16) {
        cd.write16(REGISTERS + 8, !CMOK).unwrap();
        for (offset, word) in [(0x18, command << 8), (0x1C, 0), (0x20, 0), (0x24, 0)] {
            cd.write16(REGISTERS + offset, word).unwrap();
        }
    }

    #[test]
    fn a_plain_query_changes_neither_count_by_completing() {
        for command in [0x00, 0x51] {
            let mut cd = CdBlock::default();
            cd.write16(REGISTERS + 8, 0).unwrap();
            let issued = cd.issued();
            issue(&mut cd, command);
            assert_eq!(cd.issued(), issued + 1);
            assert!(cd.awaits_query() && cd.requests_query());
            let (state, factors) = (cd.wait_state(), cd.wait_factors());
            cd.advance(1075);
            assert_eq!(cd.peek16(REGISTERS + 8).unwrap() & CMOK, CMOK);
            assert_eq!(cd.wait_state(), state, "command {command:#x}");
            assert_eq!(cd.wait_factors(), factors);
            // The completed query is no longer awaited.
            assert!(!cd.awaits_query());
        }
    }

    #[test]
    fn the_host_count_follows_every_access_that_changes_the_block() {
        let mut cd = CdBlock::default();
        let host = |cd: &CdBlock| cd.wait_state().0;
        let before = host(&cd);
        // Reads of the factors, the mask and CR1 to CR3 change nothing.
        for offset in [8, 12, 0x18, 0x1C, 0x20] {
            cd.read16(REGISTERS + offset).unwrap();
        }
        assert_eq!(host(&cd), before);
        // The read of CR4 releases the response; every write counts.
        cd.read16(REGISTERS + 0x24).unwrap();
        assert_eq!(host(&cd), before + 1);
        issue(&mut cd, 0);
        assert_eq!(host(&cd), before + 6);
        // The block's own count did not move.
        assert_eq!(cd.wait_state().1, CdBlock::default().wait_state().1);
    }

    #[test]
    fn the_blocks_own_count_follows_the_position_and_the_end_of_play_and_its_repeat() {
        // Whatever Get CD Status answers changes with an event, to the end
        // of a play whose factor (PEND) the host had left set and through
        // its repeat. (`fast::wait_tests` plays CD audio, whose position
        // the sound clock moves.)
        let answer = |cd: &CdBlock| (cd.status, cd.fad, cd.playing, cd.repeats);
        for repeat in [0, 1] {
            let mut cd = playing();
            cd.repeat = repeat;
            cd.write16(REGISTERS + 8, 0xFFFF).unwrap();
            cd.raise(PEND);
            let (mut changes, mut ended) = (0, false);
            for _ in 0..40_000 {
                let before = (answer(&cd), cd.wait_state().1);
                cd.advance(200);
                if answer(&cd) != before.0 {
                    assert_ne!(cd.wait_state().1, before.1, "{:?}", answer(&cd));
                    changes += 1;
                }
                ended |= !cd.playing || cd.repeats > 0;
            }
            assert!(ended && changes >= 8, "repeat {repeat}: {changes}");
        }
    }

    #[test]
    fn the_blocks_own_count_follows_what_a_query_can_report() {
        // A sector: the position and the buffer change.
        let mut cd = playing();
        cd.write16(REGISTERS + 8, 0xFFFF).unwrap();
        let (edges, fad) = (cd.wait_state().1, cd.fad);
        let to_sector = cd.clocks_to_event();
        cd.advance(to_sector - 1);
        assert_eq!((cd.wait_state().1, cd.fad), (edges, fad));
        cd.advance(1);
        assert_ne!(cd.fad, fad);
        assert_ne!(cd.wait_state().1, edges);

        // An interrupt factor that was clear, but not one that stays set.
        let cd = CdBlock::default();
        cd.hirq.set(0);
        let edges = cd.wait_state().1;
        cd.raise(SCDQ);
        assert_eq!(cd.wait_state().1, edges + 1);
        cd.raise(SCDQ);
        cd.raise(CMOK);
        assert_eq!(cd.wait_state().1, edges + 1);
        assert_eq!(cd.wait_factors(), SCDQ);

        // The cover, the medium and a seek's end.
        let mut cd = playing();
        let edges = cd.wait_state().1;
        cd.set_cover_open(true);
        assert_ne!(cd.wait_state().1, edges);
        let mut cd = playing();
        cd.seeking = 100;
        let edges = cd.wait_state().1;
        cd.advance(100);
        assert_ne!(cd.wait_state().1, edges);
    }

    #[test]
    fn a_reissued_query_answers_with_the_present_state() {
        let mut cd = CdBlock::default();
        issue(&mut cd, 0);
        let status = |cd: &CdBlock| cd.peek16(REGISTERS + 0x18).unwrap() >> 8;
        // Still outstanding: left to complete.
        cd.advance(1000);
        cd.reissue_query();
        cd.advance(75);
        assert_eq!(cd.peek16(REGISTERS + 8).unwrap() & CMOK, CMOK);
        let closed = status(&cd);
        // Completed, and the cover opened since: issued again, it reports
        // the open cover after the command latency.
        cd.set_cover_open(true);
        assert_eq!(status(&cd), closed);
        let (issued, host) = (cd.issued(), cd.wait_state().0);
        cd.reissue_query();
        assert_eq!(cd.peek16(REGISTERS + 8).unwrap() & CMOK, 0);
        assert!(cd.awaits_query());
        // Neither a command of the host's nor one of its accesses.
        assert_eq!((cd.issued(), cd.wait_state().0), (issued, host));
        cd.advance(1074);
        assert_eq!(cd.peek16(REGISTERS + 8).unwrap() & CMOK, 0);
        cd.advance(1);
        assert_eq!(cd.peek16(REGISTERS + 8).unwrap() & CMOK, CMOK);
        assert_eq!(status(&cd), 6);

        // Any other request is not issued again.
        let mut cd = CdBlock::default();
        issue(&mut cd, 0x01);
        cd.advance(1075);
        cd.reissue_query();
        assert!(!cd.awaits_query());
        assert_eq!(cd.peek16(REGISTERS + 8).unwrap() & CMOK, CMOK);
    }
}

#[cfg(test)]
mod quiet_clock_tests {
    use super::*;

    #[test]
    fn restore_rejects_invalid_copy_progress() {
        let setup = |bus: &mut crate::bus::Bus| {
            let cd = &mut bus.cd;
            assert!(cd.execute([0x6400, 0, 0, 2]));
            assert!(cd.execute([0x0600, 0, 0, 0]));
            assert!(cd.execute([0x6501, 0, 0, 2]));
        };
        crate::state::assert_rejected_progress(setup, |bus| {
            bus.cd.copying.as_mut().unwrap().sectors.clear();
        });
        crate::state::assert_rejected_progress(setup, |bus| {
            bus.cd.copying.as_mut().unwrap().sectors[1] = 0;
        });
        let mut bus = crate::bus::Bus::default();
        setup(&mut bus);
        let cd = &mut bus.cd;
        let reject = |change: fn(&mut SelectorTransfer)| {
            let job = cd.copying.as_ref().unwrap();
            let mut job = SelectorTransfer {
                sectors: job.sectors.clone(),
                ..*job
            };
            change(&mut job);
            assert!(!cd.copy_valid(&job));
        };
        reject(|job| job.clocks = 0);
        reject(|job| job.destination = SELECTORS as u8);
        reject(|job| job.sectors[0] = 2);
        reject(|job| job.sectors.swap(0, 1));
        assert!(cd.execute([0x4800, 0, 0, 0]));
        assert!(cd.state_valid());
        cd.advance(COPY_CLOCKS);
        assert_eq!(cd.copy_error, 1);
    }

    #[test]
    fn restore_rejects_invalid_host_transfer_reservations() {
        let setup = |bus: &mut crate::bus::Bus| {
            assert!(bus.cd.execute([0x6400, 0, 0, 2]));
            bus.cd.write16(WORD_DATA, 42).unwrap();
        };
        crate::state::assert_rejected_progress(setup, |bus| {
            let t = bus.cd.transfer.get_mut().as_mut().unwrap();
            t.bytes.truncate(2048);
        });
        crate::state::assert_rejected_progress(setup, |bus| {
            let t = bus.cd.transfer.get_mut().as_mut().unwrap();
            t.put.as_mut().unwrap().1 = usize::MAX;
        });
        let mut bus = crate::bus::Bus::default();
        setup(&mut bus);
        let cd = &mut bus.cd;
        assert!(cd.execute([0x6000, 0x0300, 0, 0]));
        assert!(cd.state_valid()); // retains the original 2048-byte length
        cd.transfer.get_mut().as_mut().unwrap().position = 1;
        assert!(!cd.state_valid());
        cd.transfer.get_mut().as_mut().unwrap().position = 2;
        for _ in 0..POOL - 2 {
            let sector = cd.new_sector(0, [0; RAW_SECTOR]);
            cd.partitions[0].push(sector);
        }
        assert!(cd.state_valid());
        let sector = cd.new_sector(0, [0; RAW_SECTOR]);
        cd.partitions[0].push(sector);
        assert!(!cd.state_valid());
    }

    #[test]
    fn restore_checks_mixed_form_get_delete_dimensions() {
        let mut cd = CdBlock::default();
        for form in [0, 0x20] {
            let mut raw = [0; RAW_SECTOR];
            raw[15] = 2;
            raw[18] = form;
            let sector = cd.new_sector(0, raw);
            cd.partitions[0].push(sector);
        }
        assert!(cd.execute([0x6300, 0, 0, 2]));
        assert!(cd.execute([0x6003, 0, 0, 0]));
        assert!(cd.state_valid());
        let t = cd.transfer.get_mut().as_mut().unwrap();
        assert_eq!(t.bytes.len(), 2048 + 2324);
        t.delete.as_mut().unwrap().1.pop();
        assert!(!cd.state_valid());
    }

    #[test]
    fn restore_rejects_invalid_cd_deadlines() {
        let setup = |bus: &mut crate::bus::Bus| {
            let cd = &mut bus.cd;
            cd.set_quiet_clock_enabled(true);
            cd.write16(REGISTERS + 0x24, 0).unwrap();
            cd.advance(1);
            assert_eq!(cd.clocks_to_event(), COMMAND_CLOCKS - 1);
        };
        for corrupt in [
            (|cd: &mut CdBlock| cd.phase = HZ + 1) as fn(&mut CdBlock),
            |cd| cd.report_phase = HZ,
            |cd| cd.pending.as_mut().unwrap().1 = 0,
            |cd| cd.pause_clocks = u64::MAX,
            |cd| cd.quiet_clocks.as_mut().unwrap().elapsed = COMMAND_CLOCKS,
            |cd| cd.quiet_clocks.as_mut().unwrap().next_event += 1,
        ] {
            crate::state::assert_rejected_progress(setup, |bus| corrupt(&mut bus.cd));
        }
    }

    #[test]
    fn restore_rejects_recognition_without_a_closed_drive_and_disc() {
        crate::state::assert_rejected_progress(
            |_| {},
            |bus| bus.cd.recognition = Some(RECOGNITION_CLOCKS),
        );
        crate::state::assert_rejected_progress(
            |bus| {
                bus.cd.mount(Media::iso(&[0; 2048]).unwrap());
                bus.cd.set_cover_open(true);
                bus.cd.set_cover_open(false);
                assert!(bus.cd.recognition.is_some());
            },
            |bus| bus.cd.cover_open = true,
        );
    }

    #[test]
    fn deferred_data_clocks_keep_the_sector_and_audio_track_boundary() {
        let data = [0; 2048];
        let audio = [0x12; 2352 * 2];
        let media = Media::cue(
            "FILE \"data.bin\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n\
             FILE \"audio.bin\" BINARY\n  TRACK 02 AUDIO\n    INDEX 01 00:00:00\n",
            &[("data.bin", &data), ("audio.bin", &audio)],
        )
        .unwrap();
        let audio_start = media.tracks()[1].start;
        assert_eq!(media.track(audio_start - 1).unwrap().mode, TrackMode::Mode1);
        for rw_enabled in [false, true] {
            let make = || {
                let mut cd = CdBlock::default();
                cd.mount(media.clone());
                cd.playing = true;
                cd.status = 3;
                cd.init_flags = if rw_enabled { 2 } else { 0 };
                cd.fad = audio_start - 1;
                cd.phase = HZ - 150 * 5;
                cd
            };
            let mut reference = make();
            let mut optimized = make();
            for cd in [&mut reference, &mut optimized] {
                cd.set_quiet_clock_enabled(true);
                cd.write16(REGISTERS + 8, 0).unwrap();
            }
            optimized.set_quiet_data_enabled(true);
            for delta in [1, 2, 1] {
                for cd in [&mut reference, &mut optimized] {
                    cd.advance(delta);
                    assert_eq!(cd.fad, audio_start - 1);
                    assert_eq!(cd.peek16(REGISTERS + 8).unwrap() & CSCT, 0);
                    assert_eq!(cd.audio_sample(), [0, 0]);
                    assert!(!cd.rw_active);
                }
                assert_eq!(optimized.clocks_to_event(), reference.clocks_to_event());
            }
            assert_eq!(optimized.quiet_data_steps, 2);
            assert_eq!(optimized.clocks_to_event(), 1);
            for cd in [&mut reference, &mut optimized] {
                cd.advance(1);
                assert_eq!(cd.fad, audio_start);
                assert_ne!(cd.peek16(REGISTERS + 8).unwrap() & CSCT, 0);
                assert_eq!(cd.audio_sample(), [0x1212, 0x1212]);
                assert_eq!(cd.rw_active, rw_enabled);
                cd.advance(1);
                cd.advance(1);
                assert!(cd.quiet_clocks.is_none());
            }
            assert_eq!(optimized.quiet_data_steps, 2);
            assert_eq!(optimized.clocks_to_event(), reference.clocks_to_event());
        }
    }

    #[test]
    fn deferred_clocks_keep_simultaneous_idle_edges_and_command_latency() {
        let make = || {
            let mut cd = CdBlock {
                status: 1,
                phase: HZ - 150 * 5,
                report_phase: HZ - 60 * 5,
                pause_clocks: 180 * HZ - 5,
                ..CdBlock::default()
            };
            cd.write16(REGISTERS + 8, 0).unwrap();
            cd.write16(REGISTERS + 12, SCDQ | CMOK).unwrap();
            cd
        };
        let mut reference = make();
        let mut optimized = make();
        optimized.set_quiet_clock_enabled(true);
        for delta in [1, 2, 1] {
            reference.advance(delta);
            optimized.advance(delta);
            assert_eq!(optimized.clocks_to_event(), reference.clocks_to_event());
            assert_eq!(optimized.peek16(REGISTERS + 8), Ok(0));
            assert_eq!(optimized.audio_sample(), [0, 0]);
        }
        assert_eq!(optimized.quiet_clock_steps, 2);
        assert_eq!(optimized.clocks_to_event(), 1);
        assert_eq!(optimized.status, 1);
        optimized.advance(1);
        reference.advance(1);
        assert_eq!(optimized.status, 2);
        assert_eq!(optimized.pause_clocks, 180 * HZ);
        assert_eq!(optimized.phase, 0);
        assert_eq!(optimized.report_phase, 0);
        assert_eq!(optimized.response.get(), reference.response.get());
        assert_eq!(optimized.peek16(REGISTERS + 8), Ok(SCDQ));

        // A command established after a deferred interval sees its full
        // 1075-clock latency, while the old drive/report phases still age.
        for cd in [&mut reference, &mut optimized] {
            cd.advance(48);
            cd.write16(REGISTERS + 8, 0).unwrap();
            for offset in [0x18, 0x1C, 0x20, 0x24] {
                cd.write16(REGISTERS + offset, 0).unwrap();
            }
        }
        assert_eq!(optimized.phase, reference.phase);
        assert_eq!(optimized.report_phase, reference.report_phase);
        assert_eq!(optimized.clocks_to_event(), 1075);
        for delta in [2, 500, 572] {
            optimized.advance(delta);
            reference.advance(delta);
            assert_eq!(optimized.clocks_to_event(), reference.clocks_to_event());
            assert_eq!(optimized.peek16(REGISTERS + 8), Ok(0));
            assert_eq!(
                optimized.sound_neutral_query_due_within(1),
                reference.sound_neutral_query_due_within(1)
            );
        }
        assert_eq!(optimized.clocks_to_event(), 1);
        assert_eq!(optimized.sound_source_deadline(true, true), 1);
        optimized.advance(1);
        reference.advance(1);
        assert_eq!(optimized.peek16(REGISTERS + 8), Ok(CMOK));
        assert!(optimized.interrupt());
        assert_eq!(optimized.pending, None);
        assert_eq!(optimized.phase, reference.phase);
        assert_eq!(optimized.report_phase, reference.report_phase);
        assert_eq!(optimized.response.get(), reference.response.get());
    }
    #[test]
    fn data_delete_keeps_the_existing_audio_resume_edge() {
        let mut cd = CdBlock::default();
        let bytes = vec![0; 3 * RAW_SECTOR];
        cd.mount(
            Media::cue(
                "FILE \"fixture\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00",
                &[("fixture", &bytes)],
            )
            .unwrap(),
        );
        cd.sound_data_commands = true;
        cd.playing = true;
        cd.buffer_paused = true;
        cd.status = 1;
        for n in 0..POOL {
            let sector = cd.new_sector(150 + n as u32, [0; RAW_SECTOR]);
            cd.partitions[0].push(sector);
        }
        for (offset, value) in [(0x18, 0x6200), (0x1C, 0), (0x20, 0), (0x24, 1)] {
            cd.write16(REGISTERS + offset, value).unwrap();
        }
        let drive = cd.sound_source_deadline(false, true);
        assert!(drive > 1075);
        assert_eq!(cd.sound_source_deadline(true, true), 1075);
        cd.advance(1074);
        assert_eq!(cd.used(), POOL);
        assert!(cd.audio_quiet());
        cd.advance(1);
        assert_eq!(cd.used(), POOL - 1);
        assert!(cd.audio_quiet());
        assert_eq!(cd.clocks_to_event(), drive - 1075);
        cd.advance(drive - 1076);
        assert!(cd.audio_quiet());
        cd.advance(1);
        assert!(!cd.audio_quiet());
    }

    #[test]
    fn sound_projection_through_data_range_keeps_later_cdda_command_boundary() {
        let mut cd = CdBlock::default();
        let bytes = vec![0; 7 * RAW_SECTOR];
        cd.mount(Media::cue(
            "FILE \"fixture\" BINARY\nTRACK 01 MODE1/2352\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 00 00:00:04\nINDEX 01 00:00:05",
            &[("fixture", &bytes)],
        ).unwrap());
        cd.playing = true;
        cd.play_start = 150;
        cd.fad = 151;
        cd.end = 154;
        cd.repeat = 15;
        cd.status = 3;
        assert!(cd.audio_quiet());
        assert_eq!(cd.sound_source_deadline(false, true), u32::MAX);
        assert_eq!(cd.sound_source_deadline(true, true), cd.clocks_to_event());
        assert_ne!(cd.sound_source_deadline(true, true), u32::MAX);

        // An audio pregap belongs to the audio track before its INDEX 01.
        cd.end = 155;
        assert_eq!(cd.sound_source_deadline(false, true), cd.clocks_to_event());
        cd.end = 154;

        cd.pending = Some(([0x1080, 155, 0x80, 2], 1075));
        assert_eq!(cd.sound_source_deadline(false, true), 1075);
        cd.advance(300);
        assert_eq!(cd.sound_source_deadline(false, true), 775);
        assert!(cd.audio_quiet());
        cd.advance(775);
        assert!(cd.audio_quiet());
        assert_eq!(cd.fad, 155);
        cd.advance(cd.seeking);
        assert!(!cd.audio_quiet());
    }

    #[test]
    fn buffered_cd_register_guard_preserves_irq_and_pending_packet_dependencies() {
        let mut cd = CdBlock::default();
        cd.set_enabled(true);
        let address = REGISTERS;
        cd.write16(address + 12, 0x3FFF).unwrap();
        assert!(cd.interrupt());
        assert!(!cd.quiet_buffered_register_write(address + 8, 0));
        assert!(cd.quiet_buffered_register_write(address + 8, 0xFFFF));
        cd.write16(address + 12, 0).unwrap();
        assert!(cd.quiet_buffered_register_write(address + 8, 0));
        for request in [0x18, 0x1C, 0x20] {
            assert!(cd.quiet_buffered_register_write(address + request, 0));
        }
        assert!(!cd.quiet_buffered_register_write(address + 12, 0));
        assert!(!cd.quiet_buffered_register_write(address + 0x24, 0));
        cd.write16(address + 0x24, 0).unwrap();
        for request in [0x18, 0x1C, 0x20] {
            assert!(!cd.quiet_buffered_register_write(address + request, 0));
        }
    }
}
