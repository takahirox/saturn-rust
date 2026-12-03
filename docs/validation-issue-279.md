# SH-2 hot-block Wasm experiment (#279)

The experiment was rejected for production adoption. It improved a dense ALU
guest by 59.1% in a same-binary comparison. The normal desktop player showed
no repeatable throughput, latency or audio benefit. The baseline was current
main, `8248825c460492e6cd24bc5d8a5d23f4e1e75d61`.
The production scheduler continues to use the interpreter. Related to #138 and
#17. [Opt-in prototype patch](../experiments/issue-279/prototype.patch).

## Prototype

The candidate compiles straight-line sequences of two to eight one-state,
register-only instructions. It emits executable Wasm that imports the
emulator's memory, holds live registers in Wasm locals and writes back dirty
registers and SR. The generated function has no calls. The candidate hands
execution back at branches, delay slots, unsupported instructions and
instructions with memory operands. The exact scheduler and debugger use the
ordinary CPU execution path.

Each SH-2 has 128 direct-mapped entries, with compilation after 16 visits to
an entry PC. Only a resident instruction-cache line within BIOS or WRAM is
eligible. The block compares the whole line against the CPU's current cache
and checks any retained first instruction word. A changed line invalidates
the compiled entry and restarts hotness. A write-through hit updates the local
view, while peer and DMA writes stay invisible until the ordinary guest cache
protocol observes them. Retirement publishes the cache replacement touch, any
retained second word, the on-chip instruction epoch and one state per
instruction. The existing load-pipeline readiness rule, zero bus waits and
remaining slice clocks bound that update. Pending interrupt sampling, NMI,
break comparisons, DMA, reset and standby can take the interpreter path.
An engine compilation failure disables further attempts for that machine.

There are at most 256 compile attempts per machine, even across guest resets,
with a 1,024-byte ceiling per emitted module. The resulting 256 KiB upper
bound covers encoded modules. At most 256 function instances are held in the
two caches. Browser-managed native code and metadata have implementation-defined
allocation sizes and reclamation.

## Reproduction

Use Rust 1.100.0 (`0ef1bc386`), wasm-bindgen 0.2.129, Binaryen 127,
the repository lockfiles and the documented Wasm `PATH`. From main, build with
`sh scripts/build-web.sh` and copy `web/pkg` to a frozen baseline directory.
Apply the patch in a disposable checkout of the same source and build with
`SATURN_JIT_EXPERIMENT=1 sh scripts/build-web.sh`. Copy that `web/pkg` to a
separate frozen directory. Both builds use the normal tail-call/PGO artifact
and also produce the compatible artifact. The feature is opt-in at build
time, including when running the normal player.

Run the evaluation from the patched checkout with the experiment files present
and `npm ci --ignore-scripts` complete.

```sh
sh experiments/issue-279/measure.sh /path/to/baseline/pkg /path/to/candidate/pkg target/jit-279
```

The harness uses original MIT-licensed guests. Cache-enabled Prism Courier
prepends a 16-byte CCR.CE setup to its original executable. Both sides of
that comparison use the same rebuilt ISO. The dense ALU ROM and the
cache-visibility ROM are generated from the [authored fixtures](../experiments/issue-279/).
The tested controller input stays at zero throughout.
[Guest fixture license](../tests/fixtures/LICENSE).

## Measurement design

Timing runs on December 3, 2026 used Google Chrome 158.0.8127.89 headless, Playwright 1.58.2,
Node 26.12.1 and an Apple M4 Max with 64 GiB RAM on macOS 27.2.1 (26B131).
The clock mode is the existing relaxed 128-reference-clock playback throughout.
The frozen player uses the Clean display filter, the production playback and
video workers and the AudioWorklet. It presents all measured fields.

- The uncapped Wasm comparison draws every field and drains and hashes PCM.
  Four fresh guest instances per variant warm through field 100 and advance
  the same 180 fields in AB, BA, AB, BA order. Both guests warm before either
  timed interval. The existing differential checks CPU, memory, sound and
  framebuffer results at the endpoint. The identical-package A/A run
  estimates short-term throughput noise.
