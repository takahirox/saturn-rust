//! Scenes that compare a GPU's composition with the software renderer's.
//!
//! A device runs the same program differently only if its driver is
//! wrong, and then for every picture. [`verify`] composes scenes made from
//! a seed on both and compares every dot, so a player can refuse such a
//! device before it shows anything. The tests run many more seeds over
//! the same scenes.
use super::{Compositor, Screen};
use crate::bus::video_queue::{Command, Endpoint, Renderer};
use crate::devices::VDP2;
use crate::timing::CLOCKS_PER_FIELD;
use crate::vdp1::DisplaySurface;

struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn bits(&mut self, mask: u16) -> u16 {
        self.next() as u16 & mask
    }
    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
    fn pick(&mut self, values: &[u16]) -> u16 {
        values[self.below(values.len() as u64) as usize]
    }
    fn bytes(&mut self, length: usize, sparse: bool) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(length + 8);
        while bytes.len() < length {
            let value = self.next();
            // Runs of zero leave transparent dots and empty names.
            if sparse && value & 0x300 == 0 {
                bytes.extend_from_slice(&[0; 8]);
            } else {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.truncate(length);
        bytes
    }
}

struct Registers([u16; 0x90]);
impl Registers {
    fn set(&mut self, offset: usize, value: u16) {
        self.0[offset / 2] = value;
    }
    fn get(&self, offset: usize) -> u16 {
        self.0[offset / 2]
    }
}

