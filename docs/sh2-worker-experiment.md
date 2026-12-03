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
playback Worker copies the result before returning the mailbox to idle. A
delayed result notification can wake the collector for the next request.
The collector rechecks the phase after each wake and waits for at most the
remainder of its original 50 ms deadline. Only dedicated Workers block.
Initialization failure, timeout or an invalid result length retires the
mailbox and falls back to local execution.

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

Measured on 2026-12-03. The initial experiment used main at
`8248825c460492e6cd24bc5d8a5d23f4e1e75d61`. The paired comparisons below
were repeated after correcting the mailbox wait, against main at
`9a085a198d6098719f300f3bf1d057d7a8679ed2`. The intervening changes were
documentation and archived experiments. The production build inputs match.
Both packages were made using `scripts/build-web.sh`, with the normal release,
SIMD, tail-call and branch-profile selection. The candidate was the rerun
revision plus the updated reproduction patch. The host was a Mac16,5 with an
Apple M4 Max (16 CPU cores, 64 GiB) and macOS 27.2.1 (26B131). It ran arm64
headless Chrome 158.0.8127.89 with Playwright 1.58.2 and Node 26.12.1. The build used rustup
Rust 1.100.0 (0ef1bc386), wasm-bindgen 0.2.129 and Binaryen 127.
Chrome selected the tail-call package. These are the frozen package SHA-256
digests.

| Artifact | Main | Candidate |
| --- | --- | --- |
| `saturn_rust_bg.wasm` | `12a0e04f41626bf63788fa86490271fe3c02b1b27743bbc892f71b98cde168e1` | `5740b948623f1c82e27520bda2c416685fb0e8ee41b1c4ca1bbeeb88e341b304` |
| `saturn_rust_compatible_bg.wasm` | `408e6eab7dab296d69bd927e67e05955f7217e552dd7e3d838e99d5793a29ee4` | `66e9144777d59b4a728e5411f72b13ba27e37e8b19dc832b6fb6a3f7f1f69fb0` |
| `saturn_rust.js` | `95bd08ef2216619a813120b6092fa255e00abd34afcc1ddd1fb2019f6f63bffd` | `60d53c940c4d57e4147da0a7308bc17df3f0c73451e69b02aa53a31a4c30bad0` |

The Wasm packages and bindings reproduced the initial digests. The revised
candidate's `sh2-projection-client.js` SHA-256 is
`0e36ddafdfa52074f93ec8d7c7f6d568fa5164aea5fad0d44cdf96f5821baf2e`.
Its `playback-worker.js` SHA-256 is
`3d1e66cdb4d4e3b841203f226d730056d34257f5dc172daf42f337746fdb0d58`.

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
the paired results. Both comparisons sample the SH-2 transport on each
completed field. The steady dual-CPU guests require a ready transport, zero
timeouts and an increase in applied projections on every measured field.
The benchmark rejects trials that switch to serial during measurement.

Separate Chrome CPU profiles from the initial baseline's relaxed Wasm run
covered 30 fields after field 24, with Canvas and PCM draining. The CPU and
mixed dual guests recorded 398 and 535 samples over about 504 and 677 ms. Wasm leaf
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
| CPU single | 128.73 | 98.97 | 93.87 | 118.69 | 123.50 → 96.35 | −22.0% |
| CPU dual | 65.28 | 21.21 | 21.51 | 66.63 | 65.94 → 21.36 | −67.6% |
| Mixed single | 105.32 | 87.67 | 87.41 | 106.28 | 105.80 → 87.54 | −17.3% |
| Mixed dual | 60.33 | 20.81 | 20.61 | 58.95 | 59.63 → 20.71 | −65.3% |

### Production player

This table gives the aggregate of two runs per build, with the individual
run ranges in parentheses. The stock BIOS AudioWorklet can slow playout when
the queue runs low. Its capacity still applies with field pacing switched
off, which is why the uncapped fixed-work comparison is reported above.

| Guest | Paced main | Paced candidate | Pacing off, main | Pacing off, candidate |
| --- | ---: | ---: | ---: | ---: |
| CPU single | 59.84 (59.81–59.86) | 59.82 (59.80–59.85) | 59.92 (59.92–59.92) | 59.92 (59.92–59.92) |
| CPU dual | 59.82 (59.81–59.84) | 20.21 (19.94–20.49) | 62.25 (62.23–62.27) | 21.61 (21.51–21.70) |
| Mixed single | 59.82 (59.80–59.83) | 59.84 (59.83–59.85) | 59.92 (59.92–59.92) | 59.92 (59.92–59.92) |
| Mixed dual | 59.81 (59.80–59.82) | 19.97 (19.94–20.01) | 61.55 (61.51–61.60) | 19.36 (19.24–19.49) |

The field latency is the interval between successive Canvas presentations.
Percentile ranges are the minimum and maximum of the four 60-field windows
for each build. Stalls count intervals of at least 50 ms out of 240 presented
fields. Each measured field was drawn, with its original PCM delivered.

