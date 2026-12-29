# CI validation performance

## Test and CI principles

**Detect the required failures at the lightest appropriate layer, without
redundant execution.** Preserve required correctness, regressions and meaningful
integration coverage when redistributing checks.

1. **Prefer the lightest meaningful layer.** Use Rust unit/component tests for
   calculations, instruction branches and broad data combinations. Use native
   guest integration tests for CPU/device interactions, and Wasm/Chromium tests
   for boundaries requiring bindings, Canvas, AudioWorklet, Play/Debug controls
   or local-media privacy. Each test should catch a concrete defect rather than
   mirror the implementation. Retain original licensed fixtures and independent
   expected results.
2. **Choose combinations deliberately.** Cover distinct CPU/device, ISO/CUE,
   display and controller processing paths with representative cases. Do not
   automatically cross every media format, display mode, input state and browser
   path. Use exhaustive combinations where interactions require them; preserve
   required regressions and native/Wasm boundary coverage.
3. **Match validation to the change.** Use focused checks for fast feedback, then
   applicable complete regression validation before merge. Documentation needs
   Markdown, link/anchor, consistency and whitespace checks. UI changes need
   relevant browser checks; core/runtime changes need native tests, fixture
   reproducibility and affected Wasm/browser boundaries. CI/build changes need
   affected builds plus runner failure-propagation, coverage and artifact-gate
   checks. Use the commands in [setup](setup.md) and preserve the
   [workflow](../.github/workflows/pages.yml)'s mandatory `build` barrier over
   native, Wasm and both browser shards; focused runs do not replace it. The
   workflow currently runs on all PRs to `main`, including documentation changes.
   Serial/raw comparisons and performance probes are optional diagnostics unless
   the Issue requires them. Main-only Pages publication follows validation and
   reuses its tested artifact; record genuinely required post-merge verification
   separately, as in the [development flow](development-flow.md#1-start-with-an-issue).
4. **Reuse work and avoid duplicate execution.** Reuse builds, generated fixtures
   and downloads with keys covering relevant versions/inputs and platform, while
   keeping mutable state isolated. Preserve the single immutable `web-build` and
   exact-version bindgen cache checks. Use separate checkouts when fixture checks
   and web generation would race. Avoid equivalent push/PR validation for the
   same revision when designing triggers; current main publication remains
   necessary. Preserve superseded-PR cancellation and serialized main deployment
   ordering. Parallelize independent work only with measured elapsed, CPU/runner
   and memory costs; more workers are not automatically faster or cheaper.
5. **Review value and cost together.** State the additional defect a new or
   expanded test detects, whether existing coverage supplies that assurance, and
   its execution and maintenance cost. Watch repeated compiler/browser/context
   setup, large media, long guest-clock loops and Cartesian-product growth.
   Remove redundant execution while retaining meaningful assertions and required
   coverage.
6. **Maintain an execution-time budget.** Use the existing Issue #61 normal-CI
   target of under 10 minutes (8 minutes or less as a stretch target) for
   investigation, not a new merge gate or timeout. The
   [hosted record](#executed-hosted-acceptance) measured 475 s and 1,122 s on the
   same historical revision; neither guarantees today's larger suite latency.
   Re-establish a comparable current-suite baseline during performance work and
   monitor growth using existing stage/group/harness timings. Separate elapsed
   feedback time, summed runner time or measured CPU time, and queue delay;
   report queue delay separately when measured, without inferring CPU use from
   job intervals. Investigate target overruns and duplication without weakening
   required tests or assertions.

Review question:

> Does this change provide sufficient confidence with the lightest appropriate validation, without redundant execution?

Changes to triggers, selection, caches, timeouts, worker counts or tests require
separately scoped implementation and applicable validation. These principles add
no benchmark, hardware, human-approval or post-merge gate.

## Issue #107 execution cost and shard balance

Issue #107 finalized **74 groups: 32 shared / 42 scenarios** from the 31/43
baseline assignment. See [setup](setup.md#automated-browser-smoke-test) for the current
browser test command and inventory.
The [validation record](validation-issue-107.md) and
[per-group measurements](ci-performance-issue-107.json) distinguish work reduction,
scheduling and the exact-final-head hosted PR gate. After the failed runs below,
the implementation passed hosted run 42176210930 on published head `6ce1492`;
see the completion measurements at the end of this section.

Main run [42160464316](https://github.com/takahirox/saturn-rust/actions/runs/42160464316)
passed shared in 784.438 s but terminated scenarios at the unchanged 1,200 s
limit during MVOL, before large media. This is timeout evidence, not an identified
assertion regression. The earlier passing PR took 813.726/1,053.664 s, with large
per-group hosted variation. Shared had observed capacity for independent CHD and
CD streaming (132.134 + 48.175 s in main); both now run in fresh contexts after
the original ordered UI trace and hardware-boundary module.

Separately, CD runtime and firmware discovery no longer replay redundant native
chunk/inspection combinations in the browser. The existing native tests retain
their full matrices. Wasm retains every layout and negative control, representative
tiny/odd/bulk chunks, passive reads, exact fixed-clock snapshots and production
Canvas checks. This removes 22.4 million duplicate emulated steps without changing
any surviving guest's clock budget, expected result, hardware boundary or assertion.
CHD codecs, all video/field combinations, repeated cold boots and MVOL/AudioWorklet
cases remain. The 74-group registry, serial/targeted commands, two-worker cap,
timeouts, failure/cancellation semantics and revision/artifact/publication gates
are unchanged. See the record for measured results and outstanding hosted evidence;
local timing is not a hosted CI pass.

On the same local Chrome/Wasm build, complete-suite elapsed fell from 511.427 to
453.747 s (**11.28%**), while summed browser worker elapsed fell from 894.995 to
870.209 s (**2.77%**). CD runtime/discovery alone saved 30.630 s; other variation
offset part of that saving. The new workers took 452.488/417.721 s. These are
single local samples, not hosted headroom or measured CPU/billed runner savings.

Hosted PR run [42169608017](https://github.com/takahirox/saturn-rust/actions/runs/42169608017)
on reviewed head `98b5a3f` subsequently timed out shared at 1,199.575 s during
CD streaming, after CHD passed. Scenarios passed all 41 groups in 1,123.675 s,
including MVOL and large media, leaving only 76.325 s (6.36%) to the limit.
Only 73/74 groups completed successfully. Summed worker elapsed was 2,323.250 s
**incomplete**, while summed browser runner intervals were 2,405 s. These results
do not establish adequate headroom or a total hosted-work saving. The aggregate
verifier rejects the missing shared success report. Further optimization and a
passed exact-head hosted workflow remain required; keep #107 open and PR #108
draft. See the [hosted follow-up](validation-issue-107.md#hosted-review-follow-up-timeout-remains)
for costly-group measurements and the remaining acceptance limits.

The next published-head run,
[42172508446](https://github.com/takahirox/saturn-rust/actions/runs/42172508446),
also failed shared during streaming (1,199.595 s); scenarios passed in 1,116.208 s.
Native and Wasm passed; aggregate `build` failed. The review fix therefore removes
additional duplicate SMPC chunk/inspection and audio/video cold-boot replays,
with the complete matrices independently retained in native tests. Every distinct
browser input, negative control and expectation remains; representative cold
boots, both fields, full Canvas images and all five MVOL AudioWorklet checks stay.
This removes 30.4 million fixed-horizon SMPC steps and 112 duplicate frame
advances, without shortening any retained guest run. The assignment stays 33/41.

Fresh sequential pinned-Chromium samples using the same production Wasm passed
all 74 groups before and after this fix. Workers fell from 486.632/448.096 s to
383.251/365.478 s; summed worker elapsed fell **19.90%** (934.728 → 748.729 s),
separately from suite elapsed's **21.23%** reduction (486.923 → 383.538 s).
Changed groups account for 170.248 s of the observed 185.999 s worker saving;
variation in unchanged groups accounts for the remainder. These are local wall
times, not hosted headroom, CPU or billed runner savings. A bounded LTO build
trial showed no consistent useful speedup and was reverted. See the
[review-fix evidence](validation-issue-107.md#second-hosted-result-and-review-fix)
for retained coverage, commands and timings.

Hosted run [42176210930](https://github.com/takahirox/saturn-rust/actions/runs/42176210930)
on published head `6ce1492` passed native (1,193 tests), Wasm, all 13 runner
regressions, **33/33 shared and 41/41 scenario groups**, and aggregate `build`.
Shared/scenarios took **1,058.177/986.645 s**, leaving **141.823/213.355 s**
(11.82%/17.78%) below the unchanged 1,200 s limit. Independent downloaded-report
verification confirmed all 74 groups, including MVOL/large media, the merge
revision and exact tested-site digest. This establishes observed hosted headroom
for the implementation; one sample does not establish a variance bound.

Summed complete browser worker elapsed was **2,044.822 s**, separately from
**2,141 s** summed browser runner intervals and **1,178 s** workflow elapsed.
The previous 2,315.803 s worker sum was incomplete, and the original complete
PR baseline was 1,867.390 s; those hosted samples do not establish a total-work
saving. The controlled local comparison and removed operations above supply
that evidence. See [hosted completion](validation-issue-107.md#hosted-completion-of-review-fix)
for group timings, artifact verification and commands. The sub-ten-minute goal
remains unmet. This evidence-only checkpoint creates a new revision: keep #107
open and #108 draft with `Related to #107` until normal required CI passes on
the final published head. No workload or workflow changes were needed here.

## Issue #93 shard rebalance

The expanded scenario shard in [run 41378197649](https://github.com/takahirox/saturn-rust/actions/runs/41378197649)
hit its unchanged 1,200-second worker limit during `scspMvol`, before
`largeMedia`. The shared shard passed all 30 groups in 516.087 seconds.
`cdRuntime` and `externalDiscovery` alone passed in 214.346 and 183.158 seconds.
Their combined 397.504 seconds motivated moving these two independent modules
after the shared UI trace, closing that trace's context first and preserving a
fresh context for each module. This redistributes existing work across the same
two workers: 32 shared groups and 41 scenario groups, with all 73 groups retained.
The original serial order and individual module commands remain available.
No guest clock budget, assertion, timeout, retry or artifact/publication gate
changes. The inherited timings motivate the split; they do not establish revised
hosted runtimes. See [the validation record](validation-issue-93.md#ci-shard-timeout-correction)
for checks of this correction and the remaining publication gate.

## Issue #103 shard rebalance

The scenario shard in [run 42002816210](https://github.com/takahirox/saturn-rust/actions/runs/42002816210)
hit its unchanged 1,200-second worker limit during `scspMvol`, reporting 41/42
groups before `largeMedia`. The shared shard passed 32 groups in **682.283 s**.
The expanded `hardwareBoundaries` group passed in **276.543 s** in scenarios.
Moving that independent module after the shared trace distributes the existing
work across the same two workers: **33 shared and 41 scenarios, 74 total**.
The historical shared time plus the moved group is 958.826 s; that is scheduling
motivation, not a revised hosted measurement. Each module still owns a fresh
context, and serial execution retains its original order. All guest/chunk/Debug
combinations, assertions, clock budgets, failure timeouts, runner concurrency and
coverage/revision/artifact gates are retained. The runner regression also rejects
reports using the superseded 32/42 assignment. See
[executed validation](validation-issue-103.md#review-follow-up-complete-browser-scheduling)
for the complete rerun and its limits.

## Issue #61 performance record

The timing measurements below are the historical Issue #61 inventory. The
current registry has 74 browser groups and 105 fixture/media builders, retaining
the required suite coverage and publication gates. See
[Issue #107 validation](validation-issue-107.md) for the current executed checks;
the older counts and measurements below describe their historical checkpoints.


This continuation preserves PR #60's lossless bulk transport, independent native
validation, all 64 browser groups, 988 Rust tests, 90 fixture builders and all
three original licensed discs. It changes orchestration, test compilation and timing/reporting;
no emulator, guest, fixture, clock budget, expected result, runtime web asset
or lockfile changes. The native test compiler moves from optimization level 1
to 3 with debug assertions and overflow checks still explicitly enabled.
Related to #17; hardware completion remains tracked there. The published
implementation head `bdc76623a1fd88649b4b9d4755aba5ce95cee062` has passed
the complete PR workflow. Hosted timing evidence is recorded below. Keep #61
open until the final updated PR head passes its pre-merge checks.

## Current compact-transport diagnosis

Read-only inspection of the successful, complete [main run 40484306388](https://github.com/takahirox/saturn-rust/actions/runs/40484306388)
confirmed revision `7b4a60a35ca4934c2246fa3128c31e2da60a78f5` and the actual
09:54:03–10:10:10 UTC workflow interval on 2026-10-27. This is the **post-#60**
baseline, not the earlier raw-transport baseline below.

| Executed hosted stage | Seconds |
| --- | ---: |
| Entire workflow, including publication | 967 |
| Native job | 527 |
| Native check step | 506 |
| Native test command, including compilation | 497.670 |
| Sum of native harness durations (92 harnesses, 988 passed) | 459.800 |
| Build/browser job | 939 |
| Build client step, including tool installation | 129 |
| Pinned bindgen installation | 104.479 |
| Wasm build / Wasm Clippy | 12.910 / 11.581 |
| Browser validation step, including setup/regressions | 791 |
| npm / Chromium installation / runner regressions | 3.426 / 33.993 / 12.108 |
| Complete 64-group browser command | 740.913 |

Within that browser run, evaluate wall time was 682.261 s and in-browser callback
time 649.617 s. Polling took 12.634 s, page navigation 0.397 s and instrumented
assertion methods 2.494 s. On the instrumented integration page alone,
`run_steps` consumed 445.655 s (34,676 calls), and frame advancement 82.450 s
(484 calls); resets, media mounts, pixel/PCM reads were small. These inclusive
counters overlap and exclude guest work on other pages: **do not add them as
independent phases**. Guest execution now dominates the critical path. Browser
launch, protocol overhead, publication and fixture checking are not its main
cost. Complete per-group and per-Rust-binary timings are retained in the
[machine-readable evidence](ci-performance-results.json).

The slowest hosted browser groups were SCSP MVOL (105.488 s), display modes
(96.693 s), HLE player (66.796 s), high-resolution rotation (60.360 s), Star
Collector/UI backup (49.338 s), Prism Courier (47.753 s) and HLE dual CPU
(39.604 s). Native display modes (66.510 s), MVOL (64.750 s), HLE dual CPU
(46.780 s), HLE player (42.590 s) and Prism Courier (34.830 s) dominate the
native workload. The preceding [PR run 40482246109](https://github.com/takahirox/saturn-rust/actions/runs/40482246109)
also passed: 902 s overall, 606 s native job, 587 s native check step and 773 s
browser validation. This observed native variance is another reason to measure
that path rather than assuming browser sharding alone guarantees <10 minutes.
The public run logs contain no per-process CPU/RSS samples;
local resource measurements below must not be represented as hosted measurements.

## Implemented split and publication barrier

The existing runner already separates 34 scenario modules from the shared UI
trace. Their hosted group times total **364.183 s**; the other 30 groups total
**376.077 s**. These are group partitions of one executed run, **not measured
parallel runtimes**. They motivate two balanced shards without moving or
concurrently invoking callbacks against the original shared page.

- `shared` retains the complete original UI/media/input/backup/game trace in its
  original order. It skips only the explicitly registered scenario calls.
- `scenarios` invokes every registered module, with a fresh context/page/emulator
  per module. It opens Debug/settings/BIOS mode before fixture execution, retains
  all authored resets and mutations, and closes the context before the next.
  Large-media tests retain their original private contexts and standard-size
  inputs. No two callbacks use the same page concurrently.
- The default full command launches those two independent Node/Chromium/server
  process trees and verifies the combined inventory. `--serial` ran all 65 then-current groups
  in the original single-process order. Individual modules and either shard have
  deterministic reproduction commands; dependent UI groups remain together.
- `wasm` uploads one immutable `web-build`. Each CI browser job downloads it,
  validates its allowlist and runs its shard. A report is written only on complete
  success after cleanup and an unchanged-artifact check. It contains the Git SHA,
  every group status and a SHA-256 over every file path, length and byte. This hash
  binds the artifact; it **does not replace any pixel/PCM/data assertion**.
- The retained required `build` status waits for native, Wasm and **both**
  browser jobs. Its `always()` first step explicitly fails on any failed,
  skipped or cancelled dependency, preventing a skipped final gate from looking
  like a green required check. It then checks the exact two reports,
  original-to-shard group coverage, successful statuses, revision and tested-content digest against the downloaded artifact.
  Missing, cancelled or failed required jobs cannot pass this barrier.
  Publication jobs retain their default-success dependency gates and have no
  `always()` override. Main-only `site` waits for all validation and publishes that
  same immutable artifact. Current-main protection, serialized main publication,
  superseded-PR cancellation and PR deployment restrictions remain intact.

The matrix is capped at two browser jobs, one Chromium per job. Native can
continue concurrently on its own runner, for at most three validation runners
per revision. Locally the complete command caps itself at two browser process
trees even on larger machines. No retry, ignored rejection, hidden skip or hard
performance threshold was added. Each compact-transport worker has a 20-minute
failure timeout (60 minutes for the slower raw fallback); signals and timeouts terminate its process group and fail the supervisor.
`BROWSER_GROUP_START` identifies an active group before a crash/timeout, and
per-group/per-shard durations and failure status remain in logs.

The pinned bindgen CLI now has one exact-version, OS/architecture/Ubuntu-specific
cache entry, with no fallback keys. The existing build script still checks its
exact version on every build and fails on a missing or invalid executable. A
cold cache runs the same locked install; no test/build/check is conditional on
the cache. The actual baseline spent 104.479 s compiling this unchanged tool.
The first hosted attempt missed the cache and spent 60.128 s installing the
CLI; its complete repeat restored that exact cache in a two-second Actions step.
These two observations do not establish a long-term cache hit rate.

## Executed local comparison

The local host is Apple M4 Max / 16 logical CPUs / 64 GiB, macOS arm64,
Node 24.12.0, Playwright 1.58.2 / Chromium 145.0.7632.6, stable Rust 1.99.0 and
wasm-bindgen 0.2.129. Both serial and sharded runs use the same compact-transport
Wasm build and complete original workload. After exploratory runs finished,
`scripts/measure-browser.py` alternates full serial and full sharded runs, with
no other native/browser guest-execution validation workloads scheduled alongside them. It retains raw logs,
executed wall time, child user/system CPU and sampled process-tree RSS.
Sampling uses `ps` every 0.5 s, may miss short memory peaks, counts shared mappings
more than once, and includes small sampling overhead in child CPU figures.
This host was not reserved from unrelated system activity.

| Complete browser comparison | Serial | Two isolated shards |
| --- | ---: | ---: |
| Run 1 | 277.862 s | 145.847 s |
| Run 2 | 278.578 s | 144.403 s |
| Run 3 | 281.154 s | 145.684 s |
| **Median** | **278.578 s** | **145.684 s** |

Full-suite median wall time fell **47.70% (1.91×)**. Every invocation passed
all 64 original groups. The slowest parallel run (145.847 s) was still 47.51%
faster than the fastest serial run (277.862 s). Shared-shard medians were
141.477 s; scenario-shard medians were 144.623 s, demonstrating the measured
partition remains balanced after initialization/isolation overhead.

Median aggregate child CPU was 300.741 s serial versus 306.184 s sharded
(+1.81%), while elapsed time nearly halved. Sampled total process-tree peak RSS
ranged 1.912–1.970 GiB serial and 1.885–2.638 GiB sharded. These are local summed
RSS samples, not a hosted memory reservation or an exclusive-memory measure.
The modest aggregate CPU increase is consistent with retained guest work plus
fresh-context overhead, rather than shortened emulated clocks. Hosted job-minute
cost also includes duplicated browser provisioning and additional handoffs.

An initial original-runner baseline also passed all 64 groups in 280.991 s;
it overlapped a native baseline and a scenario probe, so it is excluded from the
controlled medians. The native baseline passed 988 tests with zero failures or
ignored tests across 92 harnesses (189.710 s harness sum, 234.713 s command wall,
9.280 s compilation). An initial scenario probe exposed a coverage-accounting
bug: restoring a setup timer incorrectly added a 35th group. The complete
inventory check rejected it. Setup restoration was fixed before the comparisons;
the failing probe is not counted as a performance success.

A second optimization raises the native test compiler from level 1 to **3**,
retaining `debug-assertions = true` and `overflow-checks = true`. It changes no
hardware code or expected data. In concurrent complete-validation runs using
cold independent Cargo targets, both profiles passed all 988 tests:

| Executed native measurement | Level 1 | Level 3 |
| --- | ---: | ---: |
| Test compilation | 8.900 s | 11.760 s |
| Sum of 92 harness durations | 190.600 s | 159.630 s |
| Entire `cargo test --locked` command | 235.235 s | 207.192 s |
| Native path, all fixtures/build/fmt/tests/Clippy | 243.633 s | 215.328 s |
| Concurrent native + sharded browser validation | 244.140 s | 215.838 s |

The 2.860-second compile increase is outweighed by reduced test execution.
Display modes fell 29.440→24.280 s, HLE dual CPU 19.120→16.040 s and MVOL
28.230→23.860 s. The complete native path improved 11.62%; a separate level-3
native path also passed in 212.733 s. The latter's browser build failed (see
below), so it is **not** a successful end-to-end pipeline result.

A matched **executed complete-validation control** then used the final
application/fixture sources and identical timing/regression tooling, with
`CARGO_PROFILE_TEST_OPT_LEVEL=1` and full-browser `--serial` to reproduce the
original execution settings. Both it and the optimized run used independent
source directories and cold Cargo targets:

| Executed concurrent full-validation path | Original settings | Optimized settings |
| --- | ---: | ---: |
| Native (all mandatory commands) | 241.663 s | 215.328 s |
| Web build + Wasm Clippy + runner tests + all browser groups | 303.533 s | 174.993 s |
| **Actual end-to-end local wall time** | **304.044 s** | **215.838 s** |

The complete local critical path improved **29.01% (1.41×)**. Both runs passed
all 988 native tests, 90 fixture builders and 64 browser groups. These are
executed concurrent runs, not sums of isolated stage medians. The optimized
browser path is now shorter than native; native remains the local critical
path. The profile/serial flags, exact commands and all stage times are saved
with the measurements. This controlled local comparison is not a new GitHub
Actions measurement or a prediction that hosted runners share its timings.

All pipeline measurements exclude tool provisioning, checkout, GitHub queueing,
artifact transfers and publication. Native and browser commands ran concurrently
with separate cold Cargo targets; the final control/optimized runs also use
independent source directories, as CI does. Exact commands, stage durations,
per-binary/group timings and sampled memory are retained in `issue61` in the
measurement JSON. The timed pipelines used the same eleven runner regressions;
the final additional build-path regression brings the final tree to **twelve**,
all passing in a separate full runner invocation (11.978 s). Timing figures are
not adjusted or extrapolated to include that later regression. Final review also
retained the existing `build` check as the explicit dependency/status barrier;
its success/failure/cancellation/skip guards and workflow naming were verified by
the final regression run after the timing runs. The nominal dependency graph and
guest execution schedule are unchanged by that final gate correction.

Two failed exploratory pipeline attempts are recorded and excluded from
successful timings. First, simultaneous fixture verification and web generation
in one source directory raced a Prism Courier ISO rewrite. Separate source
checkouts remove the race. Next, isolation exposed that `build-web.sh` used
`CARGO_TARGET_DIR` for Cargo but hardcoded the default `target/` for bindgen.
The helper now reads bindgen's input from the same configured directory. A
regression supplies a deliberately stale default artifact, a fresh custom target
with spaces and a stale CLI version, checking correct selection and rejection.
The earlier level-1 compiled/default Wasm files were independently byte-identical
(SHA-256 `7874e3a9b5f8ea06df32642c3fe58dbc7f34a67aa5d05f1d9552c4c2264ba979`), so
that earlier timing did not change the executed binary. The final complete run
uses the corrected path and freshly generated bindings. Initial local setup
also selected Homebrew Cargo without rustup's Wasm target; selecting the stable
rustup compiler/Cargo pair corrected that before comparison runs.

## Coverage, result parity and regressions

The unchanged [original inventory](../scripts/browser-groups.json) and the
[complete original-to-shard mapping](../scripts/browser-shards.json) enumerate
all 64 groups exactly once. Executable regressions compare the module-call
registry and shard manifest and reject duplicate, missing or unknown groups.
The source audit preserves **all 3,417 original nonblank runner lines in order**,
normalizing only timing setup, the conditional module dispatch and the final
status log. All **598 original direct assertion sites** remain (599 now, adding
fresh-page error checking). Every scenario module, all 90 registered fixture
commands/arguments, native tests, production code and runtime asset sources are
byte-identical to the checked revision. Only Cargo test optimization changes;
debug assertions and overflow checks remain on. The evidence records source hashes.

Repeated full serial and isolated/sharded runs execute the same authored expected
register/clock/IRQ/DMA/exception, Canvas and PCM assertions, including every
operand mutation, omitted-operation negative control, repeated boot, privacy,
reset/error, game and real AudioWorklet check. A new real-Wasm regression also
compares **all returned data** from the original video-write guest (six runs,
both CPUs' DMAC/FRT records and every returned Canvas/framebuffer pixel), then
compares every sound sample, peripheral clock, retired instruction/register,
exception and guest record across ten 10,000-step sound trace checkpoints in a
previously used shared context versus fresh contexts. No sampled/hash substitute
is used for these comparisons. Native emulator source is unchanged; both compiler
profiles pass all 988 tests against the same original clock/state/PCM/pixel oracles with no ignored tests.

Runner regressions deliberately mutate a real VDP2 guest result and require both
the shard and supervising command to fail, remove a stale success report, and
print the failed group. Additional tests cover rejected promises, crashed workers,
timeouts, corrupted real Wasm assets, missing/duplicate/failed groups/shards,
stale revisions/digests, the real aggregate CLI and publication dependencies.
The actual retained-status shell guard is executed against success and every
failure/cancelled/skipped result for each of its three dependencies.
The original full-command injected assertion failure and raw/compact bulk-array
parity/security tests remain.

## Final verification and remaining acceptance

All mandatory final-source checks passed:

- `cargo fmt --check`, `cargo build --locked`, and `cargo test --locked`
  (**988 passed, zero failed/ignored**, 92 harnesses including docs).
- `cargo clippy --locked --all-targets -- -D warnings` and
  `cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings`.
- All 90 commands in `sh scripts/check-fixtures.sh`.
- `sh scripts/build-web.sh` with the pinned CLI and corrected custom-target path.
- Complete `npm run test:browser` (all 64 groups), three controlled full serial
  and three controlled full sharded runs, plus the complete validation pipelines.
- `node --test scripts/ci-runner.test.mjs`: **12 passed, zero failed/skipped**.
- Actionlint 1.7.12, JavaScript syntax, source/fixture parity and Git whitespace
  checks. No emulator, guest, native test, lockfile or public asset source diff.

The performance commands and fallback are documented in [setup](setup.md#github-pages).
To reproduce the native-profile control without changing the checked source,
use `CARGO_PROFILE_TEST_OPT_LEVEL=1 python3 scripts/ci-time.py native-tests cargo test --locked`;
unset the override for the committed level-3 profile. Use separate source
checkouts for concurrent complete native/web paths and separate empty Cargo
target directories for cold compile comparisons.

## Executed hosted acceptance

[PR #62 run 40505628711, attempt 1](https://github.com/takahirox/saturn-rust/actions/runs/40505628711/attempts/1)
completed successfully at implementation head
`bdc76623a1fd88649b4b9d4755aba5ce95cee062`. Native, Wasm, both browser
shards and the aggregate `build` gate passed; main-only `site` and `deploy`
were correctly skipped. All 988 Rust tests passed with zero failed/ignored
across 92 harnesses, all 90 registered fixture commands succeeded, all 64 browser
groups passed (30 shared + 34 scenarios), and all 12 runner regressions passed
with zero failed/skipped. The aggregate log verifies both reports against the
revision and exact downloaded artifact. The intentionally failing asset/assertion
probes in regression logs are expected negative controls, not skipped workload.

Attempt 1 ran from **12:40:31 to 12:59:13 UTC**, or **1,122 s (18m42s)**.
This is **16.03% slower** than the 967-second main baseline, which includes
publication; comparing only validation, the baseline finished its required
jobs at 941 s and attempt 1 at 1,122 s (**19.23% slower**). The preceding PR
baseline was 902 s overall. Do not remove setup time to claim a faster full run.

The shared runner's `chromium-install` command took **694.143 s**, versus
21.998 s on its scenarios sibling and 33.993 s on the historical main baseline.
APT's timestamped log records `Fetched 25.6 MB in 11min 12s (38.1 kB/s)` from
`azure.archive.ubuntu.com`, including a delayed `xfonts-cyrillic` transfer.
Guest execution was not active during this delay. The required tests eventually
ran and passed; no retry policy, package/test omission or timeout relaxation was
introduced. The complete attempt consumed **1,884 job-seconds (31.40 runner-minutes)**,
versus 1,485 s (24.75 runner-minutes) for the main baseline, including its
publication jobs, and 1,504 s (25.07 runner-minutes) for the preceding PR.
These are sums of **executed job intervals**, not an elapsed workflow estimate
or a bill. The public repository timing API reports zero billable milliseconds;
no monetary charge or CPU/RSS measurement is inferred from it.

[Attempt 2](https://github.com/takahirox/saturn-rust/actions/runs/40505628711/attempts/2)
was a deliberately requested **complete workflow repeat**, not a failed-job
retry or a new source revision. All the same mandatory checks and the aggregate
artifact gate passed again; publication remained skipped. The actual workflow
interval was **13:00:22–13:08:17 UTC: 475 s (7m55s)**, including setup,
scheduling and artifact handoffs. This meets both the <10-minute target and the
<=8-minute stretch target **for this attempt**. It is **50.88% faster** than the
publication-inclusive main baseline, **49.52% faster** than that baseline's
941-second validation interval, and **47.34% faster** than the preceding
902-second PR workflow. These are executed intervals, not projected stage sums.

| Executed hosted measure | Main baseline | Attempt 1 | Attempt 2 |
| --- | ---: | ---: | ---: |
| Full workflow (publication only on main) | 967 s | 1,122 s | 475 s |
| Validation completion from workflow start | 941 s | 1,122 s | 475 s |
| Native job | 527 s | 371 s | 320 s |
| Native tests, including compilation | 497.670 s | 348.065 s | 294.324 s |
| Native test compilation | 37.540 s | 39.320 s | 39.270 s |
| Wasm preparation job | part of old build job | 92 s | 47 s |
| Bindgen cold installation / warm restore | 104.479 s install | 60.128 s install | 2 s restore step |
| Wasm build | 12.910 s | 7.978 s | 25.031 s |
| Wasm Clippy | 11.581 s | 6.274 s | 9.612 s |
| Chromium installation, shared / scenarios | 33.993 s, single runner | 694.143 / 21.998 s | 22.266 / 23.238 s |
| Runner regressions | 12.108 s | 18.423 s | 18.623 s |
| Full serial browser command | 740.913 s | two shards below | two shards below |
| Shared browser command (30 groups) | part of serial | 282.263 s | 296.105 s |
| Scenarios browser command (34 groups) | part of serial | 364.489 s | 369.302 s |
| Aggregate build gate job | in old build job | 10 s | 10 s |
| Executed job-seconds / runner-minutes | 1,485 / 24.75 | 1,884 / 31.40 | 1,128 / 18.80 |

Attempt 2 used **24.04% fewer runner-seconds** than the full main baseline and
**25.00% fewer** than the preceding PR. Job intervals are summed only for this
resource-use comparison; they are not the workflow wall time. The CLI cache was
warm in attempt 2, and cold in attempt 1. Installation and runner-image variance
also affect the totals: do not attribute the entire observed speedup to sharding
or subtract an installation duration to invent an executed cold-cache result.
Both hosted attempts used Rust 1.99.1, Playwright 1.58.2 and Chromium
145.0.7632.6 on Ubuntu 24.04.5 x86_64. Browser Node/npm were 24.21.0/11.19.0,
versus 24.22.1/11.19.1 on the main baseline. Hosted image versions varied between
`20261012.334.1` and `20261025.353.1`; exact job/step timestamps, per-native-binary
and per-browser-group records are in `issue61.hosted_after` and
`issue61.hosted_after_repeat` in the measurement JSON.

On the repeat, the actual critical path was Wasm preparation → scenarios
setup/guest execution → aggregate gate. Native finished at 13:05:48, before
scenarios at 13:08:03. SCSP MVOL (107.028 s), high-resolution rotation (59.288 s)
and HLE dual CPU (39.365 s) dominated scenarios; display modes (75.673 s) and
HLE player (53.066 s) led the shared shard. The two scenario command times
were close (364.489/369.302 s), while setup dominated the slow first attempt.
Two successful hosted attempts, three controlled local browser pairs and the
local full-validation comparison establish a material implemented improvement;
they **do not guarantee** every hosted run finishes under ten minutes. In
particular, the first attempt missed that target. Package-mirror delivery,
guest execution and scheduling/handoffs remain measurable costs; reducing setup
variance is a concrete follow-up, not a reason to omit dependencies or tests.

To reproduce the hosted evidence independently (the attempt numbers matter):

```sh
gh api repos/takahirox/saturn-rust/actions/runs/40505628711/attempts/1
gh api repos/takahirox/saturn-rust/actions/runs/40505628711/attempts/2
gh api repos/takahirox/saturn-rust/actions/runs/40505628711/attempts/1/jobs --paginate
gh api repos/takahirox/saturn-rust/actions/runs/40505628711/attempts/2/jobs --paginate
gh run view 40505628711 --repo takahirox/saturn-rust --attempt 1 --log > hosted-attempt1.log
gh run view 40505628711 --repo takahirox/saturn-rust --attempt 2 --log > hosted-attempt2.log
```

`CI_TIMING`, `NATIVE_TIMING`, `BROWSER_TOTAL`, `BROWSER_MANIFEST`,
`BROWSER_WASM` and the aggregate pass lines record command, harness, group
and guest-operation timings and verify complete coverage of the tested artifact.
The JSON retains the regression's intentional negative-control failures alongside
the complete successful shard manifests.
The workflow intervals use each attempt's `run_started_at`/`updated_at`, not the
original run creation time for the repeat. This timing-only documentation update
follows the verified implementation head; the published final PR head must still
pass CI before merge.

The hosted runner logs contain no process CPU/RSS samples. Maximum validation
concurrency remains three runners (native plus two browser jobs), each browser
runner owning one Chromium process tree. Local CPU/RSS evidence above remains
local evidence. No required post-merge verification, live Pages inspection,
human approval or physical-hardware check is added. Keep #61 and #17 open.

The earlier #59 record below describes its historical runner and measurements;
its statements about one browser/no subsets/two jobs apply to that version.

---

# Previous optimization — Issue #59 (historical record)

The optimization changes test transport and CI orchestration. It changes no
Saturn emulation code, guest instructions, cycle budgets, expected values,
timeouts, fixture hashes or runtime web assets. Related to #17; hardware
completion remains tracked there and is not established by this performance work.

## Diagnosis and design

The checked source revision is `5c5deca76f97af23af45fb0fb3941f43156dbb45`;
its application/test source matches main `402f9e8c1a2819a1e2f52723c7674f133f470dde`.
GitHub's actual job timestamps for [run 40147912040](https://github.com/takahirox/saturn-rust/actions/runs/40147912040)
show native checks taking 427 seconds, browser build 81 seconds, browser
validation/setup 1,445 seconds, and deployment 10 seconds (about 33m16s overall).
The [PR #58 run](https://github.com/takahirox/saturn-rust/actions/runs/40093236785)
shows 554 seconds native and 1,847 seconds browser/setup. Deployment is small;
fixture reproducibility was five seconds in the main run.

Per-group measurements found large costs in high-resolution rotation, video
transactions, SCSP MVOL and rotation fetch. The common transport pattern was
passing a 524,288-element ROM array repeatedly and returning full image arrays.
Playwright represents each array element as a protocol value. A local 20-call
transport-only probe (512 KiB input, 640×224 RGBA output) took 33.851 seconds with
numeric arrays versus 0.451 seconds with byte strings, while browser work stayed
near 12 milliseconds per call. This identified serialization as a measurable
cause rather than inferring it from the total workflow duration.

The probe motivated a single-string representation; JSON also retains signed
PCM and finite non-byte numbers without a byte-only codec. The implementation
uses **lossless JSON strings for bulk finite numeric arrays**
instead of adding workers or changing emulated work. JSON round trips every
finite number exactly; negative zero, nonfinite values, undefined, BigInt and
sparse arrays retain the ordinary protocol representation. Callbacks receive
ordinary arrays, and all existing Node assertions receive the reconstructed
complete arrays, including every Canvas pixel and PCM sample. No hashes or
sampled comparisons replace assertions. The helper serializes trusted repository
callbacks using the same source-transfer model as Playwright; it is not shipped
in `web/` and changes no production CSP or networking behavior.

The secondary improvement runs native validation independently from Wasm/browser
validation. Native and browser jobs each use their own hosted runner. Pages
upload depends on **both** jobs, consumes the browser job's exact tested artifact,
and preserves main serialization and the latest-main check. PRs cannot publish.
No cache, retry policy, sharding framework or dependency was added.

## Reproduce and interpret measurements

The local host was macOS arm64, Apple M4 Max, 64 GiB RAM, Node 24.12.0,
Playwright 1.58.2 / Chromium 145.0.7632.6, rustup stable Rust 1.99.0, and exact
wasm-bindgen 0.2.129. The initial exploratory native run also used Homebrew Rust
1.94.0; the final native and Wasm checks used rustup stable. The first attempted
Wasm build with Homebrew failed to find rustup's installed target; selecting the
rustup compiler/Cargo together fixed the environment. No test was skipped.

Build once with `sh scripts/build-web.sh`. Install Chromium as described in
[setup](setup.md#automated-browser-smoke-test). For controlled future comparisons:

```sh
mkdir -p target/ci-profile
for attempt in 1 2 3; do
  for mode in raw compact; do
    BROWSER_TRANSPORT="$mode" npm run test:browser > "target/ci-profile/$mode-$attempt.log" 2>&1
  done
done
python3 scripts/ci-time.py native-tests cargo test --locked
```

Every invocation executes the complete suite. Performance is reported, never a
flaky threshold or a reason to drop work. The first recorded baseline added only
group timers to the checked source. Later raw runs additionally measure evaluate
wall/browser time, Wasm calls and polling; they preserve the original numeric
array representation. Compact runs change only representation plus instrumentation.
The experimental runs overlapped on this same host (up to four independent suite
processes, plus short regression probes); some overlapped native validation.
They demonstrate the large transport improvement but are not isolated-host
throughput or GitHub-hosted latency measurements. The committed
[measurement data](ci-performance-results.json) retains per-run group totals and
operation measurements, including this limitation. The first baseline's 98
segments aggregate to the same 64 unique groups; later reports aggregate them
before printing the count.

| Complete browser run | Raw baseline | Compact default |
| --- | ---: | ---: |
| 1 | 798.670 s | 281.408 s |
| 2 | 809.296 s | 283.159 s |
| 3 | 808.879 s | 279.423 s |
| **Median** | **808.879 s (13m29s)** | **281.408 s (4m41s)** |

Full-browser median wall time decreased **65.21%**, a 2.87× speedup. All six
invocations passed all 64 unique groups. Selected group medians:

| Group | Raw | Compact |
| --- | ---: | ---: |
| High-resolution rotation | 156.871 s | 22.714 s |
| Video transactions | 91.159 s | 13.099 s |
| SCSP MVOL | 83.801 s | 39.584 s |
| Rotation fetch | 70.648 s | 8.454 s |
| Display modes | 37.310 s | 36.667 s |
| HLE player | 24.708 s | 24.678 s |

Instrumented raw run 2 and compact run 3 each executed **1,204 evaluate calls,
209 polling waits and 12 page navigations**. Evaluate wall time fell from
781.151 to 255.011 seconds while in-browser callback time stayed close
(248.321 versus 242.449 seconds). Polling remained 4.964 versus 4.902 seconds;
navigation remained 0.487 versus 0.438 seconds. The compact run's 17,647 timed
assertion calls took 1.326 seconds. The unchanged guest counts/assertions and
similar browser execution times distinguish protocol savings from weakened work.

A separate final local run executed both mandatory validation paths concurrently
with separate Cargo target directories (matching the jobs' independent build
state). It included all native commands/fixtures, web build, Wasm Clippy, the six
runner regressions and another complete default browser run. **All commands
passed in 301.803 seconds (5m02s)**: the native path took 250.581 seconds and the
browser path 301.801 seconds, including a 292.989-second browser invocation.
The exact commands and command durations are retained in the measurement data.
Tool installation, GitHub scheduling and artifact publication are excluded.

For context, combining the measured 250.581-second native path, 0.503-second
web build/Wasm Clippy and 808.879-second raw-browser median in the old serial
order gives **1,059.963 seconds (17m40s)**. This is a stage-sum projection,
**not an executed end-to-end baseline** or a GitHub speedup claim. The actual
local combined validation result and browser medians establish a material
critical-path improvement; the new hosted workflow's total remains unmeasured
under this node's no-push/no-PR constraint.

Guest execution remains expensive after transport is fixed. Display-mode guests,
SCSP MVOL, HLE player, gameplay and dual-CPU guests still execute all their
hardware clocks. The native test profile remains optimization level 1 with debug
assertions and overflow checks enabled. Further emulator or fixture changes need
separate hardware evidence; they are unnecessary for this transport improvement.

## Coverage and isolation audit

[The executable inventory](../scripts/browser-groups.json) lists 64 groups.
Every full invocation must visit all registered groups and fail on any missing
entry or thrown assertion. Each timed module must invoke its real scenario.
Original shared-page groups retain their exact order, reset behavior and local
state. Independent pages/contexts, including standard-size media and HLE player,
retain their original lifecycle. The default remains one Chromium per suite;
there is no newly shared writable browser state or concurrent scenario execution.
JSON packing can create a string alongside an existing array, but does not add
concurrent emulator instances or change the large-media memory bounds.

The source audit against `5c5deca` verified all **3,307 original nonblank lines**
of the integrated runner remain in order (allowing its strict-assert import
alias for timing). All **598 direct assertion call sites**, every imported
scenario module, every loop/cycle count, operand mutation and negative control
remain. All imported scenario files are byte-identical to baseline. Moving the
fixture checks preserved the exact ordered **90 commands and arguments** in
[the registry](../scripts/check-fixtures.sh). The measurement data includes source
and module hashes so this audit is reviewable independently of timing claims.

The groups retain SH-2/68k/DSP/bus/device records, Wasm and full Canvas output,
AudioWorklet, all three original licensed homebrew/diagnostic discs, standard-size
ISO/CUE media, responsiveness, invalid inputs/media, reset/fault behavior,
input privacy, local backup isolation, offline behavior, no local-byte requests,
`web/` allowlisting and the `/saturn-rust/` project prefix. No proprietary assets,
browser data upload, external CDN or runtime backend was introduced.

Repeated full raw/compact runs exercise identical authored guest/Canvas/audio
and input assertions in the same order. Runner regression tests additionally
compare every element of 512 KiB input/output and signed PCM arrays across
raw/compact/compact/raw fresh contexts, check imports and independent state,
and require callback exceptions, rejected promises and closed pages to reject.
A disposable child injects a deliberately failing real browser assertion into the
complete runner: it exits 1, prints failure timings and never reports success.
A missing inventory group and a failing timed subprocess also fail. No retries
or catch-and-ignore paths are used for scenario failures.

## Validation and CI limits

All required checks passed on the final implementation:

- `cargo fmt --check` and `cargo build --locked`.
- `cargo test --locked`: **988 passed, zero failed/ignored**, 92 test harnesses
  including doc tests. Stable-Rust harness time was 192.77 seconds; cold test
  compilation contributed additional command time. Display modes (29.73 s),
  SCSP MVOL (28.78 s) and HLE dual CPU (18.99 s) led the native binary timings.
- `cargo clippy --locked --all-targets -- -D warnings`.
- The full 90-command `sh scripts/check-fixtures.sh` registry (3.708 seconds in
  the separate timed run; also rerun with final native validation).
- `sh scripts/build-web.sh` using the pinned bindgen CLI.
- `cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings`.
- Complete `npm run test:browser`, three raw baselines and three compact runs;
  the combined local pipeline adds a fourth final compact validation.
- Six `node --test scripts/ci-runner.test.mjs` regressions, including real
  Chromium equivalence, deliberate full-runner assertion failure and CI gates.
- Actionlint 1.7.12, YAML parsing, source/fixture parity audit and Git whitespace
  checks. Native/Wasm source, lockfiles and committed media have no diff.

The final PR GitHub Actions workflow was not executed remotely: this node is
explicitly prohibited from pushing or creating a PR, and the workflow has no
manual-dispatch trigger. Read-only inspection supplied the historical run
measurements. Local commands, real Chromium regressions, inventory checks and
Actionlint validate the final orchestration; no hosted performance result or
post-merge verification is claimed or required. There is no human, personal
firmware, live Pages or physical-console acceptance gate.

For debugging/rollback, run `BROWSER_TRANSPORT=raw npm run test:browser`; it runs
all groups with the original representation. Timings are always enabled and
print failures as well as successes. See [setup](setup.md#github-pages) for stage
and Wasm timing interpretation and the deployment dependency graph. CI uses at
most two concurrent validation runners per revision; publishing jobs follow the
validation barrier. Never roll back by removing mandatory commands or allowing
Pages to publish a rebuilt/untested directory.

## Issue #75 R–W acceptance inventory

The required inventories now contain **97 fixture reproduction commands** and
**67 browser groups** (30 shared, 37 scenarios). The new `cdRw` scenario executes
the original MIT mixed-disc SH-2 guest, CPU/SCU DMA pack transfers, SCDQ/A-bus
handlers, literal integrity/control oracles, stereo and local-file privacy checks.
`build_cd_rw.py --check` reproduces its source and media. CI-runner assertions
cover both additions explicitly; both browser shards and retained site-digest
verification still gate publication without skips. See the
[executed validation](validation-issue-75.md) for complete-suite results and
inherited-main native/Wasm failures of the nonempty-pack oracle. Historical
inventory counts elsewhere in this record describe earlier checkpoints.


## Issue #93 streaming coverage cost

The bounded streaming increment retains all existing coverage and adds one
fixture builder, six native guest tests, two device tests and one isolated
browser scenario. Broad phase/chunk/reset combinations stay at device/native
layers; the new browser group covers two layouts, changed bytes, active-FIFO
reset, production Canvas and a representative chunk/inspection comparison.
The focused group measured 16.223 seconds on macOS arm64; it does not duplicate
the existing synchronous runtime reader's full software API corpus. Complete
suite counts, elapsed times and the shared-host measurement limits are recorded
in [Issue #93 validation](validation-issue-93.md). Exact tested-site identity,
both browser shards, runner failure propagation and main-only Pages publication
remain unchanged.


## Issue #95 CHD validation cost

One fixture builder and one isolated browser group cover the new container
boundary without crossing every existing hardware guest with every codec.
Native tests compare complete sectors/tracks/indices and malformed containers;
the browser executes the same original full-track/TOC FIFO guest, stereo oracles,
HLE DMA/IRQ guest and local picker/reset/error behavior. Existing 73 groups and
all prior fixture checks remain registered, including optional SRW1 and all
three built-in demos. The [validation record](validation-issue-95.md) records
actual stage/group timings, Wasm size, admission CPU and resource limits.

## Issue #97 disc-first Play validation

The player now opens without selected media or a running fixture. A two-column
layout places the real display beside four ordered setup steps; narrow layouts
place setup first. There is one Start action after validation, and the developer
bootstrap remains an explicit advanced action. Switching HLE-disc/user-BIOS
modes retains completed selections and cancels pending reads. Emulation support,
original licensed media, builders, native tests and all 74 browser groups remain.
No runtime asset, library, CDN or backend is added; the existing `web/` allowlist
and CSP are retained. Hardware/retail-BIOS compatibility remains incomplete;
Related to #17.

The additional UI checks run inside the existing `ui-bios-and-exceptions` group,
using a fresh context and original local media/firmware. They detect unintended
sample requests/auto-run, premature Start, lost disc/BIOS selections, stale
replacement reads, missing CUE tracks, lone BIN admission, drop/picker mismatch,
visibility auto-resume and overflow/control clipping. They cover ISO, CHD and
multi-file CUE drops without repeating the hardware guest corpus for each format.
The expanded UI group took 3.068 s in the complete run. Existing original game
scenarios now select their fixtures as local files and explicitly press Start;
guest instructions, input/Canvas/audio oracles and execution budgets are retained.

Executed on macOS arm64 with rustup stable Rust 1.99.0, Node 26.12.1,
Playwright 1.58.2 and pinned Chromium 145.0.7632.6:

- `cargo fmt --check`, `cargo build --locked` and `cargo test --locked` pass:
  1,160 native tests, no failures or ignored tests.
- `cargo clippy --locked --all-targets -- -D warnings` and
  `cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings` pass.
- `sh scripts/check-fixtures.sh`: all 103 commands pass, including all three
  original demonstration/diagnostic discs and CHD reproduction.
- `sh scripts/build-web.sh` passes with wasm-bindgen 0.2.129.
- `node --test scripts/ci-runner.test.mjs`: 13 passed, no failures/skips
  (14.306 s), including deliberate failure propagation and publication gates.
- Complete `npm run test:browser`: all 74 groups pass, 32 shared in 387.358 s
  and 42 scenarios in 340.598 s; aggregate wall time 387.588 s. The normal
  two-worker invocation verifies complete coverage and exact tested-site identity.
- Responsive assertions cover 1440, 1024, 768, 390 and 320 px widths; existing
  Play/Debug/backup checks retain 1440×900, 768×1024 and 390×844 coverage.
  Local desktop/mobile screenshots were inspected. Git whitespace checks pass.

Initial browser attempts exposed a missing pinned browser and an obsolete test
sequence that clicked Resume before the new Start action. The sequence now uses
Start. As in the Issue #95 environment, Node 26's Playwright ZIP extraction
stalled; the downloaded official pinned archive passed a complete ZIP CRC check
and was extracted locally. The final normal browser invocation uses that pinned headless shell with the
updated UI scenarios and all existing assertion groups.

Hosted GitHub Actions was not invoked because this node must not push or open a
PR; its native/Wasm/browser/runner commands were executed locally. These local
concurrent timings are not hosted-CI performance claims. No live Pages, personal
BIOS, commercial game, hardware or human approval gate is required. Required
post-merge verification: none.


## Restore browser shard balance without reducing coverage (2026-11-17)

PR #174 head `587d66f` passed native, Wasm and all 41 scenario groups, but
shared reached the unchanged 1,200-second worker budget during `cdStream`.
[Run 44002453376](https://github.com/takahirox/saturn-rust/actions/runs/44002453376)
reports scenarios at 568.808 seconds. Shared had already spent 178.140 seconds
in `hardwareBoundaries` before CHD and streaming; streaming was interrupted
at 328.923 seconds. A previous same-runtime attempt also hit the total budget,
while a faster rerun exposed and allowed correction of an asynchronous BIOS
load fence. These are not waived validation results.

Move only the independently isolated `hardwareBoundaries` module to scenarios.
The assignment becomes 32 shared / 42 scenarios, retaining all 74 groups,
all assertions and guest intervals, two workers and the 20-minute budget.
Using the observed module time shifts roughly 178 seconds from the constrained
worker to the worker with over 600 seconds remaining. The manifest union,
selection rules and existing runner regressions validate the assignment; exact
head CI must pass before merge. Historical timings above retain their original
assignments. No post-merge verification is required.

## Browser shard balance for Issue #318 (2026-12-13)

In [PR #320 run 49054685764](https://github.com/takahirox/saturn-rust/actions/runs/49054685764),
`shared` passed in 823.856 seconds. The first 46 groups in `scenarios` took
1,171.293 seconds, leaving under 29 seconds for `hardwareBoundaries` before
the worker timed out.

Move `externalStartup`, `scspMvol` and `largeMedia` to fresh contexts after
`cdStream` in `shared`. Together they took 261.202 seconds in that run.
At those timings, `shared` would take about 1,085 seconds and `scenarios`
would have about 289 seconds left for `hardwareBoundaries` after setup.
Actual runner speeds vary. The 35/44 split retains all 79 groups, the
original serial order, two workers, the 1,200-second limit and the same
revision and artifact checks. The new PR head still needs to pass CI.

## Batch the transfer-boundary searches of the CD modules (2026-12-25)

On 2026-12-24 a browser shard reached the unchanged 1,200-second worker budget
in nine hosted jobs across five runs, on unrelated changes and on main (runs
[51602847865](https://github.com/takahirox/saturn-rust/actions/runs/51602847865),
[51610655963](https://github.com/takahirox/saturn-rust/actions/runs/51610655963),
[51610638777](https://github.com/takahirox/saturn-rust/actions/runs/51610638777),
[51617985715](https://github.com/takahirox/saturn-rust/actions/runs/51617985715) and
[51629045827](https://github.com/takahirox/saturn-rust/actions/runs/51629045827)).
No assertion had failed when the budget ended, and against a passing attempt of
the same revision every group was slower by a similar factor (median 1.3 for
`scenarios`, 1.5 to 1.9 for the larger `shared` groups): the runners differed,
not one test. Passing attempts took 718 to 889 seconds for `scenarios` and 774
seconds or more for `shared`, so a runner 1.4 times slower no longer fits.

Two groups held almost a third of that time: `cdStream` took 249 of the 774
seconds of `shared`, and `cdRuntime` 221 of the 718 seconds of `scenarios`.
Timed locally run by run, one page evaluation in each took 95% and 75% of the
group (104.4 of 110.0 seconds, 84.4 of 112.2): the search for the instruction
after which a transfer is in flight, before the reset under test. It awaited
`step()` and then the reads of its condition for each instruction (up to seven
and up to two, stopping at the first that failed), one transport message a
call, over 1,504,863 and 1,208,268 instructions.

The searches now step and read 512 or 1,024 instructions in one transport
message. Debugger reads are passive, which the same modules already assert, so
the count of steps to the boundary is the same; the machine then boots cold
again, takes that count of single steps, and the module checks before the
reset that the condition is false one step earlier and true there. Run once
side by side, the earlier loop and the batched one stopped at the same counts. Locally `cdStream` takes 16.5 seconds instead of
110.0 and `cdRuntime` 33.0 instead of 112.2.

All 79 groups, the two workers, the 1,200-second limit and the absence of
retries are unchanged. The reset under test happens after the same instruction
and every earlier assertion stays; the search itself now runs up to 1,023
instructions past the boundary before the second cold boot, and the check
between the boots is new. Other groups were
profiled the same way and left alone: `largeMedia` waits on real 552,960,000-byte
selections, and `hardwareBoundaries`, `externalDiscovery` and
`ui-bios-and-exceptions` spread their time over many short evaluations.

Hosted, on the change's own run
([51696567559](https://github.com/takahirox/saturn-rust/actions/runs/51696567559)):

| Shard | Before, passing attempts | After | Changed group before | After |
| --- | ---: | ---: | ---: | ---: |
| `shared` | 774 s or more | 714 s | `cdStream` 249 to 478 s | 39.6 s |
| `scenarios` | 718 to 889 s | 517 s | `cdRuntime` 221 to 456 s | 61.8 s |

That `shared` runner was a slow one: its other 34 groups took 1.32 times as
long as in the 774-second attempt (637 seconds against 495), which before the
change would have come to about 970 seconds. One run is one sample of runner
speed. The groups other than the two changed ones still scale with the runner,
so a `shared` runner about 2.3 times slower than the fastest seen would reach
the limit again; the slowest seen so far was 1.9 times.

## Failed attempts classified, and the update hand-over (2026-12-29, #476)

The `Browser Pages` runs of 2026-12-23 to 2026-12-28 that failed or were run
again were read from their logs: 26 runs, 37 failed attempts.

| Cause | Failed attempts | State |
| --- | ---: | --- |
| A shard reached the 1,200-second limit | 20 | Fixed by the batched CD searches above (#405) |
| Layout read before a pending scroll (`Clipped view-debug`) | 4 | Fixed in #376 |
| `Static server did not start` | 3 | Fixed in #377 |
| BIOS file chooser not intercepted in time | 2 | Fixed in #387 |
| Update check of the offline player (`pwa`) | 2 | Fixed here |
| Touch `orientation held` after the full-screen action | 1 | Open, not reproduced |
| Not a flake: a new clippy lint on the unpinned toolchain, tests of branches in progress | 5 | |

The time limit accounted for more than half and has not recurred: after #405
the 36 shard executions of the next 18 runs took 548 to 961 seconds.

The update check was the one cause still open. Both failures are the same
assertion, `updated` undefined on the page opened after the last player of the
old release was closed. The service worker has no `skipWaiting`: a waiting
release takes over when the browser has stopped the old one, which happens
some milliseconds after its last client closes, not at the close. A navigation
inside that gap is answered by the old release at once, the new one stays
waiting, and nothing earlier in the check can notice, because the page reports
"Ready for offline use." for whichever release is active. Traced locally in
Chromium, the old release went redundant 0 to 41 ms after `page.close()`
returned. On a minimal site with the same worker policy a navigation issued 3
to 11 ms after the close was served by the old release in 11 of 28 rounds, and
in none of 28 when the navigation waited for the new release's `activated`
state. The test's own order left 33 to 73 ms locally, which is why it passes
almost always.

`scripts/pwa.mjs` now watches the hand-over instead of assuming it: before
closing the last player it opens a page of the same origin outside the
worker's scope, which is no client of it, takes the registration's waiting
worker there, and after the close waits for that worker's `activated` state
before it navigates. The page under test is unchanged, no time is added (the
navigation already waited about a second for the activation), and there is no
retry.

The single `orientation held` failure (a touch read back as released in the
iteration after the full-screen action of `digital-input.mjs`) could not be
reproduced: 30 of 30 local rotations delivered their resize before the next
touch. It is left as it is.
