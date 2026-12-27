// Presentation of a composed frame: the interlace step of
// `src/deinterlace.rs` in the same integers, then the copy or the
// television filter that puts the result on a surface.

struct Weave {
    // 0: no interlace step. 1 and 2: the last field wrote the even or the
    // odd rows, and the frame before is the reference for what moved.
    fresh: u32,
}
struct Screen {
    // Luma blend, chroma blend, largest beam and mask attenuation.
    preset: vec4<f32>,
    size: vec2<f32>,
}

@group(0) @binding(0) var<uniform> weave: Weave;
@group(0) @binding(1) var current: texture_2d<f32>;
@group(0) @binding(2) var previous: texture_2d<f32>;

@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var shown: texture_2d<f32>;
@group(0) @binding(2) var smooth_dots: sampler;

const STILL = 4u;
const FADE = 20u;

@vertex
fn cover(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(2.0 * corner - 1.0, 0.0, 1.0);
}

fn levels(image: texture_2d<f32>, x: u32, y: u32) -> vec4<u32> {
    return vec4<u32>(textureLoad(image, vec2<u32>(x, y), 0) * 255.0 + 0.5);
}
fn distance3(a: vec3<u32>, b: vec3<u32>) -> u32 {
    let d = max(a, b) - min(a, b);
    return max(d.x, max(d.y, d.z));
}
// A quarter step keeps each level exact under either rounding.
fn exact(dot: vec4<u32>) -> vec4<f32> {
    return (vec4<f32>(dot) + 0.25) / 255.0;
}

@fragment
fn develop(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let x = u32(position.x);
    let y = u32(position.y);
    var old = levels(current, x, y);
    if weave.fresh != 0u && (y & 1u) == (weave.fresh & 1u) {
        let height = textureDimensions(current).y;
        let above = select(y - 1u, 1u, y == 0u);
        let below = select(y + 1u, y - 1u, y + 1u == height);
        let a = levels(current, x, above).rgb;
        let b = levels(current, x, below).rgb;
        let moved = max(
            distance3(a, levels(previous, x, above).rgb),
            distance3(b, levels(previous, x, below).rgb),
        );
        let weight = min(max(moved, STILL) - STILL, FADE);
        let within = min(max(old.rgb, min(a, b)), max(a, b));
        old = vec4<u32>((old.rgb * (FADE - weight) + within * weight + FADE / 2u) / FADE, old.a);
    }
    return exact(old);
}

// The developed frame dot for dot, for a surface of the frame's size.
@fragment
fn clean(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(exact(levels(shown, u32(position.x), u32(position.y))).rgb, 1.0);
}

// Three horizontal taps approximate different luma and chroma bandwidths,
// with a source-line beam and an output-pixel mask (`web/crt-display.js`).
@fragment
fn television(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(shown));
    let uv = position.xy / screen.size;
    let scale = screen.size / size;
    let line = uv.y * size.y;
    let point = vec2<f32>(uv.x, (floor(line) + 0.5) / size.y);
    // Widen the blend in high-resolution modes. Linear filtering at 1.5
    // dots mixes both phases of one-pixel dithering.
    let tap = vec2<f32>(select(1.0, 1.5, size.x >= 640.0) / size.x, 0.0);
    let center = textureSampleLevel(shown, smooth_dots, point, 0.0).rgb;
    let adjacent = 0.5 * (textureSampleLevel(shown, smooth_dots, point - tap, 0.0).rgb
        + textureSampleLevel(shown, smooth_dots, point + tap, 0.0).rgb);
    let delta = adjacent - center;
    let luma = dot(delta, vec3<f32>(0.299, 0.587, 0.114));
    var signal = clamp(
        center + screen.preset.y * delta + (screen.preset.x - screen.preset.y) * luma,
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    // Double-density interlace and 480-line modes already have closely
    // spaced rows: no beam modulation there.
    var beam = 0.0;
    if size.y < 448.0 {
        beam = screen.preset.z * smoothstep(1.75, 3.5, scale.y);
    }
    signal *= 1.0 - beam * abs(2.0 * fract(line) - 1.0);
    if scale.x > 3.0 {
        let strength = screen.preset.w * smoothstep(3.0, 5.0, scale.x);
        let stripe = floor(position.x) % 3.0;
        let other = min(abs(vec3<f32>(0.0, 1.0, 2.0) - stripe), vec3<f32>(1.0));
        signal *= 1.0 - strength * other;
    }
    return vec4<f32>(signal, 1.0);
}