| Paced guest | Main p50 / p95 / p99 (ms) | Candidate p50 / p95 / p99 (ms) | Stalls A → B |
| --- | --- | --- | ---: |
| CPU single | 16.6–16.7 / 17.9–18.7 / 18.0–19.3 | 16.5–17.0 / 17.5–18.0 / 18.2–18.6 | 0 → 0 |
| CPU dual | 16.4–16.6 / 20.2–20.5 / 20.3–20.7 | 48.1–50.5 / 50.5–53.0 / 52.0–55.2 | 0 → 82 |
| Mixed single | 16.3–16.6 / 17.6–18.0 / 17.6–18.8 | 16.7–16.9 / 17.1–18.0 / 17.2–18.4 | 0 → 0 |
| Mixed dual | 16.1–16.2 / 18.3–21.0 / 21.0–21.4 | 50.0–50.1 / 51.2–51.5 / 51.6–52.9 | 0 → 139 |

Stock paced playback recorded zero underflow frames and zero host queue drops
on all four guests for both builds. Mixed dual rendered audible audio
(peak 0.25) on both builds, with 176,128 and 528,384 output frames over their
respective windows. The candidate's reported playout rate at the end of
each trial was 0.32–0.38×, versus 1.00× on main.

A separate paced mixed-dual comparison forced the same AudioWorklet to consume
PCM at 1×, leaving audio enabled and every field on the normal UI path. Main
rendered 176,128 output frames without a reported underflow. The candidate
rendered 176,912 frames and underflowed on 371,952 more (about 68% of its output
interval). Host drops were zero. The individual main trials produced
59.95/59.93 fields/s and candidate trials 19.23/19.35. The worklet reports
rendered and missing frames separately in 2,048-frame batches. Stock
time stretching hid the loss of continuity at normal speed.

### Communication, contention and startup

The paced dual trials ran about 512,000 mailbox jobs per candidate launch,
including startup and warmup. The prototype applied about 62 million slave
ALU results per run. It published approximately 303 MB of requests and copied
1.05 GB of replies, with only 1.2–4.6% of replies ready when the master
finished its slice. Average collection was 6.2–6.5 μs per job, of which
4.9–5.2 μs was waiting. Collection includes the output copy and phase change.
These counters exclude Rust-side request packing, binding copies, the original
slave bus work and its retirement checks. All 24 production and four fixed-work
candidate dual-CPU windows recorded zero transport timeouts and at least
424,198 applied projections per measured field.

The production relaxed scheduler runs Sound on the playback Worker. Its
Video Worker was active on all presented comparisons. To exercise host-core
contention with actual Sound Worker execution as well, a controlled comparison
used a separate production Sound Worker that repeatedly advanced 524,288
reference clocks from the mixed guest's Sound state. It completed 351–355
jobs in mixed-single trials and 360–985 in mixed-dual trials. These counts
span different wall-clock durations. The measured Machine retained its own
Sound and video behavior.

| Pacing off, with Sound Worker pressure | Main (fields/s) | Candidate (fields/s) | Stalls A → B |
| --- | ---: | ---: | ---: |
| Mixed single | 59.92 (59.92–59.92) | 59.92 (59.92–59.92) | 0 → 0 |
| Mixed dual | 61.34 (61.22–61.46) | 20.37 (19.98–20.77) | 0 → 47 |

The Sound Worker pressure comparison reproduces the large dual-CPU loss.
Variation between experimental blocks leaves any smaller independent Sound
pressure penalty undetermined. A separate
exact-timing mixed guest activated the main player's own Sound Worker and
reported zero SH-2 transport jobs.

Both inactive-slave guests sent zero mailbox requests. In the guarded
uncapped ablation rerun, the candidate package with its added Worker disabled
or enabled measured 101.70/98.94 fields/s for CPU single and 87.68/87.69 for
mixed single.
The inactive-slave loss also occurs without a running SH-2 helper, consistent
with a cost in the candidate's compiled serial path. The experiment did not
isolate the responsible code generation. Real-time pacing and the audio
queue hid this loss in the single-CPU player runs.

For the four primary paced workloads, fresh page readiness took 75.2–94.8 ms
on main and 87.1–110.4 ms on the candidate, with overlapping launch variation.
The extra Worker's own reported initialization took 8.6–10.4 ms in those
runs. The Worker adds 1,900,544 bytes of private Wasm linear memory at startup
plus the 65,536-byte shared mailbox, including with an inactive slave. The
primary Wasm download grows by 39,206 bytes. These measurements describe
additional linear allocation and package size. Browser process RSS was
outside the measurement.

### Video Worker timing

A follow-up compared helper off (A) and on (B) in the same frozen candidate
package on the same Chrome host. The mixed single and dual guests each ran
A1, B1, B2, A2 with 24 warmup fields and 120 uncapped fields per trial.
Each trial rendered every field through the Video Worker, replayed 120
chunks totaling 32,217,360 bytes and delivered 88,456 PCM frames. The
harness checked matching per-field video work, field clocks and guest
endpoints within each guest. The relaxed scheduler kept Sound on the
playback Worker for all trials. The enabled helper was ready with zero jobs
on the single-CPU guest and applied projections on every measured field on
the dual-CPU guest. No enabled trial timed out.

