# Presentation pacing and resident VDP2 inputs

[Issue #456](https://github.com/takahirox/saturn-rust/issues/456) · Related to #138 and #288.

**Keep the software player.** The new GPU path reduces bandwidth and
takes real work off the Video Worker. It fails the latency and recovery
requirements for deployment. All GPU changes stay in the
[experiment archive](../experiments/issue-456/). The only core change
corrects an SMPC diagnostic countdown uncovered by validation. There is no new player
option, backend selection rule, build dependency or Pages change.

## What ran

The frozen main source is `faa3f0ee4fc6050d8d301f43e67823901c4249e5`.
The Run started at `0915ca1` with the same tree. The changes since the
[#449 experiment](gpu-rendering-issue-449.md) touch the bus and SH-2
DMA paths. Rebuilding the old experiment at `a6f09513` reproduced its
`c33b1ae1…` Wasm hash and ran the mixed guest on the adapter.
Only measurements from the new revision enter the comparisons. The
software package matched the standard accelerated web build byte for byte.

The [build](../experiments/issue-456/build.sh) layers the archived
[#409](gpu-rendering-issue-409.md), [#420](gpu-rendering-issue-420.md),
[#445](gpu-rendering-issue-445.md) and #449 changes onto clean exports.
The control retains #449's exact row comparison, grouped validation and
one queue notification per drawn field. All arms use the existing player,
original guest logic, real AudioWorklet, requested presentation filter and
the same emulated clocks. No drive or display hardware was required.

| Archive mode | Work |
| --- | --- |
| off | Main software with the benchmark instrumentation |
| rows64 | Ported #449 with 64-line prefixes |
| rowsrot64 | Selective beam invalidation, revised history, rotation capture, complete records |
| rowsdelta64 | Selective beam invalidation, revised history, packed spans, original coverage |
| rowsring | Revised beam and history paths, complete records, whole-field page pacing |
| rowsrotdelta64 | Expanded coverage and packed spans with immediate grouped submission |
| rowsrotdeltaring | Expanded coverage and packed spans with whole-field page pacing |

### Submission, identity and lifetime

The [ownership changes](../experiments/issue-456/owner.patch) reserve two
slots indexed by sequence modulo two. Each owns an immutable packet with
epoch, Machine field, source and view metadata. The Worker packs before
waiting for the page's ordered audio admission. Replay may proceed while a
slot waits for a page tick or a previous validation and queue completion.
The production bound of two Machine fields still includes fields awaiting
audio or callbacks. No extra producer credit is returned on GPU submission.

The nested Video Worker threw `NotSupportedError` on a direct animation
request in Chrome. The page instead returns a tagged animation timestamp.
Each slot requests a new one after the preceding slot has launched. A
repeated timestamp cannot launch the next draw. A paused view change can
redraw the retained source when no slot is occupied. All variants use
the same device for composition, motion and the final draw. Only that last
draw acquires a canvas texture. See the [WebGPU queue model](https://gpuweb.github.io/gpuweb/#queues)
and [HTML canvas model](https://html.spec.whatwg.org/multipage/canvas.html).

The ring owns pending inputs. The queue orders writes and draws against
shared private GPU storage, avoiding a second copy of every history.
Separate validation and [queue notification](https://developer.mozilla.org/en-US/docs/Web/API/GPUQueue/onSubmittedWorkDone)
promises join before FIFO receipt. We kept one pair per changed field.
Coalescing across presentation opportunities would hold the first
receipt for work that may never arrive, including during pause. Same-view
reuse has no GPU work or fictitious completion. The page still joins
audio and frame, checks epoch, calls the synchronous application callback
and only then releases the Machine field. Page timestamps alone cannot
guarantee that the Worker reached a particular compositor update.

### Historical sources and motion

* The [Rust changes](../experiments/issue-456/capture.patch) compare each
  captured row to the last exported version of that destination in the
  same size. Pointer reuse is exact. Otherwise each big-endian bitmap
  and front plane sends its first through last unequal four-byte word,
  including any interior holes. Registers and latched back colour form
  a third independently compared block. A software row has a separate
  tag and omits the old 292 bytes of padding. Initialisation, software
  replacement and forced export supply all necessary data. The capture
  still owns two vectors per new row. Smaller exports do not eliminate
  those allocations.
* The [GPU overlay](../experiments/issue-456/gpu.patch) checks lengths
  and distinct destinations within a dispatch. An offset table indexes
  a single packed upload. A scatter pass patches persistent records,
  then the composition pass reads them in queue order. No shader samples
  live guest memory. HBlank capture follows front patches and precedes
  erase. A partial beam flush now invalidates just the row it starts to
  overwrite. Register, memory and table writes retain their original
  journal order. Explicit software observations reconstruct immutable
  rows. A size change still initializes the scanning picture to black.
* Double density retains the raw texture, one prior woven texture and
  a separate presentation. A row's parity is its low address bit.
  Dirty rows update their versions independently. An adjacent field in
  the same epoch can use the prior texture. Recompute every changed row,
  the opposite-parity neighbours of changed fresh rows and all rows
  potentially corrected last time, even when they must now revert.
  The shader keeps the original integer motion threshold, fade, clamping,
  rounding and edge duplication. Then copy contiguous changed raw rows
  into the prior texture. A discontinuity refreshes all rows. This
  saves one 320 × 448 RGBA texture (573,440 bytes), but alternating
  dirty rows make the copy list expensive.
* Hardware Lab previously fell through to software. The new subset requires
  live complete 320 × 224 lines, transparent direct RGB555 RBG0 over NBG0,
  nonzero priorities in that order, an empty normal sprite row and no
  extra colour effects. Rust retains the actual rotation coefficients,
  windows, addressing and fetches. A visible upper word suppresses the
  lower fetch exactly as in the limited compositor. WGSL resolves the
  sampled upper and lower words against the latched back colour, expands
  RGB555 and writes the private result. The [MIT guest derivative](../experiments/issue-456/guest.py)
  changes the rotation bitmap and priority during blanking. This
  distinguishes genuine new composition from holding a static Lab image.
  General tile, rotation, palette, clocked and split-line paths remain
  software. This adds no emulated hardware support.

### Identical-chunk replay

The [paired replay](../experiments/issue-456/replay.mjs) sends the same
owned chunks to each Wasm renderer, alternating order every field. It
checks terminal state bytes. These medians in ms are for 64 fields after
80 fields of warmup, or 340 on sparse. Bytes are exported payload before
the GPU index and uniform writes. See the [raw replay data](../experiments/issue-456/replay.csv).

| Guest | Software replay | #449 replay | New replay | #449 → new bytes |
| --- | ---: | ---: | ---: | ---: |
| Sparse | 0.272 | 0.225 | 0.226 | 806,912 → 14,136 |
| Stress | 1.938 | 0.158 | 0.162 | 22,593,536 → 4,358,400 |
| Mixed | 1.913 | 0.162 | 0.159 | 28,241,920 → 13,594,624 |
| Size | 1.836 | 0.180 | 0.182 | 17,610,432 → 10,760,256 |
| Parity | 1.830 | 0.164 | 0.159 | 24,005,632 → 15,269,328 |
| Lab | 1.483 | 1.470 | 0.515 | 18,350,080 → 0 |
| Changing rotation | 1.486 | 1.470 | 0.517 | 18,350,080 → 4,358,400 |

The Lab control exports software images here. Its browser presenter
can already omit identical rows. The new rotation path still allocates
14,336 captures in either 64-field window. Size changes resolved 1,792
rows on #449 and zero here. Size replay p95 fell from 2.039 to 0.241 ms.
Mixed packing rose from 0.059 to 0.147 ms. The warmed sparse CPU saving
against current software is only about 0.046 ms.

## Player results

The [individual measurements](../experiments/issue-456/results.csv)
use one fresh page and origin per window. The [driver](../experiments/issue-456/run.mjs)
reuses the #449 server, driver assertions and real playback loop.
The [trial definitions](../experiments/issue-456/windows.mjs) run each
guest in forward then reverse order. The following S-video medians are
ms from Machine field start through the application presentation callback.
Entries give the two separate 144-field trials, in execution order.

| Mode | Warm sparse | Mixed | Stress | Lab |
| --- | ---: | ---: | ---: | ---: |
| Software | 1.0 / 1.9 | 2.8 / 2.8 | 2.6 / 2.7 | 3.1 / 3.0 |
| #449 grouped | 1.4 / 1.3 | 1.7 / 1.6 | 1.3 / 1.3 | 2.9 / 3.2 |
| Ring, complete records | 17.8 / 18.4 | 32.2 / 32.4 | 32.5 / 32.7 | 32.1 / 32.2 |
| Grouped spans | 3.6 / 1.6 | 2.1 / 1.7 | 1.5 / 1.5 | 3.0 / 3.3 |
| Grouped rotation | 2.3 / 3.3 | 2.4 / 2.1 | 1.6 / 1.4 | 3.2 / 3.1 |
| Combined grouped | 3.4 / 2.0 | 1.7 / 1.9 | 1.4 / 1.5 | 2.4 / 2.5 |
| Combined ring | 19.3 / 19.4 | 31.8 / 32.0 | 32.5 / 31.8 | 32.6 / 32.1 |

Sparse p99 was 2.5 / 4.4 on stock, 2.2 / 5.4 on #449, 6.2 / 5.7
on combined grouped and 23.9 / 25.1 on combined ring. The ring did
prepare 56 / 71 sparse packets and 135 / 121 mixed packets with a
previous field outstanding. That includes waiting for its tick.
In both cases there were zero pairs of consecutive draws with the next
submission before the previous FIFO retirement. Pending GPU draw depth
p99 was one. A later field could start in the Machine, but its canvas
draw had to wait. The first mixed ring trial spent a median 29 ms
waiting for a page opportunity and 0.7 ms waiting for the validation
and queue join. The extra pacing delay extends even to held Lab fields.

Mixed coverage remained 144/144. Each ring run submitted 32,148 new
compositions plus 8,172 software records. The source upload fell from
63,544,320 bytes on #449 to 30,873,340, plus 161,856 bytes for packet
indices and 129,312 for motion indices and parity. The history pass
still ran on all 32,256 double-density rows across 72 fields. Updating
24,192 raw history rows took 8,100 texture copies. Sparse payload went
from 1,815,552 to 31,568 bytes plus 5,184 index bytes. Only eight
rows changed per sparse field. It was already cheap to render those
on the CPU. A smaller transfer did not remove the compute, draw,
validation and delivery costs.

In mixed playback the new private texture total reached 2,293,760 bytes
and storage buffers 1,779,460 bytes. The size guest reached 2,631,680
and 2,188,420 bytes respectively. These are logical allocations. They
exclude canvas backing stores, browser and driver copies, JS objects,
bind groups and transient diagnostic buffers. Worker linear memory,
busy samples, first callback, load time, gaps, long tasks and audio
counter deltas accompany each window. Short windows can miss periodic
Worker samples. The renderer's capture counters count new immutable
rows, distinct updated destinations and retained rows separately.
Repeated destinations across submissions can make the submitted
count higher than the number of lines on the selected texture.

The software and grouped alternatives still show occasional long gaps.
The first mixed trials had maxima of 51.8 ms on software, 50.7 on
#449, 51.4 on combined grouped and 50.5 on combined ring. A delay
before production starts is absent from the field latency metric.
Mixed underflows in sample frames were 747 / 0, 235 / 194, 480 / 682
and 1,740 / 1,044 respectively. These runs preserved normal audio
admission. Finite capacity trials remove producer pacing and increase
the Worklet ring to fit the scheduled work. They still synthesize PCM
and retain the two-field bound. Page-paced submission remains display
limited even there.

Longer 480-field S-video trials changed the medians but did not
reverse the result. Mixed software p50 was 3.1 / 2.8 ms, #449 was
2.3 / 2.7 and the ring 17.1 / 16.3. Corresponding p99 values were
8.6 / 8.1, 6.4 / 6.1 and 36.6 / 35.7. Stress ring p99 was 35.1 in
both runs, against 8.0 / 7.2 on software. Even a smaller phase delay
can add a field of input latency. These are multi-second runs and
do not establish thermal stability.

### Other normal-speed controls

* Clean sparse medians were 0.8 / 1.0 ms on stock, 3.5 / 2.1
  on #449 and 19.9 / 18.3 on the ring. Clean mixed gave
  2.5 / 2.8, 1.4 / 1.8 and 33.2 / 33.3 respectively. The low-video
  CPU loop on S-video took 2.1 / 2.2, 2.2 / 2.2 and 17.0 / 16.9.
  Early Prism on S-video took 2.6 / 2.4, 0.8 / 0.9 and 33.4 / 33.2.
  Repeating after 340 fields gave 2.1 / 1.0, 1.6 / 2.5 and 16.6 / 20.1.
* Timed CPU stress took 3.5 / 3.8, 2.8 / 2.3 and 33.3 / 33.2.
  At the harness's 4× slowdown mixed took 10.6 / 10.4, 4.1 / 4.3
  and 33.4 / 33.1. CDP throttles the page. The harness charges extra
  Worker time around Wasm and compiler calls. This is a constrained
  desktop test with no claim of phone equivalence.
* All 48 scheduled sparse key transitions reached the matching callback.
  The worst of eight per trial took 19.1 / 18.7 ms on software,
  20.0 / 19.5 on #449 and 35.7 / 35.6 on the ring. Ring medians
  differed substantially (33.1 / 17.7). These end at the application,
  before accounting for any further delay to a visible image.
* Timestamp-query trials serialize readback and are excluded from
  performance comparisons. They time composition, motion and the final
  draw separately, excluding scatter and history copies. Mixed median
  composition and draw each reported about 0.066 ms. The motion median
  rounded to zero. Quantization is too coarse to rank those passes.

### Fixed work

These are application receipts per second for two unpaced 64-field
S-video trials on the same builds. Each combined ring trial reached
about 60, including on software-only content. That is the ceiling of
the animation gate here. It cannot estimate unrestricted GPU capacity.

| Guest | Software | #449 | Combined grouped |
| --- | ---: | ---: | ---: |
| Early Prism | 503 / 518 | 1,400 / 1,397 | 1,309 / 1,379 |
| Sparse | 1,509 / 1,475 | 1,379 / 1,379 | 1,373 / 1,432 |
| Stress | 493 / 492 | 1,252 / 1,285 | 1,252 / 1,277 |
| Mixed | 559 / 538 | 1,212 / 1,187 | 824 / 877 |
| Size | 482 / 474 | 907 / 926 | 1,042 / 1,031 |
| Parity | 498 / 503 | 1,240 / 1,226 | 986 / 933 |
| Lab | 628 / 605 | 586 / 608 | 722 / 732 |
| Changing rotation | 627 / 601 | 411 / 410 | 683 / 707 |
| CPU loop | 465 / 468 | 479 / 473 | 486 / 479 |

The size and rotation changes address measurable work. Packing and
partial history copies surrender much of the mixed and parity margin.
This rules out judging an implementation from exported bytes alone.

## What Chrome showed

The [observation patch](../experiments/issue-456/measure.patch) removes
the synchronous canvas read at each animation callback. One observer
decodes a 128 × 1 crop from a canvas stream. The other decodes Chrome
DevTools tracing screenshots of the page after tracing ends, mapping
the connected canvas rectangle into the screenshot. A User Timing mark
aligns trace time with the page clock. No screenshots or page contents
are retained in the report. The archive contains IDs, geometry,
timestamps and counts. DrawFrame event counts varied with surface
ownership and are unsuitable as a per-field counter.

The eight-bit marker is in the Clean image. Software draws it on the
2D canvas and the candidate writes it in the final shader. Each changed
trial measures sequences 80–199 without wrap. The held trial repeats
the marker for three fields on static Prism, omitting the two partial
groups from the observation denominator. Here a retained GPU image
need not be resubmitted. Audio, producer and callback still run for
every field. The delayed trial holds admission delivery for 24 ms
after ordinary PCM acceptance every ninth field. The combined ring
also holds completed GPU delivery by 24 ms on those fields.
The [per-trial observations](../experiments/issue-456/presentation.csv)
include duplicates, reversed IDs, gaps, missed IDs, capture read time
and field-start to first observation percentiles.

| Changed markers missed by both observers out of 120 | Software | #449 | Combined ring |
| --- | ---: | ---: | ---: |
| NTSC | 4 / 1 | 8 / 9 | 0 / 0 |
| PAL | 1 / 0 | 0 / 1 | 0 / 0 |
| NTSC with delay | 15 / 16 | 19 / 18 | 0 / 0 |

All three arms had 120 consecutive receipts per window. The nominal
60 and 50 Hz guest modes ran around 59 and 49 fields/s respectively.
The page reported a 16.7 ms median animation interval. The ring's
ordinary NTSC median to first trace image was 50.5 / 50.6 ms versus
25.1 / 17.5 on stock. PAL gave 31.4 / 30.7 versus 15.5 / 14.8.
All 39 complete holds appeared on both paths for both arms. The
stock stream saw 78 / 77 repeat observations during those holds,
versus zero for the ring. Repeated observations are not new fields.

In the delayed stock runs 15 of 15 and 14 of 16 jointly missed
markers had their next application callback less than 8 ms later.
This is consistent with catch-up coalescing. None of the ordinary
#449 joint misses had that signature. A page callback can be quite
regular even when the compositor never exposes its ID to either
observer. Neither observer can distinguish a shared upstream loss
from two missed samples with certainty.

Unmarked Clean controls over the same 120 fields gave median callback
latencies of 3.0 / 2.7 ms on stock, 2.0 / 2.9 on #449 and 33.1 / 33.1
on the ring. The traced runs gave 2.5 / 2.7, 1.5 / 1.6 and 32.9 / 33.0.
Run variation exceeds the apparent differences. It would be misleading
to subtract a fixed observer cost from the reported timings.

The stream-only repeats missed 6 / 14 stock and 9 / 5 #449 IDs,
and zero ring IDs. Typical median crop and read cost was 0.1 ms
on stock and 0.2–0.3 ms on WebGPU. Tracing, drawing a marker, stream
conversion and driver copies have additional costs. This protocol
samples two different browser surfaces with shared upstream work.
It does not measure physical scanout or establish delivery guarantees.

## Validation and limits

The [paired Wasm check](../experiments/issue-456/differential.mjs)
used original media, two boots and repeated save/prepare cycles. It
compared main, slave, special and sound registers, video boundaries,
peripheral clocks, PCM, serialized Machine and renderer bytes, raw
framebuffers and software presentations. It covered 1,198 fields,
including negative controls for clocked tiles, RBG1 and sprite modes.
The [extra native test](../experiments/issue-456/test.patch) exercises
wrap, mosaic, palette format and contents, a partial-line write, a
later front change and re-entry to resident storage. The inherited
checks compare held words, front mutation after HBlank, priority ties,
scroll, both parities and below-beam state.

Adapter checks paired the Worker with a separate software renderer.
They read back the selected source, both raw woven and motion output
when interlaced, and the final canvas texture. Reuse compares against
the previously read pixels and a fresh reference. Ten guests × four
filters × 24 measured fields gave 960 checked callbacks. Clean required
an exact match. The three CRT presets allow one 8-bit code value for
WebGL/WebGPU sampling and final conversion, with no tolerance on the
input image. The changing Lab derivative alone issued 5,376 new
rotation row compositions in each checked window. Paused viewport
changes and eight further stepped fields are outside each window.
Six further grouped Clean windows checked another 144 callbacks.
The DPR 2 probe got four distinct filter screenshots and matching
880 × 660 rectangles. Fullscreen was requested but the Chrome flag
was false. The resume probe captured two checkpoint receipts.

The [ordering and UI harness](../experiments/issue-456/controls.mjs)
uses #445 and #449's six delivery orders, withheld PCM, stale epoch,
reorder, cancellation, drain and broken channel tests. The controlled
page-owned cancellation probe submitted 0, 1, 3 and called back 0, 3.
It exercises the inherited join separately from Worker pacing.
In the disconnect probe the page closed the port with a completion
held and the next admission blocked. The five-second timer stopped at
24. Credits and callbacks ended at 23, peak pending was two and both
pending counts returned to zero. Backup RAM matched all 32,768 bytes
on disconnect, duplicate-transfer failure, device destruction, invalid
encoding and context unconfiguration. These were explicit terminal
tests. The missing adapter and absent canvas trials took software
from startup. The [isolated shell reruns](../experiments/issue-456/shell.csv)
used the pinned Chromium shell, two orders, Prism and sparse, Clean
and S-video. All 24 completed including the earlier CRT crash workload.

### Review follow-up on the Worker ring

The original 1,104 checked callbacks serialized the software reference.
They left correctness during retirement overlap untested. In the
revised overlay the Worker freezes the oracle pixels before accepting
another chunk. A retained field awaits the readback promise for its own
source. A late result cannot replace the next draw's readback. Only the
FIFO release waits for earlier completions.

The [additional windows](../experiments/issue-456/overlap.jsonl.gz)
used paced Chrome 159 playback with AudioWorklet, two pending fields
and a 65 ms delay after the real fence on every third drawn sequence.
The delay and diagnostics deliberately perturb timing. The
[checker](../experiments/issue-456/overlap.py) requires both an earlier
submission timestamp than the prior retirement and two concurrent
draws. It excludes reuse and the first field of each window from this
count. All 512 callbacks passed the same pixel criteria as above.

| Guest across four filters | Checked | Preparing during retirement | Overlapping submissions | Woven checks | Reused |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mixed | 128 | 80 | 40 | 64 | 0 |
| Parity | 128 | 81 | 38 | 64 | 0 |
| Sparse | 128 | 84 | 40 | 0 | 0 |
| Prism | 128 | 128 | 0 | 0 | 128 |

Both parities occurred during overlap, with 20 even and 24 odd woven
checks. Of 128 interlaced fields, 88 had valid prior history. Clean
texture reads matched exactly and CRT errors were at most one code.
This tests the queued rendering path independently of compositor loss.

The [browser boundary checks](../experiments/issue-456/boundaries.mjs)
used separate fresh player contexts for frozen software and the ring.
They compared the manual store's 160 × 120 preview against the paused
framebuffer, the load image against the saved framebuffer, and both
arms' debugger step, displayed registers, memory read, views, serialized
Machine and renderer, PCM and Clean screenshots. Field 80 was saved,
then stepped and advanced to 83, restored and advanced to 81 and 87.
The first sparse field after restore refreshed 224 rows, then sparse
updates resumed. The [records](../experiments/issue-456/boundaries.jsonl)
matched across two runs. Host clock sync was disabled in both arms
because the first debugger step otherwise sets different RTC values.
An initial comparison also saw differing Machine saves before the
last Sound delivery was accounted for. The probe now collects all PCM
including the settled tail before comparing the stream and state.

**Additional rejection evidence.** All eight 320 × 448 player screenshots
matched. After resizing the final parity field from 448 to 224 lines,
the two Clean screenshots differed repeatedly. The ring sampled the odd
rows exactly. Software differed from those rows in 132 channel bytes
and from the even rows in 20. The archived downscale result records
this failure separately. Exact Clean texture checks do not establish
browser scaling equivalence.

The page now sends epoch changes on the presentation port. A newer
epoch wakes an unsubmitted slot without another animation tick, hides
the canvas, and invalidates prior source reuse. Submitted work still
retires in order. The test held field 0's actual queue notification,
blocked field 1's PCM admission, then withheld its requested tick.
Reset observed two occupied slots. No credit passed the held completion.
Only field 0 submitted, and both cancelled identities returned their
ordered credits without callbacks. An old tick raced the next request.
Fields 2 and 3 alone called back. Both the full refresh and the reused
output matched the independent renderer pixel for pixel. Peak pending
was two and both Machine and renderer queues drained to zero.

### Recovery

The optional experiment suffix `recover` keeps a renderer snapshot
and immutable journal chunks. It refreshes at 32 fields or before
adding a chunk that would exceed 8 MiB. A single large chunk can exceed
that threshold. At most two live slots can additionally retain older
snapshots. Each slot records its end index. On late failure, stop GPU
capture, reconstruct the corresponding boundary from its own prefix,
verify the field number, produce software pixels and keep FIFO delivery.
No per-field RGBA backup is taken. State replacement invalidates the
archive. This is separate from the original serialized #449 fault mode.

The stress tests destroyed the actual device, encoded an out-of-range
buffer clear or unconfigured the context at sequence 24 while both
slots were occupied. Both fields 24 and 25 came back through recovery,
then the normal software path continued. The snapshots plus retained
chunks at the two slots measured 5,890,350 and 6,305,774 bytes, sharing
the same prefix. They should not be summed as independent allocations.
The paired 120-field mixed trial with the recovery journal enabled
had 32.9 / 32.4 ms median callback latency, versus 33.0 / 33.0
without the journal. The animation wait dominates this comparison.
The [post-callback pixel probe](../experiments/issue-456/recovery.mjs)
revealed a real defect. It digests the displayed Clean canvas only
after software delivery, comparing sequences 24–27 with a separate
stock run. Recovery never has access to those digests or images.
[Initial results](../experiments/issue-456/recovery.jsonl) matched
on stress. All three failures disagreed with stock at mixed sequence
25 and parity sequences 24–26. The restored renderer had the right
field number but lacked the presentation-only motion reference.

The [correction](../experiments/issue-456/seed.patch) retains chunk
end indices and primes the restored presenter with the preceding woven
field, then replays the remaining chunks. It also primes the live
renderer at handoff so the next ordinary software frame has its
reference. [Rerunning the nine fault cases](../experiments/issue-456/seed.jsonl)
matched all 36 sampled images, with two pending fields at failure.
This isolated follow-up is excluded from the timing comparisons.
It does not establish recovery across arbitrary snapshot rollover,
discontinuities, changes during admission, or repeated failures.

A failed port cannot carry a replacement image. A hard timeout
also cannot tell a disconnected page from a healthy page that stopped
receiving animation opportunities. In particular the digital input
test intentionally suppresses animation callbacks to step fields. The
paced prototype timed out at field zero with a functioning channel.
These facts preclude making this mechanism a production recovery policy.

## Reproduction and data guide

Host was an Apple M4 Max on macOS 27.2.1 arm64. Chrome 159.0.8154.113
and the pinned headless shell ran with GPU enabled. The adapter reported
Apple metal-3, non-fallback, bgra8unorm. Node 26.12.1, the locked
Playwright, Python 3.13.13, Rust 1.100.0 with wasm32-unknown-unknown,
wasm-bindgen 0.2.129 and Binaryen 127 built the packages. The default
shell toolchain lacked Wasm support and had wasm-bindgen 0.2.130.
I selected the installed matching Rust toolchain and used a local
`cargo install --offline --locked --root target/cli wasm-bindgen-cli --version 0.2.129`.
The SIMD, tail-call, optimization and PGO flags are shared with #449.
LLVM warned about discarded profile counts. The comparison uses the
same toolchain and source revision for all current arms.

Run from the repository root with both source commits available and no
existing `target/445`. Preparation creates a missing `target` and refuses
to reuse old trees. The stock web build and accelerated control now
both use a clean export of `faa3f0e`, keeping the comparison independent
of the SMPC diagnostic change. Generated packages stay in ignored build
directories. The two archive checks also work without a browser build.

```sh
e=experiments/issue-456
npm ci --ignore-scripts
sh "$e/build.sh"
shasum -a 256 -c "$e/SHA256SUMS"
(cd target/445/next && cargo fmt --check &&
  cargo test --locked --lib resident &&
  cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings)
node "$e/differential.mjs"
FIELDS=32 node "$e/run.mjs" overlap
python3 "$e/overlap.py"
node "$e/boundaries.mjs" >target/boundaries.jsonl
node "$e/run.mjs" one capacity mixed original
node "$e/run.mjs" verify fault recover
node "$e/controls.mjs"
NO_TICK=1 node "$e/controls.mjs"
node "$e/shell.mjs" >target/shell.csv
sh "$e/sweep.sh"
sh "$e/follow-up.sh"
SEED456=1 node "$e/recovery.mjs" >target/seed.jsonl
python3 "$e/results.py" --complete
python3 "$e/results.py" --archive
python3 "$e/overlap.py" --archive
```

The control commands intentionally surface UI and timeout failures.
The first recovery comparison exits nonzero on pixel differences.
The sweep wrapper was edited while the shell was reading it and
reported a syntax error after its last window. The saved script
passes `sh -n`. The reducer independently verified all 306 expected
comparison windows, 30,624 measured fields, in both directions.
The [sweep](../experiments/issue-456/sweep.sh)
logs individual phases, and the [follow-up](../experiments/issue-456/follow-up.sh)
separates unmarked comparisons, validation, fault and UI probes.
`GUESTS449` restricts guest loops and `FIELDS` overrides window length.
The pilot tests and some CPU suites overlapped portions of local
verification and the earlier comparisons. The player sweep itself
runs one variant at a time. Background load, benchmark instrumentation
and timer precision limit interpretation of small differences. No
second physical adapter, non-Chromium engine, physical mobile device,
higher-refresh display, sustained power, thermal or physical display
capture was measured.

The [compressed JSON lines](../experiments/issue-456/windows.jsonl.gz)
retain asset hashes, browser version, observations, counts and
per-window distributions. The [reducer](../experiments/issue-456/results.py)
checks consecutive field ranges, two-field limits, retention, activation,
error bounds and receipt accounting. Its CSV percentiles are per window.
`generations` records sequence, source and draw serials, depth, records,
captured and newly composed rows, motion, parity, height, updated and
retained rows. `timeline` records sequence, epoch, production start,
admission receipt, page tick, return from issuing the draw, FIFO
retirement, application callback and reuse. Optional entries are null
where unsupported. On reuse the issue timestamp is a no-op. All times
are milliseconds relative to the page except the raw trace, which has
a separate offset. The cross-context order check allows 0.31 ms for
timer quantization. Queue and validation delivery overlap. `critical`
includes the wait for a page opportunity. Never sum the notifications
or subtract them from critical time as independent GPU costs.

## Disposition

The [functional record](../experiments/issue-456/functional.txt)
includes the negative results. In the pinned 145.0.7632.6 shell,
the immediate path passed digital input, wake lock and mobile player
tests, including touch, visibility and fullscreen transitions. The
ring passed wake and mobile but failed the explicit stepping case
with animation delivery disabled. In Chrome 159 the two variants had
digital input and wake timeouts and failed a mobile fullscreen
assertion. The touch wait in the immediate arm and field-zero timeout
in the paced arm differed. These browser-dependent results are
unresolved. Passing the pinned tests in one arm does not clear the
other browser or the other arm.

The [hash manifest](../experiments/issue-456/SHA256SUMS) identifies
the packages, generated media and evidence. The original archive contains
402 windows covering 37,408 measured fields including diagnostics,
the historical rebuild and the comparison sweep. All window checks
passed with at most two pending fields, no reported PCM drops and
no page exceptions in those windows. Underflows, fault results and
UI failures are reported separately. There were 1,104 checked display
callbacks. These counts are neither scanout evidence nor a claim of
firmware or hardware compatibility.

A fresh checkout without `target/` completed package preparation and the
full build. All 48 updated manifest entries verified. Stock and both
#449 packages reproduced their original hashes. Two separate builds
of the #456 Rust overlay produced `4d92fd4f…`. The original 211 candidate
windows identify `29f98d23…`. The reason for that binary difference is
unresolved. The original timings and original hashes remain in
`windows.jsonl.gz`. The new checks use the rebuilt package. The clean
build reproduced the archived boundary records byte for byte.

The initial revision passed the all-feature suite. On the unchanged
`faa3f0e` production sources, the separate default-feature command
`cargo test --locked --test smpc_transactions idle_commands` reproduced
the failure at [line 64](../tests/smpc_transactions.rs#L64). At the
guest marker the first RESDISA was busy but the diagnostic still showed
807 clocks. Default builds defer private SMPC clocks until the next
event. The kernel experiment used by all-features starts with this
optimization disabled. [CommandState](../src/smpc/diagnostics.rs)
now subtracts the elapsed interval as the reset deadline already does.
It leaves execution, timing and the original guest assertion unchanged.
The existing [quiet interval test](../src/smpc/tests.rs) now checks
754 remaining clocks after 53 clocks in both modes.

The revision passed formatting, fixture verification, locked native
and standard web builds, native all-target and Wasm Clippy with
warnings denied in both feature configurations, and both locked
test suites (1,778 default and 1,781 all-feature tests). The Node
suite ran prematurely while the web assets were being replaced.
All 37 passed after the build finished. All 79 production browser
groups also passed. Candidate formatting, Wasm
Clippy with sound-worker, 17 targeted tests, the paired Wasm comparison,
and the inherited ordering and disconnect probes passed. The rebuilt
overlay passed all 40 ordinary verification windows (960 checked
callbacks), four fallback probes and three recovery smoke tests.
These smoke tests only check the switch to software. The separate
recovery pixel limitations above still apply. Both archived CSV
reductions reproduced exactly.

Keep the rotation sampling and beam findings available for further
work. The combined ring's extra field latency and false-stop risk
rule it out. The immediate path still regresses sparse tails and
has no equivalent demonstration of safe presentation. No evaluated
GPU variant qualifies for adoption. No result here supports adaptive
switching. Related to #456. Keep PR #457 in draft pending successful
hosted CI on the revised head. Local checks cannot verify an unpublished
commit. No GPU implementation or deployment change is proposed.
No post-merge verification applies to the rejected GPU candidate.
