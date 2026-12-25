# Scheduling sealed raster and Sound events (#411)

**Decision — reject this dispatch policy.** Starting raster batches earlier
reduced the time from starting a field to drawing it on the mixed guests.
It also made successive presentations less regular. Longer runs with
unmodified production Workers on the baseline confirmed more gaps over
20 ms. Only the report and the [reproduction files](../experiments/issue-411)
belong in the repository. Related to #138, #288 and #17.

## Question and choice of work

Can the player hide more scanout under board execution without predicting
either CPU's next access? The [earlier deadline
experiment](runtime-performance.md#overlap-renderer-replay-at-a-sound-yield)
already starts replay once near the end of some paced fields. The renderer
and the remote Sound owner already run concurrently across fields. Counting
their total busy time as new parallelism would be misleading.

The [slave experiment](sh2-worker-experiment.md) found even register work
expensive to exchange. The [DMA investigation](runtime-performance.md#whole-dmac-units-across-device-edges-373)
found thousands of potentially intervening edges in one field.
Both SH-2s, SCU and DMA can cause a bus transaction, exception or wakeup
within the current scheduling interval. A cache hit now says nothing about
the next instruction, the other CPU's interrupt input or a buffered DMA
write. Keeping that chain on the board leaves one useful question about
**already produced** device events. When a batch of Sound advances is
independent of a raster prefix and of continuing the board, can we release
all three at once? This changes the dependency graph *inside* a field.
It leaves thread placement to the browser and uses the existing owners.

[Jensen et al.](https://www.informs-sim.org/wsc25papers/con269.pdf)
consider both direct conflicts and the earliest conflict reachable by
creating another event. Here the table is small enough to specialize by
hand. [BatchSim](https://ieeexplore.ieee.org/document/10682648/) motivates
grouping small tasks across cycles. Neither paper measures this machine.

## Graph and independence limits

| Task | Reads | Writes | First possible conflict and limit |
| --- | --- | --- | --- |
| Board interval | CPU state, both caches, bus grants, devices and interrupt inputs | Same, WRAM, timers, SCU, DMA, VDP1 front, video journal and Sound outbox | A store can schedule a DMA or enable an interrupt at delay zero. Serialize both CPUs and every board event in the original order. |
| Replay through a sealed raster edge | Owned command bytes, renderer's VDP1 surface, VDP2 registers, VRAM, CRAM, beam history | Private raster, latched operands, rows and pixels | The next journal command can change this very line. Stop at the last emitted command. Only the next FIFO item can extend it. |
| Confirm a Sound prefix | Ordered records, private RAM, 68000 and SCSP state | Same, confirmed PCM, owner time | A read can be created before the next periodic yield. Never confirm past the supplied frontier. A hold requires the exact requested time even with no records. |
| Present, pause, capture or reset | Receipts, output streams, canonical owners as required | Screen, audio queue or replacement state | Zero delay. Preserve field markers, sequence and epoch checks, two credits, Sound settlement and the renderer boundary check. |

A board node ends at the existing relaxed scheduler's Yield, Hold or Done.
On Yield the board has attached its pending front changes. Sound admission
already excludes a live RAM request, Main IRQ or Main IRQ enables, CD audio
and unsafe ownership boundaries. In the new [field graph](../experiments/issue-411/graph.mjs)
a ready group requires a singleton FRONTIER record at the current remote
Sound time on each Yield, strictly increasing within the run. Group three
consecutive such events (normally 3 × 32,768 reference clocks). This leaves
several groups in an NTSC field. Enqueue one Sound packet retaining every
record, flush the owned raster prefix and resume the board. The next board
node depends on neither consumer's result until a barrier. There is no
additional lock, shared Wasm memory, guest-time advance or rollback.

A write, same-time tie, enable change, handoff, abandon, unexpected packet,
hold or field end closes the group. Deliver the partial prefix first, then
the original packet separately, in order. Leave raster work to normal
journal capacity and field drains if no group qualifies. A held CPU waits
for canonical Sound before issue. For example, the next instruction can
enable MCIEB, allowing an SCSP event to reach the interrupt controller
before a predicted frontier. The lower bound on this indirect path is zero.
DMA reads and changes to CD audio can instead force Main's retained local
replay. No classifier guesses their addresses or extends the bound. The
owner's existing unconfirmed lookahead has no new commit rights.

Raster replay remains one FIFO. A front change precedes the relevant
HBlank composition, erase follows it, and writes flush earlier dots.
Clock changes, field parity, retained rows, modes and resets remain in
that same order. The two FIFOs share no mutable guest state. Neither
worker can use its host completion order to schedule an earlier guest
event. Exact and unavailable-owner paths retain their original dispatch.

## Reproduction

Use a clean checkout of `d4a8996facada3b8ef334ad263c76330f93449cd`
with this experiment directory. The assigned GitWeave checkpoint
`7e10a075b41a4ee13dc3583cb9720af797760f14` had the identical tree.
The live main ref was checked before the experiment. Follow [setup](setup.md)
and select Rust 1.100.0 with the Wasm target and wasm-bindgen 0.2.129.

```sh
export BROWSER_CHANNEL=chrome
npm ci
sh scripts/build-web.sh
d=experiments/issue-411
python3 "$d/guests.py"
python3 "$d/prepare.py"
cp "$d/oracle.rs" examples/issue411.rs
cargo run --locked --all-features --profile test --example issue411
mv examples/issue411.rs target/411/issue411.rs
NATIVE=1 node "$d/verify.mjs"
node "$d/browser.mjs"
python3 "$d/measure.py"
python3 "$d/measure.py" --throttle
python3 "$d/reduce.py" > target/411/runs.csv
python3 "$d/confirm.py" > target/411/confirm.csv
```

The [generator](../experiments/issue-411/prepare.py) checks each source
anchor and writes isolated overlays under `target/411`. A keeps the stock
scheduler, B replaces only the relaxed dispatch loop. Both use the same
Wasm and instrumentation. Keep the overlays outside the public asset
inventory. The [guest builder](../experiments/issue-411/guests.py) reuses
original MIT code only. CPU runs two division loops with bitmaps, effects
and a busy 68000. AV combines RBG0, repeated textured VDP1 drawing, SH-2
arithmetic and effects with the 68000 running. Poll reads Sound RAM and
stores the result to Work RAM after each countdown with both bitmaps and
Sound live.

## Measurement definitions

The [runner](../experiments/issue-411/measure.py) starts a fresh browser
per launch, AB then BA per scenario. Score exactly fields 61–180, using
the actual presentation time of field 60 even if Playwright wakes later.
Keep every draw, input, clock, guest instruction, validation and PCM sample.
RGB uses the normal paced player, Canvas, WebGL CRT and AudioWorklet.
Custom BIOS playback can adjust the audio reserve. Unity additionally
selects the Worklet's fixed 1× playout for the same stream. Timed keeps
the relaxed scheduler with the cache and bus models enabled. The other
runs use default lean eligibility and the existing region compiler.

Capacity uses unpaced playback with clean Canvas. The stock Worklet credit
would cap even an unpaced run at the audio clock. Only in this measurement
the harness queues owned PCM packets in order outside the credit loop,
then stops the producer and awaits delivery through the real audio path.
This costs extra queue memory and cannot establish paced performance.

The [reducer](../experiments/issue-411/reduce.py) uses the following units
for the per-launch CSV.

- Gap measures consecutive draws, produce runs from before board execution
  through the last yield, and latency ends after presentation. Startup
  runs from the Play request to first draw. Times are ms. Counts over
  20 and 33.4 ms, rendered frames, underflow and drops cover the window.
- Graph nodes are board calls, Sound receive packets and video replay
  chunks. Fan counts releases by number of distinct successor owners
  including a runnable board continuation. This is available work subject
  to FIFO predecessors. Pairs count full graph releases and noPair counts
  fields without one. Holds count actual synchronous waits.
- Work and span sum per-field service and longest weighted path in this
  graph. Advance each owner from the later of its FIFO predecessor and
  producing board node. Join Sound on Hold, charging remaining wait through
  the next board call, and take the maximum at the field cut. This isolates
  dispatch dependencies. It excludes inter-field backlog, draw and audio
  credit waits. The ratio measures potential concurrency.
- For evidence of execution, intersect each replay interval with **later
  board calls in its own field**, subtracting 0.2 ms per intersection for
  timer resolution, flooring at zero. This excludes pre-existing overlap
  with the next field. These are elapsed Worker intervals and can include
  descheduling. Queue time is send to consumer start. Schedule time includes
  the eligibility check, taking records, copying, posting and prefix flush.
  Hold time includes the owner round trip.
- Busy fractions use the benchmark's 200 ms Wasm samples. Memory is the
  latest linear memory size in bytes per owner, excluding JS, GPU and
  process overhead. JIT retirement, handoffs, returns and replays are
  session counters at pause and can include trailing in-flight fields.
  Load is the host one-minute load average before launch.

## Validation design

The [native oracle](../experiments/issue-411/oracle.rs) runs six fields
without either remote owner. Its records include each field's peripheral
clock, both register files and PCs, every pixel and all drained stereo PCM.
The [Wasm differential](../experiments/issue-411/verify.mjs) runs the fixed
policy and the graph with Video first and Sound first. It compares those
native bytes, checks renderer boundaries, compares Sound registers and
compares complete board and renderer save bytes after fields 3, 6 and 8.
It restores after field 3 and cold boots after field 6. This covers
serialized memory, cache, DMA and interrupt state at the checkpoints.
Each policy uses the same timing mode as its reference. Exact is an
unsupported-mode control. Relaxed interleaving and lean cache behavior
retain their existing accuracy limits.

Besides the three measurement guests, the matrix includes SH7604,
slave-raster, dual-sh2, scsp-dma and video-writes. The dispatcher tests
exercise equality, a future timestamp, an enable, a RAM write, an unknown
tag and an empty hold. A separate owner test queues two
writes to the same Sound RAM word behind a frontier. Swapping their
same-clock order changes CPU readback from 0xabcd to 0x1234. The
negative control takes an actual polling hold
and improperly confirms one more 256-clock slice. The real owner must
reject the ensuing earlier finish time. A scheduler that used the next
periodic frontier as permission to confirm would cross this edge.

The separate [browser comparison](../experiments/issue-411/browser.mjs)
uses the production client and nested Workers, including the direct
presentation port. It checks all six field clocks, hashes every presented
image, joins ordered PCM including remaining samples after settlement,
and compares both serialized owners. Worker packet lengths can vary with
delivery time. The comparison covers the continuous stream. One pass
delays every renderer message. Another drops the first full batch by
injecting a Sound receive error and compares with the corresponding loss
of an ordinary frontier on A. The injected error must trigger fallback.

## Measurements on 2026-12-25

Apple M4 Max, 16 cores, 64 GiB, macOS 27.2.1 arm64, Chrome
159.0.8154.113 headless (ANGLE Metal), Node 26.12.1, Playwright 1.58.2,
Binaryen 127, Rust 1.100.0. Both arms used the same production package.
The profile build warned about control-flow hash mismatches for
`audio_samples`, `mount_cue` and `sound_worker_field_eligible`.
[SHA-256 inventory](../experiments/issue-411/versions.json) covers the
guest ROMs, both Wasm variants, glue and player sources before the common
benchmark prelude. [All 40 windows](../experiments/issue-411/runs.csv)
include percentiles, communication, memory, occupancy and activation counts.

This was a busy shared host. Local tests and other jobs were active.
One-minute load averages were 51–74 and decreasing overall. Each row
shows the launch sequence in fields/s. The pairs control order but
cannot remove variable contention. Slow uses the existing desktop 2.7×
page and Worker approximation. Its artificial waits count toward Worker
occupancy and overlap. It is unsuitable for estimating device power,
thermal behavior or actual mobile speed.

| Guest, path | A | B | B | A |
| --- | ---: | ---: | ---: | ---: |
| CPU, capacity | 123.17 | 126.38 | 122.04 | 123.65 |
| CPU, RGB | 59.99 | 59.98 | 60.01 | 59.98 |
| CPU, slow RGB | 44.98 | 45.33 | 48.45 | 45.58 |
| AV, capacity | 155.24 | 165.15 | 161.33 | 159.45 |
| AV, RGB | 59.85 | 59.92 | 59.89 | 59.93 |
| AV, unity RGB | 59.67 | 59.90 | 59.87 | 59.86 |
| AV, timed RGB | 59.88 | 59.92 | 59.82 | 59.83 |
| AV, slow RGB | 56.46 | 56.28 | 56.76 | 54.69 |
| Poll, capacity | 138.01 | 152.40 | 162.12 | 164.68 |
| Poll, RGB | 59.76 | 59.70 | 59.76 | 59.77 |

### What actually overlapped

Normal RGB means per field across the two launches. Nodes count board,
Sound and replay tasks together. Forks count releases to all three chains.
The last column gives sampled Wasm occupancy percentages in that order.

| Guest | Nodes | Forks | Work/span | Span ms | Same-field overlap ms | Scheduling ms | Busy % |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| CPU A | 29.70 | 0.70 | 1.20 | 9.43 | 0.42 | 0.222 | 48 / 7 / 14 |
| CPU B | 25 | 4 | 1.40 | 7.94 | 1.14 | 0.190 | 48 / 6 / 14 |
| AV A | 29.50 | 0.50 | 1.17 | 8.74 | 0.20 | 0.124 | 38 / 6 / 17 |
| AV B | 25 | 4 | 1.55 | 6.72 | 1.18 | 0.127 | 39 / 6 / 17 |
| Poll A | 40.05 | 0 | 1.12 | 7.34 | 0.09 | 0.242 | 23 / 6 / 14 |
| Poll B | 39.35 | 0 | 1.00 | 7.56 | 0 | 0.177 | 23 / 6 / 14 |

CPU and AV each emitted 1,680 periodic and terminal frontiers per
120-field window. B combined 1,440 into 480 full batches and sent the
remainder in 240 packets, 2.33 advances per packet overall versus 1.
Both arms sent 15,120 bytes to Sound. For these steady intervals the CSV counts 9/18/27-byte
packets as frontier-only. No such packets occurred
in Poll. B sent 600 video chunks versus 204 on CPU A and 180–181 on AV A.
AV video traffic grew from about 758 kB to 760 kB. CPU's much larger
front updates took about 32.2 MB either way. AV B overlapped later board
execution in 238 of 240 fields versus 111 for A. Unpaced A already
overlaps other fields but had zero measured same-field overlap.

The board remained the bottleneck. In capacity runs it occupied 96–97%
of elapsed time on AV, versus about 42% for Video and 15–16% for Sound.
B moved replay earlier without shortening the CPU chain. Even the
measured AV B span can exceed the sustained field period because two
fields can be in flight. In paced RGB the p95 queue delay ranged from
0.3 to 1.0 ms on CPU/AV A and 0.1 to 0.3 ms on B. Peak sampled linear
memory was 20.125 MiB for playback, 12.4375 MiB for Video and 4.0625 MiB
for Sound. Both arms reached these sizes. No additional Worker was used.

Poll created 2,241 held reads per 120 fields. All 120 fields fell back
to ordinary ordered Sound packets with no graph fork. The holds took
2.06 ms/field on A and 1.92 on B. B also lost the old deadline release
at these holds. This workload retired about 6.35 million generated
instructions per paced session. CPU and AV retired only hundreds or a
few thousand, so their results say little about sustained JIT execution.
The timed AV control retained the latency effect with cache and bus
timing enabled.

### Player costs

Normal RGB mean of each launch's nearest-rank percentiles, in ms.
Stalls are totals over two 120-field windows.

| Guest | Draw gap p50 / p95 / p99 | Board start to draw p50 / p95 / p99 | Gaps >20 ms |
| --- | --- | --- | ---: |
| CPU A | 16.60 / 19.00 / 23.50 | 9.10 / 14.15 / 15.90 | 7 |
| CPU B | 16.60 / 20.30 / 21.65 | 7.50 / 12.85 / 14.15 | 14 |
| AV A | 16.80 / 18.85 / 20.50 | 8.55 / 11.95 / 14.75 | 5 |
| AV B | 16.45 / 20.90 / 22.25 | 6.15 / 9.40 / 11.50 | 19 |
| Poll A | 16.55 / 19.70 / 21.60 | 7.55 / 9.80 / 12.90 | 8 |
| Poll B | 16.65 / 21.55 / 23.60 | 7.80 / 11.20 / 13.55 | 31 |

No measured window reported underflows or drops. The Worklet remained
active. During slow runs the BIOS reserve could reduce the sampled playout
rate as far as 0.84. Only the separate fixed-rate control guarantees
unity throughout. No normal RGB gap exceeded 33.4 ms in these windows.
Slow CPU had 10 such gaps on A and 9 on B, slow AV had 3 and 4.
Play to first draw ranged from 182 to 632 ms across the matrix.

The native serial checks are separate. Six cold lean fields with output
collection took 647 ms (CPU), 367 ms (AV) and 88 ms (Poll) in the
optimized test profile with assertions. These single validation runs
under load do not estimate a native speedup.

### Check without Worker probes

The [confirmation run](../experiments/issue-411/confirm.py) uses the
stock web directory for A and changes only `sound-client.js` for B.
The common benchmark's Wasm busy sampler and page counters remain.
It repeats normal RGB playback through field 360 to include the retained
row eligibility window. [All 12 runs](../experiments/issue-411/confirm.csv)
include the Sound client hashes, startup times and audio results. Each
launch had at least one long gap (maximum 65–106 ms). The cause of the
longest gap was not isolated.

| Guest | A fields/s | B | B | A | Gaps >20 ms A → B, out of 600 |
| --- | ---: | ---: | ---: | ---: | ---: |
| CPU | 59.294 | 59.312 | 59.298 | 59.214 | 42 → 54 |
| AV | 59.166 | 59.106 | 59.249 | 59.141 | 40 → 60 |
| Poll | 59.179 | 59.117 | 59.211 | 59.021 | 37 → 63 |

There were zero measured drops and underflows here too. The AV and Poll
throughput differences changed sign between pairs. On CPU the small
improvement was less than the spread of the baseline repeats. With this
level of contention the results cannot resolve small effects. The
within-field latency result is promising, but a shorter critical path
does not establish better sustained presentation. The replacement
also loses overlap on a busy Sound reader. There is no basis for
enabling it in the player. Actual mobile devices, thermals, power and
private firmware or media were untested. No deployment or post-merge
check is required for this experiment.

## Validation results

- All eight native/Wasm comparisons passed in all three modes. Across
  eight fields including the restore and reboot, each candidate order in
  lean playback released 30 batches on CPU, 20 on AV, 30 on scsp-dma
  and none on Poll. Poll stopped 144 times for Sound (140 with the
  timed CPU). Exact released none. Both negative controls detected the
  invalid order or time. The tie control first runs two complete fields
  so that Sound is active before requesting the first frontier.
- The Chrome Worker comparison passed for all eight guests in both
  normal and delayed delivery, with 4,423 stereo frames per guest and
  equal paused state digests. Under injected packet loss the healthy
  and fallback **board** encodings differed even on A. B matched A's
  fallback encoding. Clocks, PCM, pixels and renderer state also matched
  healthy playback. The source of that inherited byte difference was
  not localized. No claim of identical healthy and failed encodings is
  implied.
- All 1,761 tests in the CI configuration, `cargo test --locked --all-features`,
  passed. Fixture reproducibility, Rust formatting, locked build, default and
  all-feature native Clippy, and all-feature Wasm Clippy with warnings
  denied passed. The final web build passed all 37 Node runner, pacing,
  audio and region tests. The first runner attempt and an early
  player pilot during web generation lacked the complete assets or
  region glue. Only finished packages were used for the reported runs. Chrome 159 timed out
  entering fullscreen in the UI and CRT groups on the stock player.
  With the pinned Chromium Headless Shell 145.0.7632.6, the unchanged
  `npm run test:browser` passed all 79 groups and the aggregate check
  (35 shared and 44 scenarios). The Playwright installer stalled during
  extraction, so the same downloaded shell archive was unpacked locally.
- The additional default-feature `cargo test --locked` stopped at
  `tests/smpc_transactions.rs:64`. The assertion on the pending RESDISA
  count below 807 failed again in isolation. This is the
  [previously reproduced failure](validation-issue-378.md#earlier-checks-before-integration).
  The isolated all-features test passed. The remaining 22 default
  integration binaries and doc tests passed separately. Production
  sources, fixtures, tests and Cargo inputs are byte-identical to main.

The browser suite covers the public package. The experimental overlays
are exercised separately by the Worker differential and the benchmarks.
The native and browser regressions include guest DMA and interrupt
oracles, stale cache and reset, SMPC clock changes, SCSP ownership and
audio transitions, VDP1 front changes at HBlank and display mode changes.
Hosted checks and review remain separate from this local evidence.
