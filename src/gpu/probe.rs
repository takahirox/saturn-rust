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

    let mut commands = vec![Command::LineRendering(true)];
    commands.push(Command::Vram {
        offset: 0,
        bytes: r.bytes(0x80000, true),
    });
    commands.push(Command::Cram {
        offset: 0,
        bytes: r.bytes(0x1000, false),
    });
    // A 16-bit or an 8-bit framebuffer; few scenes rotate it, which the
    // capture leaves to the software renderer.
    let front = if r.one_in(16) {
        r.pick(&[2, 3])
    } else {
        r.pick(&[0, 0, 0, 1])
    };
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
    for _ in 0..FIELDS {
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
}

/// Compose the scenes of `seeds` on `compositor` and in software and
/// compare every frame and its presentation dot for dot.
pub async fn verify(
    compositor: &mut Compositor,
    seeds: std::ops::Range<u64>,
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
        captured.capture_fields(!late);
        let commands = scene(seed).into_iter().zip(scene(seed));
        let (mut presented, mut pending) = (0, None);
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
                captured.capture_fields(true);
                screen.forget();
                continue;
            }
            let Some((size, fresh)) = pending.take() else {
                continue;
            };
            let expected = software.presentation()?;
            let slot = screen
                .develop(compositor, fresh, presented)
                .ok_or("No frame to present")?;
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
/// at the rate it composes the scenes of `seeds`, each `repeats` times, on
/// the clock `now` (in milliseconds). A device that takes longer than the
/// fields arrive is no use.
pub async fn pace(
    compositor: &mut Compositor,
    seeds: std::ops::Range<u64>,
    repeats: usize,
    now: impl Fn() -> f64,
) -> Result<f64, String> {
    let mut fields = Vec::new();
    for seed in seeds {
        let mut captured = Renderer::default();
        captured.capture_fields(true);
        for command in scene(seed) {
            captured
                .apply(command)
                .map_err(|error| format!("{error:?}"))?;
            while let Some(field) = captured.take_captured_field() {
                fields.push(field);
            }
        }
    }
    let dots: usize = fields
        .iter()
        .map(|field| {
            let composed = |row: &&u32| *row & 3 == crate::vdp2::capture::ROW_COMPOSED;
            field.rows.iter().filter(composed).count() * field.size.0
        })
        .sum();
    if dots == 0 {
        return Err("No line to compose".into());
    }
    // Whatever the device still owes is not this measurement's.
    compositor.read().await?;
    let start = now();
    for _ in 0..repeats {
        for field in &fields {
            compositor.compose(field);
        }
    }
    compositor.read().await?;
    Ok((now() - start) / (dots * repeats) as f64 * FULL_FIELD)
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
    }
}
