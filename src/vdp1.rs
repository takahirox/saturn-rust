//! Original VDP1 command processor. Behavioral source: Sega ST-013-R3 §§2–7.
//! Commands advance on emulated clocks, never on framebuffer inspection. Pixel
//! coverage uses integer ruled quadrilaterals. Raster traversal retains its
//! position between clocks so CPU accesses, stops and frame changes can observe
//! partial drawing rather than an atomically completed raster row.
use crate::bus::BusError;

pub const VRAM: u32 = 0x05C0_0000;
pub const FRAMEBUFFER: u32 = 0x05C8_0000;
pub const REGISTERS: u32 = 0x05D0_0000;
pub const VRAM_SIZE: usize = 0x80000;
pub const BUFFER_SIZE: usize = 0x40000;
/// Owned readout state for the optional renderer-domain experiment.
#[cfg(any(test, feature = "video-worker"))]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct DisplaySurface {
    pub mode: u16,
    pub bytes: Vec<u8>,
}
const COMMAND_CLOCKS: u32 = 32;
const COMMAND_WORD_CLOCKS: u32 = COMMAND_CLOCKS / 16;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Point {
    x: i32,
    y: i32,
}
impl Point {
    fn valid(self, bound: i32) -> bool {
        (-bound..bound).contains(&self.x) && (-bound..bound).contains(&self.y)
    }

    fn lerp(self, b: Self, n: i32, d: i32) -> Self {
        Self {
            x: lerp(self.x, b.x, n, d),
            y: lerp(self.y, b.y, n, d),
        }
    }
    fn distance(self, b: Self) -> i32 {
        (self.x - b.x).abs().max((self.y - b.y).abs())
    }
}
fn lerp(a: i32, b: i32, n: i32, d: i32) -> i32 {
    if d == 0 || a == b {
        a
    } else {
        a + (b - a) * n / d
    }
}

#[cfg_attr(test, derive(PartialEq, Eq))]
#[derive(serde::Serialize, serde::Deserialize)]
struct Drawing {
    command: [u16; 16],
    points: [Point; 4],
    shade: [[i32; 3]; 4],
    shade_read: usize,
    lookup: [u16; 16],
    lookup_read: usize,
    texture: Option<(usize, u16)>,
    /// Dot clocks plotted since the current character word arrived. The
    /// character port is separate from the framebuffer (ST-013 §2.1), so
    /// the next word's two-clock read overlaps up to two of these clocks.
    overlap: u32,
    row: i32,
    rows: i32,
    line: Option<RasterLine>,
    clip: Option<[Point; 2]>,
}
impl Drawing {
    fn state_valid(&self, pending_pixel: bool) -> bool {
        let kind = self.command[0] & 15;
        // Vertices start as signed 13-bit coordinates. Zoom and the local
        // origin can each add one more coordinate before interpolation.
        if !self.points.iter().all(|p| p.valid(3 * 4096))
            || self
                .clip
                .is_some_and(|clip| !clip.iter().all(|p| p.valid(4096)))
            || !self.shade.iter().flatten().all(|v| (-16..16).contains(v))
            || self.shade_read > self.shade.len()
            || self.lookup_read > self.lookup.len()
            || self.overlap > COMMAND_WORD_CLOCKS
            || self
                .texture
                .is_some_and(|(a, _)| a >= VRAM_SIZE || a & 1 != 0)
            || (kind <= 2 && (self.command[5] & 0x3f00 == 0 || self.command[5] & 255 == 0))
        {
            return false;
        }
        let p = &self.points;
        let rows = match kind {
            6 => 0,
            5 => 3,
            0..=2 | 4 => p[0].distance(p[3]).max(p[1].distance(p[2])),
            _ => return false,
        };
        if self.rows != rows || !(0..=rows).contains(&self.row) {
            // A final shadow/translucency write can outlive its raster row.
            return self.rows == rows
                && self.row == rows + 1
                && pending_pixel
                && self.line.is_none();
        }
        let Some(line) = &self.line else { return true };
        // Derive the legal traversal and texture cursor from the retained
        // operands, without consulting VRAM that the guest may have changed.
        let mut expected = Vdp1::raster_line(self);
        if !(expected.dot..=expected.last).contains(&line.dot) || line.end_codes > 1 {
            return false;
        }
        expected.dot = line.dot;
        if expected.textured {
            expected.texture = Some(TextureLine::new(&self.command, &expected));
        }
        expected.anti_aliased = line.anti_aliased;
        expected.end_codes = line.end_codes;
        expected.end_code_dot = line.end_code_dot;
        *line == expected
    }

    fn tables_pending(&self) -> bool {
        self.shade_read < 4 || self.lookup_read < 16
    }
    #[inline(always)]
    fn texture_address(&self, control: u16) -> Option<usize> {
        if self.command[0] & 15 > 2 {
            return None;
        }
        let line;
        let current = match &self.line {
            Some(current) => current,
            None => {
                line = Vdp1::raster_line(self);
                &line
            }
        };
        if current.dot > current.last {
            return None;
        }
        let (pixel, _) = Vdp1::texture_coordinates(&self.command, current, control);
        let mode = self.command[2] >> 3 & 7;
        let offset = match mode {
            0 | 1 => pixel / 2,
            2..=4 => pixel,
            5 => pixel * 2,
            // Colour modes 6 and 7 are prohibited (§6.3, colour mode). The
            // reference VDP1 reads the first word of VRAM for every dot and
            // decodes it as an RGB dot (Mednafen/Beetle Saturn `TexFetch`).
            _ => return Some(0),
        };
        Some((usize::from(self.command[4]) * 8 + offset) & (VRAM_SIZE - 2))
    }
    #[inline(always)]
    fn texture_pending(&self, control: u16) -> bool {
        self.texture_address(control)
            .is_some_and(|address| self.texture.is_none_or(|(old, _)| old != address))
    }
}

#[derive(PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct RasterLine {
    a: Point,
    b: Point,
    uv0: (i32, i32),
    uv1: (i32, i32),
    shade0: [i32; 3],
    shade1: [i32; 3],
    textured: bool,
    dot: i32,
    last: i32,
    end_codes: u8,
    /// Character dot of the last end code counted: an expanded dot repeats
    /// one read and is counted once.
    end_code_dot: Option<usize>,
    texture: Option<TextureLine>,
    /// Sprite and polygon rows fill each diagonal step with one extra dot.
    anti_alias: bool,
    /// The extra dot before `dot` has been drawn.
    anti_aliased: bool,
}

/// Exact quotient/remainder stepping of the existing texture formula. The
/// signed increment also handles pre-clipping's reversed traversal. Division
/// occurs only when entering a line, not at each acquisition/drawing query.
#[derive(PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct TextureLine {
    u: i32,
    remainder: i32,
    quotient: i32,
    increment: i32,
    denominator: i32,
    source: usize,
    row: usize,
    filtered: bool,
}
impl TextureLine {
    fn new(c: &[u16; 16], line: &RasterLine) -> Self {
        let width = i32::from(c[5] >> 8 & 63) * 8;
        let steps = line.a.distance(line.b);
        let filtered = c[2] & 0x1000 != 0 && steps + 1 < width;
        let source = if filtered { width / 2 } else { width };
        let reverse = line.uv0.0 > line.uv1.0;
        let dot = if reverse { steps - line.dot } else { line.dot };
        let (scale, bias, denominator) = if source > steps + 1 {
            (2 * source, source, 2 * (steps + 1))
        } else if steps == 0 {
            (0, 0, 1)
        } else {
            (2 * (source - 1), steps - 1, 2 * steps)
        };
        let numerator = scale * dot + bias;
        let increment = if reverse { -scale } else { scale };
        // Every textured raster row has constant V. Pre-clipping swaps the
        // endpoints but preserves that row; flip bits are command-latched.
        debug_assert_eq!(line.uv0.1, line.uv1.1);
        let v = if c[0] & 0x20 != 0 {
            i32::from(c[5] & 255) - 1 - line.uv0.1
        } else {
            line.uv0.1
        };
        Self {
            u: numerator / denominator,
            remainder: numerator % denominator,
            quotient: increment.div_euclid(denominator),
            increment: increment.rem_euclid(denominator),
            denominator,
            source: source as usize,
            row: (v * width) as usize,
            filtered,
        }
    }
    fn advance(&mut self) {
        self.u += self.quotient;
        self.remainder += self.increment;
        if self.remainder >= self.denominator {
            self.remainder -= self.denominator;
            self.u += 1;
        }
    }
    #[inline(always)]
    fn pixel(&self, c: &[u16; 16], control: u16) -> usize {
        let mut u = self.u as usize;
        if c[0] & 0x10 != 0 {
            u = self.source - 1 - u;
        }
        if self.filtered {
            u = 2 * u + usize::from(control & 0x10 != 0);
        }
        self.row + u
    }
}

impl RasterLine {
    /// ST-013-R3 §6.3 p.83/fig.6.6: reject separated lines. Only
    /// horizontal/vertical lines may start at the clipping boundary; keep
    /// the original interpolation denominator and texture/shading endpoints.
    fn preclip(&mut self, [low, high]: [Point; 2]) {
        if low.x > high.x
            || low.y > high.y
            || self.a.x.max(self.b.x) < low.x
            || self.a.x.min(self.b.x) > high.x
            || self.a.y.max(self.b.y) < low.y
            || self.a.y.min(self.b.y) > high.y
        {
            self.last = -1;
            return;
        }
        if self.a.x != self.b.x && self.a.y != self.b.y {
            return;
        }
        let inside = |p: Point| p.x >= low.x && p.x <= high.x && p.y >= low.y && p.y <= high.y;
        // Starting at the inside endpoint avoids reading end codes from the
        // clipped side. UVs and Gouraud endpoints follow the inverted line.
        if !inside(self.a) && inside(self.b) {
            std::mem::swap(&mut self.a, &mut self.b);
            std::mem::swap(&mut self.uv0, &mut self.uv1);
            std::mem::swap(&mut self.shade0, &mut self.shade1);
        }
        let (a, b, low, high) = if self.a.y == self.b.y {
            (self.a.x, self.b.x, low.x, high.x)
        } else {
            (self.a.y, self.b.y, low.y, high.y)
        };
        if b >= a {
            self.dot = (low - a).max(0);
            self.last = self.last.min(high - a);
        } else {
            self.dot = (a - high).max(0);
            self.last = self.last.min(a - low);
        }
    }
}

#[cfg_attr(test, derive(PartialEq, Eq))]
#[derive(serde::Serialize, serde::Deserialize)]
struct PendingPixel {
    buffer: usize,
    address: usize,
    color: Option<u16>,
    clocks: u32,
}

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(PartialEq, Eq))]
#[derive(serde::Serialize, serde::Deserialize)]
struct EraseArea {
    buffer: usize,
    width: usize,
    bytes: usize,
    color: u16,
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
}
impl EraseArea {
    fn state_valid(self) -> bool {
        self.buffer < 2
            && matches!((self.width, self.bytes), (512, 1 | 2) | (1024, 1))
            && self.right <= self.width
            && self.right.is_multiple_of(2)
            && self.bottom <= BUFFER_SIZE / (self.width * self.bytes)
    }
}
/// Blank-erase clocks spent before each row's first word (Mednafen).
const ROW_ERASE_SETUP: u32 = 8;

