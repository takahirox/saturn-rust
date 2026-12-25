# Field composition on WebGPU

[Issue #409](https://github.com/takahirox/saturn-rust/issues/409) · Related to #138 and #288.

**Keep software rendering in production.** The hardware GPU roughly doubled
uncapped throughput when every bitmap line needed composition. After software
started retaining lines, Prism Courier lost throughput in both pairs and its
median time from field start to presentation rose by 0.9 ms. At normal speed
neither bitmap workload gained sustained presented fields/s. The prototype and
[65 measurement windows](../experiments/issue-409/results.csv) are archived
outside the player. No production or Pages change is proposed.

## Where the CPU spends time

The ordered Video Worker consumes the Machine's owned chunks and presents
through a separate port. Timing each replay call includes the Wasm boundary,
command decoding, framebuffer patches and scanout. In a preliminary Prism
Courier run, median replay fell from 2.1 ms in fields 102–221 to 0.2 ms
in fields 342–461. Those figures are from the initial SIMD build before
Binaryen, with the normal audio queue limiting the rate. The [256-field
retention policy](runtime-performance.md#reuse-unchanged-vdp2-scanlines-in-relaxed-video-replay)
makes the age of the scene important.

For a repeatable case that defeats retention, the [stress guest](../experiments/issue-409/guest.py)
builds a variant of MIT-licensed Prism Courier with the repository assembler.
The SH-2 changes a VRAM word during blanking. It draws alternating transparent
and opaque background dots, enables a rectangular transparency window,
and sets separate calculation ratios for the sprite and NBG0. VDP1 drawing,
pad polling, the SCSP program and guest clocks stay in place. The [original
game](../homebrew/prism-courier/game.s) tests an opaque direct bitmap and moving
sprites. Hardware Lab covers a rotation scene and the CPU loop is a low-video-cost
control.

## What moved

The candidate operates only on complete 320×224 progressive lines in relaxed
replay. The eligibility checks require a unit-step, unscrolled 512×256 RGB555
NBG0 bitmap at base zero, normal 16-bit direct-color or empty sprite dots,
a supported window and effects combination, valid cycle grants and fresh
line latches. The CPU still runs the raster events, applies the front-buffer
change before sampling at HBlank, and erases after sampling. It takes 640
bytes each of bitmap and front-buffer input, 288 register bytes and a padded
latched back word per row. It renders the last two dots normally to retain
the port's two held words and final group, requiring both reads to be
unobscured. No host code classifies guest identity.

A single dispatch of 20×28 workgroups of 16×8 threads reads the raw big-endian
words, tests transparency and window bounds, selects priority (including
sprite wins on ties), expands the winning colors and applies the selected
weighted or additive calculation. The target is an OffscreenCanvas WebGPU
storage texture. The pipeline, canvas and storage buffer persist. Each field
compares complete raw rows against the previous upload and writes contiguous
dirty ranges. This saves queue traffic while still paying for full snapshot
extraction and comparison. Unlike [#280](gpu-rendering-issue-280.md), no
CPU-prepared top and second color arrays are sent to the GPU.

The worker waits for queue completion and validation before transferring
an ImageBitmap. The player still joins ordered image and PCM streams before
drawing to Canvas and supplying the bitmap to the existing WebGL CRT filter.
Presentation credit still limits the producer to two pending fields. The
worker serializes GPU submissions. This deliberately gives up overlap
to make recovery and the observation boundary simple. No normal presentation
maps a pixel buffer or reads Canvas pixels. Browser-internal copies between
WebGPU, Canvas and WebGL are possible. The final benchmark color-count check
reads Canvas once after pausing.

Split lines, palette sprites, tiles, rotation, clocked fetches, interlace,
size transitions and unsupported effects take software. A partially captured
field can be resolved in isolation by the original renderer from historical
source bytes. Explicit framebuffer reads, state saves and previews use this
same synchronous path. The FIFO also orders them after any GPU wait. A
failed device or bitmap transfer disables the candidate and resolves the
current field before sending its software replacement. A missing adapter
leaves the software renderer in charge. The Machine, memory ports, MMIO,
DMA, interrupts, VDP1 command execution and Sound have no GPU dependency.

## Player results

Stock uses the freshly built main Wasm and the same measurement hooks.
A and B share a frozen experimental Wasm image. A leaves capture off. B
requests WebGPU and falls back on unsupported fields. Every group runs
A–B then B–A. Unless indicated, the guest runs in the normal lean relaxed
mode. Fields 81–224 are timed after 80 warmup fields. The cached capacity
case uses 341–484. Each rate below is measured over the exact window and
includes the Canvas draw, S-Video CRT upload and draw, and the audio join.
Across the 26 B performance windows, 2,736 of 3,888 fields dispatched on the
GPU. All 1,152 software fallbacks were on Hardware Lab and the CPU loop.
Verification and timestamp probes are counted separately.

### Uncapped fields/s

| Workload | Stock | A first | B second | B first | A second | B dispatches per run |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Prism Courier | 443.8 | 422.5 | 869.0 | 929.6 | 424.5 | 144 |
| Stress | 392.2 | 420.8 | 884.0 | 753.1 | 407.0 | 144 |
| Hardware Lab | 479.0 | 462.3 | 468.1 | 446.0 | 450.8 | 0 |
| CPU loop | 445.5 | 419.9 | 411.5 | 431.5 | 417.1 | 0 |
| Prism with retention | — | 1,228.7 | 1,126.8 | 1,215.2 | 1,227.6 | 144 |
| Stress with timed CPU | — | 388.5 | 784.3 | 887.2 | 408.4 | 144 |

In these capacity runs the player switches to unpaced after four fields.
Removing the pacing delay alone left the Worklet's 8,192-frame queue
limiting throughput to roughly 60 fields/s. For these finite runs only,
both ends of the PCM transport use a 1,048,576-frame ring (4 MiB stereo
i16). This admits the whole run, retaining actual Sound execution, message
delivery and an active AudioWorklet. The speaker cannot consume the backlog
at emulation speed. Pause clears it outside the window. These numbers
measure capacity. Use the normal queue results below for audible playback.

In stock capacity runs the Video Worker's measured Wasm busy fraction was
high for both bitmap scenes. The [results](../experiments/issue-409/results.csv)
include busy fractions sampled every 200 ms, so short runs can have missing
or noisy values. Relaxed Sound handoffs and returns were observed on the
discs. The loop showed at least 252,662 JIT entries per capacity run.
The disc tests reported no JIT entries. The timed CPU pair retains cache,
bus and pipeline timing in the relaxed scheduler. It also benefits from
the offload. The data cannot establish an active JIT plus active GPU speedup
on the same field.

### Normal 1× playback

These runs keep the stock audio capacity and pacing. The player submits
every field and the Worklet renders continuously. Rates list the two
individual runs for each variant. Latency in ms starts just before the
producer advances the field and ends after the synchronous presentation
callback on the page. It includes queueing, Sound and Video synchronization,
Canvas and CRT submission. It cannot measure physical display scanout.
Triples average the two runs' individual p50/p95/p99 values.

| Workload | A fields/s | B fields/s | A latency | B latency |
| --- | --- | --- | --- | --- |
| Prism | 58.4 / 58.7 | 58.7 / 58.6 | 3.20 / 5.70 / 7.55 | 2.00 / 4.00 / 5.85 |
| Stress | 58.6 / 58.7 | 58.8 / 58.7 | 3.20 / 5.40 / 7.35 | 2.05 / 3.60 / 4.85 |
| Hardware Lab | 58.7 / 58.8 | 58.7 / 58.7 | 3.75 / 6.10 / 7.05 | 3.85 / 6.35 / 7.40 |
| CPU loop | 58.5 / 58.6 | 58.6 / 58.4 | 2.65 / 5.35 / 6.60 | 2.50 / 4.55 / 5.35 |
| Stress, clean Canvas | 58.6 / 58.5 | 58.8 / 58.4 | 3.45 / 6.35 / 7.00 | 2.10 / 3.15 / 4.25 |
| Prism, fields 341–520 | 59.8 / 59.8 | 59.8 / 59.8 | 1.25 / 2.25 / 3.00 | 2.15 / 3.00 / 3.95 |
| Stress, fields 341–520 | 59.8 / 59.8 | 59.9 / 59.8 | 3.90 / 6.35 / 7.60 | 2.20 / 3.20 / 4.95 |

Each early paced run had one gap above 33.4 ms (57.1–72.9 ms). Across the
early S-Video runs p50 gaps were 16.6–16.9 ms, p95 18.7–21.5 and p99
19.7–25.4. There were no gaps over 33.4 ms in the later windows. No
measured window dropped audio. Early paced Worklet underflow deltas ranged
from 0 to 1,578 sample frames. In later Prism runs A had zero underflow
and B had 120 and 66. In later stress runs A had 72 and zero, B 187 and
74. The desktop was concurrently busy, including other builds and tests.
These short windows do not establish that the GPU caused the underflows
or that either path is glitch-free. Startup varied substantially. For
example, early paced S-Video navigation to ready took 118–587 ms and Play
to first field 76–140 ms. There is no reliable startup improvement here.

### Cost of an uncapped field

Mean wall times in ms across the two capacity runs per variant. Replay
includes capture in B. Output includes packing, upload, submission,
synchronization and bitmap acquisition in B, and RGBA extraction in A.
These overlap other workers, so summing the columns does not give player
latency.

| Guest | Replay A → B | Output A → B | B pack | B compare and upload | B submit | B wait | B bitmap |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| Prism | 2.255 → 0.216 | 0.034 → 0.706 | 0.041 | 0.052 | 0.027 | 0.569 | 0.012 |
| Stress | 2.285 → 0.194 | 0.035 → 0.876 | 0.039 | 0.201 | 0.018 | 0.609 | 0.008 |
| Retained Prism | 0.278 → 0.177 | 0.022 → 0.597 | 0.034 | 0.048 | 0.020 | 0.485 | 0.006 |

The intervention saves about 2 ms of combined sampling, selection and
composition work on a fresh field, net of capture. With retention the same
difference is 0.10 ms. A separate 64-field stress run with timestamp queries
measured 0.021 ms mean pass time (p50 zero, p95 0.065536 ms, visibly quantized)
and 0.064 ms per 16-byte timestamp map. The queue wait includes browser
scheduling and completion of the submitted work. Explicit oracle Canvas
readback including the verification draw averaged 0.746 ms on Prism and
0.756 ms on stress. Regular B fields require zero application RGBA readbacks.

Each bitmap case transported one input chunk per uncapped field (415,412
bytes Prism, 415,424 stress). B keeps 352,128-byte scanning and completed
snapshots in addition to the original software buffers. Extraction returns
one snapshot and JS retains the previous one. The persistent GPU storage
buffer is 352,128 bytes. A 320×224 RGBA texture or bitmap has 286,720 bytes
of logical content. Prism uploaded one initial buffer and zero changed bytes
during the measured windows. Stress changed the back word latched on every
row, forcing a complete upload each field (50,706,432 bytes in 144 writes
per window). A instead sent 41,287,680 RGBA bytes to the page and uploaded
that amount to CRT in 144 fields. B sends bitmap handles and still makes
144 CRT texture calls. Browser allocation, hidden copies and driver memory
are unmeasured. The early paced CRT bitmap runs reported Video Worker Wasm memory of
13,041,664 bytes in A and 13,631,488 in B.

The [CSV reducer](../experiments/issue-409/results.py) preserves each run's
warmup, field counts, startup, gap and latency quantiles, stalls, audio
deltas, communication bytes, Worker memory, tier counters and activation.
Times are ms. Stage columns from `read` through `map` are per-field averages
except `restored`, a count. `upload` and `writes` are GPU input totals.
`uploadBytes` counts typed-array CRT uploads. Zero for a bitmap indicates
no JS byte array. An uninstrumented timestamp or readback stage contributes
zero to the corresponding total. The verification rows include extra
oracle work and should be excluded from speed comparisons.

## Adoption decision

The stress result is useful even at 1×. With continuous invalidation the
median presentation latency fell by 1.70 ms in the later window and both
tail quantiles improved. But eligibility alone cannot predict how much
work the software renderer would have skipped. On retained Prism fields
the queue wait alone cost nearly five times the CPU time saved, even with
zero changed rows to upload. Keeping the GPU path enabled would penalize
an ordinary game for a benefit concentrated in forced redraws. Two pairs
on one desktop also give little evidence about sound stability or other
adapters. Reject this policy. A future experiment could use the software
renderer’s actual invalidation history to decide when to capture, and
measure the cost of switching back with a coherent retained image.

## Reproduction

GitHub main was `d4a8996facada3b8ef334ad263c76330f93449cd` at the check.
The assigned checkpoint `da242044c24d7fdc99a5bd641eae9f180d7c49a6`
had the identical tree. The host was a shared Mac16,5, Apple M4 Max,
64 GiB, macOS 27.2.1 (26B131). Headless Chrome 159.0.8154.113 reported
Apple Metal 3, non-fallback, BGRA8 storage, and ANGLE Metal on the M4 Max
for CRT. Node 26.12.1 and Playwright 1.58.2 drove the player. Use Rust
1.100.0 (0ef1bc386), wasm-bindgen 0.2.129 and Binaryen 127 as in
[setup](setup.md). Both tail-call builds emitted stale profile warnings.
Use a disposable checkout of this report, with the same upstream runtime
sources. The patch is for local measurements only.

```sh
npm ci --ignore-scripts
sh scripts/build-web.sh
exp=experiments/issue-409
git apply --unidiff-zero "$exp/source.patch"
python3 "$exp/guest.py"
sh "$exp/build.sh"
node "$exp/differential.mjs"
node "$exp/run.mjs" verify
node "$exp/run.mjs" stock capacity cached timed paced clean
node "$exp/run.mjs" steady
python3 "$exp/results.py" >target/409/results.csv
```

The [patch](../experiments/issue-409/source.patch) contains the Rust capture,
WGSL, presentation changes and player instrumentation. The
[build script](../experiments/issue-409/build.sh) generates only the selected
SIMD/tail-call module with the production profile and optimization flags.
The stock package retains both modules. The [runner](../experiments/issue-409/run.mjs)
uses fresh browser contexts, workers and storage for each run within a Chrome
process. It serves only loopback assets. Neutral inputs, original guests
and the normal two-field limit apply throughout. No private firmware or
game data was used. Mobile, thermal and energy effects were untested.

| SHA-256 | Artifact |
| --- | --- |
| `e544e39d4e085cbb05447823863ee6fb638959a9668d644dee49d1689d062556` | Stock Wasm |
| `e2b79f054c0c9f8022bfeacea2066982ff26486c11662339b97130b4f4e5b988` | Stock glue |
| `cd9624d65cc5e53c276585fbe99c497a08678ff59004985f128379dcd62f026b` | A and B Wasm |
| `e24d40bc2918716dcb874725e16266f1a6a36eec5950bc32ee3719dd2003b3f8` | A and B glue |
| `b37380668a47bbd81eaa414dc9de731342d2091df5113bcc01b3b4f0e0731c13` | WebGPU module |
| `4a4dd6235eb917f3ed4ef33c55934fb8721c6f2302a1b6067102e5d401bacfd5` | Stress ISO |
| `55bf17ecc0c006faf96f73db8779acaaba3fb4e16a002abccaf412073f1c87f4` | Mixed-mode ISO |
| `8427b45677d5fb9b7f401ebc58f6975b689d77c9741745489a3bc660e2d91137` | Prism Courier ISO |
| `398e70e871f8b3ed6db6033bb9c34f08c9cd62dd59f87195cdb81e4ec3433f7e` | Hardware Lab cue |
| `88cef498f85ac02722aea4c70b19488ee2be0db8aa45a4e647659cb800d72d1b` | Hardware Lab ISO |
| `1c86e2d495e7d745dbfe1e4369afa104fb75eae9f042abb61e8fe56d8c67fd1d` | Hardware Lab audio |
| `e73c3f4d116a3caa578ec4bd68cb2f4229df81b2c7ac5a198707a817298235bd` | runtime-loop.hex |
| `5b92e168dbe45f8869b4efafcd6762f1cfc4dd218b4e85b82535936c6f5cd5f6` | source.patch |

## Correctness checks

The [Wasm differential](../experiments/issue-409/differential.mjs) matched
302 fields across seven guests, alternating producer order across two boots
of each guest. It compares the independent
stock build to the experimental one, with raw framebuffer and presentation,
PCM, peripheral clocks, master/slave registers, special and sound registers,
and video boundaries every field. At field indices 4, 13, 22 and so on it
compares serialized board and renderer bytes and restores both machines
and renderers. This checks saved CPU/cache, memory, device, DMA and interrupt
state at sampled boundaries. The GPU capture was active for 118 of 128 fields
each of Prism and stress in lean relaxed mode. The exact scheduler kept
software for 46 fields across rotation-fetch-tile, rotation-fetch-rbg1,
sprite-interlace, sprite-rotation16 and tiles. No attempt was made to
equate relaxed playback with exact timing.

In Chrome an additional software renderer consumed the same ordered chunks
in oracle runs. Every image was compared byte for byte both before transfer
and on the actual player Canvas. Every seventh frame incurred a deliberate
4 ms video delay and every 23rd included a serialized renderer comparison,
reload and preview check. Over the measured 50 fields each, Prism and stress
dispatched 50 times each, Hardware Lab and the loop zero. The mixed guest
switches between progressive and double density, changing priority and
using additive calculation. It dispatched 12 times and presented the other
38 in software. A first probe compared a restored renderer with an unrestored
reference and disagreed on field 70. Restoring both clears presentation-only
history on the same boundary. The corrected comparison passed without
changing the deinterlacer.

Three more stress runs simulated a null adapter, destroyed the device after
submission, or threw at bitmap transfer. Each continued in software for
all 64 measured fields following warmup. The oracle includes the failing
transition during warmup. These tests exercise recovery from a failed image
handoff while the port remains usable. A dead worker or closed message
channel still requires the player's existing error handling.

## Local validation

With the archived patch applied, `cargo fmt --check` and
`cargo check --locked --target wasm32-unknown-unknown --features sound-worker`
passed. `cargo test --locked --lib` passed all 1,249 tests.
`cargo test --locked --all-features` passed 1,763 tests (1,250 library
and 513 integration tests) with none ignored. The two added
tests compare deferred pixels and serialized state after overwriting source
memory, and check rejection of clocked, partial and unsupported rows.
Native Clippy with warnings denied flagged five uses of constant-size
`chunks_exact` or `chunks_exact_mut` in the prototype, including one in a
test. The archive preserves that measured source so the build and results
can be reproduced together.

On the unchanged production sources, the following passed locally.

- `cargo fmt --check`, `cargo build --locked` and `sh scripts/build-web.sh`
- `cargo clippy --locked --all-targets --all-features -- -D warnings`
- `cargo clippy --locked --target wasm32-unknown-unknown --all-features -- -D warnings`
- All 37 [Node checks](setup.md#automated-browser-smoke-test) with
  `BROWSER_CHANNEL=chrome`
- `npm run test:browser` with Playwright's pinned Chromium headless shell
  (35 shared and 44 scenario groups). An initial run with system Chrome
  timed out entering fullscreen. The pinned browser passed those checks.
  The WebGPU measurements above used system Chrome throughout.

The archive applied cleanly to the original sources with
`git apply --check --unidiff-zero experiments/issue-409/source.patch`.
Reducing the 65 local JSON files reproduced the CSV byte for byte.
Hosted CI and review remain separate. This report changes no deployed
runtime and needs no post-merge deployment check.
