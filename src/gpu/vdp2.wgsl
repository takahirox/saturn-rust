// VDP2 composition of captured lines. Each function repeats the software
// renderer's function of the same name in `src/vdp2` and its files, in
// integers throughout; the manual references are there. A line's inputs
// are its record (`src/vdp2/capture.rs`), its VDP1 framebuffer row and
// the memory buffer: VRAM, then color RAM.

struct Band {
    size: vec2<u32>,
    band: u32,
    unused: u32,
}

@group(0) @binding(0) var<uniform> target_band: Band;
@group(0) @binding(1) var<storage, read> memory: array<u32>;
@group(0) @binding(2) var<storage, read> records: array<u32>;
@group(0) @binding(3) var<storage, read> rows: array<u32>;
@group(0) @binding(4) var<storage, read> front: array<u32>;
@group(0) @binding(5) var pixels: texture_2d<f32>;

const RECORD_WORDS = 160u;
const FLAGS = 72u;
const SCROLL = 73u;
const WINDOW = 79u;
const BACK_AND_LINE = 81u;
const ACCESS = 82u;
const CHARACTER_ACCESS = 83u;
const COEFFICIENT = 86u;
const COEFFICIENT_START = 90u;
const COEFFICIENT_DELTA = 92u;
const TRANSFORM = 94u;
const TRANSFORM_WORDS = 28u;
const NONE = 0xFFFFFFFFu;

var<private> record: u32;
var<private> row: u32;

@vertex
fn cover(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(2.0 * corner - 1.0, 0.0, 1.0);
}

fn extra(index: u32) -> u32 {
    return records[record + index];
}
fn flag(bit: u32) -> bool {
    return ((extra(FLAGS) >> bit) & 1u) != 0u;
}
fn word(offset: u32) -> u32 {
    let index = offset >> 1u;
    return (records[record + (index >> 1u)] >> (16u * (1u - (index & 1u)))) & 0xFFFFu;
}
fn long(offset: u32) -> u32 {
    return (word(offset) << 16u) | word(offset + 2u);
}
fn vbyte(address: u32) -> u32 {
    let at = address & 0x7FFFFu;
    return (memory[at >> 2u] >> ((at & 3u) * 8u)) & 0xFFu;
}
fn vword(address: u32) -> u32 {
    let at = address & 0x7FFFEu;
    let pair = memory[at >> 2u] >> ((at & 2u) * 8u);
    return ((pair & 0xFFu) << 8u) | ((pair >> 8u) & 0xFFu);
}
fn cbyte(at: u32) -> u32 {
    let offset = 0x80000u + (at & 0xFFFu);
    return (memory[offset >> 2u] >> ((offset & 3u) * 8u)) & 0xFFu;
}
fn table_address(offset: u32) -> u32 {
    return ((long(offset) & 0x7FFFEu) << 1u) & 0x7FFFFu;
}
fn bank_of(address: u32) -> u32 {
    return (address >> 17u) & 3u;
}

// 64-bit two's complement values as (low, high).
struct Wide {
    low: u32,
    high: u32,
}
fn wide(value: i32) -> Wide {
    return Wide(u32(value), u32(value >> 31u));
}
fn wide_at(index: u32) -> Wide {
    return Wide(extra(index), extra(index + 1u));
}
fn add(a: Wide, b: Wide) -> Wide {
    let low = a.low + b.low;
    return Wide(low, a.high + b.high + u32(low < a.low));
}
fn product(a: Wide, b: Wide) -> Wide {
    let a0 = a.low & 0xFFFFu;
    let a1 = a.low >> 16u;
    let b0 = b.low & 0xFFFFu;
    let b1 = b.low >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let middle = (p00 >> 16u) + (p01 & 0xFFFFu) + (p10 & 0xFFFFu);
    let low = (p00 & 0xFFFFu) | (middle << 16u);
    let high = a1 * b1 + (p01 >> 16u) + (p10 >> 16u) + (middle >> 16u);
    return Wide(low, high + a.low * b.high + a.high * b.low);
}
fn shift16(a: Wide) -> Wide {
    return Wide((a.low >> 16u) | (a.high << 16u), u32(i32(a.high) >> 16u));
}
fn multiply(a: Wide, b: Wide) -> Wide {
    return shift16(product(a, b));
}
fn signed(value: u32, bits: u32) -> i32 {
    return i32(value << (32u - bits)) >> (32u - bits);
}

struct Layer {
    valid: bool,
    rgb: vec3<u32>,
    priority: u32,
    ratio: u32,
    calculate: bool,
    id: u32,
    // 0x10000 with a coefficient's line color data.
    coefficient_color: u32,
    palette: bool,
}
fn no_layer() -> Layer {
    return Layer(false, vec3<u32>(0u), 0u, 0u, false, 0u, 0u, false);
}

