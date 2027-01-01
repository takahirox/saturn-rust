//! Full scanlines in the replay renderer. VRAM and CRAM changes invalidate
//! every row. Compare all other inputs at HBlank, after line-start latches
//! and the VDP1 front changes preceding that edge have taken effect.
//!
//! A fade changes only a color calculation ratio or the color offset
//! every field. Those act in the last stage of composition, on images
//! that stay the same, so a row whose other inputs are unchanged keeps the
//! images of each dot (its taps) and only that stage runs again.
use super::{Tap, Vdp2, fetch::HeldWords, tables::LineTables};
use crate::vdp1::Vdp1;

#[derive(Default)]
pub(crate) struct RetainedRows {
    run: u16,
    enabled: bool,
    split: bool,
    valid: [u64; 4],
    repeated: [u64; 4],
    /// Rows whose taps describe the stored inputs.
    tapped: [u64; 4],
    rows: Vec<Row>,
    #[cfg(test)]
    pub(crate) hits: usize,
    #[cfg(test)]
    pub(crate) composed: usize,
}

impl RetainedRows {
    // On displays with frequent mid-line writes, a cheap copy between
    // full redraws can increase the gap to the next image. Require a
    // sustained change in workload before switching either way.
    // Short stable intervals can still be followed by bursts of
    // back-to-back presentations. Sample several seconds of scanout.
    pub(crate) const WINDOW: u16 = 256;

    pub(crate) fn finish_field(&mut self) {
        let whole = !std::mem::take(&mut self.split);
        if self.enabled == whole {
            self.run = 0;
        } else {
            self.run += 1;
            if self.run == Self::WINDOW {
                self.enabled = whole;
                self.run = 0;
                self.clear();
            }
        }
    }

    pub(crate) fn reset(&mut self) {
        self.clear();
        self.enabled = false;
        self.run = 0;
        self.split = true;
    }

    #[cfg(test)]
    pub(crate) fn warm(&mut self) {
        self.finish_field();
        for _ in 0..Self::WINDOW {
            self.finish_field();
        }
    }

    // The journal has already flushed the beam. Before admission a
    // large DMA upload only needs the original copy, with no second
    // read of the destination and no row state to invalidate.
    pub(crate) fn update(&mut self, destination: &mut [u8], bytes: &[u8]) {
        if self.enabled {
            if destination == bytes {
                return;
            }
            self.clear();
        }
        destination.copy_from_slice(bytes);
    }

    pub(super) fn clear(&mut self) {
        self.valid.fill(0);
    }
}

struct Row {
    registers: [u16; 0x90],
    pal: bool,
    tables: LineTables,
    front: Vec<u8>,
    pixels: Vec<u8>,
    history: [[u8; 3]; 2],
    words: HeldWords,
    taps: Vec<Tap>,
}

/// The color calculation ratios CCRSA to CCRLB and the color offset
/// values COAR to COBB: registers that only the last stage of composition
/// reads, the ratios through the image that carries one.
const LAST_STAGE: [std::ops::Range<usize>; 2] = [0x100 / 2..0x110 / 2, 0x114 / 2..0x120 / 2];

/// The registers are equal outside `LAST_STAGE`.
fn equal_before_last_stage(a: &[u16; 0x90], b: &[u16; 0x90]) -> bool {
    let [ratios, offsets] = LAST_STAGE;
    a[..ratios.start] == b[..ratios.start]
        && a[ratios.end..offsets.start] == b[ratios.end..offsets.start]
        && a[offsets.end..] == b[offsets.end..]
}

