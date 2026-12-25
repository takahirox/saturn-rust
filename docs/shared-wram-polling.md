# Long counted polls on shared WRAM (#426)

**Reject the measured candidate.** It removes much of the repeated
instruction dispatch on the [#412 handshake](optimistic-sh2.md#shared-memory-polling-follow-up).
On main the same 32 fields took 214–216 ms instead of 363–369 ms.
All 608 speculative jobs still failed. Reader/writer pairs slowed down,
and the extension changed saved CPU state after an exact step in a cached variant.
The production tree keeps the existing #354 implementation and scheduler.
The [experiment](../experiments/issue-426/README.md) contains the proposed
change, original guests, fault controls, drivers and replay commands.
Related to #138 and #288.

## What can be batched

In the relaxed scheduler a CPU runs alone until its current deadline.
A master write is visible when the slave runs, and the next master turn
can observe the slave's reply. Device advances are separate. Thus the
useful unit here is a **complete failed pass within the current turn**.
A loop that exits on the first load of the next turn must still do so.
An estimate of how long the other CPU needs cannot extend that deadline.
The exact scheduler remains the hardware reference.

The existing lean tracer allows 48 instructions, but idle detection only
visits backward edges of at most 64 bytes. Raising that cutoff would
change which loops can idle to the end of a slice, including loops with
no changing counter. The [candidate](../experiments/issue-426/poll.patch)
keeps separate, unserialized per-CPU trace and head records for edges of
66–94 bytes. It runs on the owner, including #412's serial recovery.
The speculative Worker still predicts with its original interpreter.
There is no change to dispatch policy, speculation eligibility, cooldown
or commit validation.

* A direct MOV.B/W/L load must start the trace. The path must be contiguous
  through the closing edge. Each instruction and each cacheable operand
  must already be warm in the lean pace map. Loads require side-effect-free
  aligned WRAM reads, including mirrors. Device reads, stores, unsupported
  opcodes and inner short branches end the attempt.
* #354 checks for a single varying register and proves its offset through
  the trace. It refuses counter-dependent addresses and unaccounted uses.
  It checks other input registers, SR, instructions and operand values
  afresh. A tested counter exit or final T transition limits the batch
  before the first different outcome. Wrapping arithmetic follows the
  SH-2 register width. A winning branch executes its real command store.
* The period must repeat with the same slice end, retirement length and
  bus timing. The maximum count is floor((end − issue − 1) / period),
  saturating at zero. The final branch delay remains with the ordinary
  loop, including overrun. The existing helpers advance the counter,
  retired instructions, SH-2 clocks, external reads, bus holds and main
  time. Deferred interrupt checks still single-step. A bus hold, device
  advance, IRQ handler or peer turn cannot occur inside a proven pass.
  Reuse after those boundaries requires rechecking the head and timing.
* The scheme has no new timed-tier or generated-code optimization. A
  cached guest in lean mode still uses lean's direct memory rules. Timed
  execution exercises the cache model and can legitimately see different
  polling behavior. Cross-tier results are never required to match.

## Counterexample and boundary tests

The literal native arm disables counted repetition. The experiment runs
four fields per guest and tier, restores after field one, then steps once
with fast mode off before field three. Comparisons include both CPUs,
issue times, instruction epochs, access counts, bus holds and timing,
framebuffers, drained PCM and serialized machines. Only test instrumentation
is normalized for the save comparison. The two deliberate mutants cross
the permitted count by one or ignore the counter exit. Both change R3.
The long WRAM tests also change an instruction, set the flag through
another alias, complete a cycle-stealing DMAC transfer into the flag, and
take V-blank interrupts. Short-loop tests cover cold lines, CD side effects,
stores and counter dependencies.

The strict test failed on field **four** of `cached` (eleven probes, CCR
enabled). Both SH-2s returned `[0, 0, 8]` from
[`cached_cycle_differences`](../src/cpu.rs) with zero clock translation.
Bit 3 identifies the load pipeline. Architectural state and retired clocks
matched. The archived diagnostic logs that failure and continues through
the matrix. Its passing test-process exit does **not** mean equal saves.

[Lean issue](../src/cpu/relaxed.rs) leaves a prior load pipeline's
`next_ex` alone. The reused `repeat_poll_iterations` calls
`repeat_idle_iteration`, which moves that timestamp by the repeated
clocks. An exact or timed step can leave such a timestamp present.
This explains why dispatch-only runs can miss the error. The separate
[native diagnostic](../experiments/issue-426/pipeline.patch) advances
only the instruction count and multiplier clock after updating the long
loop counter, and reinstates strict equality. It changes no short loop.

The [diagnostic](../experiments/issue-426/native.txt) found the mismatch
in precisely those two CPUs in 28 guest/tier combinations. The
[repair run](../experiments/issue-426/repaired.txt) passed all 16 tests
including strict saves across all 28 combinations. It has no browser
performance or deployment evidence. The rest of this report concerns
the **original measured build**, including the defect.

In [Chrome reentry tests](../experiments/issue-426/resume.jsonl) both
variants containing the extension diverged from main on fields four
and five of `cached`. The other five guests stayed equal. SR, retirement,
pixel and PCM hashes agreed even in the failing case. Comparing only
steady-state output, or resetting immediately after the step as in the
archived four-field oracle, would have missed this.

## Protocol

The remote main lookup returned `4306fc338a8ac1a0f6f7decf3b982677d777b813`.
The assigned checkpoint `0bbe17feaa4e031b0a2b2d75afb6745040f211f7`
had the same tree `78a0ea3602995f1d67abff84e9da0214270310a2`.
No other speculative follow-up is enabled. The [hashes](../experiments/issue-426/hashes.json)
cover guest bytes and frozen packages. Lower-case labels refer to the
production build with its tail-call selector. Upper-case labels use the
same optimized compatible Wasm with single-variant glue.

| Arm | Scheduler and build | Player isolation |
|---|---|---|
| a | Unmodified main | Ordinary loopback |
| b | Main plus long polls | Ordinary loopback |
| c | Main plus frozen #412 patch | COOP/COEP |
| d | #412 plus long polls | COOP/COEP |

Measured 2026-12-25 on an Apple M4 Max with 64 GiB running macOS 27.2.1,
headless Chrome 159.0.8154.113, Playwright 1.58.2 and Node 26.12.1.
All four builds used rustc 1.100.0, locked crates, wasm-bindgen 0.2.129,
Binaryen 127 and the normal web build including tail-call PGO. LLVM
discarded mismatched profile counts for the audio samples, CUE mount
and Sound Worker eligibility exports in all four builds. The shared
16-core host was heavily loaded during compilation and testing. Sampled
one-minute load averages exceeded 400 during the capacity campaign.
Other processes
and concurrent checks could affect startup, scheduling and outliers.
These are short counterbalanced trials, with no claim of statistical
significance, mobile representativeness or sustained thermal behavior.
No simulated slowdown, private media or altered guest clocks were used.

Each comparison uses a-b-b-a or c-d-d-c, with 12 warm-up fields and
32 measured fields, except 80 warm-up fields for the region guest.
The player can pass the warm-up threshold during host sampling. Its
counters bracket the window and include in-flight work. Fixed-work
capacity uses fresh Workers with local Sound and rendering. It times
all field advances and output retrieval, then hashes every pixel and
PCM packet plus final save bytes. Player launches use the production
UI, playback, Video and Sound Workers, real Clean Canvas or RGB CRT,
and continuous 1× AudioWorklet without stretch. Free and timed request
unpaced playback. A full PCM queue can still stall the producer.
The driver requires every measured field to be drawn. Gap and synchronous
submission p50/p95/p99 are in ms. Submission measures the frame callback,
not input-to-photon latency. Memory is sampled Wasm linear memory plus
the connected mailbox, excluding JS heaps, graphics and browser RSS.

## Speculation and rollback

The [native control](../experiments/issue-426/native-c.txt) and
[combined build](../experiments/issue-426/native-d.txt) each compared
serial with speculative execution in both tiers over six fields per
guest, including restore and exact stepping. The shared guest took
9,940 master and 9,939 slave turns in lean mode in both experiments,
with 95 jobs and 95 rollbacks. The timed counterpart took 9,936 turns
each and had no complete prediction. The [extra native timer](../experiments/issue-426/validation-time.txt)
recorded 48,877 ns in 95 conflict checks for lean shared polling versus
1,604,735 ns across 8,767 commits and one rollback on independent CPUs.
These totals include timer overhead and host scheduling. They cannot
be subtracted from browser timings.

The archived conflict tests cover RAW, WAR, WAW, code and cache changes,
equal-time grants, DMA, IRQ and reset. A deliberately forged guard
publishes a wrong R4. On the combined build two unmodified test assertions
failed on serialized comparisons. Worker commits and serial batches
increment different **test-only** direct and repeat counters. Excluding
only those counters via [the test patch](../experiments/issue-426/test-counters.patch)
restored all three checks. The build without test instrumentation still
exhibits the separate cached pipeline defect.

Both [production](../experiments/issue-426/oracle.jsonl) and
[compatible](../experiments/issue-426/compatible-oracle.jsonl) browser
oracles passed 26 original guest/tier comparisons, reset, restore,
a delayed Worker, a wrong-sequence response and a nonresponding Worker.
The last two faults each retired the transport with one error and no
commits. Only one request can be outstanding. A future sequence exercises
out-of-order rejection and the native disconnected channel test sends
the old reply after re-enabling at the same deadline. There is no
multi-request reorder queue.

## Player results

The [64 individual windows](../experiments/issue-426/player.csv)
include every draw, measured interval, gap and submission quantiles,
startup, queue depth, Worker occupancy, handoffs, transport and
speculation counts. Each cell below is presented fields/s.

| Guest and mode | a1 | b1 | b2 | a2 | c1 | d1 | d2 | c2 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| cpu-dual-free | 63.341 | 59.446 | 71.445 | 64.948 | 64.696 | 60.841 | 65.082 | 65.973 |
| cpu-single-free | 65.939 | 62.33 | 63.974 | 63.391 | 59.283 | 61.308 | 59.281 | 65.923 |
| mixed-dual-clean | 61.955 | 62.028 | 59.679 | 60.377 | 59.743 | 75.557 | 57.469 | 63.39 |
| mixed-dual-crt | 61.788 | 56.111 | 62.342 | 64.751 | 61.337 | 47.893 | 59.193 | 60.394 |
| shared-poll-clean | 59.768 | 59.535 | 59.959 | 59.513 | 60.296 | 59.995 | 59.668 | 61.81 |
| shared-poll-crt | 59.613 | 59.69 | 59.369 | 58.943 | 60.644 | 59.891 | 59.987 | 59.628 |
| shared-poll-free | 67.668 | 63.77 | 61.621 | 69.915 | 63.181 | 65.808 | 65.214 | 65.183 |
| shared-poll-timed | 62.488 | 60.825 | 59.959 | 63.467 | 61.65 | 62.748 | 61.024 | 59.92 |

On the paced handshake, sampled playback Worker time inside Wasm fell
from 71–73% to 45–47% for Clean and from 76–80% to 42–43% for CRT on
main. With #412 it fell from 89–94% to 56–60% across the two filters.
That is real producer headroom at roughly equal presentation rates.
The isolated handshake still sent 646–703 jobs per lean player window,
committed none, and spent 33–55 ms receiving replies, 2.9–4.1 ms
publishing and 2.2–3.0 ms checkpointing. No transport errors occurred.

Free playback on main got **slower** in both orders. The candidate
began those windows with 5,548 and 7,247 queued frames versus 4,687 and
3,593 on main. All four finished near the [8,192-frame bound](../web/audio.js)
with 7,439–7,920 queued. Playback busy time fell from 89–94% to 52%.
Once the faster producer fills the queue during warm-up, there is less
space for a burst above the audio drain rate. This is consistent with
backpressure, although the counters do not time capacity waits directly.
The [compatible player](../experiments/issue-426/compatible-player.csv)
also showed 69.6/71.1 on main and 61.8/63.2 with batching.

All 2,048 measured fields were drawn. There were no dropped audio
frames. Mixed CRT b1 had 250 underflow frames, and d1 had 3,237 and
the sole gap above 33.4 ms (34.735 ms). No long batches ran on that
guest. In mixed runs the Sound and Video Workers were busy 6.8–12%
and 14.8–21.6% respectively. Each returned remote Sound once without
replay. The legacy Sound transport job column is zero. Peak PCM was
nonzero on mixed playback. The handshake exercises silent PCM.
Across all short windows startup to the play command took 254–1,663 ms,
then 244–1,290 ms to the first observed draw. Reported memory ranged
from 24.5 to 38.62 MiB. Short windows can miss a Worker report. Gap
p95 spanned 17.08–28.515 ms and submission p99 0.045–3.19 ms.

## Fixed work

All [152 isolated trials](../experiments/issue-426/capacity.jsonl)
matched the first main trial for each workload in retirement, sampled
register deltas, board clocks, outputs and final save hash. This window
has no exact step. The table gives fields/s in execution order followed
by complete long passes batched on b and d, and slave slices committed on
d. Counts are from the first trial of each arm. All rows request lean
except the indicated timed row. A resident guest can leave lean.

| Guest | a1 | b1 | b2 | a2 | c1 | d1 | d2 | c2 | b loops | d loops | d commits |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| shared-poll | 88.1 | 148.4 | 149.5 | 86.7 | 72.9 | 112.8 | 115.8 | 75.5 | 336900 | 336900 | 0 |
| cpu-dual | 69.0 | 66.4 | 68.5 | 69.0 | 101.9 | 107.6 | 106.6 | 109.3 | 0 | 0 | 56150 |
| cpu-single | 136.8 | 133.1 | 136.9 | 126.9 | 133.6 | 131.0 | 128.5 | 137.7 | 0 | 0 | 0 |
| mixed-dual | 55.8 | 55.0 | 45.5 | 37.5 | 56.5 | 55.7 | 57.9 | 77.7 | 0 | 0 | 56150 |
| dual-poll | 145.7 | 144.9 | 150.7 | 158.9 | 144.5 | 132.8 | 138.1 | 152.2 | 0 | 0 | 0 |
| reads | 93.0 | 215.8 | 225.0 | 93.5 | 137.9 | 235.2 | 209.5 | 127.4 | 392065 | 196032 | 56150 |
| writers | 94.5 | 95.2 | 96.3 | 95.9 | 76.9 | 70.7 | 75.6 | 81.6 | 0 | 0 | 0 |
| producer | 93.5 | 80.9 | 82.5 | 95.0 | 72.7 | 56.7 | 43.4 | 54.3 | 78808 | 78808 | 0 |
| consumer | 67.1 | 54.5 | 53.6 | 61.2 | 75.6 | 73.8 | 84.0 | 101.3 | 78807 | 78807 | 56150 |
| alias | 80.4 | 145.5 | 155.3 | 85.7 | 76.5 | 131.7 | 134.0 | 81.3 | 404280 | 404280 | 0 |
| short | 359.4 | 350.9 | 321.4 | 330.8 | 261.1 | 240.2 | 236.2 | 253.5 | 0 | 0 | 0 |
| cached | 87.7 | 164.1 | 167.7 | 90.3 | 80.8 | 136.3 | 138.3 | 80.2 | 336900 | 336900 | 0 |
| work | 87.9 | 147.1 | 143.3 | 87.9 | 68.0 | 104.3 | 89.4 | 49.5 | 336900 | 336900 | 0 |
| timeout | 115.0 | 274.9 | 291.8 | 113.0 | 118.4 | 276.1 | 297.0 | 117.2 | 242776 | 242776 | 0 |
| shared-poll timed | 141.7 | 140.4 | 140.3 | 131.3 | 121.7 | 133.0 | 148.6 | 158.5 | 0 | 0 | 0 |
| sh7604 | 1002.0 | 1062.9 | 879.5 | 949.8 | 1287.2 | 1185.2 | 1295.5 | 1348.8 | 0 | 0 | 0 |
| dual-sh2 | 1410.6 | 1276.4 | 1138.4 | 962.1 | 1532.6 | 1720.9 | 1693.1 | 1736.8 | 0 | 0 | 0 |
| slave-raster | 533.4 | 577.5 | 587.1 | 569.9 | 434.2 | 472.6 | 485.0 | 481.1 | 0 | 0 | 0 |
| jit-dual | 100.1 | 92.2 | 88.3 | 97.7 | 112.3 | 81.6 | 79.9 | 75.5 | 0 | 0 | 56150 |

For the original guest, each CPU retired 11,286,150 instructions and
counted 2,639,050 reads and 56,150 turns in 14,374,400 board clocks.
Thus 2,582,900 probes per CPU did not win a turn. An aggregate 112,300
batches applied 336,900 complete passes, accounting for 3,369,000 reads,
14,149,800 instructions and 17,855,700 **summed CPU main clocks**.
A further 112,300 visits to a known PC produced no batch. The 32-field
wall time fell from 363/369 to 216/214 ms on main and from 439/424
to 284/276 ms on #412. The [compatible main](../experiments/issue-426/compatible.jsonl)
and [compatible Worker](../experiments/issue-426/compatible-worker.jsonl)
showed the same direction in their respective environments.

The slave predictions still saw a master write every time. Both c and d
sent 608 jobs, discarded 9,728 complete predictions (2,490,368 clocks),
committed zero clocks and spent 55,542 slices in cooldown. The owner
must execute the real handoff even if the wait itself is cheap.
Conversely, on independent dual compute both CPUs ran 399,289 loop
bodies of useful arithmetic each, with no polling batch. In d, 3,552
jobs committed 56,150 slices, 13,975,111 slave instructions and
14,374,400 clocks. Unused suffixes consumed 174,592 discarded clocks.
The independent capacity advantage survives, while the diagnostic
on main still checks and rejects 798,578 long edges in this guest.

The [additional guests](../experiments/issue-426/guests.py) vary the
unroll, cache configuration and alias. The two-probe guest stays with
the existing short path. The nine-probe slave reads through the uncached
mirror. The work pair executes eight useful additions per turn, or
449,200 per CPU, with the same 56,150 turns and fewer failed reads.
The V-blank guest reports 288 timeouts and 32 observed interrupts.
Pure readers also qualify. They count identical loads but do not test
for a handoff. Their batched passes must not be counted as failed
synchronizations. The `jit-dual` window had zero reported region
retirement and supplies no evidence for compiled-code acceleration.

## Regression checks and decision

The [reversed-order check](../experiments/issue-426/recheck.jsonl)
ran b-a-a-b and d-c-c-d. Independent compute overlapped within the
observed spread (71.2–73.0 versus 72.1–73.1 on main, 113.9–115.0
versus 110.0–116.6 with #412). The compatible compute trials showed
a cost in both comparisons, so an absence of overhead is unproven.

The main reader/writer regression **repeated**. Producer fell from
100.8–101.5 to 82.9–85.6 fields/s and consumer from 95.1–100.4 to
81.7–81.8. With #412 both also lost throughput in the recheck.
A reader batches only about 1.4 passes per successful call here,
versus three on the handshake. On main each pair also incurs 117,225
known-head misses and over 252,000 rejected first opcodes from the
writer. Rechecking a 38-instruction path and 18 loads for that little
reuse is a poor trade. These are counts from the instrumented builds.
They do not isolate the marginal cost of each check or the counters.

The [128-field follow-up](../experiments/issue-426/long.csv) repeated
mixed CRT and free shared polling in all arms. The short mixed CRT
underflows did not recur on b or d. Instead a2 underflowed by 11,309
frames after starting with only 226 queued. There were no drops or gaps
above 33.4 ms. This spread prevents assigning the stalls to the patch.
Free shared polling converged toward audio pace, 61.5–61.9 on a versus
60.2–60.4 on b and 62.5–62.6 on c versus 60.8–61.4 on d. Both d runs
still rolled back all 2,527 attempts. The evidence supports cheaper
poll retirement and unchanged speculative waste.

The [non-isolated comparison](../experiments/issue-426/fallback.jsonl)
ran all four arms on the handshake and independent compute. #412's
mailbox stayed off, all Worker counters were zero and output, retirement
and saves matched. The standalone candidate needs no cross-origin
isolation. The #412 mailbox needs it, and isolated loopback measurements
cannot establish ordinary Pages performance. No mobile device, thermal,
power, retail or published-site measurements were made.

For Saturn playback, sharing WRAM is normal even when the CPUs do
useful work. A speedup for a stable flag cannot justify slowing those
reader/writer pairs. The saved pipeline error independently blocks the
measured version. The native-only repair does nothing to reduce
revalidation costs or rejected Worker work. **Keep the archive only.**
There is no runtime change to deploy and no post-merge check for this
report.

## Local verification

The [replay notes](../experiments/issue-426/README.md) give commands.
Fixture checks, formatting, native and Wasm Clippy with Sound Worker,
and all four production package builds passed with the profile warnings
above. On the main-plus-polling copy the library harness passed 1,251
tests, with the generated-guest diagnostic run separately. Fifteen
integration tests passed across dual SH-2, DMAC bus, SH-2 bus pipeline,
reset bus and timing. Chrome passed `sh2BusPipeline`, `dmacBus`,
`interruptEntry`, `slaveRaster` and `sh2ResetBus` on that package.
The focused checks and custom browser comparisons do not cover the full
hosted suite. Required CI on the review commit remains pending publication.
