//! Presentation of a double-density interlaced picture on a progressive
//! display.
//!
//! A television shows each field alone, half a frame apart in time. The
//! renderer's frame holds both fields at once: the rows the last field wrote
//! and, between them, the rows of the field before. Where the picture moved
//! between the two, the older rows show the earlier position and the frame
//! has a comb of horizontal lines that no television shows.
//!
//! [`Deinterlacer::present`] keeps both fields where the picture is still, so
//! a still picture keeps every line, and where the fresh rows changed since
//! the frame before it replaces the older rows by the mean of the fresh rows
//! above and below. It changes only the presented copy, never the renderer.

/// Largest channel change of the fresh rows that is still taken as a still
/// picture, and the further change over which the older row fades out.
const STILL: u32 = 4;
const FADE: u32 = 20;

#[derive(Default)]
pub struct Deinterlacer {
    previous: Vec<u8>,
    spare: Vec<u8>,
    size: (usize, usize),
}

impl Deinterlacer {
    /// `frame` is the renderer's RGBA frame of `size` dots and lines, and
    /// `fresh` the parity of the rows its last field wrote, if the picture is
    /// double-density interlace. The frame before it is the reference for
    /// what moved; without one of the same size the frame is left as it is.
    pub fn present(&mut self, frame: &mut [u8], size: (usize, usize), fresh: Option<usize>) {
        let (width, height) = size;
        let stride = width * 4;
        let Some(fresh) = fresh.filter(|_| height >= 2 && frame.len() == stride * height) else {
            self.previous.clear();
            self.size = (0, 0);
            return;
        };
        let reference = self.size == size && self.previous.len() == frame.len();
        self.spare.clear();
        self.spare.extend_from_slice(frame);
        if reference {
            let (current, previous) = (&self.spare, &self.previous);
            for y in (1 - (fresh & 1)..height).step_by(2) {
                let above = if y == 0 { 1 } else { y - 1 } * stride;
                let below = if y + 1 == height { y - 1 } else { y + 1 } * stride;
                let (above, below) = (above..above + stride, below..below + stride);
                // Most rows of most pictures are still.
                if current[above.clone()] == previous[above.clone()]
                    && current[below.clone()] == previous[below.clone()]
                {
                    continue;
                }
                let rows = current[above.clone()]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(current[below.clone()].as_chunks::<4>().0)
                    .zip(previous[above].as_chunks::<4>().0)
                    .zip(previous[below].as_chunks::<4>().0)
                    .zip(frame[y * stride..(y + 1) * stride].as_chunks_mut::<4>().0);
                for ((((a, b), a_before), b_before), old) in rows {
                    let mut moved = 0;
                    for c in 0..3 {
                        moved = moved
                            .max(a[c].abs_diff(a_before[c]))
                            .max(b[c].abs_diff(b_before[c]));
                    }
                    let weight = u32::from(moved).saturating_sub(STILL).min(FADE);
                    if weight == 0 {
                        continue;
                    }
                    for c in 0..3 {
                        let mean = (u32::from(a[c]) + u32::from(b[c])).div_ceil(2);
                        old[c] = ((u32::from(old[c]) * (FADE - weight) + mean * weight + FADE / 2)
                            / FADE) as u8;
                    }
                }
            }
        }
        std::mem::swap(&mut self.previous, &mut self.spare);
        self.size = size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (usize, usize) = (8, 6);
    fn frame(rows: [[u8; 8]; 6]) -> Vec<u8> {
        rows.iter()
            .flatten()
            .flat_map(|&v| [v, v / 2, 255 - v, 255])
            .collect()
    }
    fn levels(frame: &[u8]) -> Vec<Vec<u8>> {
        frame
            .chunks(SIZE.0 * 4)
            .map(|row| row.chunks(4).map(|p| p[0]).collect())
            .collect()
    }

    #[test]
    fn a_still_picture_keeps_both_fields_and_the_first_frame_is_untouched() {
        // Alternate rows differ, as fine detail or a 448-line picture does.
        let still = frame([[10; 8], [200; 8], [30; 8], [180; 8], [50; 8], [160; 8]]);
        let mut deinterlacer = Deinterlacer::default();
        for fresh in [0, 1, 0, 1] {
            let mut shown = still.clone();
            deinterlacer.present(&mut shown, SIZE, Some(fresh));
            assert_eq!(shown, still);
        }
    }

    #[test]
    fn older_rows_take_the_mean_of_the_fresh_rows_only_where_those_moved() {
        let mut deinterlacer = Deinterlacer::default();
        let mut first = frame([[0; 8]; 6]);
        deinterlacer.present(&mut first, SIZE, Some(1));
        // The even field then draws a bright block in columns 2..5; the odd
        // rows still hold the dark field before it.
        let block = [0, 0, 200, 200, 200, 0, 0, 0];
        let woven = frame([block, [0; 8], block, [0; 8], block, [0; 8]]);
        let mut shown = woven.clone();
        deinterlacer.present(&mut shown, SIZE, Some(0));
        let rows = levels(&shown);
        for y in [0, 2, 4] {
            assert_eq!(rows[y], block, "fresh row {y} is never changed");
        }
        for y in [1, 3] {
            assert_eq!(rows[y], block, "row {y} follows the rows around it");
        }
        // The last line has one fresh neighbour.
        assert_eq!(rows[5], block);
        // Every channel is interpolated and alpha is kept.
        assert_eq!(&shown[(8 + 2) * 4..(8 + 3) * 4], &[200, 100, 55, 255]);
        assert_eq!(&shown[8 * 4..(8 + 1) * 4], &woven[8 * 4..(8 + 1) * 4]);

        // The odd field draws the block too. The even rows moved a field ago
        // and are still now, so nothing is interpolated: the frame is whole.
        let whole = frame([block; 6]);
        let mut shown = whole.clone();
        deinterlacer.present(&mut shown, SIZE, Some(1));
        assert_eq!(shown, whole);
    }

    #[test]
    fn a_small_change_fades_between_the_older_row_and_the_mean() {
        let mut deinterlacer = Deinterlacer::default();
        let mut first = frame([[100; 8], [40; 8], [100; 8], [40; 8], [100; 8], [40; 8]]);
        deinterlacer.present(&mut first, SIZE, Some(1));
        // Fresh rows change by 4 (still), 14 (half way) and 24 (moved).
        let fresh = [104, 104, 114, 114, 124, 124, 100, 100];
        let mut shown = frame([fresh, [40; 8], fresh, [40; 8], fresh, [40; 8]]);
        deinterlacer.present(&mut shown, SIZE, Some(0));
        assert_eq!(levels(&shown)[1], [40, 40, 77, 77, 124, 124, 40, 40]);
    }

    #[test]
    fn another_size_or_a_progressive_picture_starts_again_without_a_reference() {
        let mut deinterlacer = Deinterlacer::default();
        let dark = frame([[0; 8]; 6]);
        let bright = frame([[250; 8], [0; 8], [250; 8], [0; 8], [250; 8], [0; 8]]);
        deinterlacer.present(&mut dark.clone(), SIZE, Some(1));
        // A progressive frame is left alone and drops the reference.
        let mut shown = bright.clone();
        deinterlacer.present(&mut shown, SIZE, None);
        assert_eq!(shown, bright);
        let mut shown = bright.clone();
        deinterlacer.present(&mut shown, SIZE, Some(0));
        assert_eq!(shown, bright);
        // So does a frame of another size.
        let mut small = bright[..8 * 4 * 4].to_vec();
        deinterlacer.present(&mut small, (8, 4), Some(0));
        assert_eq!(small, &bright[..8 * 4 * 4]);
        // A frame whose length does not match its size is left alone.
        let mut short = bright[..40].to_vec();
        deinterlacer.present(&mut short, SIZE, Some(0));
        assert_eq!(short, &bright[..40]);
    }
}
