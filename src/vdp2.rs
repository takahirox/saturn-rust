//! Original software-visible VDP2 renderer; Sega ST-058-R2 §§3–6,8–13.
//! Normal tile/bitmap sampling and VDP1 composition are independent of guest identity.
use crate::{bus::BusError, devices::VDP2, vdp1::Vdp1};
use std::cell::{Cell, RefCell};

mod access;
#[cfg(any(test, feature = "video-worker"))]
pub mod capture;
#[cfg(test)]
mod composition_tests;
mod fetch;
#[cfg(test)]
mod field_rows_tests;
#[cfg(test)]
mod line_memo_tests;
#[cfg(test)]
mod mosaic_tests;
#[cfg(any(test, feature = "video-worker"))]
mod retained;
#[cfg(any(test, feature = "video-worker"))]
pub(crate) use retained::RetainedRows;
mod rotation;
#[cfg(test)]
mod rotation_fetch_tests;
mod sprite;
mod tables;

pub const CRAM: u32 = 0x05F0_0000;
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Vdp2 {
    #[cfg(test)]
    disable_linear_tiles: bool,
    /// Register halfwords at byte offset `2 * index`.
    #[serde(with = "serde_big_array::BigArray")]
    registers: [u16; 0x90],
    validated_pal: Cell<Option<bool>>,
    #[serde(skip)]
    access_cache: RefCell<access::AccessCache>,
    /// Line rendering: each normal screen's last resolved eight-dot group.
    #[serde(skip)]
    cell_memo: [Cell<Option<CellMemo>>; 4],
    #[cfg(test)]
    disable_cell_memo: bool,
    #[serde(with = "serde_bytes")]
    pub vram: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub cram: Vec<u8>,
    pub vblank: bool,
    pub hblank: bool,
    live_counters: (u16, u16),
    pub(crate) pal: bool,
    odd: bool,
    status_odd: bool,
    latched_counters: Cell<(u16, u16)>,
    external_latched: Cell<bool>,
    #[serde(with = "serde_bytes")]
    pub(crate) scanning: Vec<u8>,
    completed: Option<Result<Vec<u8>, String>>,
    /// Parity of the rows the completed field wrote into a double-density
    /// frame. Presentation only; a restored renderer learns it from its next
    /// field.
    #[serde(skip)]
    completed_rows: Option<usize>,
    scan_error: Option<String>,
    scan_size: (usize, usize),
    completed_size: (usize, usize),
    rotation_read: rotation::RotationRead,
    scan_x: usize,
    scan_history: [[u8; 3]; 2],
    // Static debugger decoding remains useful for inspecting an unfinished
    // register setup. Only beam-driven output consumes display bus grants.
    beam_rendering: bool,
    clocked: bool,
    line_tables: tables::LineTables,
    pub(crate) display_fetch: fetch::DisplayFetch,
    /// See `capture`. A restored renderer starts without one.
    #[cfg(any(test, feature = "video-worker"))]
    #[serde(skip)]
    capture: Option<Box<capture::Capture>>,
}
/// A normal screen's character lookup for eight source dots: the source
/// group (`sx / 8`), `sy`, control and format, and the resolved character
/// base, dot row, horizontal flip, palette and special bits.
#[derive(Clone, Copy)]
struct CellMemo {
    key: (usize, usize, u16, u16),
    cell: Option<(usize, usize, bool, usize, u16)>,
}

impl Default for Vdp2 {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            disable_linear_tiles: false,
            registers: [0; 0x90],
            validated_pal: Cell::new(None),
            access_cache: RefCell::default(),
            cell_memo: Default::default(),
            #[cfg(test)]
            disable_cell_memo: false,
            vram: vec![0; 0x80000],
            cram: vec![0; 0x1000],
            vblank: false,
            hblank: false,
            live_counters: (0, 0),
            pal: false,
            odd: true,
            status_odd: true,
            latched_counters: Cell::new((0, 0)),
            external_latched: Cell::new(false),
            scanning: Vec::new(),
            completed: None,
            completed_rows: None,
            scan_error: None,
            scan_size: (0, 0),
            completed_size: (0, 0),
            rotation_read: rotation::RotationRead::default(),
            scan_x: 0,
            scan_history: [[0; 3]; 2],
            beam_rendering: false,
            clocked: false,
            line_tables: tables::LineTables::default(),
            display_fetch: fetch::DisplayFetch::default(),
            #[cfg(any(test, feature = "video-worker"))]
            capture: None,
        }
    }
}
#[derive(Clone, Copy, Default)]
struct Layer {
    rgb: [u8; 3],
    priority: u16,
    ratio: u16,
    calculate: bool,
    id: usize,
    coefficient_color: Option<u16>,
    palette: bool,
}
fn insert_layer<const N: usize>(images: &mut [Layer; 4], mut layer: Layer) {
    for image in &mut images[..N] {
        if layer.priority >= image.priority {
            std::mem::swap(image, &mut layer);
        }
    }
}

fn insert_visible_layer<const N: usize>(
    images: &mut [Layer; 4],
    keys: &mut [u16; 2],
    mut layer: Layer,
    tie: u16,
) {
    let mut key = layer.priority * 8 + tie;
    for i in 0..N {
        if key > keys[i] {
            std::mem::swap(&mut images[i], &mut layer);
            std::mem::swap(&mut keys[i], &mut key);
        }
    }
}

/// What the last stage of composition takes for one dot: the top image
/// and the one below it after the line color screen is inserted, and
/// which of them supplies the ratio. Color calculation, color offset and
/// shadow follow from these and the registers alone.
#[derive(Clone, Copy)]
#[cfg_attr(not(any(test, feature = "video-worker")), allow(dead_code))]
pub(crate) struct Tap {
    top: [u8; 3],
    second: [u8; 3],
    /// The top image's screen.
    id: u8,
    /// The ratio the calculation uses, and where it comes from: a screen
    /// (0 to 3 NBG0 to NBG3, 4 RBG0, 5 back, 7 line color) or, from 8,
    /// one of the eight sprite ratios. Rows with a rotation screen are
    /// not retained today, so 4 does not occur.
    source: u8,
    ratio: u8,
    calculate: bool,
    shade: bool,
}
#[derive(Clone, Copy)]
struct FourBitLine {
    x: usize,
    y: usize,
    mosaic: usize,
    control: u16,
    opaque: bool,
    offset: usize,
}
struct Pixel {
    rgb: [u8; 3],
    code: u16,
    color_msb: bool,
}
fn rgb555(color: u16) -> [u8; 3] {
    std::array::from_fn(|channel| {
        let v = (color >> (channel * 5) & 31) as u8;
        v << 3 | v >> 2
    })
}
impl Vdp2 {
    pub(crate) fn matches_raster(&self, raster: &crate::timing::Raster, lines: bool) -> bool {
        self.pal == raster.pal && self.word(0) == raster.mode && self.clocked != lines
    }

    #[cfg(any(test, all(feature = "video-worker", target_arch = "wasm32")))]
    pub(crate) fn video_boundary(&self, raster: &crate::timing::Raster, lines: bool) -> Vec<u8> {
        // Only the renderer consumes RPRCTL requests on raster reads. Mask
        // them for comparison while preserving each owner's actual state.
        let mut shared = self.registers;
        shared[rotation::RPRCTL / 2] &= !rotation::RPRCTL_REQUESTS;
        bincode::serialize(&(raster, lines, &shared[..])).unwrap()
    }

    pub(crate) fn state_valid(&self) -> bool {
        let valid = |(w, h): (usize, usize), bytes: &[u8]| {
            matches!(w, 320 | 352 | 640 | 704)
                && matches!(h, 224 | 240 | 256 | 448 | 480 | 512)
                && bytes.len() == w * h * 4
        };
        // Only the initial, unallocated scan buffer may be empty.
        let initial =
            self.completed.is_none() && self.scan_size == (0, 0) && self.scanning.is_empty();
        self.vram.len() == 0x80000
            && self.cram.len() == 0x1000
            && self.scan_x <= self.scan_size.0
            && (initial || valid(self.scan_size, &self.scanning))
            && !matches!(&self.completed, Some(Ok(bytes)) if !valid(self.completed_size, bytes))
    }

