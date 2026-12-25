//! Sprite/polygon row anti-aliasing, RGB character dot decoding and draw
//! mode bits without a function, as calibrated against the reference VDP1
//! (Mednafen/Beetle Saturn).
use super::*;

pub(super) fn command(v: &mut Vdp1, at: usize, values: &[(usize, u16)]) {
    for &(offset, value) in values {
        v.vram[at + offset..at + offset + 2].copy_from_slice(&value.to_be_bytes());
    }
}
pub(super) fn pixel(v: &Vdp1, x: usize, y: usize) -> u16 {
    let at = (y * 512 + x) * 2;
    u16::from_be_bytes(v.draw_buffer()[at..at + 2].try_into().unwrap())
}
pub(super) fn drawn(v: &Vdp1) -> Vec<(usize, usize)> {
    let mut points = vec![];
    for y in 0..16 {
        for x in 0..16 {
            if pixel(v, x, y) != 0 {
                points.push((x, y));
            }
        }
    }
    points
}
fn finish(v: &mut Vdp1) -> u32 {
    let mut time = 0;
    while v.busy() {
        let n = v.clocks_to_event();
        v.advance(n).unwrap();
        time += n;
        assert!(time < 100_000);
    }
    time
}
fn run(draw: &[(usize, u16)], texture: &[u16]) -> (Vdp1, u32) {
    let mut v = Vdp1::default();
    command(&mut v, 0, &[(0, 9), (20, 63), (22, 63)]);
    command(&mut v, 32, draw);
    command(&mut v, 64, &[(0, 0x8000)]);
    for (i, &word) in texture.iter().enumerate() {
        command(&mut v, 0x1000 + i * 2, &[(0, word)]);
    }
    v.write16(REGISTERS + 2, 2).unwrap();
    v.write16(REGISTERS + 4, 1).unwrap();
    let time = finish(&mut v);
    (v, time)
}
pub(super) fn shape(kind: u16, points: [(u16, u16); 4]) -> Vec<(usize, u16)> {
    let mut words = vec![(0, kind), (4, 0xC0), (6, 0x801F)];
    for (i, (x, y)) in points.into_iter().enumerate() {
        words.push((12 + i * 4, x));
        words.push((14 + i * 4, y));
    }
    words
}

#[test]
fn polygon_rows_fill_diagonal_steps_but_lines_do_not() {
    let rising = [(0, 0), (4, 4), (4, 4), (0, 0)];
    let (line, line_time) = run(&shape(6, rising), &[]);
    let (polygon, polygon_time) = run(&shape(4, rising), &[]);
    assert_eq!(drawn(&line), [(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)]);
    // X and Y advance together: the extra dot takes the X step first.
    assert_eq!(
        drawn(&polygon),
        [
            (0, 0),
            (1, 0),
            (1, 1),
            (2, 1),
            (2, 2),
            (3, 2),
            (3, 3),
            (4, 3),
            (4, 4)
        ]
    );
    // Each extra dot costs one dot clock.
    assert_eq!(polygon_time, line_time + 4);
    // Opposite directions take the Y step first.
    let (falling, _) = run(&shape(4, [(0, 4), (4, 0), (4, 0), (0, 4)]), &[]);
    let mut expected = vec![
        (0, 4),
        (0, 3),
        (1, 3),
        (1, 2),
        (2, 2),
        (2, 1),
        (3, 1),
        (3, 0),
        (4, 0),
    ];
    expected.sort_by_key(|&(x, y)| (y, x));
    assert_eq!(drawn(&falling), expected);
    // Horizontal and vertical rows have no diagonal step to fill.
    let (flat, _) = run(&shape(4, [(0, 2), (5, 2), (5, 2), (0, 2)]), &[]);
    assert_eq!(drawn(&flat).len(), 6);
}

