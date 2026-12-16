//! Full scanlines in the replay renderer. VRAM and CRAM changes invalidate
//! every row. Compare all other inputs at HBlank, after line-start latches
//! and the VDP1 front changes preceding that edge have taken effect.
use super::{Vdp2, fetch::HeldWords, tables::LineTables};
use crate::vdp1::Vdp1;

#[derive(Default)]
pub(crate) struct RetainedRows {
    run: u16,
    enabled: bool,
    split: bool,
    valid: [u64; 4],
    repeated: [u64; 4],
    rows: Vec<Row>,
    #[cfg(test)]
    pub(crate) hits: usize,
}

impl RetainedRows {
    // On displays with frequent mid-line writes, a cheap copy between
    // full redraws can increase the gap to the next image. Require a
    // sustained change in workload before switching either way.
    // Short stable intervals can still be followed by bursts of
    // back-to-back presentations. Sample several seconds of scanout.
    const WINDOW: u16 = 256;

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
}

impl Vdp2 {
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
        let same = if *valid & bit != 0 {
            let row = &memo.rows[line];
            row.pal == self.pal
                && row.registers == self.registers
                && row.tables == self.line_tables
                && row.front == front
        } else {
            false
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
            return;
        }
        self.scanline(sprites, line);
        if self.scan_error.is_some() {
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
            });
        let row = &mut memo.rows[line];
        if same {
            row.pixels.clear();
            row.pixels.extend_from_slice(&self.scanning[start..end]);
            row.history = self.scan_history;
            row.words.clone_from(&self.display_fetch.words);
            *repeated |= bit;
        } else {
            row.registers = self.registers;
            row.pal = self.pal;
            row.tables.clone_from(&self.line_tables);
            row.front.clear();
            row.front.extend_from_slice(front);
            *valid |= bit;
            *repeated &= !bit;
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
}
