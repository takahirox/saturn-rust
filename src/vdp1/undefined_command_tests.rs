//! Command tables outside the manual's definitions: undefined command
//! codes, links off a table boundary, nested calls, zoom points with one
//! zero field, and the undefined colour and colour-calculation modes. The
//! machine draws on; what it draws follows the reference emulators
//! (Mednafen/Beetle Saturn, Ymir). See docs/hardware-conformance.md.
use super::anti_alias_tests::{command, drawn, pixel, shape};
use super::*;

const SYSTEM_CLIP: &[(usize, u16)] = &[(0, 9), (20, 63), (22, 63)];
const END: &[(usize, u16)] = &[(0, 0x8000)];
const TEXTURE: [u16; 8] = [
    0x801F, 0x83E0, 0xFC00, 0x8421, 0xFFFF, 0x8001, 0x8020, 0x8400,
];

struct Run {
    v: Vdp1,
    time: u32,
    /// The draw-end interrupt was raised.
    ended: bool,
}
impl Run {
    fn end_flag(&self) -> bool {
        self.v.read16(REGISTERS + 0x10).unwrap() & 2 != 0
    }
}
/// Draws the tables at their VRAM addresses with `TEXTURE` at 1000H.
fn list(tables: &[(usize, &[(usize, u16)])]) -> Run {
    let mut v = Vdp1::default();
    for &(at, words) in tables {
        command(&mut v, at, words);
    }
    for (i, &word) in TEXTURE.iter().enumerate() {
        command(&mut v, 0x1000 + i * 2, &[(0, word)]);
    }
    v.write16(REGISTERS + 2, 2).unwrap();
    v.write16(REGISTERS + 4, 1).unwrap();
    let (mut time, mut ended) = (0, false);
    while v.busy() {
        let n = v.clocks_to_event();
        ended |= v.advance(n).unwrap();
        time += n;
        assert!(time < 100_000);
    }
    Run { v, time, ended }
}
/// One command between the system clip and END.
fn one(words: &[(usize, u16)]) -> Run {
    list(&[(0, SYSTEM_CLIP), (32, words), (64, END)])
}
fn square(x: u16, y: u16, color: u16) -> Vec<(usize, u16)> {
    let mut words = shape(4, [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)]);
    words[2] = (6, color);
    words
}
fn row(v: &Vdp1, y: usize) -> Vec<u16> {
    (0..8).map(|x| pixel(v, x, y)).collect()
}

#[test]
fn codes_3_7_and_11_work_as_the_distorted_sprite_the_polyline_and_user_clipping() {
    let points = [(1, 1), (6, 2), (5, 7), (0, 5)];
    for (alias, defined) in [(3, 2), (7, 5)] {
        let texture = [(4, 0xE8), (8, 0x200), (10, 0x0101)];
        let table = |kind| [shape(kind, points), texture.to_vec()].concat();
        let (a, b) = (one(&table(alias)), one(&table(defined)));
        assert!(drawn(&b.v).len() > 8, "code {defined}");
        assert_eq!(a.v.draw_buffer(), b.v.draw_buffer(), "code {alias}");
        assert_eq!(a.time, b.time, "code {alias}");
        assert!(a.ended && a.end_flag(), "code {alias}");
    }
    // A polygon drawn inside the user clipping area that the table before
    // it sets.
    let clip =
        |code: u16| -> Vec<(usize, u16)> { vec![(0, code), (12, 2), (14, 1), (20, 4), (22, 3)] };
    let mut polygon = shape(4, [(0, 0), (7, 0), (7, 7), (0, 7)]);
    polygon[1] = (4, 0x4C0);
    let run = |code| {
        list(&[
            (0, SYSTEM_CLIP),
            (32, &clip(code)),
            (64, &polygon),
            (96, END),
        ])
    };
    let (a, b) = (run(11), run(8));
    assert_eq!(drawn(&b.v).len(), 3 * 3);
    assert_eq!(a.v.draw_buffer(), b.v.draw_buffer());
    assert!(a.ended && a.end_flag());
}

#[test]
fn codes_12_to_15_stop_drawing_without_an_end() {
    for code in 12..16 {
        let run = |control: u16| {
            list(&[
                (0, SYSTEM_CLIP),
                (32, &square(1, 1, 0x801F)),
                (64, &[(0, control)]),
                (96, &square(5, 5, 0x83E0)),
                (128, END),
            ])
        };
        let stopped = run(code);
        assert_eq!(drawn(&stopped.v), [(1, 1), (2, 1), (1, 2), (2, 2)]);
        // No END was fetched: CEF stays clear and no interrupt is raised.
        assert!(!stopped.ended && !stopped.end_flag(), "code {code}");
        assert!(!stopped.v.busy());
        // COPR names the table that stopped the list.
        assert_eq!(stopped.v.read16(REGISTERS + 0x14).unwrap(), 64 / 8);
        // The skip bit passes over the same table.
        let skipped = run(0x4000 | code);
        assert_eq!(drawn(&skipped.v).len(), 8, "code {code}");
        assert!(skipped.ended && skipped.end_flag(), "code {code}");
    }
}

