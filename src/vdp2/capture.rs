//! What a GPU needs to compose a field itself.
//!
//! The replay renderer composes each line in software at its HBlank. With
//! a capture enabled it instead writes down what that composition reads
//! and leaves the dots to a GPU program (`crate::gpu`): the registers and
//! the tables latched at the line's start as one record, the VDP1
//! framebuffer row, and the VRAM and color RAM pages that changed since
//! the row before. The program repeats the software composition dot for
//! dot from those; nothing here depends on a graphics API.
//!
//! A line is captured only if the whole of it is composed at once from
//! live memory, the way relaxed line rendering does, and if the program
//! implements everything its registers ask for. Every other line is
//! composed in software as before and travels as pixels. The choice
//! follows from the line's own inputs, never from load or speed.
//!
//! Rows that read the same memory form a band, and the program draws each
//! band of a field in a pass of its own, after the memory changes before
//! it. A player may bound the bands of a field (`Renderer::
//! capture_fields_in_bands`): where memory changes before a line once the
//! field has that many, that line and the rest of the field are composed in
//! software, and the changes travel with the next field's first band.
use super::Vdp2;
use crate::vdp1::Vdp1;

/// 32-bit words of one line record. See `record` for the layout.
pub const RECORD_WORDS: usize = 160;
/// VRAM, then color RAM, as the program's one memory buffer.
pub const MEMORY_BYTES: usize = 0x81000;
/// Bytes of one unit of change in that buffer.
pub const PAGE_BYTES: usize = 512;
const PAGES: usize = MEMORY_BYTES / PAGE_BYTES;
/// Bytes of one VDP1 framebuffer row, in either dot size.
pub const FRONT_ROW_BYTES: usize = 1024;

/// How a frame row was produced in a field.
pub const ROW_KEPT: u32 = 0;
pub const ROW_COMPOSED: u32 = 1;
pub const ROW_PIXELS: u32 = 2;
/// Bands, records and VDP1 rows of one field stay below this count.
pub const ROW_INDEX_LIMIT: u32 = 1023;

/// Record words past the registers.
pub mod word {
    pub const FLAGS: usize = 72;
    pub const SCROLL: usize = 73;
    pub const WINDOW: usize = 79;
    pub const BACK_AND_LINE: usize = 81;
    pub const ACCESS: usize = 82;
    pub const CHARACTER_ACCESS: usize = 83;
    pub const COEFFICIENT: usize = 86;
    pub const COEFFICIENT_START: usize = 90;
    pub const COEFFICIENT_DELTA: usize = 92;
    pub const TRANSFORM: usize = 94;
    pub const TRANSFORM_WORDS: usize = 28;
}

/// Memory pages to bring up to date before a band's rows are composed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Update {
    /// Byte offset in the memory buffer.
    pub offset: u32,
    pub length: u32,
    /// Byte offset of the new contents in `Field::update_bytes`.
    pub source: u32,
}

/// One field as the GPU program takes it. Fields must reach the program
/// in order and without gaps: the memory updates are differences.
#[derive(Debug, Default)]
pub struct Field {
    pub size: (usize, usize),
    /// The frame's pixels before this field's rows, if the program cannot
    /// have them: after a start, a restored state or a change of size.
    pub base: Option<Vec<u8>>,
    /// By frame row: `ROW_*`, then ten bits each for the row's band, its
    /// record and its VDP1 framebuffer row in `front_bytes`.
    pub rows: Vec<u32>,
    pub records: Vec<u32>,
    pub front_bytes: Vec<u8>,
    /// Frame rows composed in software, and their RGBA dots.
    pub pixel_rows: Vec<u16>,
    pub pixel_bytes: Vec<u8>,
    /// Each band's updates end at this index of `updates`.
    pub bands: Vec<u32>,
    pub updates: Vec<Update>,
    pub update_bytes: Vec<u8>,
    /// Parity of the rows this field wrote in double-density interlace.
    pub fresh: Option<usize>,
    /// The renderer's field count once this field completed.
    pub fields: u64,
}

pub(crate) struct Capture {
    size: (usize, usize),
    need_base: bool,
    /// Whether a field completed since the capture began.
    started: bool,
    rows: Vec<u32>,
    records: Vec<u32>,
    front_bytes: Vec<u8>,
    bands: Vec<u32>,
    /// Bands a field may open.
    band_limit: u32,
    updates: Vec<Update>,
    update_bytes: Vec<u8>,
    dirty: [u64; PAGES.div_ceil(64)],
    any_dirty: bool,
}