fn rgb555(color: u32) -> vec3<u32> {
    let v = vec3<u32>(color & 31u, (color >> 5u) & 31u, (color >> 10u) & 31u);
    return (v << vec3<u32>(3u)) | (v >> vec3<u32>(2u));
}
fn palette(index: u32) -> vec3<u32> {
    let mode = (word(0xEu) >> 12u) & 3u;
    if mode == 2u {
        let at = (index & 1023u) * 4u;
        return vec3<u32>(cbyte(at + 3u), cbyte(at + 2u), cbyte(at + 1u));
    }
    let at = (index & select(2047u, 1023u, mode == 0u)) * 2u;
    return rgb555((cbyte(at) << 8u) | cbyte(at + 1u));
}
fn palette_msb(index: u32) -> bool {
    let mode = (word(0xEu) >> 12u) & 3u;
    var at = (index & select(2047u, 1023u, mode == 0u)) * 2u;
    if mode == 2u {
        at = (index & 1023u) * 4u;
    }
    return (cbyte(at) & 0x80u) != 0u;
}

fn window(control: u32, x: u32, y: u32, sprite: bool) -> bool {
    let all = (control & 0x80u) != 0u;
    var result = all;
    for (var i = 0u; i < 2u; i++) {
        if (control & (2u << (i * 2u))) == 0u {
            continue;
        }
        let base = 0xC0u + i * 8u;
        var left = word(base);
        var right = word(base + 4u);
        if (word(0xD8u + i * 4u) & 0x8000u) != 0u && flag(10u + i) {
            left = extra(WINDOW + i) >> 16u;
            right = extra(WINDOW + i) & 0xFFFFu;
        }
        let exclusive = (word(0u) & 4u) != 0u;
        let mask = select(0x3FFu, 0x1FFu, exclusive);
        let shift = u32(!exclusive && (word(0u) & 2u) == 0u);
        let window_x = select(x, x / 2u, exclusive && (word(0u) & 2u) != 0u);
        let inside = window_x >= ((left & mask) >> shift)
            && window_x <= ((right & mask) >> shift)
            && y >= word(base + 2u)
            && y <= word(base + 6u);
        let enabled = inside != ((control & (1u << (i * 2u))) != 0u);
        if all {
            result = result && enabled;
        } else {
            result = result || enabled;
        }
    }
    if (control & 0x20u) != 0u {
        let enabled = sprite != ((control & 0x10u) != 0u);
        if all {
            result = result && enabled;
        } else {
            result = result || enabled;
        }
    }
    return result;
}

fn sprite_data(x: u32) -> u32 {
    let column = select(x, x / 2u, flag(2u));
    let base = row * 256u;
    if flag(1u) {
        if column >= 1024u {
            return 0u;
        }
        return (front[base + (column >> 2u)] >> ((column & 3u) * 8u)) & 0xFFu;
    }
    if column >= 512u {
        return 0u;
    }
    let pair = front[base + (column >> 1u)] >> ((column & 1u) * 16u);
    return ((pair & 0xFFu) << 8u) | ((pair >> 8u) & 0xFFu);
}
fn sprite_window(x: u32) -> bool {
    let kind = word(0xE0u) & 15u;
    return (word(0xE0u) & 0x30u) == 0x10u
        && kind >= 2u && kind <= 7u
        && (sprite_data(x) & 0x8000u) != 0u;
}

