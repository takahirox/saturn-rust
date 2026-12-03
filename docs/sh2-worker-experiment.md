# Slave SH-2 Worker experiment

Related to [Issue #281](https://github.com/takahirox/saturn-rust/issues/281).
The evaluation rejects per-slice slave register projection for desktop
playback. The [reproduction patch](../experiments/sh2-workers/prototype.patch)
is outside the build and deployment paths. The exact scheduler remains the
hardware reference. Issues #138 and #17 retain their existing scope.

## Prototype

The playback Worker publishes a snapshot of the slave's registers, SR, PC,
delay target and a 256-byte BIOS window to a separate module Worker. The second
Worker runs Rust SH-2 register instructions and follows supported direct
branches while the playback Worker runs the master. Before the slave's
original serial turn, the playback Worker collects a bounded trace of up to
128 instructions. It reuses a register result only after the live interpreter
fetches the same PC and opcode and reaches the normal ALU retirement. Branches
still retire locally. The first unsupported instruction or mismatch ends the
prefix. A reset or accepted interrupt invalidates it, and an exception or missed
retirement discards the remainder. The real interpreter still accounts for
every clock, fetch side effect, cache touch, breakpoint and idle-loop check.

One Worker retains ownership of both CPUs' live state and the board throughout.
Guest RAM, cache, interrupts, DMA and device effects remain in their original
order. The speculative Worker can neither read nor write live guest memory.
The admission rule covers the existing relaxed scheduler's active slave with
a BIOS PC, including its cache-through alias. Exact timing, an inactive
slave and execution from writable memory use the ordinary interpreter. A BIOS
opcode which needs a device, operand, or unsupported control flow executes
serially. It can still incur the cost of an empty projection. The experiment
keeps the original 128-reference-clock slices.

The shared object is a single 64-KiB `WebAssembly.Memory` page. Only the
transport views share its `SharedArrayBuffer`. The Wasm instances own separate
linear memory. A single producer publishes the request before storing its
phase with `Atomics.store`. The Worker reads the phase before reading the
payload and publishes its output before setting the result phase. The
playback Worker copies the result before returning the mailbox to idle. Both
sides recheck the phase after waking. Only a dedicated Worker blocks, with a
50 ms collection timeout. Initialization failure, timeout or an invalid
result length retires the mailbox and falls back to local execution.

The candidate requires a secure context and cross-origin isolation for the
page and module Worker chain. The loopback harness served
`Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp` on its responses and confirmed
that Chrome could share WebAssembly memory with the nested Worker. The same
assets without those headers ran serially. The repository's Pages workflow
publishes a static artifact and supplies neither header. A deployment enabling
this experiment would need a host configured to serve them. Live Pages
was outside the measurement. [HTML Standard, cross-origin isolation](https://html.spec.whatwg.org/multipage/browsers.html#cross-origin-opener-policies),
[GitHub Pages workflow documentation](https://docs.github.com/en/pages/getting-started-with-github-pages/using-custom-workflows-with-github-pages).

## Measurement

Measured on 2026-12-03. Main was `8248825c460492e6cd24bc5d8a5d23f4e1e75d61` when the experiment began.
Both packages were made using `scripts/build-web.sh`, with the normal release,
SIMD, tail-call and branch-profile selection. The candidate was that revision
plus the reproduced patch. The host was a Mac16,5 with an Apple M4 Max
(16 CPU cores, 64 GiB), macOS 27.2.1 (26B131), running arm64 headless Chrome
158.0.8127.89 with Playwright 1.58.2 and Node 26.12.1. The build used rustup
Rust 1.100.0 (0ef1bc386), wasm-bindgen 0.2.129 and Binaryen 127.
Chrome selected the tail-call package. These are the frozen package SHA-256
digests.

| Artifact | Main | Candidate |
| --- | --- | --- |
| `saturn_rust_bg.wasm` | `12a0e04f41626bf63788fa86490271fe3c02b1b27743bbc892f71b98cde168e1` | `5740b948623f1c82e27520bda2c416685fb0e8ee41b1c4ca1bbeeb88e341b304` |
| `saturn_rust_compatible_bg.wasm` | `408e6eab7dab296d69bd927e67e05955f7217e552dd7e3d838e99d5793a29ee4` | `66e9144777d59b4a728e5411f72b13ba27e37e8b19dc832b6fb6a3f7f1f69fb0` |
| `saturn_rust.js` | `95bd08ef2216619a813120b6092fa255e00abd34afcc1ddd1fb2019f6f63bffd` | `60d53c940c4d57e4147da0a7308bc17df3f0c73451e69b02aa53a31a4c30bad0` |

The original, MIT-licensed [guest generator](../experiments/sh2-workers/make-guests.py)
reuses the human-authored division and sound/video fixture sources. Both CPUs
run a register division loop in the dual guests. The single guests omit SSHON.
The mixed guests add two visible VDP2 bitmaps, SCSP effects, audible PCM and
a continuously executing sound CPU. The test inputs are the same bytes within
each pair and leave controllers idle. No private firmware or game media was
used. Android and sustained real-game playback were untested.

Each comparison uses the order A1, B1, B2, A2 with A for main, B for the enabled
candidate. The same relaxed timing, guest clocks, isolation headers and
warmup apply to both. Each run warms up 24 fields and measures 120 fields
without build or test load. Production runs use a fresh Chrome process for
each sample, the unchanged player UI, the actual Video Worker, Canvas and
AudioWorklet. They measure two adjacent 60-field windows starting on the
presentation callback of field 24. The focused fixed-work runs use fresh
browser contexts in one Chrome process and advance eight fields per request
through the same playback and video Workers. They consume and count every PCM
packet with no real-time consumer pacing. Profile windows are excluded from
the paired results.

Separate Chrome CPU profiles of the baseline's relaxed Wasm run covered 30
fields after field 24, with Canvas and PCM draining. The CPU and mixed dual
guests recorded 398 and 535 samples over about 504 and 677 ms. Wasm leaf
frames accounted for 95.2% and 96.3% of sampled time. The same three Wasm
functions occupied the top leaf positions in each profile, together accounting
for 89.5% and 70.0%. The stripped production binary exposes function indices
in these profiles. They characterize where wall time goes without assigning
the samples to named Rust functions. The more detailed communication timings
below come from the actual Worker transport.

### Uncapped fixed work

Each trial advances 120 fields, renders every field through the video Worker
and drains all PCM at the host boundary. This isolates throughput from the
AudioWorklet's capacity. Aggregate rates divide total fields by total elapsed
time. Trial columns expose the observed repeat spread.

| Guest | A1 | B1 | B2 | A2 | Aggregate A → B (fields/s) | Change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CPU single | 127.28 | 97.73 | 95.56 | 119.76 | 123.41 → 96.63 | −21.7% |
| CPU dual | 61.32 | 18.71 | 18.58 | 62.29 | 61.80 → 18.64 | −69.8% |
| Mixed single | 104.94 | 85.89 | 87.47 | 103.81 | 104.37 → 86.67 | −17.0% |
| Mixed dual | 59.07 | 19.63 | 20.07 | 59.61 | 59.34 → 19.85 | −66.6% |

### Production player

This table gives the aggregate of two runs per build, with the individual
run ranges in parentheses. The stock BIOS AudioWorklet can slow playout when
the queue runs low. Its capacity still applies with field pacing switched
off, which is why the uncapped fixed-work comparison is reported above.

| Guest | Paced main | Paced candidate | Pacing off, main | Pacing off, candidate |
| --- | ---: | ---: | ---: | ---: |
| CPU single | 59.83 (59.83–59.84) | 59.82 (59.78–59.86) | 59.92 (59.92–59.92) | 59.92 (59.92–59.92) |
| CPU dual | 59.72 (59.70–59.75) | 16.41 (16.13–16.71) | 59.33 (57.84–60.89) | 17.00 (16.75–17.27) |
| Mixed single | 59.77 (59.76–59.77) | 59.88 (59.80–59.95) | 59.92 (59.92–59.92) | 60.57 (60.47–60.67) |
| Mixed dual | 58.09 (57.80–58.38) | 17.81 (17.68–17.93) | 55.20 (55.12–55.28) | 15.44 (15.08–15.83) |

The field latency is the interval between successive Canvas presentations.
Percentile ranges are the minimum and maximum of the four 60-field windows
for each build. Stalls count intervals of at least 50 ms out of 240 presented
fields. Each measured field was drawn, with its original PCM delivered.

| Paced guest | Main p50 / p95 / p99 (ms) | Candidate p50 / p95 / p99 (ms) | Stalls A → B |
| --- | --- | --- | ---: |
| CPU single | 16.5–16.8 / 17.9–18.2 / 18.5–19.1 | 16.6–16.8 / 17.5–18.2 / 18.2–19.3 | 0 → 0 |
| CPU dual | 16.2–16.8 / 18.0–20.6 / 21.2–22.1 | 58.6–62.7 / 62.5–69.6 / 63.6–78.6 | 0 → 240 |
| Mixed single | 16.5–16.9 / 18.1–18.5 / 18.7–21.5 | 16.4–16.8 / 18.0–18.8 / 19.2–20.3 | 0 → 0 |
| Mixed dual | 17.0–17.3 / 18.0–18.3 / 18.7–20.8 | 55.2–56.2 / 57.8–59.5 / 58.6–75.4 | 0 → 240 |

Stock paced playback recorded zero main underflow frames on all four guests.
The candidate had zero on both single guests, 20,992 on CPU dual and 896 on
mixed dual. Mixed dual rendered audible audio (peak 0.25) on both builds,
with 182,272 and 595,072 output frames over their respective windows. The
candidate's reported playout rate ended those windows at 0.25–0.38×, versus
0.96–1.00× on main. All these stock windows reported zero host queue drops.

A separate paced mixed-dual comparison forced the same AudioWorklet to consume
PCM at 1×, leaving audio enabled and every field on the normal UI path. Main
rendered 176,128 output frames without a reported underflow. The candidate
rendered 176,687 frames and underflowed on 425,425 more (about 71% of its output
interval). Host drops were zero. The individual main trials produced
59.94/60.07 fields/s and candidate trials 16.88/18.26. The worklet counts
output frames, including missing frames, and reports in 2,048-frame batches.
The stock stretch rate can therefore hide much of the normal-speed failure.

### Communication, contention and startup

The paced dual trials ran about 512,000 mailbox jobs per candidate launch,
including startup and warmup. The prototype applied about 62 million slave
ALU results per run. It published approximately 303 MB of requests and copied
1.05 GB of replies, with only 6.4–10.1% of replies ready when the master
finished its slice. Average collection was 7.4–9.2 μs per job, of which
5.8–7.1 μs was waiting. Collection includes the output copy and phase change.
These counters exclude Rust-side request packing, binding copies, the original
slave bus work and its retirement checks. The clean paired runs recorded zero
transport timeouts.

The production relaxed scheduler runs Sound on the playback Worker. Its
Video Worker was active on all presented comparisons. To exercise host-core
contention with actual Sound Worker execution as well, a controlled comparison
used a separate production Sound Worker that repeatedly advanced 524,288
reference clocks from the mixed guest's Sound state. It completed 321–330
jobs in mixed-single trials and 353–1,238 in mixed-dual trials. These counts
span different wall-clock durations. The measured Machine retained its own
Sound and video behavior.

| Pacing off, with Sound Worker pressure | Main (fields/s) | Candidate (fields/s) | Stalls A → B |
| --- | ---: | ---: | ---: |
| Mixed single | 59.92 (59.92–59.92) | 60.01 (59.94–60.09) | 0 → 0 |
| Mixed dual | 58.99 (58.52–59.47) | 16.82 (16.33–17.33) | 0 → 240 |

The Sound Worker pressure comparison reproduces the large dual-CPU loss.
Variation between experimental blocks leaves any smaller independent Sound
pressure penalty undetermined. A separate
exact-timing mixed guest activated the main player's own Sound Worker and
reported zero SH-2 transport jobs.

Both inactive-slave guests sent zero mailbox requests. In the uncapped
ablation, the candidate package with its added Worker disabled or enabled
measured 99.60/98.52 fields/s for CPU single and 86.44/87.19 for mixed single.
The inactive-slave loss also occurs without a running SH-2 helper, consistent
with a cost in the candidate's compiled serial path. The experiment did not
isolate the responsible code generation. Real-time pacing and the audio
queue hid this loss in the single-CPU player runs.

For the four primary paced workloads, fresh page readiness took 84.0–133.7 ms
on main and 98.4–116.3 ms on the candidate, with overlapping launch variation.
The extra Worker's own reported initialization took about 10–13 ms in those
runs. The Worker adds 1,900,544 bytes of private Wasm linear memory at startup
plus the 65,536-byte shared mailbox, including with an inactive slave. The
primary Wasm download grows by 39,206 bytes. These measurements describe
additional linear allocation and package size. Browser process RSS was
outside the measurement.

## Verification and decision

The [browser differential](../experiments/sh2-workers/verify.mjs) compares
each field's PCM, pixel hash, clock, CPU and Sound endpoints, and sixteen
words of shared WRAM. It compares the candidate with main in the same
timing mode. The active path passed CPU and mixed dual playback, including
two cold boots in the same worker. It also matched the existing original
dual-SH-2 interrupt/restart, dual polling, slave raster, and SH7604 DMA/reset
guests. The exact-mode comparisons passed dual SH-2, slave raster, SH7604 and
mixed single with zero projections. Original hardware oracles remain in their
exact timing mode.

Focused fallback checks passed with a dormant slave, real non-isolated
responses, forced shared-memory construction failure, a stalled Worker, an
oversized reply, and an altered reply opcode and value. The failed mailbox was
discarded, and the video, PCM and guest results matched the reference. The stale
opcode control also required zero applied ALU results. Isolated repeated
full-field runs exercised millions of successive request and result phase
transitions. The ownership proof covers one in-flight job and a trusted
same-origin Worker. It does not establish correctness for unrestricted
parallel SH-2 memory access.

The three native projection tests passed the literal retirement, port timing
and stale-prefix checks. All fifteen tests in the original `fast_playback`,
`dual_sh2`, `slave_raster`, `sh7604` and `dmac_bus` suites passed. Native and
Wasm all-feature Clippy and formatting passed. The final patch rebuilt both
production Wasm variants and their bindings byte for byte. The release LLVM
profile reported stale branch counters for some functions, which were discarded
by the compiler. The frozen build comparison includes that effect.

The inherited fixture registry passed on the unchanged shipping tree. Its
non-isolated AudioWorklet verifier also passed 300 original SCSP fields with
continuous 1× audio, zero underflow or dropped frames, and two maximum pending
fields.

The standalone playback Worker verifier on main uses an exact reference while
its production Worker starts in relaxed timing. After the verifier's
feature-enabled package was supplied, the original invocation stopped at
`Field time changed`. A scratch-only run selected exact timing for both sides.
It passed the original frame, PCM, in-flight reset and injected Sound-return
failure checks. The inherited verifier source remains in its original form.

The broader system-Chrome sweep on main hit timeouts in the UI/BIOS trace and
when opening the player before the mosaic scenario. Thirty-one scenario groups
passed, including slave raster, DMA, bus pipeline, fetch, interrupt entry and
reset. The complete shared shard passed all 32 groups on Playwright Chromium
145.0.7632.6. An isolated mosaic retry on that browser also timed out waiting
for the startup Ready status, before the mosaic guest ran. Full local browser
inventory coverage is incomplete. The focused experiment differential and
the 300-field audio check ran through their endpoints.

The reproducible loss in dual-CPU fixed work and normal playback is much
larger than the repeat spread. Normal-speed audio also loses continuity. The
candidate is rejected. The checkpoint preserves the experiment, not a
production feature flag or deployment change. Other parallel execution designs
with a lower synchronization rate are outside this experiment. Exact-head
hosted CI and review belong to the normal publication workflow. There are no
post-merge checks required for this Issue.

## Reproduce

From this checkpoint in a disposable worktree, use the toolchain above and
`npm ci`. Build main before applying the patch, then freeze both builds in
separate directories. The patch includes the experimental player and test
harness changes and is based on main named above.

```sh
mkdir -p target/sh2-baseline-tree target/sh2-baseline-pkg target/sh2-candidate-pkg
git archive 8248825 web | tar -x -C target/sh2-baseline-tree
sh scripts/build-web.sh
cp web/pkg/* target/sh2-baseline-pkg/
git apply --unidiff-zero experiments/sh2-workers/prototype.patch
sh scripts/build-web.sh
cp web/pkg/* target/sh2-candidate-pkg/
sh experiments/sh2-workers/compare.sh target/sh2-baseline-tree/web \
  target/sh2-baseline-pkg target/sh2-candidate-pkg target/sh2-results
BROWSER_CHANNEL=chrome node experiments/sh2-workers/verify.mjs \
  target/sh2-baseline-tree/web target/sh2-baseline-pkg target/sh2-candidate-pkg \
  target/sh2-results/guests
```

Append `--bench` to the last command for the uncapped fixed-work comparison
or `--ablate` for the inactive-slave controls. Use
`scripts/benchmark-runtime.mjs --fast --draw --skip 24 --frames 30 --runs 1`
with a generated dual ROM via `--bios`, baseline package via `--candidate`
and output path via `--profile` for the separate profiles. The prototype's
focused native check is `cargo test --locked --all-features --lib sh2_projection`.
