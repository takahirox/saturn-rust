# Conservative SH-2 lookahead experiment

**Reject this implementation.** Batching cut synchronization by 85% on
the cache-aware division guest. Uncapped Chrome throughput still fell
from 131–132 to 92–98 fields/s. In the player, both mixed CRT runs
completed all presentations at about the pacing limit, but the direction
of the difference reversed with trial order. The adaptive version spent
more playback Worker time and the fixed version starved the AudioWorklet.
There is no reproducible production gain to justify shipping the path.

Related to [#408](https://github.com/takahirox/saturn-rust/issues/408).
[Source, commands and counter definitions](../experiments/lookahead/README.md)
are archived outside the runtime. The exact scheduler, relaxed timing policy,
build, and deployment are unchanged. The tests use original MIT guests only.

## What can overlap

The [temporal decoupling study](https://publications.rwth-aachen.de/record/1003220/files/1003220.pdf)
describes how quantum size affects causality.
[par-gem5](https://www.chciken.com/assets/par_gem5/par-gem5-preprint.pdf)
examines postponing events to quantum borders. That would let a Saturn
peer miss a capture or see a different RAM word.
[QEMU's MTTCG design](https://www.qemu.org/docs/master/devel/multi-thread-tcg.html)
separates CPU ownership but excludes instruction-count mode. None supplies a
Saturn deadline. Here the opportunity is narrower. A cache hit on an SH-2
can change private replacement state without touching the board bus. A miss,
a write-through store or an interrupt entry can immediately couple the CPUs.

First I sampled the existing cache-aware relaxed scheduler for five fields
from reset (8,774 slices). The
[profile](../experiments/lookahead/results/profile.json) records access
deltas across both CPU turns and boundary flags on entry. IRQ includes
masked requests. External counts include misses and bypasses on the direct
path. Writes include setup. The polling proxy is a remembered short loop
head with fewer than 32 retirements on the less active CPU. It can include
an old head or a sleeping CPU. Short DMA bursts between samples can escape
the boundary count.

| Guest | External | Writes | Bus busy / DMA | IRQ or NMI | Reset | Poll proxy | Potential paired instructions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| cpu-single | 18 | 2 | 0 / 0 | 3174 | 1 | 0 | 0 |
| cpu-dual | 39 | 5 | 0 / 0 | 3174 | 2 | 0 | 2,180,786 |
| mixed-dual | 396 | 1149 | 0 / 0 | 3174 | 2 | 151 | 2,144,464 |
| dual-poll | 40 | 224582 | 0 / 0 | 3174 | 2 | 8773 | 0 |
| dual-sh2 | 410 | 66 | 0 / 0 | 3176 | 3 | 8771 | 0 |
| dmac-bus | 391 | 234 | 0 / 0 | 3181 | 2 | 8766 | 0 |
| handshake | 17909 | 35242 | 7002 / 7002 | 5414 | 2 | 7017 | 0 |

For each dual-active slice with at least 32 retirements per CPU, no
counted external access or store and no busy bus, DMA or reset at entry,
sum the smaller retirement count. This optimistic pairing estimate ignores
differences in host instruction cost, devices, and any remaining unobserved
dependencies. Only cpu-dual and mixed-dual produced such runs, one run each
in the 512-or-more bin. This is an upper estimate within the filter.
Admission needs a forward proof even after thousands of quiet slices.

## Admission and publication

The [prototype](../experiments/lookahead/window.rs) uses the existing
relaxed scheduler. At a slice start both CPUs must be enabled, running,
ready within the first slice, with mask 15, no pending NMI, reset, address
error, standby, held IRQ check, loop head or polling trace. The check excludes
pending strobes, bus grants, posted transactions covered by fast_bus_quiet,
active DMACs, armed SCU channels, running DSP, SMPC busy and outstanding
CPU bus or wait clocks. It requires the direct tier on both CPUs and
declines lean execution.

The proof walks cache words without updating LRU. Each CPU must be in a
closed scalar loop with a direct BRA, a scalar delay slot and a backward
distance of 66–192 bytes. This avoids short-loop recognition. Every reachable
aligned fetch must hit. Any retained word must match the current PC and
cache contents. A pending delay target must agree with the branch. No
instruction in the accepted set reads data memory, changes the interrupt
mask or programs a peripheral. Consequently neither CPU can expose a store,
consume a grant or change the other's private cache during this work.
Normal code handles all communication, including the very first miss.

The fixed comparison takes one proven slice. Adaptive planning previews
cumulative PLL main clocks for up to six original 256-reference-clock
slices. Stop after the slice containing the earliest on-chip, raster,
SCU or VDP1 deadline from the quiet device path, or a Sound frontier.
The last slice still runs CPUs before devices, as on main. Fixed-domain
CD and Sound IRQs cannot pierce mask 15, and DMA cannot be triggered on
an armed channel under these guards. With remote Sound enabled but still
local, plan only one slice because ownership can change. The minimum starts
at two, rises toward four when submission plus wait exceeds local work,
and falls toward two on a wait under one quarter of local work. Shorter
proofs stay serial. Host time only affects admission.

The coordinator sends the owned slave CPU, clocks, retained word, LRU,
cached longwords and touch descriptors. It executes the master concurrently.
Both run Rust's actual step_relaxed and retain a complete CPU point at each
original issue boundary. This replaces the master region path on admitted
slices. Neither side accesses guest RAM. There is no per-instruction result
replay or undo log. The coordinator joins before changing the machine,
checks reference timestamp, point count and issue bounds, then
publishes master and slave in that order at each matching slice end,
including the instruction epoch and last issue time. The original device,
reset, Sound and video processing runs after each pair. A changed boundary
or failed guard drops the unused suffix. A field exit or Sound yield drops
the local queue. Nothing asynchronous owns the board at save time.

Native uses a persistent thread with bounded channels for one guest per
process. In Chrome a nested dedicated Worker owns another Wasm instance.
Only a 16 KiB mailbox is shared. Atomic phase changes bracket both copies
and a serial identifies the reply. Without isolation, on failure to start,
or on an invalid sequence or 50 ms timeout, the coordinator disables
dispatch and runs the unchanged serial turn. A failed in-flight browser
link is retired. Both peers are trusted experiment code. The channel is
not a hostile-input decoder. The static host would need cross-origin
isolation to use this transport.

## Comparison protocol

On 2026-12-25 the remote main ref was
`d4a8996facada3b8ef334ad263c76330f93449cd`. The assigned checkpoint
`97941917655efb33289289f08ebfc098ff264e7a` has the same Git tree.
I froze A from those sources and built B from the same revision with
the experiment installed. F uses B's fixed mode. The original
[division and mixed scenes](../experiments/sh2-workers/make-guests.py)
run without input. The [handshake](../experiments/lookahead/guests.py)
adds recurring 64-longword DMA bursts to the paired DMAC fixture.
Each processor polls its own IRQ count, then waits for its peer in
cache-through WRAM before starting the next transfer. Mixed adds
two VDP2 bitmaps, SCSP effects, audible PCM and a busy sound CPU.

The host was a 16-core Apple M4 Max Mac16,5 with 64 GiB on macOS
27.2.1 (26B131). Both sides used rustup rustc 1.100.1 (20ddd0171),
wasm-bindgen 0.2.129, Binaryen 127, Node 26.12.1, Playwright 1.58.2
and headless arm64 Chrome 159.0.8154.113. The normal release script
built SIMD compatible and tail-call packages. Its profile-use condition
requires Rust 1.100.0 and did not apply. Trials used loopback with COOP
and COEP, no CPU throttling and the same guest clock and field counts.
See the [SHA-256 manifest](../experiments/lookahead/results/SHA256SUMS).

Within each workload the order is A B F F B A, or A B B A for two-way
comparisons. Each result pair below is chronological. The uncapped
drivers advance 30 fields after 6 warm-up fields in cache-aware relaxed
mode, or after 70 for lean with automatic tier selection. Each timed
field includes PCM drain and framebuffer extraction. Hashing is outside
the timed interval. Wasm runs in a dedicated browser Worker with local
Sound and rendering. Its numbers measure component capacity.

Player runs use fresh Chrome processes and 60 consecutive presentations
after exactly 72 warm-up fields with automatic tier selection, the existing
playback, video and Sound Workers, and the real AudioWorklet. The 1× runs
route every PCM packet through the player's unity-rate consumer, overriding
the BIOS input's default stretch flag on both sides. The additional default
run preserves the normal stretch policy. Canvas uses the clean filter.
RGB uses the CRT path. The benchmark requires every presentation and,
for CRT, a GPU draw and upload per field. It records gaps, synchronous
presentation submission time, stalls over 33.4 ms, audio counter deltas,
navigation and click startup, linear memory and Worker activity. Submission
time excludes scanout. The window is short and does not measure long-term
thermal behavior. No mobile device or private media was tested.

## Uncapped Chrome results

[Per-trial data](../experiments/lookahead/results/wasm.jsonl) includes
field p50/p95/p99, stalls, memory, initialization, state hashes and counters.
Throughput in fields/s follows. The component driver advances synchronously
without yielding for asynchronous compiler installation during the measured
loop. Its region counters stayed zero. The player below exercises the JIT.

| Guest and tier | A main | B adaptive | F fixed |
| --- | ---: | ---: | ---: |
| cpu-dual timed | 131.30 / 131.59 | 98.22 / 92.24 | 31.75 / 32.92 |
| cpu-dual handover | 126.36 / 115.40 | 85.74 / 97.34 | 33.24 / 33.55 |
| mixed-dual timed | 84.34 / 84.25 | 78.90 / 79.49 | 80.75 / 81.04 |
| mixed-dual handover | 89.36 / 89.98 | 64.90 / 59.34 | 33.91 / 28.76 |
| cpu-single timed | 231.14 / 234.17 | 233.68 / 225.78 | 249.70 / 236.91 |
| handshake timed | 37.20 / 37.97 | 37.54 / 35.91 | 36.60 / 36.93 |
| dual-poll timed | 182.87 / 202.27 | 152.26 / 154.71 | 158.57 / 161.00 |

Across the two timed cpu-dual B trials the planner found 15,906 / 10,626 /
30 / 30 / 15,720 / 0 windows of lengths 1–6 slices. It rejected 26,562
short windows and synchronized 15,750 times. It published 78,720 of
105,282 slices (74.8%) and 19,592,530 slave instructions. F admitted
all 105,282 slices individually. B moved 26,074,500 bytes versus
69,345,744 with F. B recorded positive wall-time overlap on 12,831
jobs and the slave finished first on 2,698. Neither mode lost transport.
Averaging per-trial quantiles, A field p50/p95/p99 was 7.40/8.26/11.28
ms, B 10.06/12.97/15.13 and F 30.82/34.81/35.67.

| Mean ms per field | Proof | Encode and send | Local CPU | Join and copy | Decode | Peer CPU | Overlap |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| cpu-dual timed B | 0.837 | 0.598 | 2.415 | 3.365 | 0.308 | 2.360 | 1.322 |
| cpu-dual timed F | 2.022 | 3.040 | 3.788 | 19.033 | 0.846 | 3.529 | 0.063 |
| mixed-dual handover B | 0.843 | 0.559 | 3.091 | 4.501 | 0.471 | 2.631 | 0.571 |
| mixed-dual handover F | 1.934 | 2.866 | 3.717 | 17.904 | 0.753 | 3.527 | 0.438 |

These are elapsed intervals. Join includes any unfinished peer execution.
Overlap is the measured intersection, an optimistic ceiling on work saved.
For cpu-dual B the proof alone consumed about 63% of that intersection.
On mixed-dual after handover it exceeded the intersection. On timed
mixed-dual, handshake and dual-poll, B spent 0.565, 0.400 and 0.436 ms
per field respectively checking for work it never dispatched. The polling
loss is larger than that timer accounts for. Instrumentation, code layout
and host scheduling can all affect these short windows. The measurements
do not isolate the residual. The inactive slave skipped planning.

All 42 trials emitted matching per-guest checks before the first
loopback driver stalled in shutdown. I stopped that driver, changed
the server teardown to close connections before awaiting browser exit,
and [repeated the entire run](../experiments/lookahead/results/repeat.jsonl).
It exited cleanly. Timed cpu-dual A reached 120.31 / 114.65 fields/s
versus B 80.62 / 80.36. Mixed after handover reached 91.25 / 95.54
versus 61.65 / 59.59. Both losses repeated despite host variability.

## Native component

The [native repetitions](../experiments/lookahead/results/native.jsonl)
use the cache-aware tier. Each row gives both fields/s samples.

| Guest | A main | B adaptive | F fixed |
| --- | ---: | ---: | ---: |
| cpu-dual | 54.76 / 38.85 | 52.36 / 47.69 | 22.10 / 18.04 |
| cpu-single | 130.64 / 103.39 | 82.29 / 119.27 | 101.33 / 110.54 |
| handshake | 10.54 / 13.87 | 16.20 / 11.44 | 13.42 / 14.20 |
| mixed-dual | 24.31 / 31.59 | 27.30 / 24.74 | 37.75 / 28.09 |
| dual-poll | 73.20 / 73.99 | 77.82 / 74.52 | 85.02 / 78.67 |

The shared host had substantial unrelated load. I kept an
[earlier pass during builds](../experiments/lookahead/results/native-loaded.jsonl)
separate and repeated after local builds and tests. Even the repeated
single-CPU baseline varied by 27 fields/s. There is no defensible positive
native throughput claim here. Only cpu-dual admitted native work. Over its 60
fields B published 19,674,908 slave instructions in 79,051 slice pairs and
issued 15,914 requests, including 4,496 with measured overlap. The peer
finished first on 970. B averaged 0.97 ms planning, 0.49 sending,
12.22 joining and copying and 0.29 decoding per field. F averaged 38.62 ms
joining and copying. Every final-state and output digest agreed within
each guest across the six samples.

## Production player

The [individual trials](../experiments/lookahead/results/player.jsonl)
record the two rates in each row. Gap and submission columns average the
two runs' p50/p95/p99 in ms. Stalls and underflow (stereo frames) are sums.
Startup shows average navigation and click intervals in ms. Rates can
temporarily exceed 60 when a short presentation window recovers pacing
lag. The order reversal matters more than a small difference near the cap.

| Guest, display, audio, mode | Presented fields/s | Gap | Submit | Stalls | Underflow | Startup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cpu-dual clean 1× A | 59.83 / 59.69 | 16.36/21.25/24.48 | 0.04/0.05/0.06 | 0 | 0 | 426/231 |
| cpu-dual clean 1× B | 59.85 / 60.04 | 16.59/19.03/20.72 | 0.04/0.05/0.06 | 0 | 0 | 368/206 |
| cpu-dual clean 1× F | 26.51 / 26.33 | 35.85/49.62/75.44 | 0.04/0.04/0.05 | 87 | 110935 | 298/212 |
| mixed-dual rgb 1× A | 60.89 / 59.97 | 16.41/20.06/22.76 | 0.06/0.08/0.11 | 0 | 0 | 568/286 |
| mixed-dual rgb 1× B | 59.59 / 63.65 | 15.98/21.35/27.15 | 0.06/0.07/0.07 | 0 | 0 | 540/252 |
| mixed-dual rgb 1× F | 24.81 / 22.79 | 39.17/59.13/92.94 | 0.06/0.07/0.08 | 111 | 134659 | 773/245 |
| cpu-single clean 1× A | 59.95 / 59.80 | 16.57/19.77/21.35 | 0.04/0.04/0.06 | 0 | 0 | 628/229 |
| cpu-single clean 1× B | 59.75 / 59.71 | 16.66/20.51/22.90 | 0.04/0.05/0.06 | 0 | 0 | 684/241 |
| handshake clean 1× A | 34.67 / 34.03 | 27.85/34.64/69.64 | 0.04/0.05/0.07 | 10 | 65367 | 346/242 |
| handshake clean 1× B | 34.60 / 31.73 | 28.98/35.24/75.11 | 0.04/0.05/0.06 | 14 | 71061 | 495/256 |
| mixed-dual clean default A | 60.05 / 59.65 | 16.74/20.32/22.27 | 0.04/0.06/0.09 | 0 | 0 | 516/280 |
| mixed-dual clean default B | 61.80 / 60.13 | 16.65/21.07/23.76 | 0.04/0.05/0.05 | 0 | 0 | 447/265 |

The CRT path used ANGLE Metal on the M4 Max. On mixed-dual RGB,
B submitted 31,169 jobs and published 154,630 of 210,564 slices
(73.4%), or 38,485,684 slave retirements. The two runs together
moved 50,321,996 bytes. Of the jobs, 23,308 overlapped and 8,629 finished
on the slave first. Planning, send, local work, join and decode averaged
0.96, 0.72, 2.99, 5.42 and 0.37 ms per field. Peer work averaged 2.71 ms
with 1.27 ms overlap. The fixed run spent 27.79 ms per field joining.

Main's playback Worker was busy in Wasm for 50–60% of these RGB windows,
B for 84–90% and F for 98–99%. The timer includes blocking inside Wasm.
Video and Sound occupied about 17–18% and 7–8% on A and B. Each delivered
60 GPU draws per sample. The remote Sound owner had one handoff and
1,833 PCM replies through the end of field 132 on both A and B.
F crossed a Sound return and a second handoff. Installed region and
entry counts on A were 6 and 900–927, on B 5 and 243, and on F both zero.
Replacing compiled opportunities with two direct interpreters loses part
of the potential saving. The sampled playback, video and sound linear
memories ranged over 14.7–21.2, 6.7–13.0 and 4.3 MB respectively.
These are samples around Pause, including allocation growth. B and F
also allocate a separate peer instance (1,966,080 bytes sampled on use)
and 16,384 shared bytes.

On cpu-dual in the player, Sound was enabled as a transport but the
guest never powered on Sound. The conservative local-owner guard limited
every plan to one slice. B rejected all 210,564 as short, at 1.90 ms
planning per field. Its near-60 rate demonstrates fallback only.
F dispatched all and missed audio deadlines. None of these results
justifies making a 256-clock board slice longer.

The first player harness sampled generated PCM on Main while Sound was
remote. A handoff can freeze that counter until the next return. Its
mismatch invalidated that comparison. The recorded runs stop issuing
after field 132 and compare the canonical counters and register digest
after Pause drains both owners. Timing ends on the presentation callback
before settlement. This checks equal work even if one trial crosses a
periodic save. The Worklet's counter deltas are asynchronous observations
and can include queued audio from warm-up.

All 24 trials settled at 59,294,976 reference clocks, 97,302 stereo frames
generated and zero machine or consumer drops. The handshake remained lean
and serial. Its underflow on both sides is consistent with running well
below real time. The default mixed Canvas pair shows a small rate increase
on B, but with worse tail gaps and no reduction in stalls or underflow.
With only two short samples per mode, pacing recovery can dominate that
difference. Losing uncapped capacity and spending more time in the
playback Worker makes this a poor trade even for resident code.

## Functional evidence and limits

The [release browser differential](../experiments/lookahead/results/verify.jsonl)
covers eight guests and 33 cases. Each compares four fields from boot
(or following 70 warm-up fields for tier handover), save, detached restore
and continuation, then a cold reset and a field. SHA-256 over the machine
snapshot includes CPU and device state, private caches, WRAM and timing.
PCM and pixels are checked separately across the entire sequence.
All matched A. The continuous handshake reached 1,407 IRQ acknowledgements
on **each** CPU in the four-field comparison. The handshake, dual-sh2, dual-poll, dmac-bus,
slave-raster and cpu-single all published zero parallel points. The mixed guest with the cache-aware tier from boot also
stayed serial. Tier handover clears idle history and rebuilds caches.
After handover both mixed and CPU-only guests published work.

A further [six compiler cases](../experiments/lookahead/results/jit.jsonl)
yielded to the compiler between warm-up fields for 90 fields before
the same four-field differential, restore and reset checks. On both
dual division guests A and B installed regions, F handled every measured
slice outside the compiler, and all digests still agreed.

On cpu-dual, without an isolated page, with the peer held for 150 ms,
and with an old response sequence, the adaptive run recorded one failure
per case and zero published points. All continued to the same machine,
PCM and pixel digests. The positive cases exercised both completion
orders. The native boundary test compares complete state before and after
a pending NMI, cold reset and explicit cache purge. Its first run exposed a
missing increment in the test-only direct-tier instruction counter. Accounting
for retirements there fixed the serialized test state. The production
build has no such field. Neither verifier equates relaxed timing to exact
timing.

The following independent checks complement the comparison with main.

- The existing dmac-bus golden table tests real per-CPU IRQs and changes
  source operands as a negative control. Both native and Chrome/Wasm
  exact paths passed. Dual-SH-2, reset-bus, slave-raster and fast-playback
  tests cover capture ordering, shared accesses, DMA, reset and the existing
  field-level comparisons to the exact scheduler. All 16 selected native
  integration tests passed.
- The complete native library suite passed 1,248 tests in the experimental
  tree. Formatting and native all-target and Wasm Clippy passed with warnings
  denied. Both release web builds and the DMAC and dual-CPU fixture
  reproducibility checks passed. Reapplying the installer to a fresh archive
  reproduced the formatted experimental Rust sources.
- A premature Node run lacked the complete web package. With the finished
  package and Chrome selected, all 37 CI runner, pacing, audio and region
  tests passed. The experimental release passed the dmacBus, slaveRaster
  and sh2ResetBus browser groups. Full remote CI and PR review remain
  separate merge checks. This local report does not certify other hardware
  behavior or close the performance umbrellas.