#[test]
fn rgb_character_dots_decode_end_codes_and_transparency_by_top_bits() {
    let texture = [
        0x801F, 0x4001, 0x3FFF, 0x83E0, 0x77BE, 0x7FFF, 0x0000, 0xFC00,
    ];
    // Distorted sprite, RGB (mode 5), one 8x1 row drawn dot for dot.
    let sprite = |mode: u16| {
        let mut words = vec![(0, 2), (4, mode | 0x28), (8, 0x200), (10, 0x0101)];
        for (i, (x, y)) in [(0u16, 0u16), (7, 0), (7, 0), (0, 0)]
            .into_iter()
            .enumerate()
        {
            words.push((12 + i * 4, x));
            words.push((14 + i * 4, y));
        }
        words
    };
    let row = |v: &Vdp1| (0..8).map(|x| pixel(v, x, 0)).collect::<Vec<_>>();
    // 01xx is an end code: 0x4001 counts first, 0x77BE ends the row.
    // 00xx is transparent without SPD.
    let (v, _) = run(&sprite(0), &texture);
    assert_eq!(row(&v), [0x801F, 0, 0, 0x83E0, 0, 0, 0, 0]);
    // HSS stops end codes from ending the row, but never draws them.
    let (v, _) = run(&sprite(0x1000), &texture);
    assert_eq!(row(&v), [0x801F, 0, 0, 0x83E0, 0, 0, 0, 0xFC00]);
    // SPD draws 00xx dots; end codes are still not drawn.
    let (v, _) = run(&sprite(0x1040), &texture);
    assert_eq!(row(&v), [0x801F, 0, 0x3FFF, 0x83E0, 0, 0, 0, 0xFC00]);
    // ECD disables end codes: 01xx dots are then ordinary colors.
    let (v, _) = run(&sprite(0x80), &texture);
    assert_eq!(
        row(&v),
        [0x801F, 0x4001, 0, 0x83E0, 0x77BE, 0x7FFF, 0, 0xFC00]
    );
}

#[test]
fn expanded_rows_count_each_end_code_dot_once() {
    // An 8x1 RGB row expanded to 16 dots repeats every character dot. The
    // repeated first end code is one read; the row ends at the second one.
    let texture = [
        0x801F, 0x7FFF, 0x83E0, 0x8400, 0xFC00, 0x7FFF, 0x8001, 0x8002,
    ];
    let mut words = vec![(0, 2), (4, 0x28), (8, 0x200), (10, 0x0101)];
    for (i, (x, y)) in [(0u16, 0u16), (15, 0), (15, 0), (0, 0)]
        .into_iter()
        .enumerate()
    {
        words.push((12 + i * 4, x));
        words.push((14 + i * 4, y));
    }
    let (v, _) = run(&words, &texture);
    let row = (0..16).map(|x| pixel(&v, x, 0)).collect::<Vec<_>>();
    assert_eq!(
        row,
        [
            0x801F, 0x801F, 0, 0, 0x83E0, 0x83E0, 0x8400, 0x8400, 0xFC00, 0xFC00, 0, 0, 0, 0, 0, 0
        ]
    );
    // Horizontal flip reads the row from its last dot.
    words[0] = (0, 0x12);
    let (v, _) = run(&words, &texture);
    let row = (0..16).map(|x| pixel(&v, x, 0)).collect::<Vec<_>>();
    assert_eq!(
        row,
        [
            0x8002, 0x8002, 0x8001, 0x8001, 0, 0, 0xFC00, 0xFC00, 0x8400, 0x8400, 0x83E0, 0x83E0,
            0, 0, 0, 0
        ]
    );
}

#[test]
fn high_speed_shrink_has_no_function_on_polygons_lines_and_normal_sprites() {
    // Retail titles set HSS on polygons, where §6.3.1 fixes it to 0. The
    // references use the bit for a textured row that shrinks alone
    // (Mednafen/Beetle Saturn `VDP1_SetupDrawLine`, Ymir), which a polygon,
    // a line or a normal sprite never draws.
    let points = [(1, 1), (6, 2), (5, 7), (0, 5)];
    for kind in [4, 5, 6] {
        let (plain, plain_time) = run(&shape(kind, points), &[]);
        let mut words = shape(kind, points);
        words[1] = (4, 0x10C0);
        let (shrink, shrink_time) = run(&words, &[]);
        assert!(!drawn(&plain).is_empty(), "kind {kind}");
        assert_eq!(shrink.draw_buffer(), plain.draw_buffer(), "kind {kind}");
        assert_eq!(shrink_time, plain_time, "kind {kind}");
        // The command finished and the list ran to its end.
        assert_eq!(shrink.read16(REGISTERS + 0x10).unwrap() & 2, 2);
    }
    // A normal sprite draws dot for dot: its end codes still end the row.
    let texture = [
        0x801F, 0x4001, 0x3FFF, 0x83E0, 0x77BE, 0x7FFF, 0x0000, 0xFC00,
    ];
    let sprite = |mode: u16| {
        vec![
            (0, 0),
            (4, mode | 0x28),
            (8, 0x200),
            (10, 0x0101),
            (12, 0),
            (14, 0),
        ]
    };
    let row = |v: &Vdp1| (0..8).map(|x| pixel(v, x, 0)).collect::<Vec<_>>();
    let (plain, plain_time) = run(&sprite(0), &texture);
    let (shrink, shrink_time) = run(&sprite(0x1000), &texture);
    assert_eq!(row(&plain), [0x801F, 0, 0, 0x83E0, 0, 0, 0, 0]);
    assert_eq!(row(&shrink), row(&plain));
    assert_eq!(shrink_time, plain_time);
}