#[cfg_attr(test, derive(PartialEq, Eq))]
#[derive(serde::Serialize, serde::Deserialize)]
struct Erasing {
    area: EraseArea,
    x: usize,
    y: usize,
    period: u32,
    capacity: u32,
    phase: u32,
    words_left: u32,
    /// Opportunities still spent on the current row's setup.
    row_wait: u32,
}

/// Front-buffer bytes changed since the journal was last taken. Only the
/// bytes' final values matter to the consumer, which applies a whole drain
/// at once, so the drain reads them from the front when it is taken.
#[cfg(any(test, feature = "video-worker"))]
#[cfg_attr(test, derive(PartialEq, Eq))]
#[derive(serde::Serialize, serde::Deserialize)]
struct FrontJournal {
    /// One bit per front byte.
    dirty: Vec<u64>,
    /// Indices of nonzero `dirty` words, in marking order.
    words: Vec<u32>,
    /// Changes to a front that a swap has since replaced, read before it.
    settled: Vec<crate::bus::video_queue::FrontPatch>,
}
#[cfg(any(test, feature = "video-worker"))]
impl FrontJournal {
    fn new() -> Self {
        Self {
            dirty: vec![0; BUFFER_SIZE / 64],
            words: Vec::new(),
            settled: Vec::new(),
        }
    }
    fn mark(&mut self, offset: usize, width: usize) {
        let (mut at, end) = (offset, offset + width);
        while at < end {
            let word = at / 64;
            let bit = at % 64;
            let count = (end - at).min(64 - bit);
            let bits = if count == 64 {
                u64::MAX
            } else {
                ((1u64 << count) - 1) << bit
            };
            let slot = &mut self.dirty[word];
            if *slot == 0 {
                self.words.push(word as u32);
            }
            *slot |= bits;
            at += count;
        }
    }
    /// Maximal runs of marked bytes in ascending order, with their current
    /// values in `front`.
    fn take(&mut self, front: &[u8]) -> Vec<crate::bus::video_queue::FrontPatch> {
        let mut patches = std::mem::take(&mut self.settled);
        if self.words.is_empty() {
            return patches;
        }
        self.words.sort_unstable();
        let mut run: Option<(usize, usize)> = None;
        for &word in &self.words {
            let word = word as usize;
            let mut bits = std::mem::take(&mut self.dirty[word]);
            while bits != 0 {
                let low = bits.trailing_zeros() as usize;
                let len = (!(bits >> low)).trailing_zeros() as usize;
                let start = word * 64 + low;
                match &mut run {
                    Some((_, end)) if *end == start => *end += len,
                    _ => {
                        if let Some((a, b)) = run {
                            patches.push(crate::bus::video_queue::FrontPatch {
                                offset: a,
                                bytes: front[a..b].to_vec(),
                            });
                        }
                        run = Some((start, start + len));
                    }
                }
                bits = if low + len >= 64 {
                    0
                } else {
                    bits & !(((1u64 << len) - 1) << low)
                };
            }
        }
        self.words.clear();
        if let Some((a, b)) = run {
            patches.push(crate::bus::video_queue::FrontPatch {
                offset: a,
                bytes: front[a..b].to_vec(),
            });
        }
        patches
    }
    /// The front is about to be replaced: read its pending changes now.
    fn settle(&mut self, front: &[u8]) {
        let patches = self.take(front);
        self.settled = patches;
    }
}

#[cfg_attr(test, derive(PartialEq, Eq))]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Vdp1 {
    owned_texture_runs: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    geometry_deadlines: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    geometry_deadline_queries: std::cell::Cell<u64>,
    display_erase_rows: bool,
    #[cfg(any(test, feature = "kernel-experiment"))]
    display_erase_row_counts: [u64; 3],
    #[cfg(any(test, feature = "video-worker"))]
    display_journal: Option<FrontJournal>,
    #[serde(with = "serde_bytes")]
    pub vram: Vec<u8>,
    buffers: [Vec<u8>; 2],
    draw: usize,
    tvmr: u16,
    fbcr: u16,
    draw_control: u16,
    fb_request: bool,
    ptmr: u16,
    /// PTM=10B drawing waits for the first HBlank-in after the change.
    auto_start_pending: bool,
    /// FCM/FCT are latched at the first HBlank-in after VBlank-OUT (§4.2).
    frame_change_pending: bool,
    /// The front installed by a latched change, before that line's display
    /// erase; video transport republishes it at the same HBlank-in.
    #[cfg(any(test, feature = "video-worker"))]
    changed_front: Option<DisplaySurface>,
    erase: [u16; 3],
    erase_latched: [u16; 3],
    edsr: u16,
    lopr: u16,
    copr: u16,
    pc: usize,
    return_address: Option<usize>,
    running: bool,
    phase: u32,
    command_words: [u16; 16],
    command_read: usize,
    stop_remaining: Option<u32>,
    vblank: bool,
    vbe_sample_pending: bool,
    vbe_effective: bool,
    blank_remaining: u32,
    erasing: Option<Erasing>,
    display_erase: Option<EraseArea>,
    drawing: Option<Box<Drawing>>,
    pending_pixel: Option<PendingPixel>,
    local: Point,
    system: Point,
    user: [Point; 2],
}
impl Default for Vdp1 {
    fn default() -> Self {
        Self {
            owned_texture_runs: true,
            #[cfg(any(test, feature = "kernel-experiment"))]
            geometry_deadlines: false,
            #[cfg(any(test, feature = "kernel-experiment"))]
            geometry_deadline_queries: std::cell::Cell::new(0),
            display_erase_rows: true,
            #[cfg(any(test, feature = "kernel-experiment"))]
            display_erase_row_counts: [0; 3],
            #[cfg(any(test, feature = "video-worker"))]
            display_journal: None,
            vram: vec![0; VRAM_SIZE],
            buffers: std::array::from_fn(|_| vec![0; BUFFER_SIZE]),
            draw: 0,
            tvmr: 0,
            fbcr: 0,
            draw_control: 0,
            fb_request: false,
            ptmr: 0,
            erase: [0; 3],
            erase_latched: [0; 3],
            edsr: 0,
            lopr: 0,
            copr: 0,
            pc: 0,
            return_address: None,
            running: false,
            phase: 0,
            command_words: [0; 16],
            command_read: 0,
            stop_remaining: None,
            auto_start_pending: false,
            frame_change_pending: false,
            #[cfg(any(test, feature = "video-worker"))]
            changed_front: None,
            vblank: false,
            vbe_sample_pending: false,
            vbe_effective: false,
            blank_remaining: 0,
            erasing: None,
            display_erase: None,
            drawing: None,
            pending_pixel: None,
            local: Point::default(),
            system: Point::default(),
            user: [Point::default(); 2],
        }
    }
}
impl Vdp1 {
    pub(crate) fn state_valid(&self) -> bool {
        #[cfg(any(test, feature = "video-worker"))]
        if self
            .changed_front
            .as_ref()
            .is_some_and(|s| s.bytes.len() != BUFFER_SIZE)
            || self.display_journal.as_ref().is_some_and(|j| {
                j.dirty.len() != BUFFER_SIZE / 64
                    || j.words.iter().any(|&i| i as usize >= j.dirty.len())
                    || j.settled
                        .iter()
                        .any(|p| p.offset > BUFFER_SIZE || p.bytes.len() > BUFFER_SIZE - p.offset)
            })
        {
            return false;
        }
        self.draw < 2
            && self.pc < VRAM_SIZE
            && self.return_address.is_none_or(|pc| pc < VRAM_SIZE)
            && self.command_read < self.command_words.len()
            && self.phase < COMMAND_WORD_CLOCKS
            && self.stop_remaining.is_none_or(|n| (1..=30).contains(&n))
            && self.local.valid(4096)
            && self.system.valid(4096)
            && self.user.iter().all(|p| p.valid(4096))
            && self
                .drawing
                .as_ref()
                .is_none_or(|d| d.state_valid(self.pending_pixel.is_some()))
            && self.pending_pixel.as_ref().is_none_or(|p| {
                p.buffer < 2
                    && p.address <= BUFFER_SIZE - 2
                    && p.address.is_multiple_of(2)
                    && (1..=5).contains(&p.clocks)
            })
            && self.display_erase.is_none_or(EraseArea::state_valid)
            && self.erasing.as_ref().is_none_or(|e| {
                e.area.state_valid()
                    && (e.area.left..e.area.right).contains(&e.x)
                    && (e.area.top..e.area.bottom).contains(&e.y)
                    && (e.area.bytes == 2 || e.x.is_multiple_of(2))
                    && e.capacity == e.period
                    && e.phase == 0
                    && (1..=e.period).contains(&e.words_left)
                    && e.row_wait <= ROW_ERASE_SETUP
            })
            && self.vram.len() == VRAM_SIZE
            && self.buffers.iter().all(|b| b.len() == BUFFER_SIZE)
    }

    pub fn draw_buffer(&self) -> &[u8] {
        &self.buffers[self.draw]
    }
    pub fn draw_buffer_mut(&mut self) -> &mut [u8] {
        &mut self.buffers[self.draw]
    }
    pub fn busy(&self) -> bool {
        // An unlatched field change may still start automatic drawing.
        self.running || self.auto_start_pending || self.frame_change_pending && self.ptmr == 2
    }
    pub(crate) fn rotated_scanout(&self) -> bool {
        self.tvmr & 2 != 0
    }
    pub(crate) fn eight_bit_scanout(&self) -> bool {
        self.tvmr & 1 != 0
    }
    pub(crate) fn exclusive_scanout(&self) -> bool {
        self.tvmr & 7 == 4
    }
    fn geometry(&self) -> (usize, usize, usize) {
        match self.tvmr & 7 {
            1 => (1024, 256, 1),
            3 => (512, 512, 1),
            4 => (512, 256, 2),
            _ => (512, 256, 2),
        }
    }
    /// For ordinary 16-bit, non-rotated scanout the complete front input
    /// for one output line fits in a single 512-dot framebuffer row.
    #[cfg(any(test, feature = "video-worker"))]
    pub(crate) fn normal_display_row(&self, y: usize) -> Option<&[u8]> {
        if self.tvmr & 7 != 0 || y >= 256 {
            return None;
        }
        let offset = y * 1024;
        Some(&self.buffers[self.draw ^ 1][offset..offset + 1024])
    }