struct Sprite {
    layer: Layer,
    shadow: bool,
    shadow_priority: u32,
    shade_sprite: bool,
}
// (priority selector, ratio selector, dot color, mask).
fn fields(kind: u32, data: u32) -> vec4<u32> {
    var f: array<u32, 5>;
    switch kind {
        case 0u { f = array<u32, 5>(14u, 3u, 11u, 7u, 0x7FFu); }
        case 1u { f = array<u32, 5>(13u, 7u, 11u, 3u, 0x7FFu); }
        case 2u { f = array<u32, 5>(14u, 1u, 11u, 7u, 0x7FFu); }
        case 3u { f = array<u32, 5>(13u, 3u, 11u, 3u, 0x7FFu); }
        case 4u { f = array<u32, 5>(13u, 3u, 10u, 7u, 0x3FFu); }
        case 5u { f = array<u32, 5>(12u, 7u, 11u, 1u, 0x7FFu); }
        case 6u { f = array<u32, 5>(12u, 7u, 10u, 3u, 0x3FFu); }
        case 7u { f = array<u32, 5>(12u, 7u, 9u, 7u, 0x1FFu); }
        case 8u { f = array<u32, 5>(7u, 1u, 0u, 0u, 0x7Fu); }
        case 9u { f = array<u32, 5>(7u, 1u, 6u, 1u, 0x3Fu); }
        case 10u { f = array<u32, 5>(6u, 3u, 0u, 0u, 0x3Fu); }
        case 11u { f = array<u32, 5>(0u, 0u, 6u, 3u, 0x3Fu); }
        case 12u { f = array<u32, 5>(7u, 1u, 0u, 0u, 0xFFu); }
        case 13u { f = array<u32, 5>(7u, 1u, 6u, 1u, 0xFFu); }
        case 14u { f = array<u32, 5>(6u, 3u, 0u, 0u, 0xFFu); }
        default { f = array<u32, 5>(0u, 0u, 6u, 3u, 0xFFu); }
    }
    return vec4<u32>((data >> f[0]) & f[1], (data >> f[2]) & f[3], data & f[4], f[4]);
}
fn sprite(x: u32, y: u32) -> Sprite {
    var result = Sprite(no_layer(), false, 0u, false);
    if window(word(0xD4u) >> 8u, x, y, false) {
        return result;
    }
    let data = sprite_data(x);
    if data == 0u {
        return result;
    }
    let control = word(0xE0u);
    let kind = control & 15u;
    let rgb_mode = (control & 0x20u) != 0u && (data & 0x8000u) != 0u;
    var f = vec4<u32>(0u);
    if !rgb_mode {
        f = fields(kind, data);
    }
    let priority = (word(0xF0u + f.x / 2u * 2u) >> (f.x % 2u * 8u)) & 7u;
    if priority == 0u {
        return result;
    }
    let msb_shadow = !rgb_mode && kind >= 2u && kind <= 7u
        && (data & 0x8000u) != 0u && (control & 0x10u) == 0u;
    let normal_shadow = !rgb_mode && f.z == f.w - 1u;
    if normal_shadow || (msb_shadow && (data & 0x7FFFu) == 0u) {
        if normal_shadow || (word(0xE2u) & 0x100u) != 0u {
            result.shadow = true;
            result.shadow_priority = priority;
        }
        return result;
    }
    if !rgb_mode && (control & 0x10u) != 0u && data == 0x8000u {
        return result;
    }
    let index = f.z + ((word(0xE6u) >> 4u) & 7u) * 256u;
    var rgb = rgb555(data);
    if !rgb_mode {
        rgb = palette(index);
    }
    let number = (control >> 8u) & 7u;
    var calculate = false;
    switch (control >> 12u) & 3u {
        case 0u { calculate = priority <= number; }
        case 1u { calculate = priority == number; }
        case 2u { calculate = priority >= number; }
        default { calculate = rgb_mode || palette_msb(index); }
    }
    result.layer = Layer(
        true,
        rgb,
        priority,
        (word(0x100u + f.y / 2u * 2u) >> (f.y % 2u * 8u)) & 31u,
        calculate && (word(0xECu) & 0x40u) != 0u,
        6u,
        0u,
        !rgb_mode,
    );
    result.shade_sprite = msb_shadow;
    return result;
}

// (control, format).
fn character_control(layer: u32) -> vec2<u32> {
    if layer < 2u {
        let control = word(0x28u) >> (layer * 8u);
        return vec2<u32>(control, (control >> 4u) & select(3u, 7u, layer == 0u));
    }
    let control = word(0x2Au) >> ((layer - 2u) * 4u);
    return vec2<u32>(control & 1u, (control >> 1u) & 1u);
}
fn normal_layer_available(layer: u32) -> bool {
    let n0 = character_control(0u).y;
    let n1 = character_control(1u).y;
    switch layer {
        case 1u { return n0 != 4u; }
        case 2u { return n0 < 2u; }
        case 3u { return n0 != 4u && n1 < 2u; }
        default { return true; }
    }
}
fn mosaic_y(layer: u32, y: u32) -> u32 {
    if (word(0u) & 0xC0u) == 0xC0u && (word(0x22u) & (1u << layer)) != 0u {
        return y / 2u;
    }
    return y;
}

fn rotation_access(layer: u32, address: u32, role: u32) -> bool {
    if layer == 0u {
        return (address & 0x60000u) == select(0x40000u, 0x60000u, role == 2u);
    }
    let bank = bank_of(address);
    if role == 3u {
        return ((extra(CHARACTER_ACCESS + 2u) >> (28u + bank)) & 1u) != 0u;
    }
    return ((extra(ACCESS) >> (24u + (role - 1u) * 4u + bank)) & 1u) != 0u;
}
fn name_access(layer: u32, address: u32, rotation: bool) -> bool {
    if rotation {
        return rotation_access(layer, address, 2u);
    }
    return ((extra(ACCESS) >> (layer * 4u + bank_of(address))) & 1u) != 0u;
}
// `name` is the name's address, or NONE for a bitmap.
fn character_access(layer: u32, address: u32, name: u32, rotation: bool) -> bool {
    if rotation {
        return rotation_access(layer, address, 3u);
    }
    var name_bank = 4u;
    if name != NONE {
        name_bank = bank_of(name);
    }
    let bit = (layer * 4u + bank_of(address)) * 5u + name_bank;
    return ((extra(CHARACTER_ACCESS + bit / 32u) >> (bit % 32u)) & 1u) != 0u;
}
fn cell_access(layer: u32, address: u32) -> bool {
    return ((extra(ACCESS) >> (16u + layer * 4u + bank_of(address))) & 1u) != 0u;
}

