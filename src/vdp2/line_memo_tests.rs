//! Relaxed line rendering resolves each normal screen's character once per
//! eight source dots. The image must equal per-dot resolution.
use super::*;
use crate::{devices::VDP2, vdp1::Vdp1};

struct Lcg(u32);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 >> 8
    }
}

fn scene(seed: u32) -> Vdp2 {
    let mut rng = Lcg(seed);
    let mut v = Vdp2::default();
    v.set_clocked(false);
    for byte in v.vram.iter_mut() {
        *byte = rng.next() as u8;
    }
    for byte in v.cram.iter_mut() {
        *byte = rng.next() as u8;
    }
    let mut write = |at: u32, value: u16| v.write16(VDP2 + at, value).unwrap();
    write(0, 0x8000);
    // All four normal screens, some transparent-dot display.
    write(0x20, 0x000F | (rng.next() as u16 & 0x0F00));
    // NBG0/1 16 to 32,768-color formats, either character size.
    write(0x28, rng.next() as u16 & 0x3131);
    write(0x2A, rng.next() as u16 & 0x33);
    for layer in 0..4u32 {
        // One- or two-word names, with or without the auxiliary mode.
        write(0x30 + layer * 2, rng.next() as u16 & 0xC0FF);
        write(0x40 + layer * 4, rng.next() as u16 & 0x3F3F);
        write(0x42 + layer * 4, rng.next() as u16 & 0x3F3F);
    }
    // Plane sizes 1x1, 2x1 or 2x2 (2 is reserved).
    let plane = (0..4).fold(0, |bits, layer| {
        bits | [0u16, 1, 3][rng.next() as usize % 3] << (layer * 2)
    });
    write(0x3A, plane);
    write(0x3C, rng.next() as u16 & 0x7777);
    // NBG0/1 fractional scroll and 1x increments, NBG2/3 integer scroll.
    for layer in 0..2u32 {
        let base = 0x70 + layer * 0x10;
        for at in [base, base + 2, base + 4, base + 6] {
            write(at, rng.next() as u16 & 0x07FF);
        }
        write(base + 8, 1);
        write(base + 12, 1);
    }
    for at in [0x90, 0x92, 0x94, 0x96] {
        write(at, rng.next() as u16 & 0x7FF);
    }
    for at in [0xF8, 0xFA] {
        write(at, 0x0707 & (rng.next() as u16 | 0x0101));
    }
    // Every bank lets each normal screen read names and characters, and
    // banks B0/B1 also give NBG0/1 vertical cell scroll reads (C/D).
    for bank in 0..4 {
        write(0x10 + bank * 4, if bank >= 2 { 0xCD23 } else { 0x0123 });
        write(0x12 + bank * 4, 0x4567);
    }
    // Vertical cell scroll on half of the scenes: sy then varies within a
    // source group that straddles two scroll columns.
    if rng.next() & 1 != 0 {
        write(0x9A, 0x0101);
        write(0x9C, 0x0002); // table at 0x40000 (bank B0)
        write(0x9E, 0);
    }
    v
}

#[test]
fn relaxed_line_rendering_resolves_characters_like_per_dot_lookup() {
    let sprites = Vdp1::default();
    for seed in 0..64 {
        let (mut memo, mut direct) = (scene(seed), scene(seed));
        direct.disable_cell_memo = true;
        for line in 0..16 {
            for v in [&mut memo, &mut direct] {
                v.scan_to(&sprites, line, 320);
                // Later lines must not reuse an earlier line's resolution.
                v.vram[line * 0x1000..line * 0x1000 + 0x400].fill(line as u8);
            }
        }
        assert_eq!(memo.scan_error, None, "seed {seed}");
        assert!(memo.scanning == direct.scanning, "seed {seed}");
        assert!(
            memo.scanning.chunks(4).any(|p| p[..3] != [0, 0, 0]),
            "seed {seed}"
        );
    }
}

