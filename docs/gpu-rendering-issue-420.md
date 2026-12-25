# Retaining VDP2 output across WebGPU submissions

[Issue #420](https://github.com/takahirox/saturn-rust/issues/420) · Related to #138 and #288.

**Reject this implementation.** The GPU image survives across fields and
unchanged images need no new submission. The stress case gains substantial
headroom. Even eight changed lines, however, incur a full image handoff.
The cost exceeds software recomposition on the retained moving-sprite
workload. Mixed progressive and double-density playback regresses.
The pinned Chromium shell also crashes with GPU images and CRT enabled.
Keep the production software renderer and its existing retention policy.
There is no deployment change, backend selector or new accuracy claim.

## Player results

Averages of the two run summaries in each arm on Chrome 159. Latencies
are means of per-window p50 / p95 / p99 in ms. Individual windows,
including outliers, are in the [CSV](../experiments/issue-420/results.csv).

| S-video CRT unless indicated | Fields/s software / GPU | Software latency | Candidate latency |
| --- | ---: | ---: | ---: |
| Unpaced early Prism | 520.2 / 1462.3 | 3.70 / 4.05 / 5.10 | 0.95 / 1.30 / 1.70 |
| Unpaced cached Prism | 1263.0 / 1208.9 | 1.00 / 1.15 / 1.75 | 1.10 / 1.30 / 1.70 |
| Unpaced cached sparse | 1176.3 / 1249.1 | 1.30 / 1.95 / 3.35 | 1.45 / 1.90 / 2.60 |
| Unpaced stress | 492.4 / 1163.2 | 3.95 / 4.35 / 5.30 | 1.60 / 2.30 / 2.50 |
| Unpaced mixed | 510.9 / 423.0 | 3.95 / 4.90 / 5.60 | 4.70 / 5.80 / 5.95 |
| 1× steady Prism | 59.8 / 59.8 | 1.05 / 1.65 / 2.75 | 1.10 / 1.60 / 2.25 |
| 1× steady sparse | 59.8 / 59.8 | 1.60 / 3.05 / 5.05 | 2.30 / 4.25 / 7.70 |
| 1× steady stress | 59.8 / 59.8 | 3.65 / 5.20 / 6.65 | 2.25 / 3.60 / 6.00 |
| 1× mixed | 58.9 / 59.0 | 3.05 / 3.95 / 4.15 | 3.35 / 4.80 / 5.10 |
| 1× Clean Prism | 59.9 / 59.8 | 1.45 / 2.55 / 5.20 | 1.25 / 1.75 / 2.45 |
| 1× Clean sparse | 59.8 / 59.8 | 1.30 / 1.80 / 2.30 | 2.20 / 3.35 / 5.10 |
| 1× Clean stress | 58.5 / 58.5 | 4.00 / 5.70 / 7.80 | 2.30 / 3.55 / 5.60 |

On the steady sprite workload the CPU saves 0.17 ms of replay but the
queue alone costs 0.87 ms per field. Both software medians were 1.6 ms.
GPU medians were 2.6 and 2.0 ms. The regression survives removing CRT.
One changed Saturn sprite can invalidate just eight rows, yet the page
needs the complete new display image. Dispatching fewer lines does little
to shorten this serial handoff. In contrast, steady stress saves 2.32 ms
of replay and spends 0.77 ms waiting. The timed SH-2 stress control also
gains headroom in both orders.

In mixed mode just 36 of 144 fields reached the GPU in each run.
Progressive captures can require materialization when a field changes
mode. Prior-field rows matter to double density and the presenter.
Mean replay was essentially unchanged at 1.84 versus 1.83 ms paced,
with output rising from 0.08 to 0.29 ms. Gaps over 20 ms rose from
one per software window to 13 and seven. Video Worker Wasm capacity
rose from 14,548,992 bytes to 15,532,032 and 15,138,816. The mixed
throughput and pacing cost matters even when average playback is capped.

The rebuilt #409 control dispatched on every field and still managed
1,333–1,413 fields/s on cached Prism and 1,246–1,324 on stress.
The new path removes the former's queue wait but adds row management,
a separate texture and a copy on changes. There is no consistent
throughput win over #409. Those two descriptive runs per legacy workload were
outside the main A/B sequence.

Across 62 candidate windows, 7,200 of 11,016 fields used the GPU image
(2,548 full, 2,040 partial, 2,612 reused). The remaining 3,816 used
software. The 62 main windows covered the same 11,016 fields. There
were no dropped Worklet frames. Underflow counters reached 6,788 sample
frames in one software window and 6,130 in one candidate window. Median
navigation-to-ready time was 231 versus 241 ms, and median play-to-image
time was 114 versus 107 ms. Startup varied substantially. In particular,
Ready took up to 1.12 seconds. These runs cannot establish startup parity.

### Controls and costs

The early Prism result reflects the period before software starts
retaining lines. The cached comparisons change the conclusion. In a later
Chrome repeat, cached Prism went from 1,009 to 1,050 fields/s, sparse
from 1,008 to 822, stress from 351 to 764 and mixed from 387 to 308.
The host was shared and the native test suite was running during some
windows. Large differences between batches and only two samples per arm
limit small effects. Compare within a counterbalanced group. The
direction of the sparse throughput result varies, and the mixed loss
and full-redraw gain persist.

Hardware Lab and the runtime loop never used GPU composition. The first
capacity comparison had a slower Lab candidate, but the later repeat
reversed the sign. Four 720-field Lab runs with Sound and video workers,
CD audio and CRT averaged 59.5 fields/s in both arms. Median / p95 / p99
latencies were 4.00 / 5.45 / 7.05 versus 3.95 / 5.65 / 7.25 ms.
Mean underflow counts were 553 versus 948 sample frames. Neither
fallback control establishes an improvement.

The 4× slowdown reduced stress to 55.3 versus 55.6 fields/s even as
median latency fell from 30.6 to 24.8 ms. Sparse rose from 5.10 to
6.25 ms and unchanged Prism from 4.55 to 4.65 ms. The GPU still pays
the CPU cost of validating every row. Lower data traffic on equality
could reduce power, while timer waits, extra memory, image copies and
GPU activity on partial fields could increase it. No energy or thermal
measurements, mobile hardware, second physical adapter or retail media
were available. These desktop results cannot predict battery life.

Chrome's normal three-second checkpoint falls inside the early paced
window. An explicit checkpoint probe captured gaps of 74.7 and 69.1 ms
during software saves versus 97 and 236 ms during candidate saves.
A separate 236.2 ms software stall fell outside the checkpoint. Saving
materializes retained rows and the next GPU presentation repopulates
the image. Both candidate Prism windows had one full refresh and 143
reuses. This is a real recovery cost. The variable stalls and underflows
do not isolate a causal audio regression.

### Second browser

The pinned Chromium 145.0.7632.6 headless shell exposed the same non-fallback
Apple Metal adapter. A second timing batch stalled on the first WebGPU
Prism attempt. A retry with Playwright logging showed page evaluation
failure. An explicit crash listener then caught a page crash. The
[isolated compatibility probes](../experiments/issue-420/compatibility.mjs)
start a fresh browser per case and count only completed 144-field windows
after 340 warmup fields as passes. See the
[per-attempt outcomes](../experiments/issue-420/compatibility.csv).

Both CRT Prism attempts crashed with each prototype. The retained build
also crashed with sparse and stress CRT, while Clean Prism and main
software CRT passed both times. Hardware Lab fallback and simulated
adapter unavailability also passed twice each. This points to the shared bitmap and
WebGL presentation path. It does not establish which implementation
layer failed. A page crash precludes in-page software recovery. No
throughput or latency is attributed to an incomplete comparison, and the
runtime cannot be recommended even if the latency cost were eliminated.

## What is retained

The experiment extends [#409](gpu-rendering-issue-409.md) on main
`4306fc338a8ac1a0f6f7decf3b982677d777b813`. Its
[patch](../experiments/issue-420/retention.patch) applies **after** the
archived #409 patch. The baseline tree is
`78a0ea3602995f1d67abff84e9da0214270310a2` in both main and the assigned
checkpoint. Everything experimental stays outside the static player.

* At HBlank the ordered Rust replay renderer samples the front surface after
  any frame change and before erase. The same relaxed, live-memory,
  progressive 320×224 RGB555 bitmap restrictions as #409 apply. Eligibility
  is checked again on every row. Two unobscured trailing dots still run
  through software to reproduce the final display reads and beam history.
* Row equality requires identical PAL mode, all registers, the complete
  line-table latch, 640 visible VDP1 bytes and 640 NBG0 bytes. This refines
  [software invalidation](runtime-performance.md#reuse-unchanged-vdp2-scanlines-in-relaxed-video-replay)
  for one restricted fetch pattern. Zero base, unit step, no scroll or
  mosaic and a fixed pitch prove the bitmap footprint. A write elsewhere
  can still change a table latch. Direct RGB and the absence of inserted
  palette layers exclude CRAM dependencies. Palette sprites, scrolling,
  tiles, rotation, slot fetches, split lines, density/size transitions and
  effects outside the shader's window, priority and blend subset use
  software. No dirty-count threshold, guest identity or cost model selects
  a backend.
* An immutable shared row is also the identity of the corresponding
  composed result. Scanning, completed and last exported rows can differ.
  Exact equality reuses the allocation. Keeping the last export alive makes
  pointer comparison safe across skipped observations. Mid-field reads
  include the previous field below the beam. Explicit reads, save, mixed
  fields and failed GPU work resolve pending historical rows synchronously
  through the original compositor. The cache is excluded from serialization.
* The packet contains one tag plus 1,576 bytes per changed line (destination
  index and #409's raw inputs). One write and one dispatch of 20 × dirty
  workgroups of 16 × 1 threads scatter into a persistent 320×224 texture.
  Each changed image costs a full 286,720-byte GPU copy to the presentation
  canvas, a queue and validation wait and a bitmap transfer. The canvas
  backing is consumed by transfer. It is never the retained texture.
  The input buffer is 353,024 bytes, in addition to that texture, canvas,
  queued images, CRT texture and CPU row storage. Browser and driver copies
  and allocation padding are unobserved.
* On equality there is no source packet beyond the tag, upload, compute,
  canvas copy, queue wait or new bitmap. The page draws its previous bitmap
  and the CRT redraws with the same texture. The two-credit audio/image
  join still accounts for every field. Reuse requires contiguous fields,
  ordered sequence, matching epoch, dimensions and a live bitmap. Only
  the page holds the transferred image. Replacement, stale delivery and
  shutdown release it. The worker forces a full export across discontinuities,
  including a renderer swap. Adapter failure keeps software active. Loss
  or a failed bitmap handoff disables GPU work and sends software pixels
  on the same port. A broken message channel is still a player error.

## Reproduction

The [SHA-256 manifest](../experiments/issue-420/SHA256SUMS) covers all
three measured Wasm and JS packages, both patches, harnesses and guests.
The host was macOS 27.2.1 (26B131), arm64 Apple M4 Max, Rust 1.100.1,
wasm-bindgen 0.2.129, Binaryen 127, Node 26.12.1 and Playwright 1.58.2.
Headless Chrome 159.0.8154.113 reported Apple metal-3, non-fallback,
BGRA8 storage and ANGLE Metal on the M4 Max.

Use a fresh checkout with the [repository tools](setup.md), system Chrome
and the pinned Playwright headless shell. Run from the root. The build
script prepares two local source trees under `target/420`. It builds the
unchanged software package at `target/409/pkg`, then #409 and #420 separately
with identical flags and the same checked-in profile. The experimental
builds target the SIMD and tail-call capable browser only. All three
reported stale profile counts for the same three emulator exports (audio
samples, cue mounting and Sound Worker field eligibility). The separate
ordinary web build on this compiler skips PGO.

```sh
export PATH="$(rustup run stable rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
npm ci --ignore-scripts
npx playwright install chromium --only-shell
sh experiments/issue-420/build.sh
node experiments/issue-420/ownership.mjs
node experiments/issue-420/differential.mjs
node experiments/issue-420/run.mjs verify
node experiments/issue-420/run.mjs capacity cached timed legacy paced steady clean slow
node experiments/issue-420/run.mjs repeat checkpoint long
node experiments/issue-420/compatibility.mjs > target/420/compat.csv
python3 experiments/issue-420/results.py > target/420/windows.csv
```

The [runner](../experiments/issue-420/run.mjs) uses fresh pages and a
loopback server. The two packages share player measurement hooks, including
frame timestamps and a Wasm busy-time sampler. A (`off`) is main Wasm with
no resident renderer. B (`on`) requests WebGPU unconditionally. Each group
runs A/B then B/A. The separate `legacy` rows use #409's original worker and
Wasm for context. No performance run uses an oracle. In all cases every
field must be presented, in sequence and with at most two pending images.
The benchmark server serves runtime dependencies only. Nonessential static
requests including service worker registration can return 404. No external
or write request is permitted.

The [guest generator](../experiments/issue-420/guest.py) reuses #409's MIT
Prism Courier variants. Stress changes word zero, which also feeds the
latched back color. Mixed changes priority and alternates double density
and progressive modes. Sparse moves the eight-row sprite horizontally in
guest code each field. Cycle varies the window, blend ratio, scroll,
VRAM, palette and sprite position between held intervals. The original
Prism disc has no host input during measurement. Hardware Lab runs with
its audio track. The low-video control is the original runtime loop.
Neither the clocks nor the sound program are reduced. Fixed fields and
settings match within each group. Paced playback can flush the journal
at different host yields, so transport chunk counts and framing bytes
vary. Use the paired state and PCM tests for equality checks.

### Reading the measurements

[One CSV row per window](../experiments/issue-420/results.csv) preserves
the order index, warmup, field count and separate repeats. The
[reducer](../experiments/issue-420/results.py) checks the Wasm and glue
hashes against the frozen packages. Times are milliseconds.

* Capacity, cached, timed, repeat and legacy run fixed work unpaced with
  the same enlarged finite audio queue on both sides. They measure
  headroom. Only timed selects the player's timed SH-2 setting. All
  other comparisons use default CPU settings. The 80-field warmup
  precedes software's 256-field row admission. A 340-field warmup also
  measures the software renderer with its row cache active.
* Paced, steady, clean, slow, checkpoint and long use the normal 1×
  AudioWorklet and production ring. Clean uses the unfiltered display.
  Other groups use S-video CRT. Slow combines 4× page throttling and
  synthetic Worker delay proportional to Wasm time. It cannot simulate
  mobile memory bandwidth, battery or thermals.
* `fieldMs` spans machine advance through PCM extraction. `latency`
  extends from that start through presentation callback return, including
  audio admission and scheduling delays after field start. It excludes physical
  display scanout. Gap is between successive presentations. Suffixes
  50, 95 and 99 denote nearest-rank percentiles. Ready is navigation to
  Ready. First is play request to first image. Busy fractions sample
  outer Wasm calls every 200 ms and can be absent or noisy for short
  windows. Worker bytes are sampled Wasm capacities. They exclude browser,
  JS and GPU memory.
* Full, partial and reuse count fields. Dirty and retained count lines.
  Capture counts packed row payload excluding the tag. Upload counts
  queue bytes. Copies count whole-texture copies. Transfers count bitmaps.
  Worker frame bytes count software pixel packets. Uploads and uploadBytes
  refer separately to WebGL calls and typed-array bytes. Bitmap imports
  have no typed-array length. Blank legacy counters were unavailable.
  Replay, output, pack, submit, uploadMs, wait, bitmap, pass, map and read
  without percentile suffixes are means per field. Timestamp query
  measurements are confined to the separate `time` runs. Wait includes
  validation, device execution, texture copy and host notification.
  Audio counters are Worklet deltas and may straddle a reporting interval.

## Correctness evidence

The [paired Wasm check](../experiments/issue-420/differential.mjs) ran
686 fields. Both machines booted twice per guest with alternating advance
order. Every field matched in framebuffer and presentation bytes, PCM,
peripheral clocks, SH-2 master/slave, special and sound registers and video
boundary. Every ninth iteration starting at index four included serialized
board and video comparison and restore. Of 128 fields per disc, capture
was eligible for 118 each on Prism, stress and sparse, 62 on cycle and
30 on mixed. The remaining 46 fields used clocked rotation-fetch-tile,
rotation-fetch-rbg1, sprite-interlace, sprite-rotation16 and tiles with
zero captures. This checks synchronous materialization independently
of WebGPU.

Chrome's oracle feeds the same ordered chunks to a second software
renderer. It compares all bytes of new images before transfer and the
actual player Canvas on every presentation including reuse. Every eleventh
presentation also compares the CRT drawing buffer with another instance
of the CRT shader fed software RGBA bytes. Every seventh field adds a
4 ms worker delay. Every 23rd compares serialized video and restores
both renderers, checks preview and discards deinterlacer history. After
pause, the seven oracle sequences resize the viewport and advance eight
more fields with a right-button press and release. The
[ownership test](../experiments/issue-420/ownership.mjs) separately passed
all 16 audio/frame delivery permutations over four fields with held audio
credit, then rejected an old-epoch reuse and verified close behavior.

| 64 measured fields per oracle | Full | Partial | Reuse | Software |
| --- | ---: | ---: | ---: | ---: |
| Prism | 3 | 0 | 61 | 0 |
| Moving sprite | 3 | 61 | 0 | 0 |
| Stress | 64 | 0 | 0 | 0 |
| Mixed | 16 | 0 | 0 | 48 |
| Cycle | 17 | 8 | 7 | 32 |
| Hardware Lab | 0 | 0 | 0 | 64 |
| Loop | 0 | 0 | 0 | 64 |

Three additional stress sequences forced a null adapter, device destruction
after submit or an exception before bitmap transfer. Each compared the
transition during warmup and all 64 measured software frames. All ten
comparison windows passed six CRT readbacks each. Separate tests of the
real queue with timestamp queries measured the following costs.

| 64 fields | Dirty / retained lines per field | Capture and upload bytes each per field | Compute ms | Queue wait ms |
| --- | ---: | ---: | ---: | ---: |
| Sparse | 8 / 216 | 12,608 | 0.013 | 0.608 |
| Stress | 224 / 0 | 353,024 | 0.048 | 0.627 |

Both sent 64 dispatches, 64 full texture copies, 64 waits and 64 bitmaps.
In the two 144-field cached Prism runs, all 64,512 rows were retained.
Capture payload, queue writes, dispatches, copies, waits, bitmap transfers
and WebGL uploads were all zero. The CPU still validates each row, compares
source bytes, maintains Rust's scanning and completed buffers and crosses
the Wasm boundary. The two cached windows averaged 0.312 ms of replay
versus 0.252 ms for main. Mean output handling fell from 0.031 to 0.003 ms.

## Local checks

* On main, `sh scripts/check-fixtures.sh`, `cargo fmt --check`,
  `cargo build --locked`, native and wasm32 Clippy with all features and
  warnings denied, and `sh scripts/build-web.sh` passed. The four Node
  files in [setup](setup.md#automated-browser-smoke-test) passed all 37
  tests with `BROWSER_CHANNEL=chrome`.
* In `target/420/candidate`, formatting, native build,
  `cargo clippy --locked --all-targets --all-features -- -D warnings`,
  `cargo clippy --locked --target wasm32-unknown-unknown --all-features -- -D warnings`
  and `cargo test --locked --all-features` passed. The final run had
  1,252 library and 513 integration tests and none ignored. This includes
  direct tests for one-line changes, latch changes, full invalidation,
  preservation below the beam during partial saves and software rejection
  of unsupported inputs. A separate fresh extraction of main with both
  patches applied matched the tested source trees byte for byte.
* The pinned shell was missing initially. Its installer stalled during
  extraction, so I unpacked its downloaded archive locally and selected
  the installation with `PLAYWRIGHT_BROWSERS_PATH`. With the production
  player, `npm run test:browser` passed all 44 scenario groups and timed
  out waiting for the shared UI pacing test to settle. The unchanged
  `npm run test:browser -- --shard=shared` rerun passed all 35 groups.
  These are separate shard passes. The first combined run failed.
* Hosted CI on the submitted revision and normal review remain pending.
  This evidence-only change requires no post-merge player verification.
