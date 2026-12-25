# Two-phase SH-2 execution in timed playback

[Issue #410](https://github.com/takahirox/saturn-rust/issues/410) ·
[Experiment files](../experiments/issue-410)

**Reject this design.** The shared-memory guest reused 70% of retired
instructions but lost a third of its uncapped throughput. Under continuous
1× audio the mixed guest underflowed in both candidate launches and in
neither baseline launch. Keep the [prototype patch](../experiments/issue-410/prototype.patch)
for reproduction only. Related to #138, #288 and #17.

## Design and correctness boundary

The question was whether finding dependencies in advance would shorten the
CPU and bus work in a real field. The timed relaxed scheduler already gives
one CPU exclusive functional access until a device boundary, a hold or the
end of its turn in a 256-reference-clock slice. It charges the cache, BSC,
posted writes, external ownership changes and cycle-steal delays on that
path. This makes a short, privately evaluated transaction possible. The
default lean interpreter omits much of this work. Exact execution interleaves
devices at finer boundaries. Both keep their own semantics.

[ZSim §3.2](https://csl.stanford.edu/~christos/publications/2013.zsim.isca.pdf)
separates a lower-bound pass from event reconciliation. Its allowance for
path-changing interference would let a stale SH-2 load redirect a guest.
[Transformer](https://ipads.se.sjtu.edu.cn/zh/publications/ZhangTPDS15.pdf)
motivated the explicit check back from timing to the functional result.
[R2VM §3.3](https://carrv.github.io/2020/papers/CARRV2020_paper_6_Guo.pdf)
illustrates the cost of synchronization when cores must agree on time.
Here the existing playback owner runs both passes synchronously. This
also avoids the second retirement and mailbox wait measured in the
[slave projection experiment](sh2-worker-experiment.md).

1. Inside the existing direct tier, copy a single aligned 16-byte BIOS or
   Work RAM line and the CPU state. Predict two to eight straight-line
   operations using the existing scalar ALU and MOV helpers. The journal
   has the start time, line and extent, optional first aligned MOV.L read
   with its backing value, and optional dependent final MOV.L write with
   its address and value. Each issue depends on the previous completion.
   No instruction trace, speculative writes, second board or CPU queue.
2. Check the retained halfword, complete cached instruction line and cached
   load value before issue. Decline possible IF/data set conflicts. Only
   the current owner can mutate memory in this interval. Misses therefore
   see the retained backing bytes, and a first data refill cannot evict
   the IF line. A disagreement discards everything and takes the normal
   step at the original PC. A stale T bit cannot reach a branch.
3. Reconcile in order with the real fetch, load pipeline, multiplier clock,
   cache refill, bus reservation and main delay. Keep the first and last
   fetch. On a proven resident line, after the load, interior scalar hits
   touch the same way idempotently and have no bus waits. Batch those
   fetches into the final touch and retained-word update while more than
   the maximum CPU states remain. Keep each issue and interlock. The
   unbatched control performs every fetch and delay separately.
4. At a slice cut, finish only the issued prefix. Rebuild its registers
   from the retained words and validated operand, keeping the already
   charged bus effects exactly once. The normal scheduler owns the suffix
   after the boundary. A full span publishes its register and SR image
   directly. The only store can occur at the final issue, after all
   dependencies have settled. No provisional state can escape into a save.

Branches, delay slots, MMIO, system changes, break comparisons, pending
address errors, single steps for deferred interrupts and DMA holds retain
the existing paths. Device time, interrupts and DMA still advance where
the timed relaxed scheduler advances them. Generated master regions retain
priority. There is no change to exact/debug stepping or to the accuracy
claimed for relaxed playback.

## Reproduction

The live main ref and the assigned checkpoint's tree agreed at
`d4a8996facada3b8ef334ad263c76330f93449cd` on 2026-12-25. Use a clean
checkout of that revision with the [experiment directory](../experiments/issue-410)
copied in. Use [setup](setup.md) with rustup Rust 1.100.0, wasm-bindgen
0.2.129 and Binaryen 127 first on PATH. The package builder produces
compatible SIMD and profiled tail-call variants. Leave RUSTFLAGS unset.

```sh
export RUSTUP_TOOLCHAIN=1.100.0 BROWSER_CHANNEL=chrome
mkdir -p target/main
git archive d4a8996facada3b8ef334ad263c76330f93449cd | tar -xf - -C target/main
(cd target/main && sh scripts/build-web.sh)
git apply experiments/issue-410/prototype.patch
npm ci --ignore-scripts
python3 experiments/issue-410/guests.py
sh scripts/build-web.sh
cargo test --locked --lib phase410_cpu_bus_cost -- --ignored --nocapture > target/cost.log
cargo build --locked --release --example phase410
target/release/examples/phase410 > target/native.txt
node experiments/issue-410/browser.mjs > target/browser.jsonl
sh experiments/issue-410/player.sh
python3 experiments/issue-410/summarize.py
```

The patch includes the diagnostic example, unit tests and measurement
changes to the player harness. All ROMs are original MIT guests. Local
runs the register division loop on one CPU. Shared runs both SH-2s
against the same cache-through high RAM counter, with a load-dependent
increment and store. DMA runs that chain with a long auto-request
cycle-steal transfer between fixed RAM locations. Mixed combines two
division loops with an active sound CPU, PCM, SCSP effects and VDP2
bitmaps. Linked is a compiler-friendly resident addition loop.

## What was compared

The host was a Mac16,5 (M4 Max, 64 GiB, macOS 27.2.1 build 26B131)
running arm64 headless Chrome 159.0.8154.113, Playwright 1.58.2 and Node
26.12.1. [SHA-256 inventory](../experiments/issue-410/sha256.txt) includes
both Wasm variants, bindings, native executable, patch and input bytes.
Chrome supported tail calls. Both release builds reported the same three
profile mismatches for audio samples, CUE mount and Sound eligibility.
Final measurements ran from 14:14:23 to 14:17:01 JST, after the suites finished.
The host was shared. Two observations per arm show spread and order
sensitivity, with limited power to resolve small effects.

- A is the frozen main package. C and B share a second package. C runs
  both passes with every IF and delay, B batches eligible interior IFs.
  Host overlap between passes is **zero** by construction. There is one
  synchronous journal, no IPC and no outstanding results. C versus B
  isolates timing work removed on the critical path. A versus B includes
  admission, journal traffic, validation, fallback and code layout.
- [Direct browser measurements](../experiments/issue-410/browser.jsonl)
  use fresh contexts, order A C B B C A. Warm eight fields and time
  24 whole fields, including draining PCM and reading the framebuffer.
  Measure uncapped capacity from the sum of individual step durations,
  excluding hashes, startup and the subsequent one-field counter probe.
  `ms` gives nearest-rank p50/p95/p99, `stalls` counts fields over 33 ms,
  `bytes` is linear memory after capture, and `work` lists combined
  retired instructions, ending peripheral clocks, generated and dropped
  audio frames. The main four rows force interpretation. Lean uses
  shared with the lean interpreter. JIT and lean-JIT use Linked, allow
  region compilation and warm 80 fields to cross the residency threshold.
- [Player runs](../experiments/issue-410/player.tsv) use the normal paced
  UI and fresh Chrome processes in A1 B1 B2 A2 order, from the presentation
  callback of field 16 to field 76. Each window requires 60 presentations
  and 60 Canvas draws. Mixed and PCM also require an RGB CRT upload and
  draw for every field. PCM repeats Mixed with the Worklet's unstretched
  1× route selected at start. The other runs retain normal BIOS audio
  stretching. Lean leaves the production CPU default on shared. All
  others select timed playback. No guest clock changes or throttling.
  Gaps, submission p95 and start-to-first-presentation are in ms. Audio
  columns are Worklet counter deltas. Worker busy fractions use the
  harness's 200 ms sampling, so samples can straddle a window. Memory
  is last reported Wasm capacity per Worker. Frame bytes cover pixel
  transfers. Peak queue and Sound handoff/return/replay counts include
  startup and settling at Pause. Relaxed Sound uses remote records,
  separate from the projection job count.

## Differential checks

Native comparisons cover all four workloads plus the original DMAC bus,
cache, dual-SH-2 and SH7604 diagnostics. They compare both CPU states,
clocks, PCM, framebuffer and complete serialized machine after each of
six fields, including restore, a field of exact execution and cold reset.
The browser digest commits to every measured PCM and framebuffer packet
and the final serialized machine, including memory, cache, pipeline, DMA,
interrupt and device state. It must match A along with the work vector.
For the four diagnostics the browser runs A B B with a five-field
restore/exact/reset sequence. The exact DMAC control additionally checks
both guest mailboxes against the independent 15-word oracle and eight
exceptions on each SH-2 after 10,000 steps.

On Linked the extra L run withheld compiler callbacks by keeping the
warmup and measured loop in one task. All 10,569,537 measured instructions
ran outside generated code, versus full compilation on the warm path.
The digest and clocks agreed across delivery orders. This distinguishes
correct fallback from accidental reliance on a timely compiler result.

The focused native cases change ownership from slave to master on a cold
refill, introduce cycle-steal latency and cut the same load/add/store chain
at three horizons. They require the store to remain unpublished when the
longer access pushes it beyond the cut. Separate alias writes make a cached
zero disagree with the backing one before TST/BF, or change a cached
instruction. Both require positive rejection counts and agreement with
serial execution. Another guest rewrites the next instruction pair to
MOV and TRAPA, then compares exception state and time. These tests make
the rejection check observable even though steady loops have stable data.

## Native costs

[Component samples](../experiments/issue-410/component.txt) isolate
`fast_run_cpu` plus the bus, with device advancement outside the timed
work. The optimized test runs 20,000 turns of 256 clocks after a 300-clock
warmup. It checks the full CPU, final time and memory word. The two runs
in microseconds are below. False means register arithmetic and true adds
a cache-through read/modify/write. Both paths execute the same loop
branch. There was no consistent CPU/bus critical-path saving.

| Traffic | Existing (0) | Split unbatched (1) | Split batched (2) | Total instructions |
| --- | ---: | ---: | ---: | ---: |
| Register | 35560 / 38952 | 77677 / 89310 | 77268 / 88471 | 4,480,206 |
| RAM | 60667 / 46125 | 49040 / 55265 | 51887 / 59344 | 1,558,334 |

[Native fields and counters](../experiments/issue-410/native.txt) use
one release executable with the same three modes, six warm fields and
12 measured, draining PCM. The mode-0 branch goes straight to ordinary
execution within this binary. Browser A separately measures unmodified
main. The order is 0 1 2 2 1 0. Values below are total wall ms per 12 fields.

| Workload | Existing | Unbatched | Batched |
| --- | ---: | ---: | ---: |
| Local | 57.2 / 83.8 | 87.2 / 81.5 | 121.1 / 77.3 |
| Shared | 64.8 / 57.7 | 70.1 / 71.1 | 79.7 / 78.4 |
| DMA | 118.5 / 128.5 | 126.9 / 131.4 | 125.9 / 137.7 |
| Mixed | 100.6 / 207.1 | 142.5 / 292.2 | 130.5 / 171.1 |

A separate instrumented pass (3) measures the following totals. Declines
count journals too short to issue. Entry guards such as delay slots skip
journal construction entirely. Reuse counts instructions in whole commits
divided by all instructions retired across both processors. Cuts count
spans that required reconstructing the issued prefix. Rejected value
predictions were zero in these steady windows.

| Workload | Journals | Declines | Commits | Reused | Cuts / re-executed instructions | IFs folded |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Local | 758016 | 0 | 748657 | 4903707 (93.6%) | 9359 / 37436 | 2788753 |
| Shared | 741168 | 240040 | 467444 | 2299332 (69.6%) | 33684 / 54736 | 1120188 |
| DMA | 196241 | 88716 | 88716 | 423929 (68.3%) | 18809 / 19651 | 197367 |
| Mixed | 1675121 | 299463 | 1338225 | 9561762 (91.2%) | 37433 / 161430 | 5689806 |

Shared reconciled 471,656 loads, 467,444 stores, 37,900 changes of
external owner and 6,531,556 clocks above instruction states. DMA charged
4,591,896 extra clocks across 88,716 loads and as many stores. These
are modeled delays in the candidate spans, never host time saved.

| Workload | Journal setup ms | Provisional ms | Validation and timing ms | Prefix replay ms |
| --- | ---: | ---: | ---: | ---: |
| Local | 19.24 | 20.36 | 51.09 | 0.25 |
| Shared | 17.50 | 17.12 | 45.91 | 0.64 |
| DMA | 4.57 | 4.15 | 9.08 | 0.32 |
| Mixed | 106.35 | 52.45 | 149.18 | 1.68 |

Setup includes the line read and register snapshot. Operand insertion
is included with provisional work. These fine-grained wall timers include
clock overhead and host preemption. In particular the mixed measurements
are noisy. Use runs with counters disabled for comparisons. Counter order in
both logs is attempts, setup ns, provisional ns, instructions proposed,
value rejects, reconciliation ns, loads, stores, folded IFs, extra clocks,
ownership changes, cuts, reconstructed instructions, reconstruction ns,
full commits and reused instructions. Wasm leaves the ns slots zero.

## Browser results

Uncapped fields/s, both observations in run order within each arm.
The last column gives whole-commit instructions over total instructions
in a separate B field. The outputs and work matched for all 55 observations.

| Workload | A main | C unbatched | B batched | Probe reuse |
| --- | ---: | ---: | ---: | ---: |
| Local | 239.0 / 239.3 | 114.0 / 118.2 | 123.1 / 121.2 | 408720 / 436800 |
| Shared | 203.9 / 203.4 | 134.7 / 135.3 | 137.1 / 135.9 | 191646 / 275184 |
| DMA | 73.5 / 80.2 | 69.8 / 74.7 | 70.1 / 69.7 | 35336 / 51765 |
| Mixed | 98.4 / 105.3 | 55.4 / 60.4 | 60.1 / 62.6 | 796965 / 873600 |
| Lean | 95.9 / 96.2 | 88.6 / 93.7 | 91.1 / 93.2 | 0 / 628992 |
| JIT | 792.1 / 963.9 | 963.9 / 923.1 | 845.1 / 833.3 | 0 / 440219 |
| Lean → JIT | 926.6 / 794.7 | 926.6 / 848.1 | 848.1 / 813.6 | 0 / 440220 |

The first mixed run's field p50/p95/p99 went from 10.0/11.2/11.4 ms to
16.6/17.0/17.4 ms. On shared the corresponding shift was 4.9/5.0/5.0
to 7.3/7.4/7.4 ms. Even on local, folding 232,440 IFs in the probe field
only recovered a fraction of the loss. On the JIT paths all measured
instructions used generated regions. The lean interpreter had zero
activations too. Variation there includes build layout and host effects,
so attributing a speedup to the algorithm would be unsound.

### Paced production player

Presented fields/s below are in chronological order. The last two columns
give candidate p95 gaps in ms and candidate Worklet underflow frames.
All baseline underflow deltas and all drop deltas were zero.

| Guest | A1 | B1 | B2 | A2 | B1 / B2 p95 | B1 / B2 underflow |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Local | 59.71 | 59.94 | 59.86 | 59.84 | 18.1 / 18.7 | 0 / 0 |
| Shared | 59.86 | 59.71 | 59.92 | 59.96 | 18.5 / 17.6 | 0 / 0 |
| DMA | 59.74 | 46.05 | 60.37 | 60.77 | 23.4 / 19.1 | 0 / 0 |
| Mixed + RGB CRT | 60.01 | 59.64 | 58.05 | 60.02 | 19.2 / 19.5 | 0 / 0 |
| Lean | 59.82 | 60.23 | 60.14 | 59.78 | 18.2 / 19.9 | 0 / 0 |
| Mixed + RGB CRT, 1× PCM | 59.57 | 49.81 | 36.31 | 59.84 | 25.0 / 31.8 | 6551 / 27769 |

The 1× runs had p50/p99 gaps of 16.8/20.8 and 16.7/17.9 ms on
A, 19.7/27.7 and 28.6/34.3 ms on B. Only B2 here exceeded 33 ms
(three times). Both mixed configurations always handed Sound off once
and took it back once without replay. The Video Worker delivered
17,203,200 bytes per window with at most two pending frames. In the
1× runs playback Wasm busy time rose from 42–55% to 98–99%, with
Video at 13–17% and Sound at 5–7%. Submission p95 stayed at 0.1–0.2 ms.
The bottleneck remained in playback. Startup across all 24 trials ranged
from 189 to 326 ms. In the 1× trials both arms used 14.1–20.1 MiB of
playback linear memory, 6.4–12.4 MiB for Video and 4.1 MiB for Sound.
The short window and shared host make the size of the DMA and PCM dips
uncertain. The isolated fixed-work regression already rules out adoption.

### Decision

Timed Saturn playback still has to serialize each load-use interlock,
physical miss, change of ownership and posted write against the next
issue. Looking ahead saved repeated cache hits, but also copied the
entry state, decoded the scalar chain twice and validated reads. Even
with almost no replay on Local, those costs exceeded the savings. The
compiler already bypassed this work on a linkable loop. No case showed
a reproducible production gain sufficient to offset the regressions.
The final change contains only evidence and reproduction materials.
No deployment or post-merge verification is needed.

## Validation record

The experiment ran on original guests only. No Android device, sustained
thermal or power measurements, private firmware, retail disc or live
deployment was tested. These short desktop measurements make no claim
about those environments, exact-mode speed or broader hardware completion.

- Rust formatting, locked native build, all-feature native tests (1,251
  library tests and 113 integration binaries), native all-target and Wasm
  all-feature Clippy with warnings denied, and fixture reproduction passed.
  The extra isolated component timer was explicitly run with the ignored
  filter. Its iterations are outside the regression suite.
- The first system-Rust build lacked the Wasm target. Both frozen builds
  used the same rustup compiler after correcting PATH. An early Node run
  preceded Wasm packaging and failed the asset checks. All 37 passed
  after the build, including region invalidation and runner controls.
- Chrome 159 timed out entering fullscreen in the UI and CRT tests.
  The unchanged full suite passed with Playwright's pinned Chromium
  headless shell 145.0.7632.6, shared 35 groups and scenarios 44 groups.
  The shell archive was unpacked locally after automated extraction
  stalled. No assertions or timeouts were relaxed. Chrome 159 ran all
  timed comparisons, including windowed CRT. Local checks leave the
  normal PR review and exact-head CI gates in place.

The following checks use the patched checkout and the pinned Playwright
browser for the last command.

```sh
cargo fmt --check
cargo build --locked
cargo test --locked --all-features -j 3
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo clippy --locked --target wasm32-unknown-unknown --all-features -- -D warnings
sh scripts/check-fixtures.sh
node --test scripts/ci-runner.test.mjs scripts/playback-pacing.test.mjs scripts/playback-audio.test.mjs scripts/sh2-regions.test.mjs
env -u BROWSER_CHANNEL npm run test:browser
```