    #[cfg(any(test, feature = "video-worker"))]
    pub(crate) fn renderer_setup_commands(&self) -> Vec<crate::bus::video_queue::Command> {
        use crate::bus::video_queue::Command;
        let mut commands = vec![
            Command::Vram {
                offset: 0,
                bytes: self.vram.clone(),
            },
            Command::Cram {
                offset: 0,
                bytes: self.cram.clone(),
            },
        ];
        for offset in (0..2 * self.registers.len()).step_by(2) {
            if Self::supported(offset) && !matches!(offset, 4 | 6 | 8 | 0xA | 0xC | 0xFE) {
                commands.push(Command::Register {
                    address: VDP2 + offset as u32,
                    value: self.word(offset),
                });
            }
        }
        commands
    }
    #[cfg(any(test, feature = "video-worker"))]
    pub(crate) fn renderer_seed(&self) -> Option<Self> {
        if self.completed.is_some()
            || self.scan_x != 0
            || self.display_fetch.prepared_line.is_some()
            || self.line_tables.line.is_some()
        {
            return None;
        }
        Some(Self {
            registers: self.registers,
            vram: self.vram.clone(),
            cram: self.cram.clone(),
            vblank: self.vblank,
            hblank: self.hblank,
            live_counters: self.live_counters,
            pal: self.pal,
            odd: self.odd,
            status_odd: self.status_odd,
            latched_counters: Cell::new(self.latched_counters.get()),
            external_latched: Cell::new(self.external_latched.get()),
            scanning: self.scanning.clone(),
            scan_size: self.scan_size,
            clocked: self.clocked,
            ..Self::default()
        })
    }
    pub(crate) fn cram_offset(&self, offset: usize) -> usize {
        offset
            & if self.word(0xE) & 0x3000 == 0 {
                0x7FF
            } else {
                0xFFF
            }
    }
    fn supported(offset: usize) -> bool {
        matches!(offset,
            0 | 2 | 4 | 6 | 8 | 0xA | 0xC | 0xE | 0x10..=0x1E | 0x20..=0x2E | 0x30..=0x6E |
            0x70..=0xBE | 0xC0..=0xDE | 0xE0 | 0xE2 |
            0xE4..=0xFE | 0x100..=0x11E
        ) && offset & 1 == 0
    }
    fn word(&self, offset: usize) -> u16 {
        self.registers[offset / 2]
    }
    /// The stored value of the register halfword at `address`.
    pub(crate) fn register_word(&self, address: u32) -> u16 {
        self.word((address - VDP2) as usize)
    }
    fn long(&self, offset: usize) -> u32 {
        u32::from(self.word(offset)) << 16 | u32::from(self.word(offset + 2))
    }
    fn vword(&self, offset: usize) -> u16 {
        let offset = offset & 0x7FFFE;
        u16::from_be_bytes([self.vram[offset], self.vram[offset + 1]])
    }
    fn vlong(&self, offset: usize) -> u32 {
        u32::from(self.vword(offset)) << 16 | u32::from(self.vword(offset + 2))
    }
    // Table pointers hold word addresses with bit 0 ignored: ST-058 §§5.3/8.1.
    fn table_address(&self, register: usize) -> usize {
        ((self.long(register) & 0x7FFFE) << 1) as usize & 0x7FFFF
    }
    pub fn read16(&self, address: u32) -> Result<u16, BusError> {
        let offset = (address - VDP2) as usize;
        // ST-058 §16 lists +0C and +FE as reserved words with no function.
        // Local compatibility fallback for register initialization sweeps;
        // zero is deterministic, not a measured electrical bus value.
        if matches!(offset, 6 | 0xC | 0xFE) {
            return Ok(0);
        }
        if offset == 4 {
            // ST-058 §2.5: board TV standard and current scan field.
            return Ok(u16::from(self.external_latched.replace(false)) << 9
                | u16::from(self.vblank || self.word(0) & 0x8000 == 0) << 3
                | u16::from(self.hblank) << 2
                | u16::from(self.status_odd || self.word(0) & 0xC0 == 0) << 1
                | u16::from(self.pal));
        }
        match offset {
            2 if self.word(2) & 0x200 == 0 => self.latched_counters.set(self.live_counters),
            8 => return Ok(self.latched_counters.get().0),
            0xA => return Ok(self.latched_counters.get().1),
            _ => (),
        }
        if !Self::supported(offset) {
            return Err(BusError::UnsupportedDevice { address, width: 2 });
        }
        Ok(self.word(offset))
    }
    /// `odd` selects the output rows of the field being scanned;
    /// `status_odd` is the parity TVSTAT reports (see `Raster::status_odd`).
    pub(crate) fn scan_field(&mut self, odd: bool, status_odd: bool) {
        self.odd = odd;
        self.status_odd = status_odd;
    }
    pub(crate) fn counters(&mut self, horizontal: u16, vertical: u16) {
        self.live_counters = (horizontal & 0x3FF, vertical & 0x3FF);
    }
    pub(crate) fn external_latch(&self) {
        if self.word(2) & 0x200 != 0 {
            self.latched_counters.set(self.live_counters);
            self.external_latched.set(true);
        }
    }
    pub(crate) fn validate_write(address: u32) -> Result<(), BusError> {
        let offset = (address - VDP2) as usize;
        if !Self::supported(offset) {
            return Err(BusError::UnsupportedDevice { address, width: 2 });
        }
        Ok(())
    }
    pub(crate) fn validate_value(address: u32, value: u16) -> Result<(), BusError> {
        Self::validate_write(address)?;
        // ST-058 §3.1: the base console has 4 Mbit VRAM. Expanded 8 Mbit
        // addressing is not implemented; VER3..0 are read-only, version zero.
        if address == VDP2 + 6 && value & 0x8000 != 0 {
            return Err(BusError::UnsupportedDevice { address, width: 2 });
        }
        if (VDP2 + 0x10..=VDP2 + 0x1E).contains(&address)
            && (0..4).any(|n| (8..12).contains(&(value >> (n * 4) & 15)))
        {
            return Err(BusError::UnsupportedDevice { address, width: 2 });
        }
        Ok(())
    }
    pub fn write16(&mut self, address: u32, value: u16) -> Result<(), BusError> {
        Self::validate_value(address, value)?;
        self.validated_pal.set(None);
        self.display_fetch.clear_pending();
        *self.access_cache.get_mut() = access::AccessCache::default();
        let offset = (address - VDP2) as usize;
        // TVSTAT/HCNT/VCNT have no write function. Initialization stores must
        // not alter status, counters, or the external-latch read-clear edge.
        if matches!(offset, 4 | 6 | 8 | 0xA | 0xC | 0xFE) {
            return Ok(());
        }
        self.registers[offset / 2] = value;
        if offset <= 0xA6 {
            self.reconfigure_display();
        }
        Ok(())
    }
    pub fn framebuffer(&self) -> Result<Vec<u8>, String> {
        self.render(None)
    }
    pub fn composite(&self, sprites: &Vdp1) -> Result<Vec<u8>, String> {
        self.render(Some(sprites))
    }
    /// The debugger may inspect current VRAM before the first field completes.
    /// Once scanout has produced a field, presentation uses its historical
    /// pixels, never a retroactive render using later registers or VRAM.
    pub fn scanout(&self, sprites: &Vdp1) -> Result<Vec<u8>, String> {
        self.completed
            .clone()
            .unwrap_or_else(|| self.composite(sprites))
    }
    pub(crate) fn begin_scanline(&mut self, line: usize) {
        if self.display_fetch.prepared_line != Some(line) {
            self.display_fetch.reset();
        }
        self.scan_x = 0;
        self.scan_history = [[0; 3]; 2];
        let y = if self.word(0) & 0xC0 == 0xC0 {
            line * 2 + usize::from(!self.odd)
        } else {
            line
        };
        self.read_line_tables(y);
        self.beam_rendering = true;
        self.read_rotation_line(y, line == 0);
        self.beam_rendering = false;
        self.rotation_read.line = None;
    }
    pub(crate) fn scanline(&mut self, sprites: &Vdp1, line: usize) {
        self.scan_to(sprites, line, self.dimensions().0);
    }
    /// Sample only dots already passed by the beam. Bus writes flush this
    /// prefix before changing VRAM/CRAM/registers. Normal-screen operands
    /// were acquired by the clock; palette/effect state remains live.
    /// Horizontal gradation history survives successive flushes.
    pub(crate) fn scan_to(&mut self, sprites: &Vdp1, line: usize, end: usize) {
        self.scan_region(sprites, line, end, None);
    }
    /// `scan_to`, also recording each dot's `Tap` in `taps` if the region's
    /// composition is one a tap describes; `taps` is left empty otherwise.
    /// One instance serves both, so that the renderer's helpers keep their
    /// single caller and stay inlined.
    fn scan_region(
        &mut self,
        sprites: &Vdp1,
        line: usize,
        end: usize,
        taps: Option<&mut Vec<Tap>>,
    ) {
        let size = self.dimensions();
        #[cfg(any(test, feature = "video-worker"))]
        let restarted = size != self.scan_size;
        if size != self.scan_size {
            self.scan_size = size;
            self.scan_x = 0;
            self.scan_history = [[0; 3]; 2];
            self.scanning = vec![0; size.0 * size.1 * 4];
            for pixel in self.scanning.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
        }
        let y = if self.word(0) & 0xC0 == 0xC0 {
            line * 2 + usize::from(!self.odd)
        } else {
            line
        };
        if y >= size.1 {
            return;
        }
        let first = self.scan_x;
        let end = end.min(size.0);
        if end <= first {
            return;
        }
        // Table reload is a line-start event. Writes during active display
        // must not move this line's origin before it is sampled at HBlank.
        // The initial reset field, or a density change inside a line, has no
        // matching line-start latch and initializes here.
        if !self.rotation_line_ready(y) || self.line_tables.line != Some(y) {
            self.read_line_tables(y);
            self.beam_rendering = true;
            self.read_rotation_line(y, line == 0);
            self.beam_rendering = false;
        }
        self.rotation_read.line = Some(y);
        self.beam_rendering = true;
        let mut history = self.scan_history;
        let mut scanning = std::mem::take(&mut self.scanning);
        let result = self.render_region_into::<true>(
            Some(sprites),
            y,
            y + 1,
            first..end,
            &mut history,
            &mut scanning[(y * size.0 + first) * 4..(y * size.0 + end) * 4],
            taps,
        );
        self.scanning = scanning;
        self.scan_history = history;
        self.scan_x = end;
        self.rotation_read.line = None;
        self.beam_rendering = false;
        if let Err(error) = result {
            self.scan_error = Some(error);
        }
        #[cfg(any(test, feature = "video-worker"))]
        self.capture_software_row(y, restarted);
    }
    pub(crate) fn finish_field(&mut self) {
        self.completed_size = self.scan_size;
        self.completed_rows = (self.word(0) & 0xC0 == 0xC0).then_some(usize::from(!self.odd));
        self.completed = Some(match self.scan_error.take() {
            Some(error) => Err(error),
            None => Ok(self.scanning.clone()),
        });
    }
    /// The rows of the completed frame its last field wrote: even (0) or
    /// odd (1) in double-density interlace, where the other rows are the
    /// field before; `None` in every other mode.
    pub fn completed_field_rows(&self) -> Option<usize> {
        self.completed_rows
    }
    pub fn output_dimensions(&self) -> (usize, usize) {
        if self.completed.is_some() {
            self.completed_size
        } else {
            self.dimensions()
        }
    }
    /// ST-058 §2.4 tables2.1: double density doubles source lines; single
    /// density repeats the same image in alternating fields.
    pub fn dimensions(&self) -> (usize, usize) {
        let mode = self.word(0);
        let width = [320, 352, 640, 704][(mode & 3) as usize];
        let height = if mode & 4 != 0 {
            480
        } else {
            [224, 240, 256, 256][(mode >> 4 & 3) as usize] * if mode & 0xC0 == 0xC0 { 2 } else { 1 }
        };
        (width, height)
    }
    fn validate(&self) -> Result<(), String> {
        // Configuration validity depends only on guest registers and TV region,
        // not on the display slot, VRAM contents or acquired pixel operands.
        if self.validated_pal.get() == Some(self.pal) {
            return Ok(());
        }
        let mode = self.word(0);
        let unsupported = mode & !0x81F7 != 0
            || mode & 0xC0 == 0x40
            || (mode & 4 != 0 && mode & 0xC0 != 0)
            || (mode & 4 == 0 && mode & 0x30 == 0x30)
            || (mode & 4 == 0 && !self.pal && mode & 0x30 == 0x20)
            // BGON bit6 is unused (ST-058 §4.1), not an extra screen.
            // Retain debugger state but ignore this observed initialization bit.
            || self.word(0x20) & !0x1F7F != 0
            || self.word(0xE) & !0xB3FF != 0
            || self.word(0xE) >> 12 & 3 == 3
            || (self.word(0xE) & 0x8000 != 0 && self.word(0xE) & 0x3000 != 0x1000)
            || self.word(0xEC) & !0xF77F != 0;
        if unsupported {
            return Err("Unsupported VDP2 display, banking, layer or effects configuration".into());
        }
        if self.word(0xEC) & 0x8000 != 0
            && (self.word(0xE) & 0x3000 != 0 || self.gradation_screen().is_none())
        {
            return Err("Reserved VDP2 gradation screen or color RAM mode".into());
        }
        for layer in 0..4 {
            if self.word(0x20) & 0x20 != 0 || self.word(0x20) & (1 << layer) == 0 {
                continue;
            }
            let (ctl, format) = self.character_control(layer);
            if layer < 2 && self.word(0x98) >> (layer * 8) & 3 == 2 {
                return Err("Reserved VDP2 reduction display setting".into());
            }
            if mode & 6 != 0 && layer == 0 && format == 4 {
                return Err("VDP2 RGB888 NBG0 requires normal display mode".into());
            }
            if format
                > if layer == 0 {
                    4
                } else if layer == 1 {
                    3
                } else {
                    1
                }
            {
                return Err("Unsupported VDP2 character color format".into());
            }
            self.validate_special(layer, format)?;
            if !(layer < 2 && ctl & 2 != 0) && self.word(0x3A) >> (layer * 2) & 3 == 2 {
                return Err("Reserved VDP2 plane size".into());
            }
        }
        self.validate_rotation()?;
        self.validated_pal.set(Some(self.pal));
        Ok(())
    }
    fn validate_special(&self, id: usize, format: u16) -> Result<(), String> {
        let priority = self.word(0xEA) >> (id * 2) & 3;
        let calculate = self.word(0xEE) >> (id * 2) & 3;
        if priority == 3 || (format >= 3 && (priority == 2 || calculate == 2)) {
            return Err(
                "Reserved VDP2 special priority/color calculation mode for this format".into(),
            );
        }
        Ok(())
    }
    /// ST-058 §§10.3/11.2/12.3: special flags are properties of the sampled
    /// character/bitmap. Dot codes use waveform low bits before palette offsets.
    #[inline(always)]
    fn scroll_layer(&self, id: usize, format: u16, pixel: Pixel, flags: u16) -> Option<Layer> {
        let priority_register = if id == 4 { 0xFC } else { 0xF8 + id / 2 * 2 };
        let ratio_register = if id == 4 { 0x10C } else { 0x108 + id / 2 * 2 };
        let shift = if id == 4 { 0 } else { id % 2 * 8 };
        let mut priority = self.word(priority_register) >> shift & 7;
        let code_select = usize::from(self.word(0x24) & (1 << id) != 0) * 8;
        let dot = self.word(0x26) >> code_select & (1 << ((pixel.code & 15) >> 1)) != 0;
        match self.word(0xEA) >> (id * 2) & 3 {
            1 => priority = (priority & !1) | ((flags >> 1) & 1),
            2 => priority = (priority & !1) | u16::from(flags & 2 != 0 && dot),
            _ => (),
        }
        if priority == 0 {
            return None;
        }
        let special = match self.word(0xEE) >> (id * 2) & 3 {
            1 => flags & 1 != 0,
            2 => flags & 1 != 0 && dot,
            3 => format >= 3 || pixel.color_msb,
            _ => true,
        };
        Some(Layer {
            rgb: pixel.rgb,
            priority,
            ratio: self.word(ratio_register) >> shift & 31,
            calculate: self.word(0xEC) & (1 << id) != 0 && special,
            id,
            coefficient_color: None,
            palette: format < 3,
        })
    }
    #[inline(always)]
    fn palette(&self, index: usize) -> [u8; 3] {
        let mode = self.word(0xE) >> 12 & 3;
        if mode == 2 {
            let at = (index & 1023) * 4;
            [self.cram[at + 3], self.cram[at + 2], self.cram[at + 1]]
        } else {
            let at = (index & if mode == 0 { 1023 } else { 2047 }) * 2;
            rgb555(u16::from_be_bytes([self.cram[at], self.cram[at + 1]]))
        }
    }
    /// The last stage of composition. ST-058 §13.1: offset follows color
    /// calculation and uses the top screen's enable/select, never the
    /// lower screen's; §14.1: shadow follows both.
    #[inline(always)]
    fn finish_dot(
        &self,
        mut rgb: [u8; 3],
        second: [u8; 3],
        id: usize,
        ratio: u16,
        calculate: bool,
        shade: bool,
    ) -> [u8; 3] {
        if calculate {
            for (ch, value) in rgb.iter_mut().enumerate() {
                *value = if self.word(0xEC) & 0x100 != 0 {
                    u16::from(*value)
                        .saturating_add(u16::from(second[ch]))
                        .min(255) as u8
                } else {
                    ((u16::from(*value) * (31 - ratio) + u16::from(second[ch]) * (ratio + 1)) >> 5)
                        as u8
                };
            }
        }
        rgb = self.offset(rgb, id);
        if shade {
            rgb = rgb.map(|v| v >> 1);
        }
        rgb
    }
    /// `finish_dot` for a tap, whose ratio the caller has brought up to
    /// the registers.
    #[cfg_attr(not(any(test, feature = "video-worker")), allow(dead_code))]
    pub(crate) fn finish_tap(&self, tap: Tap) -> [u8; 3] {
        self.finish_dot(
            tap.top,
            tap.second,
            usize::from(tap.id),
            u16::from(tap.ratio),
            tap.calculate,
            tap.shade,
        )
    }
    fn offset(&self, mut rgb: [u8; 3], id: usize) -> [u8; 3] {
        if self.word(0x110) & (1 << id) != 0 {
            let base = if self.word(0x112) & (1 << id) == 0 {
                0x114
            } else {
                0x11A
            };
            for (ch, v) in rgb.iter_mut().enumerate() {
                let delta = (self.word(base + ch * 2) << 7) as i16 >> 7;
                *v = (i16::from(*v) + delta).clamp(0, 255) as u8;
            }
        }
        rgb
    }
    /// Whether `(x, y)` lies in the window enabled area selected by one WCTL
    /// byte. ST-058 §8.2: a transparency window makes its enabled area
    /// transparent, a color calculation window suppresses calculation there,
    /// and a rotation parameter window selects parameter B there. Each area
    /// bit picks the inside (0) or outside (1) of its window; with no window
    /// enabled, the whole screen is disabled under OR and enabled under AND.
    #[inline(always)]
    fn window(&self, control: u16, x: usize, y: usize, sprite: bool) -> bool {
        let and = control & 0x80 != 0;
        let mut result = and;
        for i in 0..2 {
            if control & (2 << (i * 2)) == 0 {
                continue;
            }
            let base = 0xC0 + i * 8;
            let (left, right) = if self.word(0xD8 + i * 4) & 0x8000 != 0 {
                self.window_data(i, y)
            } else {
                (self.word(base), self.word(base + 4))
            };
            // ST-058 table8.1: exclusive normal coordinates use H8..H0;
            // exclusive high resolution omits H0 and measures pairs of dots.
            let exclusive = self.word(0) & 4 != 0;
            let mask = if exclusive { 0x1FF } else { 0x3FF };
            let shift = u32::from(!exclusive && self.word(0) & 2 == 0);
            let window_x = if exclusive && self.word(0) & 2 != 0 {
                x / 2
            } else {
                x
            };
            let inside = window_x >= usize::from((left & mask) >> shift)
                && window_x <= usize::from((right & mask) >> shift)
                && y >= usize::from(self.word(base + 2))
                && y <= usize::from(self.word(base + 6));
            let enabled = inside != (control & (1 << (i * 2)) != 0);
            if and {
                result &= enabled;
            } else {
                result |= enabled;
            }
        }
        if control & 0x20 != 0 {
            let enabled = sprite != (control & 0x10 != 0);
            if and {
                result &= enabled;
            } else {
                result |= enabled;
            }
        }
        result
    }
    #[inline(always)]
    fn character_control(&self, layer: usize) -> (u16, u16) {
        if layer < 2 {
            let ctl = self.word(0x28) >> (layer * 8);
            (ctl, ctl >> 4 & if layer == 0 { 7 } else { 3 })
        } else {
            let ctl = self.word(0x2A) >> ((layer - 2) * 4);
            (ctl & 1, ctl >> 1 & 1)
        }
    }
    /// ST-058 §5.3, figs.5.4–5.8: packed enabled fields, relative X/Y,
    /// held X/zoom over the programmed line interval, and Y advancement only
    /// since the last table read. Vertical-cell entries are interleaved when both
    /// normal screens use them; mosaic takes precedence over cell scrolling.
    #[inline(always)]
    fn normal_coordinates(&self, layer: usize, x: usize, y: usize) -> Option<(usize, usize)> {
        let scroll = 0x70 + layer * 0x10;
        let control = self.word(0x9A) >> (layer * 8) & 0x3F;
        let interval = 1usize << (control >> 4);
        let fields = (control & 14).count_ones() as usize;
        let mut at = self.table_address(0xA0 + layer * 4) + y / interval * fields * 4;
        let mut sx = u64::from(self.long(scroll) & 0x7FFFF00);
        let mut sy = u64::from(self.long(scroll + 4) & 0x7FFFF00);
        let mut dx = self.long(scroll + 8) & 0x7FF00;
        if control & 2 != 0 {
            sx += u64::from(self.scroll_data(layer, 0, at)? & 0x7FFFF00);
            at += 4;
        }
        let dy = u64::from(self.long(scroll + 12) & 0x7FF00);
        if control & 4 != 0 {
            sy +=
                u64::from(self.scroll_data(layer, 1, at)? & 0x7FFFF00) + (y % interval) as u64 * dy;
            at += 4;
        } else {
            sy += y as u64 * dy;
        }
        if control & 8 != 0 {
            dx = self.scroll_data(layer, 2, at)? & 0x7FF00;
        }
        if control & 1 != 0 && self.word(0x22) & (1 << layer) == 0 {
            let both = self.word(0x9A) & 0x101 == 0x101;
            let cell_size = if self.word(0x28) >> (layer * 8) & 3 == 1 {
                16
            } else {
                8
            };
            let entry = x / cell_size * if both { 2 } else { 1 } + if both { layer } else { 0 };
            let address = self.table_address(0x9C) + entry * 4;
            if !self.cell_access(layer, address) {
                return None;
            }
            self.fetch_group((x / cell_size, 0));
            let value = u32::from(self.fetch_word(layer, 2, address)?) << 16
                | u32::from(self.fetch_word(layer, 2, address + 2)?);
            sy += u64::from(value & 0x7FFFF00);
        }
        Some((
            ((sx + x as u64 * u64::from(dx)) >> 16) as usize,
            (sy >> 16) as usize,
        ))
    }
    /// ST-058 §§4.6–4.8, figs.4.9/4.10, table4.8. A page covers 512²
    /// pixels regardless of character/name size. Plane selection precedes page,
    /// then character and cell addressing; character storage is always 32-byte units.
    fn tile(
        &self,
        layer: usize,
        ctl: u16,
        format: u16,
        x: usize,
        y: usize,
        linear_name: &mut Option<fetch::LinearName>,
    ) -> Option<(usize, usize, usize, u16)> {
        self.tile_map(layer, ctl, format, x, y, None, false, Some(linear_name))
    }
    #[allow(clippy::too_many_arguments)]
    fn tile_map(
        &self,
        layer: usize,
        ctl: u16,
        format: u16,
        x: usize,
        y: usize,
        parameter: Option<usize>,
        over: bool,
        linear_name: Option<&mut Option<fetch::LinearName>>,
    ) -> Option<(usize, usize, usize, u16)> {
        let size = if ctl & 1 == 0 { 8 } else { 16 };
        let pnc = self.word(0x30 + layer * 2);
        let one = pnc & 0x8000 != 0;
        let name_bytes = if one { 2 } else { 4 };
        let columns = 512 / size;
        let page_bytes = columns * columns * name_bytes;
        let plane_size = self.word(0x3A) >> parameter.map_or(layer * 2, |p| 8 + p * 4) & 3;
        let pages_x = if plane_size == 0 { 1 } else { 2 };
        let pages_y = if plane_size == 3 { 2 } else { 1 };
        let plane_x = 512 * pages_x;
        let plane_y = 512 * pages_y;
        let mask = if parameter.is_some() { 3 } else { 1 };
        let plane = ((x / plane_x) & mask) | (((y / plane_y) & mask) * (mask + 1));
        let map_register = parameter.map_or(0x40 + layer * 4, |p| 0x50 + p * 16);
        let map = self.word(map_register + (plane / 2) * 2) >> ((plane & 1) * 8) & 63;
        let bank = parameter.map_or_else(
            || self.word(0x3C) >> (layer * 4),
            |p| self.word(0x3E) >> (p * 4),
        ) & 7;
        let selection = usize::from((bank << 6) | map);
        let base = ((selection * page_bytes) & 0x7FFFF) & !(page_bytes * pages_x * pages_y - 1);
        let px = x % plane_x;
        let py = y % plane_y;
        let page = py / 512 * pages_x + px / 512;
        let name_index = (py % 512 / size) * columns + px % 512 / size;
        let at = base + page * page_bytes + name_index * name_bytes;
        // ST-058 §6.2: RBG1 names are read from B1; its characters from B0.
        // An address outside the selected bank cannot fetch display data.
        if !over && !self.name_access(layer, at, parameter.is_some()) {
            return None;
        }
        let name = if over {
            self.word(0xB8 + parameter.unwrap() * 2)
        } else {
            self.fetch_word(layer, 0, at)?
        };
        let (character, palette, flip) = if one || over {
            let aux = pnc & 0x4000 != 0;
            let number = usize::from(name & if aux { 0xFFF } else { 0x3FF });
            let character = if size == 8 {
                number | (usize::from(pnc & if aux { 0x1C } else { 0x1F }) << 10)
            } else {
                number << 2
                    | (usize::from(pnc & if aux { 0x10 } else { 0x1C }) << 10)
                    | usize::from(pnc & 3)
            };
            let palette = if format == 0 {
                (usize::from(name >> 12) * 16) | (usize::from(pnc & 0xE0) << 3)
            } else {
                usize::from(name & 0x7000) >> 4
            };
            (character, palette, if aux { 0 } else { name >> 10 & 3 })
        } else {
            let second = self.fetch_word(layer, 0, at + 2)?;
            if let Some(output) = linear_name {
                *output = Some((at, [name, second]));
            }
            (
                usize::from(second & 0x7FFF),
                usize::from(name & 0x7F) * 16,
                name >> 14 & 3,
            )
        };
        let mut cx = x % size;
        let mut cy = y % size;
        if flip & 1 != 0 {
            cx = size - 1 - cx;
        }
        if flip & 2 != 0 {
            cy = size - 1 - cy;
        }
        let cell = (cy / 8) * 2 + cx / 8;
        let cell_bytes = [32, 64, 128, 128, 256][usize::from(format)];
        let base = (character * 32 + cell * cell_bytes) & 0x7FFFF;
        if !self.character_access(
            layer,
            base,
            format,
            (!over).then_some(at),
            parameter.is_some(),
        ) {
            return None;
        }
        let special = if one || over {
            pnc >> 8 & 3
        } else {
            name >> 12 & 3
        };
        Some((base, (cy & 7) * 8 + (cx & 7), palette, special))
    }

