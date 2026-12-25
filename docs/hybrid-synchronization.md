# Bounded SH-2 synchronization experiment (#413)

**Reject this prototype.** It avoided almost all bad predictions on
alternating workloads but could not recover the cost of synchronizing
every productive slice. Even with no rollback, the independent dual
guest ran at about 40% of main's throughput. In the paced player the
mixed guest missed both video and unity-rate audio deadlines. No runtime
code or deployment change is proposed.

## What was evaluated

The question was whether enough independent slave work survives Saturn's
ordering constraints to pay for a second CPU Worker. The
[experiment](../experiments/hybrid/README.md) runs outside the production
build. It extends the idea behind [#281](sh2-worker-experiment.md) to the
current direct tiers with a persistent helper, a load predictor, guarded
commit, and a controller. The [patch](../experiments/hybrid/prototype.patch)
contains the Rust changes. No external emulator code, firmware or disc is
needed. Scope is the existing relaxed scheduler. Exact execution stays the
hardware reference.

[Piccione et al.](https://philipp-andelfinger.net/pdfs/piccione2023hybrid.pdf)
motivated using different synchronization strategies where coupling varies.
Here a single board selects by time interval. A bounded variant of the
[Time Warp](https://doi.org/10.1145/3916.3988) rollback idea needs
only one unpublished suffix. The dependence question from
[DDA-PDES](https://www.informs-sim.org/wsc25papers/con269.pdf) is which
instructions have exclusively private inputs. As in the
[temporal decoupling discussion](https://publications.rwth-aachen.de/record/1003220/files/1003220.pdf),
the synchronization interval matters. Widening the board's existing
interval would change guest timing and invalidate the comparison.

Main at the frozen revision had no fixed parallel SH-2 policy. Two
controls in the hybrid package isolate the effect of switching while
holding the mailbox and register projection constant. We also rebuilt
two independent prototypes on that same main revision.

- [#415, optimistic batches](https://github.com/takahirox/saturn-rust/blob/d8e4ce872a22197ed473ab714cd84c1e3d697139/docs/optimistic-sh2.md)
  implements #412. It can commit whole slave slices with cache state
  and guarded memory effects. It pipelines batches of up to 16 slices
  and backs off after repeated failures. It keeps the optimistic
  algorithm throughout. Every scenario includes this alternative.
- [#414, conservative lookahead](https://github.com/takahirox/saturn-rust/blob/9714af75dca04764f1528be5141226f9a97cda44/docs/sh2-lookahead.md)
  implements #408. Both CPUs must be in closed cache-resident scalar
  loops with no pending bus or device hazard. We tested both the fixed
  single slice and the cost-sensitive planner (up to six proven slices)
  on timed CPU and DMA, resident and long RGB playback. The other
  windows end by field 60. The lean tier cannot hand over before 64
  resident fields and #408 explicitly declines all lean slices.
  Forcing timed mode there would change the reference work.

The original comparison used four policies. The conservative projection
uses the private dependency horizon discussed in #411.

- **Main** runs the unmodified package. In the experimental package a
  serial decision publishes nothing. The master can still use generated
  code. The existing tier selection, lookahead in Sound (#388/#390), video
  journal and device ownership remain in force.
- **Conservative projection** proves a private functional prefix as it
  executes. Starting from copied registers, SR, delayed target, PC and a
  256-byte immutable ROM window, the helper can evaluate scalar operations
  and follow BRA, BT and BF. The first data access, unsupported instruction,
  invalid slot or exit from the image ends lookahead. It makes no
  assumption that the board will issue the entire prefix. Even a proven
  private result can be unnecessary at a deadline or interrupt.
- **Optimistic projection** can cross ordinary `MOV.L @Rm,Rn` by predicting
  the old destination value. The actual board performs the read in order
  and compares its value. On failure it keeps the real load, discards the
  remaining trace, and executes from the last committed state. Rollback
  never copies RAM or unwinds a device. Stores and unsupported operations
  end the prefix in both modes.
- **Hybrid** starts conservative. Three consecutive productive jobs promote
  it to the longer optimistic window. Fewer than 24 useful scalar results
  or two successive collections over 50 µs trigger 12 serial visits.
  A conflict triggers 32. The next probe starts conservative. The caps
  are 96 and 224 instructions. A sensitivity run uses 32 and 64 with
  an eight-result threshold. These are experimental choices. Single CPU,
  sleeping slave, no issue budget and PCs outside the BIOS or its
  cache-through alias do not launch work.

## Commit and recovery

At each existing 256-reference-clock slice or resume, publish at most one
request before running the master. Collect before any slave catch-up.
The helper uses Rust's register semantics in its own Wasm instance.
As in #410 the functional work is separate from timing. The live CPU
still issues each operation through its selected tier. At a scalar
retirement compare PC, fetched opcode, SR, Rn and Rm with the row's
inputs before substituting SR and Rn. Immediate logic and immediate
equality with implicit R0 are excluded. The supported ALU operations
have no other register inputs or outputs. Branches retire locally.
Fetch side effects, delay slots, clocks, IRQ checks, DMA holds, cache
state, idle skips and strobe catch-up therefore remain the owner's.
A guard miss abandons the suffix. Discard the trace also on slice exit,
Sound hold or fault. Policy history is skipped by serialization and
cleared on reset. Restored boards start serial unless the host attaches
a helper.

An isolated module Worker sleeps on one atomic phase word. Only the
mailbox is shared. The sender fills the request before publishing REQUEST,
the helper fills the response before DONE, and the collector copies the
result before releasing the slot. Recheck after wakes against a single
50 ms collection deadline. Timeout or invalid length retires the entire
mailbox. Missing isolation or startup failure leaves execution local.
The helper runs trusted build code. Input guards protect against stale
work. Arbitrary corruption of computed values is outside this model. No helper restarts
occur in a timed window.

## Controls and reproducibility

The comparison used main `d4a8996facada3b8ef334ad263c76330f93449cd`
on 2026-12-25. The production source matched this revision.
All four packages used `scripts/build-web.sh`,
Rust 1.100.1 (20ddd0171), wasm-bindgen 0.2.129 and Binaryen 127. This
compiler does not select the 1.100.0 branch profile. The packaged Wasm
variants and JS, guest ROMs, helper and patch have a
[SHA-256 manifest](../experiments/hybrid/SHA256SUMS). One experimental
binary serves policies 1–4. Each independent prototype uses its own
archived implementation, including the Worker and mailbox.
The accelerated Wasm hashes match the original runs for main, hybrid,
#414 and #415. The rebuilt #415 compatible fallback hash differs from
its archive. This comparison uses Chrome's tail-call path. Host was
arm64 macOS 27.2.1 (26B131), Apple M4 Max, 16 CPU cores and 64 GiB,
Node 26.12.1 and Playwright 1.58.2. No phone, thermal or power data.

[Reproduction commands and column definitions](../experiments/hybrid/README.md)
accompany the [individual trials](../experiments/hybrid/results.csv).
All runs use original MIT inputs. The existing dual guest starts the
slave by SMPC and both CPUs perform division. Mixed adds VDP2 bitmaps,
SCSP effects and a running 68K. The new phase guest alternates 2,048
private division iterations with 8,192 iterations consuming a changing
cache-through longword. The conflict guest stays in the latter regime.
The resident variant gives the master a cache-resident store/load loop
and leaves division on the slave. No clocks, frame counts or eligibility
rules for production tiers were changed.

## Correctness

- The native threaded test compared four fields in each of the lean
  and cache-model relaxed tiers on ten guests with and without assistance.
  Each field checked all serialized board bytes, framebuffer and PCM,
  including continuation through detached restore after field two.
- Browser Wasm checked the same ten inputs against the separately built
  main package in lean, cache-model relaxed and exact modes. It compared
  SHA-256 of complete saves, pixels and PCM, registers, instruction counts,
  interrupt/exception counts and reference clocks at corresponding cold,
  continued, restored and reset boundaries. Reset was compared to reset.
  Main itself can retain different state across boots. The independent
  exact DMAC oracle requires all 15 golden words on each CPU and eight
  exceptions on each. Exact mode issued no helper requests.
- The ten guests were cpu-single, cpu-dual, mixed-dual, phases, conflict,
  dual-poll (device polling with shared RAM traffic), dual-sh2 (capture
  handshakes and slave restart), cache, dmac-bus and slave-raster.
  A separate four-field PlaybackClient run checked both fixed projections
  and the hybrid against main with real video and Sound transports.
  This checks field clocks, frame hashes, CPU and Sound snapshots, PCM
  length and ordered sample hash. Packet boundaries alone differed in
  preliminary tests because delivery is asynchronous. The check settles
  Sound and includes the pending tail. Save and restore checks use the
  local device owners so all state can be compared at one boundary.
- In the lean dual guest the forced early control collected 1,738 of
  1,738 replies already complete. Delaying job 128 beyond the deadline
  caused one timeout after 27,257 reused results. A malformed length
  retired the mailbox once. Stale PCs caused 54 conflicts, 5,184
  discarded rows and no applied results. An unavailable helper submitted
  zero jobs. All these first-field observations came from runs checked
  through restore and reset. On the first lean phase field the controller
  switched 131 times, reused 187,749 ALU results and discarded 666 rows
  on three conflicts.

### Repository checks

The unchanged production tree passed `cargo fmt --check`,
`cargo build --locked`, `sh scripts/check-fixtures.sh`, the web build and
native all-targets and Wasm Clippy with warnings denied. Both Clippy
checks also passed in the isolated tree (Wasm with `sound-worker`).
The original `cargo test --locked` failed at
[the pending RESDISA assertion](../tests/smpc_transactions.rs#L64).
Rerunning that target and all remaining targets with `--no-fail-fast`
reproduced that one failure, as did running the test alone with one
test thread. All 1,247 library tests and the other 112
integration targets passed. The failing test uses exact single steps
and requires busy with fewer than 807 clocks remaining. This was the
unpatched source, before any experiment code could execute. Its cause
remains unresolved. No test or timing rule was changed.

System Chrome timed out entering fullscreen in the UI and CRT browser
groups. The pinned Playwright Chromium 145.0.7632.6 headless shell passed
both shards of `npm run test:browser` (35 shared and 44 scenarios, 428 s
aggregate wall time). This includes the browser hardware oracles. The
pacing, audio and SH-2 region Node tests passed. The CI runner tests
initially lacked the default browser executable and passed all 13 with
the pinned shell. These local results do not establish hosted CI status.

## Fixed-work capacity

Each row ran in column order and then in reverse, skipping dashes.
C and O are the fixed projections, H is hybrid, and the two #408
columns are single-slice (F) and adaptive lookahead (A).
Each launch used a fresh browser context. The uncapped harness drives
the real PlaybackClient in batches of eight with direct presentation
receipts, video replay, Sound and PCM delivery. Except for the cold DMA
control, it times 32 fields after eight warm-up fields (72 for resident),
including final inspection and settlement. There is no wall-clock audio
consumer in this capacity test.
Final snapshots and PCM counts matched main in all 118 trials. Each
cell gives two fields/s observations in chronological order.

| Guest | Main | C | O | H | Short H | #412 | #408 F | #408 A |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| dma-active | 60.9 / 61.9 | 53.6 / 59.6 | 56.7 / 58.6 | 62.7 / 61.8 | — | 55.2 / 53.9 | 59.3 / 59.0 | 57.9 / 58.7 |
| cpu-single | 118.8 / 145.8 | 107.3 / 129.9 | 102.9 / 125.4 | 116.8 / 116.9 | — | 126.9 / 120.2 | — | — |
| cpu-dual | 71.8 / 70.7 | 30.7 / 32.3 | 29.5 / 28.4 | 28.2 / 29.3 | 32.1 / 35.5 | 116.3 / 113.3 | — | — |
| dual-poll | 146.7 / 135.9 | 49.1 / 47.5 | 45.2 / 45.1 | 111.0 / 89.8 | — | 126.9 / 108.5 | — | — |
| phases | 88.8 / 95.1 | 35.1 / 31.1 | 29.5 / 27.6 | 40.5 / 40.8 | 42.0 / 45.8 | 81.6 / 85.6 | — | — |
| conflict | 95.9 / 59.4 | 34.9 / 32.0 | 28.9 / 26.8 | 78.5 / 76.5 | 75.4 / 65.7 | 91.1 / 82.6 | — | — |
| mixed-dual | 58.1 / 58.0 | 33.2 / 21.5 | 26.1 / 18.7 | 27.0 / 28.2 | — | 114.6 / 100.4 | — | — |
| dmac-bus | 923.5 / 807.1 | 726.3 / 510.6 | 632.3 / 606.2 | 772.4 / 591.8 | — | 767.6 / 762.6 | — | — |
| timed | 84.8 / 105.5 | 25.1 / 25.3 | 30.1 / 26.2 | 30.5 / 33.7 | — | 175.8 / 126.7 | 35.6 / 27.6 | 109.3 / 113.5 |
| resident | 133.5 / 181.1 | 36.7 / 37.6 | 25.6 / 32.3 | 27.3 / 31.4 | — | 146.1 / 154.8 | 158.1 / 149.4 | 147.7 / 149.9 |

**Independent compute still paid for synchronization.** Both cpu-dual hybrid runs
used 56,151 optimistic windows, matching 224 rows per job and applying
12,215,962 scalar results, with zero conflicts. The mailbox moved
385,869,672 bytes per 32 fields. 3,047–16,021 replies
were ready when the master finished. Publishing took 73–91 ms,
collection 400–452 ms (282–341 ms waiting), and policy bookkeeping
13–15 ms. Helper computation took 152–164 ms, including 6–35 ms on
already-ready replies. The shorter cap helped in both orders.

**#412 changes the comparison.** On cpu-dual its 3,552 batches
committed all 56,151 slices and 13,975,360 slave instructions, moving
11,987,200 bytes. Send and receive timers together totaled about 11 ms.
Unlike the projection, these commits also avoided repeating the slave's
issue loop locally. With Sound and video running on mixed-dual, 3,968
batches still committed every slice, with 14,433,280 bytes of payload.
The hybrid collected for 489–532 ms there. Both orders put #412 far
ahead of both main and hybrid on these guests. However, on phases,
conflict and dual-poll, #412 failed validation on all 608 attempts
in each trial. Its backoff avoided most transport costs even where it
committed nothing. The changing shared longword and polling loops are
poor matches for whole private slices. The results rule out selecting
the hybrid on the strength of a win over the two fixed projections.

**The available horizon depends on Sound and the CPU tier.** With
the cache and bus model forced on cpu-dual (timed), only 43 / 28
hybrid replies arrived early. #408 F committed 56,151 slice pairs
each time but spent 565 / 680 ms collecting. #408 A sent nothing.
Its planner stops at one slice when Sound transport is enabled but
ownership is local. All 56,151 safe plans fell below its minimum of
two, at 53 / 52 ms planning cost. Its higher throughput here comes
from declining work. The spread on main cautions against attributing
small gains to the planner. On resident, neither #408 mode found safe
work and #412 committed no slices. The master loop includes stores.
The hybrid recorded 11.68 million generated instructions cumulatively,
with asynchronous compilation and identical final guest observations.
Only 62 / 45 replies were early and collection cost 734 / 645 ms.

**Coupling justified backoff.** On phases, fixed optimistic lost
6,197,514 rows to 28,131 conflicts (50.1% of jobs) each run. Hybrid
spent about 47% of visits serial, 4% conservative and 49% optimistic.
It switched 4,230 times, reused 5.94 million scalar results and
lost 19,868 rows to 90 conflicts (0.30% of jobs). Selection and feedback
cost 10–11 ms, collection 288–293 ms. The short policy improved both
orders slightly.
Continuous conflict invalidated all 56,151 fixed optimistic jobs,
discarding 12,465,522 rows. The helper spent 142–150 ms computing those
jobs, for one applied scalar per job. Hybrid never promoted there.
On dual-poll all 4,319 hybrid probes were empty. Existing idle handling
can do better than repeatedly asking a Worker whether a device poll
is private.

**Active DMA differs from the sleeping tail.** The timed dma-active
window starts at reset and ends at field one (449,280 reference clocks,
737 master and 701 slave instructions). Both initially zero mailboxes
had to match all 15 independent [golden words](../tests/fixtures/dmac-bus.tsv)
after the field, including overlapping transfers, the peer handshake and
eight DMAC IRQ acknowledgments per CPU. Each CPU also took eight
exceptions within the window. The two hybrid trials each made two
empty conservative probes, switched four times and ran 1,753 visits
serially. Collection took 0.120 / 0.135 ms, with no optimistic work or
rollback. C and O each launched 15 jobs and reused four scalar results.
O discarded 1,124 rows across eight conflicts. #412 rejected all 19
attempts and neither #408 mode dispatched. Most of this field is already
asleep. Its 15.95 / 16.18 ms hybrid and 16.41 / 16.15 ms main times include
cold execution and inspection, so there is no basis for a sustained DMA
speedup claim. The warmed dmac-bus row isolates the subsequent idle cost.

## Paced production player

The rerun replaces the original polling-based warm-up measurements.
Sampling now occurs in the presentation callbacks for the exact start
and end fields. The corresponding packets carry Worker counters and CPU
work at those boundaries. The harness stops issuing fields at the end
of the window, then Pause drains the owners. The reducer checks both
field numbers, clocks, master and slave instruction counts and settled
snapshots across all policies and orders. All 54 trials passed. Separate
negative controls shifted a field, a clock, an instruction count or a
visit count in a copy of a single-CPU result. Each failed reduction.
All mixed single runs started at field
12 (5,390,592 clocks) and ended at 60 (26,952,448 clocks). The six
projection and hybrid observations now have 84,226 serial visits each,
resolving the previous one-visit discrepancy.

Headless Chrome 159.0.8154.113 used the same forward and reverse orders
in separate launches. Clean Canvas and RGB CRT (ANGLE Metal on M4 Max)
ran at normal clocks with a real AudioWorklet. The unity control selects
the Worklet's existing no-stretch option at startup. The normal row
retains the production BIOS time stretcher. Each window required one
draw per field, a running consumer, and, on mixed guests, actual Sound
handoff without replay. RGB required one upload per field and real GPU
draws. No measured run dropped samples. Underflow counts are missing
sample frames. Worklet reports are asynchronous
and can straddle a window. The 3× overload row uses the existing
benchmark's page throttle and Worker export delays on phases, without
active guest synthesis. It is a desktop stress control.

| Scenario (warm + measured) | Main | C | O | H | #412 | #408 F | #408 A |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Mixed single, clean, unity (12 + 48) | 60.0 / 59.8 | 59.8 / 59.8 | 59.8 / 59.8 | 59.9 / 59.7 | 61.8 / 59.9 | — | — |
| Mixed dual, clean, unity (12 + 48) | 60.4 / 59.1 | 39.1 / 31.3 | 30.8 / 27.6 | 31.2 / 25.5 | 59.8 / 60.1 | — | — |
| Mixed dual, RGB, unity (72 + 96) | 59.9 / 59.9 | 29.0 / 34.3 | 23.9 / 27.5 | 27.0 / 27.5 | 61.5 / 59.9 | 19.8 / 25.4 | 62.1 / 49.0 |
| Mixed dual, RGB, normal (12 + 48) | 59.9 / 48.5 | 27.6 / 17.0 | 27.9 / 21.8 | 23.6 / 25.5 | 60.0 / 59.8 | — | — |
| Overload, RGB, unity (12 + 48) | 30.2 / 32.9 | 10.4 / 10.5 | 9.7 / 9.2 | 13.5 / 12.7 | 28.8 / 29.0 | — | — |

Short paced windows include scheduling jitter and can briefly exceed
60 fields/s. All long RGB runs spanned clocks 32,342,784–75,466,496
and retired 41,925,831 instructions on each SH-2. With Sound running
remotely, #408 A could commit 123,353 / 123,255 slice pairs in
24,768 / 24,735 batches. The reverse run still missed audio deadlines.
#408 F sent all 168,452 slices separately and both runs underflowed.
#412 committed the same number of slices in 11,904 batches each time.
It kept pace with main in both orders with no evidence of a consistent
presentation gain. Its uncapped advantage over hybrid carried through.

| RGB unity trial | Gap p50 / p95 / p99 ms | Board to draw p50 / p95 / p99 ms | Gaps over 33.4 ms | Underflow | First draw ms |
| --- | --- | --- | ---: | ---: | ---: |
| Main forward | 16.6 / 18.0 / 18.7 | 8.5 / 9.8 / 10.3 | 0 | 0 | 448 |
| Hybrid forward | 36.8 / 41.5 / 85.6 | 39.2 / 43.4 / 45.8 | 80 | 86,449 | 442 |
| #412 forward | 16.7 / 19.3 / 24.2 | 15.6 / 18.7 / 21.0 | 0 | 0 | 410 |
| #408 F forward | 51.8 / 79.3 / 134.7 | 55.4 / 79.5 / 107.4 | 79 | 141,971 | 523 |
| #408 A forward | 16.7 / 22.4 / 26.1 | 13.1 / 23.5 / 25.4 | 0 | 0 | 661 |
| #408 A reverse | 19.0 / 27.1 / 100.5 | 23.0 / 29.0 / 33.4 | 1 | 15,717 | 634 |
| #408 F reverse | 38.2 / 44.5 / 96.8 | 40.7 / 47.9 / 48.7 | 95 | 95,658 | 441 |
| #412 reverse | 16.8 / 17.2 / 18.2 | 9.8 / 11.4 / 11.8 | 0 | 0 | 441 |
| Hybrid reverse | 35.1 / 43.7 / 90.3 | 37.4 / 46.1 / 50.7 | 74 | 83,572 | 617 |
| Main reverse | 16.7 / 17.1 / 21.1 | 9.5 / 10.7 / 15.0 | 0 | 0 | 484 |

Playback Worker Wasm occupancy rose from 42–45% on main to 98–99%
on hybrid in these windows. Video fell from 14–15% to about 8% and
Sound from 5–6% to 3% as fewer fields arrived. The hybrid helper
took 16–21 ms to start. Sampled linear
memory totaled 25.69 MB on main and 40.37 MB on hybrid. Only 1.90 MB
was the helper's initial memory. Main and renderer memories also grew
in the slower runs, which had two Sound handoffs versus one. Wall-time
checkpoint scheduling remained enabled. These measurements cannot
attribute all growth to a single cause. In the clean mixed-dual case
the corresponding totals were 25.69 and 27.66 MB. Normal stretching
avoided underflow in both hybrid runs but still left 47 and 44 long
gaps. Under overload every hybrid gap exceeded 33.4 ms and the worse
p99 reached 170 ms.

## Decision and limits

At this horizon even correct register predictions move thousands of
bytes to save a few hundred simple operations. They leave the bus,
cache and event work on the board. Polling already has fast local
handling, and generated master code further reduces the time available
to hide synchronization. The hybrid often beats always requesting
a helper on coupled inputs. It cannot reliably beat even the simpler
fixed projection on compute, and falls far short of both the sequential
owner and #412 on independent and mixed work. The results support
rejecting this hybrid. Adoption of either independent prototype is
outside the scope of this experiment.

The slower runs also show what underflow protection can hide if only
audio glitches are counted.

Two orders expose substantial spread. The measured losses justify
rejection, while small differences remain inconclusive. Timer instrumentation
is included in experimental costs. Results are specific to this host,
these original guests, ROM execution and this per-slice transport.
Nothing here establishes that independent devices, writable code or
another synchronization design have the same limits. There is no
change to relaxed timing accuracy, hardware completion, #138 or #288.
No post-merge player check is required for this report.