/// The commands of scene `seed`: a display mode, every VDP2 register,
/// VRAM, color RAM and a VDP1 framebuffer, then `FIELDS` fields with
/// writes between and inside them.
pub fn scene(seed: u64) -> Vec<Command> {
    let mut random = Random(seed);
    let r = &mut random;
    let mut registers = Registers([0; 0x90]);
    // Display on; every width; 224 or 240 lines; an interlace mode in
    // some scenes and the exclusive monitor in a few.
    let exclusive = r.one_in(12);
    let width = r.bits(3);
    let mode = if exclusive {
        0x8004 | (width & 1) | r.pick(&[0, 2])
    } else {
        0x8000 | width | r.pick(&[0, 0x10]) | r.pick(&[0, 0, 0xC0, 0x80])
    };
    registers.set(0, mode);
    // Color RAM mode, coefficients in color RAM only in mode 1, VRAM
    // partitions and rotation data banks.
    let color_mode = r.pick(&[0, 1, 2]);
    let coefficient_cram = color_mode == 1 && r.one_in(4);
    registers.set(
        0xE,
        color_mode << 12 | u16::from(coefficient_cram) << 15 | r.bits(0x3FF),
    );
    // Access cycles. A screen shows only with enough reads of its names
    // and characters in the right banks, so most scenes give each bank
    // to one or two screens; the rest take any valid command.
    let plan = r.below(8);
    let focus = [r.below(4) as u16, r.below(4) as u16];
    for bank in 0..4 {
        let mut slots = [0u16; 8];
        match plan {
            0 | 1 => slots.fill_with(|| r.pick(&[0, 1, 2, 3, 4, 5, 6, 7, 12, 13, 14, 15])),
            2 => slots = [0, 1, 2, 3, 4, 5, 6, 7],
            _ => {
                let screen = focus[r.below(2) as usize];
                match r.below(5) {
                    0 => slots.fill(screen),
                    1 => slots.fill(4 + screen),
                    2 => {
                        slots.fill(4 + screen);
                        slots[0] = screen;
                    }
                    3 => {
                        for (slot, command) in slots.iter_mut().enumerate() {
                            *command = focus[slot & 1] + if slot < 2 { 0 } else { 4 };
                        }
                    }
                    _ => {
                        slots.fill(4 + screen);
                        slots[..3].copy_from_slice(&[12, 13, 12]);
                    }
                }
            }
        }
        for half in 0..2 {
            let value = slots[half * 4..][..4]
                .iter()
                .fold(0, |word, c| word << 4 | c);
            registers.set(0x10 + bank * 4 + half * 2, value);
        }
    }
    // Rotation data banks that leave RBG0 its names, characters and
    // coefficients in most scenes.
    if r.one_in(4) {
        let roles = r.pick(&[0xE4, 0xB4, 0x6C, 0x1B, 0x39, 0x0E, 0xF4, 0xD8]);
        registers.set(0xE, (registers.get(0xE) & !0xFF) | roles);
    } else if r.one_in(3) {
        registers.set(0xE, registers.get(0xE) & !0xFF);
    }
    // Screens: RBG1 needs RBG0, mode 0 and split B banks.
    let mut screens = r.bits(0x1F1F);
    let rbg1 = screens & 0x10 != 0 && r.one_in(6);
    if rbg1 {
        screens |= 0x20;
        registers.set(0xE, registers.get(0xE) | 0x200);
    }
    registers.set(0x20, screens);
    registers.set(0x22, if r.one_in(4) { r.bits(0xFF1F) } else { 0 });
    registers.set(0x24, r.bits(0x1F));
    registers.set(0x26, r.bits(0xFFFF));
    // Formats each screen allows in this mode.
    let high = mode & 6 != 0;
    let rgb = |r: &mut Random, limit: u16| {
        let format = r.below(u64::from(limit) + 1) as u16;
        if high && format == 4 { 3 } else { format }
    };
    let (n0, n1, r0) = (rgb(r, 4), rgb(r, 3), rgb(r, 4));
    registers.set(0x28, r.bits(0x0F0F) | n0 << 4 | n1 << 12);
    registers.set(0x2A, r.bits(0x0733) | r0 << 12);
    registers.set(0x2C, r.bits(0x3737));
    registers.set(0x2E, r.bits(0x0037));
    for layer in 0..5 {
        registers.set(0x30 + layer * 2, r.bits(0xC3FF));
    }
    // Plane sizes other than the reserved one; a bitmap has no screen-over
    // repeat of a fixed pattern.
    let mut planes = 0;
    for field in 0..6 {
        planes |= r.pick(&[0, 1, 3]) << (field * 2);
    }
    for parameter in 0..2 {
        let over = if registers.get(0x2A) & 0x200 != 0 {
            r.pick(&[0, 2, 3])
        } else {
            r.bits(3)
        };
        planes = (planes & !(3 << (10 + parameter * 4))) | over << (10 + parameter * 4);
    }
    registers.set(0x3A, planes);
    registers.set(0x3C, r.bits(0x7777));
    registers.set(0x3E, r.bits(0x0077));
    for offset in (0x40..0x70).step_by(2) {
        registers.set(offset, r.bits(0x3F3F));
    }
    // Scroll positions, and an enlargement or reduction in some scenes.
    for layer in 0..2 {
        let base = 0x70 + layer * 0x10;
        registers.set(base, r.bits(0x7FF));
        registers.set(base + 2, r.bits(0xFF00));
        registers.set(base + 4, r.bits(0x7FF));
        registers.set(base + 6, r.bits(0xFF00));
        let zoom = r.one_in(3);
        for axis in 0..2 {
            let (whole, fraction) = if zoom {
                (r.bits(3), r.bits(0xFF00))
            } else {
                (1, 0)
            };
            registers.set(base + 8 + axis * 4, whole);
            registers.set(base + 10 + axis * 4, fraction);
        }
    }
    for offset in (0x90..0x98).step_by(2) {
        registers.set(offset, r.bits(0x7FF));
    }
    registers.set(0x98, r.pick(&[0, 1, 3]) | r.pick(&[0, 1, 3]) << 8);
    registers.set(0x9A, if r.one_in(2) { r.bits(0x3F3F) } else { 0 });
    for offset in [0x9C, 0xA0, 0xA4, 0xA8, 0xAC, 0xBC, 0xD8, 0xDC] {
        registers.set(offset, r.bits(0x8007));
        registers.set(offset + 2, r.bits(0xFFFE));
    }
    // Rotation: mode 2 needs coefficient table A.
    let rotation_mode = if rbg1 { 0 } else { r.bits(3) };
    registers.set(0xB0, rotation_mode);
    registers.set(
        0xB4,
        r.bits(0x1F1F) | u16::from(rotation_mode == 2 || r.one_in(2)),
    );
    registers.set(0xB6, r.bits(0x0707));
    registers.set(0xB8, r.bits(0xFFFF));
    registers.set(0xBA, r.bits(0xFFFF));
    // Windows inside and around the picture.
    for window in 0..2 {
        let base = 0xC0 + window * 8;
        registers.set(base, r.bits(0x3FF));
        registers.set(base + 2, r.bits(0x1FF));
        registers.set(base + 4, r.bits(0x3FF));
        registers.set(base + 6, r.bits(0x1FF));
    }
    for offset in (0xD0..0xD8).step_by(2) {
        registers.set(offset, if r.one_in(2) { r.bits(0xBFBF) } else { 0 });
    }
    registers.set(0xE0, r.bits(0x373F));
    registers.set(0xE2, r.bits(0x013F));
    registers.set(0xE4, r.bits(0x7777));
    registers.set(0xE6, r.bits(0x0077));
    registers.set(0xE8, if r.one_in(2) { r.bits(0x3F) } else { 0 });
    // Special functions: the reserved priority mode never, and the dot
    // modes only for palette formats.
    let formats = [n0, n1, 0, 0, r0];
    let (mut priority, mut calculation) = (0, 0);
    for (id, &format) in formats.iter().enumerate() {
        let direct = format >= 3 || (id == 0 && rbg1 && n0 >= 3);
        priority |= if direct {
            r.pick(&[0, 1])
        } else {
            r.pick(&[0, 1, 2])
        } << (id * 2);
        calculation |= if direct {
            r.pick(&[0, 1, 3])
        } else {
            r.bits(3)
        } << (id * 2);
    }
    registers.set(0xEA, priority);
    registers.set(0xEE, calculation);
    registers.set(0xEC, if r.one_in(3) { 0 } else { r.bits(0x777F) });
    // Scenes with every screen in color calculation, extended in some,
    // and with line colors under every screen.
    if r.one_in(4) {
        registers.set(0xEC, r.bits(0x7700) | 0x7F);
        registers.set(0xE8, r.pick(&[0x3F, 0x3F, 0x10, 0]));
    }
    for offset in (0xF0..0xF8).step_by(2) {
        registers.set(offset, r.bits(0x0707));
    }
    registers.set(0xF8, r.bits(0x0707));
    registers.set(0xFA, r.bits(0x0707));
    registers.set(0xFC, r.bits(0x0007));
    for offset in (0x100..0x110).step_by(2) {
        registers.set(offset, r.bits(0x1F1F));
    }
    registers.set(0x110, if r.one_in(2) { r.bits(0x7F) } else { 0 });
    registers.set(0x112, r.bits(0x7F));
    for offset in (0x114..0x120).step_by(2) {
        registers.set(offset, r.bits(0x1FF));
    }

    // Every second eight of scenes widens the draw above with its own
    // numbers, so that the first eight, which a player composes at its
    // start, and the scenes between stay as they were: a dark display,
    // an exclusive framebuffer, the other line counts, larger zooms, a
    // rotation screen with tables that keep it in sight, crowded normal
    // screens, register writes during a field, and a screen that is off
    // with a reserved colour count.
    let mut extra = Random(seed ^ 0xDEAD_BEEF_1234_5678);
    let v = &mut extra;
    let variant = if seed / 8 % 2 == 1 { v.bits(0xFF) } else { 0 };
    let mut front_override = None;
    if variant & 2 != 0 {
        let f = v.pick(&[4, 4, 12, 8, 9, 0, 1]);
        front_override = Some(f);
        if f & 7 == 4 && v.one_in(2) {
            registers.set(0, 0x8004 | v.bits(3));
        }
    }
    if variant & 4 != 0 && registers.get(0) & 4 == 0 {
        registers.set(0, registers.get(0) & !0x30 | v.pick(&[0, 0x10, 0x20]));
    }
    if variant & 1 != 0 && v.one_in(3) {
        registers.set(0, registers.get(0) & !0x8000 | v.pick(&[0, 0x100]));
    }
    if variant & 8 != 0 {
        for layer in 0..2 {
            if v.one_in(2) {
                for axis in 0..2 {
                    registers.set(0x78 + layer * 0x10 + axis * 4, v.bits(7));
                    registers.set(0x7A + layer * 0x10 + axis * 4, v.bits(0xFF00));
                }
            }
        }
    }
    if variant & 0x20 != 0 && registers.get(0) & 4 == 0 && v.one_in(2) {
        // RBG0 on with usable banks and a priority.
        registers.set(0x20, registers.get(0x20) | 0x10);
        if registers.get(0x20) & 0x20 == 0 {
            let roles = v.pick(&[0xE4, 0xB4, 0x6C, 0x1B, 0x39, 0xF4, 0xD8]);
            registers.set(0xE, (registers.get(0xE) & !0xFF) | roles);
        }
        registers.set(0xFC, 1 + v.bits(7) % 7);
        if v.one_in(2) {
            registers.set(0xD4, registers.get(0xD4) & 0xFF00);
        }
    }
    if variant & 0x40 != 0 {
        // Dense: two normal screens with names and characters in every
        // bank, few windows, priorities everywhere.
        let (a, b) = (v.below(4) as u16, v.below(4) as u16);
        for bank in 0..4 {
            let slots: [u16; 8] = match v.below(3) {
                0 => [a, b, 4 + a, 4 + b, 4 + a, 4 + b, 4 + a, 4 + b],
                1 => [a, 4 + a, 4 + a, 4 + a, 4 + a, 12, 13, 4 + a],
                _ => [12, 13, a, b, 4 + a, 4 + b, 4 + a, 4 + b],
            };
            for half in 0..2 {
                let value = slots[half * 4..][..4]
                    .iter()
                    .fold(0, |word, c| word << 4 | c);
                registers.set(0x10 + bank * 4 + half * 2, value);
            }
        }
        if registers.get(0x20) & 0x20 == 0 {
            registers.set(0x20, registers.get(0x20) | 1 << a | 1 << b);
        }
        if v.one_in(2) {
            registers.set(0x20, registers.get(0x20) | 0x1F00);
        }
        for offset in (0xD0..0xD8).step_by(2) {
            if !v.one_in(4) {
                registers.set(offset, 0);
            }
        }
        for offset in [0xF0, 0xF2, 0xF4, 0xF6, 0xF8, 0xFA] {
            registers.set(offset, (1 + v.bits(7) % 7) | (1 + v.bits(7) % 7) << 8);
        }
        registers.set(0xFC, 1 + v.bits(7) % 7);
        if v.one_in(2) {
            registers.set(
                0xEC,
                registers.get(0xEC) & 0x7700 | 0x7F | v.pick(&[0, 0x400]),
            );
            registers.set(0xE8, v.pick(&[0x3F, 0x3F, 0x10, 0x2F, 0]));
        }
    }
    if variant & 0x80 != 0 && registers.get(0x20) & 0x21 == 0 {
        // NBG0 is off: its colour count means nothing, reserved or not.
        registers.set(
            0x28,
            registers.get(0x28) & !0x70 | v.pick(&[0x50, 0x60, 0x70]),
        );
    }
    if registers.get(0) & 6 != 0 {
        // Formats valid in this mode.
        if registers.get(0x28) >> 4 & 7 == 4 {
            registers.set(0x28, registers.get(0x28) & !0x70 | 0x30);
        }
        if registers.get(0x2A) >> 12 & 7 == 4 {
            registers.set(0x2A, registers.get(0x2A) & !0x7000 | 0x3000);
        }
    }

    let mut commands = vec![Command::LineRendering(true)];
    if variant & 4 != 0 {
        commands.push(Command::Pal(true));
    }
    commands.push(Command::Vram {
        offset: 0,
        bytes: r.bytes(0x80000, true),
    });
    commands.push(Command::Cram {
        offset: 0,
        bytes: r.bytes(0x1000, false),
    });
    if variant & 0x20 != 0 {
        let long = |v: i64| (v as u32).to_be_bytes();
        let pointer =
            (u32::from(registers.get(0xBC)) << 16 | u32::from(registers.get(0xBE))) & 0x7FFFE;
        let table = ((pointer << 1) & 0x7FFFF) as usize & !0x80;
        for parameter in 0..2usize {
            let at = table | (parameter * 0x80);
            if at + 0x60 > 0x80000 {
                continue;
            }
            let mut bytes = vec![0u8; 0x60];
            let small = |v: &mut Random, range: i64| v.below(range as u64 * 2) as i64 - range;
            let mut put = |offset: usize, value: i64, mask: u32| {
                bytes[offset..offset + 4].copy_from_slice(&long(i64::from(value as u32 & mask)));
            };
            put(
                0,
                (v.below(512) as i64) << 16 | v.below(0x10000) as i64,
                0x1FFFFFC0,
            );
            put(
                4,
                (v.below(512) as i64) << 16 | v.below(0x10000) as i64,
                0x1FFFFFC0,
            );
            put(8, small(v, 64) << 16, 0x1FFFFFC0);
            put(0xC, small(v, 0x4000), 0x7FFC0);
            put(0x10, 0x10000 + small(v, 0x4000), 0x7FFC0);
            put(0x14, 0x10000 + small(v, 0x4000), 0x7FFC0);
            put(0x18, small(v, 0x4000), 0x7FFC0);
            put(0x1C, 0x10000 + small(v, 0x4000), 0xFFFC0);
            put(0x20, small(v, 0x8000), 0xFFFC0);
            put(0x24, small(v, 0x2000), 0xFFFC0);
            put(0x28, small(v, 0x8000), 0xFFFC0);
            put(0x2C, 0x10000 + small(v, 0x4000), 0xFFFC0);
            put(0x30, small(v, 0x2000), 0xFFFC0);
            for offset in [0x34usize, 0x36, 0x38, 0x3C, 0x3E, 0x40] {
                let value = (small(v, 200) as u16) & 0x3FFF;
                bytes[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
            }
            let mut put = |offset: usize, value: i64, mask: u32| {
                bytes[offset..offset + 4].copy_from_slice(&long(i64::from(value as u32 & mask)));
            };
            put(0x44, small(v, 64) << 16, 0x3FFFFFC0);
            put(0x48, small(v, 64) << 16, 0x3FFFFFC0);
            let scale = |v: &mut Random| match v.below(4) {
                0 => 0x10000,
                1 => 0x8000,
                2 => 0x20000,
                _ => 0x4000 + v.below(0x2C000) as i64,
            };
            put(0x4C, scale(v), 0xFFFFFF);
            put(0x50, scale(v), 0xFFFFFF);
            put(0x54, 0x100 << 16, 0xFFFFFFC0);
            put(0x58, v.pick(&[0, 1]) as i64 * 0x10000, 0x03FFFFC0);
            put(
                0x5C,
                [0, 0, 0x10000, 0x8000][v.below(4) as usize],
                0x03FFFFC0,
            );
            commands.push(Command::Vram { offset: at, bytes });
            // Coefficients near one, or small translations.
            let control = registers.get(0xB4) >> (parameter * 8);
            let short = control & 2 != 0;
            let mode = control >> 2 & 3;
            let bank = usize::from(registers.get(0xB6) >> (parameter * 8) & 7);
            let size = if short { 2 } else { 4 };
            let mut coefficients = Vec::new();
            for _ in 0..0x600 {
                let transparent = v.one_in(8);
                if short {
                    let value = if mode == 3 {
                        v.bits(0x7FF)
                    } else {
                        0x200 + v.bits(0x3FF)
                    };
                    coefficients
                        .extend_from_slice(&(value | u16::from(transparent) << 15).to_be_bytes());
                } else {
                    let value = if mode == 3 {
                        u32::from(v.bits(0x1FF)) << 8
                    } else {
                        0x8000 + u32::from(v.bits(0xFFFF))
                    };
                    let word = value | u32::from(v.bits(0x7F)) << 24 | u32::from(transparent) << 31;
                    coefficients.extend_from_slice(&word.to_be_bytes());
                }
            }
            let start = ((bank * 0x10000 + 0x100) * size) & 0x7FFFF;
            if start + coefficients.len() <= 0x80000
                && (start + coefficients.len() <= table || start >= table + 0xE0)
            {
                commands.push(Command::Vram {
                    offset: start,
                    bytes: coefficients.clone(),
                });
            }
            if registers.get(0xE) & 0x8000 != 0 && parameter == 0 {
                let from = (0x100 * size) & 0x7FE;
                let mut cram = coefficients.clone();
                cram.truncate(0x800 - from);
                commands.push(Command::Cram {
                    offset: 0x800 + from,
                    bytes: cram,
                });
            }
        }
    }
    // A 16-bit or an 8-bit framebuffer; few scenes rotate it, which the
    // capture leaves to the software renderer.
    let front = if r.one_in(16) {
        r.pick(&[2, 3])
    } else {
        r.pick(&[0, 0, 0, 1])
    };
    let front = front_override.unwrap_or(front);
    commands.push(Command::FrontSurface(DisplaySurface {
        mode: front,
        bytes: r.bytes(crate::vdp1::BUFFER_SIZE, true),
    }));
    for (index, &value) in registers.0.iter().enumerate() {
        let offset = index * 2;
        if !matches!(offset, 4 | 6 | 8 | 0xA | 0xC | 0xFE) {
            commands.push(Command::Register {
                address: VDP2 + offset as u32,
                value,
            });
        }
    }
    // Reach the top of a field, then run the fields with a few writes at
    // any time: between lines they split the field into bands, inside a
    // line they leave it to the software renderer.
    advance(&mut commands, CLOCKS_PER_FIELD);
    for _ in 0..if variant & 0x10 != 0 { FIELDS } else { 0 } {
        // Memory writes as before, and register writes, some of them in
        // the first clocks of a line: after its tables were read.
        let mut events: Vec<(u64, Command)> = Vec::new();
        let mut left = CLOCKS_PER_FIELD;
        let mut now = 0;
        for _ in 0..r.below(4) {
            let step = 1 + r.below(left - 1);
            left -= step;
            now += step;
            let length = 2 << r.below(9);
            if r.one_in(3) {
                let offset = r.below(0x1000 - length) as usize & !1;
                events.push((
                    now,
                    Command::Cram {
                        offset,
                        bytes: r.bytes(length as usize, false),
                    },
                ));
            } else {
                let offset = r.below(0x80000 - length) as usize & !1;
                events.push((
                    now,
                    Command::Vram {
                        offset,
                        bytes: r.bytes(length as usize, true),
                    },
                ));
            }
        }
        for _ in 0..v.below(8) {
            let time = if v.one_in(3) {
                1 + v.below(CLOCKS_PER_FIELD - 2)
            } else {
                (1 + v.below(238)) * u64::from(crate::timing::CLOCKS_PER_LINE) + v.below(2)
            };
            let mode2 = registers.get(0xB0) & 3 == 2;
            let (offset, value) = match v.below(16) {
                0 | 1 => (0x9A, v.bits(0x3F3F)),
                2 => (0xD8, v.bits(0x8007)),
                3 => (0xDC, v.bits(0x8007)),
                4 => (0xA0 + 4 * v.below(2) as usize, v.bits(7)),
                5 => (0xA8 + 4 * v.below(2) as usize, v.bits(0x8007)),
                6 | 7 => (0xB4, v.bits(0x1F1F) | u16::from(mode2)),
                8 => (0xB2, v.bits(0x0707)),
                9 => (0x22, v.bits(0xFF1F)),
                10 => ([0x70, 0x74, 0x80, 0x84][v.below(4) as usize], v.bits(0x7FF)),
                11 => (0xD0 + 2 * v.below(4) as usize, v.bits(0xBFBF)),
                12 => (0xE8, v.bits(0x3F)),
                13 => (0xEC, v.bits(0x777F)),
                14 => (0xBC, v.bits(7)),
                _ => (0x20, registers.get(0x20) & 0x30 | v.bits(0x1F0F)),
            };
            events.push((
                time,
                Command::Register {
                    address: VDP2 + offset as u32,
                    value,
                },
            ));
        }
        events.sort_by_key(|e| e.0);
        let mut at = 0;
        for (time, command) in events {
            if time > at {
                advance(&mut commands, time - at);
                at = time;
            }
            commands.push(command);
        }
        advance(&mut commands, CLOCKS_PER_FIELD - at);
    }
    for _ in 0..if variant & 0x10 != 0 { 0 } else { FIELDS } {
        let mut left = CLOCKS_PER_FIELD;
        for _ in 0..r.below(4) {
            let step = 1 + r.below(left - 1);
            left -= step;
            advance(&mut commands, step);
            let length = 2 << r.below(9);
            if r.one_in(3) {
                let offset = r.below(0x1000 - length) as usize & !1;
                commands.push(Command::Cram {
                    offset,
                    bytes: r.bytes(length as usize, false),
                });
            } else {
                let offset = r.below(0x80000 - length) as usize & !1;
                commands.push(Command::Vram {
                    offset,
                    bytes: r.bytes(length as usize, true),
                });
            }
        }
        advance(&mut commands, left);
    }
    if variant & 4 != 0 {
        // Fields of 313 lines are longer: complete as many of them.
        advance(&mut commands, CLOCKS_PER_FIELD);
    }
    commands
}

/// Advance in steps shorter than the vertical blanking interval, so that
/// a command ends between each field's last line and the next one's first:
/// where a player's fields end and the two renderers hold the same state.
fn advance(commands: &mut Vec<Command>, mut clocks: u64) {
    const STEP: u64 = CLOCKS_PER_FIELD / 32;
    while clocks != 0 {
        let step = clocks.min(STEP);
        clocks -= step;
        commands.push(Command::Advance {
            clocks: step as u32,
            before: Vec::new(),
            endpoint: Endpoint::None,
        });
    }
}

/// Fields each scene runs after its first.
pub const FIELDS: usize = 3;

/// What `verify` composed.
#[derive(Default, Debug)]
pub struct Coverage {
    /// Lines the program composed and lines the software renderer kept.
    pub composed: usize,
    pub software: usize,
    /// Fields compared, and those with interlace presentation.
    pub fields: usize,
    pub woven: usize,
    /// Scenes whose lines went back to the software renderer, as after a
    /// lost device, and gave its frame two fields later.
    pub returned: usize,
    /// Fields left unpresented, with the ones after them compared.
    pub unpresented: usize,
    /// The most bands of one field.
    pub bands: usize,
}

/// Compose the scenes of `seeds` on `compositor` and in software and
/// compare every frame and its presentation dot for dot.
pub async fn verify(
    compositor: &mut Compositor,
    seeds: std::ops::Range<u64>,
) -> Result<Coverage, String> {
    let bands = crate::vdp2::capture::ROW_INDEX_LIMIT;
    verify_scenes(compositor, seeds, scene, bands).await
}

/// `verify` for the scenes `scene` gives, captured with at most `bands`
/// bands in a field.
async fn verify_scenes(
    compositor: &mut Compositor,
    seeds: std::ops::Range<u64>,
    scene: fn(u64) -> Vec<Command>,
    bands: u32,
) -> Result<Coverage, String> {
    let mut coverage = Coverage::default();
    let mut screen = Screen::new(compositor);
    for seed in seeds {
        let mut software = Renderer::default();
        let mut captured = Renderer::default();
        // One scene in four hands its lines over at its first field
        // boundary, as a player whose adapter was verified meanwhile.
        let late = seed % 4 == 1;
        // Another gives its lines back after its first field, as a player
        // whose device was lost.
        let mut lost = false;
        if !late {
            captured.capture_fields_in_bands(bands);
        }
        let commands = scene(seed).into_iter().zip(scene(seed));
        let (mut presented, mut pending) = (0, None);
        // One scene in eight leaves its second field unpresented, as a
        // debugger that runs past a field does.
        let mut shown = 0;
        for (index, (first, second)) in commands.enumerate() {
            software
                .apply(first)
                .map_err(|error| format!("{error:?}"))?;
            captured
                .apply(second)
                .map_err(|error| format!("{error:?}"))?;
            while let Some(field) = captured.take_captured_field() {
                compositor.compose(&field);
                let Ok(expected) = software.framebuffer() else {
                    continue;
                };
                for row in &field.rows {
                    match row & 3 {
                        crate::vdp2::capture::ROW_COMPOSED => coverage.composed += 1,
                        crate::vdp2::capture::ROW_PIXELS => coverage.software += 1,
                        _ => (),
                    }
                }
                coverage.fields += 1;
                coverage.bands = coverage.bands.max(field.bands.len());
                let frame = compositor.read().await?;
                // A device that rejected the program composes nothing.
                if let Some(error) = compositor.error() {
                    return Err(error);
                }
                compare(&frame, &expected, field.size, seed, index, "frame")?;
                pending = Some((field.size, field.fresh));
            }
            // A player presents once a field, where its number changes.
            if software.frames() == presented {
                continue;
            }
            presented = software.frames();
            if lost {
                continue;
            }
            if seed % 4 == 3 && captured.capturing_fields() && pending.is_some() {
                // Present this field, then lose the device.
                lost = true;
            }
            if !captured.capturing_fields() {
                captured.capture_fields_in_bands(bands);
                screen.forget();
                continue;
            }
            let Some((size, fresh)) = pending.take() else {
                continue;
            };
            shown += 1;
            if seed % 8 == 6 && shown == 2 {
                coverage.unpresented += 1;
                continue;
            }
            let expected = software.presentation()?;
            let before = screen.size();
            let slot = screen
                .develop(compositor, fresh, presented)
                .ok_or("No frame to present")?;
            // A slot developed at another size holds nothing to show.
            if before.is_some_and(|before| before != size) {
                let stale = (0..3).filter(|&other| screen.holds(other)).count();
                if stale != 1 {
                    return Err(format!(
                        "Scene {seed}: {stale} slots hold a frame after a change of size"
                    ));
                }
            }
            let texture = screen.developed(slot).ok_or("No developed frame")?.clone();
            let shown = compositor.read_texture(&texture, size).await?;
            compare(&shown, &expected, size, seed, index, "presentation")?;
            coverage.woven += usize::from(fresh.is_some());
            if lost {
                captured.capture_fields(false);
            }
        }
        if let Some(error) = compositor.error() {
            return Err(error);
        }
        if lost {
            if captured.framebuffer() != software.framebuffer() {
                return Err(format!(
                    "Scene {seed}: the software renderer's frame differs after it took its lines back"
                ));
            }
            coverage.returned += 1;
        }
    }
    Ok(coverage)
}

/// Dots of the largest picture: 704 by 480.
const FULL_FIELD: f64 = 704.0 * 480.0;

/// Milliseconds the device takes to compose a picture of the largest size
/// at the rate it composes the fields of the scenes of `seeds` after their
/// first, each `repeats` times, on the clock `now` (in milliseconds). A
/// device that takes longer than the fields arrive is no use.
pub async fn pace(
    compositor: &mut Compositor,
    seeds: std::ops::Range<u64>,
    repeats: usize,
    now: impl Fn() -> f64,
) -> Result<f64, String> {
    let composed = |field: &crate::vdp2::capture::Field| {
        let composed = |row: &&u32| *row & 3 == crate::vdp2::capture::ROW_COMPOSED;
        field.rows.iter().filter(composed).count() * field.size.0
    };
    let mut scenes = Vec::new();
    for seed in seeds {
        let mut captured = Renderer::default();
        captured.capture_fields(true);
        let mut fields = Vec::new();
        for command in scene(seed) {
            captured
                .apply(command)
                .map_err(|error| format!("{error:?}"))?;
            while let Some(field) = captured.take_captured_field() {
                fields.push(field);
            }
        }
        scenes.push(fields);
    }
    // Whatever the device still owes is not this measurement's.
    compositor.read().await?;
    // A scene's first field brings all of memory and a whole frame: a
    // start, not the pace of play. Time the first fields alone, then the
    // scenes whole; the difference is the fields after the first, without
    // the wait for the device that ends both.
    let mut times = [0.0; 2];
    for (whole, time) in times.iter_mut().enumerate() {
        let start = now();
        for _ in 0..repeats {
            for fields in &scenes {
                let count = if whole == 1 { fields.len() } else { 1 };
                for field in fields.iter().take(count) {
                    compositor.compose(field);
                }
            }
        }
        compositor.read().await?;
        *time = now() - start;
    }
    let dots = |first: usize| -> usize {
        let fields = scenes.iter().flat_map(|fields| fields.iter().skip(first));
        fields.map(composed).sum::<usize>() * repeats
    };
    let (after, all) = (dots(1), dots(0));
    if all == 0 {
        return Err("No line to compose".into());
    }
    // The whole scenes bound the pace from above. A difference that the
    // clock cannot tell, or that other work in the first pass shrank,
    // counts for no less than a quarter of that.
    let whole = times[1] / all as f64;
    let later = if after > 0 {
        (times[1] - times[0]) / after as f64
    } else {
        whole
    };
    Ok(later.max(whole / 4.0) * FULL_FIELD)
}

fn compare(
    got: &[u8],
    expected: &[u8],
    size: (usize, usize),
    seed: u64,
    command: usize,
    what: &str,
) -> Result<(), String> {
    if got == expected {
        return Ok(());
    }
    let different = got
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .collect::<Vec<_>>();
    let detail = match different.first() {
        Some(&(index, (got, expected))) if size.0 != 0 => format!(
            "{} dots, first at ({}, {}): {got:?} for {expected:?}",
            different.len(),
            index % size.0,
            index / size.0
        ),
        _ => format!("{} bytes for {}", got.len(), expected.len()),
    };
    Err(format!(
        "Scene {seed}, command {command}: the {what} differs in {detail}"
    ))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::vdp2::capture::{
        FRONT_ROW_BYTES, Field, MEMORY_BYTES, RECORD_WORDS, ROW_COMPOSED, ROW_INDEX_LIMIT,
        ROW_KEPT, ROW_PIXELS,
    };

    /// A compositor, or `None` on a machine without a graphics adapter.
    /// Where `GPU_ADAPTER_REQUIRED` is set, as on the CI runner, there
    /// must be one: the comparison is not skipped silently.
    fn compositor() -> Option<Compositor> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        match pollster::block_on(Compositor::new(&instance, None)) {
            Ok(compositor) => {
                eprintln!("adapter: {}", compositor.description());
                Some(compositor)
            }
            Err(error) => {
                assert!(
                    std::env::var_os("GPU_ADAPTER_REQUIRED").is_none(),
                    "no graphics adapter: {error}"
                );
                eprintln!("skipped, no graphics adapter: {error}");
                None
            }
        }
    }

    /// Without a device: the capture must take what the software renderer
    /// takes, and report the field it could not compose as it does.
    #[test]
    fn capture_accepts_and_refuses_the_registers_the_software_renderer_does() {
        let scenes: [&[(u32, u16)]; 3] = [
            // NBG0 is off with a reserved colour count.
            &[(0, 0x8000), (0x20, 0x0002), (0x28, 0x0050), (0xF8, 0x0100)],
            // The display is dark with one.
            &[(0, 0x0000), (0x28, 0x0070)],
            // NBG0 is on with a reserved plane size: no frame.
            &[(0, 0x8000), (0x20, 0x0001), (0x3A, 0x0002)],
        ];
        for (scene, registers) in scenes.into_iter().enumerate() {
            let [software, captured] = [false, true].map(|capture| {
                let mut renderer = Renderer::default();
                renderer.capture_fields(capture);
                let mut commands = vec![Command::LineRendering(true)];
                for &(offset, value) in registers {
                    commands.push(Command::Register {
                        address: VDP2 + offset,
                        value,
                    });
                }
                advance(&mut commands, CLOCKS_PER_FIELD * 2);
                for command in commands {
                    renderer
                        .apply(command)
                        .map_err(|e| format!("{e:?}"))
                        .unwrap();
                }
                renderer
            });
            let expected = software.framebuffer();
            assert_eq!(expected.is_err(), scene == 2, "scene {scene}");
            assert_eq!(
                captured.frame_error().map(str::to_owned),
                expected.as_ref().err().cloned(),
                "scene {scene}"
            );
            assert_eq!(software.frame_error().map(str::to_owned), expected.err());
            assert!(captured.capture_started() && !software.capture_started());
        }
    }

    /// Scene `seed`, then two fields whose memory changes before every line:
    /// more bands than a field may open.
    fn busy_scene(seed: u64) -> Vec<Command> {
        let mut commands = scene(seed);
        let mut random = Random(seed ^ 0x5EED_B05E);
        let r = &mut random;
        let line = u64::from(crate::timing::CLOCKS_PER_LINE);
        for _ in 0..2 * CLOCKS_PER_FIELD / line {
            commands.push(if r.one_in(2) {
                Command::Cram {
                    offset: r.below(0x1000 - 8) as usize & !1,
                    bytes: r.bytes(8, false),
                }
            } else {
                Command::Vram {
                    offset: r.below(0x80000 - 64) as usize & !1,
                    bytes: r.bytes(64, false),
                }
            });
            advance(&mut commands, line);
        }
        commands
    }

    /// The second and third fields of a quiet display whose memory, color
    /// RAM or VRAM, changes before the given lines of the second; captured
    /// with at most `bands` bands in a field.
    fn quiet_fields(bands: u32, cram: bool, lines: &[u64]) -> Vec<Field> {
        let line = u64::from(crate::timing::CLOCKS_PER_LINE);
        let mut renderer = Renderer::default();
        renderer.capture_fields_in_bands(bands);
        let mut commands = vec![
            Command::LineRendering(true),
            Command::Register {
                address: VDP2,
                value: 0x8000,
            },
        ];
        advance(&mut commands, CLOCKS_PER_FIELD);
        for at in 0..CLOCKS_PER_FIELD / line {
            if lines.contains(&at) {
                let bytes = vec![at as u8 + 1; 4];
                commands.push(if cram {
                    Command::Cram { offset: 0, bytes }
                } else {
                    Command::Vram { offset: 0, bytes }
                });
            }
            advance(&mut commands, line);
        }
        advance(&mut commands, CLOCKS_PER_FIELD);
        let mut fields = Vec::new();
        for command in commands {
            renderer
                .apply(command)
                .map_err(|e| format!("{e:?}"))
                .unwrap();
            fields.extend(std::iter::from_fn(|| renderer.take_captured_field()));
        }
        fields.remove(0);
        fields
    }

    /// Without a device: which lines a bound leaves to the program, and
    /// where the changes it held back go.
    #[test]
    fn a_bound_gives_the_lines_after_its_last_band_to_software_once_memory_changes() {
        // Bands, lines of the program, lines in software and the first of
        // those, updates.
        let kinds = |field: &Field| {
            let count = |kind| field.rows.iter().filter(|&&row| row & 3 == kind).count();
            let first = field.rows.iter().position(|row| row & 3 == ROW_PIXELS);
            let updates = field.updates.len();
            let composed = count(ROW_COMPOSED);
            (
                field.bands.len(),
                composed,
                count(ROW_PIXELS),
                first,
                updates,
            )
        };
        for cram in [true, false] {
            let memory = if cram { "color RAM" } else { "VRAM" };
            // One change with two bands allowed: the program has every
            // line, before the change and after it.
            let fields = quiet_fields(2, cram, &[100]);
            assert_eq!(kinds(&fields[0]), (2, 224, 0, None, 1), "{memory}");
            // A second change: its line is the first in software, and it
            // reaches the program with the next field, alone.
            let fields = quiet_fields(2, cram, &[100, 150]);
            assert_eq!(kinds(&fields[0]), (2, 150, 74, Some(150), 1), "{memory}");
            assert_eq!(kinds(&fields[1]), (1, 224, 0, None, 1), "{memory}");
            // The native player's four: three changes fit, a fourth
            // does not.
            let fields = quiet_fields(4, cram, &[10, 20, 30]);
            assert_eq!(kinds(&fields[0]), (4, 224, 0, None, 3), "{memory}");
            let fields = quiet_fields(4, cram, &[10, 20, 30, 40]);
            assert_eq!(kinds(&fields[0]), (4, 40, 184, Some(40), 3), "{memory}");
            assert_eq!(kinds(&fields[1]), (1, 224, 0, None, 1), "{memory}");
            // One band, and none: a field has one at the least.
            for bands in [1, 0] {
                let fields = quiet_fields(bands, cram, &[100]);
                let context = format!("{memory}, {bands} bands");
                assert_eq!(kinds(&fields[0]), (1, 100, 124, Some(100), 0), "{context}");
                assert_eq!(kinds(&fields[1]), (1, 224, 0, None, 1), "{context}");
            }
            // Unbounded, a band a change.
            let fields = quiet_fields(ROW_INDEX_LIMIT, cram, &[10, 20, 30, 40, 50]);
            assert_eq!(kinds(&fields[0]), (6, 224, 0, None, 5), "{memory}");
        }
    }

    /// Bring `memory` up to date for `band` of `field`; `done` bands are.
    fn update(memory: &mut [u8], field: &Field, done: &mut usize, band: usize) {
        while *done <= band {
            let first = done.checked_sub(1).map_or(0, |b| field.bands[b] as usize);
            for update in &field.updates[first..field.bands[*done] as usize] {
                memory[update.offset as usize..][..update.length as usize].copy_from_slice(
                    &field.update_bytes[update.source as usize..][..update.length as usize],
                );
            }
            *done += 1;
        }
    }

    /// Without a device, so whatever the memory's bytes draw: every line a
    /// bounded capture leaves to the program is one an unbounded capture
    /// leaves to it, with the same record, the same VDP1 row and, once
    /// the updates of its band are applied, the same memory.
    #[test]
    fn a_bounded_capture_gives_the_program_the_memory_an_unbounded_one_does() {
        let (mut lines, mut held) = (0, 0);
        for (scene, seed, bands) in (0..24).flat_map(|seed| {
            let scenes: [fn(u64) -> Vec<Command>; 2] = [scene, busy_scene];
            scenes
                .into_iter()
                .flat_map(move |scene| [1, 2, 4].map(|bands| (scene, seed, bands)))
        }) {
            let mut renderers = [Renderer::default(), Renderer::default()];
            renderers[0].capture_fields(true);
            renderers[1].capture_fields_in_bands(bands);
            let mut memory = [vec![0u8; MEMORY_BYTES], vec![0u8; MEMORY_BYTES]];
            for (free, bounded) in scene(seed).into_iter().zip(scene(seed)) {
                for (renderer, command) in renderers.iter_mut().zip([free, bounded]) {
                    renderer
                        .apply(command)
                        .map_err(|e| format!("{e:?}"))
                        .unwrap();
                }
                let [free, bounded] = &mut renderers;
                while let Some(bounded) = bounded.take_captured_field() {
                    let free = free.take_captured_field().unwrap();
                    assert!(bounded.bands.len() <= bands as usize);
                    let mut done = [0; 2];
                    let mut compared = None;
                    for (&row, &other) in bounded.rows.iter().zip(&free.rows) {
                        let context = format!("seed {seed}, {bands} bands");
                        // The bound moves lines to software and nowhere
                        // else: every other line is of the kind it was.
                        if other & 3 == ROW_COMPOSED && row & 3 == ROW_PIXELS {
                            held += 1;
                        } else {
                            assert_eq!(row & 3, other & 3, "{context}");
                        }
                        if row & 3 != ROW_COMPOSED {
                            continue;
                        }
                        let part = |row: u32, shift: u32| (row >> shift & 0x3FF) as usize;
                        let at = (part(other, 2), part(row, 2));
                        update(&mut memory[0], &free, &mut done[0], at.0);
                        update(&mut memory[1], &bounded, &mut done[1], at.1);
                        if compared != Some(at) {
                            assert!(memory[0] == memory[1], "{context}: the memory differs");
                            compared = Some(at);
                        }
                        let record = |field: &Field, row| {
                            field.records[part(row, 12) * RECORD_WORDS..][..RECORD_WORDS].to_vec()
                        };
                        assert_eq!(record(&free, other), record(&bounded, row), "{context}");
                        let front = |field: &Field, row| {
                            field.front_bytes[part(row, 22) * FRONT_ROW_BYTES..][..FRONT_ROW_BYTES]
                                .to_vec()
                        };
                        assert!(front(&free, other) == front(&bounded, row), "{context}");
                        lines += 1;
                    }
                    // What the field's other bands brought stays.
                    let fields = [&free, &bounded];
                    for ((memory, field), done) in memory.iter_mut().zip(fields).zip(&mut done) {
                        if let Some(last) = field.bands.len().checked_sub(1) {
                            update(memory, field, done, last);
                        }
                    }
                }
                assert!(free.take_captured_field().is_none());
            }
        }
        // The scenes must have lines of both kinds.
        assert!(lines > 100_000 && held > 10_000, "{lines} {held}");
    }

    /// Lines the capture leaves to the software renderer (gradation is
    /// on), still for long enough that it reuses their rows; then, for
    /// `seed` 0, fields in turn that the program composes (gradation off,
    /// another color offset) and that repeat the first, and for the others
    /// a color offset that changes every field, as a fade does.
    fn retained_scene(seed: u64) -> Vec<Command> {
        let mut commands = vec![
            Command::LineRendering(true),
            Command::Vram {
                offset: 0,
                bytes: vec![0x3D, 0xEF, 0x3D, 0xEF],
            },
        ];
        let write = |commands: &mut Vec<Command>, offset: u32, value: u16| {
            commands.push(Command::Register {
                address: VDP2 + offset,
                value,
            })
        };
        for (offset, value) in [(0, 0x8000), (0xEC, 0x8000), (0x110, 0x0020), (0x114, 0)] {
            write(&mut commands, offset, value);
        }
        // Into the vertical blanking interval of a field past the window
        // after which rows are reused.
        let line = u64::from(crate::timing::CLOCKS_PER_LINE);
        advance(&mut commands, STILL_FIELDS * CLOCKS_PER_FIELD - 20 * line);
        for step in 1..=6 {
            if seed == 0 {
                let composed = step % 2 == 1;
                write(&mut commands, 0xEC, if composed { 0 } else { 0x8000 });
                write(&mut commands, 0x114, if composed { 0x80 } else { 0 });
            } else {
                write(&mut commands, 0x114, 0x10 * step);
            }
            advance(&mut commands, CLOCKS_PER_FIELD);
        }
        advance(&mut commands, 2 * CLOCKS_PER_FIELD);
        commands
    }

    /// Fields until the software renderer reuses the rows of still lines,
    /// and a few more.
    const STILL_FIELDS: u64 = crate::vdp2::RetainedRows::WINDOW as u64 + 7;

    /// Every field turns gradation on a clock into line 101 or 102 and off
    /// in the vertical blanking interval: the program composes the lines
    /// above and the software renderer, in time, reuses the rows below.
    /// Then every second field is the program's whole, with another color
    /// offset.
    fn split_scene(seed: u64) -> Vec<Command> {
        let line = u64::from(crate::timing::CLOCKS_PER_LINE);
        let mut commands = vec![
            Command::LineRendering(true),
            Command::Vram {
                offset: 0,
                bytes: vec![0x3D, 0xEF, 0x3D, 0xEF],
            },
        ];
        let write = |commands: &mut Vec<Command>, offset: u32, value: u16| {
            commands.push(Command::Register {
                address: VDP2 + offset,
                value,
            })
        };
        for (offset, value) in [(0, 0x8000), (0x110, 0x0020), (0x114, 0)] {
            write(&mut commands, offset, value);
        }
        let at = 101 + seed % 2;
        let whole = |field: u64| field >= STILL_FIELDS && (field - STILL_FIELDS).is_multiple_of(2);
        for field in 0..STILL_FIELDS + 9 {
            advance(&mut commands, at * line + 1);
            if !whole(field) {
                write(&mut commands, 0xEC, 0x8000);
            }
            advance(&mut commands, (230 - at) * line - 1);
            write(&mut commands, 0xEC, 0);
            write(
                &mut commands,
                0x114,
                if whole(field + 1) { 0x80 } else { 0 },
            );
            advance(&mut commands, 33 * line);
        }
        commands
    }

    /// Without a device: a row a field leaves as it was has the dots the
    /// software renderer had there the field before, and a row that
    /// travels as pixels has the dots it has now.
    #[test]
    fn a_captured_field_keeps_only_rows_that_did_not_change() {
        let (mut kept, mut sent) = (0, 0);
        type Scene = fn(u64) -> Vec<Command>;
        let scenes: [(Scene, u64); 4] = [
            (retained_scene, 2),
            (split_scene, 2),
            (scene, 48),
            (busy_scene, 8),
        ];
        for (kind, (scene, seeds)) in scenes.into_iter().enumerate() {
            for seed in 0..seeds {
                let mut software = Renderer::default();
                let mut captured = Renderer::default();
                captured.capture_fields(true);
                let mut before: Option<((usize, usize), Vec<u8>)> = None;
                for (first, second) in scene(seed).into_iter().zip(scene(seed)) {
                    let apply = |renderer: &mut Renderer, command| {
                        renderer
                            .apply(command)
                            .map_err(|e| format!("{e:?}"))
                            .unwrap()
                    };
                    apply(&mut software, first);
                    apply(&mut captured, second);
                    while let Some(field) = captured.take_captured_field() {
                        let Ok(frame) = software.framebuffer() else {
                            before = None;
                            continue;
                        };
                        let stride = field.size.0 * 4;
                        let context = format!("kind {kind}, seed {seed}, field {}", field.fields);
                        let same = before.as_ref().filter(|(size, _)| *size == field.size);
                        // A field that brings the frame brings its kept rows.
                        let earlier = match &field.base {
                            Some(base) => Some(base),
                            None => same.map(|(_, before)| before),
                        };
                        if let Some(before) = earlier {
                            for (y, row) in field.rows.iter().enumerate() {
                                if row & 3 == ROW_KEPT {
                                    let dots = y * stride..(y + 1) * stride;
                                    assert!(
                                        frame[dots.clone()] == before[dots],
                                        "{context}: row {y} was kept and changed"
                                    );
                                    kept += 1;
                                }
                            }
                        }
                        for (index, &y) in field.pixel_rows.iter().enumerate() {
                            let y = usize::from(y);
                            assert!(
                                field.pixel_bytes[index * stride..(index + 1) * stride]
                                    == frame[y * stride..(y + 1) * stride],
                                "{context}: row {y} travels with other dots"
                            );
                            sent += 1;
                        }
                        before = Some((field.size, frame));
                    }
                }
            }
        }
        assert!(kept > 1_000 && sent > 100_000, "{kept} {sent}");
    }

    /// With a device: the same, dot for dot, through fields the program
    /// composes between two that reuse a row, and through a fade.
    #[test]
    fn the_program_has_the_rows_the_software_renderer_reuses() {
        let Some(mut compositor) = compositor() else {
            return;
        };
        let free = ROW_INDEX_LIMIT;
        let coverage =
            pollster::block_on(verify_scenes(&mut compositor, 0..2, retained_scene, free)).unwrap();
        eprintln!("{coverage:?}");
        assert!(coverage.composed >= 3 * 224 && coverage.software > 0);
        // A field of both kinds of line, unbounded and as the native
        // player captures.
        for bands in [free, 4] {
            let coverage =
                pollster::block_on(verify_scenes(&mut compositor, 0..2, split_scene, bands))
                    .unwrap();
            eprintln!("{bands}: {coverage:?}");
            assert!(coverage.composed > 0 && coverage.software > 0);
        }
    }

    /// Without a device: a reset and a change of clock make the renderer
    /// anew, and the capture it had is bounded as before.
    #[test]
    fn a_renderer_made_anew_keeps_the_bound_on_its_bands() {
        for (case, command) in [Command::Reset { pal: false }, Command::Clock(true)]
            .into_iter()
            .enumerate()
        {
            let mut renderer = Renderer::default();
            renderer.capture_fields_in_bands(2);
            let commands = std::iter::once(command).chain(busy_scene(0));
            let mut most = 0;
            for command in commands {
                renderer
                    .apply(command)
                    .map_err(|e| format!("{e:?}"))
                    .unwrap();
                while let Some(field) = renderer.take_captured_field() {
                    most = most.max(field.bands.len());
                }
            }
            assert_eq!(most, 2, "case {case}");
        }
    }

    #[test]
    fn the_program_composes_generated_scenes_as_the_software_renderer_does() {
        let Some(mut compositor) = compositor() else {
            return;
        };
        // A longer local run: PROBE_SCENES=first..last.
        let seeds = std::env::var("PROBE_SCENES")
            .ok()
            .and_then(|range| {
                let (first, last) = range.split_once("..")?;
                Some(first.parse().ok()?..last.parse().ok()?)
            })
            .unwrap_or(0..400);
        let coverage = pollster::block_on(verify(&mut compositor, seeds)).unwrap();
        let start = std::time::Instant::now();
        let clock = || start.elapsed().as_secs_f64() * 1e3;
        let pace = pollster::block_on(pace(&mut compositor, 0..8, 4, clock)).unwrap();
        eprintln!("{coverage:?}, {pace:.3} ms for a full picture");
        assert!(pace > 0.0);
        assert_eq!(compositor.backlog(), 0);
        // The scenes must reach the program, both field parities and the
        // software rows between its lines.
        assert!(coverage.composed > coverage.fields * 100);
        assert!(coverage.software > 0 && coverage.woven > 0 && coverage.returned > 0);
        assert!(coverage.unpresented > 0);
    }

    #[test]
    fn a_field_with_memory_changes_before_every_line_keeps_to_its_bands() {
        let Some(mut compositor) = compositor() else {
            return;
        };
        // Unbounded, every line of such a field is a band of its own.
        let free = ROW_INDEX_LIMIT;
        let coverage =
            pollster::block_on(verify_scenes(&mut compositor, 0..16, busy_scene, free)).unwrap();
        eprintln!("{coverage:?}");
        assert!(coverage.bands > 200);
        // Bounded, the lines past the last band are the software's, and
        // the memory they saw reaches the program with the next field.
        for bands in [1, 4] {
            let coverage =
                pollster::block_on(verify_scenes(&mut compositor, 0..32, busy_scene, bands))
                    .unwrap();
            eprintln!("{bands}: {coverage:?}");
            assert_eq!(coverage.bands, bands as usize);
            assert!(coverage.composed > 0 && coverage.software > coverage.fields * 20);
        }
    }
}