impl Capture {
    fn new(band_limit: u32) -> Self {
        Self {
            size: (0, 0),
            need_base: true,
            started: false,
            rows: Vec::new(),
            records: Vec::new(),
            front_bytes: Vec::new(),
            bands: Vec::new(),
            band_limit: band_limit.clamp(1, ROW_INDEX_LIMIT),
            updates: Vec::new(),
            update_bytes: Vec::new(),
            dirty: [u64::MAX; PAGES.div_ceil(64)],
            any_dirty: true,
        }
    }
    fn mark(&mut self, offset: usize, length: usize) {
        if length == 0 {
            return;
        }
        for page in offset / PAGE_BYTES..=(offset + length - 1) / PAGE_BYTES {
            self.dirty[page / 64] |= 1 << (page % 64);
        }
        self.any_dirty = true;
    }
    /// The frame restarted in `size`: nothing composed before remains.
    fn restart(&mut self, size: (usize, usize)) {
        self.size = size;
        self.need_base = true;
        self.rows.clear();
        self.rows.resize(size.1, ROW_KEPT);
    }
    /// Open a band if memory changed since the last one, taking the
    /// changed pages as they are now: what the next rows read.
    fn band(&mut self, vram: &[u8], cram: &[u8]) -> u32 {
        if self.any_dirty || self.bands.is_empty() {
            let first = self.updates.len();
            for page in 0..PAGES {
                if self.dirty[page / 64] & (1 << (page % 64)) == 0 {
                    continue;
                }
                let offset = page * PAGE_BYTES;
                let bytes = if offset < vram.len() {
                    &vram[offset..offset + PAGE_BYTES]
                } else {
                    &cram[offset - vram.len()..offset - vram.len() + PAGE_BYTES]
                };
                self.update_bytes.extend_from_slice(bytes);
                // Adjacent pages travel as one run.
                match self.updates[first..].last_mut() {
                    Some(last) if (last.offset + last.length) as usize == offset => {
                        last.length += PAGE_BYTES as u32;
                    }
                    _ => self.updates.push(Update {
                        offset: offset as u32,
                        length: PAGE_BYTES as u32,
                        source: (self.update_bytes.len() - PAGE_BYTES) as u32,
                    }),
                }
            }
            self.dirty.fill(0);
            self.any_dirty = false;
            self.bands.push(self.updates.len() as u32);
        }
        self.bands.len() as u32 - 1
    }
}