    /// The limited compositor has already checked layer availability.
    /// For ordinary 16-color tiles at unit horizontal scale, only the
    /// mosaic group and source column vary across this span. A register
    /// write ends the span, even when it splits a mosaic group.
    fn four_bit_line(&self, layer: usize, mut y: usize) -> Option<FourBitLine> {
        // Exclude high resolution and any active window, including
        // AND with no inputs. Its initial value masks the whole line.
        if self.word(0) & 6 != 0
            || self.word(0x20) & (1 << layer) == 0
            || (self.word(0xD0 + (layer / 2) * 2) >> ((layer & 1) * 8)) & 0xAA != 0
        {
            return None;
        }
        let (control, format) = self.character_control(layer);
        if format != 0 {
            return None;
        }
        #[cfg(test)]
        if self.disable_cell_memo {
            return None;
        }
        let mut mosaic = 1;
        let size = self.word(0x22);
        if size & (1 << layer) != 0 {
            mosaic = usize::from((size >> 8) & 15) + 1;
            let my = usize::from(size >> 12) + 1;
            y = self.mosaic_y(layer, y);
            y -= y % my;
        }
        let (x, y) = if layer < 2 {
            if control & 2 != 0
                || self.word(0x9A) >> (layer * 8) & 15 != 0
                || self.long(0x78 + layer * 0x10) & 0x7FF00 != 0x10000
            {
                return None;
            }
            self.normal_coordinates(layer, 0, y)?
        } else {
            (
                usize::from(self.word(0x90 + (layer - 2) * 4) & 0x7FF),
                y + usize::from(self.word(0x92 + (layer - 2) * 4) & 0x7FF),
            )
        };
        Some(FourBitLine {
            x,
            y,
            mosaic,
            control,
            opaque: self.word(0x20) & (0x100 << layer) != 0,
            offset: usize::from(self.word(0xE4) >> (layer * 4) & 7) * 256,
        })
    }
    #[inline(always)]
    fn line_background(
        &self,
        layer: usize,
        x: usize,
        y: usize,
        sprite_window: bool,
        lines: &[Option<FourBitLine>; 4],
    ) -> Option<Layer> {
        let Some(line) = lines[layer] else {
            return self.background(layer, x, y, sprite_window);
        };
        let sx = line.x
            + if line.mosaic == 1 {
                x
            } else {
                x - x % line.mosaic
            };
        let (base, pixel, palette, special) =
            self.memoized_tile(layer, line.control, 0, sx, line.y)?;
        let pixel = self.color(layer, 0, base, pixel, line.offset, palette, line.opaque)?;
        self.scroll_layer(layer, 0, pixel, special)
    }
    #[inline(always)]
    fn background(&self, layer: usize, x: usize, y: usize, sprite_window: bool) -> Option<Layer> {
        if self.word(0x20) & 0x20 != 0
            || self.word(0x20) & (1 << layer) == 0
            || !self.normal_layer_available(layer)
            || self.window(
                self.word(0xD0 + (layer / 2) * 2) >> ((layer & 1) * 8),
                x,
                y,
                sprite_window,
            )
        {
            return None;
        }
        let (base, pixel, palette, special, format) = self.normal_sample(layer, x, y)?;
        let opaque = self.word(0x20) & (0x100 << layer) != 0;
        let offset = usize::from(self.word(0xE4) >> (layer * 4) & 7) * 256;
        let pixel = self.color(layer, format, base, pixel, offset, palette, opaque)?;
        self.scroll_layer(layer, format, pixel, special)
    }
    // Address generation is shared by acquisition and scanout. It does not
    // depend on windows, priority, palette contents or framebuffer requests.
    #[inline(always)]
    fn normal_sample(
        &self,
        layer: usize,
        mut x: usize,
        mut y: usize,
    ) -> Option<fetch::NormalSample> {
        if let Some(sample) = self.scheduled_sample(layer) {
            return sample;
        }
        if let Some(sample) = self.planned_sample(layer) {
            return Some(sample);
        }
        if let Some(sample) = self.linear_tile_sample(layer, x, y) {
            return Some(sample);
        }
        // ST-058 §2.1 p.13: exclusive high resolution alternates the two
        // normal screens. Guest increments of two and NBG1's +1 scroll
        // produce adjacent source dots, not two full-width overlaid layers.
        if self.word(0) & 6 == 6 {
            if layer != x & 1 {
                return None;
            }
            x /= 2;
        }
        if self.word(0x22) & (1 << layer) != 0 {
            let mx = usize::from(self.word(0x22) >> 8 & 15) + 1;
            let my = usize::from(self.word(0x22) >> 12) + 1;
            x -= x % mx;
            // §4.11: selected screens use a single-density picture. Y is
            // still an output row here; quantize in field-line units.
            y = self.mosaic_y(layer, y);
            y -= y % my;
        }
        let (ctl, format) = self.character_control(layer);
        let (sx, sy) = if layer < 2 {
            self.normal_coordinates(layer, x, y)?
        } else {
            (
                x + usize::from(self.word(0x90 + (layer - 2) * 4) & 0x7FF),
                y + usize::from(self.word(0x92 + (layer - 2) * 4) & 0x7FF),
            )
        };
        self.fetch_group((sx / 8, sy));
        let mut linear_name = None;
        let (base, pixel, palette, special) = if layer < 2 && ctl & 2 != 0 {
            let width = if ctl & 8 == 0 { 512 } else { 1024 };
            let height = if ctl & 4 == 0 { 256 } else { 512 };
            (
                usize::from(self.word(0x3C) >> (layer * 4) & 7) * 0x20000,
                (sy % height) * width + sx % width,
                usize::from(self.word(0x2C) >> (layer * 8) & 7) * 256,
                self.word(0x2C) >> (layer * 8 + 4) & 3,
            )
        } else if self.line_rendering_lookup() {
            self.memoized_tile(layer, ctl, format, sx, sy)?
        } else {
            self.tile(layer, ctl, format, sx, sy, &mut linear_name)?
        };
        if layer < 2 && ctl & 2 != 0 {
            let address = Self::dot_address(base, pixel, format);
            if !self.character_access(layer, address, format, None, false) {
                return None;
            }
        }
        let sample = (base, pixel, palette, special, format);
        self.plan_sample(layer, sample);
        self.plan_linear_tile(layer, x, y, sx, sample, linear_name);
        Some(sample)
    }
    /// `tile` for one of the eight dots of a source group. The group's
    /// first dot performs the lookup, including its name reads; the others
    /// would re-read the same retained pattern-name words, which changes
    /// nothing, and reach the same character row.
    #[inline(always)]
    fn memoized_tile(
        &self,
        layer: usize,
        ctl: u16,
        format: u16,
        sx: usize,
        sy: usize,
    ) -> Option<(usize, usize, usize, u16)> {
        #[cfg(test)]
        if self.disable_cell_memo {
            return self.tile(layer, ctl, format, sx, sy, &mut None);
        }
        let key = (sx / 8, sy, ctl, format);
        let memo = &self.cell_memo[layer];
        let cell = match memo.get() {
            Some(m) if m.key == key => m.cell,
            _ => {
                let cell = self.tile(layer, ctl, format, sx, sy, &mut None).map(
                    |(base, pixel, palette, special)| {
                        // Flipped dots count down from 7; the row is shared.
                        (base, pixel & !7, pixel & 7 != sx & 7, palette, special)
                    },
                );
                memo.set(Some(CellMemo { key, cell }));
                cell
            }
        };
        let (base, row, flip, palette, special) = cell?;
        let dot = if flip { 7 - (sx & 7) } else { sx & 7 };
        Some((base, row + dot, palette, special))
    }
    // Keep output geometry and unaffected screens in the hardware TV mode.
    // See docs/vdp2-mosaic.md for the field/output/source coordinate table.
    fn mosaic_y(&self, layer: usize, y: usize) -> usize {
        if self.word(0) & 0xC0 == 0xC0 && self.word(0x22) & (1 << layer) != 0 {
            y / 2
        } else {
            y
        }
    }
    /// ST-058 §4.5 p.60: the color decoder shares resources across layers.
    /// Raising NBG0/1's color depth disables the documented companion layer,
    /// regardless of its priority or whether that first layer is transparent.
    #[inline(always)]
    fn normal_layer_available(&self, layer: usize) -> bool {
        let n0 = self.character_control(0).1;
        let n1 = self.character_control(1).1;
        match layer {
            1 => n0 != 4,
            2 => n0 < 2,
            3 => n0 != 4 && n1 < 2,
            _ => true,
        }
    }
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn color(
        &self,
        layer: usize,
        format: u16,
        base: usize,
        pixel: usize,
        offset: usize,
        palette: usize,
        opaque: bool,
    ) -> Option<Pixel> {
        let (rgb, code, color_msb) = match format {
            0 => {
                let byte = self.fetch_byte(layer, base + pixel / 2)?;
                let index = usize::from(if pixel & 1 == 0 { byte >> 4 } else { byte & 15 });
                if index == 0 && !opaque {
                    return None;
                }
                let address = offset + palette + index;
                (
                    self.palette(address),
                    index as u16,
                    self.palette_msb(address),
                )
            }
            1 => {
                let index = usize::from(self.fetch_byte(layer, base + pixel)?);
                if index == 0 && !opaque {
                    return None;
                }
                let address = offset + (palette & 0x700) + index;
                (
                    self.palette(address),
                    index as u16,
                    self.palette_msb(address),
                )
            }
            2 => {
                let index = usize::from(self.fetch_word(layer, 1, base + pixel * 2)? & 2047);
                if index == 0 && !opaque {
                    return None;
                }
                (
                    self.palette(offset + index),
                    index as u16,
                    self.palette_msb(offset + index),
                )
            }
            3 => {
                let color = self.fetch_word(layer, 1, base + pixel * 2)?;
                if color & 0x8000 == 0 && !opaque {
                    return None;
                }
                (rgb555(color), 0, true)
            }
            _ => {
                let a = self.fetch_word(layer, 1, base + pixel * 4)?;
                let b = self.fetch_word(layer, 1, base + pixel * 4 + 2)?;
                if a & 0x8000 == 0 && !opaque {
                    return None;
                }
                ([b as u8, (b >> 8) as u8, a as u8], 0, true)
            }
        };
        Some(Pixel {
            rgb,
            code,
            color_msb,
        })
    }
    fn dot_address(base: usize, pixel: usize, format: u16) -> usize {
        base + match format {
            0 => pixel / 2,
            1 => pixel,
            2 | 3 => pixel * 2,
            _ => pixel * 4,
        }
    }
    fn render(&self, sprites: Option<&Vdp1>) -> Result<Vec<u8>, String> {
        self.render_lines(sprites, 0, self.dimensions().1)
    }
    fn render_lines(
        &self,
        sprites: Option<&Vdp1>,
        first: usize,
        end: usize,
    ) -> Result<Vec<u8>, String> {
        self.render_region::<true>(
            sprites,
            first,
            end,
            0..self.dimensions().0,
            &mut [[0; 3]; 2],
        )
    }
    fn render_region<const LIMITED: bool>(
        &self,
        sprites: Option<&Vdp1>,
        first: usize,
        end: usize,
        columns: std::ops::Range<usize>,
        history: &mut [[u8; 3]; 2],
    ) -> Result<Vec<u8>, String> {
        let mut pixels = vec![0; columns.len() * (end - first) * 4];
        self.render_region_into::<LIMITED>(
            sprites,
            first,
            end,
            columns,
            history,
            &mut pixels,
            None,
        )?;
        Ok(pixels)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_region_into<const LIMITED: bool>(
        &self,
        sprites: Option<&Vdp1>,
        first: usize,
        end: usize,
        columns: std::ops::Range<usize>,
        history: &mut [[u8; 3]; 2],
        pixels: &mut [u8],
        taps: Option<&mut Vec<Tap>>,
    ) -> Result<(), String> {
        for memo in &self.cell_memo {
            memo.set(None);
        }
        let (_, height) = self.dimensions();
        let width = columns.len();
        if self.word(0) & 0x8000 == 0 && self.word(0) & 0x100 == 0 {
            *history = if width == 1 {
                [history[1], [0; 3]]
            } else {
                [[0; 3]; 2]
            };
            for p in pixels.as_chunks_mut::<4>().0 {
                *p = [0, 0, 0, 255];
            }
            return Ok(());
        }
        self.validate()?;
        let gradation = self.gradation_screen();
        // Only extended calculation and gradation consume the third/fourth
        // image. Preserve their complete stack; ordinary blending needs two,
        // and disabled calculation needs only the highest-priority screen.
        let ranks = if LIMITED && gradation.is_none() {
            if self.word(0xEC) & 0x7F == 0 {
                1
            } else if self.word(0xEC) & 0x400 == 0 {
                2
            } else {
                4
            }
        } else {
            4
        };
        // Gradation and extended calculation take more than two images,
        // and gradation gives the second one the top's ratio. Limited
        // stacks have neither.
        let mut taps = taps.filter(|_| ranks < 4);
        let mut candidates = [(0u16, 0u8); 6];
        if ranks < 4 {
            let enabled = self.word(0x20);
            for (screen, candidate) in candidates.iter_mut().enumerate() {
                let (id, tie, present) = match screen {
                    0 => (4, 5, enabled & 0x10 != 0 && self.word(0) & 4 == 0),
                    1 => (0, 4, enabled & 0x20 != 0 && self.word(0) & 4 == 0),
                    _ => {
                        let id = screen - 2;
                        (
                            id,
                            4 - id,
                            enabled & 0x20 == 0
                                && enabled & (1 << id) != 0
                                && self.normal_layer_available(id),
                        )
                    }
                };
                let priority_register = if id == 4 { 0xFC } else { 0xF8 + id / 2 * 2 };
                let shift = if id == 4 { 0 } else { id % 2 * 8 };
                let mut priority = self.word(priority_register) >> shift & 7;
                if self.word(0xEA) >> (id * 2) & 3 != 0 {
                    priority |= 1;
                }
                let key = if present && priority != 0 {
                    priority * 8 + tie as u16
                } else {
                    0
                };
                *candidate = (key, screen as u8);
            }
            candidates.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
        }
        for y in first..end {
            // The manuals do not define the two pre-display pipeline samples.
            // Use black at the left border, reset every scanline; never carry
            // pixels from the previous line or the previous rendered frame.
            if columns.start == 0 {
                *history = [[0u8; 3]; 2];
            }
            let back = if self.beam_rendering {
                self.line_tables.back
            } else {
                self.vword(self.line_address(
                    0xAC,
                    if self.word(0) & 0x8000 == 0 {
                        height - 1
                    } else {
                        y
                    },
                ))
            };
            // No slot plan, scheduled samples or rotation borrowing NBG0.
            let lines = if ranks < 4 && self.line_rendering_lookup() && self.word(0x20) & 0x20 == 0
            {
                std::array::from_fn(|layer| self.four_bit_line(layer, y))
            } else {
                [None; 4]
            };
            for x in columns.clone() {
                self.display_fetch.pixel.set(x);
                if self.word(0) & 0x8000 == 0 {
                    pixels[((y - first) * width + x - columns.start) * 4..][..4]
                        .copy_from_slice(&[rgb555(back)[0], rgb555(back)[1], rgb555(back)[2], 255]);
                    continue;
                }
                let sprite_window = self.sprite_window(sprites, x, y);
                let sprite = sprites.map(|s| self.sprite(s, x, y)).unwrap_or_default();
                let back = Layer {
                    rgb: rgb555(back),
                    id: 5,
                    ratio: self.word(0x10E) >> 8 & 31,
                    ..Layer::default()
                };
                let mut images = [back; 4];
                let mut gradation_rgb = [0; 3];
                if ranks < 4 {
                    let mut keys = [0; 2];
                    if let Some(layer) = sprite.layer {
                        if ranks == 1 {
                            insert_visible_layer::<1>(&mut images, &mut keys, layer, 6);
                        } else {
                            insert_visible_layer::<2>(&mut images, &mut keys, layer, 6);
                        }
                    }
                    // Physical operands were acquired by the clock even when
                    // the image is hidden. Decode RGB only while a screen's
                    // maximum priority/tie key can enter the required stack.
                    for &(bound, screen) in &candidates {
                        if bound <= keys[ranks - 1] {
                            break;
                        }
                        let layer = match screen {
                            0 => self.rotation(x, y, sprite_window),
                            1 => self.rotation1(x, y, sprite_window),
                            _ => self.line_background(
                                usize::from(screen - 2),
                                x,
                                y,
                                sprite_window,
                                &lines,
                            ),
                        };
                        if let Some(layer) = layer {
                            let tie = bound & 7;
                            if ranks == 1 {
                                insert_visible_layer::<1>(&mut images, &mut keys, layer, tie);
                            } else {
                                insert_visible_layer::<2>(&mut images, &mut keys, layer, tie);
                            }
                        }
                    }
                } else {
                    for layer in [
                        self.background(3, x, y, sprite_window),
                        self.background(2, x, y, sprite_window),
                        self.background(1, x, y, sprite_window),
                        self.background(0, x, y, sprite_window),
                        self.rotation1(x, y, sprite_window),
                        self.rotation(x, y, sprite_window),
                        sprite.layer,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        if Some(layer.id) == gradation {
                            gradation_rgb = layer.rgb;
                        }
                        insert_layer::<4>(&mut images, layer);
                    }
                }
                let [top, mut second, mut third, mut fourth] = images;
                // ST-058 §12.2/fig.12.4: the selected screen's horizontal
                // samples are collected even when it is hidden by other
                // screens. Only a top/second selected image replaces second;
                // top, its enable, ratio and offset selection remain intact.
                if gradation.is_some_and(|id| top.id == id || second.id == id) {
                    second.rgb = std::array::from_fn(|ch| {
                        ((u16::from(history[0][ch])
                            + u16::from(history[1][ch])
                            + 2 * u16::from(gradation_rgb[ch]))
                            >> 2) as u8
                    });
                    if Some(top.id) == gradation {
                        second.ratio = top.ratio;
                    }
                }
                *history = [history[1], gradation_rgb];
                // ST-058 §§7.1/11.3: LNCL is inserted immediately below
                // an enabled top screen. It never appears by itself or takes
                // part in priority selection. Sprite enable uses bit 5, while
                // the compositor reserves id 5 for the back screen.
                let line_bit = if top.id == 6 { 5 } else { top.id };
                let inserted =
                    gradation.is_none() && top.id != 5 && self.word(0xE8) & (1 << line_bit) != 0;
                if inserted {
                    let mut index = if self.beam_rendering {
                        self.line_tables.color
                    } else {
                        self.vword(self.line_address(0xA8, y))
                    } & 0x7FF;
                    if let Some(low) = top.coefficient_color {
                        index = (index & 0x780) | low;
                    }
                    fourth = third;
                    third = second;
                    second = Layer {
                        rgb: self.palette(usize::from(index)),
                        ratio: self.word(0x10E) & 31,
                        id: 7,
                        palette: true,
                        ..Layer::default()
                    };
                }
                let calculate =
                    top.calculate && !self.window(self.word(0xD6) >> 8, x, y, sprite_window);
                if calculate && gradation.is_none() && self.word(0xEC) & 0x400 != 0 {
                    second.rgb = self.extended_color(second, third, fourth, inserted);
                }
                // §12.1: CCRTMD chooses the ratio of the second image;
                // calculation enable always belongs to the top image.
                let rated = self.word(0xEC) & 0x200 != 0;
                let ratio = if rated { second.ratio } else { top.ratio };
                let shade = (sprite.shade_sprite && top.id == 6)
                    || (sprite.shadow_priority.is_some_and(|p| p >= top.priority)
                        && self.word(0xE2) & (1 << top.id) != 0);
                if let Some(taps) = &mut taps {
                    let source = if rated { second.id } else { top.id };
                    taps.push(Tap {
                        top: top.rgb,
                        second: second.rgb,
                        id: top.id as u8,
                        source: if source == 6 {
                            8 + sprite.ratio
                        } else {
                            source as u8
                        },
                        ratio: ratio as u8,
                        calculate,
                        shade,
                    });
                }
                let rgb = self.finish_dot(top.rgb, second.rgb, top.id, ratio, calculate, shade);
                let p = &mut pixels[((y - first) * width + x - columns.start) * 4..][..4];
                p[..3].copy_from_slice(&rgb);
                p[3] = 255;
            }
        }
        Ok(())
    }

    /// ST-058 §12.2 CCCTL BOKEN/BOKN; RBG1 shares NBG0's screen ID.
    fn gradation_screen(&self) -> Option<usize> {
        if self.word(0xEC) & 0x8000 == 0 {
            return None;
        }
        match self.word(0xEC) >> 12 & 7 {
            0 => Some(6), // VDP1 sprite screen
            1 => Some(4), // RBG0
            2 => Some(0), // NBG0 / RBG1
            4 => Some(1), // NBG1 / EXBG
            5 => Some(2), // NBG2
            6 => Some(3), // NBG3
            _ => None,
        }
    }

    /// ST-058 §12.1 fig.12.3/table12.2: lower-screen enables are the
    /// unqualified CCCTL bits; SFCCMD conditions apply only to the top image.
    fn extended_color(
        &self,
        second: Layer,
        third: Layer,
        fourth: Layer,
        inserted: bool,
    ) -> [u8; 3] {
        let enabled = |layer: Layer| {
            layer.id != 5 && self.word(0xEC) & (1 << if layer.id == 7 { 5 } else { layer.id }) != 0
        };
        let mode0 = self.word(0xE) & 0x3000 == 0;
        let weights = if !enabled(second) || (!mode0 && third.palette) {
            [4, 0, 0]
        } else if inserted && enabled(third) && (mode0 || !fourth.palette) {
            [2, 1, 1]
        } else {
            [2, 2, 0]
        };
        // The 1997 Sega HTML §12.1/table12.2 corrects the older PDF's mode0
        // 2:1:0 entry to 2:1:1, also agreeing with fig.12.3's fourth input.
        std::array::from_fn(|ch| {
            ((u16::from(second.rgb[ch]) * weights[0]
                + u16::from(third.rgb[ch]) * weights[1]
                + u16::from(fourth.rgb[ch]) * weights[2])
                >> 2) as u8
        })
    }
}

#[cfg(test)]
mod display_tests {
    use super::*;
    #[test]
    fn initialization_stores_do_not_clear_external_latches_or_change_counters() {
        let mut v = Vdp2::default();
        v.write16(VDP2 + 2, 0x200).unwrap();
        v.counters(123, 45);
        v.external_latch();
        v.counters(234, 67);
        for offset in [4, 8, 0xA, 0xC, 0xFE] {
            v.write16(VDP2 + offset, 0xffff).unwrap();
        }
        assert_eq!(v.read16(VDP2 + 8), Ok(123));
        assert_eq!(v.read16(VDP2 + 0xA), Ok(45));
        assert_ne!(v.read16(VDP2 + 4).unwrap() & 0x200, 0);
        assert_eq!(v.read16(VDP2 + 4).unwrap() & 0x200, 0);
        v.external_latch();
        assert_eq!(v.read16(VDP2 + 8), Ok(234));
        assert_eq!(v.read16(VDP2 + 0xA), Ok(67));
    }