    /// The 1,024 bytes of row `y` of the displayed framebuffer in its 256
    /// row layouts: 512 16-bit dots or 1,024 8-bit ones.
    #[cfg(any(test, feature = "video-worker"))]
    pub(crate) fn display_row(&self, y: usize) -> Option<&[u8]> {
        (y < 256).then(|| &self.buffers[self.draw ^ 1][y * 1024..(y + 1) * 1024])
    }
    pub fn display_pixel(&self, x: usize, y: usize) -> u16 {
        let (width, height, bytes) = self.geometry();
        if x >= width || y >= height {
            return 0;
        }
        let offset = (y * width + x) * bytes;
        let buffer = &self.buffers[self.draw ^ 1];
        if bytes == 1 {
            u16::from(buffer[offset])
        } else {
            u16::from_be_bytes([buffer[offset], buffer[offset + 1]])
        }
    }
    #[cfg(any(test, feature = "video-worker"))]
    pub fn display_surface(&self) -> DisplaySurface {
        DisplaySurface {
            mode: self.tvmr,
            bytes: self.buffers[self.draw ^ 1].clone(),
        }
    }
    #[cfg(any(test, feature = "video-worker"))]
    pub fn enable_display_journal(&mut self, enabled: bool) {
        self.display_journal = enabled.then(FrontJournal::new);
        self.changed_front = None;
    }
    #[cfg(any(test, feature = "video-worker"))]
    /// Drain endpoint-local front changes before a framebuffer swap. The
    /// producer must publish a new surface snapshot after that swap; patch
    /// offsets refer to the front that existed when the write completed.
    pub fn take_display_journal(&mut self) -> Vec<crate::bus::video_queue::FrontPatch> {
        let front = &self.buffers[self.draw ^ 1];
        self.display_journal
            .as_mut()
            .map_or_else(Vec::new, |journal| journal.take(front))
    }
    #[cfg(any(test, feature = "video-worker"))]
    fn record_display_write(&mut self, buffer: usize, offset: usize, width: usize) {
        if buffer != (self.draw ^ 1) {
            return;
        }
        if let Some(journal) = &mut self.display_journal {
            journal.mark(offset, width);
        }
    }
    #[cfg(any(test, feature = "video-worker"))]
    pub(crate) fn install_display_surface(&mut self, surface: DisplaySurface) {
        assert_eq!(surface.bytes.len(), BUFFER_SIZE);
        self.tvmr = surface.mode;
        self.buffers[self.draw ^ 1] = surface.bytes;
    }
    #[cfg(any(test, feature = "video-worker"))]
    pub(crate) fn patch_display_surface(&mut self, offset: usize, bytes: &[u8]) {
        self.buffers[self.draw ^ 1][offset..offset + bytes.len()].copy_from_slice(bytes);
    }
    pub fn read16(&self, address: u32) -> Result<u16, BusError> {
        match address - REGISTERS {
            0x10 => Ok(self.edsr),
            0x12 => Ok(self.lopr),
            0x14 => Ok(self.copr),
            // MODR reports written settings, not internal latches (§4.9).
            0x16 => Ok(0x1000 | (self.ptmr & 2) << 7 | (self.fbcr & 0x1E) << 3 | self.tvmr & 0xF),
            _ => Err(BusError::UnsupportedDevice { address, width: 2 }),
        }
    }
    pub fn validate_write(address: u32, value: u16) -> Result<(), BusError> {
        let valid = match address - REGISTERS {
            // ST-013 §4.1 table4.2: HDTV/31kHz is 16-bit, non-rotating.
            0 => value & !0xF == 0 && matches!(value & 7, 0..=4),
            2 => value & !0x1F == 0 && value & 0xC != 4,
            4 => value <= 2,
            6 | 8 | 10 => true,
            12 => value == 0,
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(BusError::UnsupportedDevice { address, width: 2 })
        }
    }
    pub fn write16(&mut self, address: u32, value: u16) -> Result<(), BusError> {
        Self::validate_write(address, value)?;
        match address - REGISTERS {
            0 => {
                self.tvmr = value;
                // §4.1 permits TVM changes through the first HBlank after
                // VBlank-out. HDTV must also cancel a display erase captured
                // in the previous mode, without changing latched operands.
                if self.exclusive_scanout() {
                    self.display_erase = None;
                }
            }
            2 => {
                self.fbcr = value;
                self.fb_request = true;
            }
            4 => {
                self.ptmr = value;
                if value == 1 {
                    self.start(true);
                }
            }
            offset @ (6 | 8 | 10) => self.erase[(offset as usize - 6) / 2] = value,
            12 => {
                // ST-013 §4.5: ENDR terminates within about 30 clocks.
                // It neither fetches END nor raises the draw-end interrupt.
                if self.running {
                    self.stop_remaining = Some(30);
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }
    fn start(&mut self, capture_end: bool) {
        self.edsr = if capture_end {
            (self.edsr >> 1) & 1
        } else {
            self.edsr & 1
        };
        self.pc = 0;
        self.drawing = None;
        self.pending_pixel = None;
        self.copr = 0;
        self.return_address = None;
        self.running = true;
        self.phase = 0;
        self.command_read = 0;
        self.stop_remaining = None;
        self.auto_start_pending = false;
    }
    /// VBlank-OUT followed at once by the first HBlank-in latch, with no
    /// FBCR write between them. The bus drives both edges separately.
    pub fn vblank_out(&mut self) {
        self.begin_field();
        self.latch_frame_change();
    }
    /// VBlank-OUT edge. §4.2 interrupts erase here; the frame change itself
    /// waits for FCM/FCT to be latched at the first HBlank-in.
    pub(crate) fn begin_field(&mut self) {
        self.vblank = false;
        self.vbe_sample_pending = false;
        self.erasing = None;
        self.frame_change_pending = true;
    }
    /// ST-013 §4.2: FCM/FCT are written immediately after the VBlank-OUT
    /// interrupt and latched at the first HBlank-in after it; access is
    /// prohibited from that edge to the next HBlank-in. A write in the
    /// VBlank-OUT handler therefore decides this field's change. The bus
    /// applies the latch before that line is composed, so the new front is
    /// displayed for the whole field. Mednafen also decides the swap there.
    /// CPU accesses see only the buffer currently being drawn.
    pub(crate) fn latch_frame_change(&mut self) {
        if !std::mem::take(&mut self.frame_change_pending) {
            return;
        }
        let change = self.fbcr & 2 == 0 || self.fb_request && self.fbcr & 1 != 0;
        if change {
            #[cfg(any(test, feature = "video-worker"))]
            if let Some(journal) = &mut self.display_journal {
                journal.settle(&self.buffers[self.draw ^ 1]);
            }
            self.draw ^= 1;
            #[cfg(any(test, feature = "video-worker"))]
            if self.display_journal.is_some() {
                self.changed_front = Some(self.display_surface());
            }
            // ST-013 §4, p.35/43/44: EOS/DIE/DIL apply to drawing
            // only after a framebuffer change, not on the CPU write.
            self.draw_control = self.fbcr & 0x1C;
            // ST-013-R3 ch.4: EWDR/EWLR/EWRR take effect only at
            // framebuffer switching, including manual erase/change mode.
            self.erase_latched = self.erase;
            self.lopr = self.copr;
            self.edsr = (self.edsr >> 1) & 1;
        }
        self.display_erase = if self.tvmr & 0xE == 0
            && (self.fbcr & 2 == 0 || self.fb_request && self.fbcr & 1 == 0)
        {
            Some(self.erase_area(self.draw ^ 1))
        } else {
            None
        };
        self.fb_request = false;
        if change && self.ptmr == 2 {
            // The change ends the previous field's drawing at once, and
            // automatic drawing begins with that frame at this same HBlank-in
            // (§4.3); see docs/vdp1-vbe-timing.md. Mednafen also starts it there.
            self.start(false);
            self.running = false;
            self.auto_start_pending = true;
        }
    }
    /// A front change as VDP1 drawing or display erase records it.
    #[cfg(test)]
    pub(crate) fn write_front(&mut self, offset: usize, bytes: &[u8]) {
        let front = self.draw ^ 1;
        self.buffers[front][offset..offset + bytes.len()].copy_from_slice(bytes);
        self.record_display_write(front, offset, bytes.len());
    }
    #[cfg(any(test, feature = "video-worker"))]
    pub(crate) fn take_changed_front(&mut self) -> Option<DisplaySurface> {
        self.changed_front.take()
    }
    fn erase_area(&self, buffer: usize) -> EraseArea {
        let (width, height, bytes) = self.geometry();
        let [color, left, right] = self.erase_latched;
        let x1 = usize::from(left >> 9 & 63) * 16 / bytes;
        let x2 = (usize::from(right >> 9 & 127) * 16 / bytes).min(width);
        let y1 = usize::from(left & 511).min(height);
        let y2 = (usize::from(right & 511) + 1).min(height);
        EraseArea {
            buffer,
            width,
            bytes,
            color,
            left: x1,
            right: x2,
            top: y1,
            bottom: y2,
        }
    }
    fn erase_dot(&mut self, area: EraseArea, x: usize, y: usize) {
        let at = (y * area.width + x) * area.bytes;
        if area.bytes == 2 {
            self.buffers[area.buffer][at..at + 2].copy_from_slice(&area.color.to_be_bytes());
        } else {
            self.buffers[area.buffer][at] = area.color.to_be_bytes()[x & 1];
        }
        #[cfg(any(test, feature = "video-worker"))]
        self.record_display_write(area.buffer, at, area.bytes);
    }
    /// §4.4: display erase follows readout; it must not erase future lines.
    pub(crate) fn erase_display_line(&mut self, line: usize, display_width: usize) {
        if let Some(area) = self.display_erase
            && (area.top..area.bottom).contains(&line)
        {
            let trailing = if area.bytes == 2 { 4 } else { 8 };
            let end = area.right.min(display_width + trailing);
            if self.display_erase_rows {
                self.erase_display_run(area, line, end);
            } else {
                for x in area.left..end {
                    self.erase_dot(area, x, line);
                }
            }
        }
    }
    /// `erase_dot` for each of the dots `start..end` of one row, in order.
    fn erase_span(&mut self, area: EraseArea, line: usize, start: usize, end: usize) {
        let offset = (line * area.width + start) * area.bytes;
        let length = (end - start) * area.bytes;
        let color = area.color.to_be_bytes();
        {
            let row = &mut self.buffers[area.buffer][offset..offset + length];
            if color[0] == color[1] {
                row.fill(color[0]);
            } else {
                let phase = if area.bytes == 1 { start & 1 } else { 0 };
                row[0] = color[phase];
                if length > 1 {
                    row[1] = color[phase ^ 1];
                }
                let mut filled = length.min(2);
                while filled < length {
                    let count = filled.min(length - filled);
                    row.copy_within(..count, filled);
                    filled += count;
                }
            }
        }
        #[cfg(any(test, feature = "video-worker"))]
        self.record_display_write(area.buffer, offset, length);
    }
    fn erase_display_run(&mut self, area: EraseArea, line: usize, end: usize) {
        if area.left >= end {
            return;
        }
        self.erase_span(area, line, area.left, end);
        #[cfg(any(test, feature = "kernel-experiment"))]
        {
            self.display_erase_row_counts[0] += 1;
            self.display_erase_row_counts[1] += (end - area.left) as u64;
            self.display_erase_row_counts[2] += ((end - area.left) * area.bytes) as u64;
        }
    }
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) fn enable_display_erase_rows(&mut self, enabled: bool) {
        self.display_erase_rows = enabled;
    }
    #[cfg(any(test, feature = "kernel-experiment"))]
    pub(crate) fn display_erase_row_counts(&self) -> Vec<u64> {
        self.display_erase_row_counts.to_vec()
    }
    /// Ch.4 p.35/§4.1: written VBE is sampled after one line's display,
    /// not by the CPU write or the VBlank-in edge. See docs/vdp1-vbe-timing.md.
    #[cfg(test)]
    pub(crate) fn vblank_in(&mut self, line_clocks: u32, blank_lines: u32) {
        self.vblank_in_for(line_clocks * blank_lines);
    }
    /// `period` is the raster's VBlank-in to VBlank-OUT interval. VBlank-OUT
    /// precedes line zero, so it is shorter than the blank lines.
    pub(crate) fn vblank_in_for(&mut self, period: u32) {
        self.vblank = true;
        self.vbe_sample_pending = true;
        self.display_erase = None;
        self.erasing = None;
        self.blank_remaining = period;
    }
    pub(crate) fn hblank_in(&mut self) {
        if self.auto_start_pending {
            self.start(false);
        }
        if !self.vbe_sample_pending {
            return;
        }
        self.vbe_sample_pending = false;
        self.vbe_effective = self.tvmr & 8 != 0;
        // §4.4: rotation/HDTV must erase in blank even without VBE.
        if self.vbe_effective || self.tvmr & 6 != 0 {
            self.start_blank_erase();
        }
    }
    fn start_blank_erase(&mut self) {
        let area = self.erase_area(self.draw ^ 1);
        if area.left < area.right && area.top < area.bottom && self.blank_remaining != 0 {
            // One word per clock for the rest of the blank, with eight clocks
            // of setup per row: Mednafen's hardware calibration. It exceeds
            // the Table 4.5 figure, (L - 200) * B, which retail software
            // (Chaos Seed) does not stay within. See docs/vdp1-vbe-timing.md.
            self.erasing = Some(Erasing {
                area,
                x: area.left,
                y: area.top,
                period: self.blank_remaining,
                capacity: self.blank_remaining,
                phase: 0,
                words_left: self.blank_remaining,
                row_wait: ROW_ERASE_SETUP,
            });
        }
    }
    fn erase_deadline(&self) -> u32 {
        self.erasing.as_ref().map_or(u32::MAX, |erase| {
            (erase.period - erase.phase).div_ceil(erase.capacity)
        })
    }
    fn advance_erase(&mut self, clocks: u32) {
        if self.vblank {
            self.blank_remaining = self.blank_remaining.saturating_sub(clocks);
        }
        let Some(mut erase) = self.erasing.take() else {
            return;
        };
        erase.phase += clocks * erase.capacity;
        // §4.4: retain a complete word (one RGB or two indexed pixels).
        let word_dots = 2 / erase.area.bytes;
        while erase.phase >= erase.period {
            // The words these clocks have time for, taken a run at a time:
            // a row's setup, or its dots up to the end of the row.
            let words = (erase.phase / erase.period).min(erase.words_left);
            let row_dots = erase.area.right - erase.x;
            let taken = if erase.row_wait != 0 {
                let waited = words.min(erase.row_wait);
                erase.row_wait -= waited;
                waited
            } else if words > 1 && row_dots.is_multiple_of(word_dots) {
                let dots = (words as usize * word_dots).min(row_dots);
                self.erase_span(erase.area, erase.y, erase.x, erase.x + dots);
                erase.x += dots;
                if erase.x == erase.area.right {
                    erase.x = erase.area.left;
                    erase.y += 1;
                    erase.row_wait = ROW_ERASE_SETUP;
                    if erase.y == erase.area.bottom {
                        return;
                    }
                }
                (dots / word_dots) as u32
            } else {
                // One word, as each clock of a drawing command takes it, or
                // a word across the end of a row, which no erase area set by
                // the registers has: dot by dot.
                for _ in 0..word_dots {
                    self.erase_dot(erase.area, erase.x, erase.y);
                    erase.x += 1;
                    if erase.x == erase.area.right {
                        erase.x = erase.area.left;
                        erase.y += 1;
                        erase.row_wait = ROW_ERASE_SETUP;
                        if erase.y == erase.area.bottom {
                            return;
                        }
                    }
                }
                1
            };
            erase.phase -= taken * erase.period;
            erase.words_left -= taken;
            if erase.words_left == 0 {
                return;
            }
        }
        self.erasing = Some(erase);
    }
    /// Pixel, texture and erase work cannot signal an IRQ or fault. A new
    /// command can do so at its final decode phase, or at the first fetch if
    /// its table address is invalid. Cached CPUs cannot observe framebuffer
    /// progress until their next I/O; normal VDP2 composition waits for blank.
    pub(crate) fn clocks_to_observable_event(&self) -> u32 {
        // A six-state pixel can straddle a framebuffer swap. Its captured
        // destination is then the front buffer, which rotation sprite-window
        // acquisition can observe before the next horizontal blank.
        let display_write = self
            .pending_pixel
            .as_ref()
            .filter(|pixel| pixel.buffer != self.draw)
            .map_or(u32::MAX, |pixel| pixel.clocks)
            .min(
                if self
                    .erasing
                    .as_ref()
                    .is_some_and(|erase| erase.area.buffer != self.draw)
                {
                    self.erase_deadline()
                } else {
                    u32::MAX
                },
            );
        self.clocks_to_command_event().min(display_write)
    }
    /// Relaxed playback composes whole lines at raster events and reads the
    /// front at those events and at bus writes, so only command events are
    /// visible to other devices.
    pub(crate) fn clocks_to_relaxed_event(&self) -> u32 {
        self.clocks_to_command_event()
    }
    fn clocks_to_command_event(&self) -> u32 {
        if !self.running {
            return u32::MAX;
        }
        if self.pc + 32 > VRAM_SIZE || self.pc & 31 != 0 {
            return COMMAND_WORD_CLOCKS - self.phase;
        }
        if self.drawing.is_some() || self.pending_pixel.is_some() {
            // Every remaining row consumes at least one pixel phase. End
            // codes can shorten a textured row, but never omit that phase.
            // With end codes disabled, the current retained row must consume
            // all its remaining dots before the next command can decode.
            let pending = self.pending_pixel.as_ref().map_or(0, |pixel| pixel.clocks);
            let drawing = self.drawing.as_ref().map_or(0, |draw| {
                if draw.row > draw.rows {
                    return 0;
                }
                let no_end_codes = draw.command[0] & 15 > 2 || draw.command[2] & 0x1080 != 0;
                #[cfg(any(test, feature = "kernel-experiment"))]
                let geometry_only = self.geometry_deadlines;
                #[cfg(not(any(test, feature = "kernel-experiment")))]
                let geometry_only = true;
                let mut complete_row = None;
                let mut full_row_dots = || {
                    if geometry_only {
                        *complete_row.get_or_insert_with(|| {
                            #[cfg(any(test, feature = "kernel-experiment"))]
                            self.geometry_deadline_queries
                                .set(self.geometry_deadline_queries.get() + 1);
                            let line = Self::build_raster_line::<false>(draw);
                            (line.last - line.dot + 1).max(1) as u32
                        })
                    } else {
                        let line = Self::raster_line(draw);
                        (line.last - line.dot + 1).max(1) as u32
                    }
                };
                let row = if no_end_codes {
                    draw.line.as_ref().map_or_else(&mut full_row_dots, |line| {
                        (line.last - line.dot + 1).max(1) as u32
                    })
                } else {
                    1
                };
                let p = &draw.points;
                let rectangle = matches!(draw.command[0] & 15, 0..=2 | 4)
                    && p[0].x == p[3].x
                    && p[1].x == p[2].x
                    && p[0].y == p[1].y
                    && p[3].y == p[2].y
                    && draw.clip.is_none_or(|[low, high]| {
                        p[0].y.min(p[3].y) >= low.y && p[0].y.max(p[3].y) <= high.y
                    });
                let rows = (draw.rows - draw.row) as u32;
                let width = if rows != 0 && no_end_codes && rectangle {
                    full_row_dots()
                } else {
                    1
                };
                row.saturating_add(rows.saturating_mul(width))
            });
            pending
                .saturating_add(drawing)
                .saturating_add(COMMAND_CLOCKS)
        } else {
            (16 - self.command_read) as u32 * COMMAND_WORD_CLOCKS - self.phase
        }
    }
    pub fn clocks_to_event(&self) -> u32 {
        let draw = if self.running {
            let draw = if let Some(pixel) = &self.pending_pixel {
                pixel.clocks
            } else {
                match &self.drawing {
                    Some(draw)
                        if !draw.tables_pending() && !draw.texture_pending(self.draw_control) =>
                    {
                        1
                    }
                    _ => COMMAND_WORD_CLOCKS - self.phase,
                }
            };
            draw.min(self.stop_remaining.unwrap_or(u32::MAX))
        } else {
            u32::MAX
        };
        draw.min(self.erase_deadline())
    }
    /// ST-013 §§2/6.3: replacement draws one pixel per main clock;
    /// shadow/translucency take six. Table fetches use separate deadlines.
    /// Cyclic command lists remain busy and bounded.
    /// The caller splits advancement at `clocks_to_event`, as the Bus scheduler does.
    pub fn advance(&mut self, clocks: u32) -> Result<bool, BusError> {
        self.advance_with_bus(clocks, false, false)
    }
    /// ST-013 §2.1 pp.19–20: the system controller has priority over
    /// drawing on each local memory. The other framebuffer remains independent.
    pub(crate) fn advance_with_bus(
        &mut self,
        clocks: u32,
        vram_busy: bool,
        framebuffer_busy: bool,
    ) -> Result<bool, BusError> {
        if !self.running && self.erasing.is_none() {
            if self.vblank {
                self.blank_remaining = self.blank_remaining.saturating_sub(clocks);
            }
            return Ok(false);
        }
        let mut remaining = clocks;
        if !self.running {
            // Only the blank erase is left, and nothing observes its words
            // one by one: `advance_phase` would do no more than this at
            // each word's own deadline.
            while remaining != 0 {
                let capacity = self.erasing.as_ref().map_or(1, |erase| erase.capacity);
                let delta = remaining.min((u32::MAX / capacity.max(1)).max(1));
                self.advance_erase(delta);
                remaining -= delta;
            }
            return Ok(false);
        }
        let mut ended = false;
        while remaining != 0 {
            let drawn = self.try_draw_run(remaining, vram_busy, framebuffer_busy);
            if drawn != 0 {
                remaining -= drawn;
                continue;
            }
            let fetched = self.fetch_command_words(remaining, vram_busy);
            if fetched != 0 {
                remaining -= fetched;
                continue;
            }
            // Every retained draw or erase phase has a positive deadline.
            let mut delta = if remaining == 1 {
                1
            } else {
                remaining.min(self.clocks_to_event())
            };
            // Retire the work before ENDR's final clock. Stopping a multi-clock
            // phase at once would discard its already elapsed prefix.
            if delta > 1 && self.stop_remaining == Some(delta) {
                delta -= 1;
            }
            ended |= self.advance_phase(delta, vram_busy, framebuffer_busy)?;
            remaining -= delta;
        }
        Ok(ended)
    }
    /// The command table words whose reads complete within `clocks`, each
    /// at its own deadline as `advance_phase` reads it, up to the word before
    /// the last: that one decodes the command and is left to `advance_phase`.
    /// Returns the clocks used.
    fn fetch_command_words(&mut self, clocks: u32, vram_busy: bool) -> u32 {
        if clocks < COMMAND_WORD_CLOCKS
            || vram_busy
            || !self.running
            || self.drawing.is_some()
            || self.pending_pixel.is_some()
            || self.stop_remaining.is_some()
            || self.erasing.is_some()
            || self.pc + 32 > VRAM_SIZE
            || self.pc & 31 != 0
        {
            return 0;
        }
        let mut used = 0;
        while self.command_read < 15 && clocks - used >= COMMAND_WORD_CLOCKS - self.phase {
            used += COMMAND_WORD_CLOCKS - self.phase;
            self.phase = 0;
            self.command_words[self.command_read] = self.word(self.pc + self.command_read * 2);
            self.command_read += 1;
        }
        if self.vblank {
            self.blank_remaining = self.blank_remaining.saturating_sub(used);
        }
        used
    }
    /// No other master observes an intermediate point inside this call. Keep
    /// every pixel, texture word's two clocks and any unfinished final fetch.
    /// Stop before a table fetch, pending six-state pixel, forced stop or erase.
    /// A busy VRAM port stops new texture fetches; cached words remain usable.
    fn try_draw_run(&mut self, clocks: u32, vram_busy: bool, framebuffer_busy: bool) -> u32 {
        if clocks < 2
            || framebuffer_busy
            || !self.running
            || self.pending_pixel.is_some()
            || self.stop_remaining.is_some()
            || self.erasing.is_some()
            || self.phase != 0
        {
            return 0;
        }
        let Some(mut draw) = self.drawing.take() else {
            return 0;
        };
        let used = if draw.tables_pending() {
            0
        } else {
            self.draw_rows(&mut draw, clocks, vram_busy)
        };
        if draw.row <= draw.rows || self.pending_pixel.is_some() {
            self.drawing = Some(draw);
        }
        if self.vblank {
            self.blank_remaining = self.blank_remaining.saturating_sub(used);
        }
        used
    }
    /// The command's dots, character reads and row changes for at most
    /// `clocks`, as `draw_next` and `overlap_fetch` take them one clock at a
    /// time. The row's position, Gouraud correction and character address
    /// step from dot to dot here instead of being divided out again for each
    /// one; what is retained when the clocks run out is what the one-clock
    /// engine retains. Returns the clocks used: fewer than `clocks` when the
    /// command ends, a dot leaves a six-state write pending, or a character
    /// read meets a busy VRAM port.
    fn draw_rows(&mut self, draw: &mut Drawing, clocks: u32, vram_busy: bool) -> u32 {
        let c = draw.command;
        let mode = c[2];
        let textured = c[0] & 15 <= 2;
        let color_mode = mode >> 3 & 7;
        let base = usize::from(c[4]) * 8;
        let gouraud = mode & 4 != 0;
        let control = self.draw_control;
        let owned = self.owned_texture_runs;
        let (width, height, bytes) = self.geometry();
        // What `texel_row_span` asks of the command, before it looks at a row.
        let span_command = textured && mode & 0x9587 == 0x80 && color_mode <= 4 && bytes == 2;
        let address = |pixel: usize| match color_mode {
            0 | 1 => (base + pixel / 2) & (VRAM_SIZE - 2),
            2..=4 => (base + pixel) & (VRAM_SIZE - 2),
            5 => (base + pixel * 2) & (VRAM_SIZE - 2),
            _ => 0,
        };
        // `plot` for the dots that are written as they are computed: no
        // framebuffer read and no six-state write. The same tests in the
        // same order, on values that no dot of this command changes.
        let direct = bytes == 1 || mode & 0x8001 == 0;
        let interlace = control & 8 != 0;
        let field = i32::from(control >> 2 & 1);
        let (system, user) = (self.system, self.user);
        let target = self.draw;
        let offset = |p: Point| {
            if interlace && (p.y & 1) != field {
                return None;
            }
            let buffer_y = if interlace { p.y >> 1 } else { p.y };
            if p.x < 0
                || p.y < 0
                || p.x > system.x
                || p.y > system.y
                || p.x as usize >= width
                || buffer_y as usize >= height
            {
                return None;
            }
            if mode & 0x400 != 0 {
                let inside =
                    p.x >= user[0].x && p.x <= user[1].x && p.y >= user[0].y && p.y <= user[1].y;
                if inside == (mode & 0x200 != 0) {
                    return None;
                }
            }
            if mode & 0x100 != 0 && (p.x ^ p.y) & 1 != 0 {
                return None;
            }
            Some((buffer_y as usize * width + p.x as usize) * bytes)
        };
        let mut used = 0;
        while used < clocks {
            if span_command && draw.line.is_some() {
                let spanned = self.texel_row_span(draw, clocks - used, vram_busy);
                if spanned != 0 {
                    used += spanned;
                    continue;
                }
            }
            // A row is retained from its first dot clock on, not from the
            // character read before it.
            let mut retained = draw.line.is_some();
            if !retained {
                draw.line = Some(Self::raster_line(draw));
            }
            let Drawing {
                line: row,
                texture: loaded,
                overlap,
                lookup,
                ..
            } = draw;
            let line = row.as_mut().expect("the row in drawing");
            if line.dot > line.last {
                // Pre-clipping rejected the row: it takes its one dot clock.
                draw.line = None;
                draw.row += 1;
                draw.texture = None;
                draw.overlap = 0;
                used += 1;
                if draw.row > draw.rows {
                    break;
                }
                continue;
            }
            let span_row = span_command
                && line.a.y == line.b.y
                && line
                    .texture
                    .as_ref()
                    .is_some_and(|t| !t.filtered && t.quotient == 1 && t.increment == 0);
            // `Point::lerp` for dot n is a + sign * floor(|b - a| * n / steps).
            // The remainders carry it to dot n + 1 without the division, and
            // say whether dot n moved from dot n - 1.
            let steps = line.a.distance(line.b);
            let (dx, dy) = (line.b.x - line.a.x, line.b.y - line.a.y);
            let (sx, sy) = (dx.signum(), dy.signum());
            let (ax, ay) = (dx.abs(), dy.abs());
            let diagonal_row = line.anti_alias && ax != 0 && ay != 0;
            let n = line.dot;
            let (mut x, mut y, mut ex, mut ey) = (line.a.x, line.a.y, 0, 0);
            if n != 0 {
                let (qx, qy) = (ax * n / steps, ay * n / steps);
                (x, y) = (x + sx * qx, y + sy * qy);
                (ex, ey) = (ax * n - qx * steps, ay * n - qy * steps);
            }
            let (mut moved_x, mut moved_y) = (n != 0 && ex < ax, n != 0 && ey < ay);
            let mut shade = [0; 3];
            let mut shade_step = [(0, 0, 0, 0); 3];
            if gouraud {
                for ch in 0..3 {
                    let d = line.shade1[ch] - line.shade0[ch];
                    let (sign, d) = (d.signum(), d.abs());
                    let (quotient, remainder) = if d < steps {
                        (0, d)
                    } else if steps == 0 {
                        (0, 0)
                    } else {
                        (d / steps, d % steps)
                    };
                    let (whole, error) = if n == 0 {
                        (0, 0)
                    } else {
                        (d * n / steps, d * n % steps)
                    };
                    shade[ch] = line.shade0[ch] + sign * whole;
                    shade_step[ch] = (sign, quotient, remainder, error);
                }
            }
            // The row's cursors, held here while its dots run and put back
            // below as the one-clock engine leaves them.
            let last = line.last;
            let mut dot = line.dot;
            let mut anti_aliased = line.anti_aliased;
            let mut end_codes = line.end_codes;
            let mut end_code_dot = line.end_code_dot;
            let mut texture = line.texture.as_ref().map(|t| (t.u, t.remainder));
            let stepping = line.texture.as_ref().map_or((0, 0, 1, 0, 0, false), |t| {
                (
                    t.quotient,
                    t.increment,
                    t.denominator,
                    t.source,
                    t.row,
                    t.filtered,
                )
            });
            let (quotient, increment, denominator, source, texture_row, filtered) = stepping;
            let flip = c[0] & 0x10 != 0;
            let parity = usize::from(control & 0x10 != 0);
            // `TextureLine::pixel` and `Drawing::texture_address` for the
            // character dot at `u`.
            let character = |u: i32| {
                let mut u = u as usize;
                if flip {
                    u = source - 1 - u;
                }
                if filtered {
                    u = 2 * u + parity;
                }
                let pixel = texture_row + u;
                (pixel, address(pixel))
            };
            let (mut pixel, mut wanted) = texture.map_or((0, 0), |(u, _)| character(u));
            let (mut current, mut word) = loaded.unwrap_or((usize::MAX, 0));
            let mut lapped = *overlap;
            let mut phase = self.phase;
            let mut ended = false;
            let mut blocked = false;
            while used < clocks {
                if textured && current != wanted {
                    if !owned || vram_busy {
                        blocked = true;
                        break;
                    }
                    // No other master observes this interval. Keep every
                    // physical word's two-clock phase, including an
                    // unfinished last fetch.
                    let delta = (clocks - used).min(COMMAND_WORD_CLOCKS - phase);
                    phase += delta;
                    used += delta;
                    if phase == COMMAND_WORD_CLOCKS {
                        phase = 0;
                        (current, word) = (wanted, self.word(wanted));
                    }
                    continue;
                }
                retained = true;
                // A dot that moved both ways from the one before it first
                // takes the extra dot, at the corner between them.
                let extra = diagonal_row && moved_x && moved_y && !anti_aliased;
                anti_aliased = extra;
                let point = if !extra {
                    Point { x, y }
                } else if sx == sy {
                    Point { x, y: y - sy }
                } else {
                    Point { x: x - sx, y }
                };
                'dot: {
                    let mut color = c[3];
                    if textured {
                        let (raw, end) = Self::character_dot(color_mode, word, pixel);
                        if end && mode & 0x80 == 0 {
                            if !(extra || mode & 0x1000 != 0 || end_code_dot == Some(pixel)) {
                                end_code_dot = Some(pixel);
                                end_codes += 1;
                                if end_codes == 2 {
                                    dot = last;
                                }
                            }
                            break 'dot;
                        }
                        let Some(drawn) = Self::character_color(&c, lookup, raw) else {
                            break 'dot;
                        };
                        color = drawn;
                    }
                    if !direct {
                        self.plot(point, color, mode, shade);
                    } else if let Some(at) = offset(point) {
                        let buffer = &mut self.buffers[target];
                        if bytes == 1 {
                            buffer[at] = color as u8;
                        } else {
                            let mut out = color;
                            if mode & 7 != 0 {
                                out &= 0x8000;
                                for (ch, correction) in shade.iter().enumerate() {
                                    let mut component = i32::from(color >> (ch * 5) & 31);
                                    if gouraud {
                                        component = (component + correction).clamp(0, 31);
                                    }
                                    if mode & 3 == 2 {
                                        component >>= 1;
                                    }
                                    out |= (component as u16) << (ch * 5);
                                }
                            }
                            buffer[at..at + 2].copy_from_slice(&out.to_be_bytes());
                        }
                    }
                }
                if !extra {
                    dot += 1;
                    if dot > last {
                        ended = true;
                        used += 1;
                        break;
                    }
                    if let Some((u, remainder)) = &mut texture {
                        // `TextureLine::advance`.
                        *u += quotient;
                        *remainder += increment;
                        if *remainder >= denominator {
                            *remainder -= denominator;
                            *u += 1;
                        }
                        (pixel, wanted) = character(*u);
                    }
                    ex += ax;
                    moved_x = ex >= steps;
                    if moved_x {
                        ex -= steps;
                        x += sx;
                    }
                    ey += ay;
                    moved_y = ey >= steps;
                    if moved_y {
                        ey -= steps;
                        y += sy;
                    }
                    if gouraud {
                        for (value, (sign, quotient, remainder, error)) in
                            shade.iter_mut().zip(&mut shade_step)
                        {
                            *value += *sign * *quotient;
                            *error += *remainder;
                            if *error >= steps {
                                *error -= steps;
                                *value += *sign;
                            }
                        }
                    }
                }
                let pending = !direct && self.pending_pixel.is_some();
                if textured {
                    // The next character word's read overlaps the dots
                    // plotted from this one, as `overlap_fetch` starts it.
                    let plotted = if pending { 6 } else { 1 };
                    let overlap = (lapped + plotted).min(COMMAND_WORD_CLOCKS);
                    lapped = 0;
                    if !vram_busy && phase == 0 {
                        if wanted == current {
                            lapped = overlap;
                        } else if overlap >= COMMAND_WORD_CLOCKS {
                            (current, word) = (wanted, self.word(wanted));
                        } else {
                            phase = overlap;
                        }
                    }
                }
                used += 1;
                if pending || span_row {
                    break;
                }
            }
            line.dot = dot;
            line.anti_aliased = anti_aliased;
            line.end_codes = end_codes;
            line.end_code_dot = end_code_dot;
            if let (Some(retained), Some((u, remainder))) = (&mut line.texture, texture) {
                (retained.u, retained.remainder) = (u, remainder);
            }
            *loaded = (current != usize::MAX).then_some((current, word));
            *overlap = lapped;
            self.phase = phase;
            if ended {
                draw.line = None;
                draw.row += 1;
                draw.texture = None;
                draw.overlap = 0;
            } else if !retained {
                draw.line = None;
            }
            if blocked || self.pending_pixel.is_some() || draw.row > draw.rows {
                break;
            }
        }
        used
    }
    /// Dots of a horizontal row drawn at one character dot per screen dot
    /// (no end codes, half-speed sampling or color calculation, into a 16-bit
    /// framebuffer), as the per-dot loop draws them: each dot is one clock and
    /// the next character word's read overlaps the current word's dots. Stops
    /// before the row's last dot, a read that cannot complete in the overlap,
    /// or the clock budget, and returns the dots drawn (0 when not applicable).
    fn texel_row_span(&mut self, draw: &mut Drawing, budget: u32, vram_busy: bool) -> u32 {
        let c = draw.command;
        let mode = c[2] >> 3 & 7;
        if c[0] & 15 > 2
            || c[2] & 0x9587 != 0x80
            || mode > 4
            || vram_busy
            || self.phase != 0
            || self.pending_pixel.is_some()
            || self.geometry().2 != 2
        {
            return 0;
        }
        let Some(line) = &mut draw.line else {
            return 0;
        };
        let Some(texture) = &mut line.texture else {
            return 0;
        };
        if line.a.y != line.b.y
            || texture.filtered
            || texture.quotient != 1
            || texture.increment != 0
            || line.dot >= line.last
            || line.anti_aliased
        {
            return 0;
        }
        let flip = c[0] & 0x10 != 0;
        let base = usize::from(c[4]) * 8;
        let address = |texture: &TextureLine| {
            let mut u = texture.u as usize;
            if flip {
                u = texture.source - 1 - u;
            }
            let pixel = texture.row + u;
            let offset = if mode <= 1 { pixel / 2 } else { pixel };
            ((base + offset) & (VRAM_SIZE - 2), pixel)
        };
        let (current, _) = address(texture);
        if draw.texture.is_none_or(|(loaded, _)| loaded != current) {
            return 0;
        }
        let steps = line.a.distance(line.b);
        let step = (line.b.x - line.a.x).signum();
        let interlace = self.draw_control & 8 != 0;
        let field = i32::from(self.draw_control >> 2 & 1);
        // A forward run of bank colors can consume complete character
        // words without recomputing clipping and the overlap at each dot.
        // Leave short runs to the loop below and the last dot to draw_next.
        let count = budget.min((line.last - line.dot) as u32) as usize;
        let x = line.a.x + line.dot;
        let y = line.a.y;
        if count >= 12
            && step == 1
            && !interlace
            && !flip
            && matches!(mode, 0 | 4)
            && c[2] & 0x40 == 0
            && x >= 0
            && x + count as i32 - 1 <= self.system.x.min(511)
            && (0..=self.system.y.min(255)).contains(&y)
        {
            let dots_per_word = if mode == 0 { 4 } else { 2 };
            let pixel = texture.row + texture.u as usize;
            let leading = dots_per_word - pixel % dots_per_word;
            let words = (count - leading) / dots_per_word;
            let stop = current + 2 + words * 2;
            // Finish the retained word only if the next fetch completes.
            // Every whole word gives at least two clocks of overlap.
            if draw.overlap + leading as u32 >= COMMAND_WORD_CLOCKS && stop <= VRAM_SIZE {
                let dots = leading + words * dots_per_word;
                let pos = (y as usize * 512 + x as usize) * 2;
                Self::draw_bank_words(
                    &mut self.buffers[self.draw][pos..pos + dots * 2],
                    draw.texture.unwrap().1,
                    leading,
                    &self.vram[current + 2..stop],
                    mode,
                    c[3],
                );
                // The texture advances exactly one dot per clock, leaving
                // its remainder unchanged. The next word is already latched.
                texture.u += dots as i32;
                line.dot += dots as i32;
                draw.overlap = 0;
                let next = stop & (VRAM_SIZE - 2);
                draw.texture = Some((next, self.word(next)));
                return dots as u32;
            }
        }
        let mut used = 0;
        while used < budget && line.dot < line.last {
            let n = line.dot;
            let word = draw.texture.unwrap().1;
            let (_, pixel) = address(texture);
            let raw = if mode <= 1 {
                word >> ((3 - pixel % 4) * 4) & 15
            } else {
                word >> ((1 - pixel % 2) * 8) & 255 & ((1 << (mode + 4)) - 1)
            };
            if raw != 0 || c[2] & 0x40 != 0 {
                let color = match mode {
                    0 => c[3] & !15 | raw,
                    1 => draw.lookup[usize::from(raw)],
                    _ => c[3] & !((1 << (mode + 4)) - 1) | raw,
                };
                let x = if steps == 0 {
                    line.a.x
                } else {
                    line.a.x + step * n
                };
                let y = line.a.y;
                if !interlace || (y & 1) == field {
                    let buffer_y = if interlace { y >> 1 } else { y };
                    if x >= 0
                        && y >= 0
                        && x <= self.system.x
                        && y <= self.system.y
                        && x < 512
                        && buffer_y < 256
                    {
                        let at = (buffer_y as usize * 512 + x as usize) * 2;
                        self.buffers[self.draw][at..at + 2].copy_from_slice(&color.to_be_bytes());
                    }
                }
            }
            line.dot += 1;
            texture.advance();
            used += 1;
            // `draw_next`, then `overlap_fetch` for the next dot of this row.
            let overlap = (draw.overlap + 1).min(COMMAND_WORD_CLOCKS);
            draw.overlap = 0;
            let (next, _) = address(texture);
            if Some(next) == draw.texture.map(|(loaded, _)| loaded) {
                draw.overlap = overlap;
            } else if overlap >= COMMAND_WORD_CLOCKS {
                draw.texture = Some((next, self.word(next)));
            } else {
                self.phase = overlap;
                break;
            }
        }
        used
    }

    /// Draw the remaining indices in display order of a word fetched on an
    /// earlier clock, then whole words. Index zero preserves the old pixel.
    #[inline(always)]
    fn draw_bank_words(
        dst: &mut [u8],
        latched: u16,
        leading: usize,
        src: &[u8],
        mode: u16,
        color: u16,
    ) {
        let bits = if mode == 0 { 4 } else { 8 };
        let mask = (1u16 << bits) - 1;
        let bank = color & !mask;
        let (prefix, rest) = dst.split_at_mut(leading * 2);
        for (n, px) in prefix.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let index = (latched >> ((leading - 1 - n) * bits)) & mask;
            if index != 0 {
                px.copy_from_slice(&(bank | index).to_be_bytes());
            }
        }
        if mode == 0 {
            for (&b, px) in src.iter().zip(rest.as_chunks_mut::<4>().0) {
                if b >> 4 != 0 {
                    px[..2].copy_from_slice(&(bank | u16::from(b >> 4)).to_be_bytes());
                }
                if b & 15 != 0 {
                    px[2..].copy_from_slice(&(bank | u16::from(b & 15)).to_be_bytes());
                }
            }
        } else {
            for (&b, px) in src.iter().zip(rest.as_chunks_mut::<2>().0) {
                if b != 0 {
                    px.copy_from_slice(&(bank | u16::from(b)).to_be_bytes());
                }
            }
        }
    }