impl Vdp2 {
    /// Start capturing, with at most `bands` bands in a field and one at
    /// the least, or stop. A start owes the program the whole of memory
    /// and the frame so far.
    pub(crate) fn enable_capture(&mut self, bands: Option<u32>) {
        self.capture = bands.map(|bands| Box::new(Capture::new(bands)));
    }
    pub(crate) fn capturing(&self) -> bool {
        self.capture.is_some()
    }
    /// The bound on a field's bands, while capturing.
    pub(crate) fn capture_band_limit(&self) -> Option<u32> {
        self.capture.as_ref().map(|capture| capture.band_limit)
    }
    /// Whether the capture has completed a field: until then the program
    /// holds no frame of this renderer, which began, was reset or was
    /// restored since.
    pub(crate) fn capture_started(&self) -> bool {
        self.capture.as_ref().is_some_and(|capture| capture.started)
    }
    /// The error of the completed field, which `framebuffer` returns.
    pub(crate) fn completed_error(&self) -> Option<&str> {
        match &self.completed {
            Some(Err(error)) => Some(error),
            _ => None,
        }
    }
    /// Note a write of `bytes` at `offset` of VRAM, or of color RAM past
    /// it, before the bytes are stored.
    pub(crate) fn capture_write(&mut self, cram: bool, offset: usize, bytes: &[u8]) {
        let Some(capture) = &mut self.capture else {
            return;
        };
        let memory = if cram { &self.cram } else { &self.vram };
        if memory[offset..offset + bytes.len()] != *bytes {
            capture.mark(if cram { 0x80000 + offset } else { offset }, bytes.len());
        }
    }
    /// Software composed dots of frame row `y`, in a frame that restarted
    /// at this size if `restarted`.
    pub(super) fn capture_software_row(&mut self, y: usize, restarted: bool) {
        let size = self.scan_size;
        let Some(capture) = &mut self.capture else {
            return;
        };
        if restarted || capture.size != size {
            capture.restart(size);
        }
        if let Some(row) = capture.rows.get_mut(y) {
            *row = ROW_PIXELS;
        }
    }
    /// Capture `line` instead of composing it, if the program can. The
    /// caller composes the line in software otherwise.
    pub(crate) fn capture_line(&mut self, sprites: &Vdp1, line: usize) -> bool {
        if self.capture.is_none() {
            return false;
        }
        let size = self.dimensions();
        let interlaced = self.word(0) & 0xC0 == 0xC0;
        let y = if interlaced {
            line * 2 + usize::from(!self.odd)
        } else {
            line
        };
        let dark = self.word(0) & 0x8100 == 0;
        if self.scan_x != 0
            || !self.uses_live_memory()
            || size != self.scan_size
            || y >= size.1
            || self.line_tables.line != Some(y)
            || !self.rotation_line_ready(y)
            || self.scan_error.is_some()
            || sprites.rotated_scanout()
            || !(dark || (self.validate().is_ok() && self.capture_supported()))
        {
            return false;
        }
        // A field that has its bands opens no other: this line would need
        // one, and so does every line after it until the next field.
        let capture = self.capture.as_ref().unwrap();
        if capture.any_dirty && capture.bands.len() as u32 >= capture.band_limit {
            return false;
        }
        let mut record = [0u32; RECORD_WORDS];
        self.record(sprites, y, &mut record);
        let front = self.capture_front_row(sprites, y);
        let mut capture = self.capture.take().unwrap();
        if capture.size != size {
            capture.restart(size);
        }
        // A row entry has ten bits for each index.
        let slot = (capture.front_bytes.len() / FRONT_ROW_BYTES) as u32;
        if slot >= ROW_INDEX_LIMIT || capture.bands.len() as u32 >= ROW_INDEX_LIMIT {
            self.capture = Some(capture);
            return false;
        }
        let band = capture.band(&self.vram, &self.cram);
        let index = if capture.records.len() >= RECORD_WORDS
            && capture.records[capture.records.len() - RECORD_WORDS..] == record
        {
            capture.records.len() / RECORD_WORDS - 1
        } else {
            capture.records.extend_from_slice(&record);
            capture.records.len() / RECORD_WORDS - 1
        };
        capture.rows[y] = ROW_COMPOSED | band << 2 | (index as u32) << 12 | slot << 22;
        match front {
            Some(row) => capture.front_bytes.extend_from_slice(row),
            None => capture
                .front_bytes
                .resize(capture.front_bytes.len() + FRONT_ROW_BYTES, 0),
        }
        self.capture = Some(capture);
        // As after a software scan of the whole line.
        self.scan_x = size.0;
        self.display_fetch.pixel.set(size.0 - 1);
        true
    }
    /// Everything the program implements. Gradation reads the two dots to
    /// the left of each dot, across flushes; it stays in software.
    fn capture_supported(&self) -> bool {
        self.word(0xEC) & 0x8000 == 0
    }
    /// The VDP1 framebuffer row frame row `y` reads; see `sprite_data`.
    fn capture_front_row<'a>(&self, sprites: &'a Vdp1, y: usize) -> Option<&'a [u8]> {
        let row = if (sprites.exclusive_scanout() && self.word(0) & 4 != 0)
            || self.word(0) & 0xC0 == 0xC0
        {
            y / 2
        } else {
            y
        };
        sprites.display_row(row)
    }
    fn record(&mut self, sprites: &Vdp1, y: usize, record: &mut [u32; RECORD_WORDS]) {
        for (i, pair) in self.registers.as_chunks::<2>().0.iter().enumerate() {
            record[i] = u32::from(pair[0]) << 16 | u32::from(pair[1]);
        }
        // As while the software composes the line.
        self.rotation_read.line = Some(y);
        self.beam_rendering = true;
        let exclusive = sprites.exclusive_scanout() && self.word(0) & 4 != 0;
        let halved = if exclusive {
            self.word(0) & 2 != 0
        } else {
            self.word(0) & 2 != 0 && !sprites.eight_bit_scanout()
        };
        let mut flags = u32::from(self.pal)
            | u32::from(!exclusive && sprites.eight_bit_scanout()) << 1
            | u32::from(halved) << 2
            | u32::from(self.capture_per_dot_coefficients()) << 3;
        self.capture_line_tables(&mut flags, record);
        let mut access = 0u32;
        let mut characters = [0u32; 3];
        if self.word(0x20) & 0x20 == 0 {
            for layer in 0..4 {
                let format = self.character_control(layer).1;
                // A screen that is off draws nothing, whatever its
                // registers hold; a reserved colour count has no access
                // rule, and a dark line records without validation.
                if self.word(0x20) & (1 << layer) == 0 || format > 4 {
                    continue;
                }
                for bank in 0..4 {
                    let address = bank << 17;
                    if self.name_access(layer, address, false) {
                        access |= 1 << (layer * 4 + bank);
                    }
                    if layer < 2 && self.cell_access(layer, address) {
                        access |= 1 << (16 + layer * 4 + bank);
                    }
                    for name in 0..5 {
                        if self.character_access(
                            layer,
                            address,
                            format,
                            (name < 4).then_some(name << 17),
                            false,
                        ) {
                            let bit = (layer * 4 + bank) * 5 + name;
                            characters[bit / 32] |= 1 << (bit % 32);
                        }
                    }
                }
            }
        }
        // RBG0's coefficient and name banks, then its character banks.
        for role in 1..4u16 {
            for bank in 0..4 {
                if self.rotation_access(4, bank << 17, role) {
                    if role < 3 {
                        access |= 1 << (24 + (usize::from(role) - 1) * 4 + bank);
                    } else {
                        characters[2] |= 1 << (28 + bank);
                    }
                }
            }
        }
        record[word::ACCESS] = access;
        record[word::CHARACTER_ACCESS..word::CHARACTER_ACCESS + 3].copy_from_slice(&characters);
        if self.word(0x20) & 0x30 != 0 {
            self.capture_rotation(y, &mut flags, record);
        }
        record[word::FLAGS] = flags;
        self.rotation_read.line = None;
        self.beam_rendering = false;
    }
    /// Close the field at its VBlank: `finish_field` has just kept the
    /// frame. `None` without a capture.
    pub(crate) fn take_captured_field(&mut self) -> Option<Field> {
        let capture = self.capture.as_mut()?;
        let size = self.scan_size;
        if capture.size != size {
            capture.restart(size);
        }
        capture.started = true;
        let stride = size.0 * 4;
        let mut field = Field {
            size,
            base: std::mem::take(&mut capture.need_base).then(|| self.scanning.clone()),
            rows: std::mem::take(&mut capture.rows),
            records: std::mem::take(&mut capture.records),
            front_bytes: std::mem::take(&mut capture.front_bytes),
            bands: std::mem::take(&mut capture.bands),
            updates: std::mem::take(&mut capture.updates),
            update_bytes: std::mem::take(&mut capture.update_bytes),
            fresh: self.completed_rows,
            ..Field::default()
        };
        capture.rows.resize(size.1, ROW_KEPT);
        for (y, &row) in field.rows.iter().enumerate() {
            if row & 3 == ROW_PIXELS {
                field.pixel_rows.push(y as u16);
                field
                    .pixel_bytes
                    .extend_from_slice(&self.scanning[y * stride..(y + 1) * stride]);
            }
        }
        Some(field)
    }
    /// Take a frame the program composed as this renderer's own, so that
    /// a saved state and a capture hold the dots that were shown. Rows the
    /// software renderer has composed since in the field under way stay.
    pub(crate) fn adopt_frame(&mut self, pixels: &[u8]) -> bool {
        if pixels.len() != self.scanning.len() || self.scanning.is_empty() {
            return false;
        }
        let stride = self.scan_size.0 * 4;
        let under_way = self.capture.as_deref().map_or(&[][..], |c| &c.rows);
        for (y, (row, shown)) in self
            .scanning
            .chunks_exact_mut(stride)
            .zip(pixels.chunks_exact(stride))
            .enumerate()
        {
            if under_way.get(y).is_none_or(|entry| entry & 3 != ROW_PIXELS) {
                row.copy_from_slice(shown);
            }
        }
        if let Some(Ok(completed)) = &mut self.completed
            && completed.len() == pixels.len()
        {
            completed.copy_from_slice(pixels);
        }
        true
    }
}
