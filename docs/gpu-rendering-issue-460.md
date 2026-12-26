# Resident eight-bit scanout, submission and recovery costs

[Issue #460](https://github.com/takahirox/saturn-rust/issues/460) · Related to #138 and #288.

**Keep software playback.** The new decoder reduces typical latency on a
scrolling 256-color background. The full path still loses on warmed moving
sprites, high percentiles, memory, several fixed-work loads and observed
delivery. No individual change justifies shipping a separate renderer.
All experiments live in the [archive](../experiments/issue-460/). There is
no production switch, adaptive selection or change to the guest.

## Experiment design

The [builder](../experiments/issue-460/build.sh) pins the #459 merge
`545460d8bdee0409f2954a98a57ccc390a4cea99`. Its tree matches the assigned
`9c500b8fed1a21ea489490b0325fb8b824f77804`. The stock accelerated Wasm
matched the normal web build byte for byte. The rebuilt stock, #449,
#456 and [#458](gpu-rendering-issue-458.md) modules also matched their
previous hashes. See the [manifest](../experiments/issue-460/SHA256SUMS)
and the served asset hashes in each window.

Apple M4 Max, macOS 27.2.1, headless Chrome 159.0.8154.113 with GPU
enabled, non-fallback Apple metal-3, bgra8unorm. Node 26.12.1, Playwright
1.58.2, Python 3.13.13, Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen
127. All arms used the same SIMD, tail-call and PGO build. LLVM discarded
stale profile counts. Early matrices overlapped local builds and test
suites. The short windows are sensitive to contention and warmup. Repeats
show spread and identify large regressions. They cannot establish a small
population improvement or a precise tail probability. No second adapter,
physical phone, power measurement or physical scanout instrument was
available.

The [driver](../experiments/issue-460/windows.mjs) fixes the arm before
launching each new player. `off` uses the instrumented software page and
stock Wasm. `rows64` is #449. `rowsrotdelta` is immediate #456. Its
`labearly` and `labearlyindexbatcharenatile` extensions select #458 split
and combined. The new baseline `rowsrotdeltanewindexbatcharena` retains
sampled rotation, four-bit support, span deltas, batched history and
one compact upload, omitting the tile pass. The [patch](../experiments/issue-460/player.patch)
adds the following fixed variants.

* **byte** captures NBG0 CHCTLA 0x12 at the beam. The
  [guest](../experiments/issue-460/guest.py) scrolls a 512-dot bitmap and
  writes VRAM and CRAM. WGSL addresses the unscrolled historical row,
  extracts eight-bit indices, handles index-zero transparency and looks up
  RGB555 before priority and window composition. Bank zero, no special
  priority or color calculation, integral unit steps, permitted windows,
  compatible sprite words, granted character reads and the existing
  mode and fetch restrictions apply. A partially scanned row stays on
  the exact software path. The CPU still runs the tail to reproduce held
  reads. Rotation addressing and fetch remain on the CPU.
* **byte** also versions the 512 palette bytes with 292 bytes of latch
  state. A reference replaces 804 bytes with four only after exact
  equality against an earlier complete image in this packet. It cannot
  name an earlier upload. Bitmap and front deltas use the last sealed
  record per size and destination. A format transition resets the base.
  In each 32-field Clean byte trial all 7,168 rows ran this decoder,
  with 7,136 shared records. The 169,344 bytes including indices saved
  5,708,800 bytes versus repeating the same palette and latches on each
  changed row. Capture still copies row data on the CPU.
* **earlyencode** issues private writes and records the compute pass
  before the matching PCM message, then acquires the canvas and appends
  the visible pass to that encoder after admission. One submit, one
  validation scope and one completion notification cover the changed
  field. Queue order protects retained sources. The two producer credits
  still require FIFO callbacks and acknowledgments. No page tick is
  required. The [defer ablation](../experiments/issue-460/defer.mjs)
  closes scopes per field but lets a posted worker task collect outstanding
  requests before obtaining a common queue completion promise.
* **fuse** assigns an entire row to one 64-lane workgroup, patches the
  retained record, then uses a uniform storage barrier before decoding
  strided dots. No invocation reads a neighbour's newly written storage.
  Motion reads old woven history before the separate advance dispatch.
  The no-batch control copies changed runs after motion.
* **native** gives Clean the same backing dimensions and pixelated CSS
  scaling as software. Reconfiguring the uniform also keys on source
  dimensions. An initial mixed check exposed a stale size after a parity
  transition. A source-only comparison would have missed that error.
* **recover** runs during timing. Each video checkpoint contains a
  serialized renderer and a prefix of immutable owned chunks, with ends
  indexed by field. Rotate at a field boundary after 32 fields or 4 MiB
  of chunks. Exceeding 8 MiB of chunks in a segment stops playback with
  an error. Outstanding slots can pin older segments. The limit is per
  segment and excludes the base and allocator overhead. Device errors
  retire in order, invalidating dependent output even when a later
  promise resolves first. Restore the base, replay to the prior boundary,
  prime interlaced history when continuous and replay to the exact failed
  field. The live renderer materializes once and proceeds in software.
  No pre-fault drain or parallel diagnostic screen is used for recovery.

The main combination appends `byteearlyencodefusenativerecover`. The
[additional guard changes](../experiments/issue-460/guard.patch) account
for the worst case of 448 unique palettes, keep a pre-encoded generation
responsible for recovery if an older fence rejects during PCM admission,
and close an abandoned validation scope only for its owner. Labels with
`guard` identify those follow-up runs. Earlier timings retain their own
worker and display hashes.

## Memory ownership and VDP1

The [isolated mirror](../experiments/issue-460/mirror.mjs) uses a full
512 KiB VDP2 VRAM and 4 KiB CRAM mirror, two packed 512 × 256 VDP1
surfaces and a 320 × 224 word output. It draws 16 ordered eight-by-eight
RGB555 normal sprites per field, with end codes disabled, transparent
dots, system clipping, mesh, half-transparency and destination feedback.
One invocation owns each pair of destination pixels. Queue order places
an explicit CPU framebuffer write after erase, then rasterization before
VDP2. A mid-line boundary splits scanout at dot 157 of line 112. Later
VRAM, palette and scroll changes cannot affect the earlier interval.

The original single-color fixture overwrote both observed CPU pixels.
The revised pair on line 111 keeps the CPU write (`0x8400 + field`) at
x=64. At x=65 a half-transparent blue sprite over opaque red produces
`0xbc0f`. The independent command-major CPU loop matched the GPU on
all 68 fields, checking either the packed pair or every output dot.
Three separate replays mutated only the GPU inputs. Each failed the
reference comparison in all 34 scoped and 34 full reads. Reversing the
commands left red (`0x801f`), disabling blending left blue (`0xfc00`)
and omitting the CPU write exposed zero in the framebuffer and the
background on screen. The [record](../experiments/issue-460/mirror.json)
includes example pairs for each mutation. Only the unmodified replay
contributes timings.

After four warmups, 64 observations used 1,626,640 buffer bytes and
300 update bytes per field, with two submits plus one on erase. Mapping
after submission took 0.3/0.5 ms p50/p95 for both the four-byte pair
and the 286,720-byte frame. Even the tiny observation includes a round
trip and waits for prior work. This synthetic stream assumes known beam
boundaries, two fixed textures, decoded positions
and whole command completion. It does not handle arbitrary command lists,
interrupted writes during the five extra blend clocks, or general reads
during drawing. It uses different inputs from the player. Its upload
count cannot predict a player speedup.

The production CPU must expose ordered drawing to other bus masters
between clocks. The isolated test shows no justification for replacing
that authority or blocking those reads on a GPU round trip. The player
retains the original VDP1 commands, erase/swap, guest reads and writes
and history. It only uploads changed front spans for supported scanout.
No software-completed pixels count as accelerated VDP1 commands.

## End-to-end measurements

Numbers below are p50 / p95 / p99 milliseconds from field start to the
page callback. Each row shows the two trials per arm, in execution order.
These include the real AudioWorklet and ordinary field credits. The
[full reductions](../experiments/issue-460/results.csv) also include
startup, cadence, gaps, CPU and worker activity, counters, sample deltas,
input, staging and memory. Blank observations are unavailable.

| Workload | Stock A | Combined B | Combined B | Stock A |
| --- | --- | --- | --- | --- |
| Sparse Clean, warmed | 1.1 / 1.2 / 1.3 | 1.7 / 11.5 / 12.2 | 1.3 / 11.5 / 12.8 | 1.0 / 1.1 / 1.2 |
| Sparse S-video, warmed | 1.0 / 1.2 / 1.7 | 1.3 / 11.1 / 11.3 | 1.4 / 11.2 / 11.6 | 1.2 / 1.3 / 1.4 |
| Prism Clean, warmed | 0.8 / 1.0 / 1.1 | 1.0 / 10.9 / 11.1 | 1.0 / 10.8 / 11.4 | 0.8 / 0.9 / 0.9 |
| Eight-bit Clean | 3.0 / 3.2 / 3.2 | 1.8 / 12.3 / 14.5 | 2.2 / 12.7 / 12.7 | 2.9 / 3.3 / 3.3 |
| Mixed S-video, sustained | 3.6 / 4.9 / 5.5 | 2.5 / 17.4 / 23.8 | 2.3 / 16.1 / 20.5 | 3.2 / 4.7 / 5.1 |
| Stress S-video, sustained | 2.8 / 3.0 / 3.1 | 2.5 / 16.2 / 19.8 | 2.4 / 16.2 / 22.1 | 3.6 / 4.5 / 4.8 |
| Sparse S-video, sustained | 2.5 / 4.2 / 4.5 | 1.8 / 11.7 / 17.5 | 1.7 / 11.9 / 34.8 | 2.4 / 3.9 / 4.4 |

The warmed rows above are the original `cached1x` trials. Each used
340 warmup and 96 measured fields. Sustained runs used 48 and 360 and
cover about six measured seconds each, including
transitions into cached playback. The early matrix used 24 and 32.
Short early sparse Clean software medians were both 2.7 ms. Using just
that comparison would have reversed the warmed decision.

Each `cached1x` sparse Clean candidate window issued 96 source uploads,
96 compute dispatches and 96 final submissions for 768 changed rows and
25,044 total counted bytes. Median producer time was 0.7 ms, video replay
0.3, queue completion 0.5 and 0.4, validation 0.2. Costs overlap. Packing,
upload and submission medians rounded to zero at the available clock
resolution. The timestamp arm serialized host readback and often reported
zero GPU intervals. Those readings cannot establish zero cost or prove
GPU execution overlapped the CPU.

A fall in the cumulative checkpoint length identifies rotation. Both
warmed sparse trials contain eight such fields after the first sample.
Their median latency was 11.6 ms versus 1.7 and 1.3 elsewhere. Even the
unchanged Prism output paid for rotation. Sustained mixed had 33 rotations
per trial at medians of 17.7 and 17.6 ms versus 2.4 and 2.2 elsewhere.
Video worker Wasm busy time on mixed fell from 13.9% and 13.1% to 11.1%
and 10.5%. Linear memory observations grew from 14,548,992 bytes to
22,806,528 and 16,449,536. Add 2,293,760 source texture bytes, 2,130,248
counted GPU buffer bytes, 723,528 JS staging bytes and up to 7,294,829
observed checkpoint bytes per current segment. The 200 ms worker sampler,
segment counts and allocation counters do not measure process peak or
include every driver, canvas and pinned allocation.

In the **unpaced** S-video capacity run, 24 warmup and 64 measured fields
used #458's finite-run sound sink to produce all PCM without waiting for
speakers. Only unpaced diagnostics expand that sink. Stock versus combined
fields/s were 556 and 554 versus 471 and 471 on mixed, 474 and 449 versus
494 and 484 on stress, 482 and 478 versus 460 and 478 on eight-bit and
490 and 481 versus 542 and 532 on early sparse. These short fixed-work
rates do not measure player latency.

## Submission and visible output

A sealed video packet depends on all guest writes and raster edges for
that field. Early encoding removes the dependency on processing the
admission message. It cannot remove the need for that packet. The page
often accepts the audio while the worker is replaying and packing.
Compare worker preparation end with actual page admission using the
inherited ±0.31 ms cross-clock margin. Across 720 sustained mixed fields,
677 preparations finished clearly after and 43 were uncertain. The final
draw waits for matching admission. Even on warmed sparse, none of 192
preparations clearly finished before acceptance.

On sustained mixed each combined run submitted 14 consecutive draws before
the preceding completion/validation join. **All 28 followed checkpoint
rotation.** The same held for all 19 stress pairs. These were backlog
after expensive CPU work. Warmed sparse Clean had zero such pairs.
No producer credit was released on submission. Overlapping pending
notifications cannot establish concurrent GPU execution or presentation.

The [presentation probes](../experiments/issue-460/presentation.csv)
mark changed identities in a narrow strip. The canvas stream samples a
single row outside the rAF callback. A separate compositor trace decodes
screenshots after capture. The two observers can perturb the browser and
share failure modes. We also ran each alone to reduce interference.
Delaying acceptance adds 24 ms every ninth field. The third row also delays
candidate GPU completion delivery. Values are missing IDs per 90 fields,
using the union when both observers ran.

| Observation | Software | Combined |
| --- | --- | --- |
| Both, normal | 0 / 10 | 22 / 22 |
| Canvas stream only, matched PCM delay | 14 / 20 | 25 / 25 |
| Both, PCM and additional candidate completion delay | 11 / 19 | 29 / 27 |
| Compositor only, matched PCM delay | 26 / 16 | 24 / 26 |
| Both, held three fields per identity | 0 / 0 | 0 / 0 |

For normal changed fields the first observed compositor latencies were
18.0 / 22.3 / 27.6 and 19.5 / 22.6 / 24.1 ms stock versus 7.3 / 21.5 /
22.3 and 9.5 / 21.6 / 23.4 combined. These distributions exclude missing
IDs. Repeated samples of a held field occurred on software. No reversal
or duplicate callback was required to lose a visible change. The stream
and trace do not certify physical scanout. The losses alone reject the
candidate.

In each input trial eight transitions reached callbacks with no missing or
superseded inputs. S-video input delay medians were 16.5 and 16.4 ms stock
versus 16.2 and 17.1 combined. The p95s were 18.4 and 17.8 versus 20.3
and 18.3 ms. The table reports queued audio duration separately. Neither
measurement establishes input-to-photon or speaker latency.

## Isolating the changes

The 78 individual Clean windows used the same 24-field warmup and 32-field
measurement. Each guest saw the whole list forward then backward. These
are start-to-callback medians in ms. The two entries per cell give the
first and second trial.

| Fixed arm | Moving sprite | Mixed | Eight-bit |
| --- | --- | --- | --- |
| Software | 3.4 / 2.8 | 3.0 / 2.9 | 3.0 / 2.8 |
| #449 | 1.4 / 1.3 | 1.5 / 1.8 | 3.3 / 3.2 |
| #456 | 1.6 / 1.7 | 2.1 / 2.0 | 3.6 / 3.7 |
| #458 early | 1.5 / 1.5 | 2.1 / 2.1 | 3.7 / 3.5 |
| #458 combined | 1.6 / 1.6 | 1.9 / 1.9 | 3.6 / 3.9 |
| New baseline | 1.6 / 1.8 | 1.9 / 1.8 | 3.7 / 3.8 |
| Add byte | 1.7 / 1.5 | 2.0 / 1.9 | 1.7 / 1.9 |
| Add pre-encoding alone | 1.5 / 1.5 | 1.9 / 1.9 | 3.7 / 3.7 |
| Add fusion alone | 1.7 / 1.6 | 1.9 / 1.8 | 3.7 / 3.7 |
| Combined without journal | 1.6 / 1.5 | 2.0 / 2.0 | 1.8 / 1.6 |
| Combined without batched history | 1.5 / 1.5 | 2.2 / 2.2 | 1.8 / 1.8 |
| Combined with deferred completion | 1.6 / 1.5 | 1.9 / 2.1 | 1.7 / 1.7 |
| Combined | 1.5 / 1.6 | 2.2 / 2.0 | 1.8 / 1.9 |

The byte decoder replaces 9,175,040 bytes of software output traffic
in the new baseline. It is useful within this subset. Pre-encoding
avoids the second submission. Of 256 timed private submissions in
the two #458 arms, none clearly beat page admission, 84 followed it
and 172 were uncertain. Fusion halves sparse dispatches from 64 to 32
without a consistent latency win. Deferred completion needed all 32
tokens in each trial. The history pass replaced 1,577 copies with 16
dispatches per mixed window, p95 13.7 and 12.6 ms versus 13.8 and 13.8.
This small advantage supports testing it within the combination only.
Removing recovery cut sparse p95 from 12.6 and 13.2 ms to 2.0 and 1.8,
but removes a required property. The guard follow-up still cost
13.1 and 12.1 ms p95 for early sparse Clean.

### Warmed moving sprites

The separate `warmed` sweep used a fresh player for each trial.
The AudioWorklet paced 340 warmup fields followed by 96 measured
fields at 1×. For each filter the driver ran the rows top to bottom,
then bottom to top. Each cell gives field start to page callback
p50 / p95 / p99 in ms. With 96 fields the p99 is the maximum.
Each standalone change uses the new baseline. The two combined
ablations change one feature of the combined arm.

| Fixed arm | Clean forward | Clean reverse | S-video forward | S-video reverse |
| --- | --- | --- | --- | --- |
| Software | 1.0 / 1.3 / 1.8 | 0.9 / 1.1 / 1.1 | 1.0 / 1.4 / 1.5 | 1.1 / 1.2 / 1.2 |
| #449 | 1.1 / 1.4 / 1.7 | 1.4 / 5.8 / 6.8 | 1.3 / 1.6 / 1.9 | 1.2 / 1.6 / 1.8 |
| #456 | 1.2 / 1.6 / 2.1 | 4.0 / 5.8 / 10.6 | 1.8 / 2.0 / 6.2 | 1.5 / 1.8 / 3.0 |
| #458 early | 1.4 / 1.8 / 2.0 | 1.2 / 1.7 / 1.8 | 1.4 / 2.0 / 2.5 | 1.3 / 1.6 / 1.9 |
| #458 combined | 1.4 / 2.0 / 2.2 | 1.2 / 1.5 / 1.8 | 1.5 / 2.3 / 4.1 | 1.4 / 1.7 / 2.0 |
| New baseline | 1.4 / 1.6 / 2.0 | 1.5 / 1.9 / 2.0 | 1.5 / 1.9 / 2.4 | 1.6 / 2.0 / 2.1 |
| Add pre-encoding alone | 1.5 / 1.9 / 2.1 | 1.2 / 1.6 / 2.0 | 1.3 / 1.8 / 2.3 | 1.3 / 1.6 / 1.8 |
| Add fusion alone | 1.4 / 1.7 / 2.0 | 1.3 / 1.7 / 1.9 | 1.5 / 2.0 / 3.2 | 1.6 / 2.1 / 2.2 |
| Add deferred completion alone | 1.4 / 2.0 / 2.1 | 1.5 / 1.8 / 2.1 | 1.6 / 2.1 / 2.5 | 1.4 / 1.8 / 2.0 |
| Combined without journal | 1.5 / 1.8 / 2.4 | 1.4 / 1.8 / 2.1 | 1.5 / 3.0 / 4.1 | 1.4 / 1.8 / 2.2 |
| Combined with deferred completion | 1.4 / 11.1 / 11.7 | 1.3 / 11.3 / 12.1 | 1.5 / 12.2 / 17.6 | 1.4 / 10.8 / 15.4 |
| Combined | 1.2 / 10.9 / 11.7 | 1.4 / 11.0 / 11.5 | 1.4 / 11.3 / 16.1 | 1.3 / 12.1 / 18.0 |

Software had the lowest median in both orders for both filters.
Pre-encoding improved S-video medians over the new baseline by 0.2
and 0.3 ms, but the Clean result changed direction between trials.
Fusion cut dispatches from 192 to 96 without consistently improving
latency. Both deferred variants still took 96 completion tokens per
window. All GPU arms completed 96 changed fields and updated 768 rows
per trial. The journal rotated eight times in each recovery-enabled
window and p95 exceeded 10 ms in all eight such windows.

The #456 reverse Clean median rose to 4.0 ms. Median producer time rose
from 0.7 to 2.2 ms and queue completion from 0.4 to 1.0 ms. We retained
this window. Two trials cannot identify the cause or reliably rank
small differences. The combined S-video return trial had a 35.2 ms
callback gap. Both S-video submissions that preceded the previous join
(one combined and one combined with deferral) followed journal rotation.
Worklet underflows appeared in 17 of 48 windows, including software.
No window reported dropped samples. These results give no basis to
adopt a separate light-workload optimization.

## Audio and correctness

The 96-field timed SH-2 stress controls had zero underflow or drops in
both arms. This did not hold over longer windows. On 360-field mixed
the Worklet reported 227 and 727 missing sample frames for software,
1,067 and 1,053 combined. Sparse had 980 and 1,826 versus 711 and
3,478. There were no drops in these windows. Gaps reached 98.1 ms
even in software. Worklet counters are asynchronous and can lag a window.

The [Worklet probe](../experiments/issue-460/audio.mjs) attaches the last
short render quantum to existing 2,048-sample reports. It leaves the
buffer capacity, sample generation and queue acknowledgments alone.
With the guarded build, 180 measured timed stress fields gave underflow
deltas of 36 and 733 stock versus 764 and 711 candidate. The fast sparse
probe gave 711 and 615 versus 726 and 837. All 44 distinct shortage
reports across these eight players showed zero queued samples, matching
received and rendered totals, stretch off and 44.1 kHz. These are real
empty rings. The report clock and window endpoints cannot identify the
precise scheduling cause of each gap. Matching PCM bytes and no drops
do not establish uninterrupted audio.

* [Native and functional results](../experiments/issue-460/functional.txt)
  include the historical palette and held-read test for both formats.
  Paired Wasm owners compared 128 fields on each of 11 disc configurations,
  plus 46 on five fixture controls. They checked CPU registers, sound
  registers, peripheral clocks, video boundaries, guest PCM, framebuffer,
  presentation, serialized machine and video state and restored continuity.
* Chrome compared 12 guests × four filters × 16 measured fields plus
  five × 24 late-completion Clean fields. All 888 passed including
  reuse. Raw sources and Clean matched byte for byte. The existing
  CRT allowance was one level. Mixed and parity also read back the raw
  weave. Unsupported, split and clocked fetches retain software handling.
* The [boundary checks](../experiments/issue-460/boundaries.jsonl)
  exercise save, thumbnail, debugger step, restore, memory, PCM and
  resumed rendering. Both full and 320 × 224 parity PNGs agree. Both
  half-size captures differ from a pure even-row selection by 20 bytes
  and odd-row selection by 132. Retaining CSS sampling solves this
  case without guessing a parity rule. The two-slot reset delivered
  only sequences 2 and 3 afterward, with no pending credit. The DPR 2
  geometry was 880 × 660 for screen and overlay. The DPR test did not
  enter fullscreen. The separate mobile UI and input probes covered
  touch, visibility, fullscreen, wake lock and both gamepad ports.
* [Undrained failures](../experiments/issue-460/recovery.jsonl) used
  actual device destruction, invalid command encoding and context
  unconfiguration at sequence 24 on stress, mixed, parity and eight-bit.
  Seven recovered 24 and 25 together, four recovered only 24 and one
  recovered 23 and 24. An initial assertion that the first failure
  must be 24 was wrong. Device destruction can invalidate 23 while
  outstanding. The rerun checked every recovered image and all of
  24–27 against software, then verified 64 software fields per trial.
  No test waited for another fault or injected a dependent error.
  Disconnect triggered the presentation watchdog. Duplicate transfer
  reported an immediate transport error. Both preserved all 32,768
  backup bytes and stopped with matching credit and callback prefixes
  and zero pending fields.
* [Follow-up save comparisons](../experiments/issue-460/fault-saves.jsonl)
  delay the next audio callback by 24 ms and repeat loss, invalid encoding
  and context failure on byte and parity. The guarded arm had to activate
  and recover. Backup RAM, machine and renderer saves, PCM, debugger
  state, thumbnail and screenshots matched software across four phases
  for each of the six cases. A further 128 guarded readbacks passed on
  byte, sparse, mixed and parity in Clean and S-video. All 24
  [process-isolated stability trials](../experiments/issue-460/shell.csv)
  passed on Chromium headless shell 145.0.7632.6 including S-video.
  These tests cover the injected points. They cannot certify all loss
  interleavings or arbitrary state sizes.

The [identical-chunk comparison](../experiments/issue-460/replay.csv)
alternates renderer order with terminal state equality. Eight-bit replay
p50 was 2.133 ms stock and 2.092 on #458 versus 0.230 here plus 0.165
for packing. Warmed sparse was 0.275 versus 0.236 plus 0.005 for packing.
This diagnostic omits JS staging, checkpoints, queue and delivery.
The small sparse saving cannot pay for even the typical completion delay.

## Reproduction and evidence

The [raw archive](../experiments/issue-460/windows.jsonl.gz) contains 433
windows and 25,536 measured fields, including 309 paced windows and
20,672 paced fields. Diagnostic, adverse and timing windows are separate.
The [reducer](../experiments/issue-460/results.py) checks the matrix,
order, activation, served builds, work accounting and readback limits.
Run it from the root without a browser to regenerate both tables.

```sh
e=experiments/issue-460
python3 "$e/results.py" --archive --complete
cmp target/results460.csv "$e/results.csv"
cmp target/presentation460.csv "$e/presentation.csv"
```

The #458 timeline, generation and dependency fields keep their meanings.
`preparation` holds sequence, private encoding end, final submission
start, producer duration in ms and checkpoint bytes. Timestamps use the
page origin. `pcmOrder` includes page acceptance and actual split-submit
start and end. Missing times are null. In the tables a suffix of 50, 95
or 99 denotes a percentile. Unsuffixed totals count the whole window.
`payload` adds index and uniform bytes to source writes. History advances
and GPU-internal copies are separate. For Worklet diagnostics
`final.shortages` stores render frame, sample rate, cumulative received,
rendered and missing frames, queue depth, stretch flag and page receipt
time. Trace and stream latencies only include observed IDs.

For a fresh run follow the [build prerequisites](setup.md), use a fresh
`target/445` and run one browser driver at a time. Both Chrome and the
pinned Playwright shell are needed for the full matrix.

```sh
npm ci --ignore-scripts
cargo install --offline --locked --root target/cli wasm-bindgen-cli --version 0.2.129
export PATH="$PWD/target/cli/bin:$(dirname "$(rustup which --toolchain 1.100.0 rustc)"):$PATH"
e=experiments/issue-460
sh "$e/build.sh"
(cd target/445/research && cargo fmt --check && cargo test --locked --lib resident &&
 cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings)
node "$e/probe.mjs" differential
node "$e/probe.mjs" boundaries
node "$e/probe.mjs" recovery
SHELL145=1 node "$e/probe.mjs" controls
node "$e/mirror.mjs" >target/mirror.json
node "$e/probe.mjs" replay
sh "$e/sweep.sh" verify
GUESTS449=mixed,parity,sparse,prism,byte sh "$e/sweep.sh" overlap
sh "$e/sweep.sh" ui states capacity clean paced profile timed inputs cached1x
sh "$e/sweep.sh" trace held pcm light delayed sustain individual
sh "$e/sweep.sh" warmed
sh "$e/sweep.sh" guard audio guardcheck
WARM=80 FIELDS=48 node "$e/probe.mjs" shell
for mode in loss invalid context; do
  FAULT460=$mode node "$e/probe.mjs" boundaries observe
done
sh "$e/manifest.sh" >target/build460.sha256
diff "$e/SHA256SUMS" target/build460.sha256
python3 "$e/results.py" --complete
```

Use the recorded manifest for the pinned build. If build hashes differ,
review them before using a local manifest for fresh measurements. The
benchmark server omits nonessential assets including the service worker
and reports HTTP 404s. The archive checks page errors independently.
Editing the sweep script during the initial run caused its shell to
re-read a partial line after the last individual window. The complete
matrix and all individual outputs were verified. Subsequent invocations
of the saved script exited successfully.

Local stock checks passed fixture verification, formatting, locked build,
1,781 all-feature native tests and native all-target and wasm32 all-feature
Clippy with warnings denied. The stock web package supplied the generated
files for 37 runner, audio, pacing and SH-2 tests and all 79 browser
groups. Both patches reapplied and reproduced the tested sources. These
are local results. Hosted CI, PR review and merge are outside this node.

The release blockers remain the cost of exact recovery, light-field
overhead, audio starvation, memory and missed visible changes. Neither
a separate integrated VDP1 execution path nor a portable general memory
mirror was demonstrated safe or profitable. The device and display
coverage here is insufficient for a physical-device readiness claim.
