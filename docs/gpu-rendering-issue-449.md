# Field completion and mixed-density VDP2 compute

[Issue #449](https://github.com/takahirox/saturn-rust/issues/449) · Related to #138 and #288.

Follow-up [presentation pacing and resident input measurements](gpu-rendering-issue-456.md) cover Issue #456.

**Keep the software player.** The prototypes live entirely in the
[experiment archive](../experiments/issue-449/). Production has no new
switch, heuristic, asset, dependency or deployment step.

The combined Worker prototype cut mixed-mode median latency from
2.7–3.0 to 1.5–1.6 ms in two 144-field S-video trials. It increased
sparse latency from 1.0–1.4 to 2.1–2.2 ms. The queue still had to
retire each changing field, and there was little work to overlap
at normal speed. Two browser probes also missed some of the same
marked fields. These results rule out deployment on this evidence.

## What changed

The starting point was the [direct presenter](gpu-rendering-issue-445.md)
with the review corrections. The original Prism Courier stress guest
changes a VRAM word every field. Its mixed derivative also changes
priority and alternates two progressive and two double-density fields.
The original guards rejected double density, priority zero and partially
captured fields. A rejection could recompose all earlier captured rows.
The size guest also leaves 320 × 224 for 352 × 240. The cycle guest
scrolls the bitmap. The [new disc generator](../experiments/issue-449/guest.py)
combines vertical and horizontal scroll with sustained alternating
parities, single density and VRAM mutation. All guests are original
fixtures, including the MIT Prism Courier derivatives.

### Capture and retirement

* The [Rust overlay](../experiments/issue-449/capture.patch) holds an
  optional immutable record per output row, independently in the
  scanning and completed pictures. In double density the source Y for
  the bitmap includes parity. Sprite Y is the field line. Bitmap
  addressing includes the sampled scroll and wraps at 256 rows.
  The first line of a size change follows the original allocation and
  opaque-black initialization. The completed picture survives that
  change. Subsequent software rows invalidate their own slots. Beam
  flushes can still resolve the scanning picture synchronously.
* The admitted modes are TVMD 8000, 8080, 8011 and 80c0 hex. The guard
  requires live, complete lines, a validated direct RGB555 NBG0 bitmap,
  512 × 256 geometry, even non-wrapping source X, unit increment,
  normal RGB sprites, a restricted rectangular window and the inherited
  priority and color calculation subset. Priority zero suppresses the
  background after fetch. The final two unobscured dots still run in
  Rust to set the held words. The ordered replay applies VDP1 front
  patches before capture and HBlank erase afterwards. Split, clocked,
  palette, tile, rotation, mosaic and more general effects retain
  software composition. This experiment adds no hardware support.
* The exact path compares region, registers, latched tables, addressed
  VRAM and the visible front row before repeating the sprite format
  scan. A validated match reuses the immutable record and avoids
  replacing identical references. It still checks grants and final
  fetches. The last exported record per size is a separate reference.
  Software cells compare all four bytes per pixel. There are no hash
  shortcuts. Synchronous observers reconstruct from the captured
  inputs using the existing software compositor.
* The [display overlay](../experiments/issue-449/display.patch) uses
  separate private source textures for each supported size. WGSL
  composes changed records, including window, transparent dots,
  priority ties and blends. A tagged RGBA row bypasses composition.
  For 320 × 448, a second pass writes the next raw history and the
  presentation separately. It mirrors the [software motion filter](../src/deinterlace.rs)
  using the maximum RGB delta, 4-level threshold, 20-level fade and
  integer rounding. Only an adjacent field in the same epoch can use
  that reference. This costs two history textures and a presentation
  texture in addition to the raw source. There is no application
  ImageBitmap or texture-to-texture copy. The history pass itself
  reads and writes entire images.
* Prefixes only target private 320 × 224 storage. One validation scope
  spans the ordered writes, compute passes and final render. Queue
  order protects prior reads from later writes. One validation pop and
  one [completion notification](https://developer.mozilla.org/en-US/docs/Web/API/GPUQueue/onSubmittedWorkDone)
  cover the field. See the [WebGPU queue model](https://gpuweb.github.io/gpuweb/#queues).
  Cancellation and drain explicitly close outstanding scopes. The
  renderer can freeze the next packet before audio admission or prior
  retirement. Only an admitted current field can acquire a canvas
  texture. The FIFO waits for both promises before sending the receipt.
  The Machine still waits for the page callback and retains its original
  two-field limit. Same-view reuse requires a valid previous output.
  Every acquired canvas texture receives a complete draw.
* The separate [page experiment](../experiments/issue-449/owner.patch)
  joins packed packets with accepted PCM on the page. This removes
  the return admission message to the Worker. Two pending slots and
  sequence checks bound the join. The Worker still owns capture.

## Player comparisons

Each pair gives the two individual window results. Guests ran in
forward then reverse variant order. The first 64-field comparisons
and diagnostic probes overlapped parts of local verification.
The full capacity sweep and the longer paced repeats below used
separate browser runs after the native and browser suites finished.
Host variability is large. The measurements do not justify ranking
small differences.

The review reruns used the same four Wasm packages, verified by hash.
They cover cached 1× Prism, the 144-field stress comparison, the size
and software-only controls (Lab and loop), Worker pixel checks and
marker observations. The other windows retain their original timings.
Compare variants within a matched group. The revised display instrumentation
also visits row IDs to measure retention.

### Normal speed

Median field-start to application presentation callback, in ms.
Each of these S-video windows measured 144 fields. The #445
comparison on this revision uses batch64 on sparse and stress
and pagerows on mixed.

| Guest | Software | #445 | Whole field | Grouped 64 |
| --- | ---: | ---: | ---: | ---: |
| sparse | 1.4 / 1.0 | 2.0 / 1.8 | 2.4 / 1.9 | 2.1 / 2.2 |
| stress | 2.8 / 2.6 | 1.6 / 1.3 | 1.8 / 1.9 | 1.5 / 1.4 |
| mixed | 2.7 / 3.0 | 3.6 / 4.3 | 1.8 / 1.6 | 1.5 / 1.6 |

The candidate expanded mixed composition from 36 to 144 fields,
including 72 double-density fields split evenly between parities.
Each run composed 32,148 records, uploaded 63,544,320 bytes versus
64,318,464 for the page control, and synchronously resolved 448
captured rows. Each mixed arm showed a gap over 33.4 ms, including
49.0 and 51.5 ms on software versus 50.0 and 52.1 ms grouped.
Those gaps are absent from the shorter mixed windows. Per-field
latency starts inside the producer and can miss a stall before it
starts the next field.

Sparse p99 was 1.8 / 1.3 ms on software versus 2.8 / 4.0 ms
grouped. The two software windows underflowed by 0 / 107 sample
frames and the grouped windows by 144 / 0. The isolated repeats
show that removing concurrent verification did not fix the latency
regression. Underflows varied across both arms.

The shorter 64-field sweep used 80 fields of warmup, or 340 on
sparse. Median application latency in ms follows.

| Guest | Software Clean | Grouped Clean | Software S-video | Grouped S-video |
| --- | ---: | ---: | ---: | ---: |
| prism | 4.6 / 3.1 | 0.8 / 0.9 | 4.5 / 4.0 | 1.5 / 1.7 |
| sparse | 1.6 / 1.5 | 1.7 / 2.0 | 1.9 / 1.6 | 1.7 / 2.2 |
| stress | 4.0 / 3.7 | 2.2 / 2.1 | 5.9 / 5.1 | 2.0 / 2.3 |
| mixed | 4.6 / 6.2 | 1.9 / 2.8 | 4.0 / 5.1 | 1.8 / 2.6 |
| size | 2.7 / 3.1 | 1.8 / 1.7 | 2.9 / 3.1 | 1.6 / 2.0 |
| parity | 5.3 / 5.8 | 1.9 / 2.0 | 4.7 / 4.6 | 1.9 / 3.1 |
| lab | 2.9 / 3.0 | 3.1 / 3.3 | 3.1 / 3.0 | 3.0 / 3.1 |
| loop | 2.2 / 2.3 | 2.3 / 2.3 | 2.1 / 2.3 | 2.5 / 2.5 |

In these 64 shorter windows there were no dropped sample frames or
gaps over 33.4 ms. One sparse S-video candidate window underflowed
by 29 sample frames. The timed CPU control retained SH-2 cache
and bus models in relaxed mode. Stress medians were 3.0 / 2.8 ms
stock and 1.8 / 1.8 grouped. The 4× desktop constraint used page
throttling and Worker Wasm busy waits. Sparse medians varied from
3.7 to 25.4 ms on software against 4.4 to 4.5 grouped. Mixed was
11.2 / 27.7 against 6.9 / 5.5. This spread precludes a mobile
performance conclusion.

### Cached Prism at 1×

The separate `cached1x` phase uses the ordinary AudioWorklet ring and
340 warmup fields. Each row covers 64 consecutive callbacks, sequences
340–403. Within each filter the order was software, grouped 64,
grouped 64, software. Latency and callback gaps are p50 / p95 / p99
in ms. Underflow counts are sample frames.

| Filter | Run | Fields/s | Latency | Gap | Underflow |
| --- | --- | ---: | ---: | ---: | ---: |
| Clean | Software 0 | 59.7 | 1.1 / 1.2 / 1.2 | 16.7 / 20.6 / 21.6 | 0 |
| Clean | Grouped 1 | 60.0 | 0.7 / 0.8 / 1.4 | 16.8 / 19.0 / 20.3 | 0 |
| Clean | Grouped 2 | 59.8 | 1.2 / 2.9 / 3.3 | 16.6 / 18.3 / 19.3 | 0 |
| Clean | Software 3 | 59.9 | 0.8 / 1.1 / 1.2 | 16.7 / 17.8 / 18.2 | 0 |
| S-video | Software 0 | 59.8 | 1.1 / 1.2 / 1.2 | 16.6 / 20.8 / 21.9 | 0 |
| S-video | Grouped 1 | 59.9 | 1.0 / 1.1 / 1.6 | 16.4 / 18.8 / 19.6 | 0 |
| S-video | Grouped 2 | 59.8 | 0.9 / 1.8 / 2.9 | 16.4 / 20.4 / 21.4 | 56 |
| S-video | Software 3 | 59.9 | 0.9 / 1.3 / 1.4 | 16.4 / 21.9 / 22.3 | 13 |

No window dropped audio or had a gap over 33.4 ms. All four candidate
windows reused every output and retained all 14,336 source rows each.
Even with no new submissions the early Prism latency advantage did
not hold consistently once software reuse was warm.

### Input, startup and audio

All 32 scheduled sparse input transitions reached an ordered
application callback. Median time to the start of the field using
the new state was 14.8 / 15.6 ms on software and 14.5 / 15.0 grouped.
Median time to the callback was 16.5 / 16.7 versus 16.3 / 16.6 ms.
The p95 values were 17.4 / 18.0 versus 19.6 / 19.6 ms. With eight
transitions per window p95 is the maximum. Page and Worker clocks
use separate time origins. The archive retains differences down to
−0.1001 ms for immediate input application. Sampling uses the
timestamp just after input application at the field boundary.

Across the 24 longer runs, page readiness took 88–239 ms and first
presentation took 82–262 ms after Play. No main-thread long task
was recorded inside these measurement windows. In the mixed trials
the sampled Video Worker Wasm busy fraction fell from 10.8–11.4%
to 2.5%. Playback and Sound stayed near 5.3% and 3.2%. The longer
runs recorded no dropped audio but 8,573 sample frames of underflow
across all variants. Each stress and mixed window had one long gap.
The paired mixed windows lost 579 / 299 sample frames to underflow
on software and 299 / 299 grouped. These data do not isolate a
single cause or show an audio improvement.

### Fixed-work capacity

Unpaced fields/s for 64 fields per trial. The historical column is a
fresh rebuild at the earlier revision. The other columns use the same
current runtime inputs.

| Guest | Software | Historical rows | Worker rows | Page rows | #445 batch64 | Whole field | Grouped 64 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| prism | 491.6 / 239.0 | 1191.8 / 693.4 | 955.2 / 620.2 | 855.6 / 657.8 | 718.3 / 649.7 | 833.3 / 636.2 | 810.1 / 785.3 |
| sparse | 803.0 / 1400.4 | 825.8 / 1120.8 | 749.4 / 780.5 | 745.9 / 888.9 | 1009.5 / 1314.2 | 1300.8 / 1406.6 | 1254.9 / 1250.0 |
| stress | 230.9 / 219.2 | 487.1 / 498.8 | 469.6 / 613.6 | 556.5 / 566.9 | 521.6 / 496.1 | 617.2 / 483.0 | 545.1 / 486.3 |
| mixed | 403.8 / 246.2 | 231.5 / 181.9 | 218.1 / 229.1 | 275.7 / 242.6 | 250.5 / 200.4 | 630.5 / 644.5 | 761.9 / 757.4 |
| size | 486.3 / 474.8 | 355.0 / 356.3 | 369.1 / 356.7 | 432.7 / 427.8 | 363.2 / 353.4 | 831.2 / 839.9 | 944.0 / 934.3 |
| parity | 406.3 / 261.7 | 220.5 / 222.6 | 216.7 / 223.9 | 296.4 / 259.0 | 205.9 / 262.7 | 605.5 / 578.7 | 793.1 / 746.8 |
| lab | 619.0 / 592.6 | 562.9 / 576.6 | 601.5 / 566.9 | 548.9 / 564.9 | 346.9 / 321.8 | 347.3 / 350.5 | 504.3 / 514.5 |
| loop | 458.8 / 459.8 | 481.9 / 482.7 | 478.3 / 471.3 | 471.3 / 479.8 | 459.4 / 422.4 | 456.2 / 459.4 | 442.3 / 467.2 |

The separate warm Prism comparison after 340 fields reached
772.9 / 914.3 fields/s stock versus 781.4 / 782.4 grouped.
Removing the Worker admission return trip in the page experiment
did not give consistent gains. Sparse capacity was 743 / 1,328
with the return trip and 998 / 1,267 with the join. Stress was
1,226 / 693 versus 793 / 624. A further 96 S-video pixel checks
passed on the local join, including mixed history.

## Cost and coverage

The following counts are for one 64-field Worker window per guest.
The repeated mixed, sparse, parity and size trials gave the same
composition counts. The new path never chooses a backend by timing,
guest, dirty count or measured speed.

| Guest | Fields using captured sources | Newly composed rows | Identical captured inputs | Rows resolved in Rust | Source bytes uploaded |
| --- | ---: | ---: | ---: | ---: | ---: |
| Sparse | 64 | 512 | 13,824 | 0 | 806,912 |
| Stress | 64 | 14,336 | 0 | 0 | 22,593,536 |
| Mixed | 64 | 14,288 | 0 | 0 | 28,241,920 |
| Size | 64 | 7,280 | 7,392 | 1,792 | 17,635,648 |
| Parity | 64 | 14,300 | 0 | 0 | 24,005,632 |
| Early Prism | 64 | 0 | 14,336 | 0 | 0 |
| Hardware Lab | 0 | 0 | 0 | 0 | 0 |

The mixed #445 port used compute on 16/64 fields and uploaded
28,585,984 bytes. The candidate covered 64/64, including 32 motion
passes with 16 valid previous pictures, 16 fields of each parity.
It retained 3,584 raw rows. Of 17,920 updated records, 3,632 were
software RGBA including newly black rows after size changes. Only
1.2% of uploaded bytes disappeared. The gain came with dramatically
less CPU recomposition and a different memory cost. Mixed private
source textures reached 2,867,200 bytes, versus 573,440 in sparse
playback, plus a shared 706,048-byte storage buffer. The two mixed
capacity windows used about 10.8 MB of Video Worker linear memory
with early batches versus 8.2 MB in stock. This excludes driver and
compositor allocations. Power was not measured.

Sparse had 64 partial updates at eight records and 12,608 bytes
per field. Mixed had 48 full and 16 partial updates. Early Prism and
Hardware Lab each reused all 64 outputs with no new draw. Raw row
changes and final draw reuse are separate metrics. For example, a
change of size can select a previously populated source and require
a draw even with zero new records.

Both grouped stress repeats submitted 32,384 records for 32,256
distinct field/row destinations. Sequence 180 wrote 352 records to
224 rows. Both repeats had 144 full updates and zero retained rows.
In each 64-field grouped size window, eight 240-line fields included a
prefix write to another texture. Each submitted 241 records and updated
240 rows of the selected texture. Each window had 16 full, 24 partial
and 24 unchanged sources, retaining 11,008 rows. The size sequence still
materialized historical rows at beam flushes.

In Hardware Lab all 14,336 visible line samples carried rotation
enable bits. The software presentation was stable, so the span cache
avoided uploads but still paid for software composition, extraction
and comparison. Expanding to arbitrary rotation fetches would require
a different input representation and considerably more timing evidence.

### Identical-journal comparison

A [Node diagnostic](../experiments/issue-449/replay.mjs) fed the same
owned chunks to four Wasm renderers, reversed order on alternate
fields and compared final serialized states. All six guests matched.
The [isolated timings](../experiments/issue-449/replay.csv) explain
why early Prism is a poor predictor of steady state. After the
[software row cache](../src/vdp2/retained.rs) had warmed up, median
stock replay fell from 1.917 to 0.201 ms. The exact path took 0.223 ms
warm, down from 0.247 with repeated front validation and 0.257 in
the #445 port. Stock extraction took 0.016 ms, versus 0.002 for the
candidate reuse tag. That leaves little room for any extra scheduling.

Warm sparse replay took 0.260 ms stock, 0.254 in #445, 0.241 with
the repeated scan and 0.221 with exact reuse. Packing cost 0.005 ms
in the latter. Mixed replay fell from 2.920 stock and 2.971 in #445
to 0.271 ms, while packing rose from 0.049 in #445 to 0.120 ms.
On stress, packing the separate bitmap and front vectors increased
the median from 0.030 to 0.075 ms. These timings exclude presentation
and GPU work.

### Notification ablation

In the two stress runs both early variants submitted 192 times per
64 fields, including 128 prefixes. Grouping cut validation callbacks
and queue notifications from 192 each to 64 each. Sparse and mixed
went from 128 each to 64 each. Unchanged Prism submitted nothing.
On stress the median residual wait was 1.2 / 0.9 ms with separate
fences versus 1.0 / 0.9 ms grouped. On sparse it was 0.7 / 0.6
versus 0.5 / 0.8 ms. The grouped sparse runs started preparing 5
and 7 packets while the prior field retired. At normal S-video speed
that count was zero and p99 pending draw depth was one. All counters
refer to host work. Once prefixes share a fence there is no separate
prefix completion signal from which to infer GPU overlap.

Timestamp trials returned intervals in 0.065536 ms steps. Median
compute and draw readings were zero. Summed first-pass timestamps
were 0.197 ms sparse, 0.524 ms stress and 1.507 ms mixed over 64
fields. A zero quantized sample cannot be interpreted as free work.
In the normal second sparse window validation notification took
0.3 ms at median and queue notification took 0.5 ms. The median
residual wait was 0.5 ms. Cutting callbacks cannot remove the final
queue wait, cross-thread scheduling or PCM admission.

## Correctness and failure boundaries

The [paired Wasm test](../experiments/issue-449/differential.mjs)
compared 942 fields across two boots per guest, alternating which
Machine advanced first. It checked main, slave, special and sound
registers, peripheral clocks, video boundary, PCM, RGBA, presentation
and serialized Machine and renderer state at periodic restores.
The latter includes memory and device state. The seven fast-mode
discs each had 120 fields with captured records out of 128.
Rotation fetch, sprite interlace, rotated sprites and tiles in the
non-fast fixtures remained software. Initially the inherited assertion
counted an all-software interlace packet as GPU activation. The revised
test counts actual captured records. No pixel comparison was relaxed.

The [native test](../experiments/issue-449/capture.patch) compares held
words on every line and serialized state below the beam during a
parity change. Front-surface mutation after HBlank, latched back color,
zero priority, vertical wrapping and partial or unsupported rows are
covered. The reference uses the unchanged software path. These checks
address the selected replay mode, not arbitrary dot-clock workloads.

In the Worker pixel trials 864 fields across nine guests and four
filters passed, including 324 reuse checks. The independent software
VideoRenderer consumed the same journal without capture. Source pixels
matched exactly, including 144 separate woven readbacks split evenly
between parities. The displayed source was compared separately after
motion correction. Clean was exact at output pixel centers. The three
CRT presets allowed one 8-bit step for floating-point interpolation
and final quantization against WebGL. Reuse checks compare the previous
verified readback with a fresh software result. They cannot establish
that the compositor still displayed that surface.

The size control initially exposed adjacent-line sampling. Clean's
maximum error was 247 and S-video's was 231. The raw sources matched.
At 749 × 561 the center and fractional line boundaries were sensitive
to flooring interpolated coordinates. Clean now uses integer pixel
centers. CRT uses a top-origin varying with an exact midpoint for odd
heights. The reruns passed without expanding tolerance. This is
evidence for the observed geometries and adapter only.

[Functional output](../experiments/issue-449/functional.txt) records
six arrival orders, delayed PCM, stale epochs, out-of-order rejection,
a broken send and an artificially held real queue notification.
The [local join test](../experiments/issue-449/join-order.mjs)
also delivers a packet before PCM release. Neither that packet nor the
cancelled one released credit early. After reset, only fields 0 and 3
reached the callback and all four credits retired in order.

The [fault and UI probes](../experiments/issue-449/controls.mjs)
injected a duplicate transferable, destroyed device, invalid buffer
operation and unconfigured canvas at sequence 24, with the Machine
reaching two pending fields. In each case callbacks stopped at 23,
pending Machine and renderer counts returned to zero and exporting
the full 32 KiB backup RAM after failure matched the pre-run bytes.
The error path cancels outstanding presentation waits even if replay
has already returned. No per-field recovery copies are taken.
Separate serialized device and validation injections exercise software
recovery while the exact renderer is still available. Absent adapter
and absent context use software from startup.

The duplicate transferable tests a synchronous exception. In a separate
probe, Chrome 159 and Chromium 145 both returned normally from the send
after the page closed the receiving port. A diagnostic channel held
field 24's real completion until closure and confirmed that field 25
was waiting for admission. A five-second timer on each outstanding
Machine field now fails the renderer through the independent playback
channel. This rejects replay and presentation waits even when replay
has already finished. Both browsers recorded callbacks and credits
only for 0–23, zero pending fields in both queues, and an identical
32 KiB backup RAM export. The diagnostic channel supplies no recovery
data. The timer bounds a stall while the Worker is scheduled and can
also stop exceptionally slow audio or GPU work. It cannot diagnose
the cause, guarantee seamless recovery or restore an interrupted save.

The [isolated pinned trials](../experiments/issue-449/shell.csv)
reproduced both Prism S-video crashes with the retained ImageBitmap
path. Both Clean trials passed. All ten direct trials passed across
Prism, sparse, stress and Hardware Lab. Two initial software Clean
launches timed out when the control accidentally imported the direct
page module. Serving the pre-direct instrumented web tree fixed both
and is part of the reproduction script. Chromium 145 passed the
digital input, wake lock and mobile player suites including keyboard,
gamepad, touch, focus, visibility, fullscreen, rotation and full-window
fallback. The Chrome 159 DPR 2 trial recorded matching 880 × 660
rectangles and four distinct filter screenshots. Its fullscreen flag
was false. The separate state command exercised the resume checkpoint.
The browser probes did not use private firmware or media.

### What the browser observed

The [marker records](../experiments/issue-449/observations.json)
compare two observation paths on the same connected canvas. One
decodes a canvas stream via MediaStreamTrackProcessor. The other
samples the canvas into a small 2D surface on requestAnimationFrame.
Sequences 80 through 199 were marked even on retained Prism fields.
Thus marker trials force a presentation draw and are excluded from
performance results. The stock control writes the same bits to the
Clean canvas. The delayed arm holds every ninth PCM admission for
24 ms after normal acceptance.

All windows delivered 120 consecutive application receipts. In the
two ordinary sparse candidate reruns the stream saw one ID per run
that the animation-frame probe missed. Both probes missed 7 and 6
IDs respectively, versus 6 and 0 on software. Under the added delay
both missed 14 and 19 on the candidate and 16 and 14 on software.
The original ordinary sparse runs had shown the opposite discrepancy,
with two and four IDs seen only by the animation-frame probe. Either
probe can miss a canvas-accessible field. Joint gaps cannot
distinguish two missed samples from compositor coalescing. Readback,
host load and the marker itself perturb scheduling. Neither probe
observes physical scanout. This leaves a material adoption risk.

## Validation and disposition

Local checks passed for fixture verification, formatting, locked
build, default and all-feature native all-target Clippy and Wasm
Clippy with warnings denied, locked all-feature tests, the standard
web build, 37 Node tests and the Chromium browser aggregate (35
shared and 44 scenario groups). Candidate formatting, 15 targeted
native tests and Wasm Clippy with sound-worker also passed.
Reapplying the overlays to clean exports reproduced the tested source
trees. The [archive check](../experiments/issue-449/results.py)
validated 365 windows covering 25,856 measured fields, including
the completed pinned trials. The two historical crashes are recorded
separately.

The measured wins justify further investigation of mixed-density
capture, especially avoiding the all-or-nothing CPU materialization
on a size change. The unproven display guarantee alone prevents
shipping any evaluated configuration. No mobile hardware, second
physical adapter, other browser engine, sustained power, thermal
or physical display measurements were available. No broader
compatibility or hardware-completion claim follows.

Related to #449. Exact-head hosted CI, required reviews and merge
checks remain pending. No post-merge verification is required for
this report-only change.

## Reproduction

To verify the published measurements locally with Python alone, run
`python3 experiments/issue-449/results.py --archive` from the repository
root. It checks the archive hashes, validates the saved trials against
the recorded package hashes and reconstructs the CSV and observations.

The selected checkout `fdc5789ec7224405552e6fb4f09a39f57012e412` had
the same tree as main `a6f09513d7d11e8b14d4c9dd7a0a58aad650a513`.
The historical rebuild used `5f31bbfa9a07bc2a50e93d390c9d826e901a6325`.
The [preparation script](../experiments/issue-449/prepare.sh) checks
the runtime inputs, stages #409, #420 and both #445 overlays on those
revisions and applies the new patches only under target. Use a fresh
target directory and the [standard prerequisites](setup.md).

```sh
npm ci --ignore-scripts
e=experiments/issue-449
sh "$e/build.sh"
shasum -a 256 -c "$e/SHA256SUMS"
(cd target/445/candidate && cargo fmt --check &&
  cargo test --locked --lib resident &&
  cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings)
node "$e/differential.mjs"
node "$e/join-order.mjs"
node "$e/controls.mjs" disconnect
SHELL145=1 node "$e/controls.mjs"
node "$e/shell.mjs" >target/shell.csv
node "$e/run.mjs" verify fault gpu ui states
node "$e/run.mjs" markers delayed
for phase in capacity ablate cached cached1x paced clean inputs timed slow join repeat; do
  node "$e/run.mjs" "$phase"
done
node "$e/replay.mjs" >target/replay.csv
python3 "$e/results.py" --complete >target/results.csv
```

Host was macOS 27.2.1 arm64, Apple M4 Max, Apple metal-3 non-fallback
WebGPU with bgra8unorm canvas. Chrome 159.0.8154.113 ran headless with
GPU enabled. The pinned headless shell was Chromium 145.0.7632.6.
Tools were Node 26.12.1, Playwright 1.58.2, rustc 1.100.0,
wasm-bindgen 0.2.129 and Binaryen 127. All measured packages used
#409's SIMD, tail-call, profile and optimization settings. LLVM reported
discarded profile counts for audio samples, CUE mounting and Sound
eligibility. The baseline Wasm matched the standard accelerated web build
byte for byte. The historical control is descriptive. All adoption
comparisons use the current revision.

The [hash manifest](../experiments/issue-449/SHA256SUMS) covers
the archive, guest media and four built packages. Rebuilding with
other tools can change package hashes. New observation and compressed
window files are written under `target/445`. The reference archive
is left intact.

### Reading the archive

The [driver](../experiments/issue-449/run.mjs) uses the real player,
original audio generation and AudioWorklet. Each window has a fresh
page, loopback origin and player. Capacity removes pacing and enlarges
the ring for the finite run. Ordinary playback retains the production
ring and pacing. The [measurement patch](../experiments/issue-449/measure.patch)
extends the archived harness. Missing service worker and optional
resource requests on its restricted loopback server can log 404s.
The trials check page errors, field ranges and consecutive receipts.
One unpaced Prism launch measured fields 93–156 after missing the
requested start at 80. The final harness arms its in-page callback
earlier and rejects shifted windows. The capacity sweep uses matching
ranges. The byte check also accounts for a #445 prefix followed by
an additional software image when the final size changes.

| Driver mode | Work |
| --- | --- |
| off | Current software Wasm with the inherited benchmark instrumentation |
| oldrows | Historical #445 Worker with retained software row uploads |
| rows, pagerows, batch64, async | Current ports of #445 Worker rows, page rows, early batches and whole fields |
| fieldscan, field | New whole-field path with repeated front validation or exact immutable reuse |
| rowseach64, rows64 | New early batches with one fence per submission or one per field, both retaining software spans |
| pageround, pagejoin | Page-owned whole fields with Worker admission or the local join |

[Individual windows](../experiments/issue-449/results.csv) retain trial
index and within-run p50, p95 and p99 in milliseconds. The
[compressed JSON lines](../experiments/issue-449/windows.jsonl.gz)
include the served SHA-256 maps, per-window distributions and generations.
Each generation tuple records sequence, private source revision, output
draw serial, pending draw count, dirty records, captured source rows,
newly composed rows, motion pass and fresh parity. The review reruns
append final source height, unique updated rows and retained rows.
`dirty` counts every submitted record, including repeated destinations
and prefixes for a different private texture. `updated` counts distinct
destination rows only on the selected source, including tagged RGBA
records, or the rows written by the software texture upload path.
`full`, `partial` and `unchanged` classify that source independently of
final drawing. An unchanged source can receive a new output serial.
These are application identities. The unchanged older candidate windows
use only 320-wide resident sources. For those windows the CSV rebuilds
the two counts from the original record totals and the motion flag
(448 lines with motion, 224 otherwise), cross-checking the retained
total and full and partial counts. The verifier restricts this logic
to the original display script hash and rejects the affected windows.
Software baselines and #445 controls leave the new CSV columns empty.
Missing samples are null.

`gpuRows` includes historical records. `composed` counts actual new
compute records and excludes `rgbaRows`. `created` counts new immutable
row allocations, each with two owned input vectors. `resolved` counts
rows reconstructed on the CPU. `capture` is exported payload, not
total memory traffic. `upload` excludes uniforms and driver-internal
traffic. `textureBytes` counts logical private RGBA storage.
`replayMs` includes early packing and submission. `critical` measures
the time from scheduling retirement to FIFO release in Worker modes.
Validation and completion intervals overlap and include host delivery.
They cannot be added or interpreted as GPU execution time. The GPU
timestamp trials measure the first compute and final render passes,
excluding the motion pass. Worker busy fractions and Wasm linear
memory samples are periodic, so short windows can lack samples.
