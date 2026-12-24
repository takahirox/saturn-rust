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
//! a still picture keeps every line. Where the fresh rows changed since the
//! field before last, an older dot is brought into the range of the fresh
//! dots above and below it: a dot of the earlier position between two rows
//! of the new one takes their value, and a dot that already agrees with
//! either row stays. It changes only the presented copy, never the renderer.

/// Largest channel change of the fresh rows that is still taken as a still
/// picture, and the further change over which the older row gives way.
const STILL: u16 = 4;
const FADE: u16 = 20;

#[derive(Default)]
pub struct Deinterlacer {
    previous: Vec<u8>,
    spare: Vec<u8>,
    size: (usize, usize),
    field: u64,
}

impl Deinterlacer {
    /// `frame` is the renderer's RGBA frame of `size` dots and lines after
    /// `field` fields, and `fresh` the parity of the rows its last field
    /// wrote, if the picture is double-density interlace. The frame of the
    /// field before is the reference for what moved; without one of the
    /// same size the frame is left as it is.
    pub fn present(
        &mut self,
        frame: &mut [u8],
        size: (usize, usize),
        fresh: Option<usize>,
        field: u64,
    ) {
        let (width, height) = size;
        let stride = width * 4;
        let Some(fresh) = fresh.filter(|_| height >= 2 && frame.len() == stride * height) else {
            self.previous.clear();
            self.size = (0, 0);
            return;
        };
        let reference = self.size == size
            && self.previous.len() == frame.len()
            && self.field.checked_add(1) == Some(field);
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
                    // A weight of 0 leaves the dot as it is.
                    let weight = u16::from(moved).saturating_sub(STILL).min(FADE);
                    for c in 0..3 {
                        let within = old[c].max(a[c].min(b[c])).min(a[c].max(b[c]));
                        old[c] = ((u16::from(old[c]) * (FADE - weight)
                            + u16::from(within) * weight
                            + FADE / 2)
                            / FADE) as u8;
                    }
                }
            }
        }
        std::mem::swap(&mut self.previous, &mut self.spare);
        self.size = size;
        self.field = field;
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
    /// Presents `rows` as the frame after `field` fields.
    fn show(
        deinterlacer: &mut Deinterlacer,
        rows: [[u8; 8]; 6],
        fresh: usize,
        field: u64,
    ) -> Vec<u8> {
        let mut shown = frame(rows);
        deinterlacer.present(&mut shown, SIZE, Some(fresh), field);
        shown
    }

    #[test]
    fn a_still_picture_keeps_both_fields_and_the_first_frame_is_untouched() {
        // Alternate rows differ, as fine detail or a 448-line picture does.
        let still = [[10; 8], [200; 8], [30; 8], [180; 8], [50; 8], [160; 8]];
        let mut deinterlacer = Deinterlacer::default();
        for (field, fresh) in [0, 1, 0, 1].into_iter().enumerate() {
            let shown = show(&mut deinterlacer, still, fresh, field as u64);
            assert_eq!(shown, frame(still));
        }
    }

    #[test]
    fn an_older_dot_between_two_moved_rows_takes_their_range_in_every_channel() {
        let mut deinterlacer = Deinterlacer::default();
        show(&mut deinterlacer, [[0; 8]; 6], 1, 7);
        // The even field then draws a bright block in columns 2..5; the odd
        // rows still hold the dark field before it.
        let block = [0, 0, 200, 200, 200, 0, 0, 0];
        let woven = [block, [0; 8], block, [0; 8], block, [0; 8]];
        let shown = show(&mut deinterlacer, woven, 0, 8);
        let rows = levels(&shown);
        for y in [0, 2, 4] {
            assert_eq!(rows[y], block, "fresh row {y} is never changed");
        }
        for y in [1, 3] {
            assert_eq!(rows[y], block, "row {y} follows the rows around it");
        }
        // The last line has one fresh neighbour.
        assert_eq!(rows[5], block);
        // Every channel is brought into range and alpha is kept.
        assert_eq!(&shown[(8 + 2) * 4..(8 + 3) * 4], &[200, 100, 55, 255]);
        assert_eq!(
            &shown[8 * 4..(8 + 1) * 4],
            &frame(woven)[8 * 4..(8 + 1) * 4]
        );
    }

    #[test]
    fn the_rows_of_the_other_parity_are_the_older_ones_and_the_reference_is_the_raw_frame() {
        let mut deinterlacer = Deinterlacer::default();
        show(&mut deinterlacer, [[0; 8]; 6], 1, 0);
        let block = [0, 0, 200, 200, 200, 0, 0, 0];
        let woven = [block, [0; 8], block, [0; 8], block, [0; 8]];
        assert_eq!(levels(&show(&mut deinterlacer, woven, 0, 1))[1], block);
        // The odd field now draws a dimmer block one column on. The odd rows
        // were dark in the frame before, whatever was shown in their place,
        // so they moved in columns 3..6 alone.
        let next = [0, 0, 0, 90, 90, 90, 0, 0];
        let woven = [block, next, block, next, block, next];
        let rows = levels(&show(&mut deinterlacer, woven, 1, 2));
        for y in [1, 3, 5] {
            assert_eq!(rows[y], next, "fresh row {y} is never changed");
        }
        // Even rows are the older ones now, the first line with one fresh
        // neighbour. Column 2 keeps the earlier block: a reference of
        // presented rows would have called it moved.
        for y in [0, 2, 4] {
            assert_eq!(rows[y], [0, 0, 200, 90, 90, 90, 0, 0], "row {y}");
        }
    }

    #[test]
    fn an_older_dot_that_agrees_with_a_row_beside_it_stays() {
        // The last row of a picture whose other field changes colour, over a
        // border that does not: it already fits the new picture, and the
        // mean of the rows beside it would dim it.
        let mut deinterlacer = Deinterlacer::default();
        let before = [[90; 8], [200; 8], [90; 8], [0; 8], [0; 8], [0; 8]];
        show(&mut deinterlacer, before, 0, 3);
        let mut woven = before;
        woven[1] = [90; 8];
        let shown = show(&mut deinterlacer, woven, 1, 4);
        assert_eq!(shown, frame(woven));
    }

    #[test]
    fn one_moved_row_or_channel_moves_a_dot_to_the_nearer_row_and_alpha_stays() {
        // Three rows of four dots; the middle row is the older one.
        const GREY: [u8; 4] = [10, 10, 10, 200];
        let rgba = |rows: [[[u8; 4]; 4]; 3]| rows.as_flattened().as_flattened().to_vec();
        let mut deinterlacer = Deinterlacer::default();
        let mut before = rgba([[GREY; 4]; 3]);
        deinterlacer.present(&mut before, (4, 3), Some(0), 0);
        let woven = [
            // Red alone moves above the first dot; the others are as before
            // except the third, where both rows move apart.
            [[110, 10, 10, 200], GREY, [40, 40, 40, 200], GREY],
            // Beyond the row above; beyond the row below; between the two
            // rows; beside rows that did not move.
            [
                [200, 5, 10, 7],
                [10, 200, 10, 8],
                [80, 20, 100, 9],
                [250, 250, 250, 6],
            ],
            // Green alone moves below the second dot.
            [GREY, [10, 90, 10, 200], [100, 100, 100, 200], GREY],
        ];
        let mut shown = rgba(woven);
        deinterlacer.present(&mut shown, (4, 3), Some(0), 1);
        let mut expected = woven;
        expected[1] = [
            [110, 10, 10, 7],
            [10, 90, 10, 8],
            [80, 40, 100, 9],
            [250, 250, 250, 6],
        ];
        assert_eq!(shown, rgba(expected));
    }

    #[test]
    fn a_small_change_fades_between_the_older_dot_and_the_range() {
        let mut deinterlacer = Deinterlacer::default();
        let before = [[100; 8], [40; 8], [100; 8], [40; 8], [100; 8], [40; 8]];
        show(&mut deinterlacer, before, 1, 0);
        // Fresh rows change by 4 (still), 14 (half way), 24 (moved) and 11,
        // where 64.85 rounds to 65.
        let fresh = [104, 104, 114, 114, 124, 124, 111, 100];
        let woven = [fresh, [40; 8], fresh, [40; 8], fresh, [40; 8]];
        let shown = show(&mut deinterlacer, woven, 0, 1);
        assert_eq!(levels(&shown)[1], [40, 40, 77, 77, 124, 124, 65, 40]);
    }

    #[test]
    fn a_frame_without_the_field_before_starts_again_without_a_reference() {
        let dark = [[0; 8]; 6];
        let bright = [[250; 8], [0; 8], [250; 8], [0; 8], [250; 8], [0; 8]];
        // A field was not presented: a paused machine stepped on, or reset.
        for field in [0, 1, 3, 9] {
            let mut deinterlacer = Deinterlacer::default();
            show(&mut deinterlacer, dark, 1, 1);
            assert_eq!(show(&mut deinterlacer, bright, 0, field), frame(bright));
            // That frame is the reference for the next field.
            let moved = [[250; 8], [90; 8], [250; 8], [90; 8], [250; 8], [90; 8]];
            let rows = levels(&show(&mut deinterlacer, moved, 1, field + 1));
            assert!(rows.iter().all(|row| row == &[90; 8]));
        }
        let mut deinterlacer = Deinterlacer::default();
        show(&mut deinterlacer, dark, 1, 1);
        // A progressive frame is left alone and drops the reference, also
        // for a field whose count follows the last double-density one.
        let mut shown = frame(bright);
        deinterlacer.present(&mut shown, SIZE, None, 7);
        assert_eq!(shown, frame(bright));
        assert_eq!(show(&mut deinterlacer, bright, 0, 2), frame(bright));
        assert_eq!(show(&mut deinterlacer, bright, 1, 3), frame(bright));
        // So does a frame of another size.
        let mut small = frame(bright)[..8 * 4 * 4].to_vec();
        deinterlacer.present(&mut small, (8, 4), Some(0), 4);
        assert_eq!(small, &frame(bright)[..8 * 4 * 4]);
        // A frame whose length does not match its size is left alone.
        let mut short = frame(bright)[..40].to_vec();
        deinterlacer.present(&mut short, SIZE, Some(0), 5);
        assert_eq!(short, &frame(bright)[..40]);
    }
}
