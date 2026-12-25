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
    list_in(0, tables)
}
/// The same with the framebuffer format that `tvmr` selects.
fn list_in(tvmr: u16, tables: &[(usize, &[(usize, u16)])]) -> Run {
    let mut v = Vdp1::default();
    v.write16(REGISTERS, tvmr).unwrap();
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
/// A row of the 8-bit framebuffer, 1,024 dots wide.
fn byte_row(v: &Vdp1, y: usize) -> Vec<u8> {
    v.draw_buffer()[y * 1024..][..8].to_vec()
}

#[test]
fn codes_3_7_and_11_work_as_the_distorted_sprite_the_polyline_and_user_clipping() {
    let points = [(1, 1), (6, 2), (5, 7), (0, 5)];
    for (alias, defined) in [(3, 2), (7, 5)] {
        // Without and with high-speed shrink, which the distorted sprite
        // and so its alias use, and the polyline and its alias do not.
        let table = |kind, mode| {
            let texture = [(4, mode), (8, 0x200), (10, 0x0101)];
            [shape(kind, points), texture.to_vec()].concat()
        };
        let plain = one(&table(defined, 0xE8));
        for mode in [0xE8, 0x10E8] {
            let (a, b) = (one(&table(alias, mode)), one(&table(defined, mode)));
            assert!(drawn(&b.v).len() > 8, "code {defined}");
            assert_eq!(a.v.draw_buffer(), b.v.draw_buffer(), "code {alias}");
            assert_eq!(a.time, b.time, "code {alias}");
            assert!(a.ended && a.end_flag(), "code {alias}");
            if mode & 0x1000 != 0 {
                let differs = a.v.draw_buffer() != plain.v.draw_buffer();
                assert_eq!(differs, alias == 3, "code {alias}");
            }
        }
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

    // CMDLINK FFFFH is the last table of VRAM, 7FFE0H, and the table after
    // it is the first. That one is a system clip with a return: no call is
    // open on the first pass, and on the second it ends the subroutine.
    let wrapped = list(&[
        (0, &[(0, 0x3009), (20, 63), (22, 63)]),
        (32, &[(0, 0x6000), (2, 0xFFFF)]),
        (64, END),
        (0x7FFE0, &square(1, 1, 0x801F)),
    ]);
    assert_eq!(drawn(&wrapped.v), [(1, 1), (2, 1), (1, 2), (2, 2)]);
    assert!(wrapped.ended && wrapped.end_flag());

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
        // X at the centre.
        (2, (0, 2), (4, 5)),
        // Y at the bottom edge.
        (12, (2, -2i16 as u16 & 0x1FFF), (5, 2)),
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
    // A first word from 4000H to 7FFFH is an end code in every dot unless
    // ECD is set. As a control word it has the skip bit, so the system
    // clip follows it.
    let run = |tvmr, mode| {
        list_in(
            tvmr,
            &[
                (0, &[(0, 0x4123)]),
                (32, SYSTEM_CLIP),
                (64, &sprite(mode)),
                (96, END),
            ],
        )
    };
    for colour in [0x30, 0x38] {
        for end_codes in [colour, 0x40 | colour] {
            let ended = run(0, end_codes);
            assert!(drawn(&ended.v).is_empty(), "mode {colour:02X}");
            // Two end codes end the row after two of its eight dots.
            assert!(ended.time < run(0, 0x80 | colour).time);
        }
        assert_eq!(row(&run(0, 0x80 | colour).v, 0), [0x4123; 8]);
        // The 8-bit framebuffer takes the dot's low byte.
        assert_eq!(byte_row(&run(1, 0x80 | colour).v, 0), [0x23; 8]);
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
    let over_in = |tvmr, base_colour: u16, mode: u16| {
        let mut top = shape(4, [(2, 1), (5, 1), (5, 2), (2, 2)]);
        top[1] = (4, 0xC0 | mode);
        top[2] = (6, 0xFFFF);
        let mut base = shape(4, [(0, 0), (3, 0), (3, 3), (0, 3)]);
        base[2] = (6, base_colour);
        list_in(
            tvmr,
            &[(0, SYSTEM_CLIP), (32, &base), (64, &top), (96, END)],
        )
    };
    let over = |mode| over_in(0, 0x801F, mode);
    // A background without the MSB, which shadow leaves as it is, becomes
    // 0 as well.
    let plain = over_in(0, 0x0123, 5);
    assert_eq!(
        row(&plain.v, 0),
        [0x0123, 0x0123, 0x0123, 0x0123, 0, 0, 0, 0]
    );
    assert_eq!(row(&plain.v, 1), [0x0123, 0x0123, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        row(&over_in(0, 0x0123, 1).v, 1),
        [0x0123, 0x0123, 0x0123, 0x0123, 0, 0, 0, 0]
    );
    // The 8-bit framebuffer has no colour calculation: the dot is written.
    let bytes = over_in(1, 0x0123, 5);
    assert_eq!(
        byte_row(&bytes.v, 1),
        [0x23, 0x23, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0]
    );
    assert!(bytes.ended && bytes.end_flag());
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

#[test]
fn no_command_list_fails_the_machine() {
    // Lists of eight tables over random VRAM, their control words leaning
    // to the prohibited codes, links, zoom points and draw modes. Whatever
    // they hold, every event succeeds and leaves a state that a saved
    // state would accept.
    let mut seed = 0x51F1_5EEDu32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as u16
    };
    let (mut ended, mut stopped, mut running) = (0, 0, 0);
    for case in 0..300 {
        let mut v = Vdp1::default();
        for at in (0..0x2000).step_by(2) {
            command(&mut v, at, &[(0, next())]);
        }
        for table in 0..8 {
            let code =
                [0, 1, 1, 2, 3, 3, 4, 5, 6, 7, 7, 8, 9, 10, 11, 12][usize::from(next() & 15)];
            let end = if next() & 15 == 0 { 0x8000 } else { 0 };
            let control = end | next() & 0x7F30 | code;
            // Colour modes 5, 6, 7 and 1; the prohibited colour calculation
            // in half the tables; MSB-on, which precedes it, in a quarter.
            let mode = next() & 0x7FC0
                | [0x28, 0x30, 0x38, 0x08][usize::from(next() & 3)]
                | [5, 5, 5, 5, 1, 4, 7, 0][usize::from(next() & 7)]
                | if next() & 3 == 0 { 0x8000 } else { 0 };
            command(
                &mut v,
                table * 32,
                &[(0, control), (2, next() & 0x3F), (4, mode)],
            );
            if next() & 1 == 0 {
                // A small character and small coordinates, so that dots
                // are drawn.
                command(&mut v, table * 32 + 10, &[(0, next() & 0x0F1F)]);
                for offset in (12..28).step_by(2) {
                    command(&mut v, table * 32 + offset, &[(0, next() & 0x3F)]);
                }
            }
        }
        if case & 4 == 0 {
            // A system clip first, for the dots to fall inside.
            command(&mut v, 0, &[(0, 9), (20, 63), (22, 63)]);
        }
        v.write16(REGISTERS, [0, 1, 3, 4][case & 3]).unwrap();
        v.write16(REGISTERS + 2, 2).unwrap();
        v.write16(REGISTERS + 4, 1).unwrap();
        let mut end = false;
        for _ in 0..4096 {
            if !v.busy() {
                break;
            }
            end |= v.advance(v.clocks_to_event()).unwrap();
            assert!(v.state_valid(), "case {case}");
        }
        assert_eq!(end, v.read16(REGISTERS + 0x10).unwrap() & 2 != 0);
        match (end, v.busy()) {
            (true, _) => ended += 1,
            (false, false) => stopped += 1,
            (false, true) => running += 1,
        }
    }
    // The corpus reaches every way a list can go.
    assert!(
        ended > 20 && stopped > 20 && running > 20,
        "{ended} {stopped} {running}"
    );
}