struct Coordinates {
    valid: bool,
    x: u32,
    y: u32,
}
fn normal_coordinates(layer: u32, x: u32, y: u32) -> Coordinates {
    let scroll = 0x70u + layer * 0x10u;
    let control = (word(0x9Au) >> (layer * 8u)) & 0x3Fu;
    let interval = 1u << (control >> 4u);
    var sx = long(scroll) & 0x7FFFF00u;
    var sy = long(scroll + 4u) & 0x7FFFF00u;
    var dx = long(scroll + 8u) & 0x7FF00u;
    if (control & 2u) != 0u {
        if !flag(4u + layer * 3u) {
            return Coordinates(false, 0u, 0u);
        }
        sx += extra(SCROLL + layer * 3u) & 0x7FFFF00u;
    }
    let dy = long(scroll + 12u) & 0x7FF00u;
    if (control & 4u) != 0u {
        if !flag(5u + layer * 3u) {
            return Coordinates(false, 0u, 0u);
        }
        sy += (extra(SCROLL + layer * 3u + 1u) & 0x7FFFF00u) + (y % interval) * dy;
    } else {
        sy += y * dy;
    }
    if (control & 8u) != 0u {
        if !flag(6u + layer * 3u) {
            return Coordinates(false, 0u, 0u);
        }
        dx = extra(SCROLL + layer * 3u + 2u) & 0x7FF00u;
    }
    if (control & 1u) != 0u && (word(0x22u) & (1u << layer)) == 0u {
        let both = (word(0x9Au) & 0x101u) == 0x101u;
        let cell_size = select(8u, 16u, ((word(0x28u) >> (layer * 8u)) & 3u) == 1u);
        let entry = x / cell_size * select(1u, 2u, both) + select(0u, layer, both);
        let address = table_address(0x9Cu) + entry * 4u;
        if !cell_access(layer, address) {
            return Coordinates(false, 0u, 0u);
        }
        let value = (vword(address) << 16u) | vword(address + 2u);
        sy += value & 0x7FFFF00u;
    }
    return Coordinates(true, (sx + x * dx) >> 16u, sy >> 16u);
}

struct Tile {
    valid: bool,
    base: u32,
    pixel: u32,
    palette: u32,
    special: u32,
}
// `parameter` is NONE for a normal screen.
fn tile_map(
    layer: u32, control: u32, format: u32, x: u32, y: u32, parameter: u32, over: bool,
) -> Tile {
    let rotation = parameter != NONE;
    let size = select(16u, 8u, (control & 1u) == 0u);
    let pnc = word(0x30u + layer * 2u);
    let one = (pnc & 0x8000u) != 0u;
    let name_bytes = select(4u, 2u, one);
    let columns = 512u / size;
    let page_bytes = columns * columns * name_bytes;
    var plane_shift = layer * 2u;
    if rotation {
        plane_shift = 8u + parameter * 4u;
    }
    let plane_size = (word(0x3Au) >> plane_shift) & 3u;
    let pages_x = select(2u, 1u, plane_size == 0u);
    let pages_y = select(1u, 2u, plane_size == 3u);
    let plane_x = 512u * pages_x;
    let plane_y = 512u * pages_y;
    let mask = select(1u, 3u, rotation);
    let plane = ((x / plane_x) & mask) | (((y / plane_y) & mask) * (mask + 1u));
    var map_register = 0x40u + layer * 4u;
    var bank = word(0x3Cu) >> (layer * 4u);
    if rotation {
        map_register = 0x50u + parameter * 16u;
        bank = word(0x3Eu) >> (parameter * 4u);
    }
    let map = (word(map_register + (plane / 2u) * 2u) >> ((plane & 1u) * 8u)) & 63u;
    let selection = ((bank & 7u) << 6u) | map;
    let base = ((selection * page_bytes) & 0x7FFFFu) & ~(page_bytes * pages_x * pages_y - 1u);
    let px = x % plane_x;
    let py = y % plane_y;
    let page = py / 512u * pages_x + px / 512u;
    let name_index = (py % 512u / size) * columns + px % 512u / size;
    let at = base + page * page_bytes + name_index * name_bytes;
    if !over && !name_access(layer, at, rotation) {
        return Tile(false, 0u, 0u, 0u, 0u);
    }
    var name = vword(at);
    if over {
        name = word(0xB8u + parameter * 2u);
    }
    var character = 0u;
    var colors = 0u;
    var flip = 0u;
    var special = 0u;
    if one || over {
        let aux = (pnc & 0x4000u) != 0u;
        let number = name & select(0x3FFu, 0xFFFu, aux);
        if size == 8u {
            character = number | ((pnc & select(0x1Fu, 0x1Cu, aux)) << 10u);
        } else {
            character = (number << 2u) | ((pnc & select(0x1Cu, 0x10u, aux)) << 10u) | (pnc & 3u);
        }
        if format == 0u {
            colors = ((name >> 12u) * 16u) | ((pnc & 0xE0u) << 3u);
        } else {
            colors = (name & 0x7000u) >> 4u;
        }
        flip = select((name >> 10u) & 3u, 0u, aux);
        special = (pnc >> 8u) & 3u;
    } else {
        let second = vword(at + 2u);
        character = second & 0x7FFFu;
        colors = (name & 0x7Fu) * 16u;
        flip = (name >> 14u) & 3u;
        special = (name >> 12u) & 3u;
    }
    var cx = x % size;
    var cy = y % size;
    if (flip & 1u) != 0u {
        cx = size - 1u - cx;
    }
    if (flip & 2u) != 0u {
        cy = size - 1u - cy;
    }
    let cell = (cy / 8u) * 2u + cx / 8u;
    var cell_bytes = 256u;
    switch format {
        case 0u { cell_bytes = 32u; }
        case 1u { cell_bytes = 64u; }
        case 2u, 3u { cell_bytes = 128u; }
        default {}
    }
    let pattern = (character * 32u + cell * cell_bytes) & 0x7FFFFu;
    var name_address = at;
    if over {
        name_address = NONE;
    }
    if !character_access(layer, pattern, name_address, rotation) {
        return Tile(false, 0u, 0u, 0u, 0u);
    }
    return Tile(true, pattern, (cy & 7u) * 8u + (cx & 7u), colors, special);
}

