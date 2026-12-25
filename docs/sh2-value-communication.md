# SH-2 value communication (#424)

Related to #138 and #288. The [archive](../experiments/issue-424) extends
the [rejected #412 experiment](optimistic-sh2.md) in disposable builds.
The reference is the existing relaxed master-first scheduler at the same
tier. Exact mode remains the hardware reference. No new conformance or
retail compatibility claim follows from these comparisons.

## Is there a predictable input?

[Steffan et al.](https://www.cs.cmu.edu/~zhaia/publications/tlds_hpca02.pdf)
motivate separating silent stores, speculation and synchronization.
[The load speculation survey](https://cseweb.ucsd.edu/~calder/papers/JILP-00-LoadSpec.pdf)
motivates testing short histories before adding more predictor state.
Their hardware results do not predict Saturn player performance.

A separate serial build recorded two fields from reset. For each real lean
slave access to canonical high WRAM 06002000–060020ff, record PC, address,
width, issue time, slice deadline, load/store, pre-master and current value.
[Profile](../experiments/issue-424/profile.csv) groups sites in hex, with
first/last deadlines and min/max clocks remaining at access. These fixtures
use aligned longwords. Count the first external observation per address and
width per turn. Exclude later repeats and reads following a same-turn slave
store. Score the next value using the previous two such observations for
that word across PCs. This allows a loop to enter at different instructions.
The probe covers the lean path only, including warm-up. The timed and device
paths never take forwarded data.

| Input | First | Changed vs snapshot | Comparable | Last hits | Stride hits | Two-back hits |
|---|---:|---:|---:|---:|---:|---:|
| Stable | 3506 | 0 | 3504 | 3504 | 3504 | 3504 |
| Stride | 3506 | 3506 | 3504 | 0 | 3074 | 0 |
| Alternating | 3506 | 3452 | 3504 | 54 | 0 | 3396 |
| Pseudorandom | 3506 | 3506 | 3504 | 0 | 0 | 0 |
| #412 producer | 3506 | 3506 | 3504 | 0 | 1292 | 0 |
| #412 handshake flag | 3506 | 3505 | 3504 | 3504 | 3504 | 3504 |

For the handshake, the slave writes zero after seeing one. The next master
writes one again. Last external value therefore wins even when the snapshot
is wrong. The 161,249 own reads cannot be counted as successful predictions.
The branch guest also uses bits of the pseudorandom word to choose between
06002040 and 06002044. PC 370 loaded each address thousands of times.
A stride in guest code need not yield constant differences across deadlines.

## Candidate

* A is fresh main. C is the original #412 patch, including global write
  invalidation. N, P, F and B use one new binary. N checks snapshot bytes
  without any value substitution. This separates silent stores from P
  (prediction only), F (forward only) and B (combined). Mode 5 deliberately
  guesses the complement of the previous input. No title or loop detector
  selects a policy.
* In each scheduler invocation learn the first differing aligned word of the
  snapshot page. Sample that location after the master, including serial
  cooldown turns. Use three observations to detect period two or two equal
  wrapping differences. P otherwise repeats the last value. B otherwise
  forwards. Predictions advance once per predicted turn in the original
  bounded queue. Multiple producers, changes of phase or an irrelevant
  first difference can waste a whole suffix.
* F and the forwarding arm of B launch **one** real slave slice before the
  master. Offer one tagged word after the master. The Worker can execute
  the prefix and only rendezvous on its first matching load. It installs
  the value privately. Later loads see the private bytes including subsequent
  own writes. The next turn starts a fresh checkpoint. This costs additional
  traffic even with an eight-byte handoff. The native thread uses an atomic
  tag/value pair. Chrome uses two existing 32-bit slots in #412's 64 KiB
  shared buffer, publishing the word before the atomic tag. Each channel
  instance is an epoch. Zero is reserved and the forward sequence stops at
  exhaustion. Cancellation wakes and drains the job without publishing it.
  A missing word times out after 50 ms. A whole reply still has #412's
  sequence, length, timeout and retirement checks. Peers are trusted.
* At the actual slave turn, patch only the observed word into the expected
  starting page, compare **every byte** against live RAM and rebase the lean
  write counter on the real master count before adding private writes.
  The Worker has no other mutable memory source. A planned access declines
  RAM execution, narrow first use or a store to the word before observation.
  All paths retain #412's CPU, deadline, cache, bus, monitor, DMA, IRQ,
  reset and loop guards. A wrong input invalidates dependent branches,
  addresses, stores and the entire queued suffix together. Recovery uses
  the untouched pre-slave machine after master retirement. The next master
  waits for resolution. Devices, pixels, interrupts, PCM and save state
  have no Worker publication path. Timed external transactions, short
  loops and cold accesses still fall back. The limit is 16 ready plus 16
  pending slices with 2–128 turns of backoff on failure. Even a successful
  one-turn forward can force a fresh round trip every 256 clocks.

## Native evidence

[Native differential](../experiments/issue-424/native.txt) contains 68
six-field comparisons over 20 original guests. The same test-profile
binary alternates serial and Worker machines field by field. It checks CPU
and slave state, clocks, pixels, drained audio and serialized state, reloads
after field three and takes an exact step after field five. The mode change
limits the lean counters to the active fields. Build contention was severe,
so the raw advance times are diagnostic only.

| Lean B | Changed prediction commits | Changed forward commits | Rollbacks |
|---|---:|---:|---:|
| Stride | 7138 | 0 | 544 |
| Alternating | 8350 | 0 | 140 |
| Random | 0 | 8755 | 5 |
| Branch and address | 0 | 8755 | 5 |
| #412 producer | 1846 | 2768 | 1386 |
| Shared poll | 8750 | 0 | 6 |

The two handshake counters finished at 9940 and 9939, with 415860 and
415671 polls. The stable stream committed 8767 slices with **zero**
substitutions. The two-writer and on-chip polling guests had no commits
despite offers. The DMA and interrupt guests exercised fallback. Repeating
the wrong guess on stride produced 90 incorrect comparisons, zero commits
and 368640 discarded clocks. B tested 7677 predictions for 7138 hits and
discarded 2599168 clocks on wrong values. The serial recovery and successful
prediction cases are both necessary to interpret the result.

## Browser protocol

A remote main lookup returned `4306fc338a8ac1a0f6f7decf3b982677d777b813`.
Its tree and the assigned checkpoint tree both matched
`78a0ea3602995f1d67abff84e9da0214270310a2`. The #410 and #413 reports
were already present, with no adopted scheduler to factor out. All builds
used locked crates, stable Rust 1.100.1, wasm-bindgen 0.2.129, Binaryen
127 and the production script's normal optimization and selector (no PGO
on this compiler). See [artifact hashes](../experiments/issue-424/sha256.json)
and [commands](../experiments/issue-424/README.md). Apple M4 Max, 64 GiB,
macOS 27.2.1, Chrome 159.0.8154.113 headless, Playwright 1.58.2, Node
26.12.1. This was a very busy shared desktop with concurrent tests and
other builds. Interpret two repeats as ranges, especially for startup and
tail latency. No slowdown factor, phone, thermal or power measurements.

[Capacity](../experiments/issue-424/capacity.jsonl) measures 16 uncapped
fields per fresh Worker after six warm-up fields (80 for jit-dual), default
lean selection, local video and sound. Each stream uses A C N P F B then
B F P N C A. Other guests use A C B then B C A. Hashing happens outside
the window. All 156 runs matched their guest's final serialized state,
ordered pixel and PCM hashes and slave retirement. No region instructions
retired in this harness. The last three guests finished before sampling.
They retired zero slave instructions and provide no active boundary timing.
See the [sustained runs](#active-instruction-cache-dma-and-irq-boundaries)
for those costs.

| Fields/s, both orders | A | C | N | P | F | B |
|---|---:|---:|---:|---:|---:|---:|
| stable | 62.7 / 65.3 | 54.4 / 52.2 | 82.0 / 97.8 | 86.3 / 103.1 | 86.3 / 97.8 | 92.7 / 96.3 |
| stride | 64.2 / 60.7 | 58.4 / 52.9 | 58.7 / 56.4 | 56.0 / 49.2 | 27.5 / 25.4 | 56.2 / 57.2 |
| alternate | 62.6 / 61.4 | 51.2 / 56.8 | 52.5 / 56.6 | 74.0 / 76.2 | 23.2 / 23.4 | 73.1 / 74.9 |
| random | 65.6 / 66.7 | 55.8 / 48.4 | 55.5 / 53.1 | 55.3 / 56.5 | 21.2 / 25.1 | 23.5 / 27.0 |
| dependent | 70.9 / 69.8 | 60.3 / 50.2 | 51.7 / 56.0 | 61.2 / 56.1 | 20.6 / 22.5 | 22.0 / 22.8 |
| producer | 81.5 / 83.9 | 69.2 / 73.7 | 72.1 / 80.3 | 39.5 / 45.1 | 21.4 / 22.6 | 18.5 / 20.1 |
| shared-poll | 78.4 / 74.6 | 67.1 / 63.2 | 66.7 / 63.3 | 109.3 / 101.1 | 22.6 / 22.4 | 100.8 / 92.4 |
| cpu-dual | 60.3 / 63.1 | 90.0 / 94.3 | – | – | – | 88.6 / 81.1 |
| mixed-dual | 53.5 / 49.2 | 75.1 / 71.7 | – | – | – | 71.1 / 73.3 |
| consumer | 78.1 / 79.7 | 97.9 / 108.5 | – | – | – | 89.4 / 104.4 |
| writers | 84.8 / 79.7 | 73.5 / 70.1 | – | – | – | 73.3 / 79.9 |
| reads | 84.0 / 81.3 | 109.5 / 115.7 | – | – | – | 105.7 / 103.5 |
| dual-poll | 144.3 / 141.5 | 122.3 / 121.8 | – | – | – | 127.3 / 126.7 |
| cpu-single | 116.4 / 121.2 | 125.3 / 119.3 | – | – | – | 118.8 / 126.6 |
| jit-dual | 90.6 / 94.1 | 93.8 / 98.9 | – | – | – | 95.2 / 85.2 |
| slave-raster | 518.0 / 383.6 | 380.8 / 392.4 | – | – | – | 293.1 / 282.9 |
| cache | 1103.1 / 1200.3 | 1645.2 / 1729.7 | – | – | – | 1709.4 / 1665.8 |
| dmac-bus | 1034.3 / 935.1 | 620.4 / 648.0 | – | – | – | 515.1 / 577.1 |
| interrupt-entry | 811.4 / 902.7 | 699.0 / 629.9 | – | – | – | 765.6 / 613.1 |

### What paid for itself?

* The handshake completed 28,075 transfers in each direction. C predicted
  4,864 complete slices per trial, committed zero and hit 304 page/write
  conflicts. B committed 28,027 changed observations and 5,633,427 of
  5,643,075 slave instructions. First B found 1,629 of 1,792 replies ready
  and spent 15.4 ms receiving and 7.5 ms validating. The alternate stream
  got 26,731 of 27,163 guesses right. Both beat A twice. N also improves
  on stable data, entirely through silent stores.
* Random B committed 28,027 changed forwards in each trial. That is
  112,108 value bytes plus as many tag bytes. Publishing took 6.61 / 6.25
  ms and observed acquisition took 36.76 / 16.45 ms including waiting.
  The committed slices retired 586,218 instructions before the load,
  but the Worker saw the slot empty only 389 / 209 times. Prefix work
  usually arrived too late to hide the handoff. There were 71,509,314
  checkpoint bytes plus 7,060,638 reply bytes. Just 22 / 11 replies were
  ready, receive cost 346 / 295 ms, checkpointing 51 / 47 ms and validation
  10.5 / 10.1 ms. These intervals can overlap. The round trip dominates
  even with correct values. F reproduced this regression on the same binary.
* The #412 producer is worse. Of 10,323 guesses, 5,898 were correct and
  8,858 additional inputs arrived by forwarding. There were only 5,416
  committed prefix instructions on forwarded turns, 4,441 rollbacks,
  23,215,894 discarded instructions and 34,736,968 clocks lost to wrong
  guesses. The two mechanisms together cost more than either alone.
  Backoff bounds consecutive failures but cannot bound slowdown after
  successful yet very expensive turns.
* Independent work still commits all 6,987,556 instructions. Validation
  alone took about 7.2 ms over 16 fields. Both B trials are below C here,
  despite identical useful work. No-job single-CPU ranges overlap. Even
  unsupported work has a cost. For dmac-bus B submitted 304 jobs, got 304
  unsupported results and cooled down for 27,771 turns.
* The [compatible comparison](../experiments/issue-424/compatible-capacity.jsonl)
  repeated six cases with the optimized non-tail-call binaries. B still
  beat stock in shared polling (112 / 114 against 76 / 83) and independent
  work (107 / 107 against 70 / 66). Independent C reached 102 / 110.
  Random reached only 28 / 35 against 73 / 71 and producer 27 / 29
  against 92 / 91. The large regressions survive a different Wasm variant.

### Active instruction-cache, DMA and IRQ boundaries

The [additional capacity runs](../experiments/issue-424/boundaries.jsonl)
use the same host, browser, build settings and isolation as above. Each
rebuilt package matched its archived JS and Wasm hashes. Each guest runs
A C B B C A twice, always six warm-up fields followed by 16 timed fields.
The driver samples CPU retirement, guest events and fallback counters
after warm-up and again at the end. The [guests](../experiments/issue-424/guests.py)
run continuously.

* **icache** uses the relaxed cache model on all three arms. The slave
  changes a WRAM instruction through the uncached alias, calls it through
  the cached alias, purges with CCR 0x11 and calls again. R11 advances
  only if the first call sees the old opcode and the second sees the new
  one. Changing `mov #17,r6` to `mov #1,r6` in the generator removed
  the purge and tripped the driver's progress assertion on stock Chrome.
  The timed Worker can speculate on resident instructions. The uncached
  write and purge sequence requires serial execution. This exercises
  unsupported-slice fallback (counter 20). Counter 14 instead checks for
  a cache revision change between checkpoint and validation.
* **dma** and **irq** use lean playback and the MIT guest programs from
  #421 at `6a1097a`, with no #421 runtime changes. The DMA master checks
  the new first word of each 64-byte SCU channel 0 copy through the
  uncached alias while the slave reads the destination. The IRQ slave
  counts level-6 VBlank entries and waits for blanking to end before RTE.
  The driver requires DMA and IRQ rejections respectively (12 and 18).

All 36 samples matched stock per guest on master and slave retirement,
event counts, final save hash and ordered pixel and PCM hash. No region
instructions retired. C and B committed identical work and had identical
fallback counts in every repeat. Guest events and rejected slices count
different things. A purge can straddle a window edge, and an IRQ can
arrive while speculation is already on cooldown.

| Guest | R11 delta | Slave retired | C and B committed instructions | C and B rejected slices by reason |
|---|---:|---:|---:|---|
| icache | 1,816 | 5,968,242 | 5,469,110 | 1,817 unsupported, zero revision conflicts |
| dma | 1,872 | 4,153,115 | 3,833,003 | 1,872 DMA |
| irq | 16 | 5,971,971 | 3,719,396 | 10 IRQ, 174 state |

| Fields/s in trial order per arm | A stock | C frozen #412 | B combined #424 |
|---|---|---|---|
| icache | 156.5 / 138.5 / 133.9 / 153.9 | 88.4 / 82.7 / 83.0 / 94.4 | 82.8 / 78.8 / 83.6 / 87.9 |
| dma | 91.8 / 94.5 / 90.9 / 86.6 | 82.4 / 86.6 / 82.5 / 84.2 | 81.7 / 82.6 / 79.3 / 80.6 |
| irq | 61.8 / 52.7 / 54.8 / 70.5 | 68.4 / 69.9 / 76.8 / 84.7 | 62.7 / 68.8 / 79.0 / 82.9 |

B lost to A in all cache and DMA trials despite committing over 90% of
slave instructions. Median receive time was 85.1 ms on icache and 54.2 ms
on dma per 16 fields. DMA also discarded 6,474,642 predicted instructions
per trial. IRQ had much lower receive cost (7.0 ms) and higher median
throughput than stock, with substantial spread and similar results on C.
B tested no load predictions and committed no forwards on these guests.
They measure the cost of the underlying optimistic path at active
boundaries and give no additional reason to adopt value communication.

### Failure and boundary checks

The [selector](../experiments/issue-424/oracle.jsonl) and
[compatible](../experiments/issue-424/compatible.jsonl) runs compared
pixels, PCM and every save byte after each of four advances for 21 guests
in both tiers, including restore, exact stepping and BIOS reset. The
negative control on dependent data rejected 54 wrong guesses with zero
commits. A previous word tag also produced zero forward commits in 54
offers. Delaying the real word produced 5,248 verified forwards. Delayed
batches survived. Both previous and future reply sequence substitutions
and withholding the reply retired the channel with one error and no commits.
There is only one outstanding request, so reordering is injected by sequence
substitution. The [ordinary non-isolated origin](../experiments/issue-424/plain.jsonl)
ran cpu-dual with zero jobs and equal output. This tests fallback in the
browser engine, without claiming a live Pages deployment.

## Production player

[Player samples](../experiments/issue-424/player.csv) use the #412
loopback instrumentation in the production UI. Each comparison launches
Chrome in A1 C1 B1 B2 C2 A2 order. All three servers supply COOP same-origin
and COEP require-corp. The experimental arms connect the nested Worker in
the playback Worker. The display uses Clean Canvas or RGB CRT (ANGLE Metal).
Require 64 actual draws per window and a matching upload count for CRT.
Target 12 warm-up fields, with no clock changes, skipped fields or CPU
throttling. Request continuous unity-rate AudioWorklet playback with time
stretch off. Audio counters are asynchronous deltas. The separate jit-dual
diagnostic warms 80 fields and requests unpaced production.

The CSV reports nearest-rank presentation gaps and synchronous submission
times in milliseconds, stalls over 33.4 ms, navigation through setup and
Play through first draw. It samples Wasm linear memories plus the shared
buffer, excluding JS, browser and GPU allocations. Busy fractions are time
in Wasm exports. Slave and compiler counters include queued work through
Pause. Compare them against produced fields. The older soundJobs counter
can be zero while remote Sound is active. Use Sound busy and returns too.
Pacing can catch up over a short window, so small excursions above nominal
do not demonstrate more emulated work per second at steady state.

| Paced workload | A fields/s | C fields/s | B fields/s | A p95 ms | B p95 ms | B underflow frames |
|---|---:|---:|---:|---:|---:|---:|
| cpu-dual-clean | 61.21 / 60.29 | 61.00 / 59.60 | 59.72 / 59.81 | 20.64 / 19.31 | 22.11 / 22.11 | 0 / 0 |
| cpu-dual-timed | 59.73 / 59.84 | 59.65 / 59.83 | 59.85 / 59.91 | 20.75 / 19.25 | 20.66 / 24.33 | 0 / 0 |
| mixed-dual-clean | 61.41 / 61.13 | 59.50 / 59.93 | 59.97 / 59.94 | 19.28 / 17.48 | 18.70 / 21.00 | 0 / 0 |
| mixed-dual-rgb | 62.18 / 61.46 | 59.99 / 59.14 | 59.78 / 59.88 | 20.09 / 17.91 | 19.91 / 20.32 | 0 / 0 |
| random-clean | 61.11 / 60.34 | 57.86 / 55.05 | 24.86 / 24.19 | 20.59 / 20.02 | 58.22 / 59.56 | 67459 / 72743 |
| shared-poll-clean | 59.89 / 59.76 | 61.62 / 59.09 | 59.84 / 59.84 | 21.91 / 20.11 | 20.40 / 20.07 | 0 / 0 |
| shared-poll-rgb | 59.78 / 59.62 | 60.19 / 61.01 | 60.03 / 59.79 | 20.08 / 19.77 | 19.38 / 21.60 | 0 / 0 |
| stride-clean | 61.49 / 60.87 | 57.74 / 59.74 | 53.94 / 58.26 | 18.24 / 20.07 | 23.48 / 22.23 | 6870 / 3798 |

* Shared polling is the strongest result. B committed 112,108 changed
  predictions per sample. Playback Worker busy time fell from 80–82% in
  A and 93–99% in C to 63–71% in B, with no audio loss. This is usable
  margin on a specific communication pattern, without a consistent tail
  latency win.
* Mixed Clean and RGB kept Video and Sound Workers active. Playback busy
  fell from 93–97% in A to 69–81% in B, with C already at 69–73%.
  No arm lost audio here. B startup through setup took 935–1524 ms and
  Play to first draw took 339–503 ms. A took 564–967 and 290–586 ms.
  Sampled mixed memory varied from 24.5–30.56 MiB for A and 26.44–38.56
  MiB for B. Different samples can miss allocations. The isolated
  capacity Worker alone reported 1,966,080 extra bytes plus 65,536
  shared bytes on independent work.
* The random-input B launches both committed 89,337 forwards, but
  had 52 and 51 stalls over 33.4 ms. A had none and no starvation.
  In the first B sample, 230 MB of checkpoints and a 1.21 s cumulative
  receive interval accompanied just 0.71 MB of tagged words. Master
  compilation was active in the player. The same regression with
  interpreted-only capacity and the compatible build argues against
  attributing it solely to compiler transitions. Stride also lost audio.
  Timed independent playback showed higher B busy fractions (58–64%
  against 48–52% in A), with no communication substitution benefit.

The follow-up producer runs were particularly costly. A presented
59.70 / 59.85 fields/s, C 59.51 / 59.84 and B 13.95 / 22.25. Both B
samples recorded 23,598 changed prediction commits, 35,407 changed forwards
and 17,807 rollbacks. Both stalled 62 times, with 155,576 / 79,799 frames
of audio starvation. No compiled instructions retired here. By contrast
the unpaced jit-dual player diagnostic retired 29–31 million compiled
master instructions per sample. A and B both presented about 60 fields/s,
but B used 57–87% playback busy against A's 39–40%. This is a further
unresolved cost on unrelated work.

## Decision and scope

**Reject for production.** A predictable flag repeatedly overwritten by
both SH-2s benefits from predicting the previous master value. Less regular
writes make the cost of wrong suffixes and checkpointing every forwarded
turn prohibitive. The tested implementation cannot preserve acceptable
pacing and audio across these guests. The extra Worker, traffic, memory
and initialization costs also apply outside the useful case. Shared memory
requires cross-origin isolation that the normal static deployment does
not supply. The fallback gives no production acceleration. No runtime,
deployment or CI change is proposed. No post-merge check is required for
this report and archive.

## Validation record

* The stock tree passed fixture regeneration checks, formatting, locked
  build, native all-target and Wasm all-feature Clippy with warnings denied,
  and all three web packages built with the production script. All 37 Node
  tests passed. The independent Chrome groups slaveRaster, dmacBus,
  interruptEntry, sh2ResetBus and hleDual passed.
* The candidate passed formatting, focused native and Wasm Clippy with
  sound-worker and all four optimistic unit tests. These include tied
  external grants, forced rollback on code, memory, DMA, interrupt, cache
  and reset changes, a deliberately bypassed guard, timeout and replacement
  channel, and the new immutable-code wrong-input control. The old negative
  control deliberately demonstrates a register difference. The new one
  requires serial equality after rejection.
* The first selector oracle finished its rows but hung during teardown.
  Closing the test server before waiting for Chrome fixed it and the
  complete rerun passed. The first 48-window shell loop reported a syntax
  error after its final result when edited during execution. The saved
  script passed syntax checking and the additional 12 launches. All 60
  JSON files were checked for matching package hashes, browser, 64 fields
  and draws, actual Worklet rendering, pacing mode and errors before
  summarizing. No timing comes from a failed or partial window.
* Stock `cargo test --locked --all-features` passed, including 1248
  library tests and 113 integration targets. Applying both patches in
  sequence reproduced the tested source. Archive syntax, relative links,
  hashes, JSONL, CSV widths and staged whitespace checks passed.
* The two complete browser shards and hosted CI on the proposed head
  remain for publication and review. This local experiment did not push,
  create a PR or run a deployment.
