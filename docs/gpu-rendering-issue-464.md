# Independent WebGPU presentation and retirement

[Issue #464](https://github.com/takahirox/saturn-rust/issues/464) · Related to #138 and #288

**Keep software playback.** A document-created worker can schedule its own
canvas updates on this Mac. It can also run faster than the display without
changing guest clocks. It still loses more identities than software in
matched observations or pays another refresh or more to preserve them.
Warmed moving sprites cost more. Even the smaller checkpoints cannot
represent every legal video chunk. All candidate code stays in the
[experiment archive](../experiments/issue-464/). No user setting,
performance-dependent dispatch, production change or phone readiness claim.

## What ran

The integrated series covered **514 windows and 39,652 measured fields**.
The selected main tree at `a7747508cfbde31baff0e126b2aa7d8d12abf776`
matches checkpoint `d779d27f33b38db64a4e963cb0587d4370856a25`.
The application inputs match the [#462 rebuild](gpu-rendering-issue-462.md).
All its manifest entries matched here, including the corrected redraw
worker and the accelerated production module. The [new manifest](../experiments/issue-464/SHA256SUMS)
covers the new guest, workers, benchmark and Wasm after review. The 514
windows predate the final-field redraw and Machine port fixes. The
[original hashes](../experiments/issue-464/measured.sha256) identify the
three changed assets for those windows. Only the correctness probes were
repeated, so the timings remain specific to the earlier build. The inherited
profile-guided builds warned about discarded counts after control-flow
changes. Timing used fully optimized binaries. An early smoke test and
differential during compilation were superseded by finished-build checks.

Apple M4 Max, macOS 27.2.1, headless Chrome 159.0.8154.113 with GPU
enabled, Apple metal-3 non-fallback adapter. Rust 1.100.0, wasm-bindgen
0.2.129, Binaryen 127, Node 26.12.1, Playwright 1.58.2, Python 3.13.13.
The [driver](../experiments/issue-464/windows.mjs) opens fresh players
forward and backward. Trials share the media, instrumentation, Wasm flags,
two field credits and Worklet settings. Workloads compare within each
series. Differences across series include host variability. Two orders
show large failures and spread but give little confidence in sub-ms
rankings. Separate correctness, fault and build work overlapped. Long
performance series ran sequentially. Timing is local wall time in ms
unless stated. No result measures physical scanout.

## Testing ownership before integrating the emulator

The [lab](../experiments/issue-464/lab.js) sends 36 fields with 31 distinct
gray levels through two credits at 50 and 60 Hz, regularly or in pairs,
with a 24 ms admission delay every tenth field starting at 8. A producer
worker either creates the nested worker or uses a channel to the
document-created worker or page. Each owner acquires its own adapter,
device, queue and attached canvas. It clears alternating private GPU
textures, submits a canvas copy after admission and returns credit after
both queue notifications. The final field also tests actual device
destruction. Page rAF samples the canvas placeholder separately. These
readbacks can perturb the result. Held IDs are measured from their first
production. The final sample may be affected by teardown.

An [initial run](../experiments/issue-464/initial-lab.json.gz) proved the
topology viable on Chrome but two producer timers targeting a common
deadline sometimes sent a burst in reverse. A FIFO now releases only
consecutive expired timers. The [corrected trials](../experiments/issue-464/lab464.jsonl)
and [distributions](../experiments/issue-464/lab464.csv) retain the
capability errors, owner ticks, acquisition identity and all timings.

* Chrome's nested worker threw `NotSupportedError` on the actual rAF
  request. The page and direct worker ran callbacks roughly every 16–17 ms.
  At regular 60 Hz, immediate nested, direct and page owners missed 10, 4
  and 3 levels respectively. Paired arrivals raised these to 13, 14 and
  13. Direct rAF missed 2 and 1 but median producer receipts rose from
  0.6/0.7 to 32.5/33.3 ms. A freshly requested texture can still equal the
  previous object, particularly when admission releases two entries at once.
* Playwright Firefox 146.0.1 ran direct and page callbacks around 8 ms.
  Adapter strings were empty. It reported the same texture across the
  initial unused opportunities. The nested retransfer raised
  `NotSupportedError` mentioning captureStream. The lab uses drawImage
  sampling. No cause is inferred from the error string. Direct rAF at
  60 Hz missed zero levels in both patterns. Direct immediate had 106/103 ms
  median receipts with 7/6 ms median first samples. Queue notification
  and sampling are distinct events.
* Playwright WebKit 26.0 (cached build 2311) ran rAF in all three
  topologies and exposed no WebGPU adapter. [Integrated controls](../experiments/issue-464/cross.jsonl)
  ran 24 software fields and correctly rejected the attempted GPU arm
  with 24 software draws and zero direct fields. Firefox ran the same
  1x Clean software and GPU sample and passed 24 Clean readbacks each for
  parity and the new palette guest. These short checks cannot establish
  browser parity. SafariDriver reported Safari 27.2. The WebKit tests
  do not cover the Safari application.

With [sampling disabled](../experiments/issue-464/silent.jsonl), direct
60 Hz immediate receipts still took a median 0.6/0.8 ms on Chrome and
102.5/107.0 on Firefox for regular/paired production. Chrome direct rAF
took 32.9/33.2. Removing the observer alone did not fix either delay.

ADB listed no devices. The display inventory exposed the M4 Max and no
second adapter. No Pixel/Mali, Adreno or Windows host was available.
No selectable physical refresh sweep was available. Guest rates and
headless callback intervals are independent. The unprivileged
`powermetrics` GPU sampler required superuser access. `pmset -g therm`
reported no recorded warnings or CPU power status. There is no temperature,
energy or sustained physical mobile evidence.

## Saturn pipeline

The [player patch](../experiments/issue-464/player.patch) applies over
the fixed #462 tree. The document boots the Video Worker and transfers a
MessageChannel endpoint to each owner. The Machine sends immutable chunks,
ordered boundaries and state operations directly. Only the bootstrap
endpoint travels through the page. The page still owns controls, PCM
admission, view changes and final application credit, and terminates both
workers. Transfers and structured cloning use fixed separate arms. Neither
sends a CPU image or ImageBitmap for the supported resident path.

| Mode in the archive | Work |
| --- | --- |
| off | Instrumented software with stock Wasm |
| rows64, rowsrotdelta, lab…tile, guard | Rebuilt #449, #456, #458 and guarded #460 |
| exp…color, exp…colorlocal | Corrected #462 immediate and page-pulse controls |
| stage…color | Same nested transport with the new decoder and sparse checkpoint |
| solo | Document-created worker and transferable channel |
| clone | Structured clone of the owned video chunk |
| encode | One submission for private work and final draw |
| pair | Single encoder after admission, bounded grouped validation and completion |
| solo without encode | Immediate separate private and canvas submissions |
| raf | Schedule each final draw at a worker callback, with a bounded timer |
| phase | Combined worker, split work and a short opportunity window |
| bank | Two private images per geometry, overlapping the next field with admission |
| probe, timestamps, check | Extra private notification, GPU queries or software readback, respectively |

The split path prepares compact direct writes, composition, motion and
history on the same queue before waiting for PCM. It tags the retained
surface with epoch, sequence and content generation. Queue order allows
the next update after final submission, before notification. Separate
FIFO retirement joins the validation result, completion, loss handling and
dependent reuse before returning a frame to the page. A replay receipt
only frees transport capacity. Playback still waits for page credit.
The [two-image variant](../experiments/issue-464/bank.patch) snapshots
changed output by GPU copy into the sequence slot and closes the private
validation scope. It releases replay to prepare the next version while
the current one waits for admission. Only the ordered canvas tasks share
the current view. A held version without an independent copy retains its
dependency through submission. Neither variant extends the Machine queue.

The phase arm samples actual worker ticks continuously. It waits at most
a requested 2 ms only near the end of the last measured period. The
rAF control requests a 24 ms timeout. Actual task delivery can take longer.
Neither uses a page tick. The first [mixed pilots](../experiments/issue-464/pilots.jsonl.gz)
hit the canvas identity guard even after yielding out of the callback.
The measured worker discards a repeated acquisition and retries in a new
task up to eight times, retaining exclusive ownership until submission.
Only a newly acquired texture is encoded, in that task. Persistent reuse
enters recovery. The original two-image worker lost a view change after
the last submission while completion was outstanding. Both workers now
wait for retirement and recheck the epoch, pending work and latest view.
A delayed task can add latency, and a fresh object alone cannot certify
delivery.

## Throughput, retirement and memory

Unpaced S-video, 96 warmup and 120 measured fields. Every field ran with
PCM in the existing finite benchmark sink. Values are fields per second.

| Work | Stock | #462 immediate | #462 spaced | Phase |
| --- | --- | --- | --- | --- |
| Moving | 499 / 530 | 1,304 / 1,281 | 60 / 60 | 457 / 559 |
| Mixed | 556 / 550 | 1,024 / 1,028 | 59 / 59 | 326 / 310 |
| Four-bit RGB888 | 481 / 479 | 1,047 / 1,043 | 59 / 60 | 265 / 348 |
| Eight-bit RGB888 | 505 / 504 | 383 / 370 | 60 / 60 | 342 / 295 |

Immediate split mixed Clean reached 884 / 985 versus single 952 / 980
and phase 780 / 752. Avoiding a mandatory refresh still left long tails.
The phase S-video mixed p95 was 11.8 / 12.5 versus 4.2 / 4.3 stock.
Capacity includes completed submissions and application callbacks. A
host can coalesce updates between samples.

The pair arm opens one validation scope over up to two complete encoders.
A queued task flushes a lone entry even if production stops. Both entries
await the same real completion and validation result. Any error applies
conservatively to the group. In unpaced mixed Clean, 10 of 120 fields
shared scopes in each trial. This reduced notifications to 115 but
throughput was 948 / 932. Moving saved 9 / 8 notifications. No pair formed
in either paced ablation for moving or mixed. The grouped arm also moves
encoding after admission, so this measures the resource strategy as a
whole. A batched notification is a small saving only when two fields
actually coexist.

In the paced moving ablation, median per-field sums of chunk transit
and receiver backlog were 0.3 / 0.4 nested, 0.2 / 0.3 direct transfer,
0.3 / 0.5 clone. Corresponding p95 application latencies were 5.9 / 5.5,
5.8 / 6.2 and 5.3 / 6.3. No reliable transport win. Worker and page clocks have separate
performance time origins. Very small negative differences are unresolved.

The new checkpoint stores nonzero 4 KiB blocks and exact final lengths.
Each pinned slot owns its table and materializes independent planes on
restore. Seven planes are still compared. A changed allocated page can
need a second zero comparison. Plane bytes include table capacity.
On unpaced mixed S-video the median rotation plane charge fell from
2,723,840 to 840,928 bytes and sampled linear peaks from 17.6 / 17.5 MB
to 14.4 / 14.7 MB. Median rotation cost was 0.6 / 0.5 versus 0.6 / 0.6 ms.
The two slot ceiling is 32 MiB of charged snapshot and journal payload
(two times 8 MiB each per slot), plus JS metadata, allocator overhead,
working state, restore scratch and GPU allocations. The inherited
4 MiB or 32-field rotation is at boundaries only. Row charges count
both Arc references conservatively. No total process RSS bound follows.

The [limit test](../experiments/issue-464/limits.jsonl) builds real SRV2
VRAM operations. Both workers accept 8 MiB and reject 8 MiB plus one byte
and 16 MiB for recovery even though both larger chunks replay successfully.
The wire also rejects 16 MiB plus one. The hard guard remains. An oversized
valid chunk can stop playback, an independent release blocker.

The paced nested ablation better isolates the checkpoint change. On moving
Clean, plane charge fell from 2,150,400 to 839,808 bytes and the pool
from 7,567,848 to 6,257,256. Median rotation time was 1.2 / 1.0 versus
1.5 / 0.9 ms. This trades contiguous storage for page allocations without
removing comparison work. It does not justify a standalone adoption.

## Coverage and accuracy

The [new MIT guest](../experiments/issue-464/guest.py) exercises scrolling
eight-bit NBG0 bitmap rows, RGB888 CRAM including index 255 and moving
sprites. Rows freeze the 512 source bytes and 1,024 palette bytes at beam
time. The packet tag selects 256 packed palette words, with sharing only
for identical immutable latches and palette within a packet. The shader
preserves index-zero transparency and all eight color bits. In each
unpaced trial the new decoder handled 26,880 rows versus zero on #462.
Expanding the record stride by 512 bytes and the upload capacity by
258,048 bytes costs memory even on older modes. There is no general
tile, rotation-address or VDP1 offload. Arbitrary CPU reads, held words,
drawing order, feedback and bus timing remain with Rust. A known sprite
interruption cannot justify a synchronous mapping on the guest bus.

In the S-video split comparison the 48-field eight-bit RGB888 windows
sent 241,240 bytes of payload and shared 10,704 of 10,752 row latches
versus 494,080 payload bytes on the previous unsupported path. Phase
median latency was 2.4 / 3.9 versus software 3.6 / 3.5. Phase p99 reached
6.6 ms. The one-submit arm reached 11.6 ms. The smaller upload did not
consistently improve the user-visible path.

## Application latency and pacing

Each entry is p50/p95/p99 in ms from the Machine's field start through
the page callback, in forward and reverse order. The warmup was 340
fields before each 120-field moving or held window. Sustained trials
used 80 warmup and 480 measured fields with S-video. Both used real
AudioWorklet-paced 1x playback.

| Work | Stock | Phase |
| --- | --- | --- |
| Moving Clean | 2.9/4.2/6.0 · 2.9/4.4/4.7 | 3.7/5.4/7.0 · 3.6/5.5/6.5 |
| Moving S-video | 2.8/4.2/6.1 · 2.8/3.8/4.2 | 3.4/5.2/6.2 · 3.9/5.5/6.2 |
| Held Clean | 3.1/4.4/5.1 · 2.8/4.1/5.0 | 2.9/4.8/6.0 · 3.3/4.8/5.6 |
| Held S-video | 3.0/3.9/4.3 · 2.9/4.4/4.5 | 3.1/5.0/5.8 · 3.1/6.5/7.3 |
| Sustained mixed | 3.7/5.1/5.5 · 3.9/5.3/5.8 | 3.8/6.4/8.2 · 4.3/6.7/8.8 |
| Sustained stress | 4.1/4.9/5.2 · 4.1/4.9/5.3 | 4.3/6.8/8.4 · 4.1/6.4/8.3 |
| Sustained moving | 3.0/4.7/5.4 · 3.1/4.8/5.5 | 3.7/6.2/7.5 · 3.8/6.1/8.1 |

Early Prism after just 12 warmup fields favored phase. Over the next 36
fields its Clean median was 1.2 / 1.0 ms versus 3.7 / 2.7 software,
and S-video 1.0 / 1.0 versus 2.7 / 2.8. Clean first callbacks took
80.9 / 83.0 versus 164.3 / 83.5 ms. This short startup sample gives a
different picture from sustained or warmed moving work.

Each warm moving Clean phase window issued 120 compact writes and
dispatches, 26,624 payload and 4,800 directory bytes, 240 command
submissions and 120 final notifications. Median guest production took
1.9 / 2.0 ms, video replay 0.7 / 0.7, queue completion 0.8 / 0.8 and
validation 0.3 / 0.2. Retirement after launch took 0.8 / 0.8. Validation
overlaps notification, and replay can overlap production. Summing these
medians double counts work. Sampled playback/video/sound Wasm occupancy
was about 9.5/4.0/7.7 percent. The held Clean arm reused all 120 fields
without an extra draw or notification in both windows. It still paid
for real CPU work, journal ownership and periodic snapshots.

Sustained mixed delivered 59.5–59.6 fields/s. Worklet underflow deltas
in sample frames were 0 / 1,307 stock versus 1,000 / 854 phase. Stress
was 1,272 / 1,319 versus 1,306 / 1,033 and moving 1,532 / 1,539 versus
1,196 / 1,121. None dropped samples. Mixed queued audio at the end was
13.6 / 13.5 ms versus 6.5 / 3.2 ms at 44.1 kHz. Ring depth measures only
one component of AV delay. All eight transitions per input window reached
callbacks. Input p50/p95 was 17.0/17.9 and 16.7/19.1 stock versus
16.2/17.7 and 16.7/20.8 phase. These short windows do not bound
input-to-photon or speaker latency.

The timed SH-2 stress control gave 4.4 / 4.4 median and 5.3 / 5.3
p99 stock versus 3.1 / 2.6 and 6.5 / 6.3 phase. Eight separate audio
probes logged 39 distinct shortage reports including startup, 21 on
phase. Received equaled rendered at an empty ring, 44.1 kHz without
stretching. The Worklet reports periodically and cannot attribute
individual shortages to particular GPU commands.

Separate GPU timestamp diagnostics on moving, mixed and eight-bit
RGB888 returned median composition and draw intervals around 0.066 ms.
Quantization limits interpretation. The extra private queue notification
probe did not show completion before page admission outside the 0.31 ms
clock uncertainty in any of the six 48-field windows. A notification
can trail actual readiness. The normal path waits only for the joined
draw fence and validation. It never maps a timestamp buffer.

The 48-field S-video control on the low-video loop took 5.0 / 5.0 ms
median stock and 5.2 / 5.1 phase. All 48 candidate fields reused their
image. Hardware Lab also retained all 48. The rotating variant exercised
10,752 rotation rows per trial with medians 4.0 / 3.7 stock versus
3.6 / 3.5 phase but p95 rose from 4.8 / 4.7 to 5.9 / 5.9.
Playback start to first callback on rotation was 85.3 / 86.9 ms versus
85.3 / 83.4. The tables also separate initial readiness and first draw.

## Delivery and observation

The [observer table](../experiments/issue-464/presentation464.csv) joins
distinct markers from canvas capture and Chromium compositor screenshots
against the measured sequence range. Each of the isolated trials used
90 fields after 40 warmup. Counts are missing from both observers.
Times are first compositor sample p50/p95/p99 from field start, excluding
missing IDs. A short median with many missing samples can be selection
bias. A callback or completion alone is never counted as an observed image.

| Clean at nominal 60 Hz | Missing | First sample in ms |
| --- | --- | --- |
| Stock | 13 / 8 | 19.5/24.3/25.1 · 20.3/22.4/23.7 |
| Corrected #462 immediate | 13 / 17 | 19.2/23.0/24.6 · 19.7/23.4/24.4 |
| Corrected #462 spaced | 0 / 0 | 38.6/42.7/46.0 · 38.3/43.0/45.6 |
| Direct split immediate | 14 / 23 | 20.3/24.0/24.5 · 7.3/22.8/25.0 |
| Direct split every rAF | 0 / 0 | 51.2/53.9/54.9 · 50.8/53.9/55.1 |
| Direct split phase | 16 / 11 | 19.8/25.3/27.7 · 20.1/25.3/25.7 |

Neither observer recorded reversed IDs. Only 4 of 27 phase misses lacked a page rAF tick between adjacent
submissions even with the inherited ±0.31 ms uncertainty. With a 24 ms
admission and notification delay every ninth field that rose to 34 of 51.
Delayed misses were 22 / 17 stock, 31 / 30 split immediate and 28 / 23
phase. The phase p99 reached 42.7 ms. At 50 Hz the corresponding counts
were 0 / 3, 1 / 2 and 2 / 3. A page tick cannot prove that a submitted
canvas was available to that composite. Neither observer can distinguish
all sampling loss from actual coalescing.

With stream sampling alone the same three arms missed 10 / 16, 18 / 15
and 21 / 19. Screenshots alone missed 11 / 9, 13 / 13 and 19 / 11.
All six held windows captured all 29 complete three-field IDs. With
markers and the page clock but neither image observer, phase p95
application latency was 5.3 / 6.8 versus 4.9 / 4.3 stock. In the
isolated phase windows only 14 / 10 of 90 fields waited for the local
opportunity, with conditional median waits of 2.6 / 2.7 ms.

The two-image test exposed a real dependency change. In the extra delayed
series, private submission for the *following* field preceded the current
field's PCM admission by more than the clock allowance 10 times in each
90-field window, versus zero with the single retained surface. Total
private submissions before their own PCM admission rose from 10 to 20.
Nevertheless, the two-image path missed 27 / 28 IDs versus 21 / 26 phase
and 15 / 15 software. Application p99 was 55.8 / 56.7 ms versus 56.4 / 55.9
and 26.6 / 26.4 respectively. PCM and GPU delays can compound for a
receipt, even if an earlier observer sees the image.

In ordinary 96-field mixed Clean trials the extra image copies cost
286,720 bytes for a progressive frame and 573,440 for double density.
Tracked textures reached 4,014,080 bytes versus 2,293,760 with phase.
Two-image medians of 3.1 / 2.6 ms improved on 3.6 / 3.8 phase but p99
was 10.9 / 6.9 versus 7.0 / 8.8. On moving Clean the two-image p99
reached 12.3 ms. There is no consistent net benefit to the extra copies.

## Checks and recovery

* Candidate formatting, Wasm Clippy with warnings denied and all 1,275
  native library tests passed. They include immutable beam rows with
  later VRAM and CRAM mutation, page boundaries and zero/short/empty
  plane transitions. The [paired Wasm runs](../experiments/issue-464/differential.txt)
  compared 13 setups × 128 fields plus 46 fixture fields, including
  registers, guest-visible state, PCM, timing, saved machines, periodic
  checkpoint reconstruction and restore continuity.
* Chrome ran 14 guests × four filters × 16 fields, then 14 × 24 Clean
  with delayed completion and another seven × two × 16 on the two-image
  worker. All 1,456 readbacks passed. Checks include fresh software
  images on reuse, exact raw sources and Clean, exact weave on mixed and
  parity and the existing one-level CRT allowance. All 24 isolated
  [Chromium 145 shell cases](../experiments/issue-464/shell.csv) passed.
* [Boundary probes](../experiments/issue-464/boundaries.jsonl) matched
  full and half-size parity screenshots and save, debug step, restore
  and resume. Reset with two occupied slots delivered only the new
  epoch's callbacks 2 and 3 and drained both queues. The
  [control probes](../experiments/issue-464/controls.txt) covered reordered
  messages, delayed PCM, focus, visibility, touch, gamepads, fullscreen
  and wake lock. Disconnecting the presentation port triggered its watchdog.
  Duplicate transfer failed synchronously. Both preserved all 32,768
  backup bytes and matched callback and credit prefixes. The DPR 2 UI case
  had matching 880 × 660 bounds and four distinct filter images, but its
  fullscreen flag was false at sampling. The independent shell controls
  explicitly assert entry into native and fallback fullscreen.
* The [Chrome tab](../experiments/issue-464/lifecycle.jsonl),
  [minimize](../experiments/issue-464/minimized.jsonl) and
  [foreground](../experiments/issue-464/foreground.jsonl) trials sent
  freeze and resume commands during S-video playback. A
  [Firefox tab trial](../experiments/issue-464/ff-tabs.jsonl) also put
  another page in front. All kept consecutive fields on software and
  both workers, with no page errors. None produced a visibility, freeze
  or resume event in headless mode. Only the scripted visibility tests
  exercised that handler. Actual background suspension remains unverified.
* The [review probes](../experiments/issue-464/regressions.mjs) held
  completion of the final draw at sequence 23 while the filter changed from
  Clean to RGB to S-video. Both workers completed the S-video redraw
  without another field. The [same tests](../experiments/issue-464/regressions.jsonl)
  closed the separate Machine-to-Video port during a manual save and with
  fields 24 and 25 outstanding. Chrome delivered no timely close event.
  The new capture timeout rejected the save and the existing field
  watchdog stopped playback, each in about five seconds. Suppressing the
  close listener explicitly also exercised the capture timeout. All runs
  retained exactly 24 callbacks and credits, drained both queues and
  preserved all 32,768 backup bytes. These timers depend on worker task
  delivery and cannot bound wall time while a browser is suspended.
* The [original fault records](../experiments/issue-464/partial/) stopped
  hashing at sequence 143 but ran for 162–187 callbacks, leaving 673
  subsequent fallback callbacks unpaired. They are excluded from recovery
  verification. The repeat stopped both producers before starting sequence
  144. Each run delivered 144 callbacks and credits and drained both queues.
  **All 3,169 fallback hashes across 28 fault runs matched software** from
  the first recovered field through the final callback.
* [Pending-field failures](../experiments/issue-464/recovery.jsonl)
  destroyed devices, invalidated commands and unconfigured contexts at
  30, 31 and 32 around rotation at 31 on parity and eight-bit RGB888.
  These accounted for 2,034 comparisons. The
  [two-image variant](../experiments/issue-464/bank-loss.jsonl) added 684
  for the same faults injected at 30.
  [Held device loss](../experiments/issue-464/held-loss.jsonl) added 113
  and the [near-limit fault](../experiments/issue-464/near.jsonl) added
  109. The latter moves the rotation point to 90 percent of the same
  hard ceiling and exercises a 19-chunk prefix.
* A [concurrent filter change](../experiments/issue-464/view-loss.jsonl)
  during device loss recovered sequences 30 and 31 and matched 114 hashes.
  The original run also saw an earlier outstanding fence fail. The
  [controlled repeat](../experiments/issue-464/view-earlier.jsonl) delayed
  notification for 29 through the loss at 30 and explicitly failed that
  earlier draw. Both fields recovered and all 115 hashes matched.
  Across the repeated fault runs the largest charged pool was 13,927,932
  bytes, linear memory just after restore reached 16,056,320, restore
  took 3.6–6.0 ms and replay through presentation took 1.8–35.0 ms.
  Linear memory includes temporary reconstruction and retained Wasm
  pages, excluding browser allocations.
* The [six paired fault saves](../experiments/issue-464/fault-saves.jsonl)
  delayed PCM after injection at 24 and compared board, renderer,
  registers, PCM, preview, framebuffer, backup RAM and screenshots at
  save, step, restore and resume. Raw hash probes and state comparisons
  are separate. They do not establish identical filtered output or
  persistent state after every possible failure interleaving.

## Reproduction

The [field archive](../experiments/issue-464/windows.jsonl.gz) retains
the whole player windows with served hashes, including startup, producer,
Worklet, CPU and GPU counters. The [summary](../experiments/issue-464/results464.csv)
and [observation table](../experiments/issue-464/presentation464.csv)
are generated from these records. Blank means unavailable. The
[reducer](../experiments/issue-464/results.py) reuses the #462 marker and
clock calculations and checks the actual builds, work, credit ceiling,
sequence continuity, reverse order, activation, timing dependencies,
readbacks and recovery oracles.

* `ownership` adds sequence, private generation, optional private
  notification time, tick count, estimated ms to next tick, group size,
  actual final queue notifications charged to this field, new RGB888 rows
  and sum of chunk transit times. `notified` counts logical fields covered.
  GPU time queries and extra private notifications are diagnostic only.
* `timeline` contains sequence, epoch, field start, admission at the
  worker, legacy tick, draw launch or submission, retirement, callback and
  reuse. `dependencies` carries actual first private submit, canvas submit,
  joined queue completion, queue depth, early work and concurrent
  preparation. Null canvas submit on a retained field means no new draw.
  A committed field here means application acceptance. A browser-internal
  swap or compositor commit cannot be identified from these events.
* `pcmOrder`, `phases` and `generations` retain the
  [#462 definitions](gpu-rendering-issue-462.md#reproduction). Fault
  costs append the linear memory high water sampled after reconstruction.
  Observer, phase, copy, upload and JS encoding timings include timer
  granularity and scheduler noise. Worker busy fractions sample Wasm
  calls over a window. They omit other JS, driver and GPU process CPU
  work. A zero or missing sample cannot establish zero cost.

Run the offline checks from the repository root.

```sh
e=experiments/issue-464
python3 "$e/results.py" --archive --complete
for table in results464 presentation464 lab464; do
    cmp "target/$table.csv" "$e/$table.csv"
done
```

For a new run use a fresh target/445, the [build prerequisites](setup.md),
Chrome, the Chromium 145 shell and Playwright Firefox and WebKit. The
optional `WEBKIT` and `FIREFOX` variables select Playwright-compatible
executables. This run used the cached WebKit 2311 pw_run.sh. The reference
Playwright package expects a different default WebKit revision. The
benchmark server intentionally omits nonessential assets including the
service worker, so the console contains 404s.

```sh
npm ci --ignore-scripts
e=experiments/issue-464
mkdir -p target
node "$e/lab.mjs" >target/lab464.jsonl
cargo install --offline --locked --root target/cli wasm-bindgen-cli --version 0.2.129
export PATH="$PWD/target/cli/bin:$(dirname "$(rustup which --toolchain 1.100.0 rustc)"):$PATH"
sh "$e/build.sh"
sh "$e/manifest.sh" >target/build464.sha256
diff "$e/SHA256SUMS" target/build464.sha256
(cd target/445/stage && cargo fmt --check && cargo test --locked --lib &&
 cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings)
node "$e/limits.mjs" >target/limits.jsonl
node "$e/probe.mjs" differential >target/differential.txt
sh "$e/sweep.sh" verify overlap states ui
sh "$e/faults.sh"
WARM=80 FIELDS=48 node "$e/probe.mjs" shell >target/shell.csv
node "$e/other.mjs" >target/cross.jsonl
sh "$e/sweep.sh" throughput capacity warm isolated prior ablate
WARM=28 FIELDS=16 node "$e/run.mjs" banks >target/banks.log 2>&1
sh "$e/sweep.sh" sustain pal delayed inputs timed stream screens bare held pcm light
sh "$e/sweep.sh" audio profile split clean paced
sh "$e/extra.sh"
python3 "$e/results.py" --complete
```

The strict filter-change probe can still encounter an earlier failure
and fail its specific 30/31 assertion. The separate `EARLIER464` probe
requires 29/30. Preserve the observed order and verify every
raw hash before drawing conclusions. Hosted CI, publication, review
and merge are outside this local checkpoint.