- The player starts in a fresh browser for each replication. After field 180,
  presentation timestamps define two consecutive, fixed 180-field windows.
  Launch order is production, experiment on, experiment off, experiment off,
  experiment on, production. Audio stays active and the visible field stream
  is paced normally. Gaps are elapsed time between presentations. A stall is
  a gap above 33 ms. Audio counts come from the actual worklet's periodic
  statistics. Startup time measures navigation to Ready and Play to first
  presentation. RSS sums owned Chrome processes and can count shared pages
  more than once.
- Both comparisons replay the experiment binary with the JIT switched off.
  This isolates execution of generated code from changes in code layout and
  profile matching. The Rust PGO build reported different hash-mismatch
  warnings for the two compiled cores, so the frozen-package comparison
  alone cannot attribute a gain to the JIT.

The initial Chrome CPU profiles used the same frozen production Wasm,
with 75 fields of warmup and 180 profiled fields on original Prism Courier
and Star Collector. These are diagnostic sessions separate from throughput
timing. Function names were recovered from a Binaryen `-g` rebuild. All
standard Wasm sections matched the frozen baseline byte for byte.

## Results

### Uncapped fixed work

Rates are total fields divided by total measured time across the four runs.
The last columns isolate the JIT using the same compiled Wasm package.
Percentages are calculated from unrounded times.

| Guest | Main fields/s | Experiment fields/s | Same build off | Same build on | JIT effect |
| --- | ---: | ---: | ---: | ---: | ---: |
| Dense ALU | 131.8 | 217.7 | 135.7 | 215.9 | +59.1% |
| Prism Courier | 205.1 | 250.1 | 247.7 | 250.2 | +1.0% |
| Prism Courier with CCR.CE | 218.4 | 268.3 | 269.1 | 268.6 | −0.2% |
| Star Collector | 204.9 | 259.1 | 258.3 | 258.7 | +0.2% |
| Hardware Lab with original stereo track | 216.9 | 221.8 | 227.9 | 228.2 | +0.1% |

The Prism Courier A/A aggregate was 205.7 versus 205.5 fields/s. Across
the original guests, the main-versus-candidate differences include build
effects. The JIT retires zero instructions in unmodified Prism Courier,
Star Collector and Hardware Lab. The cache-enabled variant retired 397,681
instructions in five compiled functions by field 100, with no increase
through field 280. Its same-build
startup throughput was 260.1 fields/s off and 257.8 on (−0.9%) over the first
100 fields. Its steady-play result shows no improvement. The dense guest
is a positive control. It retires 88.88 million of 114.34 million instructions
in generated blocks by field 280, with matching endpoint state for each
comparison.

VDP2 regional rendering, background and normal tile sampling accounted for
304 of Prism Courier's 707 self samples and 323 of Star Collector's 690.
The SH-2 scheduler (`fast_run_cpu`) contributed 30 and 37 self samples. Its
call stacks, including fetch, bus and interpreter work, contained 79 and 84
samples (11.2% and 12.2%). This profile mix bounds the opportunity for
register-only recompilation on these two guests.

### Paced production player

Each row covers 720 presentations over four windows in two fresh browser
launches. Gap columns report the range of per-window quantiles.

| Guest and build | Presented fields/s | p50 ms | p95 ms | p99 ms | Max gap ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Prism Courier, main | 59.800 | 16.6–16.7 | 19.0–20.3 | 20.9–21.8 | 22.7 |
| Prism Courier, experiment on | 59.813 | 16.6–16.7 | 18.4–20.3 | 19.4–21.3 | 21.5 |
| Prism Courier, experiment off | 59.850 | 16.6–16.7 | 18.4–20.4 | 19.3–21.6 | 23.2 |
| Prism Courier with CCR.CE, main | 59.821 | 16.6–16.7 | 18.4–20.0 | 19.5–21.6 | 22.1 |
| Prism Courier with CCR.CE, experiment on | 59.814 | 16.6–16.7 | 18.5–20.2 | 20.6–21.2 | 22.2 |
| Prism Courier with CCR.CE, experiment off | 59.814 | 16.6–16.8 | 18.7–20.5 | 19.9–22.2 | 22.5 |