#[test]
fn a_link_reaches_a_table_boundary_and_a_nested_call_keeps_the_first_return() {
    // CMDLINK 23H is 118H, inside the table at 100H: its two low bits are
    // not used.
    let jumped = list(&[
        (0, SYSTEM_CLIP),
        (32, &[(0, 0x5000), (2, 0x23)]),
        (64, &square(5, 5, 0x83E0)),
        (0x100, &square(1, 1, 0x801F)),
        (0x120, END),
    ]);
    assert_eq!(drawn(&jumped.v), [(1, 1), (2, 1), (1, 2), (2, 2)]);
    assert!(jumped.ended && jumped.end_flag());

    let returning = |x, y, color| {
        let mut words = square(x, y, color);
        words[0] = (0, 0x3004);
        words
    };
    let nested = list(&[
        (0, SYSTEM_CLIP),
        // Call 100H, where a second call goes to 200H. The return there
        // comes back to 40H, after the first call, not to 120H.
        (32, &[(0, 0x6000), (2, 0x100 / 8)]),
        (0x100, &[(0, 0x6000), (2, 0x200 / 8 + 3)]),
        (0x120, &square(5, 5, 0x83E0)),
        (0x200, &returning(1, 1, 0x801F)),
        // A return with no call open goes on to the next table.
        (64, &returning(5, 1, 0xFC00)),
        (96, END),
    ]);
    assert_eq!(
        drawn(&nested.v),
        [
            (1, 1),
            (2, 1),
            (5, 1),
            (6, 1),
            (1, 2),
            (2, 2),
            (5, 2),
            (6, 2)
        ]
    );
    assert!(nested.ended && nested.end_flag());
}

#[test]
fn a_zero_zoom_point_field_takes_its_axis_from_vertices_a_and_c() {
    // Vertex A or the zoom point (2, 2), display size 4 by 4, vertex C.
    let scaled = |zoom: u16, a: (u16, u16), c: (u16, u16)| -> Vec<(usize, u16)> {
        vec![
            (0, zoom << 8 | 1),
            (4, 0xE8),
            (8, 0x200),
            (10, 0x0101),
            (12, a.0),
            (14, a.1),
            (16, 4),
            (18, 4),
            (20, c.0),
            (22, c.1),
        ]
    };
    // (zoom point, the two vertices that draw the same sprite)
    for (zoom, a, c) in [
        // X from the zoom point at the left edge, Y from A and C.
        (1, (2, 2), (6, 5)),
        // X at the right edge.
        (3, (-2i16 as u16 & 0x1FFF, 2), (2, 5)),
        // Y from the zoom point at the top edge, X from A and C.
        (4, (2, 2), (5, 6)),
        // Y at the centre.
        (8, (2, 0), (5, 4)),
    ] {
        let mixed = one(&scaled(zoom, (2, 2), (5, 5)));
        let vertices = one(&scaled(0, a, c));
        assert!(drawn(&vertices.v).len() >= 12, "zoom point {zoom}");
        assert_eq!(
            mixed.v.draw_buffer(),
            vertices.v.draw_buffer(),
            "zoom point {zoom}"
        );
        assert_eq!(mixed.time, vertices.time, "zoom point {zoom}");
        assert!(mixed.ended && mixed.end_flag());
    }
}

#[test]
fn colour_modes_6_and_7_decode_the_first_word_of_vram_for_every_dot() {
    // The first table's control word, 3009H, is the system clip with a
    // return that has no call open: read as an RGB dot it has no MSB.
    let first: &[(usize, u16)] = &[(0, 0x3009), (20, 63), (22, 63)];
    let sprite = |mode: u16| -> Vec<(usize, u16)> {
        vec![
            (0, 0),
            (4, mode),
            (8, 0x200),
            (10, 0x0101),
            (12, 0),
            (14, 0),
        ]
    };
    let run = |mode| list(&[(0, first), (32, &sprite(mode)), (64, END)]);
    assert_eq!(row(&run(0xE8).v, 0), TEXTURE);
    for colour in [0x30, 0x38] {
        // Without SPD a dot below 4000H is transparent.
        let transparent = run(0x80 | colour);
        assert!(drawn(&transparent.v).is_empty(), "mode {colour:02X}");
        assert!(transparent.ended && transparent.end_flag());
        let drawn = run(0xC0 | colour);
        assert_eq!(row(&drawn.v, 0), [0x3009; 8], "mode {colour:02X}");
        assert!(drawn.ended && drawn.end_flag());
    }
    // A polygon has no character and no use for the colour mode.
    for colour in [0x30, 0x38] {
        let mut polygon = square(1, 1, 0x801F);
        polygon[1] = (4, 0xC0 | colour);
        assert_eq!(
            one(&polygon).v.draw_buffer(),
            one(&square(1, 1, 0x801F)).v.draw_buffer()
        );
    }
}

#[test]
fn gouraud_shading_with_shadow_writes_zero() {
    let over = |mode: u16| {
        let mut top = shape(4, [(2, 1), (5, 1), (5, 2), (2, 2)]);
        top[1] = (4, 0xC0 | mode);
        top[2] = (6, 0xFFFF);
        let base = shape(4, [(0, 0), (3, 0), (3, 3), (0, 3)]);
        list(&[(0, SYSTEM_CLIP), (32, &base), (64, &top), (96, END)])
    };
    let prohibited = over(5);
    // Over the drawn base and over the empty buffer alike.
    assert_eq!(
        row(&prohibited.v, 0),
        [0x801F, 0x801F, 0x801F, 0x801F, 0, 0, 0, 0]
    );
    assert_eq!(row(&prohibited.v, 1), [0x801F, 0x801F, 0, 0, 0, 0, 0, 0]);
    assert_eq!(row(&prohibited.v, 2), [0x801F, 0x801F, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        row(&prohibited.v, 3),
        [0x801F, 0x801F, 0x801F, 0x801F, 0, 0, 0, 0]
    );
    assert!(prohibited.ended && prohibited.end_flag());
    // It reads the Gouraud table and the background as Gouraud shading
    // with half transparency does.
    assert_eq!(prohibited.time, over(7).time);
}