The harness times the sum of chunk replay and frame capture work per field
inside the Video Worker. For dispatch delay, it takes the longest time
from sending a chunk or field marker to the start of its handler in that
Worker. Dispatch delay includes message transfer, scheduling and time
behind earlier chunks. Each percentile is reported as the range across the
two trials per setting.

| Guest | Helper | Fields/s | Replay and capture p50 / p95 / p99 (ms) | Dispatch delay p50 / p95 / p99 (ms) |
| --- | --- | ---: | --- | --- |
| Mixed single | Off | 86.76–89.75 | 3.54–3.61 / 3.67–3.90 / 3.72–4.23 | 3.51–3.57 / 3.64–3.88 / 3.71–4.20 |
| Mixed single | On | 86.48–87.15 | 3.53–3.56 / 4.06–4.07 / 4.18–4.23 | 3.51–3.53 / 4.04 / 4.15–4.21 |
| Mixed dual | Off | 49.06–49.37 | 3.51–3.58 / 3.75–3.84 / 3.91–3.96 | 3.49–3.56 / 3.73–3.82 / 3.90–3.94 |
| Mixed dual | On | 20.02–20.06 | 3.72–3.73 / 4.16–4.23 / 4.31–4.33 | 3.69–3.71 / 4.11–4.21 / 4.28 |

The single-CPU medians differed by less than 0.1 ms and the p99 ranges
overlapped. Both dual-CPU trials with the helper enabled raised p95 video
timings by about 0.3–0.5 ms, while fixed work took about 30 ms longer per
field overall. The timing includes contention at the observed submission
cadence, which changed as the dual-CPU producer slowed down.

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

An adversarial browser test published the first reply and held its
notification until the second collection was blocked in `REQUEST`. The
helper waited for the collector to retry before sending the second reply.
The transport stayed ready, applied projections and matched the serial
reference across two boots. The original client failed the same test with
status `timeout`. A separate test stalled the helper after warmup. Both
benchmark guards rejected the run despite 18,132,727 applied projections.
The production guard located the failure at field 43.

The inactive-slave ablation requires the enabled helper to be ready with
zero jobs and timeouts and verifies that disabled trials expose no SH-2
transport. A forced shared-memory creation failure reported
`startup-failed` and was rejected by the enabled-trial guard.

Focused fallback checks passed with a dormant slave, real non-isolated
responses, forced shared-memory construction failure, a stalled Worker, an
oversized reply, and an altered reply opcode and value. The failed mailbox was
discarded, and the video, PCM and guest results matched the reference. The stale
opcode control also required zero applied ALU results. Isolated repeated
full-field runs exercised millions of successive request and result phase
transitions. The ownership proof covers one in-flight job and a trusted
same-origin Worker. It does not establish correctness for unrestricted
parallel SH-2 memory access.

The three native projection tests passed the real-fetch retirement,
unsupported-instruction and stale-prefix checks. All fifteen tests in the
original `fast_playback`, `dual_sh2`, `slave_raster`, `sh7604` and `dmac_bus`
suites passed. The initial experiment also passed native and Wasm all-feature
Clippy and formatting. The release LLVM profile reported stale branch
counters for some functions, which the compiler discarded. The frozen build
comparison includes that effect.

The inherited fixture registry passed on the shipping tree. In the initial
evaluation the non-isolated AudioWorklet verifier passed 300 original SCSP
fields with continuous 1× audio, zero underflow or dropped frames, and two
maximum pending fields.

The standalone playback Worker verifier on main uses an exact reference while
its production Worker starts in relaxed timing. After the verifier's
feature-enabled package was supplied, the original invocation stopped at
`Field time changed`. A scratch-only run selected exact timing for both sides.
It passed the original frame, PCM, in-flight reset and injected Sound-return
failure checks. The inherited verifier source remains in its original form.

The initial system-Chrome sweep on main hit timeouts in the UI/BIOS trace and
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
separate directories. Use the rerun baseline as recorded above and copy
`experiments/sh2-workers/` into that checkout for the patch and harness.

```sh
mkdir -p target/sh2-baseline-tree target/sh2-baseline-pkg target/sh2-candidate-pkg
git archive 9a085a1 web | tar -x -C target/sh2-baseline-tree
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
or `--ablate` for the inactive-slave controls. Append `--video` for the
same-package Video Worker timing comparison. Use
`scripts/benchmark-runtime.mjs --fast --draw --skip 24 --frames 30 --runs 1`
with a generated dual ROM via `--bios`, baseline package via `--candidate`
and output path via `--profile` for the separate profiles. The prototype's
focused native check is `cargo test --locked --all-features --lib sh2_projection`.