    #[test]
    fn display_validation_covers_standard_tv_reserved_and_monitor_encodings() {
        let mut v = Vdp2::default();
        for (mode, pal, valid) in [
            (0x8000, false, true),
            (0x8012, false, true),
            (0x8023, true, true),
            (0x80A2, true, true),
            (0x80E3, true, true),
            (0x8004, false, true),
            (0x8007, false, true),
            (0x8020, false, false),
            (0x8030, true, false),
            (0x8040, false, false),
            (0x8084, false, false),
            (0x8200, false, false),
        ] {
            v.pal = pal;
            v.write16(VDP2, mode).unwrap();
            assert_eq!(v.framebuffer().is_ok(), valid, "{mode:X},pal={pal}");
        }
    }
    #[test]
    fn blank_border_uses_lowermost_back_color_and_hires_windows_keep_dot_precision() {
        let mut v = Vdp2::default();
        v.write16(VDP2 + 0xAC, 0x8003).unwrap();
        v.vram[0x60000..0x60002].copy_from_slice(&0x801fu16.to_be_bytes());
        v.vram[0x601BE..0x601C0].copy_from_slice(&0xfc00u16.to_be_bytes()); // line223
        v.write16(VDP2, 0x8100).unwrap();
        assert_eq!(&v.framebuffer().unwrap()[..4], [255, 0, 0, 255]);
        v.write16(VDP2, 0x100).unwrap();
        assert!(
            v.framebuffer()
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [0, 0, 255, 255])
        );
        v.write16(VDP2, 0).unwrap();
        assert!(
            v.framebuffer()
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [0, 0, 0, 255])
        );
        for (mode, left, right) in [
            (0x8000, 2, 4),
            (0x8002, 4, 8),
            (0x8004, 4, 8),
            (0x8005, 4, 8),
            (0x8006, 8, 17),
            (0x8007, 8, 17),
        ] {
            v.write16(VDP2, mode).unwrap();
            v.write16(VDP2 + 0xC0, 4).unwrap();
            v.write16(VDP2 + 0xC4, 8).unwrap();
            v.write16(VDP2 + 0xC6, 223).unwrap();
            assert!(!v.window(2, left - 1, 0, false));
            assert!(v.window(2, left, 0, false));
            assert!(v.window(2, right, 0, false));
            assert!(!v.window(2, right + 1, 0, false));
        }
    }
}