    #[inline(always)]
    fn draw_next(&mut self, draw: &mut Drawing) {
        if draw.line.is_none() {
            draw.line = Some(Self::raster_line(draw));
        }
        let done = self.draw_dot(
            &draw.command,
            &draw.lookup,
            draw.texture.map(|(_, word)| word),
            draw.line.as_mut().unwrap(),
        );
        if done {
            draw.line = None;
            draw.row += 1;
            draw.texture = None;
            draw.overlap = 0;
        } else if draw.texture.is_some() {
            // A six-state dot keeps the character port free for its duration.
            let clocks = if self.pending_pixel.is_some() { 6 } else { 1 };
            draw.overlap = (draw.overlap + clocks).min(COMMAND_WORD_CLOCKS);
        }
    }
    /// Start the next character word's read during the dots already plotted
    /// from the current word. A completed overlap delivers the word at this
    /// dot boundary; a partial one leaves the remaining read phase.
    #[inline(always)]
    fn overlap_fetch(&mut self, draw: &mut Drawing, vram_busy: bool) {
        let overlap = std::mem::take(&mut draw.overlap);
        if overlap == 0 || vram_busy || self.phase != 0 || draw.row > draw.rows {
            return;
        }
        let next = draw.texture_address(self.draw_control);
        let Some(address) =
            next.filter(|&address| draw.texture.is_none_or(|(old, _)| old != address))
        else {
            draw.overlap = overlap;
            return;
        };
        if overlap >= COMMAND_WORD_CLOCKS {
            draw.texture = Some((address, self.word(address)));
        } else {
            self.phase = overlap;
        }
    }
    fn advance_phase(
        &mut self,
        clocks: u32,
        vram_busy: bool,
        framebuffer_busy: bool,
    ) -> Result<bool, BusError> {
        debug_assert!(clocks > 0 && clocks <= self.clocks_to_event());
        self.advance_erase(clocks);
        if !self.running {
            return Ok(false);
        }
        if let Some(left) = self.stop_remaining {
            if clocks == left {
                self.running = false;
                self.drawing = None;
                self.pending_pixel = None;
                self.stop_remaining = None;
                return Ok(false);
            }
            self.stop_remaining = Some(left - clocks);
        }
        let tables_pending = self.drawing.as_deref().is_some_and(Drawing::tables_pending);
        let texture_pending = self.pending_pixel.is_none()
            && self
                .drawing
                .as_ref()
                .is_some_and(|draw| draw.texture_pending(self.draw_control));
        let rejected = framebuffer_busy
            && self.pending_pixel.is_none()
            && self.drawing.as_ref().is_some_and(|draw| {
                let line;
                let current = match &draw.line {
                    Some(current) => current,
                    None => {
                        line = Self::raster_line(draw);
                        &line
                    }
                };
                current.dot > current.last
            });
        let needs_vram = self.pending_pixel.is_none()
            && (self.drawing.is_none() || tables_pending || texture_pending);
        if (vram_busy && needs_vram)
            || (framebuffer_busy
                && self.drawing.is_some()
                && !tables_pending
                && !texture_pending
                && !rejected)
        {
            return Ok(false);
        }
        if let Some(mut pixel) = self.pending_pixel.take() {
            pixel.clocks -= clocks;
            if pixel.clocks == 0 {
                if let Some(color) = pixel.color {
                    self.buffers[pixel.buffer][pixel.address..pixel.address + 2]
                        .copy_from_slice(&color.to_be_bytes());
                    #[cfg(any(test, feature = "video-worker"))]
                    self.record_display_write(pixel.buffer, pixel.address, 2);
                }
                if self
                    .drawing
                    .as_ref()
                    .is_some_and(|draw| draw.row > draw.rows)
                {
                    self.drawing = None;
                }
            } else {
                self.pending_pixel = Some(pixel);
            }
            return Ok(false);
        }
        if let Some(mut draw) = self.drawing.take() {
            if draw.tables_pending() {
                self.phase += clocks;
                if self.phase == COMMAND_WORD_CLOCKS {
                    self.phase = 0;
                    // ST-013 §5.3 table5.2: A, B, C, D are independent
                    // VRAM words. A CPU grant pauses this fetch, without
                    // resampling earlier vertices or touching the framebuffer.
                    if draw.shade_read < 4 {
                        let v = self.word(usize::from(draw.command[14]) * 8 + draw.shade_read * 2);
                        draw.shade[draw.shade_read] =
                            std::array::from_fn(|ch| i32::from(v >> (ch * 5) & 31) - 16);
                        draw.shade_read += 1;
                    } else {
                        // ST-013 §3.1 step5 / §5.2: load the lookup table
                        // before character drawing. Retain all sixteen words,
                        // including entries not selected by the texture.
                        draw.lookup[draw.lookup_read] =
                            self.word(usize::from(draw.command[3]) * 8 + draw.lookup_read * 2);
                        draw.lookup_read += 1;
                    }
                }
                self.drawing = Some(draw);
                return Ok(false);
            }
            if clocks == 0 {
                self.drawing = Some(draw);
                return Ok(false);
            }
            if draw.texture_pending(self.draw_control) {
                self.phase += clocks;
                if self.phase == COMMAND_WORD_CLOCKS {
                    self.phase = 0;
                    let address = draw.texture_address(self.draw_control).unwrap();
                    draw.texture = Some((address, self.word(address)));
                }
                self.drawing = Some(draw);
                return Ok(false);
            }
            self.draw_next(&mut draw);
            self.overlap_fetch(&mut draw, vram_busy);
            if draw.row <= draw.rows || self.pending_pixel.is_some() {
                self.drawing = Some(draw);
            }
            return Ok(false);
        }
        self.phase += clocks;
        if self.phase < COMMAND_WORD_CLOCKS {
            return Ok(false);
        }
        self.phase -= COMMAND_WORD_CLOCKS;
        if self.pc + 32 > VRAM_SIZE || self.pc & 31 != 0 {
            return self.invalid();
        }
        // §8.3 fig.8.3: +1E is dummy and is skipped during table fetch.
        // Retain the existing final decode phase without issuing a RAM read.
        if self.command_read != 15 {
            self.command_words[self.command_read] = self.word(self.pc + self.command_read * 2);
        }
        self.command_read += 1;
        if self.command_read != 16 {
            return Ok(false);
        }
        self.command_read = 0;
        self.command(self.command_words)
    }
    fn word(&self, offset: usize) -> u16 {
        let offset = offset & (VRAM_SIZE - 1);
        u16::from_be_bytes([self.vram[offset], self.vram[(offset + 1) & (VRAM_SIZE - 1)]])
    }
    fn command(&mut self, c: [u16; 16]) -> Result<bool, BusError> {
        self.copr = (self.pc / 8) as u16;
        if c[0] & 0x8000 != 0 {
            self.edsr |= 2;
            self.running = false;
            return Ok(true);
        }
        // The manual defines command codes 0-2, 4-6 and 8-10 and prohibits
        // the others (§6.1 table 6.1), puts tables at 20H boundaries (§6.2)
        // and prohibits a call inside a subroutine (§6.1). Retail command
        // lists hold such values, some of them garbage, and the machine
        // draws on. What it does then is taken from the reference
        // emulators (Mednafen/Beetle Saturn `DoDrawing`, Ymir
        // `VDP1ProcessCommand`), which agree except as noted below; see
        // docs/hardware-conformance.md.
        if c[0] & 0x4000 == 0 {
            match c[0] & 15 {
                // 3 draws as the distorted sprite and 7 as the polyline.
                0..=7 => self.draw_command(&c),
                // 11 sets the user clipping area as 8 does.
                8 | 11 => self.user = [Self::point(&c, 6), Self::point(&c, 10)],
                9 => self.system = Self::point(&c, 10),
                10 => self.local = Self::point(&c, 6),
                // 12-15 stop drawing where they are: no END is fetched,
                // CEF stays clear and no draw-end interrupt is raised.
                // Mednafen ends drawing so; Ymir reads the table again
                // until the frame ends, and would go on if it changed.
                _ => {
                    self.running = false;
                    return Ok(false);
                }
            }
        }
        // ST-013 §2: command-table reads wrap at the end of VRAM.
        let next = (self.pc + 32) & (VRAM_SIZE - 1);
        // CMDLINK is the address divided by 8; its two low bits are not
        // used, so a jump always reaches a 20H boundary.
        let link = (usize::from(c[1]) * 8) & !31;
        self.pc = match c[0] >> 12 & 3 {
            0 => next,
            1 => link,
            2 => {
                // A call inside a subroutine jumps and keeps the first
                // return address.
                self.return_address.get_or_insert(next);
                link
            }
            // A return without a call goes on to the next table.
            _ => self.return_address.take().unwrap_or(next),
        };
        Ok(false)
    }
    fn invalid<T>(&self) -> Result<T, BusError> {
        Err(BusError::UnsupportedDevice {
            address: VRAM + self.pc as u32,
            width: 32,
        })
    }
    fn point(c: &[u16; 16], index: usize) -> Point {
        Point {
            x: i32::from((c[index] << 3) as i16 >> 3),
            y: i32::from((c[index + 1] << 3) as i16 >> 3),
        }
    }
    fn draw_command(&mut self, c: &[u16; 16]) {
        // The retained command names the defined code its alias draws as.
        let mut command = *c;
        let kind = match c[0] & 15 {
            3 => 2,
            7 => 5,
            kind => kind,
        };
        command[0] = c[0] & !15 | kind;
        let mode = c[2];
        // §6.3.1: HSS is valid only for scaled and distorted sprites, and
        // other commands fix it to 0. Retail titles set it on polygons. It
        // is given no function there, neither the halved source nor the
        // end-code rule, as the reference emulators draw such commands.
        if !matches!(kind, 1 | 2) {
            command[2] &= !0x1000;
        }
        let c = &command;
        let textured = kind <= 2;
        let width = i32::from(c[5] >> 8 & 63) * 8;
        let height = i32::from(c[5] & 255);
        let mut p = [
            Self::point(c, 6),
            Self::point(c, 8),
            Self::point(c, 10),
            Self::point(c, 12),
        ];
        if textured && (width == 0 || height == 0) {
            return;
        }
        if kind == 0 {
            p[2] = Point {
                x: p[0].x + width - 1,
                y: p[0].y + height - 1,
            };
        }
        if kind == 1 {
            let zoom = c[0] >> 8 & 15;
            // The 1997 VDP1 manual, §6.1 Fig. 6.2, rounds centered offsets
            // down. A negative extent reverses raster traversal independently
            // of the character read direction programmed in CMDCTRL.
            // §6.1 defines the zoom points whose two fields are both
            // nonzero, and 0 for two coordinates, and prohibits the rest.
            // On the reference VDP1 each field works alone: a zero field
            // takes its axis from vertices A and C, the other from the
            // zoom point and the display size.
            if zoom & 3 != 0 {
                p[0].x -= (p[1].x * (i32::from(zoom & 3) - 1)).div_euclid(2);
                p[2].x = p[0].x + p[1].x;
            }
            if zoom >> 2 != 0 {
                p[0].y -= (p[1].y * (i32::from(zoom >> 2) - 1)).div_euclid(2);
                p[2].y = p[0].y + p[1].y;
            }
        }
        if kind <= 1 {
            p[1] = Point {
                x: p[2].x,
                y: p[0].y,
            };
            p[3] = Point {
                x: p[0].x,
                y: p[2].y,
            };
        }
        for point in &mut p {
            point.x += self.local.x;
            point.y += self.local.y;
        }
        let rows = match kind {
            6 => 0,
            5 => 3,
            _ => p[0].distance(p[3]).max(p[1].distance(p[2])),
        };
        self.drawing = Some(Box::new(Drawing {
            command,
            points: p,
            shade: [[0; 3]; 4],
            shade_read: if mode & 4 != 0 { 0 } else { 4 },
            lookup: [0; 16],
            lookup_read: if textured && mode >> 3 & 7 == 1 {
                0
            } else {
                16
            },
            texture: None,
            overlap: 0,
            row: 0,
            rows,
            line: None,
            clip: if mode & 0x800 == 0 {
                let (width, height, _) = self.geometry();
                let mut low = Point::default();
                let mut high = Point {
                    x: self.system.x.min(width as i32 - 1),
                    y: self
                        .system
                        .y
                        .min((height * if self.draw_control & 8 != 0 { 2 } else { 1 }) as i32 - 1),
                };
                if mode & 0x600 == 0x400 {
                    low.x = low.x.max(self.user[0].x);
                    low.y = low.y.max(self.user[0].y);
                    high.x = high.x.min(self.user[1].x);
                    high.y = high.y.min(self.user[1].y);
                }
                Some([low, high])
            } else {
                None
            },
        }));
    }
    fn raster_line(draw: &Drawing) -> RasterLine {
        Self::build_raster_line::<true>(draw)
    }
    fn build_raster_line<const PIXEL_INPUTS: bool>(draw: &Drawing) -> RasterLine {
        let Drawing {
            command: c,
            points: p,
            shade,
            row,
            rows,
            ..
        } = draw;
        let kind = c[0] & 15;
        let (a, b, uv0, uv1, shade0, shade1) = if kind == 6 {
            (p[0], p[1], (0, 0), (0, 0), shade[0], shade[1])
        } else if kind == 5 {
            let a = *row as usize;
            let b = (a + 1) % 4;
            (p[a], p[b], (0, 0), (0, 0), shade[a], shade[b])
        } else {
            let a = p[0].lerp(p[3], *row, *rows);
            let b = p[1].lerp(p[2], *row, *rows);
            if PIXEL_INPUTS {
                let sa = std::array::from_fn(|ch| lerp(shade[0][ch], shade[3][ch], *row, *rows));
                let sb = std::array::from_fn(|ch| lerp(shade[1][ch], shade[2][ch], *row, *rows));
                let v = lerp(0, i32::from(c[5] & 255) - 1, *row, *rows);
                (a, b, (0, v), (i32::from(c[5] >> 8 & 63) * 8 - 1, v), sa, sb)
            } else {
                // Pre-clipping selects dot boundaries using only A and B.
                // Deadline queries do not need the data used to draw a dot.
                (a, b, (0, 0), (0, 0), [0; 3], [0; 3])
            }
        };
        let mut line = RasterLine {
            a,
            b,
            uv0,
            uv1,
            shade0,
            shade1,
            textured: kind <= 2,
            dot: 0,
            last: a.distance(b),
            end_codes: 0,
            end_code_dot: None,
            texture: None,
            anti_alias: kind <= 4,
            anti_aliased: false,
        };
        if let Some(clip) = draw.clip {
            line.preclip(clip);
        }
        if PIXEL_INPUTS && line.textured && line.dot <= line.last {
            line.texture = Some(TextureLine::new(c, &line));
        }
        line
    }
    #[inline(always)]
    fn texture_coordinates(c: &[u16; 16], line: &RasterLine, control: u16) -> (usize, bool) {
        let texture = line.texture.as_ref().expect("active textured raster row");
        (texture.pixel(c, control), c[2] & 0x1000 != 0)
    }
    #[cfg(test)]
    fn literal_texture_coordinates(
        c: &[u16; 16],
        line: &RasterLine,
        control: u16,
    ) -> (usize, bool) {
        let w = usize::from(c[5] >> 8 & 63) * 8;
        let h = usize::from(c[5] & 255);
        let steps = line.a.distance(line.b) as usize;
        // Pre-clipping can reverse traversal. Evaluate the original line's
        // sample in reverse order, retaining its full span and phase.
        let dot = if line.uv0.0 > line.uv1.0 {
            steps - line.dot as usize
        } else {
            line.dot as usize
        };
        let high_speed = c[2] & 0x1000 != 0;
        let filtered = high_speed && steps + 1 < w;
        let source = if filtered { w / 2 } else { w };
        // 1997 manual §6.3 fig.6.5: reduction selects source-bin centers;
        // expansion distributes repeats between the endpoints (half ties
        // retain the earlier sample). HSS first forms the half-width source,
        // then scales it, rather than quantizing ordinary samples to parity.
        // See docs/vdp1-sampling.md for literal rows and generalization limits.
        let mut u = if source > steps + 1 {
            (2 * dot + 1) * source / (2 * (steps + 1))
        } else if steps == 0 {
            0
        } else {
            (2 * dot * (source - 1) + steps - 1) / (2 * steps)
        };
        let mut v = lerp(line.uv0.1, line.uv1.1, line.dot, line.a.distance(line.b)) as usize;
        if c[0] & 0x10 != 0 {
            u = source - 1 - u;
        }
        if c[0] & 0x20 != 0 {
            v = h - 1 - v;
        }
        if filtered {
            u = 2 * u + usize::from(control & 0x10 != 0);
        }
        (v * w + u, high_speed)
    }
    /// The character dot's bits in `word` and whether they are an end code.
    /// An RGB dot is decoded by its top two bits, as on the reference VDP1
    /// (Mednafen/Beetle Saturn `TexFetch`): 01 is an end code and, without
    /// SPD, 00 is transparent.
    #[inline(always)]
    fn character_dot(mode: u16, word: u16, pixel: usize) -> (u16, bool) {
        match mode {
            0 | 1 => {
                let raw = word >> ((3 - pixel % 4) * 4) & 15;
                (raw, raw == 15)
            }
            2..=4 => {
                let raw = word >> ((1 - pixel % 2) * 8) & 255;
                (raw, raw == 255)
            }
            _ => (word, word & 0xC000 == 0x4000),
        }
    }
    /// The color a character dot draws, or `None` for a transparent one.
    #[inline(always)]
    fn character_color(c: &[u16; 16], lookup: &[u16; 16], raw: u16) -> Option<u16> {
        let mode = c[2] >> 3 & 7;
        let raw = if (2..=4).contains(&mode) {
            raw & ((1 << (mode + 4)) - 1)
        } else {
            raw
        };
        let transparent = if mode >= 5 { raw < 0x4000 } else { raw == 0 };
        if transparent && c[2] & 0x40 == 0 {
            return None;
        }
        Some(match mode {
            0 => c[3] & !15 | raw,
            1 => lookup[usize::from(raw)],
            2..=4 => c[3] & !((1 << (mode + 4)) - 1) | raw,
            _ => raw,
        })
    }
    #[inline(always)]
    fn draw_dot(
        &mut self,
        c: &[u16; 16],
        lookup: &[u16; 16],
        texture: Option<u16>,
        line: &mut RasterLine,
    ) -> bool {
        if line.dot > line.last {
            return true;
        }
        let RasterLine {
            a,
            b,
            shade0,
            shade1,
            textured,
            ..
        } = *line;
        let steps = a.distance(b);
        let n = line.dot;
        // Sprite and polygon rows are drawn with anti-aliasing: a step that
        // moves both X and Y first plots one extra dot, sharing the next
        // dot's color, so adjacent rows leave no gaps. The extra dot
        // follows the reference VDP1 (Mednafen/Beetle Saturn `aa_xy_inc`):
        // it takes the X step first when X and Y advance in the same
        // direction, and the Y step first otherwise. It costs one dot clock.
        let mut point = a.lerp(b, n, steps);
        let mut extra = false;
        if line.anti_alias && n > 0 && !line.anti_aliased {
            let previous = a.lerp(b, n - 1, steps);
            if previous.x != point.x && previous.y != point.y {
                point = if (b.x - a.x).signum() == (b.y - a.y).signum() {
                    Point {
                        x: point.x,
                        y: previous.y,
                    }
                } else {
                    Point {
                        x: previous.x,
                        y: point.y,
                    }
                };
                extra = true;
            }
        }
        line.anti_aliased = extra;
        // The cursor advances even for transparent, clipped or mesh pixels.
        // Character data comes from the retained physical word; publication
        // uses the independent framebuffer port.
        (|| {
            let mut color = c[3];
            if textured {
                // ST-013 §6.3/fig.6.5: HSS samples only the selected
                // original X parity on reduced raster lines. Expansion retains
                // ordinary sampling. EOS refers to source coordinates even
                // when the command flips horizontally.
                let (pixel, high_speed) = Self::texture_coordinates(c, line, self.draw_control);
                let mode = c[2] >> 3 & 7;
                let word =
                    texture.expect("texture data must be fetched before the framebuffer phase");
                let (raw, end) = Self::character_dot(mode, word, pixel);
                // An end-code dot is never drawn. HSS ignores end codes for
                // row termination at every magnification (§6.3) but still
                // leaves the dot transparent (reference VDP1). The dot
                // itself counts an end code, not its extra dot.
                if end && c[2] & 0x80 == 0 {
                    // ST-013 §6.3: a row ends when two end codes are read.
                    // Expansion repeats one character dot without another
                    // read, so its repeats do not count again (Mednafen also
                    // counts per texel step). Otherwise a doubled outline end
                    // code ended Shining Force III's expanded sprite rows.
                    if extra || high_speed || line.end_code_dot == Some(pixel) {
                        return;
                    }
                    line.end_code_dot = Some(pixel);
                    line.end_codes += 1;
                    if line.end_codes == 2 {
                        line.dot = line.last;
                    }
                    return;
                }
                let Some(drawn) = Self::character_color(c, lookup, raw) else {
                    return;
                };
                color = drawn;
            }
            let shade = std::array::from_fn(|ch| lerp(shade0[ch], shade1[ch], n, steps));
            self.plot(point, color, c[2], shade);
        })();
        if extra {
            return false;
        }
        line.dot += 1;
        if let Some(texture) = &mut line.texture {
            texture.advance();
        }
        line.dot > line.last
    }
    #[inline(always)]
    fn plot(&mut self, p: Point, color: u16, mode: u16, shade: [i32; 3]) {
        let (width, height, bytes) = self.geometry();
        // ST-013 §4.2/fig.4.1: choose logical even/odd rows, then
        // pack them into the 256 physical framebuffer rows. CPU accesses and
        // erase Y coordinates continue to address physical rows.
        let interlace = self.draw_control & 8 != 0;
        if interlace && (p.y & 1) != i32::from(self.draw_control >> 2 & 1) {
            return;
        }
        let buffer_y = if interlace { p.y >> 1 } else { p.y };
        if p.x < 0
            || p.y < 0
            || p.x > self.system.x
            || p.y > self.system.y
            || p.x as usize >= width
            || buffer_y as usize >= height
        {
            return;
        }
        if mode & 0x400 != 0 {
            let inside = p.x >= self.user[0].x
                && p.x <= self.user[1].x
                && p.y >= self.user[0].y
                && p.y <= self.user[1].y;
            if inside == (mode & 0x200 != 0) {
                return;
            }
        }
        if mode & 0x100 != 0 && (p.x ^ p.y) & 1 != 0 {
            return;
        }
        let at = (buffer_y as usize * width + p.x as usize) * bytes;
        if bytes == 1 {
            self.buffers[self.draw][at] = color as u8;
            return;
        }
        let old =
            u16::from_be_bytes([self.buffers[self.draw][at], self.buffers[self.draw][at + 1]]);
        let mut out = color;
        if mode & 0x8000 != 0 {
            out = old | 0x8000;
        } else if mode & 7 == 1 {
            if old & 0x8000 == 0 {
                self.pending_pixel = Some(PendingPixel {
                    buffer: self.draw,
                    address: at,
                    color: None,
                    clocks: 5,
                });
                return;
            }
            out = (old & 0x7BDE) >> 1 | 0x8000;
        } else if mode & 7 == 5 {
            // Colour calculation 5, the Gouraud bit with shadow, is
            // prohibited (§6.3, colour calculation). The reference VDP1
            // reads the background as shadow does and then writes 0
            // (Mednafen/Beetle Saturn `PlotPixel`). The 8-bit framebuffer
            // above has no colour calculation and takes the dot.
            out = 0;
        } else if mode & 7 != 0 {
            out = color & 0x8000;
            for (ch, correction) in shade.iter().enumerate() {
                let mut component = i32::from(color >> (ch * 5) & 31);
                if mode & 4 != 0 {
                    component = (component + correction).clamp(0, 31);
                }
                if mode & 3 == 2 {
                    component >>= 1;
                }
                if mode & 3 == 3 && old & 0x8000 != 0 {
                    component = (component + i32::from(old >> (ch * 5) & 31)) >> 1;
                }
                out |= (component as u16) << (ch * 5);
            }
        }
        if mode & 1 != 0 && mode & 0x8000 == 0 {
            // ST-013 §6.3: shadow and translucency take six times the
            // replacement time. Retain the sampled background and the
            // physical buffer through the five remaining clocks. Other
            // masters may access memory between read and publication.
            self.pending_pixel = Some(PendingPixel {
                buffer: self.draw,
                address: at,
                color: Some(out),
                clocks: 5,
            });
        } else {
            self.buffers[self.draw][at..at + 2].copy_from_slice(&out.to_be_bytes());
        }
    }
}

