# Direct WebGPU presentation and ordered VDP2 replay

[Issue #445](https://github.com/takahirox/saturn-rust/issues/445) · Related to #138 and #288.

Follow-up measurements cover [field completion and mixed-density compute](gpu-rendering-issue-449.md).

**Keep software in production.** Removing the application bitmap handoff
worked. It did not make the eight-line sprite workload faster. The
asynchronous Worker cut median S-video latency from 2.60 to 1.65 ms for a
full redraw but raised it from 0.90 to 1.60 ms for sparse movement and
from 2.75 to 3.70 ms for mixed density. Moving ownership to the page
also regressed both. Even the better early-batch medians could not
offset the mixed and fallback costs. None of the variants qualifies for
deployment. All code is [archived separately](../experiments/issue-445/).
There is no runtime switch, deployment or post-merge check.

## What ran

The experiment builds on the [retained renderer](gpu-rendering-issue-420.md).
The ordered Video Worker replays the Machine's writes and samples immutable
HBlank rows. Only the validated 320 × 224 progressive direct RGB bitmap,
normal sprite, priority, window and blend subset uses compute. The exact
guards and the materializer are in the [capture patch](../experiments/issue-420/retention.patch)
on top of [#409](../experiments/issue-409/source.patch). Scroll, palette,
unsupported effects, clocked partial reads, interlace and different sizes
stay with Rust. Selection has no performance or guest heuristic.

| Server mode | Field and display path |
| --- | --- |
| off | Frozen main Wasm, instrumented software presentation through the original 2D canvas and optional WebGL CRT |
| on | Rebuilt #420, retained compute, queue and validation wait, full copy to a detached canvas, ImageBitmap transfer, 2D import and optional WebGL |
| sync | Attached canvas transferred before context creation, with Worker compute and same-device final draw in one submission. Replay waits for completion |
| async | Same commands, with asynchronous retirement and ordered credit |
| batch32, batch64 | Async Worker with extra replay flushes at Sound yields and early private texture writes |
| upload | Worker WebGPU presenter with software composition throughout |
| page | Async page-owned device and canvas. Only packed records or software pixels cross the port with field metadata |
| rows, pagerows | Follow-up retaining the software texture and previous presentation for each size, uploading contiguous changed row spans |

Clean uses nearest texel loads at output pixel centers. The WGSL CRT
uses top-down coordinates, clamped linear three-tap sampling, the original
preset coefficients, the wide-mode 1.5-dot offset, source-line beam,
double-density suppression and physical-pixel mask. A separate page-connected
overlay leaves focus, input, geometry and the recovery contexts on the
original elements. ResizeObserver, DPR changes and filter changes send a
new view. The presenter applies the 4K pixel budget and an 8192-side cap.
The browser can still copy or synchronize the presentation texture.

An unchanged resident packet contains a one-byte tag. With the same view
there is no GPU upload, dispatch, draw or completion wait. An eight-row
packet uploads 12,608 bytes. A full one uploads 353,024. The page arm
transfers the tag as well. In the first S-video sparse window each of the
three resident whole-field variants dispatched 144 times. The #420 arm
copied and transferred 144 images (41,287,680 logical RGBA bytes), while
both direct owners made zero explicit texture copies or bitmap transfers.
The page arm transported 1,815,696 bytes and the Worker arm zero image
bytes. The S-video async Prism window had 143 reuses and one full refresh
across the save boundary.

### Ordering and overlap

The page signals each PCM admission independently of frame delivery.
The Worker checks the epoch and sequence before final submission. The
original Machine bound of two unacknowledged fields applies to both
owners. Each write, compute and draw uses the same ordered queue. The
next write follows the preceding draw, which has already sampled the
retained source. Validation scope and completion promises start at
submission. A separate FIFO retires them before the page callback and
receipt. The async variant can replay the next field while they settle.
Stress capacity reached depth two. The normal paced sparse p99 was one.
An empty update also waits its turn in the FIFO without submitting work.

A batch flush requests replay every two or four relaxed Sound yields.
The Rust prefix exporter counts sampled rows separately from the previous
field below the beam. It exports only complete groups and compares
each immutable row with the generation last sent to the private texture.
The final packet covers the remainder. It can instead select the separate
software source if a later line invalidates the field. No early batch
acquires the presentation texture. Saves and observations still resolve
the captured rows through software, including historical pixels. This
conservative policy leaves materialization costs on mixed fields.

Each S-video stress window took 144 submissions for whole fields,
1,008 for batch32 and 432 for batch64. First batch completion reached
the host before Machine field end on 63 and 11 of 144 fields for batch32,
22 and zero for batch64. On sparse the corresponding counts were 55 and
two, 13 and zero. The comparison uses time-origin-adjusted Worker clocks
and includes host notification. It shows overlap with the producer's
field interval including Sound yields. It cannot separate simultaneous
GPU execution and individual Sound jobs. Extra chunks, packing and
scope callbacks consume some of the time saved.

## Counterbalanced comparisons

Headless Chrome 159.0.8154.113 on macOS 27.2.1 arm64, Apple M4 Max,
Apple metal-3 non-fallback adapter, bgra8unorm canvas. Each guest ran
in column order then reverse, with a fresh player per window. Figures
are means of two window summaries, 144 measured fields each, warmup
80 or 340 for sparse. The [individual windows](../experiments/issue-445/results.csv)
retain trial index, spread, startup and tails. The first capacity runs
overlapped separate verification activity. Treat small differences with
caution. The paced comparisons ran separately.

### Unpaced capacity in fields per second

| S-video | off | on | sync | async | batch32 | batch64 | upload | page |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Prism | 480.8 | 1340.2 | 1363.0 | 1361.1 | 1282.7 | 1336.0 | 372.7 | 1352.2 |
| Sparse | 1360.6 | 1239.5 | 1343.1 | 1290.4 | 1194.8 | 1276.8 | 1026.4 | 1298.5 |
| Stress | 475.2 | 1170.8 | 1339.2 | 1188.8 | 1206.6 | 1310.6 | 383.0 | 1343.3 |
| Mixed | 537.4 | 457.3 | 384.0 | 390.0 | 361.6 | 375.2 | 373.8 | 427.0 |
| Hardware Lab | 603.0 | 612.1 | 442.9 | 392.9 | 389.9 | 394.9 | 396.2 | 520.2 |
| Runtime loop | 498.5 | 498.0 | 499.7 | 494.8 | 500.2 | 496.5 | 496.2 | 500.5 |

A separate cached Prism comparison (340 warmup) gave 1484.5, 1469.5,
1470.1 and 1542.6 fields/s for off, on, async and page. The finite
capacity runs retain PCM generation and enlarge the AudioWorklet ring.
They measure producer and receipt throughput without speaker pacing.
They cannot establish visible field rate.

### Normal 1× playback, median field start to page callback in ms

| Guest | off | on | sync | async | batch32 | batch64 | upload | page |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| S-video Prism | 2.60 | 0.90 | 0.90 | 0.80 | 0.70 | 0.80 | 3.40 | 0.90 |
| S-video sparse | 0.90 | 1.50 | 1.65 | 1.60 | 1.30 | 1.10 | 1.70 | 1.60 |
| S-video stress | 2.60 | 1.60 | 1.70 | 1.65 | 1.40 | 1.35 | 3.40 | 1.70 |
| S-video mixed | 2.75 | 3.20 | 3.80 | 3.70 | 3.30 | 3.20 | 3.55 | 4.25 |
| S-video Lab | 3.20 | 3.25 | 3.75 | 3.75 | 3.70 | 3.75 | 3.75 | 3.75 |
| S-video loop | 2.05 | 2.10 | 2.75 | 2.80 | 2.85 | 2.85 | 2.90 | 2.70 |
| Clean Prism | 2.60 | 0.85 | 0.90 | 0.90 | 0.80 | 0.90 | 3.15 | 0.75 |
| Clean sparse | 1.00 | 1.75 | 1.80 | 1.60 | 1.25 | 1.05 | 1.90 | 1.50 |
| Clean stress | 2.90 | 1.75 | 1.70 | 1.65 | 1.30 | 1.30 | 3.40 | 1.75 |
| Clean mixed | 2.75 | 2.85 | 3.90 | 3.60 | 3.40 | 3.35 | 3.30 | 3.55 |
| Clean Lab | 3.55 | 2.95 | 4.50 | 4.65 | 4.60 | 5.05 | 4.85 | 5.00 |
| Clean loop | 3.10 | 3.10 | 3.75 | 3.60 | 3.30 | 3.35 | 3.25 | 3.25 |

The timed SH-2 stress control gave 2.85 / 2.15 / 2.25 / 2.70 ms
(off / on / async / page). At 4× page CPU throttling plus proportional
Worker Wasm and compiler delays, stress gave 9.95 / 5.00 / 4.35 / 4.40,
sparse 3.40 / 4.00 / 4.25 / 4.25. This desktop slowdown leaves GPU
speed unchanged. No phone, additional physical adapter, power, thermal
or private media result is implied.

## Why the alternatives lost

**Transport and completion.** A separate instrumented Chrome run counted
64 bitmap-backed frames, 64 raw draws, 64 GL imports and 64 closes for
fields 91–154 of #420 sparse. Both direct owners counted zero. The
retained texture needs 286,720 bytes, the storage buffer 353,024 bytes
and the view uniform 32 bytes. This excludes canvas backing, driver
allocations and Rust histories. No code assumes compositor zero-copy.
Timestamp-only runs measured mean compute of 0.0118 and 0.0425 ms for
eight and 224 lines respectively. Both had median render pass 0.0655 ms,
validation notification 0.2 ms and queue notification 0.5 ms. Timestamps
were visibly quantized (including zero samples). Notifications include
work already queued and host delivery. They overlap each other. Summing
them would overstate the wait. In paced sparse the two async p95 latencies
were 1.9 and 1.7 ms against 1.1 and 0.9 for software. The GPU still needs
to finish the final draw before retirement. With only one field normally
pending, asynchronous scheduling buys little.

**Density and fallback.** Only 36/144 mixed fields used the compute path.
In the first S-video run the Video Worker linear memory reached 15,138,816
bytes versus 14,548,992 for main. Gaps over 20 ms numbered 14 and nine
across the two async trials, 15 and 21 on the page, one in each software
trial. The [row refinement](../experiments/issue-445/refine.patch) keeps
each distinct software size's presentation and texture. It removed all
72 measured source reallocations per mixed window. The same 64,318,464
bytes still needed uploading. At the median every one of the 448 software
rows had changed. The mixed capacity means were 549.2 software, 391.6
async, 396.2 rows and 457.5 pagerows. Lab improved from 388.2 async
to 588.9 rows and 609.7 pagerows against 599.3 software. There the first
rows window reused all 144 images. Loop fell from 488.0 software to
472.5 rows and 463.7 pagerows. The optimization needs extra CPU comparison,
packing and retained memory per size. Neither that trade nor the uniform
software-upload control warrants adoption.

**Pacing and responsiveness.** The six S-video guest means across both
orders were 59.11 / 59.12 / 59.09 fields/s for off / async / page.
All 96 S-video and 96 Clean windows together recorded zero dropped PCM
frames but 30,062 and 25,748 underflow sample frames respectively.
Mean S-video underflows per window were 328 / 197 / 392 for those three
modes. Gaps over 33.4 ms occurred in both baselines and candidates.
The early paced interval includes normal save work. A separate 340-field
warmup Prism test retained every image in the measured 144, yet software
medians varied from 1.0 to 2.8 ms and async from 2.7 to 3.3 ms. These
short runs cannot isolate the cause of individual stalls.

Mean page-ready times were 87 / 101 / 92 ms and play-to-first-callback
82 / 86 / 83 ms in those S-video arms. The page's interval timer ran
about 609 times per window in each. The Long Tasks observer recorded
none within the main measured windows. Approximate Wasm busy fractions
were 7.2 / 7.0 / 7.3% for Machine, 8.0 / 4.6 / 5.0% for Video and
2.1 / 2.2 / 2.3% for Sound. The 200 ms sampler excludes JS and browser
work and can miss short capacity windows. GPU passes and queue depth
are available separately. No whole-system GPU utilization was measured.

### Button transition to presentation callback

The original sparse input columns in `results.csv` measured sampled-report
age, including unchanged animation-frame polls. Discard those figures for
input latency. In the [review trials](../experiments/issue-445/review.csv),
each paced S-video run dispatched 18 alternating Right presses and releases
at callbacks 80, 88, …, 216. A transition ID follows the matching button
mask through the normal keyboard handler, input forwarding and Machine
`set_buttons`. Repeated polls keep that ID. The producer snapshots the ID
before each field and reports every application since the previous sample.
An application replaced before sampling counts as superseded. An event
without a returned application counts as missing. Only the first presented
field sampling the transition contributes a delay.

| Mode | Forward p50 | Forward p95/p99 | Reverse p50 | Reverse p95/p99 |
| --- | ---: | ---: | ---: | ---: |
| off | 16.5 | 18.2 | 17.0 | 20.1 |
| on | 16.4 | 17.8 | 16.6 | 17.9 |
| async | 16.4 | 19.1 | 16.8 | 19.2 |
| page | 16.6 | 18.9 | 17.2 | 18.3 |

All 144 transitions reached the next field callback, with zero superseded
and zero missing. The [per-event records](../experiments/issue-445/review-observations.json)
give forwarding, application and callback offsets in ms from event dispatch.
At 18 samples per run both upper nearest-rank percentiles equal the maximum.
This fixed injection phase measures about one field across all four paths
and gives little evidence for a latency advantage. Guest response, arbitrary
input phase, compositor timing and physical display delay remain unmeasured.

## Correctness and compatibility

* The [paired Wasm test](../experiments/issue-445/differential.mjs)
  executed 686 fields across two boots per guest. Prism, stress, sparse,
  cycle and mixed ran 128 each. Rotation tile, RBG1, sprite interlace,
  sprite rotation and tiles used the existing timed fixtures. It compared
  master/slave and sound registers, special registers, peripheral clocks,
  video boundary, PCM, raw and presentation RGBA each field, with periodic
  byte comparisons of Machine and Video saves including memory and devices,
  prepare and restore. These synchronous observations exercise CPU-visible
  state separately from the browser GPU checks.
* Browser check modes independently replayed the same chunks in the
  unmodified software renderer. Diagnostic readbacks compared the retained
  source byte-for-byte on draws and captured the actual final texture.
  Sparse covered all four filters on both owners. Stress, Prism, mixed,
  cycle, Lab and loop also covered early groups and page ownership.
  Cycle mutates sprites, bitmap, palette, scroll, blend and window state.
  The size fixture adds density and resolution changes. The comparison
  flips GL readback vertically and uses independent nearest sampling for
  Clean. Maximum measured channel error was zero on Clean and one on CRT.
  The largest window p99 mean absolute RGB error was 0.00019 on the
  0–255 scale, consistent with interpolation and final UNORM rounding.
  In the rerun, each reuse compared the fresh independent software
  presentation byte-for-byte with the retained source readback and used
  the last verified final GPU image for another Clean or CRT comparison.
  This checks the reuse decision without forcing a new draw or sampling
  browser compositor output. All 1,088 fields across 36 windows were
  checked, including 276 reuses. The seven entirely reused windows each
  checked 32 fields. Prism's three maxima were one, and Lab and loop
  each had zero on both row-retaining owners. The earlier zeroes in those
  seven windows represented absent measurements.
* The [order probe](../experiments/issue-445/order.mjs) exercised six
  interleavings, delayed audio, epoch cancellation, draining and rejected
  order changes. A separate Chrome probe used controlled Machine messages
  with the actual page device, canvas and MessageChannel. After accepting
  0, it held the GPU completion notification for 1, admitted audio for 2,
  advanced the epoch via reset and delivered 2 late. The page now checks
  the current epoch before submission and hides the old overlay on reset.
  Already submitted work can finish. Neither cancelled field released
  credit before the hold was removed. Submissions were 0, 1, 3, callbacks
  0, 3 and credits 0, 1, 2, 3. The new epoch became visible at 3.
  Credits for 1 and 2 account for discarded work.
* Adapter and canvas denial stayed on the original canvas. Injected
  destruction and invalid buffer clear recovered software draws. The
  original transport probes threw before rendering. The replacement
  [send probes](../experiments/issue-445/review-observations.json) used
  duplicate transferables on the actual presentation port at sequence 24
  after GPU completion. Chrome threw `DataCloneError` in both probes.
  The queued probe held 24 until 25 had submitted, reaching two pending
  fields. Both recovered by disabling capture and retrying 24 with its
  saved software pixels. In the queued case 25 also completed on the GPU
  and retired through its own software copy. Both traces show direct
  callbacks 22–23, one 286,720-byte software draw each at 24–27 and
  exactly one credit per sequence in order. The subsequent 48 and 64
  measured fields were all software draws. These diagnostic copies are
  excluded from the primary comparisons. A silent port closure or failed
  retry was outside this test.
  A throwing test port without a diagnostic backup disabled capture
  and reported one fatal send error to the Worker handler. Transparent
  recovery for arbitrary live failures, including page device loss,
  is not established.
* Paused resize, button changes, eight debug fields and resume ran in
  check mode. DPR 2 screenshot trials produced four distinct filter images
  per owner with matching 880 × 660 CSS rectangles after the expand action.
  Chrome 159 headless refused native fullscreen even on a plain button
  probe, and the targeted touch, wake and mobile checks encountered
  native-fullscreen failures there. The player provided full-window
  fallback. On the pinned 145 shell both owners passed the repository's
  digitalInput, wakeLockPlayback and mobilePlayer checks, including native
  fullscreen, orientation, keyboard, gamepad, touch, focus, visibility
  and reset. These are browser-emulated controls and mock wake locks.
  Separate checkpoint probes completed resume in 109.5 and
  111.6 ms. See [observations](../experiments/issue-445/observations.json).
* [Pinned Chromium 145.0.7632.6](../experiments/issue-445/shell.csv)
  crashed both times on each of Prism, sparse and stress with #420 plus
  S-video, also twice with #409 on Prism. Clean Prism, software, Lab and
  missing-adapter controls passed. No direct variant crashed in these
  trials. The second page Clean Prism run overshot its warmup (344–488)
  and was rejected. A fresh isolated run passed 340–484. The association
  with ImageBitmap plus CRT does not identify the underlying crash cause.

### A receipt is not proof of display

The harness checks consecutive identities, matching field counts, admission
and completed draws or valid reuses. A diagnostic shader also encoded the
low eight bits of sequence in the first 128 × 16 pixels of each changed
image. A MediaStreamTrackProcessor sampled the connected canvas stream
at normal speed. Of IDs 64–183 the first two Worker runs missed 11 and
two. Both follow-ups saw all 120. The page runs missed zero and five,
with duplicate captures and no decreasing IDs. All application receipts
were consecutive. The stream can coalesce independently of presentation.
A captured ID proves availability at that observation point. Missing
IDs cannot distinguish capture loss from compositor coalescing, and no
physical scanout was observed. Lossless visible playback remains unproven.
This is an independent reason to reject deployment.

## Reproduction and interpretation

The supplied checkpoint tree matched main
`5f31bbfa9a07bc2a50e93d390c9d826e901a6325`.
Tools were rustc 1.100.1, wasm-bindgen 0.2.129, Binaryen 127, Node
26.12.1 and Playwright 1.58.2. Install the [normal prerequisites](setup.md).
The isolated packages share #409's SIMD, tail-call, profile and optimization
flags. LLVM discarded mismatched profile counts, including audio samples,
mount CUE and sound eligibility. The separate standard web build follows
the repository's own profile version gate. Only original redistributable
fixtures are used.

From a clean checkout with the matching tools on PATH, run the following.
The script creates isolated trees under target. The older patches use
zero context so the source revision check matters.

```sh
npm ci --ignore-scripts
e=experiments/issue-445
sh "$e/build.sh"
node "$e/differential.mjs"
node "$e/order.mjs"
node "$e/run.mjs" verify
node "$e/run.mjs" capacity cached paced clean timed slow
node "$e/run.mjs" rowcheck queued rows
INPUT445=1 node "$e/run.mjs" inputs
node "$e/run.mjs" markers
DPR=2 UI445=1 node "$e/run.mjs" ui
node "$e/run.mjs" checkpoint steady
node "$e/shell.mjs" >target/445/shell.csv
SHELL145=1 node "$e/run.mjs" one prism clean page 2
sh "$e/legacy.sh"
node "$e/controls.mjs" on
SHELL145=1 node "$e/controls.mjs" async
SHELL145=1 node "$e/controls.mjs" page
python3 "$e/results.py" >target/445/results.csv
```

The server serves a fixed set of assets on loopback, with missing
service-worker and auxiliary resource requests returning 404. This
excludes PWA caching. The GPU selector is injected only into the
test server's scripts. The [initial patch](../experiments/issue-445/direct.patch)
wires [page](../experiments/issue-445/page.js),
[Worker](../experiments/issue-445/worker.js) and
[device](../experiments/issue-445/display.js) modules. The follow-up
build reuses the new Wasm. The [runner](../experiments/issue-445/run.mjs)
specifies the exact order, media and flags. Full local JSON lives under
`target/445/runs`. The [reducer](../experiments/issue-445/results.py)
validates artifact hashes and counts. Combine the shared map with each
row's variant in [assets.json](../experiments/issue-445/assets.json)
to recover served SHA-256 hashes including instrumentation. The
[manifest](../experiments/issue-445/SHA256SUMS) covers experiment files,
build products and generated guests.

The original 424 reduced windows cover 55,744 fields including diagnostics.
Suffixes 50, 95 and 99 are within-run percentiles. Durations use ms,
memory and image traffic use bytes, busy values are fractions. Unsuffixed
totals from commands through map sum work across the window. `bytes`
counts Machine-to-Video replay, `transport` counts candidate outbound
image buffers, `workerFrameBytes` counts page-visible typed pixel arrays.
These overlap on software paths. Metadata, browser copies and serialized
object overhead are excluded. `transfers`, `copies` and `waits` refer to
the legacy bitmap path. `completed` counts final direct submissions retired
and `reuse` identifies valid held images. `early` counts partial commands,
`overlap` counts fields with first completion before producer end.
`wait` sums notification intervals that can overlap. `pass` is measured
only on timestamp trials. Missing percentiles mean no samples, and zero
totals can also mean an instrument was disabled. Use the separate shell
table for crash trials. The marker, readback, timing, fault, input and
UI probes are excluded from the primary comparisons.

### Reproducing the review measurements

The original tables, `results.csv`, `assets.json` and `observations.json`
retain the historical trials from PR head `8cb389c4`. In that CSV,
`maxError` covers draws only and defaults to zero without samples.
Use the separate [46 review windows](../experiments/issue-445/review.csv)
for pixel checks, send failures and transition delays. These reruns used
Chrome 159.0.8154.113 on the same Apple metal-3 adapter and reproduced
the three package hashes. The [review asset map](../experiments/issue-445/review-assets.json)
uses the same shared and variant format. `checked` and `checkedReuse`
count comparisons. An incomplete window has blank `maxError`.
`scheduled` counts transitions and `inputs` counts presented samples.
Fault traces include the warmup before the measurement window.

Run these targeted checks after building the packages.

```sh
node "$e/order.mjs"
node "$e/run.mjs" recheck rowcheck
INPUT445=1 node "$e/run.mjs" inputs
python3 "$e/results.py" --review >target/445/review.csv
```

## Validation and disposition

The following checks passed locally with the archive added.

* Fixture verification, Rust formatting, locked build, native all-target
  and Wasm Clippy with warnings denied, both default and all features.
* `cargo test --locked --all-features` (the CI configuration), the
  standard web build, 37 Node tests and the complete browser aggregate
  of 35 shared plus 44 scenario groups.
* In the isolated new tree, formatting, 14 tests selected by
  `cargo test --locked --lib resident` (including deferred history below
  the beam) and Wasm Clippy with sound-worker and warnings denied.
  Rebuilding the source overlays from the archived patches reproduced
  the tested files. Relative links, hashes and staged whitespace passed.

The additional default-feature `cargo test --locked` failed at
[the pending RESDISA assertion](../tests/smpc_transactions.rs#L64).
It failed alone and was the sole failing target in the full
`--no-fail-fast` repeat. The same case passed with all features. This
[previously observed difference](validation-issue-378.md#earlier-checks-before-integration)
is outside the presentation changes. Production Rust, tests, scripts,
web sources and Cargo inputs match the selected revision.

Related to #445. This is a negative evaluation of the six implementations.
The archive deliberately retains failed designs for reproducibility. The
observed regressions alone disqualify them. Reliable display of every
field, general recovery without diagnostic copies and absence of audio
or input regressions were not demonstrated. No hardware-completion claim
follows. Hosted CI on the checkpoint and normal review remain pending.
