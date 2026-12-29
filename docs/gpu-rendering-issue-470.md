# GPU composition through wgpu

Closes #470. Related to #138 and #288.

**Adopt.** The browser player composes VDP2 fields on the graphics adapter
when there is one that passes the start-up checks, and in software
otherwise. The compositor and the interlace step are one crate for Metal,
Vulkan, DirectX 12 and WebGPU, and are compared natively; no native host
presents with them yet, and the television filter runs in the browser only.
The software renderer is unchanged and remains the reference, the owner of
all video state and the fallback.

Twelve earlier evaluations (#280 to [#468](gpu-rendering-issue-468.md))
kept software playback. This one starts from a different division of work,
chosen to remove the reasons they recorded rather than to tune them:

| Recorded obstacle | Here |
| --- | --- |
| Recovery after a lost device replays or re-reads a stream | Nothing to recover: the software renderer owns every byte of state at all times and composes again from its next line |
| Delivery and presentation tied to audio delivery, markers, credits | Presentation is unchanged: the page decides when a field is shown exactly as before; only the pixels stay on the adapter |
| Staging copies and compact streams | One record of 640 bytes a line, the VDP1 front row, and the 512-byte memory pages that changed |
| GPU picture compared with software in a few probes | Byte-identical in every field of nine retail routes natively, in generated scenes on every test run, and in eight scenes on the user's own device before it is used |
| WebGPU-specific JavaScript | Rust on `wgpu`: Metal, Vulkan and DX12 natively, WebGPU in the browser, one WGSL program |
| Renderer chosen by workload | Never. The adapter is accepted or rejected once, at start |

## Division of work

`src/vdp2/capture.rs` adds a capture mode to the software renderer. At each
HBlank a line that the program can compose is *captured* instead of
composed: the registers and line-start latches as 160 words, the VDP1 front
row, and a note of which 512-byte pages of VRAM and color RAM changed since
the last line. Everything else the software renderer does stays: bus
timing, access-cycle validation, line and coefficient table reads, rotation
parameter reads, state for saving.

A line stays in software, and reaches the adapter as a row of pixels, when
it was split by a write in the middle of the line, when the renderer runs
dot-clocked, when gradation or a rotated VDP1 scanout is on, or when the
register state is one the renderer reports as invalid. In the nine retail
routes below between 0 % and 28 % of lines are such rows.

`src/gpu/vdp2.wgsl` repeats the software composition for one dot in
integer arithmetic: palette modes, windows with line windows and the sprite
window, sixteen sprite types, cell and bitmap screens with zoom, line and
vertical cell scroll and mosaic, access masks, both rotation screens with
per-line and per-dot coefficients (64-bit products are carried in two
words), priorities, line colour insertion, extended colour calculation,
ratios, colour offsets and shadow. `src/gpu.rs` uploads a field and draws
it: memory that changes in the middle of a field splits it into bands,
each drawn after its pages are copied.

`Screen` in the same file ports the deinterlacer and the three television
filters of `web/crt-display.js` to WGSL and draws to a surface.

## In the browser

The video Worker already replays the video stream into a renderer. It now
also owns a canvas (`OffscreenCanvas`) and a `VideoDisplay`
(`src/gpu/web.rs`). The emulation thread is untouched.

1. While the game already plays in software, the Worker requests an
   adapter, compiles the program, composes eight generated scenes both
   ways and compares them byte for byte, then times the adapter on those
   scenes: the fields after each scene's first, which brings all of
   memory. A fallback (CPU) adapter, a difference, or a rate at which a
   704×480 picture would take more than 12 ms rejects the adapter for the
   session, with the reason in `gpuDisplay.reason`. The M4 Max takes
   0.18 ms in Chromium.
2. At the next field boundary the renderer switches capture on. From then
   on a playing field reaches the page as a frame identity with a slot
   number and no pixels; the page, at the moment it would have drawn the
   pixels, tells the Worker which slot to show.
3. A stepped field, a paused player, a capture and a saved state read the
   adapter's frame back, so the page's own canvas, screenshots and saved
   states hold exactly the dots that were shown.
4. A lost device or a validation error ends the display: capture goes off
   and the software renderer composes from its next line. At most two
   pictures are stale. A second later the Worker asks for a device again
   and verifies it like the first, twice at most in a session.
5. An adapter that stays more than four fields behind for sixty fields in
   a row ends the display for the session. This is a failure, taken once,
   not a choice of renderer by load.

`?video=software` keeps the software renderer. So does a browser without
WebGPU, without an adapter, or one that cannot transfer the canvas to a
Worker.

The canvas passes two hand-overs, from the page to the Playback Worker and
from there to the Video Worker it created, each in a message of its own
ahead of the presentation port (#481). Firefox (146, with WebGPU) takes the
first and refuses the second with `NotSupportedError`: it does not let a
Worker transfer an element's `OffscreenCanvas` onward, to the Worker it
created or back to the page. The refused message has by then detached the
transferables listed before the canvas, here the port. While canvas and
port travelled together, the fallback posted a detached port, failed with
`DataCloneError: The object could not be cloned`, and the player did not
start in that browser at all. `scripts/gpu-display.mjs` refuses the
transfer in Chromium the same way at each hand-over. Refused at the second,
the player starts, reports the display unavailable with the browser's
reason and shows the software renderer's pictures through a whole session;
refused at the first, it starts and reports the same. With canvas and port
in one message again the page never becomes ready. Playwright's Firefox 146
build starts the player with this change and did not before; a released
Firefox was not tried.

The independent review of #481 measured that Firefox does accept the
canvas from the page over the presentation port, straight to the Video
Worker, and that the renderer's device request then fails there
(`requestDevice: Limit 'maxStorageBuffersInVertexStage' not recognized`).
A single direct hand-over would therefore not give Firefox the display
today; it is left as it is.

## Evidence

### The same pictures

All on an Apple M4 Max (Metal). "Identical" is equality of every byte of
every compared frame.

| Check | Result |
| --- | --- |
| Nine retail routes, local media, every field (62,300 fields; Fighting Vipers, Virtua Fighter 2 menu and fight, Panzer Dragoon movie and flight, Shining Force III, Code R, Chaos Seed, Machi) | identical |
| Presentation of every field of those routes, deinterlaced where the picture is interlaced | identical |
| Generated scenes, seeds 0 to 6,000 once, 0 to 400 on every `cargo test` | identical; 400 scenes cover 304,084 composed lines, 14,007 software rows, 243 interlaced presentations, 100 hand-overs in mid-session, 100 returns to software and 49 fields left unpresented |
| One-line mutations of the program (28) | 22 detected by 400 scenes, 26 by 1,600; see limits |
| Registers the software renderer tolerates or refuses (a reserved colour count on a screen that is off or under a dark display; a reserved plane size) | the capture tolerates and reports the same, without a device |
| Blend ratio off by one; deinterlacer threshold off by one | both detected |
| Browser, Chromium with an adapter: stepped fields, a saved and reloaded state, three TV modes including 704×480 interlaced, playing, resting, after a lost device and its replacement, after an adapter that fell behind | identical to a `?video=software` session (`scripts/gpu-display.mjs`, in the `crtDisplay` group) |
| CI, Mesa's software Vulkan adapter, 120 generated scenes | identical |
| Browser, clean filter: the Worker's canvas sampled at the centre of every dot | identical to the picture |

The retail routes cannot be redistributed; `examples/gpu_compare.rs`
repeats the comparison for any local disc.

### Time

Browser player, production build, headless Chrome 159 with the adapter,
the same build with and without `?video=software`, both running at the same
time, 4 × 10 s after a fixed warm-up of the same input route. "Slowdown"
multiplies the time of every Wasm call in every Worker by busy-waiting.
Latency is from the end of a field's emulation to its presentation.

| Scene | Slowdown | Fields/s | Video Worker busy | Latency p50 / p99 | Interval p95 / p99 |
| --- | --- | --- | --- | --- | --- |
| Fighting Vipers fight, 704×448 | none | 59.9 → 59.9 | 50.7 % → 3.3 % | 7.9 / 9.6 → 0.1 / 0.7 ms | 18.1 / 19.0 → 19.1 / 20.5 ms |
| | 7× | 15.6 → 15.9 | 92.8 % → 6.3 % | 5.3 / 73.6 → 1.9 / 3.7 ms | 69.2 / 72.2 → 69.3 / 71.3 ms |
| Virtua Fighter 2, 704×448 | none | 59.9 → 59.9 | 56.7 % → 3.8 % | 8.8 / 11.5 → 0.2 / 1.0 ms | 18.4 / 20.4 → 19.3 / 20.9 ms |
| | 5.5× | 20.0 → 20.3 | 98.3 % → 7.3 % | 47.5 / 56.5 → 1.0 / 3.7 ms | 53.4 / 55.6 → 58.6 / 62.4 ms |
| Panzer Dragoon flight, 352×224 | none | 59.8 → 59.7 | 30.2 % → 2.3 % | 4.8 / 5.9 → 0.4 / 0.6 ms | 20.8 / 22.5 → 21.3 / 23.7 ms |
| | 5.5× | 33.9 → 42.6 | 92.7 % → 8.4 % | 39.5 / 45.1 → 2.5 / 24.8 ms | 38.8 / 48.6 → 44.4 / 54.4 ms |
| BIOS screen without a disc, 320×224 | none | 59.8 → 59.8 | 0.5 % → 2.1 % | 0.1 / 0.3 → 0.2 / 0.5 ms | 19.6 / 21.1 → 19.9 / 21.4 ms |
| | 5.5× | 59.7 → 59.7 | 2.3 % → 10.3 % | 0.5 / 2.0 → 0.9 / 3.0 ms | 19.0 / 20.3 → 19.5 / 21.0 ms |

Each cell is software → adapter. The display filter is the player's default
television filter; a Fighting Vipers pair with the clean filter gave the
same picture (35 % → 3 % busy, latency 7.9 → 0.3 ms). No run had an audio
underrun. The Fighting Vipers pair at 5.5× is left out: the software run's
input route diverged from the adapter run's, so the two did not play the
same scene.

Where the software renderer's Worker is the limit (Panzer Dragoon at
5.5×) the field rate rises by a quarter. Where the emulation thread is the
limit the rate is unchanged and the picture arrives 5 to 45 ms earlier.

Native, per field, replaying recorded video streams:

| Route | Software renderer | Capture | Submission | Adapter (throughput) |
| --- | --- | --- | --- | --- |
| Fighting Vipers fight | 4.32 ms | 0.27 ms | 0.14 ms | 0.13 ms |
| Virtua Fighter 2 fight (704×448) | 5.21 ms | 0.28 ms | 0.14 ms | 0.41 ms |
| Virtua Fighter 2 menu | 4.07 ms | 0.22 ms | 0.12 ms | |
| Shining Force III | 4.42 ms | 0.71 ms | 0.13 ms | 0.15 ms |
| Code R | 3.54 ms | 0.27 ms | 0.12 ms | 0.25 ms |
| Panzer Dragoon flight | 3.30 ms | 0.16 ms | 0.11 ms | 0.13 ms |
| Panzer Dragoon movie | 1.86 ms | 0.84 ms | 0.23 ms | 0.30 ms |
| Chaos Seed | 2.49 ms | 1.17 ms | 0.12 ms | 0.11 ms |
| Machi | 0.66 ms | 0.15 ms | 0.07 ms | 0.11 ms |

### Costs and regressions

- **Field intervals are slightly less even.** With the display on, the
  95th percentile of the interval between fields is 0.3 to 1.0 ms longer
  at full speed in every scene above (99th percentile 0.3 to 1.5 ms) and
  up to 6 ms longer under slowdown, with the same mean. No scene gained
  intervals above 33 ms at full speed. The adapter is not what widens
  them: holding the renderer's receipt of each field back by 8 ms, which
  is when the software renderer's arrives, removed about half of the
  difference (95th percentile 19.4 → 19.0 ms, intervals over 20 ms 62 →
  35 in 2,400 fields). The emulation thread's pacing timer wakes more
  evenly when a message reaches it shortly before its deadline, and the
  software renderer shows the same intervals where its own receipt is
  early (the light scene: 19.6 / 21.1 ms). The pacing wait is unchanged
  here.
- **A light scene costs more.** With nothing to compose the software
  renderer retains its rows and spends 0.08 ms a field; capture and
  submission spend about 0.35 ms. Presentation latency in that scene rises
  from 0.1 to 0.2 ms (0.5 to 0.9 ms at 5.5× slowdown). No field interval
  changed beyond noise.
- **Download.** The Wasm module grows from 3.43 to 5.64 MB
  (1.44 MB compressed, from 1.00) and the compatible variant from 2.83
  to 4.11 MB (1.22 MB compressed, from 0.85): the WebGPU backend
  of `wgpu`. The shader compiler is not part of the Wasm build.
- **Dependencies.** `wgpu` 31 with `wasm-bindgen-futures`, `js-sys` and
  `web-sys` in the browser build, behind the `gpu` feature;
  `pollster` for the native test and example. `Cargo.lock` gains 94
  packages. A build without the feature is unchanged.
- **Two implementations of composition.** A change to the software
  compositor must be repeated in the WGSL program. The generated-scene test
  fails for most differences, locally and in CI, not for all: see the
  mutation counts below.
- **The start-up check** takes about 0.2 s of the video Worker while the
  guest already plays in software, with stretches of some 20 to 40 ms.
- **A lost device** shows up to two stale pictures before software
  continues, and software plays for at least a second before a new device
  takes over.
- **Paused pictures under a television filter** are drawn by the existing
  WebGL filter from the read-back frame, playing ones by its WGSL port.
  The two were not compared dot for dot; only the clean picture was.
- **A change of picture size during playback** can keep the picture before
  it for one field more: a frame developed at the old size is not drawn.
- **A long debugger run** without a presented field keeps its captured
  fields (some 230 KB each) until the next one.

## Limits of this evidence

- **No phone.** No Android device was available. Nothing here shows the
  field rate, heat or battery of a Pixel 7-class phone, or that its
  adapter passes the start-up checks. What protects such a device is the
  start-up comparison, the pace limit, the fell-behind rule and the
  fallback; what it stands to gain is the video Worker's share above. A
  phone's adapter may be twenty or more times slower than the one measured
  here, which would leave it under the pace limit by a factor of two or
  three: a guess, not a measurement. #288 stays open.
- **The slowdown is not a phone.** It scales Wasm time on each thread and
  leaves the adapter at desktop speed.
- **Other browsers.** Firefox 146 (Playwright build) refuses the canvas's
  second hand-over (#481, above); the player continues in software there,
  and that path was run. A WebKit 26 build has no `navigator.gpu`: the page
  keeps its canvas and the player starts in software. Neither is verified
  with the display on.
- **CI compares on a software adapter.** The native job installs Mesa's
  software Vulkan driver and requires the generated-scene comparison to
  run (120 scenes). The browser checks on the hosted runners have no
  adapter the player accepts and run in software, which shows that the
  fallback path is intact and nothing more; with an adapter the same
  checks compare the display, as they do locally.
- **Mutations not detected by 400 scenes** are in the rotation multiply,
  line colour coefficient, vertical cell scroll, per-dot coefficient,
  exclusive-framebuffer alternation and line zoom paths; 1,600 scenes
  detect all but the first and the third. The start-up check's eight
  scenes look for an adapter that computes wrongly, not for a program
  that was written wrongly, and detect few such mutations. The retail
  routes are identical too, but that evidence is local.
- **An independent review** found a capture panic on a reserved colour
  count, frames of another renderer read after a load, reset or take-over,
  a scan error that went unreported, a stale slot after a change of size
  and an interlace reference after an unpresented field. Each is corrected
  and has a check here; the generated scenes were widened where the review
  showed them blind (dark display, exclusive framebuffer, 313-line and
  256-line modes, zooms of four and more, rotation tables in sight,
  crowded screens, register writes during a field).
- **Recorded field rates under slowdown** are bounded by the emulation
  thread in most scenes, so they understate what the video Worker's share
  is worth on a device that is limited by total processor work.

## Reproduction

```sh
cargo test --features gpu gpu::probe -- --nocapture       # generated scenes
PROBE_SCENES=0..6000 cargo test --features gpu gpu::probe
cargo run --release --features gpu --example gpu_compare -- BIOS DISC FIELDS
sh scripts/build-web.sh
npm run test:browser -- --group=crtDisplay                 # includes the GPU display
```

In the player, `(await import("./app.js")).gpuDisplay` holds `state`
(`ready`, `unavailable` or `lost`), `reason` and `pace` (milliseconds the
adapter would take for a 704×480 picture of the probe scenes).
