# Independent WebGPU output and bounded recovery

Related to #466, #138 and #288.

**Keep software playback.** Private rendering can get ahead of audio
admission without copying a whole image. Recovery now accepts the large
legal packets that stopped [#464](gpu-rendering-issue-464.md). Neither
gain clears the release gate. Delayed trials lost more changed identities
at both observers, streaming produced long stalls and audio starvation,
and the physical Android CRT comparison failed. The
[prototype and evidence](../experiments/issue-466/) stay outside the
shipped application. No new user controls or performance-based dispatch.

## Experiment design

The integrated series contains **544 windows and 47,168 measured fields**,
including the 16 matched phone windows. Lab, additional browser and
phone diagnostics, and fault injections are separate. The frozen input was `3dd26a16a614d253d1132a14f357d401e6675391`.
The application inputs match `a7747508`. Rebuilt software and the
archived controls through **corrected** #464, including its paused
redraw and Machine port fixes. Checked the rebuilt manifest against
#464 and the served Wasm and display modules against the
[new manifest](../experiments/issue-466/SHA256SUMS). The
[patch](../experiments/issue-466/flow.patch) applies to the #464
bank tree. All new arms share stage's optimized Wasm. Inherited
profile-guided builds reported stale counts. No #464 timing samples
are pooled here.

Chrome 159.0.8154.113, headless with GPU enabled, Apple M4 Max,
macOS 27.2.1, non-fallback apple/metal-3. Rust 1.100.0,
wasm-bindgen 0.2.129, Binaryen 127, Node 26.12.1, Playwright 1.58.2.
Original project guests and MIT fixtures, including Hardware Lab and
Prism Courier. No private game or firmware inputs. The
[driver](../experiments/issue-466/windows.mjs) opens a fresh player
per window, runs arms forward then backward, with the same guest,
warmup, clocks, PCM, filter, workload and Worklet within each comparison.
The measured field ranges exclude warmup. Capacity runs remove pacing
and use the inherited finite sink. Readbacks, timing queries and
observer trials are separate. All timing below is in ms unless specified.
Pairs are the two trials of one arm in execution order.

| Label fragment | Work done |
| --- | --- |
| off | Frozen software |
| prior | Includes rows64, delta, tiled lab, guard and immediate #462 controls |
| encode…stage | Corrected single submission, also tried pair |
| stage…phase | Corrected direct worker, split submission and #464 phase wait |
| phasebank | Two extra destinations, one full copy per update |
| flow | Private versioned destinations, immediate draw after admission |
| defer | Move the queue completion request to the next task or second draw |
| deadlinedefer | Integrated candidate, adds the owner-local opportunity rule |
| allstream | Force the overflow recovery representation on every field |

## Ownership and failure order

1. Machine waits for the existing two-field capacity, emulated cadence
   and sound path. It advances the guest, copies borrowed video chunks
   into ordered transferable buffers and emits a boundary. Sound produces
   PCM in order. The page can block on real audio admission before
   releasing the matching canvas operation. The producer consumes a
   returned slot when due. It never advances on a browser pulse.
2. The document-created Video Worker validates the stream and replays
   it against its own state. It captures the immutable row records,
   motion inputs and recovery prefix. A borrowed arena upload must be
   consumed before memory can grow. The early pass may run before PCM.
   A version with its own destination can release replay capacity once
   captured. Without one, even a held packet waits for its canvas turn.
   This receipt releases transport bytes. It cannot release the Machine
   field by itself.
3. Keep the canonical row records, weave and history in queue order.
   Alternate the **write binding** of the progressive compute pass
   or motion output per geometry. If the previous pass changed rows P
   and this one writes Q, only P minus Q needs copying to the alternate
   destination. Coalesce adjacent ranges. By induction the two versions
   already agree outside P. Initial and discontinuous uploads must
   populate the relevant rows. No reader samples a different sequence,
   epoch or version. Only two fields can own versions. A third needs
   the first page acknowledgement, by which time its draw is retired.
   Stale operations discard private work and drain. The local cancellation
   path also supplies the expected CPU packet shape.
4. A FIFO serializes canvas use through submission, independently of
   completion. After admission and the preceding canvas turn, check
   the latest worker rAF time and measured period. Wait only if a draw
   already occurred since that tick and the predicted next opportunity
   is within 5 ms. Race a timer against that tick. This estimate can
   miss and a timer can overshoot. No useful ticks means no such wait.
   Repeated acquisition can return the same texture. Neither drawing
   nor a tick identifies a browser swap.
5. Each private scope is popped before another pass can own it.
   The final draw uses same-queue ordering and its own validation scope.
   A MessageChannel task requests a queue watermark, or a second pending
   draw requests it immediately for both. Either way the promise covers
   all preceding queue work and drains a lone field. This defers the
   request without inserting a CPU wait between GPU dependencies.
   A task that runs late can include unrelated work. On real failure,
   propagate loss or validation errors in retirement order, conservatively
   reconstruct affected successors and prime the live software presenter.
   No independent success may bypass a failed predecessor.
6. Only after real completion and validation (or ordered retained reuse
   or recovery) can the page deliver the callback and return its credit.
   Machine requires both receipts. Keep actual readback and drain barriers
   for inspection, pause, state, reset and teardown. A late redraw must
   respect the in-flight generation and latest view. A disconnected port
   can require safe stop. Earlier application acknowledgement would release
   an image or journal still needed by a failing draw. A pixel map alone
   provides insufficient evidence for this acknowledgement.

This leaves CPU-visible VDP memory, partial writes, beam timing,
registers and held reads on the original guest path. A GPU wait on a
timed SH-2 read would add a new dependency. The experiments cover
supported indexed rows, rotation and motion reconstruction with exact
software rows for unsupported operations. They do not implement general
VDP1 execution on the GPU.

## Recovery bounds

Replayed [the original generator](../experiments/issue-464/limits.mjs)
on exp and stage, then compared complete saved renderer bytes and video
boundaries with independent live replay in the
[new checks](../experiments/issue-466/limits.mjs).

| SRV2 bytes | #464 recovery | Wire | New recovery and replay |
| ---: | --- | --- | --- |
| 8,388,608 | accepts | accepts | exact |
| 8,388,609 | stops | accepts | exact |
| 16,777,216 | stops | accepts | exact |
| 16,777,217 | stops | rejects | rejects |

The wire cap includes the four-byte magic. The decoder validates the
whole chunk before applying it. The limits of 262,144 commands and
2,000,000 aggregate clocks are per envelope. Exercised both endpoints
and their first invalid values, truncation, 4,097 tiny chunks, a borrowed
subview, partial progress with a write, reset and an artificially inflated
base charge. Re-cutting wire bytes could split commands or lose atomic
validation. Instead, stream **whole validated commands via existing
replay** into a second deterministic renderer when a prefix no longer fits.

Normal recovery still rotates at the next field boundary after 32 fields
or 4 MiB. A byte overflow, entry overflow, subview retaining a larger
buffer or oversized sealed base triggers reconstruction. Restore the
immutable base, replay through the prior field, prime presentation history
where applicable and replay the partial prefix. Consume subsequent
packets once on this shadow alongside live replay. At the matching field
count keep only the exact presented bytes until retirement and free the
shadow. Start a new base for subsequent work. Earlier owners retain their
pins. Invalidation frees partial state. There is no change to the WebGPU
path and no demand to drain previous fields before a fault.

| Resource | Accounting and residual risk |
| --- | --- |
| Two pinned segments | At most 8 MiB charged base and 8 MiB journal each, 32 MiB total retained payload. At most 4,096 chunk references and 32 field ends per segment. Include plane table capacity, nonzero 4 KiB blocks and conservative charges for shared row references. |
| Streamed fields | Up to two RGBA outputs, each at most 704 × 512 × 4 = 1,441,792 bytes. One active shadow, including its independent planes and presenter. Prefix work at most 4,096 envelopes and 8 MiB per reconstruction. Each normal pinned recovery may replay its own prefix. |
| Transport | The unchanged synchronous sender caps posted minus acknowledged bytes at 64 MiB across pending work. Even one field cannot exceed the remaining allowance before its receipt. Empty four-byte envelopes alone give a loose 16,777,216-message bound. Headers and message objects are extra. |
| Transient work | Borrowed source and owned transfer can coexist. Replay crosses Wasm memory and allocates command vectors, patch vectors and owned payloads. At least eight encoded bytes per patch, fewer than 2,097,152 patches per envelope. Shadow and live calls run serially. Restoration, expanded planes, previous and new pages during seal, state serialization, motion buffers, upload staging and retained Wasm capacity all cost extra. |
| Measurements | `peakPool` samples charged pool plus the current streamed image. A sibling image may also be live. `peakLinear` samples Video Wasm size, not allocator use. Texture and storage estimates exclude driver and browser allocations. No process RSS guarantee. |

The [transport probe](../experiments/issue-466/transport.mjs) used the
actual sender and a MessageChannel. Four consecutive 16 MiB packets
arrived in order with their original contents despite source reuse.
Live and shadow saved states and boundaries matched. A further four-byte
envelope hit the sender limit without a receipt. This isolates the
byte ceiling without advancing clocks or manufacturing field receipts.

The base charge is checked **after** sealing. A fresh oversized base is
materialized then freed without pinning. Allocation can fail before that
check. There is no proof that every possible guest field fits the
pre-existing transport allowance or that replay meets a wall-time bound.
A legal wire packet within transport capacity no longer fails solely on
the journal limit. This is narrower than proving every possible guest
and resource combination safe.

The [large injection](../experiments/issue-466/inject.mjs) adds actual
last-page VRAM operations before the ordinary chunk, in successive sizes
8 MiB, 8 MiB + 1 and 16 MiB. Both paths receive identical video commands.
This stresses transport and rendering without synthesizing guest CPU writes.
With normal rendering on parity at sequences 72–74, stock p99 was
12.3/14.7, flow 76.4/86.1, always streaming 63.6/58.1. Always streaming
also cost 30.2/29.9 at p50 versus 2.8/3.2 with bounded prefixes.
Underflow counters rose by 0/0, 334/334 and 2,837/3,593 respectively.
Video linear memory reached 46,399,488 bytes in the flow windows and
48,627,712 during woven fault tests. Sampled streaming work reached
47.6 ms there. On ordinary rotation failures, maxima were 6.3 ms to
restore and 23.5 ms to rebuild. These costs can exceed a field budget.

Separate recovery-enabled `largecheck` windows read back sequences
64–99 under both flow and forced streaming. Each ran Clean, S-video,
composite and RGB. The ordinary flow switched to streamed images
only on 72–74 (woven even, odd, even) and returned to the journal
for the remaining 25 fields. The independent software renderer replayed
the same injected commands. All 288 raw presentations, including
128 additional woven framebuffer comparisons, matched exactly.
All 72 Clean outputs matched exactly. Maximum CRT channel error was
one for each filter. Every measured callback was direct with no
recovery failure. These diagnostic timings are excluded from the
performance comparison above.

## Delivery and overlap

The [presentation table](../experiments/issue-466/presentation466.csv)
reports first sightings by canvas capture and Chrome trace screenshots.
The marker encodes the field identity in both players. Align clocks with
the trace offset, count each identity once per observer and also report
repeats, reversals and misses from the union. The matched 90-field
windows begin after 40 warmup fields. Observed latency is relative to
production start and conditional on being seen. Software and GPU used
the same probes. Even the bare control keeps markers and a page clock.

| Missing changed IDs per 90 | Software | #464 phase | Flow with deadline and deferral |
| --- | --- | --- | --- |
| Both observers enabled, nominal 60 Hz | 0/19 | 2/9 | 0/0 |
| Both, nominal 50 Hz | 0/0 | 0/1 | 0/0 |
| Capture only | 2/0 | 0/3 | 0/0 |
| Screenshots only | 0/0 | 0/14 | 0/2 |
| Delayed PCM delivery and GPU retirement, both | 12/16 | 25/27 | 26/28 |

In the regular 60 Hz pair, capture p50/p95/p99 was 12.1/14.7/17.6
then 8.9/22.6/23.2 for stock, 8.4/11.2/15.7 then 9.0/11.8/13.0
for flow. In the corrected delayed trials capture p99 was 21.4/21.0
stock versus 19.6/19.7 flow. Trace p99 was 23.1/22.7 versus 21.5/20.9.
The lower flow tails exclude substantially more missed identities.
No identity reversals. Every held run observed all 29 complete
three-field groups. Capture and trace each recorded 58 additional
samples on stock versus zero on both GPU arms. Repeated samples of an unchanged identity are
expected. The GPU can retain the previous output while software draws
it again. Both paths must still produce every field and PCM block.
With markers but neither image probe, application p95
was 5.0/5.9 stock and 3.7/4.2 flow. With both probes it was 5.9/5.8
and 4.1/3.6 respectively. Different coverage across observer configurations, host variability
and unresolved browser coalescing preclude a scanout inference.

The original delay ran after submission and only held up page
acknowledgement. The [new probe](../experiments/issue-466/pcm.mjs)
waited 24 ms **before** calling the player audio path every ninth
sequence. All ten targeted packets per run contained PCM. Page receipt
to actual Worklet port send p95 was 24.4–25.2 across the eight runs.
Send to acknowledgement arrival p95 was 0.1–0.2. GPU arms also
held retirement for 24 ms after the queue join on those sequences.

Flow and bank each submitted the **next** private pass before the
preceding packet's PCM send ten times per delayed run, versus zero
with phase, allowing 0.31 ms for inter-worker clocks. Flow's own
private submissions before send numbered 20 versus 10 for phase.
GPU runs had 80 real sends per 90 sequences, stock 90. Empty packets
have no send to compare. Flow copied zero stale bytes at p99 versus
286,720 for bank. In mixed Clean queues the tracked texture peak
fell from 4,014,080 to 3,153,920 bytes, still above phase's 2,293,760.
In delayed flow runs 13/19 next draws preceded the prior completion
join. Application p99 was 52.7/53.6 versus 26.2/26.1 software.
The combined delays prevent attribution to a single wait. Normal
warmed moving playback had **zero** such overlapping draws. Extra
private independence buys little in that case.

### Input and audio alignment under load

Each Clean run used 80 warmup and 64 measured fields with eight input
events. Mixed and stress ran in stock/flow/flow/stock order with both
observers (`inputs`), capture alone (`stream`), screenshots alone
(`screens`) and neither (`bare`). Mixed alternates 224 and 448 lines.
Sample its screenshot marker at 8/448 of the visible height, inside
the top 16 lines at either density. The original final-height scale
could land at the marker edge. An intermediate probe at row four of
that scale returned all zeros on some software traces and failed
validation. Only the corrected mixed runs enter the tables. Input
latency ends at first sighting of the field carrying the input and
excludes missing events. It does not measure game reaction.

Remote Sound can trail Machine or combine several fields. For each
field, locate its first stereo sample in the cumulative ordered PCM
stream using the previous field's peripheral clocks × 44,100 divided
by 26,874,100, rounded down. Include warmup in the count and retain
later posts for the last measured fields. At unity rate, estimate
the sample's time at the front of the Worklet ring as acknowledgement
arrival plus the duration of samples ahead of it (reported queue minus
packet length plus offset in packet). The `AV` columns subtract this
estimate from the application callback, capture or aligned screenshot.
Negative values mean video leads. The `MinusPost` columns reference the
actual send of that same packet. Acknowledgement transit, render quantum
and browser sampling add uncertainty. These are software timings with
no acoustic or physical scanout measurement.

| Both probes, per 64 fields | IDs missed by both | Inputs seen by capture (of 8) | Input to capture p50 | Capture AV p50 | Screenshot AV p50 |
| --- | --- | --- | --- | --- | --- |
| Sparse stock | 0/0 | 8/8 | 27.9/28.9 | −53.2/−39.2 | −36.4/−38.4 |
| Sparse flow | 13/0 | 7/8 | 17.4/32.2 | −24.6/−28.7 | −23.0/−27.5 |
| Mixed stock | 0/9 | 8/8 | 23.2/17.6 | −53.0/−22.9 | −52.9/−22.1 |
| Mixed flow | 8/7 | 6/8 | 18.1/17.4 | −35.6/−36.7 | −20.3/−23.1 |
| Stress stock | 4/0 | 8/8 | 32.3/31.9 | −35.3/−35.9 | −34.9/−35.3 |
| Stress flow | 7/0 | 6/8 | 32.8/28.6 | −27.1/−27.5 | −25.7/−25.7 |

In the dual-probe mixed flow runs, screenshots missed 18/30 IDs
and saw only 5/1 input markers. With screenshots alone, mixed
missed 6/13 IDs on stock versus 33/28 on flow. One flow run saw
none of the eight inputs, so its latency cells are blank. With
capture alone, stress missed 0/0 on stock and 9/3 on flow. With
screenshots alone it missed 0/0 and 11/0. No dropped samples or
underflow increments appeared in the mixed and stress probes.
These short, variable windows provide no assurance of equivalent
delivery under load.

## Fixed costs and capacity

In the 120-field paced moving Clean ablation, single submission took
2.2/1.8 median, pair 2.7/1.9, phase 1.7/1.9, immediate flow 2.3/2.5,
deferred flow 2.3/2.1 and integrated flow 2.6/2.7. The single and pair
arms made 120 submissions each, split arms 240. All made 120 final
notifications, with no grouping in either direction. No groups formed
in the corresponding paced mixed comparison either. Unpaced mixed Clean
did combine work. Pair used 115/115 notifications, integrated flow
117/112. Throughput was 456/350 and 343/328 fields/s respectively
versus single 398/313 and phase 399/372. The deferred task can raise
latency even where it does reduce calls.

In unpaced mixed S-video the corresponding software rate was 517/246,
immediate #462 664/573, its local-rAF control 59/59 and integrated
flow 366/340 fields/s. These fixed-work rates do not predict delivered
refresh. In paced mixed Clean (`prior`), application p99 ranged from
3.7/3.1 software to 6.8/6.9 rows64, 18.8/17.2 guard, 7.2/4.5
immediate #462 and 10.6/5.9 flow. Host variance is large, including
a 164.5 ms p99 in a separate immediate-flow queue trial.

The original warmed moving Clean flow windows sent 26,624 payload
bytes in 120 dispatches and 240 submissions with 120 final notifications.
Median field production was 0.7, video replay 0.3, packing below clock
resolution, queue join about 0.4 and validation 0.2. The waits overlap.
Private work, presentation encoding and guest execution also overlap.
Sampled Machine/Video/Sound Wasm busy fractions were about 4/2/3
percent, linear sizes 20,578,304 / 14,417,920 / 4,259,840 bytes.
The sampled pool was 6,257,256 bytes. Optional timestamp queries
frequently read zero at available precision. In one sparse S-video
query window median draw was 0.07 while the queue callback took 0.8.
The query and mapping cost changes the profile. Promise time includes
host scheduling, validation and queue position. It cannot identify GPU
execution time. JS transfer, pack, upload, acquisition, submit, rotation,
worker transit, counters and tails are broken out per window in the
[results](../experiments/issue-466/results466.csv).

## Audio-paced playback

The initial warm series uses 340 + 120 fields, sustained S-video 80 +
480 and timed SH-2 stress 40 + 96. Latency runs from field start to
accepted callback. Each cell gives p50, p95 and p99 for both orders.

| Trial | Software | Integrated flow |
| --- | --- | --- |
| Moving Clean | 1.1/1.0, 1.2/1.1, 1.2/1.2 | 1.3/1.6, 2.5/2.3, 3.5/2.7 |
| Held Prism Clean | 1.0/0.9, 1.1/1.0, 1.1/1.0 | 1.0/0.8, 1.7/1.5, 1.7/1.6 |
| Sustained mixed | 3.0/3.4, 3.9/4.9, 4.1/5.6 | 2.3/2.2, 4.3/3.7, 5.9/6.1 |
| Sustained stress | 3.9/6.1, 6.2/8.9, 7.5/10.4 | 4.1/3.6, 8.1/7.6, 12.6/12.2 |
| Timed SH-2 | 6.5/6.1, 8.6/6.8, 10.6/7.9 | 2.9/3.4, 4.1/4.4, 5.3/5.8 |

Moving Clean first callback after playback start took 174.8/85.6
versus 84.0/88.3. Held flow reused all 120 fields per window.
Sustained mixed stayed near 59.6 fields/s in all four trials but
underflow counters rose by 0/2,065 versus 352/541. Sustained sparse
showed 0/0 versus 512/709. Sustained stress callback gap p99 rose
from 19.5/20.7 to 24.8/24.9. No dropped samples in these trials.
The diagnostic Worklet recorded 6/7 reports of stress shortages
versus 0/6, mixed 3/0 versus 0/5. Multiple reports can describe
one shortage. At the last sustained mixed audio report, queued audio
was 56.3/30.7 versus 10.6/1.9 ms. This is a ring occupancy sample,
not a hardware output or acoustic AV delay measurement.

The main sweep ran sequentially. Some windows overlapped correctness
and phone jobs. Two extra isolated moving Clean ABBA series used the
same 340 + 120 fields. Application p50 was 0.9/1.1 and 1.1/0.9 stock
versus 2.0/1.7 and 1.8/1.5 flow. P99 was 1.1/1.3 and 1.3/1.0
versus 5.0/2.6 and 5.7/4.7. All six warmed orders disfavor the
integrated candidate at both quantiles. These repetitions support
rejection. Small differences between other individual arms remain
poorly resolved.

## Fidelity and lifecycle

* The [differential](../experiments/issue-466/differential.txt) ran
  13 guests × 128 fields and 46 additional fields, including tiles,
  sprite and rotation cases. It checks emulated output, registers,
  CPU-visible state, PCM, timing, saves and restored continuity.
  The stage Rust suite passed 1,275 tests, formatting and Wasm Clippy.
* Desktop Chrome checked 14 workloads × 4 filters × 16 fields and
  14 × 24 with delayed completion. Every Clean output and raw source
  matched exactly. Each woven check matched. CRT error was at most
  one channel level. Covered mixed and alternating parity, changes in
  size and mode, held reuse, low-video loop, early Prism, Hardware Lab,
  rotation and four/eight-bit palettes with RGB555/RGB888. Each paced
  Clean indexed trial actually processed 14,336 GPU rows, as did
  rotation. The loop had zero active GPU rows. Early Prism Clean
  reused 36/36 fields after 12 warmup. A direct callback alone says
  nothing about the number of accelerated rows.
* The [controls](../experiments/issue-466/controls.txt) exercise
  six message orders, delayed PCM, stale epochs, reordering, digital
  input, mobile controls and wake lock. Included the inherited touch,
  gamepad, debugger and focus checks. The UI trial produced four
  distinct screenshots with equal 880 × 660 screen and direct bounds
  at DPR 2. Its fullscreen flag was false. Headless actions cannot
  establish physical fullscreen or a held OS wake lock. The
  [Chromium 145 control](../experiments/issue-466/shell.csv) passed
  24/24 attempts on the Prism and moving CRT regression matrix.
* Initial headless and headed lifecycle commands failed to demonstrate
  a real transition. The [tab probe](../experiments/issue-466/tabs.mjs)
  disabled Playwright's own CDP focus emulation. Chrome emitted hidden,
  freeze, resume and visible around fields 40–41 for both players,
  with 80/78 consecutive packets and no errors. No fabricated DOM
  lifecycle events. This does not measure background power.
* Reset uncovered an invalid cancelled local packet. The final patch
  supplies CPU pixels and skips the redundant same-size initial redraw.
  The stale second operation must either have reused already or be
  explicitly cancelled. Neither outcome can submit another draw or
  deliver a stale application callback. The paused redraw case holds
  field 23 and requires one redraw with the latest S-video view.
* Destroyed the device, injected invalid commands and unconfigured the
  context around ordinary rotation at 30–32, large transitions at
  29–33 and actual interlace at 72–74. Added loss on held Prism and
  a simultaneous filter change. Across **59 runs**, compared **6,303**
  SHA-256 field hashes from the first fallback through sequence 143
  to matching software. Thirteen runs started recovery on the preceding
  pending field. Every run reached 144 callbacks and credits, peak two,
  both queues empty. No forced failure of the successor or drain before
  injecting the fault. All 64 fields of each final software window used
  the fallback path. Six ordinary and six oversized save cases compared
  board, renderer, PCM, backup, preview and image state across save,
  step, restore and resume. Also checked half-size parity screenshots.
* The four corrected #464 redraw/port tests and 16 additional
  [transition tests](../experiments/issue-466/ports.mjs) passed.
  Moving the large packets across sequences 21–24 exercised capture,
  silent close, playback disconnect and view changes. Each required
  exactly 24 callbacks and credits, drained queues and identical
  32 KiB backup RAM. Closed ports stopped with one error, including
  a roughly five-second timeout without peer notification. This
  transport failure has no safe replay acknowledgement.

## Other browsers and physical devices

The [focused lab](../experiments/issue-466/lab.mjs) keeps the
document-created worker, two credits, alternating private surfaces,
36 ordered fields, 31 distinct grey levels, regular or paired 50/60 Hz
deadlines and a 24 ms admission delay every tenth field starting at 8.
It destroys the device after the last operation. Policies vary private
notification, the local deadline and reading a single private pixel
on the same queue. Map-only retains a final fence. That diagnostic
measures map readiness, never authorizes integrated retirement.
[Per-run distributions](../experiments/issue-466/lab466.csv) include
arrival, submission, map, fence, receipt and first observed appearance.
Chrome regular 60 Hz immediate/deadline receipts had medians 0.8/0.4,
p95 26.3/25.7 and 6/3 missed levels. Deadline in pairs missed 14.

Firefox 146.0.1 on the same Mac gave 107 ms median regular 60 Hz
immediate receipts and 106 without observation. Requesting both map
and fence gave 103 ms medians for both signals. Map without per-draw
fence still took about 101. The deadline arm had 17 ms regular and
100 ms paired receipts. Separate no-observer trials adding a timer,
adding a continuous worker tick or dropping the extra private notification
were around 100–104. A repeat without private notification yielded
16–18 ms even for single, with p95 up to 102. Small submission times,
multiple delayed completion mechanisms and high variability leave
the cause unresolved. Assigning 100 ms to drawing a 96 × 64 surface
would be unjustified. The short integrated Firefox deep and parity
checks passed all 24 Clean comparisons each. A separate paced
moving Clean sweep (60 + 64 fields, forward and reverse) delivered
32.1/32.2 fields/s software with 40,631 underflow samples each,
versus 59.5/60.1 integrated with zero underflows. Immediate, deferred
and integrated GPU arms all had 10 ms median queue callbacks. Integrated
application p50/p95/p99 was 35/43/104 then 34/43/46 versus software
61/62/63 then 59/64/64. The lab stall did not persist at the median
during real playback. The long tail did recur.

Playwright WebKit 26.0 (build 2311) exposed no adapter. Its attempted GPU run used
24 software draws and failed the activation check. Safari automation
was disabled. The probe left settings unchanged. The Mac exposed one
adapter/display (3456 × 2234). There was no authorized Windows/iGPU,
Adreno or alternate physical refresh sweep. GPU power sampling needed
elevation. No energy or thermal benefit inferred.

### Pixel 7a

An already debugging physical Android 17 phone exposed Chrome
159.0.8154.112 and a non-fallback arm/valhall adapter. Used temporary
ADB/CDP localhost mappings and new test tabs only. The screen remained
locked and dozing. The page reported visible but worker rAF timed out,
so there are no phone appearance samples. Android reported a 45 Hz
render rate at inspection, not a verified active panel rate. Battery
temperature readings around the initial runs were 31.5 and 31.2 °C,
thermal status zero, with charging. No controlled thermal trial,
driver version or hardware clocks. The lab's regular immediate receipt
median was 11.1, p95 50.7 ms.

For actual 1× scheduling the harness called the original audio enable
and play handlers via CDP. All 16 windows ran the Worklet with 80
warmup + 120 measured fields. Moving Clean delivered 11.0/12.1
fields/s software and 20.1/21.9 flow. Mixed Clean delivered 12.7/12.6
and 17.8/18.3. Mixed S-video delivered 12.6/12.1 and 17.6/18.1.
Even the fastest moving Clean trial recorded 153,816 underflow samples.
These are locked-device measurements. Neither the rates nor the mobile
interaction results establish foreground playability.

Initial readback runs timed out. A paused parity snapshot retained
24 exact fields. Further diagnostics found 74 fields and a stalled
post-window two-rAF wait for parity and deep. A separate 100 ms
post-pause timer allowed both to finish 24 exact Clean comparisons
and resume. Mixed Clean passed another 16. Mixed CRT had large
differences and also hit a 640 × 480 WebGL reference versus 1079 × 809
submitted geometry mismatch. Forcing **only the independent reference**
to the submitted size isolated the comparison. Both corrected #464
and flow failed S-video with maximum error 255, median mean absolute
error 0.0104 and p95 0.1026. Flow also failed composite and RGB.
Each trial checked 16 fields and eight woven frames. Raw equality
passed. A small average cannot waive the one-level maximum. This
locates a mobile filtered-output discrepancy shared by both arms.
Whether WebGL reference behavior, shader sampling, driver precision or
another difference explains it remains open.

## Reproduction and data layout

The [original records](../experiments/issue-466/records.jsonl.gz) and
[validation runs](../experiments/issue-466/validation.jsonl.gz) contain
compressed JSON lines, each a pair of series name and original record.
The latter replace the eight delayed and four sparse input windows
and add the high-load probes and oversized readbacks. The follow-up
rebuilt the affected stock, stage, bank and flow trees and matched
48 manifest entries, including the updated benchmark script. The
unaffected older controls and device records come from the original
archive. The
[reducer](../experiments/issue-466/results.py) checks the matched work,
hashes, reversed ordering, activation, field order, acknowledgement and
fault oracles. It retains failed device attempts separately. The main
CSV has one row per window. Instrumented playback and worker hashes
include benchmark hooks and mode preambles. The audio diagnostic adds
empty-ring reporting. Large tests instrument the transport sender.
Quantiles use nearest rank. Read timing
and identity arrays as in [#464](gpu-rendering-issue-464.md).
For the corrected trials, `final.pcm` records sequence, field-end
peripheral clocks, page receipt, delivery call, port post, Worklet
acknowledgement arrival, packet size and acknowledged queue depth.
Times use the page clock. The reducer checks FIFO acknowledgements
for nonempty packets. Empty packets have no send or acknowledgement.
`pcmWait` runs from page receipt to post and `pcmAck` from post to
acknowledgement arrival. `BeforePCM` counts use the actual post time.
`BeforePageAdmit` counts use the existing page signal to Video.
`finalQueueMs` is only the last periodic occupancy sample.

The last four ownership entries add streamed bytes, shadow time, frozen
image size and stale-row copy bytes. Fault cost entries append the first
three of those. Actual final queue requests are counted separately from
logical completions. Overlap of submission and notification intervals
does not prove simultaneous GPU execution. Worker clocks have separate
origins, callbacks can bunch, and zero or small negative measurements
may reflect clock precision. Blank cells represent missing measurements.

From the repository root the archived checks need only Python and the
adjacent archived #462 reducer.

```sh
e=experiments/issue-466
python3 "$e/results.py" --archive --complete
for table in results466 presentation466 lab466; do
    cmp "target/$table.csv" "$e/$table.csv"
done
```

For new trials use a fresh target/445, [project prerequisites](setup.md)
and the pinned tools above. Use Chrome, Chromium 145 shell and Playwright
Firefox and WebKit. This run selected the locally cached WebKit 2311
`pw_run.sh` via `WEBKIT`. Missing service worker and other nonessential
assets produce expected 404s on the benchmark server.

```sh
npm ci --ignore-scripts
e=experiments/issue-466
mkdir -p target
cargo install --offline --locked --root target/cli wasm-bindgen-cli --version 0.2.129
export PATH="$PWD/target/cli/bin:$(dirname "$(rustup which --toolchain 1.100.0 rustc)"):$PATH"
sh "$e/build.sh"
sh "$e/manifest.sh" >target/build466.sha256
diff "$e/SHA256SUMS" target/build466.sha256
(cd target/445/stage && cargo fmt --check && cargo test --locked --lib &&
 cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings)
node experiments/issue-464/limits.mjs >target/limits464.jsonl
node "$e/limits.mjs" >target/limits466.jsonl
node "$e/transport.mjs" >target/transport.jsonl
node "$e/probe.mjs" differential >target/differential.txt
sh "$e/sweep.sh" verify overlap states ui
sh "$e/faults.sh"
node "$e/ports.mjs" >target/ports.jsonl
WARM=80 FIELDS=48 node "$e/probe.mjs" shell >target/shell.csv
node "$e/probe.mjs" lifecycle >target/lifecycle.jsonl
HEADED=1 node "$e/probe.mjs" lifecycle >target/headed.jsonl
node "$e/tabs.mjs" >target/tabs.jsonl
node "$e/lab.mjs" chromium firefox webkit >target/desktop-lab.jsonl
SILENT464=1 node "$e/lab.mjs" chromium firefox >target/silent.jsonl
SILENT464=1 PULSE466=1 node "$e/lab.mjs" firefox >target/pulse.jsonl
SILENT464=1 COMBINE466=1 node "$e/lab.mjs" firefox >target/combine.jsonl
node "$e/probe.mjs" other >target/cross.jsonl
sh "$e/performance.sh"
node "$e/devices.mjs" >target/firefox.jsonl
python3 "$e/results.py" --faults
```

To repeat just the follow-up after the build, start with an empty
`target/445/runs466` and run the following. The fresh reducer produces
`target/records.jsonl.gz` and tables for the available trials.

```sh
e=experiments/issue-466
sh "$e/sweep.sh" delayed inputs loaded
LARGE466=72 sh "$e/sweep.sh" largecheck
python3 "$e/results.py"
```

Safari and Android require their respective environments. The phone
harness requires one already authorized ADB device with Chrome debugging.
It uses a new tab and removes its own mappings. Timer and matched-size
controls only modify diagnostics. The original interrupted unpaced
attempt and partial paused snapshot are preserved as `phone-check` and
`mobile-paused`. They are excluded from performance and pass totals.

```sh
node "$e/safari.mjs" >target/safari.jsonl
node "$e/lab.mjs" android >target/android-lab.jsonl
PHONE=1 WARM=80 FIELDS=120 node "$e/run.mjs" phone
PHONE=1 node "$e/devices.mjs" >target/phone-paced.jsonl
PHONE=1 DIAG466=1 node "$e/devices.mjs" >target/phone-diag.jsonl
PHONE=1 TIMER466=1 node "$e/devices.mjs" >target/phone-timer.jsonl
PHONE=1 DIAG466=1 TIMER466=1 CRT466=1 node "$e/devices.mjs" >target/phone-crt.jsonl
PHONE=1 DIAG466=1 TIMER466=1 CRT466=1 MATCH466=1 node "$e/devices.mjs" >target/phone-match.jsonl
python3 "$e/results.py" --faults
```

The inherited view-loss probe can require a specific pending pair.
If loss instead catches the prior field, retain that ordering and
check against its own software range. No owner testing is required.
The blockers for another adoption attempt are mobile CRT fidelity,
sparse and delayed tails, audio and observable delivery, reconstruction
cost and the outstanding transport and allocation bounds. Hosted CI,
review and publication are outside this local checkpoint.