impl Vdp2 {
    /// Compose a row again from its taps after only registers of
    /// `LAST_STAGE` changed: a tap holds every other input of that stage.
    fn compose_taps(&self, taps: &[Tap], pixels: &mut [u8]) {
        let byte =
            |register: usize, high: bool| (self.word(register) >> (u8::from(high) * 8) & 31) as u8;
        // By `Tap::source`. The sprite screen itself supplies no ratio.
        let ratios: [u8; 16] = std::array::from_fn(|source| match source {
            0..=3 => byte(0x108 + source / 2 * 2, source % 2 != 0),
            4 => byte(0x10C, false),
            5 => byte(0x10E, true),
            7 => byte(0x10E, false),
            8.. => byte(0x100 + (source - 8) / 2 * 2, source % 2 != 0),
            _ => 0,
        });
        for (tap, pixel) in taps.iter().zip(pixels.as_chunks_mut::<4>().0) {
            let mut tap = *tap;
            tap.ratio = ratios[usize::from(tap.source & 15)];
            pixel[..3].copy_from_slice(&self.finish_tap(tap));
            pixel[3] = 255;
        }
    }
    pub(crate) fn scanline_retained(
        &mut self,
        sprites: &Vdp1,
        line: usize,
        memo: &mut RetainedRows,
    ) {
        // ST-058 §§3, 6–8. Only a complete progressive row can be reused.
        // Density changes, rotation, slot-driven reads and an earlier
        // beam flush all require the normal path, including its history.
        if self.scan_x != 0 || self.word(0) & 0x8000 == 0 {
            memo.split = true;
            return self.scanline(sprites, line);
        }
        if !memo.enabled {
            return self.scanline(sprites, line);
        }
        let size = self.dimensions();
        if !self.uses_live_memory()
            || size != self.scan_size
            || line >= size.1
            || self.word(0) & 0xc4 != 0
            || self.word(0x20) & 0x30 != 0
            || self.line_tables.line != Some(line)
            || !self.rotation_line_ready(line)
            || self.scan_error.is_some()
            || self
                .display_fetch
                .words
                .iter()
                .flatten()
                .flatten()
                .any(|w| w.get().is_some())
        {
            return self.scanline(sprites, line);
        }
        let Some(front) = sprites.normal_display_row(line) else {
            return self.scanline(sprites, line);
        };
        let start = line * size.0 * 4;
        let end = start + size.0 * 4;
        let bit = 1u64 << (line % 64);
        let valid = &mut memo.valid[line / 64];
        // Reusing every second row in a two-field animation makes
        // rendering cost alternate sharply. Require a second identical
        // observation before storing any output for reuse.
        let repeated = &mut memo.repeated[line / 64];
        // `near`: equal but for the registers of the last stage.
        let (same, near) = if *valid & bit != 0 {
            let row = &memo.rows[line];
            let near = row.pal == self.pal
                && equal_before_last_stage(&row.registers, &self.registers)
                && row.tables == self.line_tables
                && row.front == front;
            (near && row.registers == self.registers, near)
        } else {
            (false, false)
        };
        if same && *repeated & bit != 0 {
            let row = &memo.rows[line];
            self.scanning[start..end].copy_from_slice(&row.pixels);
            self.scan_x = size.0;
            self.scan_history = row.history;
            // A mode write can restart scanout on this same line.
            // Even live reads must keep the display port's last words.
            self.display_fetch.words.clone_from(&row.words);
            #[cfg(test)]
            {
                memo.hits += 1;
            }
            // The stored row is this line as composed whenever it last
            // came here, which need not be the field before: a capture
            // holds whatever was drawn since and is owed these dots.
            self.capture_software_row(line, false);
            return;
        }
        let tapped = &mut memo.tapped[line / 64];
        if near && !same && *tapped & bit != 0 {
            // The taps were taken with the history and words stored.
            let row = &mut memo.rows[line];
            let mut scanning = std::mem::take(&mut self.scanning);
            self.compose_taps(&row.taps, &mut scanning[start..end]);
            row.pixels.clear();
            row.pixels.extend_from_slice(&scanning[start..end]);
            self.scanning = scanning;
            row.registers = self.registers;
            *repeated |= bit;
            self.scan_x = size.0;
            self.scan_history = row.history;
            self.display_fetch.words.clone_from(&row.words);
            #[cfg(test)]
            {
                memo.composed += 1;
            }
            // New dots, for a capture too. No line of a player's capture
            // reaches here today: one it leaves to this renderer has
            // gradation on, which no tap describes, or follows a memory
            // change past the field's last band, which cleared every row.
            self.capture_software_row(line, false);
            return;
        }
        memo.rows
            .resize_with(memo.rows.len().max(line + 1), || Row {
                registers: [0; 0x90],
                pal: false,
                tables: LineTables::default(),
                front: Vec::new(),
                pixels: Vec::new(),
                history: [[0; 3]; 2],
                words: Default::default(),
                taps: Vec::new(),
            });
        // Only the last stage's registers changed since the row was
        // stored: this is likely a fade, so keep the row's taps.
        let fading = near && !same;
        let mut taps = std::mem::take(&mut memo.rows[line].taps);
        taps.clear();
        if fading {
            self.scan_region(sprites, line, size.0, Some(&mut taps));
        } else {
            self.scanline(sprites, line);
        }
        let row = &mut memo.rows[line];
        row.taps = taps;
        if self.scan_error.is_some() {
            *tapped &= !bit;
            return;
        }
        // A row no tap describes waits for an identical observation.
        let fading = fading && row.taps.len() == size.0;
        if same || fading {
            row.pixels.clear();
            row.pixels.extend_from_slice(&self.scanning[start..end]);
            row.history = self.scan_history;
            row.words.clone_from(&self.display_fetch.words);
            row.registers = self.registers;
            *repeated |= bit;
            if fading {
                *tapped |= bit;
            }
        } else {
            row.registers = self.registers;
            row.pal = self.pal;
            row.tables.clone_from(&self.line_tables);
            row.front.clear();
            row.front.extend_from_slice(front);
            *valid |= bit;
            *repeated &= !bit;
            *tapped &= !bit;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::VDP2;

    #[test]
    fn retained_rows_require_sustained_whole_lines_and_tolerate_one_split() {
        let sprites = Vdp1::default();
        let mut video = Vdp2::default();
        video.write16(VDP2, 0x8000).unwrap();
        let mut rows = RetainedRows::default();
        let field = |video: &mut Vdp2, rows: &mut RetainedRows, split: bool| {
            video.begin_scanline(0);
            if split {
                video.scan_to(&sprites, 0, 1);
            }
            video.scanline_retained(&sprites, 0, rows);
            rows.finish_field();
        };
        for _ in 0..RetainedRows::WINDOW - 1 {
            field(&mut video, &mut rows, false);
        }
        assert!(!rows.enabled);
        video.write16(VDP2, 0).unwrap();
        field(&mut video, &mut rows, false);
        video.write16(VDP2, 0x8000).unwrap();
        assert_eq!(rows.run, 0);
        field(&mut video, &mut rows, false);
        field(&mut video, &mut rows, true);
        for _ in 0..RetainedRows::WINDOW {
            assert!(!rows.enabled);
            field(&mut video, &mut rows, false);
        }
        assert!(rows.enabled);
        for _ in 0..3 {
            field(&mut video, &mut rows, false);
        }
        assert_eq!(rows.hits, 1);
        field(&mut video, &mut rows, true);
        field(&mut video, &mut rows, false);
        assert_eq!(rows.hits, 2);
        for _ in 0..RetainedRows::WINDOW {
            assert!(rows.enabled);
            field(&mut video, &mut rows, true);
        }
        assert!(!rows.enabled);
        assert_eq!(rows.valid, [0; 4]);
        for _ in 0..RetainedRows::WINDOW + 2 {
            field(&mut video, &mut rows, false);
        }
        assert_eq!(rows.hits, 2);
        field(&mut video, &mut rows, false);
        assert_eq!(rows.hits, 3);
        rows.reset();
        assert!(!rows.enabled);
    }

    /// Two 32,768-color cell screens, or with `four` those and two
    /// 16-color ones, sprites and a line color screen over seeded memory,
    /// as a renderer with retained rows and as one without.
    fn faded(control: u16, line_color: u16, four: bool) -> [Vdp2; 2] {
        std::array::from_fn(|_| {
            let mut video = Vdp2::default();
            for (at, value) in [
                (0x00, 0x8000),
                (0x0E, 0x1327),
                (0x10, 0x0155),
                (0x12, 0x4444),
                (0x14, 0xEE55),
                (0x16, 0x4444),
                (0x18, 0x55EE),
                (0x1A, 0x4444),
                (0x1C, 0x55EE),
                (0x1E, 0x4444),
                (0x20, if four { 0x000F } else { 0x0003 }),
                (0xFA, 0x0706),
                (0x28, 0x1030),
                (0x30, 0xC000),
                (0x32, 0xC000),
                (0x44, 0x0101),
                (0x46, 0x0101),
                (0x78, 1),
                (0x7C, 1),
                (0x88, 1),
                (0x8C, 1),
                (0xA8, 3),
                (0xAA, 0x8000),
                (0xAC, 3),
                (0xAE, 0xC000),
                (0xE0, 0x1601),
                (0xE2, 0x0003),
                (0xE8, line_color),
                (0xEC, control),
                (0xF0, 0x0706),
                (0xF2, 0x0304),
                (0xF4, 0x0201),
                (0xF6, 0x0605),
                (0xF8, 0x0503),
                (0x110, 0x0061),
                (0x112, 0x0041),
            ] {
                video.write16(VDP2 + at, value).unwrap();
            }
            if four {
                // 16-color screens, each with its accesses in every bank.
                for at in (0x10..0x20).step_by(4) {
                    video.write16(VDP2 + at, 0x0123).unwrap();
                    video.write16(VDP2 + at + 2, 0x4567).unwrap();
                }
                video.write16(VDP2 + 0x28, 0).unwrap();
            }
            let mut seed = 0x2545_F491u32;
            let mut next = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as u8
            };
            video.vram.iter_mut().for_each(|byte| *byte = next());
            video.cram.iter_mut().for_each(|byte| *byte = next());
            video
        })
    }

    #[test]
    fn a_row_composed_from_its_taps_equals_the_row_rendered() {
        const LINES: usize = 3;
        let mut sprites = Vdp1::default();
        let mut seed = 0x9E37_79B9u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 12) as u16
        };
        // Every third dot has no sprite; one in eight is a shadow.
        for dot in 0..LINES * 512 {
            let data = match next() % 24 {
                0..8 => 0,
                8..11 => 0x07FE | next() & 0xE000,
                _ => next(),
            };
            sprites.write_front(dot * 2, &data.to_be_bytes());
        }
        let mut sources = [false; 16];
        // (CCCTL, LNCLEN, four normal screens, rows are composed from taps)
        for (control, line_color, four, tapped) in [
            (0x0023, 0, false, true),
            (0x007F, 0, false, true),
            (0x027F, 0x003F, false, true),
            (0x027F, 0, false, true),
            (0x0263, 0x0001, false, true),
            (0x017F, 0x0021, false, true),
            (0x0040, 0, false, true),
            (0x0000, 0, false, true),
            (0x007F, 0, true, true),
            (0x027F, 0, true, true),
            (0x047F, 0x003F, false, false),
        ] {
            let [mut video, mut reference] = faded(control, line_color, four);
            let mut rows = RetainedRows::default();
            rows.warm();
            let mut field = |video: &mut Vdp2,
                             reference: &mut Vdp2,
                             rows: &mut RetainedRows,
                             writes: &[(u32, u16)]| {
                for &(at, value) in writes {
                    video.write16(VDP2 + at, value).unwrap();
                    reference.write16(VDP2 + at, value).unwrap();
                }
                for line in 0..LINES {
                    video.begin_scanline(line);
                    video.scanline_retained(&sprites, line, rows);
                    reference.begin_scanline(line);
                    reference.scanline(&sprites, line);
                }
                rows.finish_field();
                assert_eq!(video.scan_error, None);
                let end = LINES * video.dimensions().0 * 4;
                assert!(
                    video.scanning[..end] == reference.scanning[..end],
                    "{control:x} {line_color:x} {writes:x?}"
                );
                for row in &rows.rows {
                    for tap in &row.taps {
                        sources[usize::from(tap.source)] |= tap.calculate;
                    }
                }
            };
            for _ in 0..3 {
                field(&mut video, &mut reference, &mut rows, &[]);
            }
            // A row is kept from its second identical observation, which
            // the first line's line tables delay by a field.
            let kept = rows.hits;
            assert!(kept >= LINES - 1);
            // Ratios of every source and both color offsets, a few a field.
            let mut fade = |count: usize| -> Vec<(u32, u16)> {
                (0..count)
                    .map(|_| match next() % 14 {
                        register @ 0..8 => (0x100 + u32::from(register) * 2, next() & 0x1F1F),
                        register => (0x114 + u32::from(register - 8) * 2, next() & 0x1FF),
                    })
                    .collect()
            };
            for _ in 0..12 {
                let writes = fade(3);
                field(&mut video, &mut reference, &mut rows, &writes);
            }
            let composed = rows.composed;
            assert_eq!(composed != 0, tapped, "{control:x}");
            if tapped {
                // The first changed field takes the taps.
                assert!(composed >= 10 * kept, "{control:x} {composed}");
            }
            // A register read before the last stage: rendered, then faded
            // again from new taps.
            field(&mut video, &mut reference, &mut rows, &[(0xF8, 0x0305)]);
            assert_eq!(rows.composed, composed);
            for _ in 0..6 {
                let writes = fade(2);
                field(&mut video, &mut reference, &mut rows, &writes);
            }
            assert_eq!(rows.composed > composed, tapped);
            // An unchanged field copies the composed rows. Rows that were
            // rendered wait for one identical observation first.
            if !tapped {
                field(&mut video, &mut reference, &mut rows, &[]);
            }
            let hits = rows.hits;
            field(&mut video, &mut reference, &mut rows, &[]);
            assert!(rows.hits >= hits + kept);
        }
        // Four normal screens, the back screen, the line color screen and
        // several sprite ratios supplied a ratio.
        assert!(
            sources[..4].iter().all(|used| *used) && sources[5] && sources[7],
            "{sources:?}"
        );
        assert!(sources[8..].iter().filter(|used| **used).count() >= 3);
    }

    /// Under a capture every line finished here travels as pixels, with
    /// the dots a scan gives: reused, composed again from its taps, or
    /// scanned.
    #[test]
    fn a_capture_has_the_dots_of_every_line_a_retained_row_finishes() {
        use crate::vdp2::capture::{ROW_INDEX_LIMIT, ROW_PIXELS};
        const LINES: usize = 3;
        let sprites = Vdp1::default();
        let [mut video, mut reference] = faded(0x007F, 0, false);
        video.enable_capture(Some(ROW_INDEX_LIMIT));
        let mut rows = RetainedRows::default();
        rows.warm();
        // Still fields, a fade, still fields.
        let mut offset = 0;
        for step in 0..14 {
            if (4..10).contains(&step) {
                offset += 0x10;
                for video in [&mut video, &mut reference] {
                    video.write16(VDP2 + 0x114, offset).unwrap();
                }
            }
            for line in 0..LINES {
                video.begin_scanline(line);
                video.scanline_retained(&sprites, line, &mut rows);
                reference.begin_scanline(line);
                reference.scanline(&sprites, line);
            }
            rows.finish_field();
            video.finish_field();
            let field = video.take_captured_field().unwrap();
            let stride = field.size.0 * 4;
            for (line, row) in field.rows[..LINES].iter().enumerate() {
                assert_eq!(row & 3, ROW_PIXELS, "step {step}, line {line}");
            }
            assert!(
                field.pixel_bytes[..LINES * stride] == reference.scanning[..LINES * stride],
                "step {step}"
            );
        }
        // Both ways of finishing a line without a scan were taken.
        assert!(rows.hits > 0 && rows.composed > 0);
    }
}