Across the 24 windows there were no gaps over 33 ms, audio underflows or
dropped audio frames. The worklet rendered audible PCM at its normal
1.0× rate throughout, with approximately 43.6–44.3 thousand frames/s from
periodic samples. The player was already reaching the same paced rate on main.

For original Prism Courier, navigation to Ready was 71–72 ms on main
and 86–88 ms with the JIT enabled. Play to first presentation was
143–147 ms on main and 148–149 ms with the JIT enabled. Post-run process
RSS was 1035–1038 MiB on main and 1035 MiB with the JIT enabled.
The cache-enabled guest showed wider startup variation across the runs.
The accelerated candidate Wasm grew by 124,506 bytes (4.7%). The
compatible variant grew by 10,521 bytes (0.45%).

### Compilation and warm execution costs

In a separate measurement, the emitter produced 256 distinct modules
totaling 39,040 bytes. Total emission, Chrome validation/compilation and
instantiation took 0.3 ms, 3.7 ms and 0.3 ms respectively. A warmed call
into an eight-instruction module took 1.80–2.90 ns in the isolated
JavaScript loop. The uncapped comparison includes the scheduler, branch
fallback, guards, operand-independent cache access and renderer costs.
Its gap from the isolated call time is expected. In the real player the
cache-enabled guest kept five modules totaling 520 encoded bytes. The
compile-and-instantiate timer registered 0.0–0.2 ms per fresh player at the
browser's timer resolution. The dense guest kept seven modules totaling
875 encoded bytes. Chrome RSS
covers the complete player and cannot isolate generated machine code.

Full artifact and input hashes, per-trial frame times, startup and memory
observations and original guest records are in [measurements.json](../experiments/issue-279/measurements.json).

## Correctness and adoption decision

The original cache-visibility guest runs on both SH-2s. The browser test
compares the exact scheduler, the relaxed production interpreter, the
same-build interpreter control and the experimental path on two boots.
All produce the independently specified mailbox values. A local CPU
write invalidates its compiled word. The peer and DMA writes preserve
each CPU's stale instruction-cache view until purge. The already fetched
halfword stays stale across its local rewrite, then the next fetch sees
the update. A synchronized break comparison interrupts the hot address
before its arithmetic changes the register. Trap entry, RTE and the
observable delay-slot arithmetic all produce the expected values. The
experiment retired generated instructions on both CPUs and recorded 35
code invalidations across the two boots.

Generated Wasm also matched 123 exact-interpreter ALU vectors, including
signed bounds, zero, wrapping arithmetic, register aliases and SR.T.
The dense loop exercised guard exits and matched the interpreter's clock,
architectural state, framebuffer and PCM digests in the fixed-work trials.
An injected WebAssembly compilation failure reached the interpreter
with identical registers, SR and retirement counts. It attempted
compilation once and retired zero generated instructions.

The measured CPU-only improvement was limited to the dense positive
control. The cache-enabled game reached the same production presentation
rate and showed no attributable uncapped improvement or audio or latency
benefit. The experiment is rejected. The archive is reproducible for
review and further analysis. Android, physical hardware and private
firmware were untested. The original clocks, playback and device paths
remain the subject of their existing conformance coverage.

## Local checks and review

- Formatting, all 1,558 native tests, native Clippy, Wasm Clippy and the
  fixture reproducibility registry passed. Wasm Clippy passed for the
  archived feature and the restored production tree.
- All 78 pinned Chromium 145.0.7632.6 browser groups passed on the first
  candidate build. A Clippy cleanup of the opcode iterator changed the Wasm
  bytes. The timings above were repeated on the archived build, which passed
  the original guest and ALU checks on both Wasm variants and the pinned
  `sh2Fetch`, `interruptEntry`, `dmacBus` and `hardwareBoundaries` groups.
- A separate Chrome 158 serial smoke run timed out waiting for fullscreen.
  The same fullscreen wait timed out with the frozen main package. The
  production-player benchmarks in Chrome 158 completed.

Exact-head hosted CI and the required review remain pending for the
evaluation commit. Keep #138 and #17 open for their remaining scope.