fn dot_address(base: u32, pixel: u32, format: u32) -> u32 {
    switch format {
        case 0u { return base + pixel / 2u; }
        case 1u { return base + pixel; }
        case 2u, 3u { return base + pixel * 2u; }
        default { return base + pixel * 4u; }
    }
}

struct Dot {
    valid: bool,
    rgb: vec3<u32>,
    code: u32,
    color_msb: bool,
}
fn color(format: u32, base: u32, pixel: u32, offset: u32, colors: u32, opaque: bool) -> Dot {
    let none = Dot(false, vec3<u32>(0u), 0u, false);
    switch format {
        case 0u {
            let byte = vbyte(base + pixel / 2u);
            let index = select(byte & 15u, byte >> 4u, (pixel & 1u) == 0u);
            if index == 0u && !opaque {
                return none;
            }
            let address = offset + colors + index;
            return Dot(true, palette(address), index, palette_msb(address));
        }
        case 1u {
            let index = vbyte(base + pixel);
            if index == 0u && !opaque {
                return none;
            }
            let address = offset + (colors & 0x700u) + index;
            return Dot(true, palette(address), index, palette_msb(address));
        }
        case 2u {
            let index = vword(base + pixel * 2u) & 2047u;
            if index == 0u && !opaque {
                return none;
            }
            return Dot(true, palette(offset + index), index, palette_msb(offset + index));
        }
        case 3u {
            let value = vword(base + pixel * 2u);
            if (value & 0x8000u) == 0u && !opaque {
                return none;
            }
            return Dot(true, rgb555(value), 0u, true);
        }
        default {
            let a = vword(base + pixel * 4u);
            let b = vword(base + pixel * 4u + 2u);
            if (a & 0x8000u) == 0u && !opaque {
                return none;
            }
            return Dot(true, vec3<u32>(b & 0xFFu, b >> 8u, a & 0xFFu), 0u, true);
        }
    }
}

fn scroll_layer(id: u32, format: u32, dot: Dot, flags: u32) -> Layer {
    var priority_register = 0xF8u + id / 2u * 2u;
    var ratio_register = 0x108u + id / 2u * 2u;
    var shift = id % 2u * 8u;
    if id == 4u {
        priority_register = 0xFCu;
        ratio_register = 0x10Cu;
        shift = 0u;
    }
    var priority = (word(priority_register) >> shift) & 7u;
    let code_select = select(0u, 8u, (word(0x24u) & (1u << id)) != 0u);
    let code = ((word(0x26u) >> code_select) & (1u << ((dot.code & 15u) >> 1u))) != 0u;
    switch (word(0xEAu) >> (id * 2u)) & 3u {
        case 1u { priority = (priority & 6u) | ((flags >> 1u) & 1u); }
        case 2u { priority = (priority & 6u) | u32((flags & 2u) != 0u && code); }
        default {}
    }
    if priority == 0u {
        return no_layer();
    }
    var special = true;
    switch (word(0xEEu) >> (id * 2u)) & 3u {
        case 1u { special = (flags & 1u) != 0u; }
        case 2u { special = (flags & 1u) != 0u && code; }
        case 3u { special = format >= 3u || dot.color_msb; }
        default {}
    }
    return Layer(
        true,
        dot.rgb,
        priority,
        (word(ratio_register) >> shift) & 31u,
        (word(0xECu) & (1u << id)) != 0u && special,
        id,
        0u,
        format < 3u,
    );
}