#[cfg(test)]
mod anti_alias_tests;
#[cfg(test)]
mod display_journal_tests;
#[cfg(test)]
mod erase_tests;
#[cfg(test)]
mod owned_texture_run_tests;
#[cfg(test)]
mod preclip_tests;
#[cfg(test)]
mod progress_tests;
#[cfg(test)]
mod sampling_tests;
#[cfg(test)]
mod table_tests;
#[cfg(test)]
mod undefined_command_tests;

#[cfg(test)]
mod vbe_tests;

#[cfg(test)]
mod display_erase_row_tests;

#[cfg(any(test, feature = "kernel-experiment"))]
impl crate::Machine {
    pub fn enable_owned_texture_runs(&mut self, enabled: bool) {
        self.bus.vdp1.owned_texture_runs = enabled;
    }
    pub fn owned_texture_runs_enabled(&self) -> bool {
        self.bus.vdp1.owned_texture_runs
    }
    pub fn enable_vdp1_geometry_deadlines(&mut self, enabled: bool) {
        self.bus.vdp1.geometry_deadlines = enabled;
    }
    pub fn vdp1_geometry_deadlines_enabled(&self) -> bool {
        self.bus.vdp1.geometry_deadlines
    }
    pub fn vdp1_geometry_deadline_queries(&self) -> u64 {
        self.bus.vdp1.geometry_deadline_queries.get()
    }
    pub fn enable_display_erase_rows(&mut self, enabled: bool) {
        self.bus.vdp1.enable_display_erase_rows(enabled);
    }
    pub fn display_erase_row_counts(&self) -> Vec<u64> {
        self.bus.vdp1.display_erase_row_counts()
    }
}
