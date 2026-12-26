# Fixed WebGPU delivery and field recovery

Related to #468, #138 and #288.

The [experiment](../experiments/issue-468/) targets the stalls in
[#466](gpu-rendering-issue-466.md). **Keep software playback.** The
[corrected build](#performance-after-the-save-correction) retained the
large-stream improvement but still took longer on moving Clean and CRT
fields at the median in both orders. No independent production change
qualified.

The original sweep below covers 489 integrated windows and 41,924
measured fields before the save correction. It also found extra misses,
worse audio or latency tails and severely reduced unpaced throughput
with the spacing rule. It recorded 1,656 readback checks and zero
reported drops. The corrected performance comparison adds 52 matched
windows and 9,192 measured fields, reported separately. Empty audio
samples and missed marker identities are counted separately.
All mode names below are benchmark arguments. There is no game, frame
rate, dirty-area or predicted-cost selection of a renderer.

## What a field owns

The [patch](../experiments/issue-468/output.patch) makes three separable
changes to the corrected flow tree. It also includes a wire-only control.

* **Borrowed writes.** The transport still copies a borrowed producer
  subview before transfer. Wasm-bindgen still copies the envelope into
  Video memory. The SRV2 parser retains slices of that immutable argument
  for VRAM writes through validation and application. Other commands
  retain their owned payloads. The full parse, clock limit and projected
  raster endpoint checks precede the first write. Every write goes through
  the same flush and retained-row update, including equal bytes. No
  borrowed pointer survives the call. The flow468 arm without seal uses
  this change with the old shadow.
* **Seal.** The CPU owns the complete renderer, guest state, beam, held
  reads and clocks throughout. A GPU failure owes an older image to each
  outstanding callback. It needn't roll the live Saturn back to an older
  field. At the exact frame marker, freeze the completed scanout by cloning
  the vector of immutable row references and packing only uncovered
  software lines. A progressive image needs no predecessor. For woven
  output also retain the preceding raw image on continuity. The corrected
  worker tracks sealed identities separately from upload reuse. A save
  forces a fresh upload but preserves the predecessor across the drain.
  Epoch, sequence or field discontinuities break the pair. Reset and
  restore replace the owner, and the presenter checks field number and
  size. A snapshot never points to a chain of previous snapshots.
  On failure, realize rows from their
  own latched front, bitmap, palette, tables and registers, prime from
  the prior raw picture, then present the current one. There is no journal
  rotation, mid-field checkpoint or duplicate replay in this arm. Save and
  debugger requests still drain and resolve the authoritative live state.
* **Reserve.** The normal page audio callback attaches an estimate from
  the last real Worklet acknowledgement, its receipt time plus queued
  samples divided by 44.1 samples/ms. Only after normal delivery and
  backpressure does the page send admission. At the head of the canvas
  FIFO, consider a burst only if the preceding draw occurred since the
  last worker animation tick and less than half a measured interval ago.
  Within that collision, wait at most the minimum of predicted time to
  next tick, half the measured period and remaining acknowledged reserve
  minus one 128-sample quantum. Race the tick with a timer. Missing,
  exhausted or stale estimates grant no wait. No rate, ring, send,
  emulation deadline or credit change. The estimate can overstate actual
  reserve by message delay and a timer can overshoot. A full ring can
  still block the page. This policy cannot undo a missed producer deadline.
* **Single.** Replace private and final submissions by one command buffer
  on the same device. Before yielding, copy the compact capture including
  space for its directory into a grow-only reusable JS array. The next
  replay waits through submission, so this copy is safe across memory
  growth and has one writer. Bind the persistent record and input buffers,
  update the one destination in queue order and execute a cached fullscreen
  render bundle for that source. No alternate texture, stale-row copy or
  second validation scope is needed. Earlier draws have already consumed
  the source before a later queued write. The split ablation preserves
  #466's private versions, early upload and preceding-PCM overlap.

The single schedule gives up private overlap during audio waits. The
queue watermark and validation scope still run concurrently. Releasing
a generation on submit would let a late failure invalidate an already
credited field. A validation result alone cannot establish completion.
The next draw needn't wait for those promises, but FIFO retirement does.
Keep the two Machine credits, ordered replay receipts, stale-epoch
cancellation, fresh canvas texture check, redraw interlock and real
drain. An uncaught transport error stops delivery. The fallback path
resolves the live renderer once, primes its presenter and uses each
pending field's own sealed image, including a successor of a failed draw.

## Resource accounting

The [layout check](../experiments/issue-468/layout.sh) compiles assertions
in a separate wasm32 tree. Bounds here are payload and structure charges
for the fixed build. Browser and allocator metadata, retained Wasm pages,
driver resources and garbage collection need separate accounting.

* The unchanged sender permits 64 MiB of outstanding payload. Each valid
  envelope costs at least the four magic bytes, so at most 16,777,216
  such postings can fit before receipt. Message objects and transferred
  backing stores add per-message overhead. Even this finite limit is too
  large to guarantee practical browser admission of the worst fragmentation.
  A single borrowed subview charges its own length on transfer. The new
  recovery representation holds zero chunk objects regardless of count.
* At most one 16 MiB envelope is being decoded per Video instance.
  262,144 entries at up to 80 bytes take 20 MiB. During vector growth
  the last old allocation can add 10 MiB. Each front patch needs at least
  eight wire bytes and at most 16 bytes of descriptor, hence at most
  32 MiB of those arrays. Owned payloads are disjoint parts of the same
  envelope and take at most another 16 MiB. These conservative sums
  deliberately count incompatible maxima together. The 2,000,000-clock
  limit is per envelope. No limit was increased.
* One immutable picture costs at most 64 bytes plus up to 512 four-byte
  slots and 512 lines. Each line uses either at most 704 × 4 software
  bytes or up to 768 structure and reference-count bytes, 1,536 bitmap
  and palette bytes and 704 front bytes. The image vector is cloned into
  an empty vector and uncovered lines are reserved exactly. This gives
  1,542,208 bytes per picture. Even counting shared predecessors twice
  gives four picture charges for two pending fields. The live prior
  reference aliases the newest woven image, and can retain one after
  retirement. Per-field pooled figures double-count shared pinned rows.
  Hardware-independent full frames are at most 1,441,792 bytes. During
  realization allow two presenter planes, an output, the JS return copy,
  temporary row references and the existing resolver's VDP1/VDP2 scratch.
  FIFO recovery serializes this work. The live software renderer, its
  planes, caches and resident history remain allocated.
* The three accelerated geometries are 320 × 224, 352 × 240 and
  320 × 448. The last also owns history and a motion destination.
  Compact input capacity is 448 × (512 + 704 + 1,024 + 292 + 12)
  plus the 1,800-byte directory and a CPU parity byte. The storage
  buffer excludes the parity byte. Per-geometry records cost
  (4 × width + 296 + 1,024) × height with another 448 × 8 bytes
  for motion lines. Add the 32-byte uniform and four-byte parity.
  Software geometries retain separate source textures and span history.
  The page constrains the canvas to 3,840 × 2,160 pixels by area.
  Bind groups, bundles, canvas swap images, backend staging and compiled
  pipelines have no exposed total byte cost here. Validation-only readback
  uses 256-byte-padded pitches. The 8,192-frame stereo Int16 Worklet ring
  takes 32 KiB with outstanding sends subject to the original capacity
  check. Unpaced finite-sink results cannot establish 1× audio behavior.

## Large legal streams

Injected [the same three legal packets](../experiments/issue-466/inject.mjs)
at 72–74, during double density. Each S-video window has 64 warmup
and 36 measured fields. Forward and reverse values below are milliseconds,
except for counts and bytes. These are fresh runs, separate from #466's
older and more severe results.

| Arm | Callback p50 | p95 | p99 | Empty samples | Peak Video linear bytes |
| --- | --- | --- | --- | --- | --- |
| Software | 3 / 3 | 5.2 / 6.2 | 7 / 7 | 0 / 0 | See periodic worker samples |
| Flow deadline defer | 2.1 / 2.3 | 30.2 / 40.5 | 46.8 / 61.1 | 0 / 334 | 46,333,952 |
| Forced shadow | 8.1 / 8.2 | 16.9 / 16.2 | 17.8 / 17.9 | 0 / 0 | 46,268,416 |
| Borrowed writes with flow shadow | 3.1 / 2.4 | 40.4 / 43.5 | 56.9 / 58.9 | 334 / 334 | 41,287,680 |
| Seal, split immediate | 3.2 / 3.3 | 6.7 / 8 | 10.1 / 11 | 0 / 0 | 36,241,408 |
| Seal, single, reserve | 3.7 / 3.4 | 6.1 / 8.4 | 6.5 / 10.2 | 0 / 0 | 36,700,160 |

The [separate instrumented passes](../experiments/issue-468/injections468.csv)
explain why borrowing alone failed. For the first injection, flow
restored a checkpoint in 7.1 / 9.3 ms including row resolution.
Restoring and reconstructing the 3,323,564-byte prefix together took
24 / 28.7 ms. New shadow replay took 3.7 / 4.1 ms, motion presentation
0.4 / 0.3 and live replay 0.7 / 0.7. The first field's callback took
50.3 / 52.8. The next fields inherited queue delay even with empty
prefixes. For the combined candidate, sender copy cost 0.6 / 0.8,
live replay including envelope copy 0.9 / 1.7, of which the Wasm copy
was 0.5 / 1.1. Sealing was below clock resolution / 0.1.
Validation, decode and apply share that live call. These nested intervals
cannot be summed. Periodic worker busy samples miss short spikes.
Observed maximum PCM post gaps in the uninstrumented large trials
were about 31 / 41 ms for flow and 22 / 21 for the combined candidate.
Two short windows with zero shortages cannot prove reliable audio.
The faster recovery also did not consistently beat software.

## Correctness and failure evidence

* The optimized candidate passed 1,276 native tests, formatting and Wasm
  Clippy. [The Wasm differential](../experiments/issue-468/sealed.txt)
  compares two independent builds over 1,710 fields with original guests
  and test fixtures. It checks register sets, held state at the video
  boundary, clocks, PCM, renderer and board bytes, presentation and
  restored continuity. The corrected probe freezes before checkpoint,
  save or framebuffer readback can resolve rows. It checks the actual
  pinned row count against the packet count and defers realization
  through the next replay or final owner release. Across 1,572 active
  fields it retained 344,558 row references. On 182 of those fields
  the renderer was replaced before realization.
* [Transition trials](../experiments/issue-468/transitions.jsonl) saved
  after sequence 72 and failed the next woven draw. Restoring the old
  history flag changed the first hash. With the correction, all eight
  hashes through sequence 80 matched software for each of device loss,
  invalid encoding and canvas unconfiguration. Six reset trials held
  consecutive pairs starting at 70 through 75 around the 8 MiB,
  8 MiB + 1 and 16 MiB injections at 72–74. Each delayed the first
  completion and withheld the second PCM admission until reset with
  both slots occupied. The first draw retired before the cancellation,
  both stale callbacks were suppressed, credits stayed ordered and all
  queues drained. All 96 subsequent native Clean readbacks matched the
  independent software renderer, including changed images.
* [Limits](../experiments/issue-468/limits.mjs) compares saved renderer
  and boundary bytes. Tested 8 MiB, 8 MiB + 1, 16 MiB, 65,537 tiny
  envelopes, a subview of a 16 MiB backing store, partial writes, reset,
  the exact count and clock limits, and atomic rejection of excessive,
  malformed and mismatched endpoint commands. Four 16 MiB transfers
  filled the actual sender and the next four bytes failed. The sender
  remained independent of subsequent source mutation.
* Chrome checked 14 guests × four filters × 16 fields, 14 × 24 with
  delayed queue notification, and four × 36 with injected parity.
  Raw source, woven and Clean readbacks matched exactly. CRT passed
  the inherited one-level maximum. The UI trial captured four distinct
  shots with 880 × 660 matching rectangles at DPR 2. The fullscreen flag
  was false. [Control results](../experiments/issue-468/controls.txt)
  include ordering, stale epochs, digital input, wake lock and mobile UI.
  Chrome actually emitted hidden, freeze, resume and visible around
  sequences 40–42 with 80 software and 78 candidate packets.
* Real device destruction, invalid encoding and canvas unconfiguration
  hit both sides of the former rotation boundaries, including held Prism,
  deep indexed rows, woven parity and delayed PCM. All 63 runs reached
  144 callbacks and credits with two slots at peak and empty final queues.
  The reducer compares 6,621 hashes from the first affected sequence
  through 143 to the matching software range. On view change the first
  attempt caught 29 and 30 where the inherited probe assumed 30 and 31.
  Require a consecutive pair containing 30. The separate earlier-order
  control deliberately holds the preceding notification and checks 29
  and 30. Peak sampled Video memory in woven faults was 36,831,232 bytes.
  Realizing a failed woven output took up to 10.1 ms.
* Twelve fault saves covered board, renderer, PCM, backup RAM, image,
  preview, step, restore and resume. Boundary probes also check reset
  cancellation and half-size parity. Four ordinary and sixteen injected
  port/view trials checked credit order, redraw, capture and safe stop on
  disconnect including silent close. The fixture backup remained
  identical across those 32 KiB comparisons.

## Presentation, sound and input

Each [observer row](../experiments/issue-468/presentation468.csv) joins
application sequences to the independent canvas stream and CDP screenshot
trace. Misses below are identities absent at both observers out of 90,
except the PCM-only delay series which uses capture alone. No delay is
injected into a software GPU fence. The repeated level test groups
three identical markers and every arm retained all 29 complete groups.

| Clean trial | Software misses | #466 misses | Combined misses | Software p99 | Combined p99 |
| --- | --- | --- | --- | --- | --- |
| Regular | 11 / 0 | 8 / 14 | 13 / 10 | 4.3 / 4.5 | 5.7 / 5.8 |
| PCM delay only | 10 / 15 | 14 / 12 | 23 / 18 | 26.7 / 26.2 | 31.8 / 27.3 |
| Completion delay only | 11 / 3 | 7 / 13 | 9 / 10 | 5.5 / 4.4 | 30.4 / 29.1 |
| Both | 10 / 17 | 28 / 25 | 26 / 22 | 26.6 / 26.3 | 54.8 / 56.2 |
| PAL | 0 / 0 | 0 / 1 | 1 / 1 | 5.8 / 5.5 | 6.5 / 2.7 |

Delaying actual PCM delivery by 24 ms every ninth sequence creates
two closely spaced admissions. GPU notification delay adds another
24 ms after queue join on the same sequence. Neither of the next two
Machine credits can bypass that older field. In the joint trial flow
submitted the next private work before the previous PCM post ten times
per window. Single did so zero times. Flow had 11 / 9 subsequent draws
before the prior queue join versus zero for single with reserve. The
latter still reached two occupied generations. Application gap p99
was 69.9 / 70.7 versus 41.2 / 41.3 in software. No samples underflowed
in those four windows. No extra audio buffering was used.

Without reserve the single arm missed 27 / 27. Reserve waited 25 / 27
times and reduced that count only slightly. The median interval to the
next draw for a missed marker was 8.5 / 9.3 versus 18.1 / 17.1 for one
seen. All 26 / 22 missing markers had no intervening traced DrawFrame
within the expanded clock interval. Capture p99 for survivors increased
from 21.3 / 20.1 without reserve to 35.3 / 37.9 with it. Phase missed
24 / 23 and bank 22 / 23. A tick alone cannot certify a new texture or
an observed transition. Callbacks remain ordered even when a browser
presents or samples only one of two updates.

Using peripheral clocks and cumulative packet lengths, the reducer locates
the first stereo sample of each field even when Sound splits or combines
packets. It estimates play time from actual page receipt of the Worklet
acknowledgement plus the preceding samples in that ring at 44.1 kHz.
In the joint trials median callback minus that estimate was −64 / −54 ms
software and −80 / −80 combined. Median capture minus estimate was
−52 / −39 and −70 / −68. Acknowledgement p99 after post was 0.2 / 0.2
and 0.2 / 0.3 ms. Worker-clock comparisons allow 0.31 ms as in #466.
That allowance does not cover sampling, scheduling, compositor trace
offset error, the 2.90 ms render quantum, device buffering or missing
images. These are software timing estimates. There was no physical
scanout or acoustic measurement.

On loaded mixed Clean, all eight inputs per window reached application
callbacks. With both observers, software capture and trace each missed
2 / 1 changed markers of 64. The candidate lost 4 / 0 at capture and
28 / 32 in the trace. Capture saw 6 / 8 input identities and the trace
saw zero in both trials. Capture alone lost 10 / 10 changed markers.
Trace alone lost 23 / 26. Without either observer, combined field p99
improved to 3.0 / 2.5 versus 5.2 / 5.1, yet input-to-callback p99 was
21.6 / 20 versus 18.9 / 16.6. Under stress with both observers the
candidate lost 2 / 1 markers and software zero. The sparse pair lost
0 / 5 versus 0 / 1. Treat variations in observer cost and initial
phase as material at these sample sizes.

### Separating resize and input phase

Mixed follows a repeating 448, 448, 224, 224 sequence. The eight input
transitions spaced eight fields apart all coincide with the first
448-line field. In the original two mixed trials the trace saw only
2 / 0 of 16 first 448-line fields but 15 / 16 of 16 second ones. The
[geometry diagnostic](../experiments/issue-468/geometry.mjs) repeats
that schedule and shifts the events one field. It also tries a fixed
Clean backing rule that duplicates each 224-line row vertically and
leaves the 448-line picture alone. This removes the height transition
without a new pass. All 256 additional mixed, size, parity and moving
readbacks matched the integer nearest-neighbour reference exactly.

| Mixed Clean, 64 fields | Trace misses | Capture misses | Inputs in trace out of 8 |
| --- | --- | --- | --- |
| Software | 0 / 8 | 0 / 8 | 8 / 8 |
| Combined | 28 / 27 | 12 / 9 | 3 / 5 |
| Combined, doubled | 16 / 11 | 16 / 11 | 7 / 6 |
| Software, shifted | 5 / 1 | 5 / 1 | 6 / 8 |
| Combined, shifted | 30 / 26 | 3 / 8 | 8 / 7 |
| Doubled, shifted | 12 / 14 | 12 / 14 | 7 / 5 |

Moving the event phase substantially changes the apparent input loss
even when the total trace loss stays high. Stable geometry reduces the
disagreement between observers. It doubles progressive canvas area
and still loses too many markers to adopt. A missing trace screenshot
cannot identify which browser layer dropped or coalesced an update.

## Warm paths and sustained work

After 340 warmup fields, two 120-field moving Clean windows gave
1.2 / 1.3 ms software medians and 1.8 / 2.0 combined. The candidate's
p95 was 4.2 / 2.6 versus 3.4 / 3.1 and p99 4.5 / 2.8 versus 4.2 / 3.4.
Moving S-video medians were 1.7 / 2.3 versus 1.7 / 2.5. Held Prism
reused all 120 outputs per window. Early Prism reused all 36 after
12 warmup, with Clean p99 1.2 / 0.9 versus software 4.3 / 3.0.
Retained output alone cannot represent the cost of moving sprites.
Two additional isolated forward/reverse moving Clean series returned
software medians 1.1 / 2.0 then 2.1 / 1.0, combined 2.5 / 2.3 then
1.9 / 2.3. Combined p99 exceeded software in all four comparisons
(5.0 / 5.2 then 5.3 / 4.9 versus 3.0 / 3.6 then 4.6 / 4.0).

In the first warm Clean pair the combined path used 120 submissions
and validation/queue joins per window with 26,624 uploaded record
bytes, 26,744 bytes of JS staging copies including parity, 573,440
tracked texture and 1,723,912 storage bytes. No new draw preceded the
last join. Median replay was 0.3 versus software 0.4. Packing, JS
directory scan, upload, acquisition and submit individually often
rounded to zero. Queue callback 0.8 / 0.7 overlapped validation
0.3 / 0.2. The critical interval after launch was 0.9 / 0.8.
In separate timestamp-query trials the sparse compute and draw each
reported about 0.07 ms median, with visibly quantized results.
Readback and waiting to reuse query storage perturb this probe. These
values cannot isolate a precise sub-millisecond hardware difference.
Page ready was 100–102 versus 89–97 ms. Periodic Video Wasm samples
showed about 14.0–14.2 MB versus 13.0 MB, with busy fractions around
2.1% versus 2.5–3.1%. Outer export timing omits JS, browser and GPU
CPU work. There is no total CPU or power estimate.

The 96-warmup ablations exercised the rebuilt #462 single encoder, #464
single/phase/bank, #466 immediate/defer/deadline, sealed split, reserve,
single and combined. Split took 240 submissions for 120 sparse fields,
single 120. Both still had 120 final queue notifications, with no
measured draw-before-join. Split seal medians were 1.9 / 2.0, single
2.0 / 2.2, combined 3.2 / 2.9, flow deadline 2.1 / 1.8 and software
2.8 / 3.0. Earlier windows include startup effects and the marker
workloads add overhead. Compare within each counterbalanced series.

| 480-field paced S-video | Software p50 | Combined p50 | Software p99 | Combined p99 | Software empty samples | Combined empty samples |
| --- | --- | --- | --- | --- | --- | --- |
| Mixed | 3.4 / 3.1 | 2.7 / 2.8 | 5.2 / 5.0 | 5.8 / 6.0 | 0 / 772 | 764 / 783 |
| Stress | 3.3 / 3.5 | 2.8 / 2.3 | 5.8 / 7.2 | 5.7 / 5.8 | 976 / 753 | 1,541 / 168 |
| Sparse | 2.3 / 2.3 | 2.2 / 2.3 | 7.5 / 7.1 | 4.9 / 5.2 | 996 / 831 | 1,020 / 1,651 |

All sustained windows averaged 59.4–59.7 fields/s with zero drops.
Mixed uploaded 96,670,076 record bytes per window. The peak reported
mixed texture allocation was 2,293,760 bytes, storage 2,892,296 and
pinned images 1,554,652. The extra full compact CPU staging copy cost
96,670,556 bytes per window. The separate 96-field timed SH-2 trials
had software p99 4.8 / 5.1 versus 6.7 / 6.0. Empty-ring probes in
180-field timed stress windows recorded 928 / 1,071 missing samples
versus 1,226 / 1,214 combined with maximum combined callback gaps
57.4 / 64.3 ms. Periodic shortage reports can combine multiple empty
quanta. Guest PCM equality and browser continuity are distinct tests.

Clean indexed RGB555 and RGB888 (four and eight bits) and rotation
each activated 14,336 GPU rows per 64-field trial. Hardware Lab median
was 2.4 / 2.4 versus 3.2 / 3.1 software. Rotation median was 3.5 / 3.3
versus 3.6 / 4.1 but p99 4.9 / 5.8 versus 4.4 / 5.3. Eight-bit RGB888
improved the median from 4.3 / 2.7 to 2.1 / 2.2. Four-bit RGB555
regressed at p99 from 4.9 / 3.2 to 6.1 / 6.1. No general speedup
can be inferred from the most favorable guest.

## Capacity, browsers and decision

The unpaced runs use the inherited finite audio sink and fixed field count.
Reserve mistakes that sink's accumulated queue for usable playout slack.
In the capacity mixed trials it waited 81 / 85 times per 120 fields,
9.7 ms median when waiting. The estimated median reserve exceeded 1.6
seconds. It achieved 145 / 129 fields/s versus 555 / 543 software,
980 / 1,029 on #462 and 662 / 662 flow. A separate counterbalanced
ablation isolated the cost. The two middle columns retain full recovery.

| Unpaced S-video, fields/s | Software | Sealed split | Sealed single | Single with reserve |
| --- | --- | --- | --- | --- |
| Mixed | 561 / 536 | 1,034 / 1,043 | 1,038 / 1,019 | 200 / 169 |
| Moving | 524 / 514 | 1,353 / 1,371 | 1,341 / 1,345 | 196 / 294 |
| Eight-bit RGB888 | 501 / 498 | 1,002 / 1,006 | 1,020 / 1,019 | 139 / 139 |
| Rotation | 617 / 619 | 661 / 676 | 675 / 680 | 127 / 185 |

The [worker lab](../experiments/issue-468/lab468.csv) compares 36
ordered operations with two credits and 31 levels. This isolated
probe substitutes a constant 20 ms estimate for Worklet feedback.
Chrome regular 50 / 60 Hz misses changed from 6 / 5 immediate to
3 / 4 with spacing. Paired misses went from 13 / 14 to 9 / 8.
Paired 60 Hz median receipt rose from 0.7 to 9.4 ms, and from 0.9
to 9.6 without observation. These are producer schedules on one host.
No alternate physical display rate was controlled.

Firefox 146.0.1 exposed a non-fallback adapter with blank vendor and
architecture. The 24-field parity Clean check passed. Two integrated
moving Clean trials achieved 60.1 / 59.9 fields/s with zero empty samples
versus software 32.6 / 33.4 and 39,351 / 36,791 empty samples. Combined
callback p99 was 47 / 50 ms. One page timestamp precedes worker
retirement by 1 ms on integer clocks. The reducer allows that one tick
across Firefox clocks and checks same-worker order strictly. Firefox
lab paired 60 Hz reserve missed 14 levels versus 12 immediate.
Playwright WebKit 26.0 reported no adapter in all four attempts.
No attached ADB device was available for this run. There is no new
foreground phone, power, OS wake-lock or physical fullscreen evidence.

For Saturn playback retain the sealed output idea for further experiments.
A successor should test it without reserve, reduce the compact copy,
and address canvas replacement and producer gaps with real audio.
The wire-only change saved memory but did not remove prefix costs or
meet the tail and audio gate. The scheduling and render changes failed
the matched adoption requirements. The existing mobile CRT discrepancy
and foreground device gaps remain deployment blockers. No production
switch, UI toggle, release sign-off or umbrella closure follows from
this evaluation.

## Performance after the save correction

Rebuilt the candidate with separate sealed history across saves and
the pinned-row counter. All 112 build hashes matched. Repeated the
entire large, warm, delayed and sustained Chrome series on the same
M4 Max setup, with real AudioWorklet pacing and a new page per arm.
Each group ran forward then backward. Of 52 windows, 24 served the
corrected flow468 Wasm (`980361305ae3`) and worker (`bd0e60a28a48`).
Two of those used borrowed writes with shadow recovery. The other 22
sealed output with recovery enabled. The timing runs exercise normal
field sealing. The separate transition trials above cover actual saves
and failures.

The [window table](../experiments/issue-468/corrected-results468.csv)
reports the two orders separately. Each cell below gives forward /
reverse callback latency in ms. CRT uses S-video.

| Workload | Software p50 | Combined p50 | Software p95 | Combined p95 | Software p99 | Combined p99 |
| --- | --- | --- | --- | --- | --- | --- |
| Large parity CRT | 3 / 3.8 | 2.3 / 2.8 | 9 / 8 | 5.6 / 6.6 | 11.3 / 9.6 | 8 / 8.6 |
| Moving Clean | 1.4 / 1.2 | 2.5 / 2.2 | 2.6 / 3.8 | 3.9 / 2.9 | 2.9 / 4.4 | 5.3 / 3.8 |
| Moving CRT | 1.8 / 0.9 | 1.9 / 3.1 | 2.7 / 1.2 | 3.3 / 5.5 | 3.4 / 24.1 | 4.5 / 6.3 |
| Held Prism Clean | 1.3 / 1.5 | 1.4 / 1 | 2.1 / 2 | 2.2 / 2.2 | 2.4 / 2.2 | 2.4 / 2.7 |
| Held Prism CRT | 1.5 / 1.6 | 1.6 / 1 | 2.2 / 2.1 | 2.7 / 1.1 | 2.7 / 2.2 | 3 / 1.3 |
| Joint delay Clean | 3.7 / 3.6 | 2.1 / 2.7 | 26.2 / 26.1 | 51.8 / 51.8 | 26.7 / 26.9 | 53.8 / 52.8 |
| Sustained mixed CRT | 3.2 / 3.5 | 2.2 / 2.2 | 4.9 / 4.6 | 4.6 / 3 | 5.9 / 4.9 | 6.3 / 3.6 |
| Sustained stress CRT | 3.5 / 3.5 | 2.3 / 2.8 | 4 / 4.2 | 3 / 5.4 | 4.1 / 4.5 | 4.4 / 7.1 |
| Sustained sparse CRT | 2.1 / 2.2 | 2.2 / 2.2 | 4 / 4.1 | 5 / 3.6 | 4.2 / 4.3 | 7.6 / 5.3 |

With the [same three injections](../experiments/issue-468/corrected-injections468.csv)
at 72–74, #466 flow deadline defer reached p99 of 44.5 / 45.9,
forced shadow 32.6 / 28.7 and borrowed writes with shadow 43.2 / 48.9.
Split seal reached 9.3 / 9.7. The combined path peaked at 36,110,336 /
36,241,408 Video linear bytes versus 46,333,952 in both flow trials.
All 12 large windows recorded zero empty samples. With 36 measured
fields, p99 is the maximum. These trials support the reduction in
replay stalls but establish no audio advantage.

After 340 warmup fields the candidate reused all 120 held images per
window. Moving sprites required 120 completed draws per window.
The software CRT outlier in reverse order and the changing Clean tail
ordering limit conclusions about p99. The moving median disadvantage
persisted across both filters and both orders.
Moving Clean had 48 / 1 empty samples combined versus 0 / 0 software.
Moving CRT had 0 / 131 versus 125 / 714.

In the joint delay trial, [capture and trace](../experiments/issue-468/corrected-presentation468.csv)
both missed 10 / 14 of 90 Clean markers on software, 25 / 23 on phase,
23 / 29 on bank, 23 / 24 on flow, 25 / 20 on single without reserve
and 27 / 25 on combined. Combined callback p99 reached 53.8 / 52.8 ms
versus 26.7 / 26.9 on software. Even among markers seen by capture,
p99 rose from 19.4 / 19.1 without reserve to 36.8 / 36.7 with it.
No trial in this group had an empty ring. The misses describe browser
observation under delayed PCM delivery and GPU notification. They
cannot establish physical scanout.

The sustained windows ran at 59.5–59.6 fields/s for 480 measured
fields after 80 warmup. Mixed had 727 / 1,081 empty samples combined
versus 0 / 1,026 software, stress 1,186 / 1,090 versus 1,893 / 878 and
sparse 762 / 617 versus 731 / 1,185. All 52 windows reported zero
drops. Lower mixed and stress medians came with variable shortages
and worse stress and sparse p99 in both orders.

**Retain software.** Sealing still merits investigation for woven
recovery. The corrected candidate fails the warmed latency, delayed
delivery and sustained tail requirements. These desktop results leave
the mobile CRT and foreground device blockers open.

## Reproduction

The upstream application is identical to `bac0b59a2151351bbde5c7e96671b16bc56a7408`
at this Run's input `5f89102c83de2b7d57a02a64a37d508f51294f26`.
Rebuilt the frozen controls including #462, corrected #464, #466 and
software. Matched the previous manifest and verified the candidate
Wasm and generated JS against a second build. The [asset manifest](../experiments/issue-468/SHA256SUMS)
pins the corrected files, including the additional Clean shader host variant.
The original performance and fault records use the
[earlier hashes](../experiments/issue-468/pre-fix.sha256) for the three
changed assets. The original 489-window archive remains unchanged.
The [corrected records](../experiments/issue-468/corrected.jsonl.gz)
use the current manifest directly. The reducer checks both Wasm and JS
package hashes and the worker on every flow468 rerun. It also matches
each trial to the original Chrome label, order, mode, tree, filter,
warmup and measured length. The two archives have overlapping labels,
so keep their tables separate.
PGO reported stale counts. Used Apple M4 Max, macOS 27.2.1, headless
Chrome 159.0.8154.113 with GPU enabled, non-fallback apple/metal-3,
Node 26.12.1, Playwright 1.58.2, Rust 1.100.0, wasm-bindgen 0.2.129
and Binaryen 127. New code and data stay in the archive. The inherited
build writes ignored guest media under web and uses local target trees.

Check the archived [raw records](../experiments/issue-468/records.jsonl.gz)
from the repository root with Python and the adjacent #462 and #466
reducers. JSON lines are pairs of series name and original result.
The [main CSV](../experiments/issue-468/results468.csv) has one row
per integrated trial. Retain sequence arrays and actual hashes in the
raw records. The archive check also reads `sealed.txt` and
`transitions.jsonl`. In the latter, each retirement records sequence,
epoch, injected bytes, completion, cancellation and continuity. The
checked rows pair sequence and field with Clean and software hashes.
Worker prefixes, marker, injection and diagnostic hooks
can change served assets. Quantiles use nearest rank. Read timeline,
PCM, dependencies, observer and phase arrays as in #466. Ownership
appends replay, pack, reserve estimate, opportunity wait, copied staging
bytes, commands, validation, completion, submit, acquire, upload bytes,
field duration and texture retries, plus the stage object in breakdown
trials. Sealed arms report total replay input in streamBytes, freeze
time in streamMs and the conservative pinned output charge in streamImage.
No chunk or checkpoint bytes are charged to the sealed path. Zero or
blank counters can indicate unavailable instrumentation, especially
software GPU storage and per-field memory.

```sh
e=experiments/issue-468
python3 "$e/results.py" --archive --complete
for table in results468 presentation468 injections468 lab468 \
             corrected-results468 corrected-presentation468 corrected-injections468; do
    cmp "target/$table.csv" "$e/$table.csv"
done
```

For fresh trials use a clean target directory, [the project prerequisites](setup.md),
the above tools, browser binaries and the cached Chromium 145 shell.
Use the local Playwright WebKit launcher if needed. The [driver](../experiments/issue-468/windows.mjs)
runs each matched group forward then backward with new pages. Separate
correctness, instrumented diagnostic, timestamp and performance windows.
Avoid concurrent compilation or other browser loads during timing.
The benchmark server omits nonessential assets and logs expected 404s.

```sh
npm ci --ignore-scripts
mkdir -p target
cargo install --offline --locked --root target/cli wasm-bindgen-cli --version 0.2.129
export PATH="$PWD/target/cli/bin:$(dirname "$(rustup which --toolchain 1.100.0 rustc)"):$PATH"
e=experiments/issue-468
sh experiments/issue-466/build.sh
sh "$e/build.sh"
sh "$e/manifest.sh" >target/build468.sha256
diff "$e/SHA256SUMS" target/build468.sha256
```

For the corrected performance comparison alone, continue from the
manifest check with the following commands. The reducer writes the
compressed records and three `corrected-` tables under `target/`.

```sh
sh "$e/sweep.sh" large warm delayed sustain
python3 "$e/results.py" --corrected
```

For the full original suite on a fresh build, continue from the same
manifest check with these commands.

```sh
(cd target/work468 && cargo fmt --check && cargo test --locked --lib &&
 cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings)
sh "$e/layout.sh"
node "$e/limits.mjs" >target/limits468.jsonl
node "$e/probe.mjs" differential >target/differential.txt
node "$e/sealed.mjs" >target/sealed.txt
sh "$e/sweep.sh" verify overlap states ui largecheck
sh "$e/faults.sh"
sh "$e/performance.sh"
sh "$e/browsers.sh"
python3 "$e/results.py" --complete
```