fn background(layer: u32, x_out: u32, y_out: u32, sprite_window: bool) -> Layer {
    if (word(0x20u) & 0x20u) != 0u
        || (word(0x20u) & (1u << layer)) == 0u
        || !normal_layer_available(layer)
        || window(word(0xD0u + (layer / 2u) * 2u) >> ((layer & 1u) * 8u), x_out, y_out, sprite_window)
    {
        return no_layer();
    }
    var x = x_out;
    var y = y_out;
    if (word(0u) & 6u) == 6u {
        if layer != (x & 1u) {
            return no_layer();
        }
        x /= 2u;
    }
    if (word(0x22u) & (1u << layer)) != 0u {
        let mx = ((word(0x22u) >> 8u) & 15u) + 1u;
        let my = (word(0x22u) >> 12u) + 1u;
        x -= x % mx;
        y = mosaic_y(layer, y);
        y -= y % my;
    }
    let control = character_control(layer);
    let format = control.y;
    var source: Coordinates;
    if layer < 2u {
        source = normal_coordinates(layer, x, y);
        if !source.valid {
            return no_layer();
        }
    } else {
        source = Coordinates(
            true,
            x + (word(0x90u + (layer - 2u) * 4u) & 0x7FFu),
            y + (word(0x92u + (layer - 2u) * 4u) & 0x7FFu),
        );
    }
    var tile: Tile;
    if layer < 2u && (control.x & 2u) != 0u {
        let width = select(1024u, 512u, (control.x & 8u) == 0u);
        let height = select(512u, 256u, (control.x & 4u) == 0u);
        tile = Tile(
            true,
            ((word(0x3Cu) >> (layer * 4u)) & 7u) * 0x20000u,
            (source.y % height) * width + source.x % width,
            ((word(0x2Cu) >> (layer * 8u)) & 7u) * 256u,
            (word(0x2Cu) >> (layer * 8u + 4u)) & 3u,
        );
        if !character_access(layer, dot_address(tile.base, tile.pixel, format), NONE, false) {
            return no_layer();
        }
    } else {
        tile = tile_map(layer, control.x, format, source.x, source.y, NONE, false);
        if !tile.valid {
            return no_layer();
        }
    }
    let opaque = (word(0x20u) & (0x100u << layer)) != 0u;
    let offset = ((word(0xE4u) >> (layer * 4u)) & 7u) * 256u;
    let dot = color(format, tile.base, tile.pixel, offset, tile.palette, opaque);
    if !dot.valid {
        return no_layer();
    }
    return scroll_layer(layer, format, dot, tile.special);
}

struct Coefficient {
    valid: bool,
    transparent: bool,
    value: i32,
    mode: u32,
    // 0x10000 with the line color data.
    line_color: u32,
}
fn line_coefficient(parameter: u32) -> Coefficient {
    if !flag(12u + parameter) {
        return Coefficient(false, false, 0, 0u, 0u);
    }
    let second = extra(COEFFICIENT + parameter * 2u + 1u);
    var line_color = 0u;
    if flag(16u + parameter) {
        line_color = 0x10000u | ((second >> 8u) & 0x7Fu);
    }
    return Coefficient(
        true,
        flag(14u + parameter),
        i32(extra(COEFFICIENT + parameter * 2u)),
        second & 3u,
        line_color,
    );
}
fn coefficient_word(address: u32) -> u32 {
    if (word(0xEu) & 0x8000u) != 0u {
        let at = 0x800u | (address & 0x7FEu);
        return (cbyte(at) << 8u) | cbyte(at + 1u);
    }
    return vword(address);
}
fn coefficient(parameter: u32, x: u32) -> Coefficient {
    let step = extra(COEFFICIENT_DELTA + parameter) & 0x03FFFFC0u;
    if step == 0u || !flag(3u) {
        return line_coefficient(parameter);
    }
    let control = word(0xB4u) >> (parameter * 8u);
    if (control & 1u) == 0u {
        return Coefficient(false, false, 0, 0u, 0u);
    }
    let start = Wide(extra(COEFFICIENT_START + parameter), 0u);
    let index = shift16(add(start, product(wide(signed(step, 26u)), Wide(x, 0u)))).low;
    let mode = (control >> 2u) & 3u;
    let short = (control & 2u) != 0u;
    let bank = (word(0xB6u) >> (parameter * 8u)) & 7u;
    let address = (bank * 0x10000u + index) * select(4u, 2u, short);
    if (word(0xEu) & 0x8000u) == 0u && !rotation_access(4u, address, 1u) {
        return Coefficient(true, false, 0, mode, select(0u, 0x10000u, !short && (control & 0x10u) != 0u));
    }
    if short {
        let raw = coefficient_word(address);
        return Coefficient(
            true,
            (raw & 0x8000u) != 0u,
            signed(raw, 15u) << select(6u, 14u, mode == 3u),
            mode,
            0u,
        );
    }
    let raw = (coefficient_word(address) << 16u) | coefficient_word(address + 2u);
    return Coefficient(
        true,
        (raw & 0x80000000u) != 0u,
        signed(raw, 24u) << select(0u, 8u, mode == 3u),
        mode,
        select(0u, 0x10000u | ((raw >> 24u) & 0x7Fu), (control & 0x10u) != 0u),
    );
}