#[test]
fn relaxed_line_rendering_clears_resolved_characters_between_render_calls() {
    // A bus write can split a line's rendering; a register change between
    // the parts must reach the rest of the line.
    let sprites = Vdp1::default();
    for seed in 0..64 {
        let (mut memo, mut direct) = (scene(seed), scene(seed));
        direct.disable_cell_memo = true;
        for v in [&mut memo, &mut direct] {
            v.scan_to(&sprites, 0, 157);
            for layer in 0..4u32 {
                let pnc = v.word(0x30 + layer as usize * 2) ^ 0x0007;
                v.write16(VDP2 + 0x30 + layer * 2, pnc).unwrap();
            }
            v.scan_to(&sprites, 0, 320);
        }
        assert!(memo.scanning == direct.scanning, "seed {seed}");
    }
}

#[test]
fn four_bit_mosaic_uses_the_current_scroll_and_absolute_dot_after_a_line_split() {
    let sprites = Vdp1::default();
    for layer in 0..4 {
        for display in [0x8000, 0x80C0] {
            let (mut prepared, mut direct) = (scene(9), scene(9));
            direct.disable_cell_memo = true;
            for v in [&mut prepared, &mut direct] {
                v.write16(VDP2, display).unwrap();
                v.write16(VDP2 + 0x20, 0x101 << layer).unwrap();
                v.write16(VDP2 + 0x28, 0).unwrap();
                v.write16(VDP2 + 0x2A, 0).unwrap();
                v.write16(VDP2 + 0x9A, 0).unwrap();
                v.write16(VDP2 + 0x22, 0x2400 | 1 << layer).unwrap();
                let scroll = [0x70, 0x80, 0x90, 0x94][layer];
                for line in 0..7 {
                    v.write16(VDP2 + scroll, 0x7fd).unwrap();
                    v.scan_to(&sprites, line, 157);
                    v.write16(VDP2 + scroll, 0x123).unwrap();
                    v.scan_to(&sprites, line, 320);
                }
                assert_eq!(v.scan_error, None);
                assert!(
                    v.scanning
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[..3] != [0; 3])
                );
            }
            assert!(
                prepared.scanning == direct.scanning,
                "layer {layer}, mode {display:x}"
            );
        }
    }
}

#[test]
fn retained_rows_restore_pixels_and_gradation_history_only_for_full_live_lines() {
    let sprites = Vdp1::default();
    let mut restored_color = false;
    for seed in 0..16 {
        let (mut video, mut direct) = (scene(seed), scene(seed));
        if seed % 2 == 0 {
            for v in [&mut video, &mut direct] {
                v.write16(VDP2 + 0xEC, 0xA000).unwrap(); // NBG0 gradation
            }
        }
        let mut memo = RetainedRows::default();
        memo.warm();
        for pass in 0..5 {
            for line in 0..8 {
                let before = memo.hits;
                for v in [&mut video, &mut direct] {
                    v.begin_scanline(line);
                    if pass == 3 {
                        v.scan_to(&sprites, line, 157);
                    }
                }
                if pass == 2 {
                    // Expose an accidental reliance on the scan buffer still
                    // containing last field's output.
                    video.scanning[line * 1280..(line + 1) * 1280].fill(0x55);
                }
                video.scanline_retained(&sprites, line, &mut memo);
                direct.scanline(&sprites, line);
                assert_eq!(video.scan_error, None);
                assert_eq!(video.scan_history, direct.scan_history);
                if memo.hits != before && video.scan_history != [[0; 3]; 2] {
                    restored_color = true;
                }
                assert_eq!(video.scan_x, direct.scan_x);
                assert!(video.scanning == direct.scanning);
                if pass == 3 {
                    assert_eq!(memo.hits, before);
                }
            }
        }
        assert!(memo.hits >= 8);
        video.set_clocked(true);
        video.begin_scanline(1);
        let before = memo.hits;
        video.scanline_retained(&sprites, 1, &mut memo);
        assert_eq!(before, memo.hits);
    }
    assert!(restored_color);
}