fn rotation_screen(rbg1: bool, x_out: u32, y: u32, sprite_window: bool) -> Layer {
    let id = select(4u, 0u, rbg1);
    if (word(0u) & 4u) != 0u
        || (word(0x20u) & select(0x10u, 0x20u, rbg1)) == 0u
        || window(word(select(0xD4u, 0xD0u, rbg1)), x_out, y, sprite_window)
    {
        return no_layer();
    }
    var x = x_out;
    if (word(0x22u) & (1u << id)) != 0u {
        x -= x % (((word(0x22u) >> 8u) & 15u) + 1u);
    }
    let image_x = select(x, x / 2u, (word(0u) & 6u) == 2u);
    let mode = word(0xB0u) & 3u;
    let ca = coefficient(0u, image_x);
    var parameter = 1u;
    if !rbg1 {
        switch mode {
            case 0u { parameter = 0u; }
            case 1u { parameter = 1u; }
            case 2u { parameter = u32(ca.valid && ca.transparent); }
            default { parameter = u32(window(word(0xD6u), x, y, sprite_window)); }
        }
    }
    var used = ca;
    if parameter != 0u {
        used = coefficient(1u, image_x);
    }
    if !rbg1 && used.valid && used.transparent && !(mode == 2u && parameter == 0u) {
        return no_layer();
    }
    // Transform::coordinates.
    let t = TRANSFORM + parameter * TRANSFORM_WORDS;
    let column = Wide(image_x, 0u);
    let sx = add(wide_at(t), product(wide_at(t + 4u), column));
    let sy = add(wide_at(t + 2u), product(wide_at(t + 6u), column));
    var kx = wide_at(t + 24u);
    var ky = wide_at(t + 26u);
    var xp = wide_at(t + 20u);
    let yp = wide_at(t + 22u);
    if used.valid {
        let value = wide(used.value);
        switch used.mode {
            case 0u {
                kx = value;
                ky = value;
            }
            case 1u { kx = value; }
            case 2u { ky = value; }
            default { xp = value; }
        }
    }
    let wx = shift16(add(
        multiply(kx, add(add(multiply(wide_at(t + 8u), sx), multiply(wide_at(t + 10u), sy)), wide_at(t + 16u))),
        xp,
    ));
    let wy = shift16(add(
        multiply(ky, add(add(multiply(wide_at(t + 12u), sx), multiply(wide_at(t + 14u), sy)), wide_at(t + 18u))),
        yp,
    ));
    var control = word(0x2Au) >> 8u;
    if rbg1 {
        control = word(0x28u);
    }
    let format = (control >> 4u) & 7u;
    let plane = (word(0x3Au) >> (8u + parameter * 4u)) & 3u;
    let bitmap = !rbg1 && (control & 2u) != 0u;
    var width = select(4096u, 2048u, plane == 0u);
    var height = select(2048u, 4096u, plane == 3u);
    if bitmap {
        width = 512u;
        height = select(512u, 256u, (control & 4u) == 0u);
    }
    let outside = wx.high != 0u || wy.high != 0u || wx.low >= width || wy.low >= height;
    let over = (word(0x3Au) >> (10u + parameter * 4u)) & 3u;
    if (over == 2u && outside)
        || (over == 3u && (wx.high != 0u || wx.low >= 512u || wy.high != 0u || wy.low >= 512u))
    {
        return no_layer();
    }
    let source_x = wx.low & (width - 1u);
    let source_y = wy.low & (height - 1u);
    var tile: Tile;
    if bitmap {
        tile = Tile(
            true,
            ((word(0x3Eu) >> (parameter * 4u)) & 7u) * 0x20000u,
            source_y * 512u + source_x,
            (word(0x2Eu) & 7u) * 256u,
            (word(0x2Eu) >> 4u) & 3u,
        );
        if !rotation_access(id, dot_address(tile.base, tile.pixel, format), 3u) {
            return no_layer();
        }
    } else {
        tile = tile_map(id, control, format, source_x, source_y, parameter, outside && over == 1u);
        if !tile.valid {
            return no_layer();
        }
    }
    let dot = color(
        format,
        tile.base,
        tile.pixel,
        (word(select(0xE6u, 0xE4u, rbg1)) & 7u) * 256u,
        tile.palette,
        (word(0x20u) & (0x100u << id)) != 0u,
    );
    if !dot.valid {
        return no_layer();
    }
    var layer = scroll_layer(id, format, dot, tile.special);
    if layer.valid {
        if mode == 2u || (word(0x20u) & 0x20u) != 0u {
            layer.coefficient_color = ca.line_color;
        } else {
            layer.coefficient_color = used.line_color;
        }
    }
    return layer;
}

fn offset(rgb: vec3<u32>, id: u32) -> vec3<u32> {
    if (word(0x110u) & (1u << id)) == 0u {
        return rgb;
    }
    let base = select(0x11Au, 0x114u, (word(0x112u) & (1u << id)) == 0u);
    let delta = vec3<i32>(
        signed(word(base), 9u),
        signed(word(base + 2u), 9u),
        signed(word(base + 4u), 9u),
    );
    return vec3<u32>(clamp(vec3<i32>(rgb) + delta, vec3<i32>(0), vec3<i32>(255)));
}

fn extended_enabled(layer: Layer) -> bool {
    return layer.id != 5u && (word(0xECu) & (1u << select(layer.id, 5u, layer.id == 7u))) != 0u;
}

fn compose(x: u32, y: u32) -> vec3<u32> {
    let back_color = extra(BACK_AND_LINE) >> 16u;
    if (word(0u) & 0x8000u) == 0u {
        if (word(0u) & 0x100u) == 0u {
            return vec3<u32>(0u);
        }
        return rgb555(back_color);
    }
    let masked = sprite_window(x);
    let sprites = sprite(x, y);
    let back = Layer(true, rgb555(back_color), 0u, (word(0x10Eu) >> 8u) & 31u, false, 5u, 0u, false);
    var images = array<Layer, 4>(back, back, back, back);
    for (var source = 0u; source < 7u; source++) {
        var layer: Layer;
        switch source {
            case 0u, 1u, 2u, 3u { layer = background(3u - source, x, y, masked); }
            case 4u { layer = rotation_screen(true, x, y, masked); }
            case 5u { layer = rotation_screen(false, x, y, masked); }
            default { layer = sprites.layer; }
        }
        if !layer.valid {
            continue;
        }
        for (var i = 0u; i < 4u; i++) {
            if layer.priority >= images[i].priority {
                let lower = images[i];
                images[i] = layer;
                layer = lower;
            }
        }
    }
    let top = images[0];
    var second = images[1];
    var third = images[2];
    var fourth = images[3];
    let line_bit = select(top.id, 5u, top.id == 6u);
    let inserted = top.id != 5u && (word(0xE8u) & (1u << line_bit)) != 0u;
    if inserted {
        var index = extra(BACK_AND_LINE) & 0x7FFu;
        if (top.coefficient_color & 0x10000u) != 0u {
            index = (index & 0x780u) | (top.coefficient_color & 0xFFFFu);
        }
        fourth = third;
        third = second;
        second = Layer(true, palette(index), 0u, word(0x10Eu) & 31u, false, 7u, 0u, true);
    }
    let calculate = top.calculate && !window(word(0xD6u) >> 8u, x, y, masked);
    if calculate && (word(0xECu) & 0x400u) != 0u {
        let mode0 = (word(0xEu) & 0x3000u) == 0u;
        var weights = vec3<u32>(2u, 2u, 0u);
        if !extended_enabled(second) || (!mode0 && third.palette) {
            weights = vec3<u32>(4u, 0u, 0u);
        } else if inserted && extended_enabled(third) && (mode0 || !fourth.palette) {
            weights = vec3<u32>(2u, 1u, 1u);
        }
        second.rgb = (second.rgb * weights.x + third.rgb * weights.y + fourth.rgb * weights.z)
            >> vec3<u32>(2u);
    }
    let ratio = select(top.ratio, second.ratio, (word(0xECu) & 0x200u) != 0u);
    let shade = (sprites.shade_sprite && top.id == 6u)
        || (sprites.shadow && sprites.shadow_priority >= top.priority
            && (word(0xE2u) & (1u << top.id)) != 0u);
    var rgb = top.rgb;
    if calculate {
        if (word(0xECu) & 0x100u) != 0u {
            rgb = min(rgb + second.rgb, vec3<u32>(255u));
        } else {
            rgb = (rgb * (31u - ratio) + second.rgb * (ratio + 1u)) >> vec3<u32>(5u);
        }
    }
    rgb = offset(rgb, top.id);
    if shade {
        rgb = rgb >> vec3<u32>(1u);
    }
    return rgb;
}

@fragment
fn field(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let x = u32(position.x);
    let y = u32(position.y);
    let entry = rows[y];
    if (entry & 3u) == 0u || ((entry >> 2u) & 0x3FFu) != target_band.band {
        discard;
    }
    if (entry & 3u) == 2u {
        return textureLoad(pixels, vec2<u32>(x, y), 0);
    }
    record = ((entry >> 12u) & 0x3FFu) * RECORD_WORDS;
    row = entry >> 22u;
    // A quarter step keeps each level exact under either rounding.
    return vec4<f32>((vec3<f32>(compose(x, y)) + 0.25) / 255.0, 1.0);
}
