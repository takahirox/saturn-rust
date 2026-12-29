# Runtime performance investigation

For the primary-source comparison of Saturn and general emulator techniques and
the next experiment priorities, see [Web optimization research](web-optimization-research.md).

Related to #17. BIOS initialization correctness and real-time throughput are
separate requirements. This local follow-up does not close the hardware tracker.

[Two-phase SH-2 execution (#410)](sh2-two-phase.md) measured a guarded
functional pass followed by timed bus reconciliation. Even with direct
register commits and batched cache hits, uncapped mixed throughput fell
from 98–105 to 60–63 fields/s. The rejected prototype remains outside
the runtime.

The desktop WebGPU experiment compares VDP2 color calculation against the
production software renderer. [Issue #280 experiment](gpu-rendering-issue-280.md)

The [field composition follow-up for #409](gpu-rendering-issue-409.md)
compares bitmap and sprite composition on WebGPU with software replay,
including retained lines, GPU-resident presentation and audio pacing.

The [retained WebGPU experiment for #420](gpu-rendering-issue-420.md)
measures persistent VDP2 output with unchanged, partially changed and
fully redrawn fields. Mixed-mode regressions rule out adoption.

[Direct WebGPU presentation for #445](gpu-rendering-issue-445.md)
compares Worker and page ownership, same-device CRT, bounded asynchronous
submission, early replay batches and mixed software/GPU presentation.

## Problem and expected outcome

At upstream `e69250e`, a release native run of 60 fields of authorized local
firmware takes 15.66 seconds, excluding firmware loading and presentation. The
goal is a measured reduction in host work with identical guest clocks, effects,
interrupt ordering and results. Firmware is optional and remains private.

## Context and reproduction

A Chrome CPU profile of 30 fields attributes about 13% of sampled self time to
the SCSP event-deadline calculation, and about 6.5% each to DMA preparation and
CPU internal-bus allocation. Samples identify candidates, not exact accounting.
The production build already uses Cargo's release profile. Native process
sampling was unavailable under the host's process-inspection permissions;
browser DevTools profiling provided the measurements instead.

## Acceptance criteria

- Preserve deadlines, guest work and observation/width/reset semantics; do not
  change emulated delays or substitute host-computed completion.
- Optimize measured repeated work, retaining pending and active transfer paths.
- Compare baseline and optimized production builds on identical original guests
  and, optionally, authorized local firmware, including guest-state equality.
- Run native, Wasm and complete browser checks. Report actual speedup and remaining
  limits; a performance improvement is not a claim of real-time compatibility.

## Optional validation

Local private BIOS measurements and startup screenshots may supplement original
guest evidence. Never publish firmware, private paths, dumps or screenshots.

## Required post-merge verification

None. This remains a partial hardware/performance increment, related to #17.

## First optimization pass

- Compute the next idle SCSP slot arithmetically, retaining all distributed
  OP/LFO edges and the distinct final slots 127/128. An exhaustive literal
  schedule test covers two sample periods and consumed/unconsumed edges.
- Skip DMAC preparation only when no transfer is enabled, no unit is accepted,
  no error awaits publication, and no grant or transfer journal needs service.
  Accepted DMA still finishes through the ordinary path after DREQ/DME changes.
- Skip CPU internal-bus arbitration only when neither an internal operand nor
  buffered-write acceptance requests it. Pending transfers retain arbitration.
- Skip ordinary internal interrupt arbitration at priority zero, after checking
  the independent UBC source; return immediately for an empty SCU request set.
- Reuse the board's already established on-chip event bound. Standalone on-chip
  advancement still splits arbitrary chunks; debug builds assert the bound.

No instruction, transfer, clock, interrupt, sample or raster edge is skipped.
This first pass kept the interpreter/replay design, presentation loop and thread model unchanged.

## Reproduce measurements

Native (original source-authored cache/RAM loop by default):

```sh
cargo run --locked --release --example runtime_benchmark -- --frames 60 --runs 3
```

Production Wasm (after `sh scripts/build-web.sh`):

```sh
BROWSER_CHANNEL=chrome node scripts/benchmark-runtime.mjs --frames 60 --runs 3
```

To compare builds, save the baseline's `saturn_rust.js` and
`saturn_rust_bg.wasm` together outside `web/`, then add `--baseline DIRECTORY`.
The harness alternates baseline/optimized runs in one browser, warms each module
for three fields, cold-resets each measured run, and requires equal selected
guest results: clocks, retired instructions, exceptions, all master registers,
a guest-written RAM counter and the complete framebuffer's FNV-1a checksum.
Native emits CPU, sound, audio and display endpoint fields and checks repeated
cold-run equality, including PCM delivery.
These snapshots supplement functional regressions, not prove complete state
equivalence. No wall-clock threshold is a correctness test or CI gate.

Both tools optionally accept `--bios FILE` for an authorized raw local BIOS.
Both harnesses accept `--disc FILE` and repeatable `--track FILE`
arguments for CUE selections. Native disc measurements require `--bios` and
mount media without HLE. The browser also supports BIOS-less HLE disc boot.
Browser files are selected through a
browser-local file input, never exposed as HTTP resources. `--candidate DIRECTORY`
selects a frozen candidate build instead of `web/pkg`. Both runtime files are
loaded into the loopback server's immutable allowlist and their SHA-256 hashes
are included in the report.

Loading/reset is outside the measured interval. Native `--draw` includes
framebuffer production/copying on every field. Browser `--draw` now also includes
Canvas `putImageData`; the first-pass measurements below predate this addition. An
ending-frame checksum is always computed outside that interval. The browser
tool's optional `--profile OUTPUT` saves a local DevTools CPU profile. Its server
binds only to loopback and serves only the selected public Wasm runtime files;
firmware is never an HTTP resource and no external request is allowed.
Profiles now cover the first timed window after boot/skip and require a single
runtime, so startup does not obscure a selected game scene. The browser harness
always drains PCM and compares its rolling checksum, sample count and generated/
dropped counters, along with both SH-2 register sets and instruction counts.
It reports p50/p95/p99 field times per window and combined fields/elapsed-time
throughput. `--capture OUTPUT --draw` optionally saves a local final Canvas image;
private captures must remain unpublished. PCM draining measures core production
and delivery overhead, not actual WebAudio playback or consumer underflows.

The browser harness accepts `--skip FIELD` and optional `--buttons FILE` to
measure initialization or a later menu rather than only cold startup. Button
events are ordinary controller levels, written as increasing field numbers and
hexadecimal masks. Skipped fields run normally outside the measured interval.
Each sample reports average throughput, the 95th-percentile field time and the
slowest field. Optional `--continuous` keeps each runtime alive across runs,
measuring successive windows after a single warm-up/skip. Baseline/candidate
snapshots are then checked separately at each matching end field; this measures
steady operation, not repeated cold resets. Baseline/candidate comparisons also check sound CPU registers,
PC and retired instructions. A source-authored GBR wait loop is available in
`examples/runtime-wait.hex`; no firmware is required for scheduler tests.

## First-pass measurements

Measured locally on 2026-11-08, comparing upstream `e69250e` against the same
source plus these performance changes. The existing workspace retains an older
checkout and unpublished initialization work; an isolated latest-main copy was
used for the upstream comparison without replacing that work. Wasm uses rustup
stable Rust 1.99.0, wasm-bindgen 0.2.129 and Chrome 157.0.8103.38 via Playwright
1.58.2. Each row is the median of three cold runs after module warmup, with
alternating baseline/optimized order. No other validation jobs ran during these
timed comparisons. Loading, initialization and presentation are excluded.

| Guest | Fields | Baseline | Optimized | Throughput improvement |
| --- | ---: | ---: | ---: | ---: |
| Optional authorized private BIOS | 30 | 11014.7 ms | 8143.0 ms | 1.35× |
| Original cache/RAM loop | 5 | 1023.7 ms | 809.3 ms | 1.26× |

All recorded guest snapshots match baseline, optimized and repeated cold runs.
The original five-field snapshot also matches native exactly. A preliminary
native private-BIOS 60-field observation improved from 15.66 to 11.64 seconds
with identical clocks/instructions/registers (Homebrew Rust 1.94.0); this single
observation is supplementary, not the repeated comparison above.

An additional three-run Wasm trial of thin LTO plus one codegen unit yielded
8138.0 ms versus 8219.2 ms with identical guest results. It did not demonstrate
an execution benefit, so Cargo release settings are unchanged. JIT, decoder
caches, replay redesign and Workers were not introduced without measurements
justifying their additional implementation and validation cost.

This improves the private-BIOS measurement from about 2.72 to 3.68 fields/sec,
still far below real-time 60 Hz. The measured interval is early boot; later
sound/video-heavy phases, other hosts and real presentation may differ. Full
stock BIOS/menu compatibility and a universal speedup are not established.

## First-pass validation

All checks are local; no commit, push or hosted CI result is claimed.

| Check | Result |
| --- | --- |
| Working tree: stable fmt, locked build and complete native tests | Passed; 1212 tests, zero failures |
| Working tree: native Clippy, all targets, warnings denied | Passed; the existing private BIOS probe adopted `as_chunks` for a new stable-Clippy warning |
| Working tree and isolated latest-main copy: production Wasm build and Wasm Clippy | Passed |
| Latest-main copy: complete fixture reproduction | Passed; 106 registered commands, including the original BIOS initialization guest |
| Latest-main copy: native BIOS initialization and no-media CD tests | Passed; 4 + 2 tests |
| Latest-main copy: browser runner regressions | Passed; all 13, including intentional failing-child controls |
| Latest-main copy: complete browser inventory and aggregate/artifact verification | Passed; all 74 groups, 307305 ms |
| Original benchmark guest in native and production Wasm | Selected five-field state matches exactly |
| Optional private BIOS: 200-field native startup comparison | Distinct baseline/optimized binaries have identical recorded state and nonblack framebuffer checksum |

The complete native suite ran before a one-line formatting/API update in the
optional PPM-export helper; the final all-target Clippy run checked that update.
These checks describe the first pass. The cache-execution follow-up below has its own validation.

The 200-field comparison uses separate native build output directories: sharing
an output directory between same-named packages can leave the common example
executable pointing at the previous package's artifact. An initial shared-output
comparison was discarded after identical executable hashes exposed that problem;
the separate optimized build has a different hash. This does not affect the
Wasm comparison, which uses separately saved and distinct runtime files.

For handoff, an ignored `target/runtime-performance.patch` contains only this
follow-up against upstream `e69250e`, excluding the workspace's earlier BIOS
prototype. Its application is checked against the original source. It does not
contain firmware or generated runtime binaries.


## Cache-execution follow-up

The first pass was still far below real time. The frame runner now uses a
cache-only execution path in `src/bus/cached.rs`, running the **same** `Cpu::step`
interpreter and IF/ID/load/multiplier model against a local clock. It batches up
to 128 retired instructions or 256 main clocks, whichever ends first, strictly
before the next CPU-observable event. Ordinary `step` and `run_steps` remain the
reference scheduler. There is no guest-identity hook, generated code or JIT.

Only canonical ROM/WRAM cache hits are eligible. An active peer CPU, DMA/bus
ownership, reset, NMI, eligible IRQ, user-break comparisons, missing cache line,
store or unsupported instruction returns execution to the established scheduler.
Non-1:1 PLL ratios also retain that path. The local cache LRU, retained IF word
and instruction epoch count are transactional; a declined instruction publishes
none of its speculative changes. Real address-array replacement is retained;
a forged MMIO tag cannot bypass peripheral width/lane checks.

The CPU horizon includes interrupt recognition, blanking, on-chip events,
refresh, SCU/DSP, VDP1, CD and SMPC. Video acquisition still executes at every
original slot through `Bus::advance_clocks`. Internal sound slots can commute
with a cache-only CPU burst only when the sound CPU is disabled, no DSP/DMA or
reset work can fail, the main interrupt mask is zero, and no medium can produce
CD-DA effects. Otherwise the normal sound deadline also bounds the burst. No
sample, display acquisition, DMA beat or emulated clock is dropped.

After a burst the last retired instruction uses the same post-retirement board
advancement as an ordinary step. This matters when a field edge precedes the
CPU's next issue time: an earlier prototype advanced one extra instruction at
that boundary. The differential tests exposed it; sharing the ordinary finish
path corrected it without relaxing comparisons. Fresh external interrupt inputs
are sampled before calculating the burst horizon.

Six native differential tests compare ordinary steps with optimized fields,
including full CPU state, clocks/readiness, RAM/VRAM, LRU, complete pixels, audio,
faults and reset state. They exercise original cache/RAM loops with changed
operands and an omitted store, nine existing hardware ROMs, NMI/restart, a new
capture IRQ between fields, PAL/UBC fallback and a forged MMIO cache tag.
`scripts/cached-scheduler.mjs` compares six original guests for two fields each
in production Wasm and is part of the existing `hardwareBoundaries` group.
The required browser inventory remains 74 groups.

### Follow-up measurements

Same Chrome/toolchain and alternating three-run methodology as the first pass,
comparing the original upstream Wasm files directly with the final candidate:

| Guest | Fields | Original upstream | Final candidate | Throughput improvement |
| --- | ---: | ---: | ---: | ---: |
| Optional authorized private BIOS | 30 | 10326.1 ms | 2327.3 ms | 4.44× |
| Original cache/RAM loop | 5 | 963.7 ms | 782.5 ms | 1.23× |

All recorded snapshots match. The memory-writing guest deliberately stresses
fallback traffic; its smaller gain is evidence that speedup depends on workload.
The BIOS measurement is about 12.9 fields/sec, still below real-time 60 Hz.
Active slave CPUs, DMA/DSP workloads, uncached execution and other clock modes
retain the detailed scheduler and can remain slow. This does not establish
stock-menu/game compatibility or general real-time Saturn emulation.

A cold-diagnostics boxing trial reduced native `BusError` from 96 to16 bytes
but showed about 1% improvement in an exploratory comparison, so it was not
adopted and the public `Copy` API is preserved. An instruction-continuation
trial gave about 14% in a short probe but added complexity and differed in the
stopped scheduler state on a device fault; it was also discarded. The final
change is the event-bounded cache path and its explicit ordinary fallback.


### Follow-up validation

Validated with rustup stable Rust 1.99.0 and the same pinned Wasm/browser tools:

| Check | Result |
| --- | --- |
| Locked native build, fmt and complete native suite | Passed; 1218 tests, zero failures |
| Native Clippy, all targets, warnings denied | Passed |
| Working tree production Wasm build and Wasm Clippy | Passed |
| Upstream-copy Wasm build/Clippy and 106 fixture reproduction commands | Passed |
| Upstream-copy native BIOS initialization/no-media regressions | Passed; 4 + 2 tests |
| Production-Wasm cache scheduler differential checks | Passed; six original guests, two fields each, inside hardwareBoundaries |
| Browser runner regressions | Passed; 13 tests |
| Complete browser inventory and aggregate/artifact verification | Passed; 74 groups, 312768 ms |
| Original five-field native/Wasm benchmark snapshot | Exact match |
| Optional private BIOS, 200-field startup | Distinct original/optimized binaries match recorded state and nonblack framebuffer checksum |

Private startup is supplemental; no firmware is required by the new tests. The
full native and browser suites ran after the final runtime changes. The exposed
sound/video scheduling, IRQ/reset, negative controls and existing guest oracles
were retained. No tests were weakened or skipped. No hosted CI, commit, push,
publishing, live Pages inspection or hardware-completion claim is implied.

## Real-time throughput iteration (in progress)

The current requested target is 60 fields/sec. Early-boot throughput alone is
insufficient: a local Canvas-inclusive phase survey of the previous cache-burst
build measured approximately 12.7 fields/sec over fields 0–60, 3.5 over 180–240,
and 3.4 over 1200–1260. Presentation cost was about 0.15 ms/field. These exploratory
single samples identify workload differences; they are not repeated acceptance
measurements or proof of full firmware/menu compatibility.

The next implementation keeps debugger stepping as the reference and reduces
host work in the frame runner:

- Convert cached instruction horizons and retirement clocks through the exact
  NTSC/PAL PLL phase, retaining a pending second main tick.
- Admit the remaining read-only MOV load families, including GBR-relative
  polling. The original wait guest varies width, operand data and branch outcome.
- Keep zero-initialized DSP programs quiescent only with zero TEMP/accumulator
  and no delayed input. Nonzero TEMP, pending reads and live program writes keep
  instruction deadlines. Distributed synthesis and DRAM grants still execute.
- Advance independent display acquisitions and silent sound work locally while
  preserving observable completion, interrupt and reset boundaries. Normal-screen
  acquisition cannot observe VDP1 pixel progress; rotation keeps finer bounds.
- Retain compact replay result/error indices and small IF/ID fault payloads.
  The public `BusError` remains `Copy`; large diagnostics are retained on errors.
- Avoid idle DMA arbitration and repeated immutable VDP2 configuration/grant
  decoding; register writes invalidate the corresponding memoized policy.
- Complete eligible pending bus operations within the existing interpreter call
  instead of cloning and replaying the instruction header at every wait. The
  journal remains the fallback, shared sound RAM retains every DRAM/sound edge
  with a bounded continuation budget, and CPU readiness on faults is preserved.

An alternating baseline/candidate pair over fields 180–210, including Canvas
presentation and identical controller input, measured 8762.9 ms versus 3426.4 ms
(3.42 versus 8.76 fields/sec, 2.56×). Recorded CPU, sound and framebuffer snapshots
matched. The candidate's 95th-percentile field took 247.9 ms. This pair predates
the in-place bus continuation; it is an intermediate result, not a 60 Hz claim.

A later exploratory build was rejected when a 60-field comparison found a sound
CPU mismatch. Its evaluation copy had omitted the shared-sound-RAM exclusion for
buffered-write overlap. The working implementation and evaluation copy were
resynchronized, and an original cache-enabled sound-RAM guest and explicit
negative admission test were added. Measurements from the rejected build are
not acceptance evidence.

The synchronized build matched the ordinary scheduler's master/sound state and
clocks through 250 optional private BIOS fields. A subsequent Canvas-inclusive
180–240 comparison matched its recorded baseline CPU, sound and framebuffer
snapshot: 17348.6 ms versus 9742.1 ms (3.46 versus 6.16 fields/sec, 1.78×), with
95th-percentile times of 293.5 and 230.6 ms. These are single paired observations.
Later-menu results remain pending. The 60 fields/sec target is **not achieved**
at this checkpoint.

Further iterations preserve the same reference scheduler:

- Proven cache-only fixed-point loops can repeat a period without reinterpreting
  each instruction. Full architectural/pipeline/LRU/prefetch state must repeat
  after clock/counter translation. DT/BF countdowns additionally prove the sole
  changing counter and stop before its zero exit. Sound retirement positions use
  a compact periodic sequence, bounded independently of fractional PLL phase.
- Cache-local clocks and retained IF words use individual cells; rollback keeps
  an explicit snapshot. Register-only specialization and in-place instruction
  trials did not demonstrate a material gain and were removed; at that checkpoint the burst
  executor always called the ordinary `Cpu::step` interpreter. The later block
  implementation is described in the continuation below.
- FRT advancement handles earlier plain increments arithmetically and retains
  the actual compare/overflow edge. The timer/SCI/WDT/DIVU event horizon is a
  countdown until the next event, invalidated by register writes and DIVU reads.
  BSC/UBC deadlines remain independently queried. A mixed transaction test checks
  cached deadlines against a fresh calculation after each operation.
- PCM activity queries reuse a derived summary until a KEYON/register write,
  reset or pipeline transition invalidates it. Actual voices, retained slots,
  waveform grants, synthesis and samples are unchanged.

An alternating three-run early-boot comparison of the timer/one-clock-wait
iteration against the preceding candidate measured median 3137.3 versus
2810.9 ms for 60 fields including Canvas (19.12 versus 21.35 fields/sec, 1.12×).
All recorded CPU, sound and framebuffer snapshots matched. This is a comparison
between intermediate optimized builds, not the original upstream baseline.
The separate scalar/copy and PCM-summary trials were approximately 1% or less;
those timings do not establish a repeatable independent throughput gain.

Current local validation:

| Check | Result |
| --- | --- |
| Complete working-tree native suite before compact periodic sound bookkeeping | Passed; 1231 tests, zero failures |
| Later cached-scheduler differential suite | Passed; 12 original scenarios, with complete CPU/pipeline, RAM, VRAM, framebuffer, audio, readiness and fault comparisons |
| Added compact retirement cutoff and all-phase PLL bound tests | Passed; 2 tests |
| Sound regressions before the later bookkeeping change | Passed; 122 tests |
| Native all-target Clippy and upstream-port Wasm Clippy | Passed, warnings denied |
| Upstream-port production Wasm build | Passed |
| Complete browser suite for the compact-bookkeeping runtime | Passed; 74 groups, aggregate/artifact checks, 268386 ms |
| Production browser cached scheduler | Passed; 15 original CPU/RAM/countdown, sound, video, fault and PLL scenarios against ordinary steps |
| Optional private firmware, after shared-RAM continuation change | Master/sound state and clocks matched ordinary steps at every field through field 250 |

The two later tests add independent arithmetic/cutoff evidence and do not change
production behavior. Firmware and private traces remain local. No commit, push,
PR, deployment or hardware-completion claim was performed.

### Active audio horizon follow-up (validation checkpoint)

The phase survey after the timer/compact-cycle iteration measured 20.76 fields/sec
for fields 0–60, 6.54 for 180–240 and 3.95 for 1200–1260, each including Canvas.
These are single exploratory samples, not acceptance against a paired baseline.
Private diagnostics then identified a conservative admission condition: active
PCM or a nonzero DSP program forced the main CPU back to short sound deadlines,
even when sound had no main interrupt route, DMA or shared-RAM interaction.

The revised guard validates all DSP instruction error conditions after program
writes. With MCIEB zero and no SCSP DMA, valid DSP/PCM work can commute with
cache-only SH-2 execution. Sound still runs every instruction, grant and sample;
a queued sound control write or RESET stops lookahead before its observable
phase. Invalid MPRO words, enabled interrupt routes, DMA, CD media and shared
sound-RAM transfers retain the detailed boundaries. This is independent-domain
scheduling, not audio suppression or a timing-accuracy mode.

An original active-PCM/DSP-memory guest compares complete CPU pipeline state,
sound CPU/RAM, DSP register banks, pixels and audio for three fields in both
clock modes. DSP validation vectors compare the guard with actual execution at
all 128 positions, including reserved bits, invalid input selectors, illegal
memory phases and live repairs. The browser differential inventory has 17 cases,
including cache-enabled original PCM and effects guests. The complete browser
suite passed all 74 groups (268173 ms). Native and Wasm Clippy passed. An optional
450-field private audit matched full master CPU/pipeline state, sound CPU and
clocks at every field, including active intro audio. No firmware is required by
the original tests or published in the patch.

The final paired menu measurement is recorded below. The 60 fields/sec target
remains unmet.

### Final scheduler refinement

The frame runner also coalesces between-instruction waits while the CPU cannot
issue before its existing ready time. It still uses the ordinary first
post-retirement advancement and does not return a field before that reference
contract. Cache-only bursts grant only an already accepted buffered write;
otherwise they preserve idle cycle-steal bookkeeping without repeating all
arbitration. Ordinary step/debugger behavior is unchanged.

Three alternating cold early-boot pairs measured median 2801.3 versus 2729.0 ms
(21.42 versus 21.99 fields/sec, 1.026×), with equal recorded snapshots. Three
successive two-field windows of the original effects guest measured median
102.5 versus 67.9 ms (19.51 versus 29.46 fields/sec, 1.51×). The original store
loop showed no material gain in this refinement, demonstrating the workload
limit. These comparisons precede removal of the ineffective scalar experiments.

An exact rational timestamp-cache trial preserved all sound regression results
but measured 173.9 versus 176.7 ms on three original effects windows (0.984×).
It was removed. The original conversion arithmetic remains in production.
No accuracy-reduction mode, frame skipping or firmware-specific hook was added.

A single paired optional menu comparison before the last scheduler refinement
matched all recorded snapshots: 15298.6 versus 10451.0 ms over fields 1200–1260
(3.92 versus 5.74 fields/sec, 1.46×), including Canvas. Some independent test
work overlapped that exploratory run, so it is not the final isolated acceptance
measurement. The final isolated comparison is recorded below.

### Final isolated menu result

After all compilation and validation jobs stopped, three alternating successive
60-field windows over fields 1200–1380 measured the following medians, including
Canvas. The baseline is the preceding timer/compact-cycle build, before widening
the active-audio horizon; both use the same pinned upstream checkout and inputs.
Each corresponding end-field CPU, sound and framebuffer snapshot matched.

| Guest / interval | Baseline | Final runtime | Improvement |
| --- | ---: | ---: | ---: |
| Optional private BIOS menu, three 60-field windows | 15369.4 ms / 3.90 fields/sec | 10349.0 ms / 5.80 fields/sec | 1.49× |

The candidate's per-window 95th-percentile field times were 287.8, 287.7 and
287.3 ms; the slowest field was 290.3 ms. Sixty fields/sec requires about 16.67 ms
per field. The average needs a further 10.35× reduction, and the slowest sampled
field about 17.4×. **The requested 60 fields/sec goal is not achieved.** The
remaining instruction/bus-boundary and device-scheduling work needs substantially
more architectural improvement; these results do not establish game compatibility
or real-time stock firmware operation.

Final local checks on the adopted runtime, after removal of the ineffective
scalar and timestamp-cache trials:

| Check | Result |
| --- | --- |
| Complete working-tree native suite | Passed; 1234 tests, zero failures |
| Working-tree native all-target Clippy and upstream-port Wasm Clippy | Passed; warnings denied |
| Working tree and pinned-upstream port: production Wasm builds | Passed |
| Complete pinned-upstream browser inventory and aggregate verification | Passed; all 74 groups, 266911 ms |
| Cached scheduling in production Wasm | Passed; 17 original guests including active PCM/DSP, faults, DMA/peer fallbacks and PLL |
| Optional private BIOS: full master/pipeline, sound state and clocks against ordinary steps | Matched at every field through field 450 |
| Portable source-only patch against upstream `e69250e` | Applies cleanly with `git apply --check`; firmware and the older workspace initialization prototype are excluded |

The generated runtime in the working tree is rebuilt for local use. No commit,
push, PR or deployment was performed. Issue #17 remains an open hardware tracker.

The same final production runtime also passed three alternating cold 0–60-field
pairs: baseline median 2807.8 ms (21.37 fields/sec), candidate 2804.9 ms
(21.39 fields/sec), with matching recorded snapshots. This last refinement has
no material additional early-boot gain; the active-audio improvement is specific
to later workloads. These values are actual unthrottled Chrome throughput, not a
claim that the application meets real-time pacing.

### Continued throughput work (2026-11-09)

The preceding isolated result is an earlier checkpoint. Work continues toward
60 fields/sec; improvements below do not establish that target or close #17.
The reference scheduler, original guests and optional private measurements remain
separate evidence.

The adopted continuation adds:

- Buffered-store planning at the actual one-state admission boundary. The CPU
  uses the ordinary instruction semantics. Endian conversion, physical width,
  ownership, deferred faults and data publication still use `CpuBus` and the
  actual write buffer. Catch-up splits at an accepted data write's completion
  before subsequent texture/display acquisitions. Control writes keep their
  completion horizon; sound RAM remains excluded.
- Inline storage for the maximum four physical byte beats of a buffered longword,
  and for the 68000's two retained instruction words. Neither changes transfer
  order, retained values or the number/timing of external accesses.
- A register-only block executor sharing the reference ALU operations. It retains
  real IF words, cache replacement, decode readiness and multiplier clocks. All
  other instruction/pipeline work remains in the reference interpreter. DIV1 is
  eligible for cached execution, including Q/M/T and register aliases.
- Independent rotation acquisition and VDP1 back-buffer drawing. A pending
  six-state pixel captured before a swap retains its front-buffer deadline.
  Forced stops, erase, texture/table reads, end codes and physical port ownership
  remain observable at their normal phases.
- A conservative lower bound on drawing completion from the remaining dots and
  rows. Rectangular rows with no end-code exit can use their retained clipped
  width. The next command's full decode time remains in the bound. Cache bursts
  remain bounded by all actual device events, with caps of 1024 main clocks and
  512 instructions; a larger cap cannot cross those events.
- Whole-program release optimization (`lto = "fat"`, one code-generation unit).
  The default Wasm feature requirements are unchanged.

Paired Chrome comparisons, including Canvas and equal recorded snapshots:

| Workload / isolated change | Before | After | Ratio |
| --- | ---: | ---: | ---: |
| Original RAM store loop: store planning | 12.99 fields/sec | 23.77 fields/sec | 1.83× |
| Optional firmware 0–60: store planning | 22.61 fields/sec | 27.85 fields/sec | 1.23× |
| Optional menu 1200–1380: rotation synchronization, before later renderer work | 6.27 fields/sec | 11.62 fields/sec | 1.85× |
| Original unrolled division: shared blocks and release optimization | 33.50 fields/sec | 129.76 fields/sec | 3.87× |
| Original combined scene: continuous pixel runs | 21.26 fields/sec | 24.95 fields/sec | 1.17× |
| Original combined scene: inline 68000 prefetch | 24.82 fields/sec | 26.21 fields/sec | 1.06× |
| Original RAM store loop: inline transfer payloads | 24.84 fields/sec | 26.31 fields/sec | 1.06× |
| Original combined scene: remaining-drawing bound and wider burst caps | 26.34 fields/sec | 32.31 fields/sec | 1.23× |
| Original combined scene: rectangular-row bound | 32.76 fields/sec | 35.90 fields/sec | 1.10× |

These are separate alternating three-run comparisons between intermediate
builds. Ratios cannot be multiplied into an unmeasured final result. The larger
horizon did not improve cold startup: its paired comparison stayed around
28.6 fields/sec. The isolated full-menu checkpoint and complete checks are recorded below.

Trials without a useful isolated gain were removed: extended waiting-CPU sound
lookahead, per-line instruction reuse, display storage transposition/reuse,
individual display-latch Cells, redundant pixel-division special cases, boxed
CPU fault status, and SIMD-only builds. Default feature requirements and the
public CPU fault-status representation remain unchanged.

The new original fixture combines a register/division loop, live RBG0 acquisition,
cyclic VDP1 texture drawing and the authored SCSP effects program. Regenerate and
measure it without personal firmware:

```sh
python3 examples/build-runtime-scene.py --check --binary target/runtime-scene.bin
sh scripts/build-web.sh
BROWSER_CHANNEL=chrome node scripts/benchmark-runtime.mjs \
  --bios target/runtime-scene.bin --skip 5 --frames 15 --runs 3 --draw --continuous
```

`--bios` here loads the original fixture ROM, not proprietary firmware. The
source and hex bytes are in `examples/runtime-scene.s` and `.hex`. The shared
native scheduler comparison and production browser comparison include that
combined workload. Existing literal video, sound, DMA, reset and bus-access
oracles remain required; throughput snapshots do not replace them.

Native evidence added in this continuation covers every register-only encoding
against complete ordinary CPU/pipeline state, store widths and live BSC endian/
bus-width changes, continued drawing with rotation, and pending translucent
publication across a framebuffer swap. Pixel-run comparisons alternate both
physical port owners and include end-code and six-state effects; every predicted
observable bound is checked against actual single-clock completion.


#### Validated continuation checkpoint

After validation jobs stopped, three alternating successive menu windows over
fields 1200–1380 matched all recorded snapshots. The baseline is the runtime at
the start of this continuation: median 10163.0 ms / 5.90 fields/sec. The candidate
measured 4848.2 ms / 12.38 fields/sec, a 2.10× improvement, including Canvas.
The target still needs about 4.85× additional throughput. **60 fields/sec is not
achieved.**

The complete native suite passed 1242 tests. Both production builds succeeded;
native all-target and Wasm Clippy passed with warnings denied. The complete
browser inventory passed all 74 groups and its aggregate checks; its cached
scheduler comparison covered 22 original workloads. An optional 450-field audit
matched full master/pipeline state, sound CPU state and clocks at every field.
The private audit is supplemental; the original combined guest and existing
hardware oracles run without personal firmware.

#### Stack transfers, ready-time retries and normal display dependencies

The next increment admits the six system/control stack loads, six stack stores
and RTE through the existing instruction interpreter. Special stores are limited
to work RAM. A change to SR.I ends the burst before another instruction can
observe a different interrupt mask. Planned stores update local replacement
state at acceptance; real publication precedes committing final replacement
state. Younger IFs see accepted cache writes while already retained instruction
words keep their earlier values. Post-acceptance IF tails still grant and publish
each external beat at its normal boundary.

When an existing hardware wait reaches CPU readiness, the frame runner retries
one cached instruction before returning to instruction replay. This retains
ordinary stepping's completion contract when the wait crosses a field boundary,
as well as the existing bounded yield. Public debugger stepping is unchanged.

Normal display acquisition omits dependency traversal for disabled vertical-cell
scrolling and for bitmap pattern names. Enabled paths still resolve and retain
their physical operands at the same slot. A literal three-path comparison checks
the complete read history, retained operands, samples and rendered pixels,
including VRAM writes and live dependency changes between acquisition edges.

Separate alternating three-run comparisons, with Canvas and equal recorded
snapshots, measured:

| Workload / increment | Before | After | Ratio |
| --- | ---: | ---: | ---: |
| Original stack/RTE guest: stack transfers and ready-time retry | 14.37 fields/sec | 24.54 fields/sec | 1.71× |
| Optional firmware 0–60: stack transfers and ready-time retry | 28.68 fields/sec | 30.07 fields/sec | 1.05× |
| Original combined scene: unused display dependencies | 34.67 fields/sec | 35.27 fields/sec | 1.02× |
| Optional menu 1200–1380: unused display dependencies | 12.05 fields/sec | 12.42 fields/sec | 1.03× |

The original stack guest is in `examples/runtime-stack.s` and `.hex`. Native
comparisons exercise all thirteen memory/control forms, self-modifying successor
fetches versus retained IF words, and ready-time waits crossing a field edge.
The browser differential inventory includes this guest as its 23rd case.

Additional trials were removed after measurement: extending scalar blocks across
preceding load hazards, a specialized cached MOV-load executor, bit-filtered SCSP
interrupt selection, repeated VDP1 texture-address memoization, and shared VDP2
acquisition storage. These produced approximately 0–2% gains or regressions in
the measured original workloads. Binaryen 127 `wasm-opt -O4 --converge` improved
cold startup by 2.4% but did not improve the combined scene; it is not a build
dependency. No frame, guest instruction, transfer or synthesis work is dropped.


#### Final local result for this increment

After all validation jobs stopped, three alternating successive 60-field menu
windows over fields 1200–1380 matched every recorded corresponding snapshot.
The comparison uses the same pinned upstream checkout and controller inputs;
Canvas presentation is included. The continuation-start runtime measured median
10302.0 ms / 5.82 fields/sec; the final candidate measured 4827.1 ms /
12.43 fields/sec, a 2.13× improvement. Candidate 95th-percentile field times were
116.4, 116.7 and 116.6 ms. **The requested 60 fields/sec is not achieved**: average
throughput still needs another 4.83× improvement, and the sampled slow fields are
well beyond the 16.67 ms real-time budget.

The final candidate passed all 1245 native tests, native all-target and Wasm
Clippy with warnings denied, and formatting checks in both source trees.
Both working-tree and pinned-upstream production Wasm builds succeeded.
All 74 browser groups and aggregate/artifact checks passed (41 scenario groups,
33 shared groups); the cached scheduler covered 23 original workloads.
The existing fixture reproduction suite and original combined-scene generator
also passed. The portable source patch applies cleanly to the pinned upstream.
The earlier 450-field private audit belongs to the previous checkpoint; this
increment adds original full-state stack/fetch/field-edge comparisons and paired
optional firmware snapshots, without claiming a new full private audit.

A fresh optional menu profile before removal of the ineffective load experiment
continues to show work spread across CPU/bus scheduling, display acquisition and
sound processing. A compiler flag or one isolated hot function does not account
for the remaining gap. No general game/stock-menu compatibility or hardware
completion is established. All firmware and private observations remain local.
No commit, push, PR or deployment was performed; #17 remains open.


The rebuilt working-tree application independently measured median 2046.2 ms /
29.32 fields/sec across three cold 0–60-field runs with Canvas. This is a local
working-tree observation, separate from the pinned-upstream paired comparison.

The same working-tree application also completed three continuous menu windows
at fields 1200–1380 with the same controller inputs: median 4787.9 ms /
12.53 fields/sec, including Canvas. Its 95th-percentile field times were
115.9, 116.1 and 116.6 ms. Thus the rebuilt local application also remains below
60 fields/sec; the upstream-copy speedup is not presented as a working-tree
baseline comparison.


### Passive status reads and transactional sound evaluation

This continuation admits side-effect-free EDSR/LOPR polling through a private
BSC protocol model, bounded before drawing completion, frame changes and other
CPU-visible events. Physical byte/word beats, endian and bus-width controls,
waits and protocol state are preserved. The original draw operation still
produces END and its interrupt; the optimization does not fabricate completion.

Slow read retirements can exceed the independent sound domain's control-write
cutoff. A sound checkpoint retains the synthesis/CPU/controller state and uses
physical-byte RAM undo records, allowing selection of an earlier CPU prefix.
An output-ring undo record retains only overwritten samples rather than copying
the entire host audio queue for each checkpoint. Compact sound replay entries
keep original error diagnostics in a separate indexed list. DSP zero words use
the original signed accumulator equation, with inert slots skipped only when
all other synthesis, memory and distributed slot requirements permit it.

An original polling guest and a combined polling/rotation/drawing/effects guest
exercise the optimization without firmware. Focused differential tests cover
both PLL domains, 16/32-bit bus configuration, endian controls, word/long loads,
real draw completion and PTMR restart, sound RAM/DSP writes and rollback,
queued control/reset/fault boundaries, and empty/partial/full/wrapped/overrun
host audio queues. A literal zero-word DSP decoder compares full private state.

Measured alternating production-Wasm comparisons with Canvas and matching
recorded snapshots:

| Increment / workload | Before | After | Ratio |
| --- | ---: | ---: | ---: |
| Transactional sound and address planning: original combined polling scene | 18.23 fields/sec | 35.96 fields/sec | 1.97× |
| DSP zero specialization: original combined polling scene | 35.96 fields/sec | 36.78 fields/sec | 1.02× |
| Passive reads, sound checkpoints and partial address planning: optional menu | 12.57 fields/sec | 13.92 fields/sec | 1.11× |
| Output-ring undo and compact sound replay: optional menu | 13.62 fields/sec | 14.03 fields/sec | 1.03× |

Each row compares its own saved runtime pair; independent medians from different
comparisons are not a cumulative before/after ratio. Menu samples are successive
60-field windows over fields 1200–1380 with identical controller events.
A native 120-field sample after the same initialization measured 19.12
fields/sec, including framebuffer production, so the remaining limitation also
exists outside Wasm. This native sample used the subsequently rejected VDP2
address-retry experiment and is not a final-runtime measurement.

Further experiments were removed despite functional parity: VDP1 command-chain
status lookahead measured 1.014×, exact incremental sound-clock conversion
measured 0.982×, and pending-request/within-tile VDP2 address reuse measured
0.994× in the optional menu. They did not establish a useful throughput gain.
The current profile spreads sampled self time across bus scheduling (28.4%),
sound/68000 processing (18.8%), VDP2 (16.5%), SH-2 (11.8%), machine scheduling
(8.3%) and VDP1 (7.3%). In that 60-field sample, emulation took 4232 ms while
Canvas/audio extraction took 10 ms. Categories depend on compiler inlining and
are diagnostic samples, not exact component accounting.

**60 fields/sec remains unmet.** Later increments and their measured scope are
recorded below; the earlier full-suite checkpoint does not validate later changes. No hardware completion or general stock-firmware
compatibility is claimed. No commit, push or publication is authorized.


### Rotation, normal bitmaps, ROM execution and WRAM stores

The rotation path caches decoded matrix operands for the current parameter,
line and density. Products retain their original individual rounding, and live
per-dot coefficient overrides still apply. Table/line reloads invalidate the
cache; debugger decoding continues to use live operands.

Cache-disabled execution in the BIOS address range can use the same bounded
BSC sequence for instruction fetches and ROM data reads. Aligned 32-bit physical
IF reads retain their second halfword; actual waits, endian controls and protocol
history are preserved. Stores and unsupported operands return to the ordinary
arbiter. This improves an original uncached division guest substantially but
showed no cold-firmware benefit in its paired trial.

Unit-step normal bitmaps resolve coordinates once per acquisition edge and
consume retained physical words directly. The path retains the real per-bank
commands and grants, captured dot operands and source groups. A literal three-path
oracle compares reads, retained words, samples and pixels, including fractional
scroll, wrapping, non-unit vertical scaling and between-edge memory/register
writes. Other modes use the existing dependency path.

The CPU planner can continue after isolated WRAM stores, up to sixteen writes
within the existing event horizon. Its private BSC sequence preserves each
single-entry-buffer wait and physical beat. Ordered cache overlays feed younger
reads and IF, while already retained instruction words remain unchanged and
cache-through writes retain stale cache aliases. Only when no admitted master
can observe intermediate WRAM contents are completed earlier payloads published
together. The last accepted store uses the original arbiter, including a pending
external tail. A previously accepted final beat drains through the real scheduler.
VRAM, sound RAM and control writes do not use deferred WRAM publication.

Separate alternating three-run comparisons, including Canvas and equal recorded
guest snapshots, measured:

| Increment / workload | Before | After | Ratio |
| --- | ---: | ---: | ---: |
| Decoded rotation operands: original combined scene | 39.77 fields/sec | 40.84 fields/sec | 1.03× |
| Uncached ROM sequence: original division guest | 31.46 fields/sec | 156.25 fields/sec | 4.97× |
| Unit bitmap acquisition: original normal bitmap/effects scene | 66.57 fields/sec | 78.00 fields/sec | 1.17× |
| Unit bitmap acquisition: optional menu | 14.21 fields/sec | 14.56 fields/sec | 1.02× |
| Multiple WRAM stores: original memory-writing loop | 22.78 fields/sec | 42.11 fields/sec | 1.85× |
| Multiple WRAM stores: optional menu | 14.30 fields/sec | 15.02 fields/sec | 1.05× |
| WRAM overlay address bound: original memory-writing loop | 41.38 fields/sec | 43.06 fields/sec | 1.04× |

These are distinct saved-runtime pairs, not a cumulative speedup. The menu
samples cover successive 60-field windows at fields 1200–1380. Fast original
workloads do not demonstrate 60 fields/sec for the firmware/menu workload.
Native differential cases additionally compare complete CPU/pipeline state,
main clocks, BSC state, RAM, retained IF and cache bytes at every batch across
224 combinations of PLL, WRAM bank, cache-through alias, bus width, endian
and ordinary/SDRAM/DRAM/pseudo-SRAM timing and row settings.
They require multiple stores actually to execute within one batch.

Broader independent sound-control admission was removed after only 1.002×
additional menu throughput; the conservative control-write barrier remains.
An explicit rotation-capture callback refactor was also removed after no
improvement in the original bitmap workload. Replacing PCM operand shifts with
a seven-stage ring passed a literal-shift oracle but improved the original
combined polling scene by only 1.006×, so it was removed too. The validated checkpoint below records the final retained source; further
performance evaluation continues.


### Wasm inlining

The web build's default LLVM inline threshold is 1000, allowing hot CPU/bus
helpers to simplify together before Wasm tiering. Explicit caller `RUSTFLAGS`
(including an empty value) override this default. This does not change native
release settings or emulated work.

Against the previous default, three alternating successive optional menu
windows with Canvas and matching snapshots measured 14.97 to 16.38 fields/sec
(1.09×). The original combined polling scene measured 36.38 to 42.27 fields/sec
(1.16×) in its own comparison. Raising the threshold to 5000 improved that
original scene another 5% but reduced menu throughput by about 2%; it was not
adopted. A threshold of 20000 more than tripled the default Wasm size and added
only 1.2% over 5000 in the original scene, so it was also discarded. A size-first
Rust optimization profile reduced original-scene throughput to 0.68×.

These trials support the selected build setting, not a claim of 60 fields/sec.


### Validated WRAM and Wasm checkpoint

The selected source passed all 1258 native release tests and all 74 browser groups,
including 27 original cached-scheduler comparisons. Native all-target and Wasm
Clippy passed with warnings denied; both source trees passed formatting and
production Web builds. The working tree independently passed all 803 library
tests, including the 224-setting memory-interface comparison and explicit
interrupt-recognition state equality. The 58-file portable performance patch
applies cleanly to the pinned upstream and reproduces the selected file contents.
These are local results, not hosted CI or hardware-completion evidence.

After validation jobs stopped, the rebuilt working-tree application was compared
with its saved previous checkpoint. Each row alternates three corresponding
60-field runs and includes Canvas; every recorded corresponding guest snapshot
matches. The menu uses the same controller events and successive windows over
fields 1200–1380. The cold comparison resets each run and measures fields 0–60.

| Working-tree workload | Previous checkpoint | Selected build | Ratio |
| --- | ---: | ---: | ---: |
| Cold initialization, fields 0–60 | 29.13 fields/sec | 38.42 fields/sec | 1.32× |
| Menu, fields 1200–1380 | 12.21 fields/sec | 16.47 fields/sec | 1.35× |

Menu candidate 95th-percentile field times are 105.0, 104.8 and 105.3 ms.
**60 fields/sec is still unmet**: the menu needs another 3.64× average throughput,
and slow fields remain well beyond the 16.67 ms real-time budget. This checkpoint
is a tested basis for further work. No stock-firmware/menu compatibility or
hardware-completion claim follows from these selected measurements; #17 stays
open. No commit, push, PR or deployment was performed.


The subsequent standard-profile check exposed two checkpoint comparisons where
admission's debug assertion populated the DSP-validity memo before its snapshot.
The snapshot now precedes this diagnostic validation, retaining the original
memo on rollback in debug and release builds alike. The existing full-state
rollback comparisons remain unchanged. Standard-profile validation now also passes all 1258 tests and the working-tree
library's 803 tests. Both regenerated production Wasm binaries are byte-for-byte
identical to the browser-validated/measured checkpoint, so the existing production
browser and throughput evidence applies to this diagnostic fix.


### Elapsed sound barriers and visible-image composition

The sound replay adapter now completes an internal retirement barrier immediately
when its real target clock has already elapsed and no older operation is pending.
An identical recorded barrier still consumes its journal entry. Future internal
waits, data cycles, trace processing, interrupts and faults retain the existing
scheduler path. Original arithmetic, trace, reset, STOP/IRQ, MOVEM and bus-error
programs compare the optimized path with literal barrier replay at multiple
advancement sizes, including physical RAM traces and synthesis/output state.

The original combined scene previously stopped its sound CPU after 56
instructions. `examples/runtime-poll-sound-busy-scene.s` and `.hex` keep that
source-authored sound loop running, making active sound-CPU performance measurable.
Generate and verify it without firmware:

```sh
python3 examples/build-runtime-scene.py --poll --sound-busy --check --binary target/runtime-poll-sound-busy.bin
BROWSER_CHANNEL=chrome node scripts/benchmark-runtime.mjs --bios target/runtime-poll-sound-busy.bin --frames 30 --runs 3 --skip 5 --continuous --draw
```

Register ALU instructions can retire after their ordinary instruction-fetch and
writeback-interlock phases, avoiding the remaining operand/control dispatch.
Their shared ALU semantics, delayed target, counters, inhibition flags and clocks
are preserved. An exhaustive encoding comparison covers seven pipeline/status
contexts and compares the entire private CPU plus fetch, wait, break and discard
traces with the original dispatch tail.

VDP2 keeps one priority rank when calculation is disabled and two for ordinary
calculation. Extended calculation and horizontal gradation keep all four ranks.
For one/two-rank composition, register priorities and the special-priority low-bit
range give an upper bound for each background. Candidates are ordered by that
bound, including the existing screen tie precedence. A screen's RGB conversion
can be omitted once it cannot enter the required ranks. Sprite window and shadow
information is still decoded. All clocked normal/rotation VRAM acquisitions,
retained operands and display edges continue through the existing sequencer.
A register write flushes the preceding beam prefix before changing the bounds.

The literal four-image compositor remains a test oracle. It matches pixels and
gradation history across 11,520 original settings spanning normal backgrounds,
both rotation screens, sixteen sprite types, priority ties, special priorities,
color windows, line color, offsets, shadows, additive/second-ratio calculation,
extended calculation and gradation. The rotation cases require actual samples
from both independently configured parameter tables and the fixed RBG1 banks.

| Distinct saved-runtime comparison | Before | After | Ratio |
| --- | ---: | ---: | ---: |
| Elapsed sound barriers: original active-sound scene | 38.18 fields/sec | 39.23 fields/sec | 1.028× |
| Elapsed sound barriers: optional menu | 16.62 fields/sec | 16.85 fields/sec | 1.014× |
| Register ALU retirement: optional menu | 17.04 fields/sec | 17.26 fields/sec | 1.013× |
| Visible-image composition: original active-sound scene | 39.42 fields/sec | 42.11 fields/sec | 1.068× |
| Visible-image composition: optional menu | 17.21 fields/sec | 18.02 fields/sec | 1.047× |

These are separate alternating runtime pairs, not cumulative factors. Each menu
pair covers three successive 60-field windows at fields 1200–1380 with the same
controller events and Canvas transfer. Corresponding recorded guest snapshots
match. The final composition pair's candidate p95 times were 97.7, 97.9 and
97.9 ms. **60 fields/sec remains unmet**: even its average needs another 3.33×
throughput, and its long frames require a larger reduction.

Removing lower priority ranks without omitting hidden RGB conversion regressed
the menu by about 0.7%; it was not selected on its own. Other discarded trials
included persistent cache-loop proofs, retained future sound-retirement state,
a separate branch-retirement path and outlining operand dispatch. They passed
focused functional comparisons but did not improve the target workload enough.
An additional Wasm tail-call build changed only cold/diagnostic call sites;
All inspected CPU, sound, video and scheduler function bodies were identical, so the build
feature was not adopted.

Current validation for these retained increments:

- Standard native library: 802 passed; working-tree library: 806 passed.
- Native all-target and Wasm Clippy passed; production builds passed.
- Browser: all 74 groups passed with two workers in 242,490 ms, including 28
  original cached-scheduler cases. The comparator cleanup emitted byte-identical
  JavaScript and Wasm artifacts to the browser/throughput-tested build.
- Full standard native validation: 1,261 passed across 110 result groups, retaining
  debug assertions and overflow checks.

The working-tree application was also rebuilt and compared with the saved
Round 5 working-tree runtime. Each pair uses three alternating Canvas runs and
requires equal recorded guest snapshots; cold runs reset independently, while
the menu runs are successive windows at fields 1200–1380.

| Working-tree application | Saved earlier runtime | Current runtime | Ratio |
| --- | ---: | ---: | ---: |
| Cold initialization, fields 0–60 | 29.61 fields/sec | 39.90 fields/sec | 1.35× |
| Menu, fields 1200–1380 | 12.86 fields/sec | 18.86 fields/sec | 1.47× |

The working-tree menu's p95 times were 92.5, 93.3 and 94.2 ms. **The working-tree
application still does not reach 60 fields/sec**: its average needs another 3.18×
improvement. These application results are distinct from the isolated upstream
runtime comparisons above.

Related to #17. The firmware observations supplement
original-guest evidence; they do not establish stock-menu/game compatibility or
hardware completion.


### Cached instruction metadata and quiescent write queues

The private cached CPU attempt uses the shared interpreter with a discarded-error
policy. An unsuccessful attempt restores its private CPU/cache state; ordinary
execution still supplies the complete fault diagnostic. Register-only ISA
classification uses a 64 KiB table generated from the literal decoder. A separate
512 KiB table holds instruction timing, dependency masks and control flags.
Neither table contains guest code. Exhaustive comparisons retain the literal
classifiers and check every opcode, previous load destination, split and
forwarding state.

The frame runner can resume a bounded burst after a hardware wait within the
same field. If the wait crosses the field boundary, it completes one instruction
as before. The frame instruction budget counts the number actually retired.
The single-step interface retains its existing completion behavior.

The isolated WRAM write plan also accepts VDP1 command/texture RAM while VDP1 is
stopped. The 16-bit video bridge, BSC bus width, endian setting, original
first/last signals and pending write-buffer phases remain part of the plan.
An accepted multi-phase data write can drain before another cached store: a
private BSC preview computes the available time and protocol state, while real
board catch-up still grants and publishes each already-accepted continuation at
its clock. Earlier writes from a new isolated prefix are materialized only where
no admitted reader can observe their intermediate values; the final write uses
the ordinary acceptance/publication path. Active VDP1, framebuffer, VDP2 VRAM,
CRAM and control writes do not gain this multi-store permission. Peer CPUs, DMA,
interrupt, blanking, refresh and sound horizons retain their existing bounds.

Scanout now renders directly into its existing RGBA buffer. Reused black pixels
overwrite all four channels, and unsupported configurations preserve the already
rendered prefix. The allocated debugger/snapshot rendering API remains available.

Paired production-Wasm measurements used three alternating runs and compared
recorded guest snapshots. Values below are fields/sec and include Canvas:

| Comparison | Baseline | Candidate | Ratio |
| --- | ---: | ---: | ---: |
| Original VDP1 write loop: remaining-phase preview versus preceding candidate | 18.73 | 93.11 | 4.97× |
| Original WRAM loop: this checkpoint versus preceding verified checkpoint | 51.33 | 52.20 | 1.017× |
| Original active-sound scene: same checkpoint comparison | 42.05 | 42.19 | 1.003× |
| Working-tree cold initialization, fields 0–60: same checkpoint comparison | 38.89 | 39.99 | 1.028× |
| Working-tree menu, fields 1200–1380: same checkpoint comparison | 17.79 | 18.35 | 1.031× |

The large write-loop gain does not carry over to the optional firmware menu.
An incremental menu comparison of the remaining-phase preview measured 0.997×;
the full retained checkpoint improved the working-tree menu by about 3.1%.
Absolute rates vary across sessions, so compare the paired baselines rather than
combining rates from different sessions. **The BIOS menu still misses 60
fields/sec**: this working-tree sample needs another 3.27× average throughput,
and its candidate p95 times were 95.5, 95.6 and 95.7 ms.

The original write workload is reproducible without personal firmware:

```sh
BROWSER_CHANNEL=chrome node scripts/benchmark-runtime.mjs --vdp1-stores --skip 5 --frames 30 --runs 3 --continuous --draw --baseline /path/to/baseline/pkg
cargo run --locked --release --example runtime_benchmark -- --vdp1-stores --frames 30 --runs 3 --draw
```

The option changes the original loop's destination to VDP1 RAM; it cannot be
combined with `--bios`. Both benchmark outputs include the captured command word.

Validation for this checkpoint:

- Full standard native suite: 1,264 passed across 110 result groups. Working-tree
  library: 809 passed. Native all-target and Wasm Clippy passed with warnings denied.
- The new store oracle covers 120 valid combinations of bus width, endian,
  physical/bypass alias, byte/word/long access, PLL and active/stopped VDP1. Every
  stopped case actually uses multiple stores, including an already-queued
  multi-phase write; active cases retain serial behavior. CPU, RAM, IF state and
  complete BSC state match ordinary execution at each compared boundary.
- Full browser suite: all 74 groups passed in 243,892 ms, including 30 original
  cached-scheduler cases and command-RAM comparisons. Public native/browser
  benchmark options also passed one-field functional smoke runs.
- Both production builds, formatting, JavaScript syntax and patch whitespace
  checks passed. A compact per-pixel acquisition representation and a packed
  private memory-result representation were discarded after paired measurements.

Related to #17. These throughput checks leave the wider hardware acceptance
criteria open and do not establish stock-firmware or commercial-game compatibility.


### Cached admission and clock scheduling

The next local checkpoint accepts a scalar block when its preceding load metadata
has already been consumed by a split IF. A retained MA/EX clock still goes through
ordinary issue. The first successful scalar clears the spent pipeline metadata;
a rejected block leaves it untouched. An exhaustive comparison covers every
scalar encoding, 15 incoming contexts and one/three-instruction limits against
the original dispatch path, including retained overlap, delay slots and faults.

Cached instruction eligibility and store width now come from a 64 KiB table
generated from literal ISA classifiers. All 65,536 entries match those classifiers.
Decode-only cache peeks preserve hit/alignment/alias checks while avoiding a copy
of the 64-entry replacement array. These peeks do not alter cache replacement.

The sound scheduler retains the known integer DSP tick within one advancement,
rather than converting its rounded reference deadline back to a tick. It
reevaluates slot eligibility after CPU/control/DRAM changes and preserves an
unprocessed DSP edge when reset has priority at the same deadline. Standard
native checks compare each planned deadline with the absolute converter. An
already settled sound lookahead also needs no second zero-clock advancement;
restored checkpoints and pending control/reset work keep the ordinary call.
Focused tests compare MIDI, timers, RAM/DSP writes, reset, control changes and
subsequent execution with the literal zero-clock follow-up.

Measured working-tree production builds, with Canvas and matching CPU, sound,
clock, exception and image snapshots:

| Optional BIOS workload | Previous checkpoint | This checkpoint | Ratio |
| --- | ---: | ---: | ---: |
| Cold fields 0–60 | 41.06 fields/sec | 43.07 fields/sec | 1.049× |
| Successive menu windows 1200–1380 | 19.13 fields/sec | 19.99 fields/sec | 1.045× |

Both rows use three alternating 60-field samples from the same session and
saved working-tree artifacts. The menu's p95 frame times remain 86.8–87.6 ms.
Individual comparisons found 1.017× for spent-WB admission, 1.011× for known DSP
ticks and 1.010× for opcode eligibility. Inactive-device guards, zero-clock
follow-ups and read-only cache peeks had little or no isolated menu effect.
Those individual ratios come from separate pairs and are not cumulative rates.

Validation: 1,268 standard native tests across 110 result groups passed, with
813 working-tree library tests. All 74 browser groups, including 30 cached
scheduler cases, passed in 236,878 ms. Native all-target and Wasm Clippy,
production builds, formatting and JavaScript syntax checks passed. Longer VDP1
command horizons, including invalidated command-preview reuse, were discarded
after slower paired BIOS measurements despite their passing boundary oracles.

**60 fields/sec remains unmet:** the measured menu still needs about three times
the average throughput, with a larger improvement needed for its slowest frames.
Related to #17; hardware-completion and general firmware compatibility criteria
remain open. No commit, push or publication is part of this checkpoint.


### Retained PCM operands and isolated WRAM updates

The next checkpoint moves small PCM stage tokens through OP1–OP7 while active
voices retain their operands in a fixed seven-entry pool. Inactive voices still
advance LFOs and perform stack and DSP publication at their original edges.
Captured inhibition and routing survive later register writes. Adding a zero
sample still normalizes the DSP's signed 20-bit MIXS value. No voice, sample or
hardware clock is omitted. A test-only full-operand mode compares every stage
through key-on/off, live writes, slot 31, reset and checkpoint cloning; the
existing physical DRAM and interpolation vectors remain independent checks.

For an isolated WRAM store with no pending peer or external transfer, bus
acceptance and each physical publication retain their absolute clocks. Devices
that cannot read WRAM advance once over the admitted interval. DMA, peer CPU,
refresh, interrupt and raster events still bound that interval. This change
preserves the actual write-buffer and BSC grant protocol. Independent catch-up
without a transfer also avoids polling unchanged IRQ pins; standard native
checks assert that both source requests remain identical across each such span.
VDP1 retains its large drawing state in one allocation per command, reducing
copies when a pixel phase temporarily takes and restores that state. Cached
retirement vectors reuse their allocation across bursts.

Three alternating 60-field samples with Canvas, using actual working-tree
builds and matching CPU, sound, clock, exception and image snapshots, measured:

| Optional BIOS workload | Previous checkpoint | This checkpoint | Ratio |
| --- | ---: | ---: | ---: |
| Cold fields 0–60 | 42.56 fields/sec | 44.14 fields/sec | 1.037× |
| Successive menu windows 1200–1380 | 19.44 fields/sec | 20.13 fields/sec | 1.036× |

Menu p95 frame times remain 86.2–86.4 ms. Separate upstream-port comparisons
measured 1.011× for vector reuse, 1.018× for PCM tokens, 1.018× for WRAM device
catch-up, and 1.024× for drawing-state retention plus IRQ polling. These separate
ratios are not cumulative rates. Raster check hoisting, native-word VDP2
registers, priority-order reuse and broader write-buffer catch-up were discarded
after measurements showed no gain or regressions.

Validation: 1,269 standard native tests across 110 result groups, 814 working-tree
library tests, native all-target Clippy and Wasm Clippy passed. All 74 browser
groups, including 30 cached scheduler cases, passed in 233,421 ms. Source and
production-artifact hashes and an independently applied portable patch record
this checkpoint without including firmware data.

**60 fields/sec remains unmet:** menu throughput still needs another 2.98× on
average, and its slowest frames need a larger improvement. Sampling shows costs
spread across CPU admission, display acquisition, sound, drawing and device
updates. A bounded count also identifies successor instruction-cache misses as
a frequent reason for abandoning a cached attempt; cache-fill planning remains
future work. Related to #17; no hardware-completion or general firmware
compatibility claim, commit, push or publication follows from these checks.


### Cache-only execution across silent refresh

Captured display words now retain their address, nonzero transfer width and
physical data directly. Per-pixel entries no longer copy the normal port's
acquisition-group key. Normal retained groups still keep their key; rotation,
VRAM wrapping, physical read edges and word widths are unchanged.

An already cached instruction/data interval may cross a BSC refresh deadline
when refresh interrupts are disabled, the external bus is empty, and no peer,
DMA, self-refresh, recovery or other observable event intervenes. The real board
arbiter still executes every refresh request, grant and completion. The CPU
interval alone grows; guest clocks and external transfer timing are preserved.
A discovered store before the original deadline narrows both CPU execution and
bus planning back to that deadline. A later store ends the cache-only interval.
This preserves the existing mixed read/write path without planning writes over
an unmodeled refresh. The initially empty prefix also omits arbitration and IRQ
polling until an actual refresh edge; native checks assert unchanged IRQ sources.

The independent native oracle compares ordinary instruction boundaries across
two original guests, both PLL settings, three refresh periods and enabled/disabled
refresh IRQs. It checks full BSC state, grant ownership, remaining grant clocks,
CPU/cache state, RAM, sound and images. Required positive controls cross actual
refresh edges, mixed guests use real cached store acceptance, and enabled IRQs
retain the original horizon. Six additional browser controls cover fast/slow,
stopped and interrupting refresh plus mixed RAM writes, bringing the production
Wasm cached-scheduler inventory to 36 cases.

Three alternating 60-field comparisons of actual working-tree builds with
Canvas and matching CPU, sound, clock, exception and image snapshots measured:

| Optional BIOS workload | Previous checkpoint | This checkpoint | Ratio |
| --- | ---: | ---: | ---: |
| Cold fields 0–60 | 43.57 fields/sec | 49.36 fields/sec | 1.133× |
| Successive menu windows 1200–1380 | 19.92 fields/sec | 21.15 fields/sec | 1.062× |

Menu p95 frame times remain 86.6–86.9 ms. A separate 24-field diagnostic after
the primary measurements found a four-field pattern around 25, 45, 86 and 33 ms.
The six slow fields averaged about 262,252 main-CPU instructions, versus 237,549
for the other fields; that modest count difference does not explain the much
larger time difference. Sampled costs remain distributed across display
acquisition, CPU admission, sound, drawing and bus synchronization. These
profiled timings are diagnostics, not the primary throughput measurements.

Validation: 1,270 standard native tests across 110 result groups on the pinned
upstream port, 815 working-tree library tests, native all-target Clippy and Wasm
Clippy passed. The actual working-tree browser suite passed all 74 groups,
including 36 cached-scheduler cases, in 235,123 ms. An earlier exploratory serial
run timed out waiting for a UI reset; the isolated case and this final standard
suite passed. The cold benchmark emitted all six successful samples and its
complete matching-state JSON before its browser cleanup required interruption.

Sparse per-layer acquisition buffers, fixed cache allocation geometry, a DSP
zero-state scheduling extension, rotation-product recurrence and simple raster
interpolation shortcuts were discarded after gains were too small or negative.
Instruction-cache-fill planning remains parked after its earlier comparisons.

**60 fields/sec remains unmet:** menu throughput needs another
2.84× on average, and the slowest fields need a larger
improvement to fit 16.67 ms. Related to #17; hardware-completion and general
firmware compatibility criteria remain open. No commit, push or publication is
part of this checkpoint.

### Cached memory multiply-accumulate

A numeric-only diagnostic of the prior checkpoint found about 9,597 unsupported
cached-entry attempts in each slow menu field. Of those, 9,120 were `MAC.L`;
8,702 already had both operands in cache. No uncached-WRAM MAC operands were seen
among those classified entry attempts. This identified an omitted cached instruction class rather
than a reason to broaden external-memory admission.

`MAC.L` can now remain in an observer-bounded cached CPU burst when both operand
addresses are ordinary aligned cache hits. The second address includes the first
postincrement when Rn and Rm alias. The existing interpreter still performs the
reads, accumulator saturation, multiplier interlocks and permitted IF overlap.
At this checkpoint, cache misses and non-cacheable operands retained ordinary
scheduling; the following increment adds bounded WRAM refills.

The new native oracle compares every instruction boundary over both PLLs,
48-bit saturation, aliased/distinct operands, signed extremes, low/high RAM and
cache-bypass controls. It checks the complete CPU/pipeline, RAM, cache replacement,
BSC timing, ownership, pixels and PCM. Two original browser guests additionally
compare cached MAC operands and uncached fallback, increasing the cached-scheduler
inventory to 38. The existing multiplier timing guest also passed in Wasm.

Three alternating 60-field comparisons of the actual working-tree builds,
including Canvas and equal CPU, sound, clock, exception and image snapshots,
measured the following. Absolute rates vary between sessions; these are paired
comparisons within one session, not ratios against historical table rows.

| Optional BIOS workload | Previous checkpoint | MAC.L checkpoint | Ratio |
| --- | ---: | ---: | ---: |
| Cold fields 0–60 | 49.43 fields/sec | 49.71 fields/sec | 1.006× |
| Successive menu windows 1200–1380 | 20.74 fields/sec | 21.45 fields/sec | 1.034× |

The cold difference is too small to establish a useful startup improvement.
Menu p95 frame times decreased from 88.7–89.0 ms to 81.0–81.8 ms. Both benchmark
processes completed their samples, snapshot assertions and browser cleanup.
A separate upstream-port comparison of an original MAC-heavy CPU/drawing/sound
workload measured 11.45 to 42.97 fields/sec (3.75×); it does not represent general
game or BIOS-menu throughput.

Validation passed in the standard test profile: 1,271 native tests in each source
tree, including 816 working-tree library tests and 812 upstream-port library
tests. Native all-target and release-Wasm Clippy passed with warnings denied.
Both release Wasm builds passed the original guest checks. The actual working-tree
standard two-worker browser suite passed all 74 groups, including all 38 cached
cases, in 240,007 ms with matching aggregate artifact digests.

Tighter display-capture keys, merged display-edge iteration, untextured VRAM-write
batching, solid-color spans, broader sound lookahead and a separate SIMD build
were evaluated and left out after small gains or regressions. The retained change
adds only cached MAC admission and its regression evidence; guest clocks,
transfers, synthesis and rendering remain accounted for.

**60 fields/sec remains unmet:** the measured menu needs another 2.80× average
throughput, and its slow fields need a larger improvement. Issue #17 remains open;
this checkpoint does not establish hardware completion or general firmware
compatibility.

### Bounded WRAM cache refills

A numeric-only profile found about 2,385 initial and 2,044 subsequent high-WRAM
load misses per slow menu field. Previously each ended the cached CPU burst and
returned its line transfer to the ordinary scheduler. The scheduler now plans
these stable low/high-WRAM refills inside the same observer-bounded burst.

Each line still performs four physical longword reads, wrapping to the requested
longword last. The private BSC sequence preserves first/last signals, external
width splitting, byte order and elapsed clocks. Transactional cache-set versions
retain tags, contents and LRU; a rejected instruction or earlier sound-control
prefix discards its unaccepted tail. CCR.ID and CCR.OD independently control
instruction/data allocation, including two-way mode. Mixed writes, bypass and
peripheral accesses retain ordinary scheduling. The first physical read narrows
a cache-only refresh window to its original strict BSC horizon.

The native line-version oracle compares real fills, hits, eviction and rollback.
Instruction-boundary comparisons cover byte/word/longword loads and MAC.L over
both PLLs, low/high WRAM, bus width, byte order, replacement-disable and two-way
controls. Existing live-sound/control-prefix checks remain in force. Two original
browser guests repeatedly access eight conflicting WRAM lines, with data
replacement enabled/disabled; all 40 cached-scheduler cases match ordinary steps.

Three alternating 60-field comparisons of the actual working-tree builds, with
Canvas and equal CPU, sound, clock, exception and image snapshots, measured:

| Optional BIOS workload | MAC.L checkpoint | WRAM refill checkpoint | Ratio |
| --- | ---: | ---: | ---: |
| Cold fields 0–60 | 49.06 fields/sec | 48.81 fields/sec | 0.995× |
| Successive menu windows 1200–1380 | 22.07 fields/sec | 23.23 fields/sec | 1.053× |

Menu p95 frame times decreased from 78.3–78.5 ms to 72.7–73.1 ms. Cold throughput
changed by about -0.5%, within the baseline's sample spread; this does not
establish a startup gain or a material regression. Both comparison processes
completed their samples, snapshot assertions and cleanup. Absolute rates must be
compared within each pair, not against historical rows from another session.

A separate original guest, combining eight conflicting cache lines with live
sound and VDP1 drawing, improved from 23.99 to 47.70 fields/sec (1.988×) on the
upstream port. Its local source/ROM hashes are recorded with the checkpoint.
This deliberately memory-heavy result does not represent general game throughput.

Validation passed: 1,275 standard-profile native tests per source tree, including
820 working-tree and 816 upstream-port library tests; native all-target and
release-Wasm Clippy with warnings denied; both release builds; and all 74 standard
working-tree browser groups in 244,585 ms with matching aggregate artifact
digests. The upstream-port focused hardware-boundary, load and multiplier browser
checks also passed. No firmware is required for the original regression guests.

**60 fields/sec remains unmet:** measured menu throughput still needs another
2.58× average improvement, with a larger reduction needed for slow fields.
Issue #17 remains open. These results establish neither hardware completion nor
general firmware compatibility. No commit, push or publication is part of this
checkpoint.

### Binaryen postprocessing

Every `sh scripts/build-web.sh` build runs Binaryen 127 `wasm-opt -O4` after
wasm-bindgen. The build requires the measured optimizer version and fails early
with installation instructions if it is missing or mismatched. CI installs the
pinned official archive and checks its SHA-256 before building. No optimization
option is required, and there is no silent unoptimized fallback or build-time
download. The existing sign-extension, mutable-global, saturating-conversion,
bulk-memory, reference-type and multivalue features are retained. No fast-math or
trap-relaxing option is used. The output is replaced only after success, and
failure removes temporary output. See [tool setup](setup.md#build-and-serve-the-browser-client).

The measurements below were collected while this step was initially opt-in. The
standard build now produces the same measured artifact without an environment
variable.
The measured working-tree build is byte-identical to the Root-derived
artifact measured and checked here. Its Wasm size decreases from 1,879,797 to
1,672,104 bytes. In a separate same-session pair against the WRAM-refill build,
three alternating menu windows measured 23.22 to 24.04 fields/sec (1.035×), with
p95 72.3–73.0 ms versus 69.5–70.3 ms. This is an incremental comparison; ratios
from separate sessions must not be multiplied into a claimed combined gain.

The following direct same-session comparison measures both retained increments
against the pre-refill MAC.L checkpoint. It uses three alternating 60-field
samples per build, Canvas presentation and equal guest CPU, sound, clock,
exception and image snapshots:

| Optional BIOS workload | Pre-refill checkpoint | Refills + Binaryen | Ratio |
| --- | ---: | ---: | ---: |
| Cold fields 0–60 | 49.51 fields/sec | 50.33 fields/sec | 1.016× |
| Successive menu windows 1200–1380 | 21.97 fields/sec | 23.40 fields/sec | 1.065× |

Menu p95 decreases from 78.2–79.5 ms to 72.0–72.5 ms; cold p95 is 39.9–40.3 ms.
All six samples and snapshot assertions completed in each comparison, and both
browser processes exited successfully, including cleanup. The original combined
rotation/VDP1/sound guest showed no useful gain from this postprocessing step.

The postprocessed working-tree artifact passed all 74 standard browser groups,
including 40 cached-scheduler cases, in 238,669 ms with matching aggregate artifact
digests. The upstream port passed its focused hardware-boundary, load and
multiplier checks. The Rust/Cargo inputs are unchanged from the refill checkpoint;
its 1,275 standard-profile native tests per tree and native/release-Wasm Clippy
results therefore remain applicable. Pre-optimization wasm-bindgen output was separately
regenerated and matched that checkpoint byte for byte. Optimizer failure was
checked for a nonzero result, preservation of the prior artifact and cleanup.

For additional context, the same Rust core generated 180 native framebuffers over
fields 1200–1380 at 30.17 fields/sec in one isolated release run. Its eight common
CPU/clock/frame/exception/register/mailbox/image snapshot fields matched the
browser result. This native measurement has no Canvas presentation, does not
isolate code-generation or presentation costs, and also remains below 60.

Per-edge screen-enable masks, sparse per-layer captured-word/sample arrays,
scanline allocation reuse and an encoded cache-valid tag were checked and left
out after negligible gains or regressions. Binaryen `-O3` reduced code size but
improved the menu by only about 1%; the retained setting is `-O4`.
These rejected variants are absent from both source trees.

**60 fields/sec remains unmet:** the latest direct comparison still needs another
2.56× average throughput improvement, with more needed in slow fields.
The compiler step is now part of every standard browser build, together with
the WRAM-refill increment. Issue #17 remains open. No hardware-completion or general firmware
compatibility claim, commit, push or publication follows from these results.

## Post-checkpoint VM optimization evaluation (2026-11-10)

This local increment builds on `2d11e97`. It retains two measured changes:

- A short-lived scalar execution plan handles register operations following a
  load's retained EX/WB state. The plan uses the existing opcode semantics and
  timing table. It runs only with a ready CPU-visible IF/ID pair, a proven
  ordinary cache/retained-word successor fetch, and the existing event and sound
  horizons. Other instructions continue through the reference path. This avoids
  the full CPU/local rollback copies and common instruction setup for this case.
- Completed 68000 bus operations use a lossless 64-bit identity plus an
  eight-byte `Result<u32, u32>`. Release records shrink from 40 to 16 bytes
  on the native 64-bit target, and from 24 to 16 bytes on Wasm32.
  The pending operation remains typed; physical transfers, values, ordering and
  completion clocks are unchanged. Native unit builds additionally retain the
  original operation and compare its full equality on every replay.

Both changes apply automatically. The scalar plan is prepared from the current
CPU-visible instruction, rather than cached by PC or reconstructed from RAM.
This increment does **not** introduce an SH-2-to-Wasm JIT, a persistent decoded
block cache, or generated guest machine code.

### Combined production-Wasm comparison

The standard build produced a 1,673,072-byte module with SHA-256
`03ac1abbba7fc10553ff82fe5d7a071cb29ff0c708903e959011c94bf1afddc4`.
The actual working-tree JS and Wasm are byte-identical to the frozen candidate
used for the comparisons and complete browser suite. Measurements used local
Chrome 157.0.8103.38, Canvas presentation, alternating variant order and three
runs per variant. Timed intervals did not overlap builds, native tests, browser
validation or other benchmark warm-ups.

| Workload | Previous default fields/s | New default fields/s | Throughput ratio |
| --- | ---: | ---: | ---: |
| Local menu, fields 1200–1740, 180 fields/run | 23.367 | 23.693 | 1.01395× |
| Local startup, first 60 fields/reset | 46.809 | 46.959 | 1.00321× |
| Original conflicting-WRAM-read/audio guest, 60 warm fields | 45.966 | 46.559 | 1.01288× |
| Original drawing/rotation/audio guest, 60 warm fields | 47.199 | 47.103 | 0.99796× |

The menu uses the same late button sequence as the earlier comparison; changing
that sequence selects a different scene and is not an equivalent measurement.
All paired CPU, clock, exception, register, sound, mailbox and image snapshots
matched. The menu's median per-run p95 field time fell from 72.1 to 71.0 ms.
The original drawing/audio difference is about 0.2%; it does not establish a
speedup for that scene. Separate trials of the scalar plan and compact journal
improved the menu by about 1.0% and 1.7%; their effects must not be added together.

### Adoption decisions

The following isolated variants were implemented and tested, then left out of
the working-tree runtime. Ratios compare each variant with the previous default
in its own paired run; absolute rates from different runs are not interchangeable.

| Rejected variant | Menu throughput ratio | Decision |
| --- | ---: | --- |
| Resume a completed non-traced 68000 instruction at its final clock barrier | 0.99448× | No improvement |
| Box cold SH-2 fault status | 1.02013× initially; 0.79691× on a drifting repeat | Initial gain did not reproduce |
| Hoist raster mode/PLL invariants | 1.00939× | Marginal gain did not justify extra state |
| Bound Binaryen one-caller inlining/function size | 0.99551× | No improvement |
| LLVM inline threshold 225 plus bounded Binaryen inlining | 0.84301× | Regression |
| Predecode memory/control opcode families | 0.99614× | No improvement |
| Also predecode ordinary MOV operand addresses | 0.99736× | No improvement |
| Retain sound-clock quotients/remainders for narrow arithmetic | 0.99676× | No improvement |
| Reduce PLL ratios and use narrow arithmetic with a wide fallback | 1.00065× | No material improvement |
| Explicit four-way cache hit search | 1.00343× | No material improvement |
| Preflight cache-hit loads while keeping full instruction execution | 0.98584× | Regression |
| Extend that copy-elision proof to register operations | 0.99391× | No improvement |

A diagnostic native run over 24 menu fields counted 1,178,035 register-block
retirements in 571,078 blocks: an average of 2.06 operations, representing about
20.1% of 5,857,770 retired SH-2 instructions. It also counted 1,915,999 ordinary
cached-step attempts and 1,568,108 sound-CPU replays for 446,296 issued sound-CPU
instructions. These workload-specific counts informed the experiments; they are
not inclusive host-time fractions or a bound on a broader JIT's potential.
A future compiled-block backend still needs memory/control operations, exact
pipeline timing, CPU-visible cache/prefetch identity and precise side exits.

### Validation and remaining target

The combined source passed 1,277 native tests (822 library tests), native
all-target and Wasm Clippy with warnings denied, and the complete 74-group
browser suite including 40 cached-runtime cases. The browser suite took
240,692 ms. New differential evidence compares every scalar encoding across
load-writeback states against complete reference CPU state, fetch events and
clocks, and asserts that the new path executes in the existing cache-refill
retirement oracle. The packed journal retains the old full-operation replay
comparison in native unit tests and has identity-boundary tests. These checks
use original licensed guests; personal firmware is not a validation gate.

**60 fields/s remains unmet.** The measured menu still needs approximately
2.53× average throughput, and its slow fields need more. This is a limited
interpreter-bookkeeping increment, related to #17; it does not establish hardware
completion or general stock-firmware compatibility. Changes remain local,
without a new commit, push or publication.

## Prepared MOV execution and final CPU-only selection (2026-11-10)

This follow-up remains related to #17. The final working-tree increment retains
the compact 68000 replay records above and extends short-lived execution plans:

- Ordinary MOV loads now cover indirect/post-increment, indexed, displacement,
  GBR and PC-relative forms, including legal delay slots. The existing MA timing
  helper and load-result semantics preserve sign extension, register aliasing,
  WB dependencies, retained EX state and redirected prefetch. System-register
  loads, unproved accesses and other instructions retain the reference path.
- Prepared scalar/load classes share the previously unused high byte of the
  existing 64-bit ISA metadata. No per-PC code cache or extra guest-memory
  decoder is introduced. The literal decoder remains the exhaustive oracle.
- The general interpreter's broader opcode/operand admission checks now run
  after independently certified scalar blocks and prepared plans. Initial burst
  admission and all fallback checks remain in place.

Plans require a ready CPU-visible IF/ID pair, aligned ordinary cached operands,
actual successor fetch hits and the existing device/sound horizons. Real IFs,
LRU touches, memory accesses, pipeline clocks and peripheral work still execute.
All retained changes apply automatically. This is a prepared interpreter backend;
**SH-2-to-Wasm JIT compilation and a persistent decoded-block cache remain
unimplemented.**

### Direct comparison with the committed default

The baseline is the saved production runtime for `2d11e97`, before all changes
in this post-checkpoint follow-up. The selected standard build is
1,676,305 bytes, SHA-256
`a97785653ff57353b57086ee763ae0e5552852445a841a01696af19fdb32f7cb`.
The actual working-tree JS and Wasm are byte-identical to the frozen tested and
measured runtime. All 118 Rust source files match the selected validation tree;
two comment clarifications retain source line counts and preserve the binary.

Chrome 157.0.8103.38 measured three alternating runs per variant with Canvas
presentation and no frame skipping. Timed intervals did not overlap builds,
tests, profiles or other benchmark warm-ups. Each paired end-field snapshot
checks master CPU, clocks, exceptions, registers, sound CPU, mailbox and pixels.
These selected snapshots supplement the independent functional tests.

| Workload | Committed default fields/s | Selected working tree fields/s | Ratio |
| --- | ---: | ---: | ---: |
| Optional local menu, fields 1200–1740, 180 fields/run | 23.940 | 25.221 | 1.05350× |
| Optional local startup, first 60 fields/reset | 48.956 | 53.567 | 1.09419× |
| Original conflicting-WRAM-read/audio guest, 60 warm fields | 47.919 | 50.450 | 1.05280× |
| Original drawing/rotation/audio guest, 60 warm fields | 49.237 | 49.867 | 1.01280× |

All paired snapshots matched and all four measurement processes exited zero.
The menu's median per-run p95 field time decreased from 71.0 to
66.2 ms. The same late button sequence was used throughout; a different
sequence selects a different workload. These are unthrottled emulated-field
throughput measurements, including presentation, rather than a 60 Hz UI cap.

### Selection and rejected combinations

Isolated trials informed selection but their gains were not added together:

| Trial | Its own paired menu ratio | Final decision |
| --- | ---: | --- |
| Broader MOV/slot plans with unified metadata, versus the preceding scalar-plan build | 1.04093× | Retained |
| Defer fallback-only admission checks, versus the preceding MOV/slot build | 1.02444× | Retained |
| Defer display acquisitions across isolated spans | 0.99312× | Not retained |
| Reuse two immutable cache-hit receipts | 0.99931× | Not retained |
| Select SCSP IRQ priority with parallel bit operations | 0.99045× | Not retained |
| Compact captured display words alone, versus the MOV/slot build | 1.01541× | Not retained in the final build |
| Also pack per-dot sample descriptors | 1.01630× | No demonstrated additional gain over captured-word packing |
| Delay loop-proof snapshots until a backedge | 0.99447× | Not retained; original wait guest also regressed by about 1.3% |

A combined CPU/display candidate passed all functional checks and improved
startup and original guests, but its direct menu comparison regressed from
23.590 to 22.695 fields/s (0.96207×). It was rejected. The final selection removes
all display-storage changes and reproduces the earlier CPU-only runtime byte for
byte. The cause of that combination's regression was not established; an isolated
gain is insufficient evidence to enable the union. Additional branch plans also
lacked a demonstrated improvement beyond the preceding prepared backend.

### Final validation and remaining scope

- Complete native suite: **1,280 passed**, including **825 library tests**,
  across 109 result groups.
- Exhaustive ordinary MOV encodings and legal scalar/load delay slots compare
  complete CPU/pipeline state, MA addresses and clocks, and combined ordered
  IF/data access events against literal execution. Existing cached-burst tests
  retain positive path coverage and negative event/fault/admission controls.
- Native all-target and Wasm Clippy passed with `-D warnings`; standard build,
  formatting and whitespace checks passed.
- The exact selected Wasm passed all **74 browser groups**, including the
  **40 cached-runtime cases**, with original licensed guests. The complete
  process, reports and aggregation exited zero; Chrome teardown made this
  local run take 416,100 ms.

This update applies to the working branch. It does not claim that the separate
latest-main source port has been updated, and it does not close #17. No private
firmware is included in public assets or source. Local optional firmware is
measurement input, not a mandatory acceptance fixture. No commit, push or
publication follows from these results.

**60 fields/s remains unmet:** the measured menu average still requires about
**2.38×** additional throughput; its slow fields need a larger reduction.

## Dual-SH-2 register retirement and sound deadlines (2026-11-11)

Related to #17. When both SH-2s are enabled, the frame scheduler can retire a
register instruction directly at its existing issue clock. It uses the
interpreter's scalar operation and requires a ready IF/ID pair and a successor
word already in the CPU's cache or retained fetch word. The cache keeps its
normal replacement updates. An in-flight transaction, an eligible interrupt or
an instruction that needs a bus phase uses the ordinary scheduler. A native
differential test compares both CPUs and their issue clocks while one CPU waits
for an uncached operand.

The SCSP scheduler takes the next DSP tick from the last consumed tick. It
carries that tick through deadline selection and retains an unprocessed tick
when reset takes precedence at the same clock. This removes repeated conversion
from the reference clock in the sound loop.

The standard production Wasm, SHA-256
`9b9d746274ff3afb428ab202eaf11f90771db1c17d73ca7ad4fe5673f1e0853a`,
was compared with the production build for `3f95b42`. Chrome 157.0.8103.39
presented each field to Canvas. Each workload used three alternating pairs with
matched controller input and no concurrent benchmark or validation work in the
timed windows.

| Workload | Baseline fields/s | Candidate fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local BIOS menu, fields 1200–1560, 120 per window | 24.232 | 24.240 | 69.4 → 69.1 ms |
| Local Sound Novel Machi Disc 1, fields 1200–1380, 60 per window | 2.912 | 3.042 | 365.7 → 344.5 ms |

Each paired end state matched, including CPU and sound state, clocks and pixels.
The Machi comparison also checked the slave SH-2 and used the ordinary local
file picker and external BIOS. The candidate reproduced the previous title,
book menu and operation guide images byte for byte, including Start and A input.
Disc and BIOS files remain private and optional for these measurements.

All 1,289 native tests and 74 standard browser groups passed, including the
browser artifact digest and aggregation. Native and Wasm Clippy passed with
warnings denied. The measured game window gained 4.46% throughput. The BIOS menu
was effectively flat, and both workloads remain below 60 fields/s.

### Sound scheduling with a mounted disc

A mounted disc can supply a constant zero external sample during a pause, seek,
or data-track operation. The cached scheduler now uses the same audio-source
check as the CD block. It can advance sound ahead of CPU retirement while that
sample stays zero and no CD interrupt is asserted. The next CD event still
bounds the entire interval. An accepted CD register write retains its bus
completion boundary. Audible CD-DA uses the ordinary sound deadline.

The production Wasm with this change has SHA-256
`240554c48792ec0f21e311cde69f9fac584948a8a431b40901ad2f67700d29a2`.
Compared with the dual-SH-2 and SCSP build above, it produced the following
isolated, alternating results. Both used the original Star Collector ISO in the
drive and presented every field to Canvas.

| Workload | Earlier build | Mounted-disc scheduling |
| --- | ---: | ---: |
| Original drawing and live sound guest, fields 60–420 | 10.818 fields/s | 48.982 fields/s |
| Supplied BIOS startup, fields 260–620, total time | 68.828 s | 29.352 s |

The drawing guest row uses the median of three windows. The BIOS row sums the
three consecutive windows because they cover different stages of startup.
Paired CPU, clock, sound and image snapshots matched throughout. An original
mixed-mode native test compares sample values against ordinary execution as the
drive starts CD-DA and returns to pause. It checks that the audible interval
produces nonzero output.

Two smaller sound trials were left out of the selected build. Simplifying the
tick conversion without retaining the tick changed the BIOS menu from
24.199 to 24.143 fields/s. Reducing repeated MIDI and sound-CPU observations
improved the original drawing and sound scene from 48.806 to 49.251 fields/s.
Its standalone gain was too small to justify adding the change.

The final build was also compared directly with `3f95b42` in three isolated
pairs without a disc. The BIOS menu measured 24.462 → 24.317 fields/s, and
the first 60 fields from reset measured 52.156 → 51.971 fields/s. These changes
are below 1%. The sampled snapshots matched. The mounted-disc gain drove the
decision to keep the change.

An initial rebuild picked up another trial's Wasm from the shared Cargo output.
A separate build directory and a rebuild of the default crate output both
reproduced the measured module byte for byte. That module passed all 74 standard
browser groups and artifact aggregation. The native suite passed 1,290 tests.
A subsequent test-only Clippy fix was checked with the affected CD-DA test and
both native and Wasm Clippy.

The final Wasm ran the supplied Machi disc from BIOS reset through the operation
guide. Both SH-2s, the sound CPU, clocks and Canvas checksums matched the earlier
build at six checkpoints through field 3252. The title, book menu and operation
guide images matched the previous captures byte for byte.

## Dual-SH-2 instruction continuations (2026-11-11)

Related to #17. Resident control transfers and ordinary MOV loads can retain
their prepared execution state through a wait when both SH-2s are enabled.
The scheduler schedules the load's actual operand phases, including a cache
refill or an internal FTCSR read. A peer capture strobe can change the value
up to the ordinary sample edge. The same prepared branch semantics also apply
inside single-SH-2 cached bursts. Private branch IF stages can share one wait
when no local break or reset transition intervenes. The plan publishes the
retained word and ordered cache touches before the next instruction. Each
instruction retires at its original clock.

The replay journal retains the first observation at each distinct clock and
uses the operation cursor to reconstruct later observations. The board uses
the one-clock path when the requested span already fixes its duration. SCU
interrupt selection compares the highest pending factor in each bank, with the
same vector order at equal levels. Short CD advances bound the drive and
report phases before evaluating their rational deadlines.

[QEMU's translator documentation](https://www.qemu.org/docs/master/devel/tcg.html)
describes carrying CPU state assumptions and chaining validated blocks.
[Its instruction-counting design](https://www.qemu.org/docs/master/devel/tcg-icount.html)
shows how timer deadlines and I/O constrain those blocks. Here the SH7604's
actual IF, MA and IRQ recognition clocks constrain the prepared execution.
[Dolphin's idle-skipping description](https://nb.dolphin-emu.org/blog/2025/12/22/dolphin-progress-report-release-2512/#complex-idle-loops)
informed a separate experiment on the slave's repeated FTCSR polling.

The production module SHA-256 is
`660d88d7ec0603aedff44bfeb539c82ed00ecd412df0bd2d6634cb64f8939b16`.
Chrome 157.0.8103.39 presented each field to Canvas. The BIOS menu used
three alternating pairs of 120 fields. Machi Disc 1 used the normal file
picker and three alternating pairs of 60 fields with matched input. Both
comparisons used the preceding mounted-disc scheduling build.

| Workload | Earlier fields/s | Continuations fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local BIOS menu, fields 1200–1560 | 23.601 | 24.789 | 72.2 → 68.8 ms |
| Local Machi Disc 1, fields 1200–1380 | 2.914 | 5.935 | 361.7 → 197.9 ms |

Both SH-2s, the sound CPU, clocks and Canvas checksums matched at each timed
endpoint. The continuation build also reproduced six prior checkpoints
through field 3252 and the title, book menu and operation guide screenshots
byte for byte. The standard suite passed all 74 browser groups and verified
the tested Wasm digest. All 1,293 native tests passed in 109 result groups.
Differential checks include a peer strobe
during an FTCSR load, delayed replay across clock boundaries and SCU priority
pairs. Native and Wasm Clippy passed with warnings denied.

The game window still needs approximately 10.1× average throughput for
60 fields/s. In a diagnostic sample from the continuation build, substantial
time remained in CPU issue, bus grants, video acquisition, IRQ sampling and
sound advancement. The profile reports self samples for the built Wasm
functions, including inlined work.


## Private slave polling periods (2026-11-11)

The frame runner can combine master execution with a verified slave FTCSR
polling period. It reconstructs a complete resident cycle using the shared
interpreter, then compares the architectural state, IF/ID and load pipeline,
retained instruction word and local clocks. A reusable plan also checks the
fetched bytes and their physical cache ways. The period contains one private
FTCSR read. Retirement counters and clocks advance by the verified period.
The cache replacement updates and status-read latch retain their ordinary
results.

Master execution ends on a matching slave-period boundary before any relevant
interrupt, reset, peripheral or bus event. Accepted master writes retain their
actual bus acceptance and publication edges. A write that can affect the peer
remains a strict horizon. Sound lookahead uses a checkpoint when the shared
endpoint requires trimming a speculative prefix. Failed proofs return to
ordinary scheduling. These paths are available automatically.

The local production-Wasm comparison used the integrated main engine from
`3e16d6b` as its baseline. Chrome 157.0.8103.39 presented every field to Canvas.
Machi Disc 1 used the normal local file picker, the same controller input and
three alternating pairs of 60 fields. The BIOS menu used three alternating
pairs of 120 fields. Other local builds and correctness suites were idle during
the timed intervals.

| Workload | Main fields/s | Polling fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1380 | 6.077 | 6.771 | 187.4 → 175.7 ms |
| Local BIOS menu, fields 1200–1560 | 25.936 | 25.737 | Unrecorded |

Every measured endpoint matched CPU registers, instruction counts, exceptions,
sound CPU state, clocks and Canvas pixels. The original native and browser
`dual-poll` guest exercises guest-started slave polling alongside buffered
master RAM writes. Additional native checks cover accepted overlapping writes,
cache contents, both CPUs' retirement state and a peer capture strobe.
All 1,305 native tests passed in 111 result groups. All 74 standard browser
groups passed, including 41 scheduler-parity cases using original guests.
Registered fixtures reproduced and native/Wasm Clippy passed with warnings
denied. Exact-head CI and the extended local game recheck are recorded in
the associated PR.

The baseline Wasm SHA-256 is
`1d72ef3c130ff378a0b2caa0494812726784af0a750301f00e575935d11a6314`.
The measured polling Wasm SHA-256 is
`ab220fab647f06be4ebb089ca60ca64e769f1a381e76401da40e05f047ef3351`.

The game window still needs about 8.9× average throughput for 60 fields/s.
A separate work-RAM store-continuation experiment regressed from a median
6.081 to 5.462 fields/s and was discarded. A broader device-RAM continuation
experiment improved 6.201 to 6.402 fields/s and remains under evaluation.
A voice-slot sound-lookahead experiment changed the menu median from
25.087 to 25.183 fields/s and was discarded because the measured gain was small.

The loop work builds on the previously cited event-bounded execution and
idle-skipping designs. Yabause also describes block compilation, invalidation,
cycle counting and delay-slot handling for SH-2 dynamic recompilation. Those
techniques inform further work. This increment implements a verified polling
period within the existing interpreter. [Yabause SH-2 dynamic recompiler](https://wiki.yabause.org/index.php5?title=SH2_dynamic_recompiler)

An additional Wasm build enabled LLVM's `simd128` target feature. Three
alternating game pairs measured medians of 6.776 fields/s for both builds,
with matching guest state and pixels. The selected production build uses the baseline feature set. SIMD can accelerate data-parallel code, while this experiment
showed no throughput gain in the selected window. [V8 SIMD documentation](https://v8.dev/features/simd), [Rust Wasm target documentation](https://doc.rust-lang.org/rustc/platform-support/wasm32-unknown-unknown.html)


## CD HIRQ passive word reads (2026-11-11)

Related to #17. A bounded cached burst can read the CD block's HIRQ word
without replaying the host scheduler for each read. The snapshot expires at
existing CD, IRQ, bus-owner and other observer deadlines. Byte and longword
accesses retain their ordinary faults. CR4 response release and data FIFO
reads retain their ordinary device transactions.

The read plan clones the existing SCU A-bus protocol alongside the SH7604 BSC.
Its accesses and elapsed clocks use the same precharge, refresh and lane-timing
methods as ordinary transactions. The selected prefix commits both protocol
states. An early trial omitted the A-bus state and changed the game instruction
count despite equal register and pixel results. That trial was corrected before
publication. The original differential guest now explicitly exercises pending
A-bus refresh, 8/16-bit SCU interfaces, SH-2 bus widths, byte ordering and both
system clocks. Omitting the A-bus plan makes this check fail with a pipeline
clock mismatch. Invalid HIRQ widths have independent fault-parity checks.

Chrome 157.0.8103.39 drew every field to Canvas. Three alternating pairs used
the preceding polling build as their baseline, with each timed endpoint
checked against the other engine.

| Workload | Baseline fields/s | HIRQ reads fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1380 | 6.832 | 6.998 | 172.4 → 170.7 ms |
| Local BIOS menu, fields 1200–1560 | 25.609 | 25.475 | 65.6 → 66.3 ms |

The game median improved 2.4%. The menu median decreased 0.5%. The game check
includes both SH-2s, the sound CPU, instruction and exception counts, clocks
and Canvas pixels. All 1,307 native tests passed in 111 result groups. All
74 browser groups passed, including 44 cached-scheduler cases. The 13 runner
regressions, registered fixture reproduction, formatting and native/Wasm
Clippy with warnings denied passed.

The measured game module SHA-256 is
`f91a3ed5469c9de7ee2f310f9342ab2e71bd37f3873e7732b760e93bcd4c4728`.
The final module, also used for the menu and browser checks, is
`2e7c0ba87e65c8e0a420d03d15776b04f34d708ad4fad895f6e3ac65df5be16e`.
Their code sections are identical. The data differences are confined to
20 Rust panic source-line fields after comments and tests were added.

60 fields/s remains unmet. Additional Web trials of SIMD code generation,
SCSP tick-conversion memoization, continuous polling stamps and isolated
slave waiting produced no selected gain. Work remains in dual-CPU scheduling,
board arbitration, interrupt sampling, sound advancement and video acquisition.


## Guarded polling prefixes and host cache lookups (2026-11-11)

Related to #17. The slave polling proof retains interpreter-computed CPU states
at individual retirement offsets. A cached master burst can start at multiple
validated loop positions and finish at one of these offsets. A bounded set of
eight templates checks complete CPU/pipeline state under clock translation,
retained instruction words, fetched bytes and physical cache ways. Publication
rebases the selected prefix's instruction counters and local clocks, applies
its ordered cache touches and records any FTCSR read. The ordinary scheduler
handles a rejected proof. Device and shared-bus observer deadlines bound the
whole interval.

Recording CPU-state assumptions and recovering state at instruction boundaries
also underpins dynamic translation. Execution here uses the shared interpreter
and memoized prefix states. [QEMU translator internals](https://www.qemu.org/docs/master/devel/tcg.html), [QEMU instruction counting and I/O](https://www.qemu.org/docs/master/devel/tcg-icount.html)

A host-only lookup retains the most recently matched tag/way for each SH7604
cache set. Mode changes, purges, tag-array writes and committed shadow fills
invalidate the affected entries. Relaxed `AtomicU32` accesses preserve the
public `Cache` type's `Send + Sync` traits. Native regressions cover duplicate
tags, two-way mode, purges and a warmed lookup across a shadow eviction. The
polling retirement mask checks its recorded range before shifting.

The original dual-CPU guest now also runs with live PCM, DSP memory activity,
sound interrupt-control writes and sound reset output. Native differential
checks exercise both clocks, emitted samples, complete CPU states and renewed
SCU sound requests. The production browser scheduler runs an original coupled
guest and requires nonzero PCM while comparing ordinary steps against fields.
All 1,311 native tests passed in 111 result groups. All 74 browser groups passed,
including 45 scheduler cases. The 13 runner checks, registered fixtures,
formatting and native/Wasm Clippy with warnings denied passed.

Chrome 157.0.8103.39 drew every field to Canvas. Three alternating pairs used
the CD HIRQ build from the preceding main merge as their baseline. Every timed
endpoint matched CPU, sound, clocks and pixel state.

| Workload | Earlier fields/s | Combined fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1380 | 6.782 | 7.136 | 176.4 → 176.0 ms |
| Local BIOS menu, fields 1200–1560 | 25.775 | 26.393 | 65.4 → 63.6 ms |

The measured module is the final default build, SHA-256
`255c85ba1d97c4f8813c47eec9e7c877591d33563c526b04926fa0831d2bab74`.
It reproduced all six local game checkpoints through field 3252, including
byte-identical title, book-menu and operation-guide screenshots. The game
median improved 5.2% and the menu median improved 2.4%. 60 fields/s remains
unmet, requiring about 8.4× additional throughput in the measured game window.


## Short CPU waits and display acquisition deadlines (2026-11-11)

Related to #17. A completed instruction can use the existing independent
hardware path for a one-main-clock wait when both CPUs remain behind their
readiness boundaries and the normal DMA and observer guards pass. A PAL PLL
edge that produces zero main clocks retains the ordinary reference-clock
advance. A new regression compares 8,192 boundaries across both video
standards and PLL selections, including fractional phase, pending main ticks,
raster counters, interrupt recognition and emitted samples.

The board retains the next normal/rotation display acquisition deadline.
Repeated scheduler calls before that deadline reuse it. VDP2 register writes,
video-standard changes and PLL resets invalidate it. Buffered WRAM publication
can advance board time before display catch-up. That catch-up invalidates the
memo at each intermediate beam position to retain every physical acquisition.
The existing original shared-hardware guest detects an omitted invalidation
through its captured pixels.

The 1,311 existing native tests and the added PLL regression passed. All 74
browser groups passed, including 45 cached-scheduler cases. The 13 runner
checks, registered fixtures, formatting and native/Wasm Clippy with warnings
denied passed. Trials that shortened longer post-retirement waits produced
clock mismatches and were corrected to the one-clock admission above. A
separate sound-checkpoint elision trial produced no selected throughput gain.

Chrome 157.0.8103.39 drew every field to Canvas. Three alternating comparisons
used the guarded-prefix build from PR #118 as their baseline. Every timed
endpoint matched CPU, sound, clock and pixel state.

| Workload | Earlier fields/s | Combined fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1380 | 6.989 | 7.201 | 177.8 → 173.7 ms |
| Local BIOS menu, fields 1200–1560 | 26.436 | 26.382 | 63.0 → 63.2 ms |

The measured module is the default build, SHA-256
`5a752de3b192c5b591b4bb6c0cc94e3974b5a18e7ae8bb2a60c6b040beefbb54`.
The game median improved 3.0%. Menu throughput changed by −0.2%. 60 fields/s
remains unmet, requiring about 8.3× additional throughput in the measured game
window.


## Prepared MOV store continuations (2026-11-11)

Related to #17. The default dual-CPU frame runner prepares ordinary MOV stores
when their instruction stream is resident and existing on-chip guards pass.
It latches the source value, retains the successor IF and queues the actual MA
wait. Resumption uses the existing buffered-write acceptance, bus arbitration,
endianness, width splitting, cache update and deferred-fault paths for the
issuing processor. CPU state publishes after acceptance. System-register
stores retain their existing MDU and control paths.

Load and store preparation share the existing WB/EX and fetch timing. Native
literal vectors compare all 21 ordinary store forms across both IF alignments
and three completion schedules. Additional regressions preserve a successor
fetched before its code is overwritten and check slave stores while the master
reads their shared RAM.

All 1,314 native tests passed in 111 result groups. All 74 browser groups passed,
including 45 cached-scheduler cases. The 13 runner checks, registered fixtures,
formatting and native/Wasm Clippy with warnings denied passed.

Chrome 157.0.8103.39 drew every field to Canvas. Three alternating comparisons
used the short-wait/display build from PR #119 as their baseline. Every timed
endpoint matched CPU, sound, clocks and pixels.

| Workload | Earlier fields/s | Store continuation fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1380 | 7.092 | 7.203 | 174.4 → 164.8 ms |
| Local BIOS menu, fields 1200–1560 | 26.247 | 26.250 | 63.1 → 63.2 ms |

The measured default module SHA-256 is
`6a2fc8b9a9168187d83d9b5a7aaba4877f5d1c4683fb7014a30cf3b9c6f4e024`.
Six extended local game checkpoints and three screenshots match the preceding
production captures. The game median improved 1.6% and menu throughput was
unchanged at this precision. 60 fields/s remains unmet.


## Private polling continuations (2026-11-12)

Related to #17. The default frame runner can reuse private slave polling while
that processor is suspended inside a resident instruction. A bounded proof
executes the existing interpreter with the actual private continuation, including
its journal, retained IF, pipeline and local instruction epoch. It records the
transient prefix and a closed polling period. Reuse checks full CPU and
continuation state, FTCSR, cache control, fetched bytes and physical ways.

Two cache-replacement seeds establish each phase's keep/value transformation.
Publication rebases CPU and journal timestamps, local counters, read/clear
bookkeeping and replacement bits. The actual board and sound domains advance
through their existing event-bounded paths. Master retirement records retain
both retirement and readiness times. A selected endpoint yields master issue
before publishing a pending slave phase, preserving same-clock fault ordering.
The proof cache holds 32 templates and retains its scratch machine between
attempts. Every attempt resets probe transaction ownership and journals.

Original native guests compare every published phase across both PLLs,
PAL/NTSC, two code alignments and ordinary/delayed-slot FTCSR loads. Comparisons
include complete CPUs, both caches and bus timing. A prepared branch can retain
its existing readiness representation during a partial replay wake. Subsequent
publications check completion. Negative controls cover status, cache bytes,
cache control and a rejected external probe followed by a valid private proof.

An asserted sound/CD pin with an unprocessed SCU effect is an immediate
hardware horizon. This includes a cleared IST factor, CD acknowledgement
consumption and a newly armed sound-triggered DMA channel. The fixed tick
publishes that effect before cached work resumes. An original regression covers
both sources, preserves the CPUs on refusal and checks the subsequent ordinary
publication. Negative controls remove the horizon, acknowledgement handling and
DMA-trigger handling independently. Each fails the regression.

The complete native suite passed 1,318 tests in 111 result groups before the
final acknowledgement/DMA refinement. The refined guard passed all 849 native
library tests locally. The full native suite runs again in CI. All 74 production-Wasm
browser groups passed, including 46 scheduler cases and an original delayed
FTCSR guest. The first shared-shard run exposed a duplicated fixture mutation
in the new test. After correcting that test, all 33 shared groups passed. All
41 scenario groups passed. The 13 runner checks, registered fixtures, formatting
and native/Wasm Clippy with warnings denied passed.

Chrome 157.0.8103.39 drew every field to Canvas. Three alternating comparisons
used the prepared-store build from PR #120 as their baseline. Every timed
endpoint matched CPU, sound, clocks and pixels.

| Workload | Earlier fields/s | Private continuations fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1380 | 7.324 | 7.590 | 161.0 → 157.3 ms |
| Local BIOS menu, fields 1200–1560 | 26.438 | 26.220 | 63.0 → 63.5 ms |

The measured default module SHA-256 is
`c0c08ea383f48eff5edbee6c3af655d46299cc5ea1b9d9cfa6c59d184aae0a0b`.
Six extended local game checkpoints through field 3252 and byte-identical title,
book-menu and operation-guide screenshots match the preceding captures.
Game median throughput improved 3.6%. Menu throughput changed by −0.8%.
60 fields/s remains unmet, requiring about 7.9× additional throughput in the
measured game window.


## Uncached WRAM read bursts (2026-11-12)

Related to #17. The Web field runner can include a cache-bypassing byte, word
or longword read from canonical low/high WRAM in an existing bounded burst.
Admission snapshots up to four bytes at the current operand address. The
existing passive-read protocol charges the SH7604's actual external bus width,
waits, DRAM/SDRAM state and lane order, and commits the selected prefix's bus
state. Quiet-bus admission, a private peer proof and the existing DMA,
interrupt, refresh and device horizons bound the snapshot's lifetime.

An original native matrix covers both PLL selections, both WRAM areas, narrow
and wide interfaces, BCR1's byte-order setting, all three operand widths, the
last byte of WRAM and data changed between fields. Both CPUs, RAM, cache
replacement, BSC state, clocks, sound and pixels match ordinary execution.
The production-Wasm scheduler adds low-WRAM byte and high-WRAM longword cases
to the original dual-CPU guest. All 48 scheduler cases passed. The complete
native suite passed 1,319 tests in 111 groups, and all 74 browser groups passed.
Native and Wasm Clippy passed with warnings denied. Fixture reproduction and
the 13 browser-runner checks passed. The runner needed the local HTTP sandbox
permission and the installed Chrome channel after the initial environment-only
failures.

A negative control that reverses WRAM operand lanes fails the new native
regression. An initial control that suppressed area-2 little-endian handling
passed because canonical WRAM belongs to areas 0/3. The revised control changes
the WRAM data path actually exercised by the regression.

Chrome 157.0.8103.39 drew every field to Canvas. Each result is the median of
three alternating comparisons with PR #121's default module. Every timed
endpoint matched the exposed CPU, sound, clock and pixel state.

| Workload | Earlier fields/s | WRAM reads fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1380 | 7.681 | 8.144 | 155.8 → 153.3 ms |
| Local BIOS menu, fields 1200–1560 | 25.865 | 25.706 | 64.7 → 64.7 ms |

Game median throughput improved 6.0%, with a 5.7% improvement across the
combined measured time. An earlier three-pair run of the same module measured
7.305 → 7.885 fields/s, a 7.9% median improvement. The menu median changed by −0.6%. The measured module
SHA-256 is
`7f96c0e53b67bc9bb1d6e63a7beaabffd470cb5b0c4a56824ae065b6cbff93e6`.

A scalar Wasm JIT trial passed 27,660 reference vectors generated by the shared
Rust scalar executor, 60 optimized cross-module ABI cases and the game state
comparisons. Its first version changed game median throughput by −1.2%.
Separate full/prefix functions and a set-associative plan lookup changed the
median by +0.3%, with +0.1% across combined measured time. A wider WRAM region
view measured +6.0% in combined time, and dense-retirement sound checkpoint
elision measured +0.6%. The selected increment uses the four-byte operand
snapshot. These results continue the event-bounded execution investigation
above.

60 fields/s remains unmet. The measured game window needs approximately 7.4×
additional throughput. Broader dual-CPU synchronization remains under
investigation after a prototype first diverged at field 990.

## Reuse private polling proofs during probe backoff (2026-11-12)

Related to #17. The default Web field runner now reuses a validated private
Slave polling proof during the existing 64-clock backoff for constructing
new proofs. Each lookup validates the full CPU/pipeline/readiness state,
private transaction, FTCSR observation, cache control, resident code bytes and
cache ways through the existing matcher. A last-successful template hint tries
that same matcher before the linear search. Repeated misses during backoff keep
the scheduled retry time, allowing construction to resume when due. The existing
bus, interrupt, DMA, sound and raster horizons bound publication.

Two original native regressions exercise reuse during backoff, compare two
complete fields against ordinary scheduling with both CPUs/caches/BSCs and
clocks, and reject stale proofs after FTCSR, resident code and cache-control
changes. Restoring the old blanket retry refusal in an isolated negative control
fails the positive reuse assertion. The complete native suite passed 1,321 tests
in 111 groups. All 74 production-Wasm browser groups, all 48 scheduler cases,
13 browser-runner checks, fixture reproduction, formatting and native/Wasm
Clippy passed.

Chrome 157.0.8103.39 drew every field to Canvas. Three rotated game comparisons
and three alternating menu comparisons matched every exposed CPU, sound, clock
and pixel endpoint against PR #122's default module. Extended local checks
also matched fields 1500, 1800, 2100, 2400, 2824 and 3252. The title, book and
guide captures were byte-identical to the earlier reference captures.

| Workload | Earlier fields/s | Proof reuse fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1380 | 8.204 | 8.999 | 148.6 → 152.6 ms |
| Local BIOS menu, fields 1200–1560 | 25.706 | 25.627 | 64.5 → 65.0 ms |

The game median improved 9.7%, with a 12.4% improvement across combined measured
time. A separate three-pair repeat measured 8.007 → 8.472 fields/s, a 5.8%
median improvement and a 9.2% improvement across combined time. Every timed
endpoint matched again. Menu median throughput changed by −0.3%. The measured default module's
SHA-256 is
`b6dbef290593ccde10f69c62a28d387cef71933bdd798a436b154f6034cb2d8c`.

An independent single-instruction admission trial allowed cached issue during
BSC waits while charging the pending wait ledger at retirement. Its original
BSC/wait regressions and real-game state comparisons passed, and combined game
throughput changed by −1.6%. A broader private-CPU macro trial corrected its
field-990 divergence by refusing an already accepted peripheral write, then
matched all fields through 1200. It reduced combined throughput by 17.2%.
A phase predictor reduced that regression to 6.7%. These trials remain excluded
from the default module.

A read-route diagnostic over game fields 1200–1500 counted 8,339,235 Master
high-WRAM cache hits and 807,589 allocating misses through the ordinary issue
path, excluding complete cached bursts. No disabled-cache or disabled-data-fill
misses occurred in that sample. The diagnostic endpoint matched the ordinary
reference. Reusing private peer states across more issue phases remains under
investigation. The measured game window still needs approximately 6.7× more
throughput to reach 60 fields/s.


## Cached loads at a single Slave issue boundary (2026-11-12)

Related to #17. A cached Master load can retire while Master is immediately
ready to issue again at the same clock. The ordinary scheduler attempts one
Slave issue and then arbitrates the bus at that boundary. The private polling
proof now records the number of due issue attempts at each clock, with agreement
between both cache-replacement seeds. A burst can end at such a Master retirement
when the proved phase needs zero or one Slave issue attempt. The existing full
CPU, transaction, FTCSR and resident-code validation certifies each reused proof.
The field runner applies this automatically.

The new native cached-load guest compares individual admitted retirements with
ordinary inline issue at two peer phases and both PLL settings. Complete fields
also match uncoalesced replay, including both CPUs, cache contents, BSC state,
RAM, sound and pixels. A second original guest drives capture strobes at four
initial peer phases in both PLL settings and compares FTCSR and both capture
register byte lanes. The complete native suite passed 1,323 tests in 111 groups.
Formatting, native/Wasm Clippy and fixture reproduction passed. All 74 browser
groups, 48 scheduler cases and 13 browser-runner checks passed on the final
production Wasm.

Restoring the zero-issue restriction fails the positive coverage assertion.
Allowing additional same-clock Slave issues fails the instruction-boundary
comparison. An initial scalar-only negative control passed because it did not
exercise these cached-load retirements. The refined control checks the affected
boundary directly. The first capture-register check used unsupported 16-bit
accesses. It was corrected to compare successful 8-bit reads of both lanes.

Chrome 157.0.8103.39 presented every measured field to Canvas. Three rotated
60-field game windows used the local supplied BIOS and Machi Disc 1 through
the ordinary file pickers. Every exposed CPU, sound, clock and pixel endpoint
matched PR #123's default module. Extended checks matched fields 1500, 1800,
2100, 2400, 2824 and 3252, and the title, book and guide captures matched the
previous reference.

| Workload | Earlier fields/s | With peer boundary proof, fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1380 | 8.930 | 10.085 | 152.1 → 143.0 ms |
| Local BIOS menu, fields 1200–1560 | 25.986 | 26.238 | 64.1 → 63.7 ms |

Median game throughput improved 12.9%. Throughput across all three timed
windows improved 13.5%. Menu median throughput improved 1.0%, with a 0.9%
improvement across combined timed throughput. The measured production Wasm SHA-256 is
`f3dc558b73a7c380aeab53644843831efd645fbadc2b0e5f0ee16577633ff6dd`.

An earlier trial that accepted idle peer phases measured 8.782 → 9.627 fields/s
in a separate three-pair comparison. Its menu median changed from 24.876 to
24.453 fields/s. A trial combining cache refills, grouped WRAM writes and shadow
tag lookup reuse improved throughput by 1.6% in a five-way comparison. Those
trials informed this smaller selected increment. The measured game window still needs approximately
6× further throughput to reach 60 fields/s.


## Publish the first private peer issue at a ready Master endpoint (2026-11-12)

Related to #17. The default Web field runner now retains the Slave state after
its first issue attempt and bus grant when a proven clock phase needs further
zero-time attempts. If Master can issue again immediately, publication selects
that first state, matching one ordinary shared issue boundary. If Master is
waiting, publication selects the complete phase. Both publications validate CPU,
pipeline, transaction, FTCSR observation and epoch under both LRU seeds. Their
replacement masks retain the initial replacement bits that ordinary execution
would preserve. Existing code, interrupt, reset, DMA, sound and raster guards
still bound reuse and publication.

This removes the prior restriction that an immediately ready Master endpoint
must have at most one total due Slave attempt. The pending-peer schedule no
longer needs the proof pointer or a per-retirement readiness value. Retirement
positions, compressed periods and sound-prefix selection retain their existing
clock positions.

The original cached-load boundary regression now requires actual publication of
the first state from a phase with additional due attempts. It compares 512
boundaries at two initial phases, two complete fields against ordinary replay,
both PLL settings and full CPU/cache/BSC state. The inherited strobe matrix also
checks successful capture-register byte accesses and FTCSR ordering. An isolated
negative control that always publishes the completed phase fails the boundary
comparison: Slave readiness is incorrectly left at `u64::MAX` instead of the
current issue clock. The source was restored before the final build.

Chrome 157.0.8103.39 presented every field to Canvas. Three rotated game
comparisons and three alternating menu comparisons used the ordinary local file
pickers and matched input. No other local build, test or warm-up ran during the
timed intervals. Each timed endpoint matched exposed CPU/sound state, clocks,
counts and Canvas pixels. Extended checks matched fields 1500, 1800, 2100, 2400,
2824 and 3252, and all three reference PNG captures matched byte for byte.

| Workload | Previous default fields/s | Partial peer fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1380 | 9.637 | 10.022 | 148.0 → 144.5 ms |
| Local BIOS menu, fields 1200–1560 | 25.266 | 25.289 | 65.9 → 66.3 ms |

Game median throughput improved 4.0%, with a 3.7% improvement across combined
measured time. Menu combined throughput changed by +0.3%. A preliminary version
retaining the now-unused scheduling metadata measured a 4.6% combined game gain
in the same rotated comparison; the smaller representation was selected. The
selected module SHA-256 is
`b5a8bee5d7fbdbb5c16cb330dd1fe1c891dcc6d8cf26d96b828f9a929552d9e5`.
The standard public build is byte-identical to the measured module.

The native suite passed 1,323 tests in 111 groups. Formatting, native/Wasm Clippy,
native build and fixture reproduction passed. All 74 production-Wasm browser
groups, all 48 scheduler comparisons and 13 browser-runner checks passed.
Exact-head hosted validation is recorded in the associated PR.

60 fields/s remains unmet; this measured game scene still needs approximately
6× additional throughput. A fresh profile of the preceding default module puts
51.2% of samples inside cached-burst execution, including its callees, and 22.3%
in that function itself. Further work targets repeated setup, state copies and
execution dispatch. QEMU describes direct block chaining to avoid repeated main
loop dispatch and precise per-instruction state restoration. Its instruction
counting documentation also separates timer budgets from cycle-accurate timing
and handles I/O with short blocks. Those techniques inform further trials;
Saturn's bus and pipeline timing remain part of every comparison.
[QEMU translator internals](https://www.qemu.org/docs/master/devel/tcg.html),
[QEMU instruction counting](https://www.qemu.org/docs/master/devel/tcg-icount.html).


## Cached replay and same-clock peer publication (2026-11-12)

Related to #17. A cached load followed by an independent ALU instruction can
retire both Master instructions at one clock. Publishing the Slave state after
one issue attempt then leaves it behind ordinary shared scheduling, which issues
Slave once per Master boundary. The burst now counts Master retirements sharing
the selected final clock. A private polling proof retains the state after each
possible same-clock Slave issue and grant, validated under both LRU seeds.
Publication selects the state after the corresponding number of attempts, or
the completed phase when Slave is already waiting. A waiting Master still uses
the completed phase. All selected Master retirements are retained.

General cached replay also updates the current private CPU directly and keeps
its prior state for rollback. Failed instructions and the sound retirement-gap
check restore the CPU and existing memory/protocol snapshot. Scalar blocks,
prepared operations, observer horizons and actual bus publication are unchanged.

An original regression stops a burst after the load and ALU operation with an
unsupported LDC SR successor. Both PLL settings and 16 initial Slave phases
compare complete CPUs, cache contents, BSC state, clocks, FTCSR observation and
private epochs against ordinary shared scheduling. The test requires actual
two-instruction, immediately ready Master endpoints. It fails on both the main
baseline and the initial replay-only candidate, with one versus two Slave
retirements. Forcing one-attempt publication on the corrected implementation
also fails the test.

A second original guest runs predecrementing WRAM stores with slow byte-wide
BSC transfers alongside a live sound CPU at both PLL settings. It compares each
selected prefix with ordinary execution. Omitting failed-instruction CPU
restoration fails 27 inherited cases. Omitting sound-gap restoration initially
passed all 43 inherited cases; this new guest detects a 36-versus-70
reference-clock mismatch. Both mutations were restored. The fixture's initial
reserved WCR idle encoding was corrected to the accepted `0xAAFF` setting.

Chrome 157.0.8103.39 presented every field to Canvas through the ordinary Web
entry points. Four alternating game comparisons and three alternating menu
comparisons matched every exposed CPU/sound, count, clock and pixel endpoint
against PR #125's default module. Timed intervals ran without another local
build, test or warm-up. The byte-identical corrected module also matched six
extended checkpoints through field 3252 and three reference PNG captures.

| Workload | Main fields/s | Corrected replay fields/s | Median p95 field time |
| --- | ---: | ---: | ---: |
| Local Machi Disc 1, fields 1200–1440 | 10.653 | 10.653 | 142.3 → 144.6 ms |
| Local BIOS menu, fields 1200–1560 | 25.335 | 25.538 | 66.2 → 66.0 ms |

Combined-window throughput was essentially unchanged: +0.07% in the game and
−0.06% in the menu. Earlier isolated CPU-copy comparisons showed small gains;
those results are not a claim of a gain for this corrected implementation.
A conservative endpoint fix that trims same-clock Master work passed the
state comparisons but regressed combined game throughput by about 2.2% against
the initial replay-only candidate. The selected fix retains all that work.
A separate-code replay helper reduced emitted burst code from about 73 KB to
53 KB, but changed combined game throughput by only +0.6% and was not selected.

The corrected module SHA-256 is
`65da67ad7a73d13d2301dd698b488178fc05a5691db6fdebcf739c677823faa6`.
The standard public build is byte-identical. Formatting, native build, all
1,325 native tests in 111 groups, fixture reproduction, native/Wasm Clippy,
all 74 browser groups, 48 scheduler comparisons and 13 browser-runner checks
passed. Additional assertions of the Slave epoch, observation and FTCSR passed
the focused regression. Exact-head hosted validation is recorded in the PR.
60 fields/s remains unmet; the measured game scene needs approximately 5.6×
additional throughput.


## Borrowed comparison of private CPU and transaction state

Related to #17. Private polling guards previously cloned a complete CPU and
transaction journal, translated their timestamps, then compared them with the
current state. The default runner now compares borrowed fields with the same
clock translation. It preserves every CPU field except the same two cumulative
counters already normalized by the old guard. Journal operations, values, phase
indices, pending state and all other fields remain strict comparisons.

Exhaustive destructuring makes a newly added field a compile-time review
requirement. Every native unit-test invocation additionally compares the new
answer with the old full clone/shift/derived-equality oracle. Existing code-byte,
cache-way, FTCSR, global bus-owner and observer guards remain in place. This
changes host validation work, not guest execution or timing.

The selected combination also retains independent WRAM refills after an
accepted Master write and reuse of VDP2 scanline vector capacities. Refills
wait for every remaining physical write beat, continue its BSC protocol and
reject overlap with the complete physical refill line. Actual writes still
drain through the ordinary arbiter. VDP2 clears every logical entry and all
other fetch state at the original boundaries before reusing storage.

### Web comparison and adoption

Chrome 157.0.8103.39 drew every field to Canvas through the normal local file
pickers. Four rotated 120-field windows compared main, CPU-only matching,
CPU+journal matching and matching on main without the two earlier changes.
Timing did not overlap builds, tests or warm-ups. All 32 timed endpoints
matched CPU, sound, clocks and pixels.

| Variant | Game combined throughput change | Menu combined throughput change |
| --- | ---: | ---: |
| CPU comparison with the earlier changes | +3.90% | +1.82% |
| Selected CPU+journal comparison with the earlier changes | +5.59% | +0.21% |
| CPU+journal comparison on main alone | +2.99% | −0.11% |

The selected combination improved every paired game window. Game median was
10.344 → 11.001 fields/s over fields 1200–1680; median p95 fell from 165.2 to
159.6 ms. Menu median was 24.668 → 24.665, with median p95 67.8 → 67.4 ms.
The menu result is effectively unchanged. Individual changes are not additive;
the selected combination is the measured result.

The earlier refill/scanline combination initially measured +2.08% game and
+2.40% menu, but repeats measured only +0.12% game and then +0.03% game/+0.35%
menu. Those measurements did not establish a stable isolated gain. They are
retained here as part of the faster measured combination, whose main-only
counterfactual is included above. A broader passive-RAM stream and a shared
passive-read/refill sequence did not provide a selected improvement. Separating
cold proof construction measured only a preliminary approximately 1% difference
and is not included.

The measured selected Wasm is 1,810,826 bytes, SHA-256
`2697a2161dcba3aad01a0c061d8ef075e7d44d05fb1042630975b28774d86309`.
Personal media and captures are not included.

### Validation and limits

The selected isolated source passed all 857 library tests, including the
old/new full-state matching oracle on every call. The accepted-write/refill
guest requires real accelerated independent reads and overlap fallback at both
PLLs with byte-wide and longword-wide buses. It compares complete CPU, cache,
BSC, RAM, readiness and clocks. The former implementation fails its positive-path
assertion. Removing the drain wait makes execution clocks six states early;
removing overlap protection admits the prohibited stale line. Both negative
controls fail and restored-source validation passes. Existing original VDP2
multi-line capture and literal-pixel oracles cover allocation reuse.

The selected implementation passed all 1,326 native tests in 111 groups,
formatting/build, native all-target and Wasm Clippy with warnings denied,
registered fixture reproduction, all 74 production-Wasm browser groups,
48 scheduler comparisons and 13 runner checks. Browser elapsed was 207,100 ms.
The standard JS/Wasm bytes are identical to the measured module. Five extended
game checkpoints at fields 1800, 2100, 2400, 2824 and 3252 and three reference
PNG byte comparisons passed.

An earlier unrestricted native run on the preceding refill/scanline-only head
was SIGKILLed in BSC without an assertion failure. Its full retry and this
selected implementation's complete command passed at `RUST_TEST_THREADS=2`.
The signal's cause was not established. No test content or CI concurrency was
weakened. Hosted exact-head validation remains mandatory before normal merge.

60 fields/s and hardware completion remain unmet. The measured game median
still requires approximately 5.5× further throughput. This increment does not
establish general firmware compatibility.


## Ordered cache refills and isolated writes

Related to #17. The default Web runner now keeps cache refills and isolated
WRAM/idle-VDP1 writes in the same bounded private execution interval. Previously,
a physical read ended the write path and a staged write prevented later refills,
forcing repeated ordinary scheduler admission in copying and drawing loops.

The optimization uses ordered copy-on-write cache-set versions and external-bus
protocol checkpoints. Each physical refill waits for all preceding write beats
and sees earlier staged physical bytes, including P2 aliases. A cached write
updates every matching valid way, preserving two-way restrictions and literal
LRU order. Later refills may evict those versions normally. Failed instruction
attempts roll back the cache versions, write prefix and bus event sequence
together. Read-only repeat acceleration requires an unchanged bus-event count.

The final external write is still accepted and drained through the existing
arbiter. Read protocol is published after that write only when a later completed
refill exists. Private raw-byte forwarding precedes the normal CPU-endian
conversion. Already decoded instructions retain their original word; redirected
fetches see the updated cache or physical line. Observed MMIO stores after a
refill or RAM prefix retain ordinary execution. Existing DMA, peer, sound, IRQ,
blanking, ownership, address and refresh bounds are unchanged, including the
16-store limit. No instruction, device edge or rendered field is skipped.

### Web comparison and adoption

Chrome 157.0.8103.39, the standard production JS/Wasm build and normal local
file pickers were used. Four rotated 120-field windows over fields 1200–1680
drew every field to Canvas. Game and BIOS-menu timing ran separately, without
local builds, tests or warm-ups. Complete CPU/sound/clock/pixel endpoints matched
between all four variants after every window (32 endpoints in total).

| Variant | Game fields/s | Change | Menu fields/s | Change |
| --- | ---: | ---: | ---: | ---: |
| Main before this increment | 10.952 | — | 24.534 | — |
| Per-set host cache lookup only | 11.010 | +0.53% | 24.298 | −0.96% |
| Selected ordered read/write versions | 11.811 | +7.84% | 25.801 | +5.16% |
| Ordered versions plus per-set lookup | 11.797 | +7.72% | 25.978 | +5.89% |

Throughput is 480 fields divided by the combined elapsed time, not an average
of individual rates. The selected version improved every paired game and menu
window; game elapsed was 43,828.0 → 40,640.3 ms and menu elapsed was
19,564.9 → 18,604.1 ms. Median window p95 was 161.75 → 156.8 ms for the game
and 67.7 → 62.2 ms for the menu. The per-set lookup change is not adopted:
it adds no game gain to the selected implementation in this comparison.
These local samples do not establish hosted, cross-browser or cross-game rates.

The selected Wasm is 1,818,827 bytes, SHA-256
`f710a7cd75e1b7d6503d8a8e400a44411ce6f90224b0fc0acf606fff6ecde385`.
The standard build's JS/Wasm bytes match the measured frozen files. Private
firmware, media, traces and captures are not published.

### Validation and remaining work

Four original native tests add ordered duplicate-way/LRU/rollback comparison,
real forward copies with aliases/overlap/conflicting tags, a write to an already
decoded instruction and a write before a cold target refill. Both PLLs and
four/two-way caches are covered, with selected narrow-bus and live-sound cases.
The guests compare full CPU, memory, cache and BSC state against ordinary
execution after each accelerated prefix, and require actual mixed read/write
acceleration. The previous implementation fails that positive-path assertion.

Three intentional runtime defects are independently rejected: omitting physical
write forwarding fails the cold-target guest, omitting cache writes fails the
retained-decode guest, and omitting bus-event rollback fails the existing
instruction-refill/eviction/write-boundary guest. The copy guest alone did not
reject missing bus rollback; the existing boundary guest supplies that coverage.
The restored source passes. These cases add defect detection at the native
layer without another browser scenario or a larger CI concurrency setting.

Five extended game CPU/sound/clock/pixel checkpoints at fields 1800, 2100, 2400,
2824 and 3252 and three reference PNG byte comparisons pass. All 1,330 native
tests in 111 groups, formatting/build, native all-target and Wasm Clippy with
warnings denied, registered fixture reproduction, all 74 production-Wasm
browser groups, 48 scheduler comparisons and 13 runner checks pass. Complete
browser elapsed was 227,627 ms. Native validation used two test threads; no test
content or CI concurrency changed. Exact-head hosted CI remains mandatory before
merge.

60 fields/s remains unmet: the measured game requires approximately 5.1× further
throughput. This is a partial performance increment, not hardware completion or
a general firmware-compatibility claim. Required post-merge verification: none.


## Prepared instructions with held passive reads

The private cached interpreter previously required `passive.is_none()` before
using a prepared scalar or load instruction. A burst beginning with a proven
stable uncached WRAM or passive device read therefore copied CPU and local
rollback state and entered the general interpreter even for later resident
loads and register instructions.

Allow the existing prepared executor in non-ROM passive snapshots. For a held
operand, require the exact address and permitted access width, then predict its
completion using a copy of the existing BSC read sequence and the shared CPU
scheduled-MA boundary. Reject the plan before execution if that completion
exceeds the observer horizon. Prediction consumes no value, clock, instruction
epoch or bus protocol state. The existing executor still performs the actual
read and instruction semantics. Future instruction fetches must remain real
resident cache/retained-word hits; ROM snapshots retain the ordinary path.
Sound lookahead and retirement records use the predicted external completion,
rather than the shorter resident-load estimate.

### Web comparison

Chrome 157.0.8103.52 and the normal production JS/Wasm path drew every field to
Canvas. Four rotated 120-field windows over fields 1200–1680 ran separately for
the game and BIOS menu, with all builds, tests and warm-ups stopped during timing.
Complete CPU, sound, clock and pixel snapshots matched after every window and
through paired boot/input/scene checkpoints before field 1200.

| Variant | Game fields/s | Menu fields/s |
| --- | ---: | ---: |
| Main before this increment | 11.695 | 27.613 |
| Only allow resident prepared instructions in a passive burst | 11.935 | 27.634 |
| Also plan the actual held passive operand | 12.407 | 27.863 |

The combined elapsed times were 41,043.9 → 38,687.2 ms for the game (+6.09%
throughput) and 17,382.9 → 17,227.4 ms for the menu (+0.90%). These are local
samples; they do not establish cross-browser or cross-game performance.
A fresh two-way comparison with new browser instances measured game throughput
12.381 → 12.643 fields/s (+2.12%; 38,770.5 → 37,965.9 ms), with all four paired
game windows improving. Menu throughput was 27.483 → 27.568 (+0.31%; 17,465.2 →
17,411.5 ms), effectively unchanged. All 16 repeat endpoints matched. The repeat
supports a modest game gain, not a stable six-percent improvement. First/repeat
median game-window p95 was 159.0 → 151.55 ms / 151.25 → 150.60 ms.

An independent mixed scalar/load/store Wasm compiled-block prototype was also
checked and rejected in a separate comparison: it slowed the game by 6.79% and
the menu by 16.83%. Generated arithmetic was a small part of sampled work;
root-side admission and metadata remained costly. Passing value, timing and
browser comparisons alone was not grounds to adopt that prototype. Its compiler,
ABI additions, table allocation and flags are excluded from this increment.

### Validation and remaining work

Three original native test groups cover a real passive-plus-resident burst,
byte/word/long prediction with exact/short deadlines and non-consuming rejection,
and 24 combinations of PLL, physical bus width, instruction alignment and load
width. Integrated guests compare full CPU, RAM, cache, BSC, audio and pixel state
with ordinary execution and require actual prepared passive reads. Reinstating
the old guard fails the positive-path guest. Replacing external read completion
with the nominal cache-hit time fails the independent timing assertion.
All 1,333 native tests in 111 groups, formatting/build, native all-target and
Wasm Clippy with warnings denied, registered fixture reproduction, all 74
production-Wasm browser groups, 48 scheduler comparisons and 13 runner checks
pass. Full browser elapsed was 195,342 ms. Native validation used two test
threads; test content and CI concurrency are unchanged. Local runner validation
requires the installed Chrome channel and permission for its owned loopback
servers; initial environment-only attempts could not start the browser/server.

Five extended game checkpoints at fields 1800, 2100, 2400, 2824 and 3252 and
three reference PNG byte comparisons pass. Standard-build JS/Wasm bytes match
the measured frozen candidate. Exact-head hosted CI remains mandatory before merge.

The frozen selected Wasm has SHA-256
`a1c02008624ea5361e69732660567205ec018f6d8d68b4d7bcf42282a82df24d`.
No optional optimization switch, guest patch, frame skipping or relaxed clock
model is introduced. Private firmware, media, opcode data and captures remain
unpublished. **60 fields/s remains unmet**, as do the umbrella hardware and
general firmware compatibility criteria. Related to #17.

## Preserve Web animation pacing

Resetting the animation clock to each accepted RAF timestamp discarded its
fractional remainder. With rounded timestamps, a callback just before the
16.667 ms threshold was repeatedly skipped. Keeping the phase, allowing 1 ms
of timestamp rounding, and rebasing after a missed callback period using that
same rounding boundary avoids the artificial limit. Each callback still advances at most one
complete emulated field. A slow host does not accumulate a catch-up loop.
Rebasing uses the same rounding boundary as admission, so residual phase cannot
qualify a duplicate timestamp as another field.

RAF supplies a timestamp to the callback, and high-resolution time may be
coarsened or jittered by the browser. See the
[HTML animation-frame algorithm](https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#run-the-animation-frame-callbacks)
and [High Resolution Time's coarsening algorithm](https://www.w3.org/TR/hr-time-3/#dfn-coarsen-time).
The 1 ms allowance is a host presentation choice; hardware clocks and field
contents are unchanged.

An isolated Chrome check drove the actual app with three seconds of controlled
callbacks and both 0.1 ms and 1 ms timestamp rounding:

| Callback frequency | Previous presentation requests | Phase-preserving requests |
| --- | ---: | ---: |
| 60 Hz | 120 | 180 |
| 120 Hz | 120 | 180 |
| 144 Hz | 144 | 180 |

The regression in the existing Play UI check uses the repository-authored
BIOS-only guest and public Start/Pause/Resume controls. It initializes one real
guest field, then counts presentation requests independently of core speed by
replacing only that test instance's `advance_frame` method. Canvas, audio
draining and status updates still run. Timer polling leaves the controlled RAF
queue exclusively to the app. Coverage includes sustained 30 Hz callbacks,
the frequencies above, pause/resume, a 500 ms stall, a duplicate after every
ordinary callback as well as the stall, and
the one-field-per-callback bound. These are scheduler results, **not evidence
that a BIOS or game executes at real-time speed**.

Local validation passes all 1,333 native tests in 111 groups, formatting/build,
native all-target and Wasm Clippy with warnings denied, registered fixture
reproduction, the complete 74-group production-Wasm browser suite with 48
scheduler comparisons, and 13 runner tests. Browser-suite elapsed was 196,042 ms.
The new pacing cases run within the existing Play UI group, including 90
requests for three seconds of 30 Hz callbacks. Exact-head hosted CI and normal
review remain required before merge; no post-merge verification is required.

Further isolated core experiments retained matching paired CPU, cache, bus,
audio and pixel checkpoints, but did not justify adoption. Each ratio below
comes from its own four rotated 120-field game windows with Canvas; absolute
rates from separate runs must not be combined.

| Unselected core experiment | Game throughput change |
| --- | ---: |
| Prepare cold WRAM loads with physical refill timing | -0.62% |
| Reuse the prepared refill protocol at actual MA | -0.27% |
| Stop before replaying a provably rejected cold load | -0.48% |
| Elide rollback copies for already accepted MOV stores | -2.12% |
| Use explicit power-of-two tile-address shifts | -0.15% |
| Publish only the latest transactional cache-set version | -1.13% |
| Save only MOV-mutable CPU state for ordinary store rollback | +0.68% |

The small positive result in the last row does not justify its additional undo
API and maintenance. None of these trial executors, switches or diagnostics is
included. The selected change affects only host animation pacing. The normal
build's JS glue and Wasm remain byte-identical to the preceding selected build
(`a1c02008624ea5361e69732660567205ec018f6d8d68b4d7bcf42282a82df24d`).
Measured game throughput remains about 12.6 fields/s and menu throughput about
27–28 fields/s on this host. **The real Web 60 fields/s objective remains unmet**;
general firmware compatibility and the umbrella hardware criteria also remain
unmet. Related to #17.

## Keep transactional sound snapshots in stable storage

Cached CPU execution saves sound state before advancing sound speculatively.
Returning that large state inline through `Result`, error conversion and `Option`
caused bulk moves in the surrounding execution loop. Keep the saved `Sound` in
a `Box` so these wrappers transfer its handle. The snapshot contents, physical
RAM/audio undo logs, admission, clocks and rollback behavior are unchanged.
This is always enabled and adds no public configuration or API.

Native source sampling identified bulk moves around sound checkpoint creation
and return as a candidate cost. That sample is diagnostic only: adoption uses
the production Web JS/Wasm path, drawing every field to Canvas and draining PCM.
Each comparison below covers 480 fields, from 1200 through 1680, with rotated
variant order and no concurrent local builds, tests, profiles or warm-ups.
Rates are total fields divided by combined elapsed time, not averages of window
rates. All paired boot/input/scene and timed-window CPU, bus, audio and pixel
snapshots match.

| Comparison | Previous game fields/s | Boxed state game fields/s | Previous menu fields/s | Boxed state menu fields/s |
| --- | ---: | ---: | ---: | ---: |
| Eight rotated 60-field windows | 12.744 | 13.369 | 27.823 | 28.445 |
| Fresh instances, six rotated 80-field windows | 12.629 | 13.162 | 28.145 | 28.466 |

Game throughput improved 4.91% initially and 4.22% in the independent repeat;
menu throughput improved 2.23% and 1.14%. These are local measurements, not a
cross-browser or cross-game guarantee. Boxing the entire checkpoint instead
produced similar results (13.286 / 13.167 game fields/s); boxing only its large
state preserves the existing checkpoint interfaces. Merely combining the error
conversions did not improve throughput and is excluded.

Existing tests exercise complete sound restoration, overlapping/aliased RAM
writes, audio FIFO overwrites and error rollback. All 1,333 native tests in 111
groups, formatting/build, native all-target and Wasm Clippy with warnings denied,
registered fixture reproduction, all 74 production-Wasm browser groups with 48
scheduler comparisons, and 13 runner tests pass. Full browser elapsed was
208,577 ms. Five extended optional game checkpoints at fields 1800, 2100, 2400,
2824 and 3252 and three reference PNG byte comparisons also pass. Private firmware,
media and captures remain unpublished; original licensed guests supply mandatory
native/Wasm/browser coverage.

Standard-build JS glue and Wasm bytes match the measured frozen candidate. The
selected Wasm SHA-256 is
`2472f517b1a3840d295cff67ea8c941443d8ab1408c0fffb0d5308259e541de0`.
Exact-head hosted CI and normal review remain mandatory before merge; required
post-merge verification: none. **Real Web 60 fields/s remains unmet**, as do the
umbrella hardware and general firmware compatibility criteria. Related to #17.

## Elide sound rollback before the first possible control change

Cached bursts previously saved complete sound state whenever a passive read,
private peer or refill could produce widely spaced CPU retirements. Some selected
endpoints still precede the existing lower bound on the next possible sound-CPU
control write or RESET pulse. For those endpoints, use ordinary sound lookahead
without a checkpoint. Independent SCSP, DSP, RAM, MIDI and synthesis events still
execute. The strict `desired < cached_cpu_deadline()` comparison keeps potentially
rollback-requiring intervals on the existing transactional path. No deadline is
extended and no guest work, clock or output is skipped. This is always enabled.

Unlike an earlier unselected no-event experiment, this admits intervals containing
real independent sound work. The existing original dual-CPU polling guest now
requires such an elision through a test-only counter. It still compares complete
CPU/pipeline, sound, RAM, emitted PCM and interrupt state against ordinary shared
execution with live PCM/DSP work, control writes and RESET at both PLL settings.
Removing the control-bound guard causes the inherited instruction-refill oracle
to detect an unrollbackable sound prefix; restoring the guard passes that check.

### Web comparisons

Chrome 157.0.8103.52 used production JS/Wasm with Canvas presentation and PCM
draining for every field. Each comparison covers fields 1200–1680, rotates variant
order and stops all other local builds, tests, profiles and warm-ups during timing.
Rates use combined elapsed time. Paired boot/input/scene and timed game endpoints
match exposed CPU, sound, clock and pixel state.

| Comparison | Previous game fields/s | Control-window game fields/s |
| --- | ---: | ---: |
| Ten rotated 48-field windows | 13.137 | 13.738 |
| Fresh instances, six rotated 80-field windows | 13.048 | 13.625 |

Game throughput improves 4.57% initially and 4.42% in the independent repeat.
The fresh menu comparison is effectively unchanged: 27.881 → 27.911 fields/s.
All 18 menu endpoints match and that harness exits normally. An earlier optional
menu harness was stopped after its timing samples because browser shutdown
stalled; final-window assertion completion was unconfirmed, so that run is
excluded from acceptance. The fresh harness reports assertion completion before
closing contexts and the browser.

A compact display-word representation separately improved game throughput by
1.83% and 1.46%, but its combination with this change measured 13.531 versus
13.625 fields/s for this change alone. The compact representation is excluded.
A transposed display layout, single-integer captured words and idle-slot filter
also did not justify adoption. Conservatively shortening every burst to the
sound control bound lost existing accelerated refill/store coverage and was
rejected at native validation. No rejected trial is included.

### Validation and remaining work

The selected source passes all 1,333 native tests in 111 groups, formatting/build,
native all-target and Wasm Clippy with warnings denied, registered fixture
reproduction, all 74 production-Wasm browser groups with 48 scheduler comparisons,
and 13 runner tests. Full browser elapsed is 198,167 ms. These include the added
positive-path assertion and restored negative control above. Five extended game
checkpoints at fields 1800, 2100, 2400, 2824 and 3252 match, as do three explicit
reference PNG byte comparisons. Standard-build JS and Wasm bytes match the frozen
measured candidate. Exact-head hosted CI and normal review remain mandatory
before merge.

The measured selected Wasm SHA-256 is
`32771a07365f119a46d0cab4c38cff3eb99dce8a09c8b4327e30eb8c77664586`.
Private firmware, media and captures remain unpublished. **Real Web 60 fields/s
remains unmet**, as do umbrella hardware and general firmware compatibility
criteria. Required post-merge verification: none. Related to #17.


## Reuse coherent normal-tile address runs

Normal display acquisition repeatedly resolves the same pattern name and tile
geometry for adjacent source dots. Reuse the existing per-dot address plan within
one eight-source-dot cell when the normal screen has unit horizontal steps, no
mosaic or line/cell scroll and standard resolution. Eight-/sixteen-dot characters
and both flips retain their ordinary addressing. Character words still consume
the real port, bank grants and per-dot captures; color, palette and composition
remain live. Register and line-coordinate invalidation clears these derived runs.
This is always enabled, with no runtime setting.

Historical per-dot name captures take precedence. Filling an uncaptured dot
requires the currently retained name's complete address/width/data and source
group to match. Two-word names additionally prove that the held packet contains
both raw words actually consumed by the decoder. A one-to-two-word mode change
can otherwise combine an old first word with a new second packet; a valid
per-dot plan must not spread that mixed name into a future uncaptured dot.
Rotation and unsupported coordinate cases retain their existing decoders.

### Initial Web comparison (Rust 1.99)

Chrome 157.0.8103.52 runs production JS/Wasm with Canvas presentation and PCM
draining for every field. Each variant covers fields 1200–1680 in six rotated
80-field windows, with other local builds, tests, profiles and warm-ups stopped
throughout timing. Rates divide 480 fields by combined elapsed time.

| Scene | Previous fields/s | Coherent tile runs fields/s |
| --- | ---: | ---: |
| Game | 13.569 | 14.142 |
| BIOS menu | 27.847 | 28.085 |

Game throughput improves 4.23%; all six windows improve individually. A fresh
eight-window repeat measured 13.527 → 13.854 fields/s (+2.42%), with all
32 game and 32 menu endpoints matching; menu measured 28.101 → 28.339. Paired
boot/input/scene and all 18 timed endpoints per scene match exposed CPU, sound,
clock and pixel state. A one-word-only specialization measured 13.687 game
fields/s and was excluded because its smaller benefit did not justify selecting
it over the coherent two-word implementation.

### Correctness and remaining work

Three original tests add an independent seven-color pixel grid covering 72
name-width/tile-size/flip/unaligned-scroll combinations; timed group/data identity
cases at both name widths with independently predicted pixels and exact port
traces; and the mixed-word mode transition above. Test-only counters require the
optimization to execute. Reference paths bypass reuse while retaining historical
per-dot plans where a fully literal second decode would consume a lost word.
Removing group, data, flip or two-word coherence guards produces the independently
predicted wrong pixels; restoring each guard passes its oracle.

The selected source passes all 1,336 native tests in 111 groups, formatting/build,
native all-target and Wasm Clippy with warnings denied, registered fixture
reproduction, all 74 production-Wasm browser groups with 48 scheduler comparisons,
and 13 runner tests. Full browser elapsed is 206,747 ms. An initial formatting
check caught indentation in the expanded fixture; formatting was corrected before
the complete passing validation run.

Five extended optional game checkpoints at fields 1800, 2100, 2400, 2824 and 3252
match, as do three explicit reference PNG byte comparisons. Standard-build JS and
Wasm bytes match the measured frozen candidate; Wasm SHA-256 is
`dc970316cba7def5f392d5829176b6d61c1ab08c7b4ddb214ba5ff7a209f006a`.
CI subsequently updated its stable compiler to Rust 1.100 and rejected four
existing indexed loops under the new Clippy diagnostics. The cache-way and
window/rotation table loops, plus one test-only on-chip initialization loop, now
use enumerated array iterators with the same order and bounds. No lint is
suppressed. Native all-target and Wasm Clippy pass with Rust 1.100. The normal
Rust 1.100 Web build matches the frozen final candidate byte for byte; its Wasm
SHA-256 is `10bed658d7331e34fec0c6df364269712bd49003175b7a6bff816e35857d4a6c`.
The earlier hash identifies the initial Rust 1.99 comparison, not this final
compiler build. Revised-head Web timing and validation are recorded in
[PR #133](https://github.com/takahirox/saturn-rust/pull/133).

Private firmware, media and captures remain unpublished; original licensed guests
supply mandatory native/Wasm/browser coverage. Exact-head hosted CI and normal
review remain mandatory before merge.

**Real Web 60 fields/s remains unmet**, as do umbrella hardware and general
firmware compatibility criteria. Required post-merge verification: none.
Related to #17.

## Web optimization experiments (2026-11-13)

Related to [#138](https://github.com/takahirox/saturn-rust/issues/138) and #17.
The [primary-source research](web-optimization-research.md) compares Yabause,
Kronos, Yaba Sanshiro, Beetle Saturn, QEMU and v86, including cached execution,
JITs, idle recognition, SIMD, GPU rendering and host threading.

### Reproducible game measurement

Baseline source: `2d6b17f0979fb798dc826723fe7a50e44d1ffdc0`. Local measurements
use macOS 27.2.1 and headless Chrome 157.0.8103.52. The exact processor model was
unavailable to the sandbox. Production builds retain wasm-bindgen 0.2.129,
Binaryen 127 and the unchanged build script; compiler versions below are explicit.
These measurements characterize this host/toolchain rather than other devices.

Each module warms for three fields, then cold boots independently. Comparisons
alternate execution order over matching continuous windows. Boot/skip is outside
timing. Every measured field includes Canvas upload and PCM draining/checksum;
competing local builds, tests and profiles are stopped during timed intervals.
The BIOS and mounted CUE/track data remain local. No game-specific reset or
firmware patch is used. The late-game interval visibly reaches the game's book
selection screen with both SH-2 processors running. It is one defined workload,
not evidence covering arbitrary gameplay.

To reproduce with authorized equivalent local media, save both runtime files
from each build in separate directories, then use the benchmark's `--candidate`
and `--baseline` arguments together with `--bios`, `--disc` and `--track`.
The controller timeline uses Right (`0008`) at fields 300, 316, 332, 348, 364 and
380, releasing eight fields after each; A (`0040`) at 416, released at 424; and
Start (`0080`) at 2800, released at 2808. The late-game measurement uses
`--skip 3600 --frames 80 --runs 6 --continuous --draw`. Earlier game measurements
omit the later Start event and use `--skip 600 --frames 80 --runs 4`; BIOS-only
uses `--skip 1200 --frames 80 --runs 4`. Both also use `--continuous --draw`.
The original guest uses `--frames 60 --runs 4 --continuous --draw` without private
inputs. Throughput divides total measured fields by total elapsed time. Different
scenes/inputs cannot be compared directly with historical rates above.

A Rust 1.99 late-game baseline CPU profile attributes 23.8% of sampled self time to
cached-burst execution, 7.8% to display acquisition, 7.0% to sound advancement and
5.9% to VDP1 advancement. These are sampled self times, not total subsystem shares.

The benchmark now accepts mounted discs, freezes/hashes runtime files, records
p50/p95/p99/max timing, and compares exposed master/slave CPU endpoints plus
sound, clocks, framebuffer and PCM results. Browser endpoint equality supplements
native ordinary-step differential oracles; it does not prove every internal
state equal. ISO and multi-track CUE smoke checks use original repository fixtures
and pass equality in cold and continuous modes. Syntax, local links and staged
whitespace checks pass.

### Rejected passive-read protocol versions

A candidate replaced complete bus-protocol checkpoint copies with immutable
version indices and reused vector capacity. The initial Rust 1.99 late-game
comparison appeared promising, but fresh-browser and actual CI-artifact results
did not reproduce it:

| Comparison over fields 3600–4080 | Baseline fields/s | Candidate fields/s | Change |
| --- | ---: | ---: | ---: |
| Initial Rust 1.99, six 80-field windows | 18.229 | 19.076 | +4.65% |
| Fresh Rust 1.99, four 120-field windows | 18.800 | 18.742 | −0.31% |
| Actual Rust 1.100 CI artifacts, six 80-field windows | 18.938 | 18.611 | −1.73% |

All six CI-artifact windows regress. The change is rejected, including its host
scratch field and version-specific test. The initial median window p95/p99 of
56.35/57.45 → 53.10/53.80 ms is not an adopted improvement. The fresh repeat has
53.95/54.55 → 54.20/54.90 ms, with 56 ms maximum for both variants. These are
medians of window percentiles, not pooled percentiles or long-run latency bounds.

The initial candidate also measured 16.172 → 16.133 fields/s in the earlier game
(−0.24%), 62.367 → 60.787 on the original loop (−2.53%), and 41.480 → 40.969 on
BIOS-only (−1.23%). All comparisons preserve exposed guest endpoints.

Artifact SHA-256 inventory for the rejected trial:

- Rust 1.99 baseline: `033febfddf664aaabbbb9a4064bc117925fdbc62cfb7d417d6a6f54fc36102b1`.
- Initially measured candidate: `092a447915aea1d4b80a1f5aff07c15b0c337a913c6d9a1698818824b90eb2da`.
- Fresh-repeat candidate: `261e9f0e5f36c264110220bb87bd3067e0f44acb8d055f609b1476ea27112cee`.
- Rust 1.100 CI baseline: `bba1401a67073fe75236d01afdbf2e840d4a72d37301964387a4fdf4da3bfdc7`.
- Rust 1.100 CI candidate: `e83a9a56717edb81bdb7a9cc74dcb8734aace7d28084c0bbbbe88155e00cf52f`.

The two Rust 1.99 candidates have identical JS and complete Wasm code sections;
only 68 source-location data bytes differ after comments. Correctness passed
1,338 native tests in 111 groups, native/Wasm Clippy, fixture checks, Web build,
13 runner tests and focused read/repeat invalidation negative controls. The
runner's first sandbox-restricted attempt failed at loopback listeners; rerunning
with the required local access passed. Correctness alone did not justify adoption.

### Other trials excluded from the implementation

All comparisons use matching baseline/candidate endpoints. Different scenes are
identified explicitly; these independent trials cannot be multiplied together.

| Isolated trial | Observed throughput change | Decision |
| --- | ---: | --- |
| Borrow initial CPU/local cycle anchors | +0.53% in a historical game interval | Inconsistent windows; revert. |
| Copy-free cycle repeat plus global SIMD128 | +0.73% in that interval | Inconsistent windows; revert both. |
| Prepared MOV stores | +0.43% in that interval | Inconsistent windows; revert. |
| Stage MOV bus phases before CPU publication | −2.76% in the late-game interval | Revert despite passing targeted correctness tests. |
| Shared cached dispatcher with an outlined Wasm function | −0.78% in the earlier game | Revert; a smaller function did not improve throughput. |
| Box the rare CPU fault payload | −0.21% in the earlier game | Revert; smaller CPU snapshots alone did not help. |
| Cap one-caller inlining | −0.15% on the original guest | Keep standard settings. |
| Rust opt-level 2 | +0.02% on the original guest | Keep standard settings. |
| Replay every rejected CPU step from burst origin, without per-instruction CPU copies | +4.60% on the original guest, −2.83% in the earlier game | Reject the unbounded-replay design; evaluate retained checkpoints separately. |
| Retain per-instruction CPU copies and reuse checkpoints only for existing shortened-prefix replay | −0.13% on the original guest, −0.82% in the earlier game | No demonstrated benefit in those workloads; exclude this isolated variant. |
| Box the detailed SMPC payload inside BusError | −2.02% on the original guest, −1.23% in the earlier game | Revert the payload/API and ownership changes; compact types alone did not help. |

### CPU recovery prototype and final execution-class guard

The initial CPU-recovery prototype removes full CPU copies before fallible
ordinary instructions. After a rejected step or sound retirement-gap rejection,
the local bus journal rolls back immediately. Publication reconstructs the
selected prefix from an existing cycle checkpoint at or before that endpoint,
falling back to the immutable burst origin. The same checkpoint can shorten an
already-required shared-horizon replay. No periodic checkpoint or instruction
class is added; reconstruction uses the ordinary CPU interpreter.

With local Rust 1.100, the prototype improves the late-game interval from
18.821 to 19.410 fields/s (+3.13%) in six 80-field windows. A fresh four-window
120-field repeat reproduces 18.993 → 19.601 (+3.20%). Every paired window
improves and exposed guest endpoints match. The repeat's median window p95/p99
is 53.60/54.00 → 52.15/53.05 ms, with maxima 54.70 → 54.00 ms. Earlier game is
flat (16.189 → 16.154, −0.22%); the original loop improves 64.137 → 67.314
(+4.95%), but BIOS-only regresses 43.669 → 41.715 (−4.47%).

An uncached-ROM snapshot guard does not fix BIOS-only (43.166 → 40.745,
−5.61%); its measured endpoint is outside ROM. That variant is excluded. It
measures +5.03% on the original loop and +1.36% in the earlier game, illustrating
why one scene alone is insufficient for selecting the recovery strategy.

The final candidate uses the existing peer schedule to select recovery:
private-peer bursts use deferred CPU recovery and retained checkpoints, while
solo CPU execution keeps ordinary per-instruction rollback snapshots. A single
lazy snapshot slot is reused within a solo burst. Scalar/prepared paths,
hardware deadlines, guest clocks, memory effects and ordinary errors retain
their existing rules.

Both local baseline and final candidate use Rust 1.100.0 with unchanged
production flags. Baseline source is `2d6b17f`; its Wasm SHA-256 is
`d4190de73d52f737f526f285ade9ee91ab024c66f36b12a8bd4d04e13db16dd2`.
Final candidate SHA-256 is
`778be960b1243209bdf90a16219dd3c63e9713c72cd290ab63ccfeaaf8c86532`.
The earlier unconditional prototype has SHA-256
`b5cd3badbdffc17787e9d2445fa19901625da3b4e6bd71f2d606bc773b60482e`;
its game rates must not be attributed to the final candidate without measurement.
Local and hosted builds are distinct artifacts; compare matched pairs from each
build environment.

| Final candidate, local comparison | Baseline fields/s | Candidate fields/s | Change |
| --- | ---: | ---: | ---: |
| BIOS-only, fields 1200–1520, four 80-field windows | 43.342 | 43.509 | +0.38% |
| Original loop, fields 0–240, four 60-field windows | 63.238 | 63.083 | −0.24% |
| Earlier game, fields 600–920, four 80-field windows | 16.060 | 16.233 | +1.08% |

The BIOS slowdown is removed and the original loop is effectively flat. Final
private-peer game comparisons, fresh-browser repeats and actual hosted-artifact
results are recorded in the PR linked from #138 and are required before adoption.
Initial gains alone are insufficient, as the rejected protocol-version trial
shows. All measured exposed guest endpoints match.

The final candidate passes all 52 existing cached-execution differential tests
with Rust 1.100, retaining full CPU/cache/bus assertions against the independent
ordinary-step scheduler. A negative control restoring the wrong retained CPU fails two existing cases,
covering polling/sound-control phases and uncached WRAM boundaries. Native
all-target and Wasm Clippy with warnings denied pass. The standard Web rebuild
matches the frozen final candidate JS/Wasm byte for byte. Complete
native/Wasm/browser/aggregate CI must pass for the final PR head; its results
are recorded in the PR. Earlier prototypes pass the full hosted suite, but those
runs do not validate this execution-class guard.

### Acceptance limits

The benchmark drains audio but does not run the production AudioWorklet consumer
or measure audible underflows. **Sustained real Web 60 fields/s remains unmet.**
Broader gameplay, transition and audio-delivery acceptance remain open under
#138; general hardware/firmware compatibility remains outside this increment.
Private media, profiles, captures, logs and experiment artifacts are not published.
Required post-merge verification: none.

## Follow-up from main 87a18a9

This iteration uses the previous final local Wasm (`778be960…86532`) as its
baseline, rather than the older pre-PR #139 artifact. A fresh 120-field Chrome
profile after field 3600 attributes 23.76% of self samples to `cached_batch`,
7.88% to sound-domain advancement, 7.74% to display acquisition, 5.96% to VDP1
advancement and 1.66% to the local cached-memory snapshot helper. These are
sampled self times, not additive inclusive costs of the CPU path.

A separate temporary instrumented build counts work over the same interval.
Its exposed endpoint equals the uninstrumented build; its timings are excluded.
Of 1,301,046 attempted bursts, 935,668 are admitted and 839,485 publish a prefix.
All admissions use a peer schedule. Published prefixes retire 39,899,601
instructions, averaging 47.53 per publication. Preparation plans 40,611,050
instructions, including 189,788 skipped through proven cycle repetition.
Control preparation is attempted 10,362,123 times, ordinary fallback 2,987,094
times, and local memory snapshots are taken 16,272,744 times. CPU recovery
replays 1,812,881 instructions, 4.49% of physically planned instructions.
The mixed prepared-load/scalar/control workload gives block reuse room beyond
the existing register-only blocks. Replay alone cannot explain the whole cost.

The first trial suppresses sound reference-clock conversions when only
checkpointed sound can consume the retirement records. It passes the existing
cached tests and Clippy but measures 16.383 → 16.422 fields/s (+0.24%) in the
earlier game and 64.019 → 63.613 (−0.63%) on the original loop. Those four-window
comparisons do not justify adoption; the trial is reverted.

The native harness now supports mounted CUE media, explicit track files and
continuous windows, and drains/checks PCM rather than leaving the output ring
unconsumed. On the baseline implementation, the later game interval 3600–4080
measures 23.799 fields/s across six 80-field native windows. Its existing master,
clock, RAM and pixel endpoint fields equal the matching Web endpoint. Against
the earlier approximately 19.8 fields/s Web result, native is only about 1.20×
faster. This is evidence to prioritize core work, rather than attribute the
remaining roughly threefold Web gap entirely to browser execution. Native
framebuffer copying and browser Canvas presentation are different host paths;
this is not a pure compiler/backend ablation.

The next candidate recognizes an already-ready cached branch before broad
operand admission. Those branch families have no operand transfer. Their IFs
use the ordinary speculative-fetch filter, so they cannot consume a passive
MMIO read sequence; uncached ROM and WRAM aliases explicitly retain the full
protocol snapshot. Clock, replacement state, retained IF, epochs, refill/store journals
and failure restoration remain active. This specializes the existing path
rather than caching plans by raw RAM PC, which would lose cache visibility.

With standard production flags, the initial branch prototype's Wasm SHA-256 is
`261ffac04b81b41843eb01851cd91327972fc733dfc4b45f712fa9331713b25f`.
Its six-window Web comparison improves 18.766 → 19.638 fields/s
(+4.65%) over fields 3600–4080. Every paired window improves and exposed CPU,
sound, PCM and display endpoints match. Existing cached-related tests pass
(58 selected tests), as does native all-target Clippy with warnings denied.
A negative control removing the uncached-ROM snapshot exception fails the
existing ROM-fetch differential test on read-protocol clock rollback; the
guard is required, rather than dead compatibility code. Review also found that
a passive WRAM alias can be a branch target. The final guard retains that
protocol too, with an original regression that actually fetches the alias and
restores the consumed bus state. The initial prototype's timings do not validate
this final guard and are not evidence for adopting the earlier variant.
The guarded artifact is
`5988f81b89b797aa7151217edb43c25b3a1c9a75900c3a4f4ab7c69107e0330e`;
all 59 cached-related tests and native all-target Clippy pass for that source.
Fresh-browser repeats, other workloads and final-head CI are required before
adoption; their results belong in the linked validation PR. These absolute
rates are from a different session than PR #139 and must not be combined into
an additional unmeasured speedup.

### Executed Beetle Saturn comparison

The pinned reference is `libretro/beetle-saturn-libretro` at
`30f4c12072d265c9e553dcb29386059114945dea`, built locally with Apple Clang,
`make platform=osx LTO=1 WANT_JIT=0`, and, for the synchronous renderer,
`NEED_THREADING=0`. The libretro runtime options also disable SH-2, SCU and SCSP
JIT and auto RTC, select full CPU cache emulation and retain the default exact
interleave setting (`0`). Audio and software video remain enabled; the local
frontend consumes PCM with a rolling checksum and copies every delivered frame.
Both cores use the same authorized Japanese BIOS; the reference automatically
selects Japan/NTSC from the disc and retains its default cartridge selection.
There is no throttle, vsync or frameskip. Boot/loading and endpoint captures are
outside timing. The core reports an NTSC target of 59.826503 Hz and 44,100 Hz audio.

The original controller timeline and fields 3600–4080 reach the same visible
book-selection scene with full-cache emulation. Six continuous 80-field windows
give 198.982 fields/s with synchronous rendering and 176.286 with the render
thread. Reference variants produce equal delivered PCM/pixel endpoints at each
window, with 80 video callbacks per window. Thus renderer parallelism does not
explain the reference's advantage in this scene; its queue costs more here.
Default data-only cache runs reach a different point in the boot/game sequence
under these inputs and are excluded from this scene's speed comparison.

The reference is approximately 8.36× faster than our 23.799 native baseline on
this host and visible workload. This is not a correctness equivalence claim:
the cores have different timing models, display cropping and host delivery paths,
and the reference's default `_LOW_ACCURACY_` dispatch fusions are enabled in
these builds. Our native/Web ratio is much smaller. Together with the measured
snapshot/admission counts and inspected reference event/dispatch loop, these
results support investigating execution/synchronization overhead rather than
assuming Web itself or lack of renderer threads causes the entire gap.
They do not assign an exact portion of the gap to any one algorithm.

Only our repository's original licensed native/Wasm/browser guests gate changes.
The externally built core and all private inputs, captures and raw logs remain
local. These unthrottled reference measurements are not a claim that our Web
implementation meets real-time or general compatibility acceptance.

### Pair preparation correction

The guarded prototype's first six-window comparison gives +1.88%, but a fresh
four-window repeat gives only +0.11% overall (18.127 → 18.148 fields/s). It does
not reproduce a convincing combined gain. The first pair is −6.00%, while the
remaining pairs are positive. These results remain provisional rather than
adoption evidence.

Inspection finds that the old harness boots and measures the first runtime,
then boots the second runtime before measuring its matching window. With 3600
skipped fields, that first pair is separated by several minutes; subsequent
pairs alternate nearby. This permits host-state drift to confound the first
comparison. It does not prove that drift explains the discrepancy.

The harness now prepares every runtime to the requested field before timing
either one, for both cold and continuous runs. Reports identify this method as
`preparation: "all-variants-before-timing"`. Repeat the guarded comparison with
this method and reverse the artifact assignments in a fresh browser to
counterbalance initialization/execution order. Guest skip fields, input and
state equality remain unchanged. A green earlier CI head or the initial
prototype's +4.65% cannot substitute for this final performance validation.

### Decision after corrected, counterbalanced comparisons

Both runs use the corrected preparation method, standard production artifacts,
the same input and fields 3600–4080, Canvas output and PCM checks. The first
uses six 80-field windows; the fresh browser uses four 120-field windows with
the artifact assignments reversed. The rates below identify the actual source
artifact rather than the harness's swapped `baseline`/`pkg` labels.

| Preparation and initial execution order | Main fields/s | Guarded prototype fields/s | Change |
| --- | ---: | ---: | ---: |
| Main then guarded prototype | 19.101 | 19.403 | +1.58% |
| Guarded prototype then main, fresh browser | 19.542 | 19.396 | −0.75% |

Every pair improves in the first run; every pair regresses in the reversed run.
All exposed guest endpoints match. This is not an order-independent performance
gain, so **the branch-admission/protocol-snapshot optimization is rejected**.
Both runtime changes and the trial-specific alias regression are removed from
the final implementation. Its emulator core equals main `87a18a9`; only the
benchmark tools and investigation record change. Earlier prototype rates must
not be described as adopted speedups.

The preparation correction also equalizes live guest population. Previously,
the first continuous baseline window had only one live guest, while the second
runtime's first window had two. This and the multi-minute gap were actual
measurement asymmetries. Correcting them does not identify the cause of the
remaining order dependence; compiler placement, host state and memory effects
are not individually isolated by these measurements.

Five-second samples of the owned native processes supplement the source
comparison. In our baseline, display acquisition is 11.41% inclusive and sound
lookahead/checkpoint is 17.68% inclusive, including actual sound execution;
VDP1 advancement is 8.37% inclusive. These overlap inside cached bursts and
must not be added as CPU-only costs. Memory copying is 4.20% self time, with
97 of 160 copy samples immediately attributed to sound lookahead/checkpoint.
The reference profile instead concentrates in its compact master loop, slave
continuation, instruction fetch and specialized memory handlers. Different
inlining and timing models prevent a numerical attribution of the entire
cross-core speed gap to one mechanism.

The supported next targets are reusable execution/admission plans and resumable
execution, narrower display capture and sound state preservation. Copying a
native recompiler backend or moving rendering to a thread alone is not shown
to solve the gap. Sustained Web 60 fields/s and production audio-delivery
acceptance remain open under #138. Required post-merge verification: none.


## Own VDP2 fetch state directly (2026-11-14)

Continuation from main `bbd4a48`, related to #138 and #17. The actual Web game
still runs near 20 fields/s; this is a small production improvement, not completion
of the real-time objective. `DisplayFetch` now owns its buffers directly. Decoder
queries update individual `Cell` values, while resize/reset still requires
exclusive VDP2 access. This removes whole-pipeline runtime borrow guards from
word/dot acquisition and composition. Physical read edges, retained words,
per-dot captures, address planning, sample values and bus arbitration are unchanged.
The existing literal-address, mosaic, rotation and contending-write oracles retain
their expected results; only their access to the private representation changes.

The workload remains the authorized BIOS-mounted CUE, the recorded controller
sequence, skip 3600, and six continuous 80-field windows ending at 4080. Chrome
157.0.8103.52 includes Canvas presentation and PCM generation/draining. Every
variant completes boot before timing starts; no local compilation, tests or
profiles run alongside either preparation or throughput measurement. Private
inputs, captures, profiles, raw logs and the experimental reference port remain
local and ignored.

| Actual-game comparison | Baseline fields/s | VDP2 fields/s | Change |
| --- | ---: | ---: | ---: |
| Alternating pair | 20.16273 | 20.49942 | +1.67% |
| Fresh rotating-order three-variant repeat | 19.90396 | 20.15587 | +1.27% |

All six VDP2 windows improve in both runs, and every corresponding exposed CPU,
clock/counter, PCM and pixel endpoint matches. The repeat also evaluates the
independent rejected CPU trial below; all three variants are prepared before
measurement and their order rotates across the six windows. Its third variant
must not be counted as part of the VDP2 improvement. The original busy video/audio
guest measures 53.20014 → 53.62090 fields/s (+0.79%).

Median window p95/p99 field times are 50.50/51.40 → 49.65/51.10 ms in the first
pair and 51.15/52.20 → 50.65/51.25 ms in the fresh repeat. These are medians of
window percentiles, not pooled distributions or long-run latency guarantees.
The baseline Wasm SHA-256 is
`0920c35a9f27c2d06e5a4da816c3dda5a024b75c8ff263284f3487c803fb685e`;
the first candidate is
`e4ea32ada17549aded346085175075ea53e40615ee2642a154edca2317824e74`;
the finalized candidate used in the repeat is
`f3150bbb55ae15afe5040f4ab962bc826ddd4b183f8edc13286ffd117c131d20`.

Local checks pass 65 VDP2 tests, 10 bus VDP2 acquisition tests, 12 video-write
competition tests and all-target/all-feature Clippy. Two initial bus test filters
matched zero tests; the corrected `bus::transactions` filters run all 22 tests.
Complete native/Wasm/browser CI and full review remain required before merge.

### Rejected independent trials

| Trial | Actual-game baseline → candidate fields/s | Decision |
| --- | ---: | --- |
| Exact incremental rational sound-clock conversion with rewind/large-jump fallback | 20.17502 → 19.91528 (−1.29%) | Revert, despite clock/checkpoint/SCSP/cache differential tests passing. |
| Real B-bus RAM load/store continuations retaining bus and sound arbitration | 20.17214 → 20.16358 (−0.04%) | Revert; no measured improvement. Both SH-2s, all transfer widths, B-bus endpoints and concurrent 68000 writes match the ordinary scheduler. |
| Defer cycle anchors until a short backward branch appears | 20.15587 → 19.45147 (−3.49%, both include VDP2 ownership) | Revert; original-busy +0.21% does not carry over to the game. Existing 52 cached scheduler tests pass. |

These variants preserve the measured endpoints but do not justify adoption.
The last trial removes early recovery checkpoints as well as detection copies;
its regression does not isolate those two effects.

A local single-threaded, non-JIT Emscripten build of the pinned Beetle core has
also been executed. Its apparent 226–230 fields/s is **invalid game evidence**:
the captured screen is black, display remains disabled and the BIOS waits for
SCU DSP completion. All 256 DSP program words are zero at the diagnostic boundary.
The port's startup failure is still under investigation; native Beetle results
above remain separate. No external core code is included in this change.

Sustained 60 fields/s, broader gameplay/transitions and real-time audio delivery
including underflows remain unmet. #138 and the active real-time goal stay open;
this checkpoint does not establish general firmware compatibility or hardware
completion.


## Execute resident branches from proven cache words (2026-11-14)

Continuation from main `b3ae14e` and the VDP2 ownership change, related to #138
and #17. The production cached executor now constructs a complete resident-branch
IF schedule before publishing CPU, replacement or retained-prefetch state. Its
admission step resolves the actual
cache words, retained halfword and ordered LRU edits once, including staged cache
versions. Only after the complete schedule and existing sound/observer horizon
are proven does it publish those edits and retire the branch. Cache misses,
uncached/peripheral targets, unavailable IF/ID pairs and faults retain the original
path. Branch conditions, delay slots, link state, WB interlocks, retained EX,
interrupt inhibition, physical cache visibility and clock endpoints are preserved.
This is a production optimization, not completion of the separate kernel prototype.

An initial version proves each hit and then performs the original cache reads.
Its first paired game observation is 19.91561 → 20.45086 fields/s (+2.69%), but
it falls to 20.48236 → 20.52124 (+0.19%) in a fresh rotating-order comparison.
That version is not selected. Reusing the proven words and LRU edits removes the
second cache lookup and demonstrates the following repeated improvement:

| Actual-game comparison, fields 3600–4080 | VDP2 baseline fields/s | Selected branch fields/s | Change |
| --- | ---: | ---: | ---: |
| Rotating-order baseline/initial/selected, six 80-field windows | 20.48236 | 20.95466 | +2.31% |
| Fresh reversed-label pair, six 80-field windows | 20.51405 | 20.95923 | +2.17% |

Every selected-candidate window improves and corresponding exposed CPU,
clock/counter, PCM and pixel endpoints match. All runtimes finish preparation
before measurement; local builds, tests and profiles remain separate from both
preparation and timing. Chrome 157.0.8103.52, the same deterministic controller
sequence, continuous execution, Canvas and PCM draining remain unchanged.
The original busy video/audio guest measures 53.01446 → 52.90461 (−0.21%, flat).
These observations are not a general gameplay or real-time audio acceptance claim.

Median window p95/p99 is 49.65/50.25 → 48.50/49.60 ms in the rotating-order run,
and 49.65/51.00 → 48.55/49.55 ms in the reversed pair. These are medians of window
percentiles, not pooled distributions or long-run guarantees. The VDP2 baseline
Wasm SHA-256 is
`f3150bbb55ae15afe5040f4ab962bc826ddd4b183f8edc13286ffd117c131d20`;
the rejected initial branch variant is
`68e9104e53bb7b718b2ffb1fc22e556b65a8b5b5753cf8bc0bbc70e019c17562`;
the selected word-reuse variant is
`40bb2d54f694cf75ca3aa9ae1038e0e80bd430f806457779bd0c2d22c3e5ed30`.

Local validation passes an exhaustive branch-encoding differential test against
the original timed IF/ID helpers, with both conditional outcomes and nine WB/EX
configurations. It compares complete CPU state, fetch/discard ordering and their
clocks. The existing 52 cached-scheduler differential tests pass, including an
assertion that the resident branch path executes. Eight cache tests pass; the
existing peek/read oracle additionally verifies that applying an opaque LRU proof
matches an ordinary cache read without publishing replacement changes early.
Native all-target/all-feature Clippy, Wasm all-feature Clippy, formatting and
whitespace checks pass. Complete exact-head CI and full review are required
before merge.

### Reference instruction-volume investigation

A separate local diagnostic build of the pinned, synchronous, full-cache Beetle
core disables JIT and SH-2 fusions and counts issued ISA words. Identical fresh
SMPC save seeds and controller input produce matching PCM, pixel, audio-frame and
field endpoints in all six windows against the unmodified conservative core.
The instrumentation's FPS is excluded from performance evidence. Counting begins
at instruction issue, so an unfinished field-boundary instruction can differ from
a retirement count by about one per CPU.

The reference issues approximately 345,330 master and 84,226 slave instructions
per field in this book-selection interval. Our exposed logical retirement counts
over the late 3840–4080 interval average approximately 336,419 master and 192,516
slave instructions per field. The master volumes and dominant call/stack/poll
instruction families are similar. The slave remains in a three-instruction FRT
poll in the reference; our scheduler already folds proven peer polling periods
while retaining logical retirement counts. These figures therefore do not measure
host instruction executions equally, establish timing equivalence or identify a
hardware defect. They support investigating the cost of host execution and
synchronization, rather than attributing the large master throughput gap solely
to a larger guest instruction volume. Private diagnostic code, inputs, saves,
captures and raw counters remain ignored and local; no reference-core code is
adopted.

The selected Web game still runs near 21 fields/s, requiring about 2.86 times
more throughput for 60. Representative broader gameplay/transitions and real-time
audio-underflow acceptance remain unmet. #138, #17 and the active real-time goal
stay open; no general firmware compatibility or hardware-completion claim is made.

## Dispatch cached execution by the existing instruction class (2026-11-15)

Related to #138 and #17. Baseline is main `6a90c1b`; this is another partial
throughput increment. A fresh local diagnostic build counts 161,481,747 master
retirements over fields 3600–4080. It attempts 152,579,210 scalar blocks, of which
117,648,013 (77.1%) return zero. Successful blocks average 1.279 instructions.
Prepared WB scalars, loads and resident branches account for another 29,995,187,
34,151,807 and 41,340,704 planned instructions respectively. Its final exposed
CPU/clock/PCM/pixel endpoint equals the corresponding uninstrumented run;
instrumented elapsed times are excluded from throughput evidence.

The candidate reads the existing instruction descriptor's execution class once
before trying cached paths. Register-only instructions enter the scalar paths,
ordinary MOV loads enter prepared execution, and recognized branches enter
resident control preparation. RTE, TRAPA, system transfers and other instructions
retain their existing fallback. Resident preparation already checks the running
state, address error, delay slot and matching IF/ID pair, so its caller's duplicate
control-readiness probe is removed. Cache reads, pipeline rules, sound guards,
observer horizons, recovery and guest retirement positions keep their existing
behavior. No address-indexed decoded-code cache is introduced.

Production builds use Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127 with
unchanged release flags; the browser is headless Chrome 157.0.8103.52. Baseline
Wasm SHA-256 is
`40bb2d54f694cf75ca3aa9ae1038e0e80bd430f806457779bd0c2d22c3e5ed30`;
classification-only candidate is
`464639fa99636abb0a2682c09a6cad87f01d94f6abd5d8f6af71d73fe2f09548`.
Both use the workload/controller sequence above: cold boot, skip 3600 fields,
then six continuous 80-field windows, drawing every field and draining/checking
PCM. All variants finish preparation before timing, with no concurrent local
builds, tests or profiles during preparation or measurement.

| Comparison | Main fields/s | Classification fields/s | Change |
| --- | ---: | ---: | ---: |
| Alternating pair, main initialized first | 20.93976 | 21.45203 | +2.45% |
| Fresh rotating three-way run, classification initialized first | 20.69938 | 21.44676 | +3.61% |
| Original busy sound/video guest | 52.82310 | 53.11850 | +0.56% |

All twelve paired game windows improve and corresponding exposed endpoints
agree. Candidate window p95 ranges are 47.1–48.0 ms initially and 47.4–47.8 ms
in the repeat; p99 ranges are 47.7–49.5 and 48.1–49.1 ms. Main's repeat includes
a 55.9 ms field, so the larger second aggregate gain includes host variation;
the candidate's absolute throughput is consistent across the two fresh runs.

The third artifact adds an early check of the scalar block's existing pipeline
readiness condition. It measures 21.04405 fields/s, 1.88% slower than the
classification-only artifact, despite passing the targeted pipeline test and
all 52 cached-execution differential tests. That addition is rejected. A prior
resident MOV-load/WB-scalar proof-value reuse trial also passes corrected
sign-extension and cached-execution checks but measures 20.94725 → 20.79065
fields/s (−0.75%); it is excluded.

The exhaustive instruction-descriptor test compares all 65,536 execution classes
with independent literal scalar/load/control classifiers. All 52 cached-execution
scheduler differential tests and native all-target Clippy pass. Exact-head
native/Wasm/browser CI and final review remain required before merging.

Approximately 21.45 fields/s still needs about 2.80 times more throughput for
60. Sustained real-time, broader gameplay/transitions and production audio
underflow acceptance remain unmet. #138, #17 and the active goal stay open.
Private inputs, diagnostic traces and captures remain local and ignored.
Required post-merge verification: none.

## Rejected follow-ups and refreshed profile (2026-11-15)

Baseline is the classification-only artifact above, now merged as main
`86e55e3`. Two isolated follow-ups preserve their measured exposed endpoints but
do not justify adoption:

| Trial | First game comparison | Fresh rotating comparison | Decision |
| --- | ---: | ---: | --- |
| Keep scalar-run LRU borrow, retained IF and bookkeeping local when no shadow/passive/store path is active | 21.12564 → 21.27282 (+0.70%) | 21.39085 → 21.31922 (−0.33%) | Reject; five of six repeat windows regress. |
| Precompute all 65,536 fractional Q30 sound gains with the original ordered integer truncation | Not previously measured | 21.39085 → 21.23255 (−0.74%) | Reject; all six game windows regress. |

The scalar-fetch trial passes 53 cached-execution differential cases, including
partial runs, a missing next line, retained words and LRU comparison with the old
fetch path. The gain-table trial passes 134 sound cases, including every
fractional value and integer exponents −20 through 1 against the original factor
loop. Both pass native all-target and Wasm Clippy. The latter improves the
original busy sound/video guest by 0.72%, but that does not establish a game gain.
Their source changes and additional prototype tests are excluded.

The repeat prepares all three variants before six rotating 80-field continuous
windows at fields 3600–4080, with Canvas and PCM checking. It collects an
additional **diagnostic-only** profile of the unchanged baseline at fields
4080–4160 after all throughput measurements finish. Profiling time is excluded
from the comparison. Sampled self shares are 22.2% in cached-batch execution,
8.9% in sound-domain advancement, 8.8% in display acquisition and 3.9% in VDP1
advancement. Cached-batch inclusive time is 72.3%, which contains sound/display
catch-up and must not be presented as pure CPU execution or added to its child
shares. These samples prioritize repeated event processing and scheduling work;
they do not establish the cost of a particular statement or forecast a speedup.

A subsequent sound experiment replaces the eleven-source IRQ-priority scan with
three routing-bit intersections. Its extension also removes pin samples between
source-changing events while retaining the pre-event sample at a MIDI completion.
The routing oracle covers every 11-bit pending mask, 256 routing patterns, three
enable masks and ignored high source bits. All 134 sound and 52 cached-execution
cases, native/Wasm Clippy and production builds pass. Removing the real MIDI
pre-edge sample is rejected by the inherited serial/CPU equal-edge oracle;
restoring the exact selected source passes that case. An initial fully qualified
test filter matched zero cases and was corrected before accepting this evidence.

Despite those checks, a fresh rotating game run measures 21.42436 → 21.38161
fields/s (−0.20%) for routing alone and 21.42953 (+0.02%) for the extension.
Exposed endpoints agree. Original busy sound/video improves 1.17% and 1.00%,
respectively, but neither variant demonstrates a game gain. Both changes and
the additional routing test are excluded.

Two VDP2 variants are also excluded: replacing the access-policy cache's
whole `RefCell` with per-value cells measures 21.38656 → 21.20263 fields/s
(−0.86%, all six windows regress), and additionally memoizing register-derived
normal-layer availability measures 21.38275 (−0.02%, mixed signs). The former
passes 65 VDP2 cases; the latter passes 66, including a literal register-change
invalidation case, plus all 52 cached-execution cases. Both pass native/Wasm
Clippy and preserve all measured exposed endpoints. Original busy-guest gains
of 0.62%/1.17% do not change the game-based rejection. Their source/test changes
are excluded. Bounded read-only configuration inspection outside timing confirms
that this game interval uses the NBG1 RGB tile path; a unit-bitmap-only kernel
would not target its active drawing path.

Finally, display-buffer reuse tracks the layer/path columns written in the
previous line, clears only those columns, and retains pixel-buffer lengths.
Its extension applies the same treatment to normal and planned address samples.
A line/width-change lifecycle case, all 66 VDP2 and 52 cached-execution cases,
three original video integration suites, native/Wasm Clippy and production
builds pass. All corresponding game endpoints match. However, the fresh rotating
comparison is 21.42886 → 21.17074 fields/s (−1.20%) for pixel buffers and
21.22701 (−0.94%) for the extension. The latter includes a slow final window;
the other windows do not show a convincing gain either. Original busy-guest
changes are −0.33%/+1.56%. Both variants and their prototype lifecycle test are
excluded. Reducing bytes initialized alone does not establish faster execution.


### Ordered video Worker vertical slice (#138)

The [renderer Worker record](video-render-worker.md) describes an original-Rust,
feature-enabled producer/consumer split with immutable ordered payloads and a
bounded two-field transferable queue. Same-feature exact-field game comparisons
improve 27.6823 to 35.1764 fields/s and 28.5930 to 36.6049 in reverse initialization
and execution order; all twelve full-device/CPU/PCM/final-image endpoints agree.
A separate every-frame-image-sequence check also agrees. These measurements
include Canvas presentation and PCM draining, but the normal player is not yet
connected to this optional path. They do not replace the current production
selection/story results or establish real-time or AudioWorklet acceptance.


### Peer-admissible sound checkpoint elision (#138)

This increment retains the original Rust core and its existing guest clock/bus
schedule. After planning a cached SH-2 burst, it measures the largest gap between
usable retirement endpoints, including the initial gap from the board clock and
filtering endpoints through the peer's eligibility rule. If the existing PLL
reference-span bound is strictly less than nine clocks, the existing four-clock
68000 control-write/reset phase guarantees a usable endpoint at or after sound
lookahead stops and before the control effect. The full Sound rollback snapshot
is unnecessary in that case. Larger gaps retain checkpoint/rollback; the existing
specialized Pending-peer certificate remains available. SCSP ticks, DSP/PCM work,
RAM arbitration, interrupts and guest retirement positions keep their schedules.
A feature-only diagnostic counter records the new elisions without adding
counter storage to normal builds.

Frozen baseline source is main `f25b2199bf2cfa6bd022a049c070aae2a7c0fa80`.
Local builds use Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127 with unchanged
release flags and LLVM inline threshold 1000; Chrome is 157.0.8103.52. Production
Wasm SHA-256 values are:

- Baseline: `87b5bf7dac8ec709be0008800bd132052b32d5e6c373262668e8ecae73f00098`.
- Candidate: `ad3c2111d3ac3d6f10bdca70b4acf4338a9474f91d8e6d9d75209cae94a1ba75`.

The authorized BIOS/CUE selection workload uses the established deterministic
input, 3600 warmup fields and six continuous 80-field windows with Canvas and
PCM checking. Both variants finish preparation before either is timed. No local
native build/test/profile or second owned Chrome runs during preparation, timing
or browser cleanup.

| Production-artifact comparison | Baseline fields/s | Candidate fields/s | Change |
| --- | ---: | ---: | ---: |
| Baseline initialized first | 27.67703 | 28.64030 | +3.4804% |
| Candidate initialized first | 28.10815 | 28.20659 | +0.3502% |
| Fresh candidate-first repeat | 28.46705 | 28.69303 | +0.7938% |

All corresponding CPU/video/PCM endpoints agree. Six, five and six paired windows
improve respectively; the slower reverse window remains in its aggregate.
Candidate p95 ranges in the first two runs are 35.3–36.2 and 35.6–42.1 ms; p99
ranges are 36.1–37.0 and 36.0–42.4 ms. The first 3.48% result is not a stable gain
forecast. A separate feature-enabled run matches all 22 device hashes at every
window and the final normal-build endpoint. It records 75013, 75037, 77326,
76249, 75238 and 76434 newly avoided snapshots per 80 fields. Its timing is
instrumented diagnostic evidence, separate from the production comparisons.

All 57 cached-execution native tests pass, including the full-board dual-poll
PCM/control/reset/both-PLL differential that now asserts the new path executes.
Executed mutants ignoring peer eligibility or the initial gap fail the new
boundary oracle. A mutant relaxing the horizon to 1000 reference clocks fails
the inherited long-refill/MCIEB guest because a sound control write precedes the
next valid CPU retirement. Exact byte restoration, targeted positive controls,
native all-target Clippy and Wasm Clippy pass. A separate initial zero-match
filter is not counted among the 57. Main/Worker browser conformance digests stay
unchanged. Final-head CI, review and the continued story comparison are recorded
in the associated pull request before adoption.

Original production controls change from 65.93648 to 66.70125 fields/s for the CPU
loop (+1.16%), 51.98931 to 51.65289 for busy sound/video (−0.65%), and 127.17702 to
126.80075 for normal video (−0.30%). Corresponding CPU/video/PCM endpoints agree.
These synthetic results do not establish game real-time execution.

Independent follow-ups remain excluded: empty SCSP tick coalescing improves an
original audio fixture but regresses the game 28.08299 to 27.93394 (−0.53%);
STOP/HALT poll coalescing changes 27.25554 to 26.19315 (−3.90%); retaining the
completed 68000 opcode-fetch prefix changes 27.45634 to 27.47552 (+0.07%) and
26.30151 to 27.00999 (+2.69%), with an effectively flat first comparison.

This is a partial #138/#17 increment. Around 28.7 fields/s in this production-Wasm
benchmark still needs about 2.09 times more throughput for 60. The normal player's
paced animation loop and live AudioWorklet underflows are not measured by these
comparisons; sustained real-time, broader playback/transitions and hardware
completion remain unmet. The optional renderer Worker remains a separate path.
Private inputs, raw traces/counters/captures and external builds stay local and
ignored. Required post-merge verification: none.

### Worker-owned normal player (#138)

The normal player now keeps one original Rust Machine in a module Worker during
play, pause and debugging, and enables the existing original Rust VDP2 renderer
Worker. Input, media, backup RAM and CPU/device state stay with that Machine.
The main thread presents every completed field on Canvas and sends its PCM to
the normal AudioWorklet. The two-field credit is released after both the renderer
receipt and main-thread presentation; separate ports join image and PCM streams
before presenting. This uses owned transfers without shared memory or special
cross-origin isolation headers. The production build enables `video-worker`;
the separate `kernel-experiment` engine and diagnostic exports remain disabled.

Paused native operations use an asynchronous facade with ordered, bounded
batches. Large reads split at 4096 operations, and a callback from an early chunk
cannot move a later reset ahead of the remaining reads. Actual raster-field
playback retains the native clock and device boundaries. Host pause/navigation
waits for at most two already committed fields; the paused CPU then remains
exactly stationary. Existing eight-field movement and guest CPU/RAM/pixel/PCM
expectations are retained. Navigation preserves existing faults, and backup
reads cancelled before acceptance are distinguished from accepted imports whose
acknowledgement arrives after a boot change.

The current normal Wasm SHA-256 is
`8b433ede11998b45f572c368dc3c86d98069dab1defa519a5ff8654540644fd4`.
Main uses the preceding production Wasm
`ad3c2111d3ac3d6f10bdca70b4acf4338a9474f91d8e6d9d75209cae94a1ba75`.
In Chrome 157.0.8103.52, the authorized game menu uses a target warmup of 3600
fields, its existing local controller sequence and six 5-second intervals.
Both players use their actual UI pacing, every Canvas presentation and an enabled
AudioWorklet. Each owned browser exits before another browser or native job.

| Normal UI menu measurement | Main | Worker player |
| --- | ---: | ---: |
| Initial observed fields/s | 28.1267 | 36.7111 |
| Subsequent fresh-browser fields/s | 28.4721 | 36.5827 |
| Subsequent measured underflow output frames, approximately 30 s | 696274 | 514143 |
| Host audio drops in measured intervals | 0 | 0 |

The subsequent observations give a 28.49% throughput difference. The Worker
player's p95 presentation-gap range is 28.0–28.4 ms and p99 is 28.3–29.2 ms.
Every measured field count equals its Canvas presentation count. The initial
Worker measurement predates the later paused-UI/input corrections; the subsequent
Worker measurement uses the final production JavaScript. The normal UI input
threshold follows presented fields and can reach the two architectures at
different in-flight field edges, so these runs do not claim a strict private
CPU/device endpoint differential. **60 fields/s and normal-audio real time remain
unmet.** No emulated field or timing edge is discarded to improve FPS.

A separate normal-player narrative run reaches the photographed character and
Japanese text after the 12814-field warmup and 109 local input events. The same
six 5-second measurement intervals yield 39.0438 fields/s, with every field
presented, p95 gaps of 37.1–37.7 ms, p99 gaps of 39.9–43.1 ms, 460045 underflow
output frames and zero host drops. The local final image was inspected. This is
a broader actual-game observation, not a comparison with the menu throughput.
A fresh-browser main run with that input and warmup reaches the same inspected
photo/text scene and measures 31.3459 fields/s (the Worker observation is 24.56%
faster), p95 gaps 43.5–45.6 ms, p99 46.4–47.4 ms and 636838 underflow output
frames. It also presents every field and has zero host drops. This narrative
comparison is one sequential pair, distinct from the repeated menu observations;
the same presentation-relative input and private-endpoint limitation applies.

`node scripts/benchmark-player.mjs` reproduces the actual-player measurement with
an original licensed firmware fixture by default. It reports runtime hashes,
field/draw counts, p95/p99 presentation gaps and real Worklet counters. Optional
local `--bios`, `--disc`, repeated `--track` and `--buttons` paths select an
authorized workload; `--web` and `--pkg` select frozen runtime assets. `--warmup`,
`--seconds` and `--runs` define the interval, and optional `--capture` stays local.
Controller TSV rows are a presented-field threshold and a hexadecimal port-1
mask. Default/original-fixture results do not establish game throughput. No local
firmware/media is served or uploaded by the measurement tool.

Local validation passes 1400 native tests in 111 result groups, formatting,
native all-target/all-feature Clippy, production Wasm Clippy/build, the shared
33-group browser trace and 13 runner/publication-gate tests. The independent
41-group shard passed before the final large-batch facade correction; that
correction separately passes complete CHD byte/TOC/PCM checks. Exact-head CI must
rerun both shards against one artifact digest before merging.

The stricter original-SCSP real-time probe
`node scripts/verify-playback-audio.mjs --direct` is also executed against the
normal production package. It **fails** its real-time pacing assertion: 240
fields in 5083 ms, 43985 Worklet underflow output frames, zero drops, nonzero
original waveform peak 0.75, and both pending queues drained. This is an unmet
performance acceptance probe, not a passing correctness check or a CI gate.
Its pacing/zero-underflow requirements remain intact.

Initial PR CI at `ea3429a` passes Wasm and the 13 runner tests, then rejects a
shared-shard scheduler test that incorrectly requires host throughput of at least
58 fields/s: the CI host achieves 27.50 fields/s. The scheduler regression now
requires real Worker progress with RAF withheld, no synchronous guest advance
from future/duplicate RAF callbacks, the 62-fields/s upper bound and exact
stationarity after pause. It does not set a host-speed floor. This change does
not relax the separate game/SCSP real-time acceptance or native guest timing
oracles; those remain measured and unmet where reported above.

The next CI shared shard reaches the hardware-lab trace, then exposes a valid-disc
replacement race: a status-only wait can accept the old Machine before the new
selection finishes resetting, and the test issues a step against the stopped
intermediate CPU. Valid-selection waits now require the accepted local-disc
message, completed UI action and enabled Start in addition to native Ready. The
same correction covers equivalent original-disc, large-media and HLE-player
waits. All original hardware-lab assertions pass in a focused run with local
File reads delayed 100 ms; guest expected values are unchanged.

Feature-enabled original-guest browser comparisons preserve all 22 private CPU/cache/memory hash words, CPU clocks/registers, every returned image and PCM through direct/relay
paths, pause, in-flight reset and delayed receipts. The equal-100-ms delay control
initially failed to expose an early-credit mutant; the retained 250-ms renderer
receipt versus 100-ms PCM control passes normally and detects that mutant at the
ownership-drain assertion. A real callback-triggered reset following 8193 queued
reads preserves their original values; the executed interleaving mutant fails.
The new native long self-refresh regression also checks exact CPU/clock/device/
image/PCM state while transport respects its existing per-chunk clock budget.

This is partial work related to #138 and #17. Exact-head CI and normal PR review
remain pre-merge requirements. This increment does not establish general
stock-firmware compatibility or hardware completion. Private inputs, captures
and raw profiles remain local.
Required post-merge verification: none.

### Owned Sound Worker and deadline-bounded SLEEP waits (2026-11-17, partial)

The original Rust Sound domain now has an experimental browser integration in a
separate `sound-worker` feature, which includes `video-worker`. Kernel tracing
and full-state diagnostics remain under `kernel-experiment`; normal playback
uses the same SH-2, M68000, SCSP and device implementations as before.

Sound runs ahead on a dedicated Worker only while no new shared inputs are
known. The main board consumes an already computed prefix with a constant,
verified Sound interrupt level. Sound RAM/SCSP, SMPC writes and CD accesses
that can supply CD-DA stop Main before their effects. An outstanding admitted access also prevents starting
another forecast. Pending control/device deadlines and the first Sound IRQ
transition bound the prefix. At the next input or field end, the Sound owner
rewinds to Main's actual reference time and returns canonical hardware and PCM.
No future field, PCM or backup state is published early.

The bounded Sound history preserves CPU replay, synthesis, DMA RAM writes and
PCM overflow with checkpoints and physical RAM undo. Handoffs carry hardware
metadata and only changed 4 KiB RAM pages. Packet generations, checksum, page
order/index, size, framing and expected committed time are checked before state
mutation. Main retains its hardware at the remote origin; if transport fails,
it recomputes that prefix without shared inputs and finishes the field on the
ordinary synchronous core. Native CPU errors still propagate. Public reset and
paused reset batches reset the owner's state and transport generations. A healthy
Worker retains its loaded module; a failed owner is replaced.

The first implementation copied 512 KiB RAM on every handoff and regressed the
local game comparison from 35.31 to 24.36 fields/s. Across 160 measured fields it
transferred approximately 1.61 GB. Page differences reduced that overhead; the
corresponding six-window diagnostic reached 41.80 versus 36.27 fields/s. Avoiding
handoffs for idle CD status/report ticks reached 44.13 versus 35.05 fields/s.
Those ticks and their interrupts still execute on Main. An original CD-DA guest
checks that a new play command still ends the forecast before real nonzero audio
starts. These direct diagnostics are separate from normal-player performance.

Starting speculative handoffs during upload/control clusters was also costly.
The integrated player keeps an ordinary whole-field path when the Sound CPU is
disabled or the boot mode is HLE. Eligible runs wait for 512 reference clocks
without a shared access before another handoff. This is a performance policy;
all synthesis and guest timing continue on the synchronous fallback.

Ordinary cooperative waits initially stopped at every main clock. That was
nearly flat in the busy game diagnostic, but the normal SCSP AudioWorklet probe
regressed to 85 fields in 5041.6 ms with 154913 underflow output frames. Strictly
bounding projected waits before main, bus and fixed-domain events improved it
to 270 fields in 5014.3 ms, still failing the unchanged real-time assertions.

The remaining overhead included repeated zero-state SLEEP polls every eight
clocks. Only an already settled sleeping Master, with Slave disabled and no
eligible IRQ, NMI, reset, DMA, UBC or journal/bus debt, may skip those fixed-point
polls. Hardware still stops before every possible input/event and the Sound
frontier. The original CPU readiness phase is reconstructed, including a poll
that is due exactly at the endpoint. Native checks compare all CPU fields,
readiness, all four CPU/DMA replay journals, Sound, SCU interrupt/status/pending
signals, PCM and images against ordinary execution. Both PLL domains include
SCU/on-chip DMA and an original FRT guest that actually wakes through vector 32.
A positive witness requires waits longer than the ordinary eight-clock budget.

The resulting normal-build AudioWorklet probe passes without changing its
280–320-field or zero-underflow/no-drop assertions: 297 fields in 5000.8 ms,
zero underflow, zero drops, nonzero waveform peak 0.75, drained queues, and at
most one pending field. This is an original-guest result, not game acceptance.
Healthy browser playback and injected Sound return failure both preserve
registers, clocks, private CPU/cache hashes, PCM, images, pause and in-flight
reset. Sound job counts prove the original SCSP fixtures exercise actual offload;
the failure case proves synchronous recovery rather than an unexercised branch.

The first **normal UI** local-game menu comparison uses 3600 startup fields,
the same recorded button sequence and six five-second windows, with Canvas and
an actual AudioWorklet enabled throughout:

| Runtime | Fields/s | Presentation gap p95 | Presentation gap p99 | Underflow frames / 30 s | Audio drops |
| --- | ---: | ---: | ---: | ---: | ---: |
| Main `f6eb28b`, production Wasm `8b433ede…` | 36.25 | 28.3–28.7 ms | 29.0–29.5 ms | 522570 | 0 |
| Isolated Sound candidate, production Wasm `356f9acc…` | 42.67 | 24.3–25.4 ms | 24.9–26.1 ms | 379826 | 0 |

Every measured field is drawn. The aggregate improvement is 17.74% in this first
sequential pair; it needs reverse-order and gameplay-scene follow-up before
adoption. The actual game still does not sustain real time or zero underflow.
Normal UI timing does not assert exact private state equality for asynchronous
host input; independent native, original-browser and controlled local-game
comparisons provide the state/PCM/image evidence described above. The 22 hash
words cover private CPU/cache/memory/readiness state, not every device.

A separate normal-player story interval uses 12814 startup fields, 109 recorded
input changes and six five-second windows. Baseline runs first in this pair:
39.61 → 42.45 fields/s (+7.17%). Candidate presentation gaps are p95
36.2–37.5 ms and p99 38.9–40.8 ms. Every field is drawn; both captures contain
937 colors. Audio underflows decrease from 447863 to 384725 output frames over
30 seconds; audio drops remain zero. The actual owner completes 144951 jobs
including startup, with the owner healthy at the final paused inspection.
This validates another scene improvement, while substantial tail latency and
audio starvation remain.

A separate diagnostic attaches matching-symbol CPU profilers to the two owned
Workers. Main spends 36.81% of samples in cached CPU planning, excluding nested
Sound and VDP work, and 12.75% in VDP1; 10.08% is idle. The Sound owner is 52.74%
idle. These are disjoint sample groups, not summed inclusive percentages.
Profile timings are excluded from speedup claims. CPU planning is the next
measured bottleneck; no additional CPU optimization is adopted by this record.

The first complete browser run caught an unwanted network side effect: public
reset recreated the Sound Worker and fetched its modules again during local CUE
replacement. The unchanged no-network assertion failed. Healthy reset now clears
the Rust owner through an acknowledged command on the existing Worker; only a
failed owner is replaced. This lifecycle correction is separate from the v3
throughput results above, which used the earlier reset implementation. The full browser regression and the subsequent contracts and performance checks
below pass for the corrected JS.

Complete native validation passes 1422 tests in 111 result groups, all registered
fixture checks, formatting, native build and all-target/all-feature Clippy with
warnings denied. Wasm production/all-feature Clippy and builds also pass.
The browser runner's 13 regression tests and all 74 registered browser groups
pass with the corrected reset lifecycle.

The corrected lifecycle also passes the healthy/fault-injected Worker contracts,
paused facade and unchanged real AudioWorklet assertions: 297 fields/5003.5 ms,
zero audio underflow/drops, p95 21.3 ms and p99 23.0 ms presentation gaps.
A fresh normal-player menu pair reverses the earlier execution order, running
baseline first: 36.55 → 43.01 fields/s (+17.69%). Candidate p95 is 23.9–24.3 ms
and p99 is 24.2–25.0 ms; every measured field is drawn. Both captures retain
2840 colors. Audio underflows decrease from 514722 to 372291 output frames over
30 seconds, with zero drops. The final inspection reports 62977 actual Sound
jobs including startup and a healthy owner. The repeat corroborates the earlier
menu gain, while game real time and zero-underflow acceptance remain unmet.

Hosted run 43900313512 subsequently fails the shared browser shard's initial
250 ms no-RAF progress check; Wasm succeeds. The same CI-produced artifact
passes three local pacing repeats. A controlled 500 ms host delay reproduces
the old failure despite 101 fields completing over 2254.8 ms: its first 250 ms
contain zero fields, which does not establish RAF dependence. The test now
requires two completed fields with RAF still withheld before its unchanged
250 ms and rounded/duplicate-callback cadence checks. This is a readiness
barrier, not a real-time benchmark or a guest timing change. With the injected
cold delay, all eight cadence cases pass; a deliberately stopped producer still
fails the readiness wait. The hosted failure remains historical evidence; a
fresh complete exact-head run is required before merge.

A separate CPU experiment tries the last selected captured-loop phase before
the ordinary PC-index search, retaining every private-state/cache/timing guard.
It compares flag on/off in the identical feature-enabled Wasm on main f6eb28b.
Native positive/stale-input and cached-execution checks pass, and all six local
game windows match private CPU/cache/memory hashes, PCM and image endpoints.
However, 29.1857 → 29.1949 fields/s (+0.032%) is effectively flat, despite
2274192 successful hints out of 6883741 attempts including startup. The original
guest control is also flat (+0.081%) and does not exercise the hint. This direct
feature diagnostic is separate from normal-player metrics. The CPU change is
excluded.

Run 43903382086 passes native/Wasm and the corrected no-RAF UI checks, but
later fails both browser shards when the changed Prism Courier disc and the
CD-RW companion case step a temporarily stopped CPU during asynchronous media
replacement. An empty error or a zeroed old guest marker is not an accepted-disc
signal. Both cases now use the existing `waitForLoadedDisc` boundary before
querying/advancing the replacement guest. The external-startup selection setup
likewise waits for the enabled Start control before capture. With controlled
350 ms local-file and 100 ms reset delays, both old cases reproduce the stopped-
CPU error; both corrected cases pass all their CD-RW/changed-texture assertions.
The complete external-startup scenario, including both selection orders and
overlapping reads, also passes. Guest operands, expected state/pixels/PCM and
all hardware timing checks are unchanged. Fresh complete exact-head CI remains
a pre-merge requirement.

Run 43908500995 passes native, Wasm and all 41 independent browser groups,
including the repaired CD-RW selection. The shared trace passes Prism Courier
and the subsequent hardware cases, then catches another asynchronous selection
wait in CHD rejection: the old guest still reports Ready before the new parser
has produced the expected cyclic-self error. The CHD selection helper now also
requires `aria-busy=false` before accepting its Ready/error condition. Its exact
rejection expressions and stale-state checks are retained. The complete controlled CHD scenario now reproduces the old premature-result
failure with 100 ms reset delays and passes all original codec, rejection and
stale-state assertions with the corrected wait. Complete fresh exact-head CI
remains required before merge.

A subsequent dependency audit removes handoffs for read-only SMPC operations
and CD accesses on immutable media without Audio tracks. SMPC reads take `&self`
and cannot issue a Sound command; all writes and pending control deadlines keep
their cuts. `CdBlock::audio_source` requires `TrackMode::Audio`, including audible
scan. With data-only/no media, its external SCSP input is always zero. Main still
executes every CD register effect, clock, DMA and interrupt. All Sound RAM/SCSP
accesses and CD accesses on media with Audio tracks remain fenced, including
already admitted beats. A kernel-only switch retains the old dependency cuts
for comparisons in the identical Wasm; production uses the proven narrower set.

Ten native rendezvous cases pass, including the new read-only/write/Audio-track
negative control and inherited full CPU/journal/Sound/SCU/PCM/image comparisons,
both PLLs, DMA, FRT wake and actual nonzero CD-DA. In six alternating 80-field
windows after 3600 startup fields, the same-Wasm real-owner comparison improves
42.86 → 45.18 fields/s (+5.43%), with full Sound byte equality and private CPU,
PCM and image checks. Owner jobs decrease from 2880 to 1920 across 480 fields.
The original busy guest is flat (−0.073%), with 360 actual projections per route.

Normal production playback confirms the gain with actual AudioWorklet and
every-field Canvas in six five-second windows:

| Scene | Previous Sound Worker fields/s | Dependency-filter fields/s | Change | Underflow output frames / 30 s, before → after |
| --- | ---: | ---: | ---: | ---: |
| Menu, baseline first, 3600 startup fields | 42.47 | 44.97 | +5.89% | 383065 → 328518 |
| Story, candidate first, 12814 startup fields and 109 inputs | 42.71 | 45.61 | +6.78% | 379216 → 314159 |

Both owners remain healthy and audio drops are zero. Menu candidate gaps are
p95 22.9–23.1 ms / p99 23.6–24.6 ms; story gaps are p95 34.5–35.6 ms / p99
37.8–38.8 ms. Corresponding captures retain 2840 and 937 colors respectively.
Normal UI measurements retain the asynchronous-input limitation stated above.
This dependency filter is selected for the implementation. Final-source native
validation passes 1423 tests in 111 result groups, fixture regeneration checks,
formatting, build and all-target/all-feature Clippy. Final browser regression
and exact-head CI are pending. The game still has audio starvation
and remains below real time.

The game 60-fields/s objective, broader gameplay/transitions, exact-head CI
and final review remain unmet at this checkpoint. No change is
merged by this record. Related to #138 and #17; both remain open. Local inputs,
raw profiles, packets and captures are not published. Required post-merge
verification: none.

PR #170 was subsequently merged as `d6b0fdca5f0532ec7fa3dad97006a6f61408751a`.
Its final head `2a35526bb5aaace1e2d4385c6e4f4b1f00dc3acd` passes
[complete native/Wasm/browser/aggregate CI](https://github.com/takahirox/saturn-rust/actions/runs/43916103336).
Final local validation passes 1423 native tests in 111 result groups and all
74 browser groups. The final original AudioWorklet guest delivers 298 fields in
5009.2 ms with zero underflow/drops. The recorded author self-review finds no
blocking findings; it does not claim independent approval. Game real time,
zero game underflow and broader gameplay acceptance remain open.

## Compare Sound RAM pages eight bytes at a time (checkpoint)

The normal Sound handoff compares all 128 RAM pages against the previous
owner's mirror. Each page has 4096 bytes. Inspection of the frozen production
Wasm `a5fd3157…` finds that `Delta::export` calls a 67-byte, byte-at-a-time
`memcmp` with length 4096. This is the actual page comparison, rather than an
unrelated library function. The earlier normal-player profile attributes 3.82%
of main-board Worker samples to `Delta::export` itself; that percentage is not
an isolated attribution to the comparison loop.

The candidate compares each complete page as 512 exact `u64::from_le_bytes`
values, with early exit on a difference. It uses safe Rust and requires neither
SIMD nor aligned input. Changed-page selection/order, packet checksums,
generations, ownership, emulated clocks and all sound execution are preserved.
The generated candidate replaces the page's `memcmp` call with unaligned i64
loads and comparisons. Small fixed CPU comparisons already have wide generated
loads; this finding does not justify changing their guards or replacing libc.

The two existing delta tests and three complete-state wire tests pass. The
alternating-owner fixture now changes one byte per page at offsets selected
from 0, 7, 8, 31, 2048 and 4095, covering word boundaries and the page end.
Deliberately omitting the last word fails that actual handoff fixture; exact
source restoration passes. Production/all-feature Wasm Clippy and optimized
builds also pass.

A first normal UI menu pair runs baseline first, then candidate, with the same
3600-field startup, recorded inputs, six five-second windows, every-field Canvas
and a real AudioWorklet:

| Runtime | Fields/s | Presentation gap p95 | Presentation gap p99 | Underflow output frames / 30 s | Audio drops |
| --- | ---: | ---: | ---: | ---: | ---: |
| Main, production Wasm `a5fd3157…` | 44.81 | 22.9–23.2 ms | 23.4–24.8 ms | 332071 | 0 |
| Word comparison, production Wasm `3d1e7ea5…` | 47.05 | 22.0–22.3 ms | 22.7–23.5 ms | 282519 | 0 |

This first pair improves 4.98%; both Sound owners remain healthy and captures
retain 2840 colors. Normal UI retains its asynchronous-input limitation and does
not establish a strict private-state differential. Reversed execution order,
full Sound/private CPU/PCM/image comparisons, the story scene, complete exact-head
CI and final review are pending at this checkpoint. No adoption or merge of this
candidate is claimed here. Sustained game real time and zero underflow remain
unmet; #138 and #17 stay open. Private inputs and raw captures remain local.
Required post-merge verification: none.


## Exact private scheduling arithmetic (2026-11-17 checkpoint)

Related to #138 and #17. This candidate combines two independently measured
reductions in repeated CPU scheduling work, continuing from main `dedc8cd`.
It preserves the original Rust core and every guest-visible clock boundary.

The BSC refresh counter now counts divided-clock edges with integer arithmetic
instead of looping over every divider edge. It retains the first wrapped compare,
subsequent RTCOR periods, match flag, request eligibility, divider phase and
self-refresh recovery. Requests still wait for the real board arbiter; calculating
a request does not close SDRAM rows or grant refresh. The unchanged bus-aging
operation composes exactly across the former subdivisions. A 64-bit intermediate
handles the entire 32-bit input-clock range.

Private Slave publications retain the existing masks derived from zero/63 cache
replacement seeds. Each full or partial publication also retains a 64-bit set
bitmap. Publication updates only sets whose six replacement bits can change,
without copying and transforming all 64 sets. Code, cache-way, CPU, transaction,
interrupt and deadline guards remain unchanged.

The original BSC regression compares complete state against a separate phi-clock
oracle across clock selections, zero/nonzero/wrapped compare values, counter and
phase boundaries, Master/Slave mode, refresh/self-refresh and real bus aging. It
also compares subsequent refresh grants. A literal full-width clock case covers
overflow. The existing per-publication CPU regression now starts every cache set
with nonuniform replacement bits and compares all intermediate states against
ordinary execution, covering untouched sets and partial/delayed publications.

Negative controls separately shorten the wrapped compare period, overflow the
clock sum and omit one changed cache set. Each is detected by its targeted oracle;
source bytes are restored exactly before successful tests. A final-field-only
cache test did not detect the omitted-set control, so the effective control uses
the existing per-publication comparison. An initial new BSC test-helper scope
compile error was corrected before the positive tests.

Combined local checks pass formatting, 59 on-chip tests, 57 cached-scheduler
tests, 4 private-poll tests and 4 loop-probe tests. Normal and all-feature Wasm
Clippy and both release builds pass. Each source tree uses its own Cargo target
directory. An incorrectly reused normal artifact was caught before measurement
and discarded; the corrected sparse normal build and the previously measured
sparse feature build both contain the expected set-bit traversal.

Separate diagnostic game comparisons use six alternating 80-field windows after
field 3600 with the same mounted game and controller inputs. Every paired window
matches full Sound bytes, 22 private CPU/cache hashes, rolling PCM and final
image. All six pairs improve for each independent candidate:

| Independent diagnostic | Baseline fields/s | Candidate fields/s | Change |
| --- | ---: | ---: | ---: |
| Sparse private cache publication | 48.3978 | 48.8913 | +1.02% |
| BSC counter arithmetic | 47.4627 | 48.0418 | +1.22% |

These are separate comparisons; their baseline values must not be compared across
runs and their gains must not be added. Original-busy controls change −0.63% and
−0.25%, respectively. A separate six-pair combined diagnostic improves 47.8302
to 49.0161 fields/s (+2.48%), with every pair faster and all corresponding Sound,
private CPU/cache, PCM and image endpoints matching. Its original-busy control
changes +0.29%. Normal-player comparisons remain pending at this checkpoint.
Normal-player acceptance requires the real
AudioWorklet, every measured field drawn, a fresh reversed order and story
input/scene coverage; diagnostic timing alone is insufficient.

A separate early private-peer planning gate remains unadopted. Its normal menu
comparisons improve +3.61% and +1.28%, but its first story comparison regresses
47.5402 to 47.0050 fields/s (−1.13%) and increases underflows. That gate is absent
from this combined candidate. Its guard-order revision remains a separate local
experiment.

Combined normal Wasm SHA-256:
`715e48cf521c7b95d7ae454aecd210d7a80df6d6fb42c4d9b7c3db3b1669b05e`.
Combined experimental Wasm:
`2591097cb5104871ca8597a411c95ec0b08f6933dbe9481c72c1d42e512bbdde`.
Complete exact-head CI and final review are pending. Sustained 60 fields/s,
zero audio underflows, broader gameplay and hardware completion remain unmet;
#138 and #17 remain open. Private inputs and raw captures/profiles stay local
and ignored. No post-merge verification is required.


## Live-origin WRAM write plans (2026-11-17 checkpoint)

Related to #138 and #17. Both remain open. The original Rust core is retained.
This checkpoint is below real time; it does not establish hardware completion
or general firmware/game compatibility.

Captured CPU replay previously ended before the strict BSC event even when its
cache inputs stayed unchanged. The new path upgrades a successful replay by
validating a longer CPU prefix against the canonical arbiter in a persistent
private board initialized from the **live** BSC and A-bus state. Captured store
request and acceptance times must match. Physical byte completions, refresh
row closure, ownership and the final pending write buffer are recomputed;
physical writes are never copied from an old captured bus trace.

This first slice requires an empty initial external transfer/buffer,
cache-resident inputs, big-endian WRAM stores, a private Pending peer or no peer,
and no Sound lookahead. Complete CPU-origin, cache-input and mapped LRU proofs
remain required. Existing IRQ/DMA/UBC/reset, PLL, device and observer horizons
remain. The model clocks only BSC/A-bus state; real OnChip peripherals, Sound,
VDP/raster, CD and SMPC advance during ordinary independent catch-up. Rejection
uses the previous execution path. No frame skipping or timing quantum change
is introduced. Initially pending WRAM buffers/refresh remain future work.

### Measured evidence

Rust 1.100.0, wasm-bindgen 0.2.129, Binaryen 127 `-O4`, inline threshold 1000,
headless Chrome 157.0.8103.52. Each source uses a unique Cargo target and frozen
inputs. Private media, captures, snapshots and raw measurements stay local.

Normal baseline Wasm SHA-256:
`715e48cf521c7b95d7ae454aecd210d7a80df6d6fb42c4d9b7c3db3b1669b05e`.
First production candidate:
`92c86c76a2ec41a4cc8e4f74bb4f948a2c27c3228a30ae4381991c89a89c332a`.
Its feature companion:
`9ef4fa17502d4414f018b01237cf41f609ae2f851cf93f48e23b81a12ad79666`.

Normal UI measurements use separate fresh Chrome processes with one page each,
the authorized mounted game and existing 16-event menu input, 3600 warmup fields,
six consecutive five-second windows, every field drawn, actual AudioWorklet and
active Rust Sound Worker. Repeating reverses the process order.

| Normal player comparison | Baseline fields/s | Candidate fields/s | Change | Audio underflow sample frames, baseline / candidate |
| --- | ---: | ---: | ---: | ---: |
| Baseline first | 47.402 | 53.205 | +12.24% | 274892 / 146537 |
| Candidate first | 46.471 | 53.499 | +15.12% | 295342 / 139903 |

All twelve normal windows draw every field; audio drops are zero. Display-gap
p95 ranges improve from 21.6–22.8 to 19.2–19.7 ms in the first comparison and
22.2–22.4 to 19.2–20.0 ms in the repeat. Corresponding p99 ranges are 22.1–23.6
to 19.4–20.5 ms and 22.8–23.8 to 19.8–21.4 ms. These are Canvas delivery gaps,
not isolated CPU latency. Normal UI measurements do not claim strict private
state equivalence; use the native and feature companions for that proof.

The preceding opt-in Lite prototype, one identical diagnostic feature artifact
with the flag off/on, improves 47.348 to 56.098 fields/s (+18.48%) across six
alternating 80-field windows after 3600 warmup fields; all six pairs improve.
Full Sound snapshot bytes, CPU/cache fingerprints, rolling PCM and image
endpoints match in every window. The original fixture changes 123.900 to
124.150 (+0.20%) with zero optimized commits. These prototype timings do not
include a real AudioWorklet and must not stand in for normal-player FPS.

### Correctness and remaining acceptance

The production-default path passes all 958 native library tests, formatting,
normal/all-feature Wasm Clippy and both normal/feature release builds. New
checks cover literal byte publication at 8/16/24/32 clocks, wrong accepted-time
rejection, and 4096 every-clock comparisons against ordinary bus operation
across bus widths, RTC phases, refresh, SDRAM row history and nondefault A-bus
configuration/protocol. Dual-SH2 execution compares full Sound bytes, PCM,
CPU/cache/BSC and active-buffer state, including SDRAM and nondefault A-bus.
Another 176 actual burst exits cover both PLLs and 16/32-bit buses. They require
an actual optimized commit with physical `1234A5A5` before the low half drains,
and compare active/buffer/context/ownership before the caller's next tick.

Three executed final-source mutants fail assertions for premature whole-word
publication, omitted final BSC state and a dropped pending write buffer.
Exact source restoration passes the positive controls. The additional row/A-bus
checks are test-only; final production artifact identity is being rechecked.
Complete all-feature native/integration checks, exact-head CI, full review and
meaningful story measurements are pending at this checkpoint. PR evidence must
record their actual results before merge. Sustained 60 fields/s, broader gameplay
and real-time audio/latency acceptance remain unmet. No post-merge verification
is required.


## Certified short CPU cycles and pending-origin writes (2026-11-17 checkpoint)

Related to #138 and #17; both remain open. This is an original Rust-core
increment. Meaningful story execution remains below real time.

The preceding quiet-origin write plan improves the menu but does not improve
all scenes. A fresh normal-player story comparison of the prior main, quiet
plan and pending-origin prototype measures 47.581, 46.177 and 46.638 fields/s,
respectively. Those results are a scene tradeoff, not a story speedup.
A production-path diagnostic on the story finds no commits through either new
write-plan path. Instead, most Master instructions use the older short-cycle
folder, while captured replay never succeeds. Main execution is the bottleneck;
Sound and Video workers remain approximately 48% and 66% idle. Profiling and
instrumented timings are excluded from adoption FPS.

This increment makes two bounded changes:

- A short cache-only cycle becomes a learning header only after the existing
  folder has actually proved its complete CPU/local-cache recurrence. Countdown
  and passive external-read cycles are excluded. Private learning records at
  least 512 actual retirements of the proved recurrence, reusing the existing
  guarded captured-loop backend and its unchanged instruction/boundary caps.
  CPU-origin, input bytes, cache identities/LRU, pipeline, IRQ/DMA/UBC/reset,
  PLL, Sound and observer proofs remain required. Failed proofs use the existing
  paths; learning does not advance the live machine.
- The live canonical write plan can begin with a pending Master WRAM buffer or
  refresh. It preserves initial ownership, accepted beats and bus context,
  independently computes completion of older accepted bytes without reapplying
  their cache acceptance, and retains the final active/buffer state. A separate
  end limit keeps the general non-replay store path unchanged.

### Measurements

Rust 1.100.0, wasm-bindgen 0.2.129, Binaryen 127 `-O4`, LLVM inline threshold
1000 and Chrome 157.0.8103.52. Each build uses unique Cargo targets and frozen
inputs. All private media, raw profiles, snapshots and captures remain ignored
locally. Normal player timings use a fresh Chrome process/page for each variant,
all-field Canvas presentation, the actual AudioWorklet and active Rust Sound
Worker. They do not claim private-state equality; separate differential evidence
below supplies that proof.

| Normal workload | Baseline fields/s | Candidate fields/s | Change | Underflow sample frames, baseline / candidate |
| --- | ---: | ---: | ---: | ---: |
| Menu, pending-origin only, candidate first | 52.036 | 59.829 | +14.98% | nonzero / 0 |
| Menu, pending-origin only, baseline first | 54.833 | 59.835 | +9.12% | nonzero / 0 |
| Story, pending-origin baseline then short-cycle candidate | 47.638 | 52.178 | +9.53% | 270178 / 168708 |

Menu runs use the existing 16-event input, 3600 warmup fields and six five-second
windows. All twelve pending-origin candidate windows sustain 59.756–59.965
fields/s with zero underflows and drops. The unchanged slow PLL and raster
period imply `26874100 / (427 * 4 * 263) = 59.826` fields/s, the nominal 60-Hz
rate; no guest clocks were accelerated. This menu evidence precedes the
short-cycle addition and does not prove that the combined candidate preserves
menu performance. That check is pending.

Story runs use 109 deterministic input events, 12900 warmup fields and six
five-second windows after actual narrative gameplay has begun. Every window
draws every field; drops and browser errors are zero. Combined-candidate windows
range 51.996–52.368 fields/s. Display-gap p95 improves from 32.7–34.2 to
31.0–31.6 ms and p99 from 35.9–37.6 to 33.7–34.8 ms. A fresh reverse-order
production comparison and a direct comparison with current main are pending.

Normal Wasm SHA-256:

- Current main quiet-origin plan: `92c86c76a2ec41a4cc8e4f74bb4f948a2c27c3228a30ae4381991c89a89c332a`.
- Pending-origin-only baseline: `325076cd0cce8fdd8bad79db1cbec5ac6b21082f67feb5123e81b14c332fd5cf`.
- Combined candidate: `1deb04a3dac2a59a72aca3ba5746746ac270f0d1f92420897f6c47fe5dcb033f`.
- Combined feature companion: `6b23b4e62f46c0ce65adbb4b66a2addaff3c0b2ed6c52703c367d4e2d48d87d4`.

The opt-in short-cycle screen uses one identical feature artifact
`336062f2198d97a07cc42ab44992b1c2b5bb1a0b6db8c87256dad83c0e894b8e`
with the flag off/on from boot. All variants finish preparation before timing.
Across six alternating 80-field story windows it improves 45.444 to 49.578
fields/s (+9.10%). Full Sound snapshot **bytes**, all 22 CPU/cache fingerprints,
rolling PCM and image endpoints match in every window. Roughly 17 million
instructions per candidate window use captured replay; the control uses none.
Original-guest endpoints also match, with zero short-cycle captures and −0.35%
variation. This diagnostic has no real AudioWorklet; it is not production FPS.
The separate pending-origin feature screen improves 55.518 to 61.617 (+10.99%)
in the menu with all six corresponding full-state endpoints equal; its original
control is flat (−0.28%).

### Correctness and outstanding acceptance

The combined-default candidate passes all 1432 native tests in 111 result
groups, native all-target/all-feature Clippy, formatting, normal/all-feature Wasm
Clippy and both release builds. Three original dual-SH2 fields prove actual
short-cycle capture/replay and compare full CPU, readiness, cache/LRU, both BSCs,
active bus state, full Sound bytes and PCM with the older folder. Changing real
cached input and code bytes compares subsequent execution again. Another sparse
four-instruction cycle checks both certified capture and the old folder against
ordinary execution. The first default-enabled test run passes 961 library tests
and fails the old assertion that sparse cycles never use capture; no guest-state
comparison fails. The updated test preserves both paths and their state oracles.

Two actually executed short-cycle mutants fail assertions: ignoring cached
input/code bytes and publishing the wrong CPU-ready clock. Exact source
restoration passes the positive control and matches all 115 frozen build inputs.
Pending-origin coverage adds 96-clock-cut canonical bus comparisons and 168
actual two-burst exits across both PLLs and bus widths, requiring a real
pending-origin commit that ends with buffered data. An earlier field-end-only
check let the dropped-final-buffer mutant survive; the raw-exit test closes
that demonstrated coverage gap. All three final pending-origin mutants fail,
with exact source restoration. Inherited quiet-origin controls remain intact.

Exact-head CI, final review, repeated production comparisons, combined menu and
advancing-story checks remain pending at this checkpoint. Neither this PR nor
menu real time satisfies the outstanding story/audio/latency and broader-gameplay
acceptance. No required post-merge verification is added.


## VDP1 display erase rows checkpoint (#138, 2026-11-17)

The current narrative workload makes 72,576 display erase pixel calls per field.
This candidate writes each clipped row as one contiguous run and records the
same front-buffer patch. Uniform bytes use a fill; other colors repeat their
big-endian two-byte pattern, retaining odd indexed-pixel phase and trailing
bytes. The timed erase engine, drawing phases, bus contention and event
boundaries retain their existing execution.

The proposed default is enabled. The old pixel path and counters remain
available to tests and the opt-in kernel experiment. The production candidate
is based on main `9de019ee33df765ac2abf110a5396827b32715d5`.

### Measured results and artifacts

An identical feature artifact with the flag disabled/enabled improves the
narrative scene from 51.993 to 53.058 fields/s (+2.05%). Every one of six
alternating continuous 80-field windows improves; full Sound snapshot bytes,
all 22 CPU/cache fingerprints, rolling PCM and image endpoints match. Each
candidate window records 17,920 rows and 11,612,160 bytes, exactly 224 rows and
72,576 pixels per field. This diagnostic has no real AudioWorklet.

The first normal-player comparison uses the same 109 controller events,
12,900-field warmup and six five-second windows in fresh browser processes.
Every measured field is drawn, the actual AudioWorklet and Sound Worker remain
active, and errors and audio queue drops are zero.

| Normal narrative workload | Main | Candidate |
| --- | ---: | ---: |
| Fields/s | 50.736 | 52.471 |
| Per-window p95 (ms) | 30.9–33.4 | 30.5–32.8 |
| Per-window p99 (ms) | 33.9–36.4 | 33.5–35.0 |
| Audio underflow sample frames over 30 s | 200,859 | 163,333 |

The aggregate first-order gain is 3.42%; five of six corresponding windows
improve. **A fresh reverse-order normal comparison remains pending.** These
normal UI measurements are throughput/audio observations, not strict private
state differentials. Do not treat this checkpoint as final adoption evidence.

Wasm SHA-256:

- Normal main: `1deb04a3dac2a59a72aca3ba5746746ac270f0d1f92420897f6c47fe5dcb033f`.
- Normal candidate: `158d14e03570d9554706ab228be489c2dd00fb2a698288d08f1ae99134940a5c`.
- Paired diagnostic: `1e8c07c62bf9ce88953e643449832b6c329c4f6edeacb9b6c1effaa0cf05d4f4`.

Toolchain: Rust 1.100.0, wasm-bindgen 0.2.129, Binaryen 127 with `-O4`,
inline threshold 1000, Chrome 157.0.8103.52. Private firmware, mounted media,
controller scripts, captures and raw measurements remain local and ignored.

### Correctness and remaining scope

An original 144-case matrix covers framebuffer widths, indexed/RGB modes,
uniform/nonuniform colors, both buffers and display clips. It compares every
byte against independently computed expected writes and the prior pixel path,
and compares the exact front-buffer journal offsets and bytes after each line.
Three actually executed mutants fail assertions: swapped color bytes, omitted
front patches and writes beyond the display clip. Exact source restoration
passes the positive control.

The default-enabled candidate passes all 1433 native tests in 111 result groups,
native all-target/all-feature Clippy, formatting, normal/all-feature Wasm Clippy
and both release builds. The feature comparison also passes all six complete
state endpoints. Exact-head CI, final review and the reverse-order production
repeat remain pending. Menu and advancing-story effects are not yet measured.

This is partial work related to #138 and #17. Sustained real-time narrative
execution, zero sustained audio underflows and broader gameplay acceptance
remain unmet; neither Issue is closed. No required post-merge verification.


## Controller-independent Sound ownership checkpoint (#138, 2026-11-17)

The normal narrative workload still needs more throughput after the VDP1 row
increment. An actual normal-player observer records 3255 Sound jobs over 787
fields (4.136 per field): 787 field returns, 787 admitted-range returns and
1681 shared-input returns. The leading input cuts are one SF write per field
and the Sound RAM mailbox read at offset 0x404. Main awaits total approximately
0.770 ms for job starts, 0.637 ms for prefixes and 0.783 ms for returns per
field; serialization adds approximately 0.143 ms export and 0.137 ms import.
These are instrumented wall-time observations, not CPU self-time or adoption FPS.

An IRQ-calendar prototype does not address those cuts: 51.977 to 52.074
fields/s (+0.19%) with exactly the same 1986 jobs, 7112 extensions and byte
counts over 480 fields. All six full-state endpoints match. It is held locally
and is not adopted. Its original workload also keeps the same jobs and varies
by -0.25%. Native/Worker correctness alone does not establish a performance gain.

### Focused change

The proposed default permits owned Sound to continue across pure SMPC
controller-data and INTBACK accesses. This applies only when the SMPC has no
pending non-INTBACK command and no deferred control. Sound/CD enable, reset,
clock changes, unknown commands and pending/deferred controls retain the
original cuts and conservative deadlines. Sound RAM/SCSP accesses retain their
existing rendezvous. The controller deadline is omitted only from the Sound
forecast's independent horizon; Main still executes every SMPC clock, IRQ,
physical transfer and device deadline at the original time.

The original-controller browser fixture completes the real SCSP boot and then
runs an original SH-2 INTBACK loop. The new policy uses 21 jobs over 22 presented
fields. Its image, PCM, CPU/register/cache fingerprints and reset/drain behavior
match canonical execution. Selecting the old policy actually fails the fixture's
ownership-count assertion. Normal, direct-presentation and forced Sound-return
failure variants pass all seven original fixtures.

### Measured opt-in evidence

One identical feature artifact uses the policy off/on, with both runtimes fully
prepared before timing. On the narrative scene, six alternating continuous
80-field windows improve 52.587 to 56.774 fields/s (+7.96%); every window
improves. Full Sound snapshot bytes, all 22 CPU/cache fingerprints, rolling PCM
and final image endpoints match in all six windows. Jobs decrease 1986 to 1026
over 480 fields, as expected from removing two controller cuts per field.
Extensions are 7112 and 7134. This diagnostic has no actual AudioWorklet.

The original busy sound/video control changes 113.558 to 114.723 (+1.03%),
with identical 360 jobs and six matching state endpoints. No controller-cut
reduction is claimed for that control; this small difference is not isolated
performance evidence.

The feature artifact SHA-256 is
`48c4ec27d48d6ecf032b20d08729efb35561cd5cd3746e2581c594c017ee9bad`.
Toolchain: Rust 1.100.0, wasm-bindgen 0.2.129, Binaryen 127 `-O4`, inline
threshold 1000, Chrome 157.0.8103.52. The narrative input has 109 events, a
12,900-field warmup, six continuous 80-field windows, Canvas and PCM draining.
Private media, firmware, controller inputs and raw evidence remain local.

### Correctness and remaining acceptance

The opt-in candidate passes 60 focused native tests, formatting, native
all-target/all-feature Clippy, both Wasm Clippy configurations and the feature
build. Original SMPC status, Sound/CD controls, peripheral acquisition, SCU/FRT
interrupts, Sound RAM/SCSP arbitration and failed transport are compared across
full-board fields. Tests require real ownership across controller event edges.
A literal deferred INTBACK/SOUNDON oracle retains 8600 then 807 reference clocks.
Rejected Main accesses execute with a running original 68k; after ownership
returns, error, CPU/cache, clocks, full Sound and PCM match canonical execution.
An initial test checked the retained origin CPU count before handback; the same
activity assertion now runs after handback, preserving all state comparisons.
Two initial Clippy test-initializer findings are corrected.

Three actually executed mutants fail assertions: ignoring control deadlines,
ignoring deferred controls and treating every command as controller-only.
All 118 frozen inputs are restored, and all 60 native tests pass again.
The first mutation script scopes matched too many or no sites after formatting;
it stopped without accepting those attempts and restored the source. The final
mutations each change the intended predicate and fail their expected assertions.

The production-default candidate additionally extends the original controller
and rejected-access comparisons to PAL/NTSC and both PLLs. Its full native suite,
normal release build, actual normal UI/AudioWorklet comparisons, exact-head CI
and final review remain pending at this checkpoint. Sustained real time, zero
sustained audio underflows and broader gameplay acceptance remain unmet. This
partial work is related to #138 and #17; both stay open. No required post-merge
verification is added.


### Retain VDP1 texture ownership inside drawing runs (2026-11-17)

Related to #138 and #17. The accepted normal artifact at this checkpoint is
`d9231cc6b0a38f4ce28173d7c96688760312d86d6d329f3cedfcf39d044751b0`
from main `8385628`. Its simultaneous 15-second worker profile attributes
12.435% of Main samples to VDP1 and 25.864% to remaining cached-batch planning;
Main is idle 4.293%, Sound 56.941%, and Video 61.101%. Profiling timings are
not throughput evidence.

The candidate retains the drawing cursor while an already admitted private
interval crosses texture fetches. Every word still consumes two main clocks;
an unfinished final word keeps its partial phase. A busy VRAM port prevents
new fetches while retained words remain usable. Table reads, pending six-state
pixels, forced stops and erase use the existing phase engine. Every pixel,
ordered display patch and blanking-clock deduction remains accounted for.

An original full-state differential test also finds that the old unfused
multi-clock engine can discard the prefix before ENDR's final clock. Disabling
the new run reproduces the same failure. Splitting immediately before that last
clock preserves one-clock execution's retained state. An independent 36+30-clock
vector checks the partial texture phase and absence of a fabricated draw-end
interrupt with both run settings. This does not establish physical-hardware
stop latency or general hardware completion.

The focused native checks pass 60 tests, including three new tests with 96
mode/port scenarios and comparison of every retained VDP1 field against the
original one-clock engine. Native all-target/all-feature Clippy, both Wasm
Clippy configurations, formatting and the feature build pass. Five executed
mutants fail assertions: dropping the pre-stop prefix, ignoring VRAM ownership,
completing a partial fetch early, fetching the wrong word and omitting blanking
clocks. All 119 frozen inputs are restored. Three browser modes over seven
original guests preserve full private CPU/cache hashes, PCM, every-frame pixels,
reset and drain behavior. The public verifier now forces the reference's old
run setting after each reset while the owned player keeps the candidate.

The identical-feature artifact is
`801f388840e4e1c74592279023d03d25252ecb0d1316c10f3c56de3415787cef`.
Six alternating 80-field windows per scene produce:

| Diagnostic scene | Old run fields/s | Owned run fields/s | Change |
| --- | ---: | ---: | ---: |
| Actual game, waiting | 56.5604 | 60.0510 | +6.1715% |
| Actual game, advancing conversation | 55.3710 | 58.8740 | +6.3265% |
| Original busy drawing/sound guest | 119.4069 | 147.1069 | +23.1979% |

Every game window improves; all 12 game endpoints and six original endpoints
match full Sound bytes, 22 CPU/cache hashes, rolling PCM and image results.
Preparation uses the production Sound owner; every endpoint additionally matches
the saved canonical-boot run. Ownership counters therefore include preparation
and must not be compared directly with older steady-only counters.

These diagnostics draw every field but do not run an actual AudioWorklet. They
are not normal-player FPS or evidence of real-time completion. The prior local
phase/address-reuse trial improves waiting/advancing by 2.7326%/2.2514%; the
compact-PC proof-search trial gives only 0.2951%/0.4977% and is held. Neither is
included here. Final full-suite, normal-player, CI and review results belong to
the implementation PR. Both source Issues remain open while their broader
acceptance criteria remain unmet.


### Preserve Worker pacing debt through short slow fields (2026-11-17)

Related to #138 and #17. Main `93f78fd` retains the normal Wasm
`231dc41a3839365d10ecd57603063688573ba43f2de3805e2935a6f6ed26a65a`.
Its normal player reaches about 54.3 fields/s even though an identical-instance
capacity diagnostic, with Canvas and real AudioWorklet, measures 54.2761 paced
and 60.1699 uncapped fields/s. Reversing the mode order with temporary scheduling
counters measures 59.7757 uncapped and 54.1796 paced. These are diagnostics, not
uncapped playback acceptance: underflows/drops and timing remain recorded.

The paced observer averages 16.6720 ms in field advancement, versus a 16.7151 ms
emulated period, but adds 1.7702 ms of waiting per produced field. Presentation
and renderer-capacity waits are negligible. It rebases wall time 73 times in
30 seconds. The two-field lag cutoff discards the phase after ordinary slow
fields, so subsequent fast fields wait instead of recovering the delay.

The Worker now retains debt up to eight actual field periods, about 134 ms in
the measured NTSC mode. Longer stalls still rebase; every guest field, clock,
PCM packet and picture is produced normally. The two-field transport bound is
unchanged. This changes host pacing only, with no Rust/Wasm or guest-timing
change and no dependence on RAF frequency.

Four deterministic tests execute the actual production start loop with a virtual
host clock: NTSC/PAL mixed-cost cadence, long-stall rebasing, permanently slow
hosts, and uncapped operation. They do not require CI CPU headroom. Restoring
the old two-field policy makes the mixed-cost cadence assertion fail; restoring
the candidate passes. The CI JavaScript command runs the 13 existing runner
checks plus these four checks. The initial isolated-worktree runs lacked local
dependencies and generated assets; supplying the existing dependencies and
licensed build outputs gives 17 passing tests without weakening assertions.

A separate real Worker/Canvas/AudioWorklet experiment imposes 14 ms fields and
one 54 ms field every 22 fields on the original SCSP PCM guest. The old policy
produces 271 fields in 5015.7 ms and 19509 underflow output frames, failing the
unchanged cadence assertion. The candidate produces 300 fields in 5014.4 ms,
with zero underflows/drops and the original nonzero waveform. Normal and direct
public audio checks each produce 299 fields in about 5001 ms with zero
underflows/drops. All three public playback modes over seven original guests
also preserve pixels, PCM, state, reset and bounded drain behavior.

The first normal actual-game waiting run improves approximately 54.3 to
59.7945 fields/s over six five-second windows, with every field drawn, an actual
AudioWorklet, zero drops/errors and 937 final colors. p95 is 30.1–30.7 ms and
p99 31.6–32.6 ms. Underflow output frames are [147, 0, 0, 0, 0, 0]: the initial
transient is reported, and the remaining 25 seconds have none. The longer
conversation-input measurement and final exact-head CI are outside this
checkpoint record; the implementation PR reports their actual results. This
record does not claim general firmware compatibility or hardware completion.


## Private peer bus admission before proof lookup (2026-11-17)

Related to #138 and #17. Heavy conversation profiling identifies Main CPU and
bus scheduling as the main remaining cost. A temporary production-path observer
counts about 9,285 cached-batch calls per field, including 3,876 initial admission
rejections, after private Slave proof matching has already run.

The private-peer path now checks the same bus predicate before proof lookup.
This preliminary check ignores exactly the Slave journal and internal phase
that the existing path temporarily removes before final admission. It retains
all Master and shared-bus conditions. A passing check still requires the full
Slave CPU, pipeline, code, cache and transaction proof and the ordinary cached
burst admission. This changes host preparation work without enlarging guest
execution intervals.

Three focused regressions verify rejection before proof construction without
guest changes, actual private polling batches against ordinary execution, and
130 bus-phase cuts against the real remove/check/restore sequence. Two actual
mutants fail the phase-cut assertion: retaining the removable Slave state, and
ignoring Master state as well. Restoring the exact source passes. The focused
native and scheduler groups total 17 passing tests; native and Wasm Clippy and
the feature build pass. The public normal/direct/Sound-return-failure contracts
pass all seven original fixtures in each mode.

One feature artifact compares the flag disabled/enabled during 12 alternating
80-field windows after 14,700 fields of the 157-event conversation input script.
Every field is drawn; both modes use owned Sound and Video Workers. Full Sound
bytes, 22 CPU/cache fingerprints, PCM and images match at every endpoint, also
matching the preceding canonical build at all 12 endpoints. Aggregate diagnostic
throughput rises from 41.5254 to 42.5604 fields/s (+2.4924%); all 12 windows improve.
The busiest windows remain near 19 fields/s. These capacity diagnostics have no
AudioWorklet and do not establish normal playback speed or the 60-fps objective.
The original busy-scene control has zero private-peer admission coverage and
its +0.23% difference is not evidence of this optimization.

Normal production-player evidence and exact-head CI belong to the associated
PR. The broader game-performance and hardware-completion Issues remain open.

## Reuse quiet bus arbitration at the same clock (2026-11-19)

Related to #138 and #17. CPU issue, reference-clock conversion and board
advancement can consult the arbiter at the same main clock. When the first
consultation runs no allocator, its result can serve the later calls at that
clock. Display acquisition only changes VDP2 fetch state. Synchronization of the
Sound RAM request and reporting of the current Sound boundary have already
occurred. The first board slice consumes the result. A later slice consults
the arbiter at its own clock. A consultation that ran the allocator retains
the existing checks. IRQ sampling keeps its independent guard.

The native comparison gives the arbiter a Master WRAM read followed by a Slave
Sound RAM read. The later clock grants the first Sound bridge word, and resuming
the read grants the second word. Both PLL settings preserve the two sampled
words, clock, IRQ observations and complete Sound state. Retaining the result
across clocks or disabling board reuse fails the focused test. Restoring the
source passes. Native and Wasm Clippy pass. The normal, direct and forced
Sound-return-failure browser checks pass on all seven original fixtures.

The feature diagnostic improves 51.73 to 52.20 fields/s over 28 continuous
80-field windows. Every window improves. The four slow windows gain 0.58% to
1.24%. Full Sound, PCM, image and CPU/cache/RAM endpoints match in both modes
and at 12 independently recorded overlapping endpoints.

The normal Web player runs six 10-second windows after 12,900 warmup fields in
each order. Each comparison applies the same 151 input events and draws every
emulated field. These results use the normal AudioWorklet.

| Measurement | Main first | Candidate first |
| --- | ---: | ---: |
| Mean fields/s | 51.450 → 51.535 | 51.352 → 51.720 |
| Same 361 slow fields, fields/s | 38.823 → 39.402 | 39.253 → 39.651 |
| Four matched slow windows, fields/s | 27.434 → 27.558 | 27.381 → 27.816 |
| AudioWorklet underflow output frames | 367087 → 362929 | 369997 → 355188 |

Both orders have zero audio drops and zero runtime errors. The highest
10-second p99 moves from 107.8 to 110.0 ms in the first order and from 109.9 to
104.4 ms in the reverse order. Fields 13821–13900 regress by 0.55% in the first
normal order and improve by 1.44% in the reverse order. The Web player continues
to miss 60 fields/s and the audio supply target during the measured gameplay.
The broader performance and hardware-completion Issues remain open.

## Restore a rejected cached MOV load (2026-11-19)

Related to #138 and #17. When a cached batch uses a proven peer schedule, an
ordinary MOV load can sample its operand and then run out of time for the
remaining memory phase. The original path restores the private bus state and
replays the accepted CPU prefix. The new path saves the destination, optional
postincrement source and private IF, MA and issue state. A rejected load
restores those fields with the existing private bus snapshot. The actual load
and fetch use the existing interpreter. A shorter endpoint selected by Sound
or peer timing still uses the existing prefix rebuild.

The native regression stops four MOV forms after operand sampling and checks
the complete CPU and the sampled address and clock. The forms exercise signed
word reads, postincrement, overlapping registers and R0-indexed addressing.
Omitting destination, source or fetch restoration independently fails the
regression. Restoring the exact source passes. The focused load, cached batch
and private polling groups pass. Native and Wasm Clippy pass. The normal,
direct and forced Sound-return-failure browser checks pass for seven original
fixtures in each mode.

The feature diagnostic runs 28 continuous 80-field windows after 13,420 warmup
fields with Sound and Video Workers active. Throughput improves from 52.229 to
52.659 fields/s. Twenty-seven windows improve. In fields 13821–13900 the
candidate restores about 750 rejected loads per field and reduces the mean
number of rebuilt instructions from 16,052 to 6,188 per field. Every pair
agrees on CPU, cache, RAM, clocks, images, generated PCM and full Sound state.
The last 12 pairs agree with independently recorded endpoints.

The production player draws every field and applies the same 151 inputs in
both orders. Each order uses six 10-second windows after 12,900 warmup fields.
Chrome 157.0.8103.52 runs the normal player with its AudioWorklet.

| Measurement | Main first | Candidate first |
| --- | ---: | ---: |
| Mean fields/s | 51.623 → 51.742 | 51.619 → 51.686 |
| Four matched slow windows, fields/s | 27.726 → 27.792 | 27.687 → 27.750 |
| Same 361 slow fields, fields/s | 39.477 → 39.080 | 39.013 → 39.570 |
| AudioWorklet underflow output frames | 358334 → 356720 | 359120 → 358743 |
| Highest 10-second p99, ms | 103.9 → 105.3 | 104.6 → 85.4 |

Both orders have zero dropped audio frames and zero runtime errors. Across the
same 3,101 fields, p95/p99 move from 41.7/62.5 to 42.1/62.8 ms in the first
order and from 42.7/64.0 to 42.1/63.5 ms in the reverse order. The normal Wasm
changes from `9e8293c7aaeb9d72c7bf3cebba1d164c62d91b080e920c12662a429c34745777`
to `c1f744eddeb35d9d6d058814245bff0f1ba6f5e2c8b9e18b86aa747802535cc1`.

The measured game still falls short of 60 fields/s and continues to have audio
underflows. The broader performance and hardware-completion Issues remain open.

## Accumulate CD clocks between events (2026-11-19)

Related to #138 and #17. When the drive is idle, a sequence of small board
advances can accumulate the CD elapsed clocks until the earliest drive phase,
report, standby transition or command completion. The countdown exposes the
same next event to the board and to the Sound projection. At the deadline,
the CD block settles the retained clocks through the existing event scheduler.
Starting a command or replacing media settles the previous interval first.
Playback, scanning, seeking, copying, authentication and R-W transfer activity
continue to advance through the existing scheduler on every call.

The native tests check simultaneous idle edges, a new command's full latency
after a retained interval and the remaining CD deadline seen by owned Sound.
An original mixed-mode CD guest produces the expected nonzero CD-DA samples
through owned Sound with NTSC and PAL and both PLL settings. Three mutations
fail the relevant assertions by crossing the event edge, starting a command
before settling the previous clocks or exposing an outdated Sound deadline.
The restored implementation passes all focused tests and both Wasm builds.

The diagnostic comparison uses the same cached-load recovery and bus grant
settings in both modes. The 28 continuous 80-field game windows improve from
51.501 to 52.869 fields/s (+2.66%). Every window improves, including 1.54% to
2.59% in the four slowest windows. The candidate combines about 24,780 CD
advance calls per field. CPU, cache, RAM, clocks, images, PCM and full Sound
state match at every paired endpoint and at 12 independently recorded endpoints.
The production Web player measurements and AudioWorklet results are recorded
in the associated pull request. Sustained real-time and the broader hardware
acceptance criteria remain open.

## Shorten physical WRAM access and borrow the cached entry state (2026-11-19)

Related to #138 and #17. Once the existing physical address decoder selects
aligned work RAM, the byte transfer can address the decoded bank directly.
The arbiter still observes the raw bus address and schedules its ordinary BSC
grant, wait states and completion. The cached SH-2 scheduler now borrows its
entry CPU and local state as the first cycle anchor. An anchor moved inside
the burst retains an owned snapshot for cycle folding and prefix recovery.

The native tests exercise SDRAM bank timing, cached and uncached aliases,
physical widths and device errors, and compare the two anchor modes during
countdown loops across both PLL settings. Reversing the WRAM bank selection
and offsetting the borrowed cycle period each fail their focused test.
Restoring the implementation passes all 60 related native tests and both
Wasm build configurations.

The same-build browser comparison enables both changes against the previously
accepted CPU and CD paths. The original workload improves from 148.112 to
148.717 fields/s. The game improves from 53.168 to 53.926 fields/s over 28
continuous 80-field windows (+1.43%). All 28 windows improve. CPU, cache, RAM,
clock, pixel and PCM results and the full Sound state match at each endpoint.
Each also matches the independently retained endpoint from the prior build.

Production player performance and AudioWorklet evidence are recorded in the
associated pull request. Sustained 60 fields/s, continuous audio delivery and
the broader hardware acceptance criteria remain open.

## Reduce VDP1 and SMPC deadline work (2026-11-19)

Related to #138 and #17. VDP1 calculates a newly needed row's command-deadline
bound from the same clipped dot positions without preparing texture or Gouraud
values for the estimate. An already retained partial row still supplies its
current dot position. The actual draw path prepares and consumes all pixel
inputs at the original phases.

SMPC accumulates elapsed clocks before its earliest controller or command
event. The existing clock update settles the interval at an event or before
a change that alters it. The board sees the remaining command and CPU reset
deadlines, and RTC state is settled before commands can observe it.

The restored source passes 52 VDP1, 40 SMPC and 22 Sound rendezvous tests.
Increasing the VDP1 bound by a clock or exposing an unadjusted SMPC reset
deadline fails the relevant native original. Both Wasm configurations pass.

The browser diagnostic improves from 53.334 to 53.791 fields/s over 2,240
game fields (+0.86%). Twenty-six of 28 paired windows improve. The four
slow intervals improve from 0.85% to 1.64%. CPU, cache, RAM, clocks, pixels,
PCM and full Sound state agree in all pairs and with the independently
retained reference. Production player and AudioWorklet results are recorded
in the associated pull request. Sustained 60 fields/s, continuous audio
delivery and the broader hardware acceptance criteria remain open.

## Reuse resident branch schedules during dual-CPU issue (2026-11-19)

Related to #138 and #17. A branch at an ordinary dual-CPU issue boundary can
use the resident instruction schedule already used inside cached bursts. The
proof uses the existing bounded BranchMemory cache reads, including the
retained halfword and ordered replacement touches. It queues the original
wait and then publishes the effects through the existing branch continuation.
A failed resident proof restarts the original branch planning path with its
initial private state.

Native validation compared the live prepared state, wait, retained halfword
and replacement edits with the original. It passed 58 cached-burst tests, 10
scheduling tests and the exhaustive branch-encoding test. An executed
one-clock-early mutation failed the dual-CPU interleave original. The restored
source passed that original and native and Wasm Clippy.

The real-game diagnostic improved from 53.940 to 54.175 fields/s over 2,240
paired game fields (+0.44%), with 24 of 28 faster windows. The four matched
slow ranges together improved by 0.10%. All corresponding CPU, cache, RAM,
clock, pixel, PCM and full Sound checks matched the paired and independent
reference. Six original browser pairs also matched. Production results are
recorded in the associated pull request. Sustained 60 fields/s, continuous
audio delivery and broader hardware acceptance remain open.

## Accumulate CD clocks during data-track playback (2026-11-19)

Related to #138 and #17. The CD scheduler can accumulate elapsed clocks
while the pickup plays data and the next sector, report, or command edge
is still ahead. It keeps the existing deadlines and settles elapsed
clocks before using the original edge handler. Seek, scan, copy,
authentication, and R-W activity retain their dedicated progression.
An exact sector transition can enter an audio track and start CD-DA
and R-W at the same edge as the reference.

Native tests cover data delivery, command and report ordering, and
the transition from a data track to an audio track with R-W enabled
and disabled. Deliberately allowing the deferred interval on an audio
track fails the transition test. The restored implementation passes it,
the 58 cached CPU cases, 49 CD cases, the CD-DA case, and the relevant
native and Wasm lint and build checks.

The browser comparison improved from 54.298 to 54.662 fields/s over
2,240 actual game fields (+0.67%). The four slow intervals together
improved from 29.256 to 29.864 fields/s (+2.08%). All six intervals
that used the path improved, with a combined gain of 1.78%. The other
22 intervals combined gained 0.11%. All 28 endpoint comparisons retain
the same CPU, cache, RAM, clocks, pixels, PCM, and complete Sound state
as the paired run and the independently retained reference. Six original
browser pairs also matched.

The associated pull request records the standard Web player comparison
and AudioWorklet results. Sustained 60 fields/s, continuous audio delivery,
and broader hardware acceptance remain open.

## Resume prepared SH-2 CD reads (2026-11-19)

Related to #138 and #17. The ordinary dual-SH-2 issue path can prepare a
MOV read from the cache-through CD window when the instruction and its
following fetch satisfy the existing readiness checks. The admitted
operands are the existing halfword interrupt, mask, and command response
registers, and the supported FIFO lanes. A longword FIFO read retains
both physical phases. The existing bus journal still performs arbitration,
device sampling, read effects, and retirement in their original order.

The native original compares both CPUs and the board at each boundary for
an interrupt register load, a halfword FIFO read, and a longword FIFO read.
It also checks the next FIFO value. Adding a clock to the prepared wait
fails that original. Restoring the implementation passes all 11 scheduling
cases, the CD A-bus timing case, 49 CD cases, native and Wasm
lint, and both Wasm builds.

The repeated two-window screen improved the heavy interval by 1.13%,
with all four pairs faster. A subsequent 2,240-field game comparison
improved from 53.381 to 53.714 fields/s (+0.62%). The four slow ranges
improved from 28.952 to 29.437 fields/s (+1.68%) and executed about
717 prepared loads per field. All 28 CPU, cache, RAM, clock, image, PCM,
and complete Sound endpoints match the paired and independently retained
reference. Six original browser pairs also matched.

The associated pull request records standard player and AudioWorklet
results. Sustained 60 fields/s, continuous audio delivery, and the
broader hardware acceptance criteria remain open.

## Keep A-bus state with passive CD reads (2026-11-19)

Related to #138 and #17. The staged WRAM and video bus sequence now contains
the SH-2 BSC state and its timing only. The passive CD interrupt-register
path continues to carry the SCU A-bus state through each physical beat and
commit it at the original boundary. The existing CPU write plans and held
read horizons still govern which transfers can be prepared.

The native cached-bus suite passes 58 cases. The existing CD
interrupt-register original rejects a build that omits the A-bus snapshot.
Restoring it passes the original, native lint, both Wasm lint
configurations, and standard and instrumented Web builds.

In a matched 2,240-field Chrome game diagnostic, throughput improves from
54.577 to 54.759 fields/s, with 18 of 28 intervals faster. The four slow
intervals together improve from 29.954 to 30.192 fields/s. Their individual
gains are 0.32%, 1.01%, 0.78%, and 1.07%. The original comparison is 148.613
to 148.588 fields/s. All six original pairs and 28 game pairs match the
independent CPU, cache, RAM, clock, pixel, PCM and complete Sound endpoints.
The three standard browser modes pass across seven original fixtures each.

The normal Chrome player drew every field and applied the same 151
controller
inputs in both fresh launch orders. It improved from 52.750 to 52.868
fields/s
forward and from 52.603 to 52.835 in reverse. AudioWorklet underflow sample
frames fell from 310,307 to 305,009 forward and 317,277 to 306,940 in
reverse.
There were zero PCM drops and browser errors. Over the same 3,161 field
positions, presentation throughput rose by 0.20% and 0.41%, respectively.
Matched field-gap p99 improved from 58.0 to 57.3 ms and from 59.8 to 57.2
ms.
Both versions recorded nine gaps over 100 ms in each order. The slowest
10 seconds in the reverse run changed from 42.99 to 42.89 fields/s. The pull
request records the matched slow ranges and the timing outliers.

Game real time, continuous sound delivery and broader hardware acceptance
remain open.

## Compile captured loop suffixes in one backward pass (2026-11-19)

Related to #138 and #17. Sort the captured reads and writes once and walk
backward through their suffixes. Track which entry bytes are still needed
and the first owner of each replacement touch. Build each guard from the
original cache image for that phase, including the tag at its physical way.
Stores and instruction reads still use their observed order. The existing
literal algorithm handles observations with stores spanning a cache line.

The native suite compares the new guard vectors against the literal
algorithm. A separate original checks byte overlaps and same-clock
read-before-write ordering using distinct store request and acceptance
clocks. Changing the compiler to sort a store by acceptance time fails that
case. The restored source passes the loop and cached-bus tests, formatting,
and native and both Wasm Clippy configurations.

The matched Chrome game diagnostic on Machi Disc 1 improves from 53.341 to
54.347 fields/s over 2,240 drawn fields. It is faster in 25 of 28 intervals.
The four slow intervals improve from 28.978 to 29.366 fields/s. All 28 CPU,
cache, RAM, clock, pixel, PCM and complete Sound endpoints match. The six
original browser diagnostics also match and run at 148.093 and 147.765
fields/s respectively. Standard Wasm matches seven original fixtures in each
of the normal worker, direct, and forced Sound-return failure modes.

The production player draws every field and applies the same 151 controller
inputs across both fresh launch orders. Each run measures six ten-second
windows after a 12,900-field warmup with the real AudioWorklet active.

| Production player | Main → candidate fields/s | Audio underflow sample frames | Matched field-gap p99 |
| --- | ---: | ---: | ---: |
| Forward order | 52.084 → 52.266 | 340,445 → 333,149 | 60.6 → 62.8 ms |
| Reverse order | 52.669 → 52.803 | 316,815 → 307,825 | 59.0 → 59.1 ms |

Both orders have zero audio queue drops and browser errors. Matched gap
statistics cover the same 3,128 field positions. The four slow ranges gain
0.11% and 2.06% in the two orders. The earlier 361-field range regresses by
0.91% in the first order and improves by 1.17% in reverse. The normal player
shows a small aggregate gain and a lower audio deficit in both orders.
Sustained real-time gameplay, continuous audio delivery, and broader
hardware acceptance remain open.


## Share unchanged cache lines across captured loop phases (2026-11-19)

Related to #138 and #17. During Master SH-2 loop capture, consecutive phases
share immutable cache tag and data bytes while the contents version is stable.
Each phase records its own control and replacement state. Refills, cached
writes, array writes and purges, cache control changes, and shadow publication
invalidate the shared contents. Capture reads the initial cache image when it
reaches the requested start and records images for the ensuing phases.

Native checks compare shared images against a full serialization. The focused
test exercises writes, refills, array data, shadow publication and cache
control, with replacement-only changes retaining the shared allocation.
Removing write-hit invalidation fails that test. The restored source passes
the cache, loop and cached-burst suites, formatting and native/Wasm Clippy.

The 2,240-field Chrome diagnostic on Machi Disc 1 improves from 54.381 to
54.662 fields/s, with 23 of 28 intervals faster. The four slow intervals
improve from 29.775 to 30.050 fields/s. All 28 CPU, cache, RAM, clock, image,
PCM and complete Sound endpoints match. Six original diagnostic fixtures
match, with 148.173 and 148.307 fields/s respectively. The standard Wasm build
matches seven original fixtures in each of the normal, direct, and forced
Sound-return failure modes.

The production player draws every field and applies the same 151 controller
inputs. It runs six ten-second windows after a 12,900-field warmup with the
real AudioWorklet. The reverse comparison was rerun after a local build
overlapped the first attempt. Only the isolated comparisons are shown.

| Launch order | Main → candidate fields/s | Audio underflow sample frames | Matched gap p95 / p99 |
| --- | ---: | ---: | ---: |
| Forward | 52.704 → 52.854 | 313,053 → 306,002 | 39.6 / 58.8 → 37.9 / 58.7 ms |
| Reverse | 52.584 → 52.853 | 318,379 → 305,905 | 39.8 / 59.1 → 38.0 / 59.7 ms |

Both comparisons have zero audio queue drops and browser errors. Across the
same 3,159 field positions, each run has nine gaps above 100 ms. The four
selected slow ranges improve by 2.04% and 1.72%. For the earlier 361-field
range, forward p99 increases from 67.6 to 100.9 ms, with one additional gap
above 100 ms and a lower maximum gap. Reverse p99 in that range decreases
from 115.0 to 100.7 ms. Sustained real-time throughput, continuous audio and
broader hardware acceptance remain open.


## Compare four SH-2 cache tags together (2026-11-19)

Place the four physical ways' tags and valid bits in one array. The Wasm
build compares the array with one SIMD128 vector. Native and scalar Wasm
use the same tag encoding and ordered mask operations. Reads still use the
lowest matching physical way. Writes still touch every matching way in the
original order. Two-way mode, the address/data arrays, staged cache versions,
LRU, and the captured loop image format retain their guest behavior.

The browser comparison uses Chrome 157.0.8103.79, Rust 1.100.0,
wasm-bindgen 0.2.129, and Binaryen 127. Each package boots Machi Disc 1 in a
fresh player through field 12,900, then measures six continuous ten-second
windows with the ordinary paced playback, Canvas, and active AudioWorklet.
Both orders apply the same 151 controller events through their common endpoint.
Every field is drawn. Audio queue drops and runtime errors are zero.

| Measure | Main to candidate, forward | Main to candidate, reverse |
| --- | ---: | ---: |
| Mean fields/s | 52.686 to 52.836 | 52.768 to 52.936 |
| Matched fields 12,901–16,064, fields/s | 52.668 to 52.808 | 52.776 to 52.910 |
| Four matched slow ranges, fields/s | 29.668 to 29.973 | 29.782 to 29.994 |
| Matched p95 field time, ms | 37.7 to 37.0 | 37.8 to 37.1 |
| Matched p99 field time, ms | 58.7 to 57.5 | 59.4 to 57.8 |
| Worklet underflow sample frames | 313,891 to 307,425 | 307,185 to 302,204 |

The four slow ranges begin at fields 13,661, 13,821, 14,861, and 15,341.
Each includes 80 fields. Two individual slow ranges lose throughput in the
reverse order. Their pooled throughput improves in both orders. The diagnostic
companion matches all 28 current reference endpoints, including private CPU
and cache state, WRAM, clocks, pixels, PCM, and complete Sound state. Its four
slow ranges are effectively flat in aggregate. The original production
browser contracts pass in normal, direct, and forced Sound return modes.

The baseline WebAssembly SHA-256 is
`dc7d39781f2bf5d08187c61294414b286da8de3f3490d97ec381a69b0271742c`.
The candidate is
`f8f7bc0c1fc70176925a21f43d84a5201be3c7c7f6177719ce446a8996a72c76`.
Building through `scripts/build-web.sh` reproduces the measured Wasm and
JavaScript binding. Native cache, cached scheduler and loop tests pass.
Removing the two-way mask fails the native oracle. Restoring it passes the
same test. Native and Wasm Clippy pass with warnings denied.

Related to #138 and #17. Sustained 60 fields/s through the measured game,
continuous production audio, and hardware completion remain open.
Private firmware, media, controller timelines and raw captures stay local.


## Reuse validated private SH-2 code until the cache changes (2026-11-19)

A private Slave polling template validates the exact instruction bytes and
physical cache ways required for replay. Retain a successful comparison for
the current cache revision. Cache-content, tag, and control mutations clear
the revision through the existing mutation sites. LRU-only updates preserve it.
Distinct cache instances receive distinct revisions. The complete CPU,
transaction, interrupt, timer, and publication checks still run.

Chrome 157.0.8103.79 runs the normal paced player on Machi Disc 1 with Canvas,
Sound and Video Workers, and an active AudioWorklet. Each fresh instance warms
to field 12,900 and runs six continuous ten-second windows. Both orders apply
the same 151 controller events across their common fields, and each field is
drawn. Queue drops and runtime errors are zero.

| Measure | Main to candidate, forward | Main to candidate, reverse |
| --- | ---: | ---: |
| Mean fields/s | 52.718 to 53.034 | 52.867 to 52.884 |
| Matched fields 12,901–16,067, fields/s | 52.718 to 52.971 | 52.820 to 52.855 |
| Four matched slow ranges, fields/s | 29.774 to 30.381 | 30.047 to 30.093 |
| Matched p95 field time, ms | 36.8 to 36.7 | 37.2 to 36.8 |
| Matched p99 field time, ms | 57.8 to 57.2 | 56.7 to 56.7 |
| Worklet underflow sample frames | 311,901 to 299,644 | 306,940 to 305,020 |

The four slow ranges begin at fields 13,661, 13,821, 14,861, and 15,341 and
each includes 80 fields. Two of those ranges lose throughput in the reverse
order. Pooled slow-range p99 changes 119.7 to 118.5 ms and 117.8 to 119.2 ms.
Each order retains eight field gaps above 100 ms across the slow ranges.
The differential companion measures 55.560 to 55.727 fields/s over 28 windows
and matches the independent CPU, cache, WRAM, clock, pixel, PCM, and complete
Sound endpoints in every window. Original production browser cases match in
normal, direct, and forced Sound return modes.

The baseline Wasm SHA-256 is
`f8f7bc0c1fc70176925a21f43d84a5201be3c7c7f6177719ce446a8996a72c76`.
The candidate is
`0ea017dfc9918976a65b5c1330f9011d7f6e520f18798d2cf5e98a5476a39c09`.
The standard Web build reproduces the measured Wasm and JavaScript binding.
Native cache, private-poll, cached scheduler, and loop tests pass. Omitting
revision invalidation fails the original code-mutation test. Restoring it
passes that test. Native and Wasm Clippy pass with warnings denied.

Related to #138 and #17. Sustained 60 fields/s through the measured game,
continuous production audio, and hardware completion remain open.
Private media and raw diagnostic inputs stay local.



## Keep Sound ownership across CD buffer commands (2026-11-20)

CD buffer queries, sector reads into DATATRNS, and sector deletion can
complete while a Sound forecast owns the audio domain. Keep the original
A-bus grant, command deadline, FIFO and selector state, response latch,
and interrupt delivery on the main board. Deleting a sector can free
space for playback, which still resumes at the next existing drive edge.
Commands that can change CD-DA and the strict dependency controls retain
their existing Sound boundaries.

The diagnostic comparison covers 28 consecutive 80-field windows on
Machi Disc 1. Full CPU, cache, WRAM, clock, image, PCM, and Sound endpoints
match in every window. Throughput improves from 55.740 to 56.402 fields/s,
with 22 of 28 windows faster. The four slow windows improve from 30.569
to 31.608 fields/s. Sound jobs fall from 6,362 to 5,816 overall and from
1,912 to 1,434 in the slow windows. A total of 844 newly admitted commands
complete while Sound is owned, including 741 in the slow windows.

The standard Chrome 157.0.8103.79 player warms each fresh instance to
field 12,900 and then runs six ten-second windows with ordinary pacing,
Canvas presentation, both Workers, and an active AudioWorklet. Both orders
apply the same 151 controller events through the common endpoint. Every
field is drawn. Audio queue drops and browser errors are zero.

| Measure | Main to candidate, forward | Main to candidate, reverse |
| --- | ---: | ---: |
| Six-window mean, fields/s | 52.985 to 53.417 | 52.858 to 53.256 |
| Matched fields 12,901–16,075, fields/s | 52.989 to 53.364 | 52.856 to 53.229 |
| Four matched slow ranges, fields/s | 30.240 to 31.036 | 29.993 to 30.766 |
| Matched p95 field time, ms | 36.6 to 36.7 | 36.9 to 37.3 |
| Matched p99 field time, ms | 56.1 to 55.7 | 57.7 to 55.7 |
| Slow ranges p95 / p99 field time, ms | 62.2 / 118.5 to 59.9 / 117.9 | 62.8 / 118.2 to 60.7 / 117.4 |
| Worklet underflow sample frames | 300,354 to 281,693 | 306,684 to 288,597 |

The slow ranges start at fields 13,661, 13,821, 14,861, and 15,341. Their
pooled throughput improves by 2.63% and 2.58%. The final slow range loses
0.10% in the reverse order. Each run has nine matched gaps above 100 ms.

The baseline Wasm SHA-256 is
`0ea017dfc9918976a65b5c1330f9011d7f6e520f18798d2cf5e98a5476a39c09`.
The candidate is
`c78e701ba2d74701ffd29340fe135fe21167ea18765e83dca4dbfffccd4ed4c0`.
The standard build uses Rust 1.100.0, wasm-bindgen 0.2.129, and Binaryen 127.
The JavaScript binding matches the baseline byte for byte. All seven
original guests match in each standard browser mode, including forced
Sound return. The native test submits each changed command through a real
SH-2 A-bus write in both PLL modes and compares the complete Sound state.
A separate native test verifies the earliest CD-DA resume after deletion.
Removing command 0x52 from the allowed set fails the focused test, and
restoring it passes. Native and Wasm Clippy pass with warnings denied.

Related to #138 and #17. Sustained real-time throughput, continuous
production audio, and hardware completion remain open. Private media
and raw captures stay local.


## Run resident SH-2 work across quiet buffered CD writes (2026-11-20)

A granted final 16-bit Master write to CD HIRQ or a command parameter
can complete while the SH-2 retires instructions using only resident
cache data. An HIRQ acknowledgment must preserve the CD interrupt level.
Command parameters require an enabled CD block with no outstanding
packet. The ordinary horizon still bounds physical CPU stores, cache
fills and passive reads. The physical write, A-bus timing and IRQ
sampling use their existing paths.

In 28 consecutive 80-field diagnostic windows on Machi Disc 1, all
compared CPU, cache, WRAM, clock, image, PCM and complete Sound endpoints
match. Overall throughput is 56.128 to 56.212 fields/s and the four slow
windows are 31.522 to 31.781 fields/s. The original diagnostic workload
is 150.357 to 148.970 fields/s. A separate same-instance test switches the
optimization in both orders. All four repeats improve in the selected
slow window, from 23.028 to 23.104 fields/s pooled, with 9,970 real
buffered completions crossed per 80 fields. The adjacent window and
original workload are effectively flat in that same-instance test,
with no such crossings. The diagnostic and normal player timings measure
different paths.

The standard Chrome 157.0.8103.79 player warms each fresh instance to
field 12,900 and measures six ten-second windows in both execution orders.
Canvas presentation, both Workers and an active AudioWorklet run normally.
Both orders replay the same 153 controller events through field 16,113.
The player draws every field with zero audio queue drops or browser errors.

| Measure | Main to candidate, forward | Main to candidate, reverse |
| --- | ---: | ---: |
| Matched 3,213 fields, fields/s | 53.621 to 53.707 | 53.477 to 53.818 |
| Four matched slow ranges, fields/s | 31.289 to 31.543 | 31.453 to 31.806 |
| Matched p95 / p99 field time, ms | 36.3 / 54.6 to 36.5 / 54.1 | 36.2 / 53.7 to 35.9 / 53.3 |
| Slow ranges p95 / p99, ms | 59.4 / 117.3 to 59.6 / 117.4 | 58.6 / 117.7 to 58.1 / 116.9 |
| Worklet underflow sample frames | 275,956 to 271,701 | 278,594 to 266,484 |

The slow ranges start at fields 13,661, 13,821, 14,861 and 15,341.
Each improves in both orders. Nine matched gaps exceed 100 ms per run,
including eight in these ranges.

The baseline Wasm SHA-256 is
`c78e701ba2d74701ffd29340fe135fe21167ea18765e83dca4dbfffccd4ed4c0`.
The candidate is
`737d791bf8e7ad7d5f5357fbb314b7e14199de4ae25d32ce9366ebe117a672c5`.
The standard build uses Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127.
The JavaScript binding is byte-identical. The seven original guests match
in all three standard browser modes, including forced Sound return.
The native buffered-write fixture crosses an actual A-bus completion in
both PLL modes and checks complete machine state against ordinary steps.
A separate guard test covers IRQ and pending command cases. Disabling the
new path and permitting unsafe HIRQ writes each fail the intended
original. The restored source passes the focused native tests and native
and Wasm Clippy with warnings denied.

Related to #138 and #17. Sustained real-time throughput, continuous audio
and hardware completion remain open. Private media and captures stay local.


## Reuse private-poll keys and one-clock Worker waits (2026-11-20)

After a miss on the most recent Slave polling proof, a compact key
compares PC, cache control, FTCSR and the recorded peripheral observation.
The lookup preserves template order and runs the full CPU, cache, clock
and journal validation on each matching key. When Sound rendezvous
already limits an advance to one main tick, the board omits the wider
deadline calculation and advances through its existing clock path.

The 28 consecutive 80-field diagnostic game windows on Machi Disc 1
match CPU, cache, WRAM, clocks, pixels, PCM and full Sound state. Combined
throughput improves from 55.552 to 55.967 fields/s, with 24 of 28 windows
faster. The four slow windows improve from 31.208 to 31.623 fields/s.
The original diagnostic workload improves from 149.819 to 150.458 fields/s.
The slow game windows average 155,667 skipped key mismatches and 30,260
avoided wider deadline checks per field. Separate switch tests in the same
Wasm reproduce a 0.39% improvement for lookup and 1.29% for the one-tick
wait in the selected 80-field slow window. The adjacent window changes
by +0.02% and +0.68%, respectively.

The standard Chrome 157.0.8103.79 player warms each fresh instance to
field 12,900, then runs six ten-second windows with normal pacing,
Canvas presentation, both Workers and an active AudioWorklet. Both
orders replay the same 153 controller events through field 16,096.
Every completed field is drawn. Audio queue drops and browser errors
are zero.

| Measure | Main to candidate, forward | Main to candidate, reverse |
| --- | ---: | ---: |
| Matched 3,196 fields, fields/s | 53.201 to 53.663 | 53.599 to 53.683 |
| Four matched slow ranges, fields/s | 30.669 to 31.528 | 31.518 to 31.643 |
| Matched p95 / p99 field time, ms | 37.4 / 56.7 to 36.5 / 54.3 | 36.2 / 54.3 to 36.5 / 54.2 |
| Slow ranges p95 / p99 field time, ms | 61.3 / 118.7 to 58.7 / 112.4 | 58.2 / 117.8 to 58.8 / 112.0 |
| Worklet underflow sample frames | 291,029 to 273,109 | 276,340 to 272,116 |

Seven of the eight slow comparisons improve. The range starting at
field 13,661 loses 0.55% in the reverse order, as does the separately
reported 361-field range by 0.31%. Nine matched gaps exceed 100 ms in
each run, including eight in the four slow ranges.

Baseline Wasm SHA-256 is
`737d791bf8e7ad7d5f5357fbb314b7e14199de4ae25d32ce9366ebe117a672c5`.
Candidate Wasm is
`63d484e87c607452e102fd26e4959c86c404a9b832c741991051e16a212edefd`.
The standard build uses Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127,
with byte-identical JavaScript bindings. Seven original guests match in all
three standard browser modes, including forced Sound return. The native
tests verify a matching nonrecent key still rejects changed cache bytes
and compare real one-tick waits in both PLLs and video regions. A mutation
bypassing the full proof and a mutation disabling the one-tick path fail
their intended fixtures. The restored native tests and native/Wasm Clippy
pass with warnings denied.

Related to #138 and #17. Sustained real-time execution, continuous
audio and hardware completion remain open. Private media and raw
captures stay local.


## Batch passive CD reads across memory refresh (2026-11-21)

A cached Master SH-2 prefix can include passive CD interrupt-status reads
across up to two refresh requests with the refresh interrupt disabled.
The board grants each refresh through the existing arbiter. An accepted
CD read can finish before the refresh obtains the bus, and a pending CD
read can first acquire it at the refresh completion. Each planned window
uses the existing device and peer deadlines and retains the next
unplanned refresh compare as a fence. The Sound lookahead can select an
earlier retirement and preserves the canonical Sound state at that boundary.

The standard Chrome 157.0.8103.79 player warms each fresh instance through
field 12,900 and measures six twelve-second windows on Machi Disc 1.
All four runs draw every completed field and replay the same 157 timed
controller events through the common endpoint. Both Workers and the
AudioWorklet remain active. Browser errors and audio queue drops are zero.

| Measure | Main to candidate, forward | Main to candidate, reverse |
| --- | ---: | ---: |
| Matched 3,852 fields, fields/s | 53.545 to 53.665 | 53.451 to 53.637 |
| Four matched slow ranges, fields/s | 31.686 to 32.368 | 31.562 to 32.274 |
| Fields 16,231–16,270, fields/s | 21.720 to 22.681 | 21.639 to 22.618 |
| Matched p99 field time, ms | 55.3 to 52.3 | 55.1 to 52.6 |
| Slow ranges p99 field time, ms | 112.5 to 110.9 | 112.4 to 111.4 |
| Worklet underflow sample frames | 333,721 to 323,902 | 338,713 to 325,930 |

Fields 15,341–15,420 average 1.16% and 1.10% less throughput in the
forward and reverse orders. The sustained real-time and continuous audio
targets remain open.

Baseline Wasm SHA-256 is
`a9b4de0d47b957714f319cee7231fd45176cf6aa98f7080ea4f3a442bc8463e0`.
Candidate Wasm is
`c826a2990569e7131950b32e0b1bcad52ca5f98a895f45d5c5edf76c96bd0481`.
The standard build uses Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127
with identical JavaScript bindings.

The native fixture compares real physical grants and CPU retirements
against the ordinary path in both PLLs. It includes refresh interrupts,
queued reads, overlapping reads and concurrent local Sound. Omitting the
second grant and advancing Sound twice at the second grant fail the
intended checks. Restored fixtures, native/Wasm Clippy, and Chrome
A-bus, SH-2 instruction fetch and CD runtime tests pass.

Across 3,040 private replay fields, the two standard packages match at
38 checkpoints through field 16,860. The comparison covers public SH-2
state and clocks, all work RAM by SHA-256, and the full canonical Sound
snapshot byte for byte. Every field contributes to the PCM and pixel
digests.

Related to #138 and #17. Private media and raw captures stay local.

## Compact cached SH-2 checkpoints (2026-11-21)

Cached Master SH-2 execution keeps its passive BSC and A-bus snapshots
in three reusable slots for the batch entry, a loop anchor and one
speculative attempt. Per-instruction rollback and loop replay use the
attempt slot at separate times. Periodic loop checks compare the live
protocol with the saved anchor directly. Publication keeps the final
protocol together with the committed cache and instruction state.

The standard Chrome 157.0.8103.79 player warms each fresh instance through
field 12,900 and measures six twelve-second windows on Machi Disc 1.
All four runs draw every completed field and replay the same 157 timed
controller events through the common endpoint. The Sound and Video
Workers and AudioWorklet remain active. Browser errors and audio queue
drops are zero.

| Measure | Main to candidate, forward | Main to candidate, reverse |
| --- | ---: | ---: |
| Matched 3,865 fields, fields/s | 53.632 to 53.752 | 53.673 to 53.752 |
| Four matched slow ranges, fields/s | 32.205 to 32.582 | 32.215 to 32.429 |
| Fields 16,231–16,270, fields/s | 22.594 to 22.633 | 22.873 to 22.642 |
| Matched p99 field time, ms | 52.9 to 52.3 | 52.1 to 52.4 |
| Slow ranges p99 field time, ms | 112.4 to 111.5 | 111.6 to 111.9 |
| Worklet underflow sample frames | 327,100 to 320,386 | 325,134 to 322,841 |

Fields 14,861–14,940 improve by 2.26% and 2.02% in mean throughput,
with p99 field time increasing from 129.2 to 133.8 ms and from 130.3
to 133.9 ms. The longest gap moves one field earlier, and the six fields
around it take 297.7 to 264.6 ms and 299.9 to 262.8 ms. The former fault
range runs about 1% slower in the reverse order. Its p99 field time
increases in both orders. Sustained real-time execution and continuous
audio remain open.

Baseline Wasm SHA-256 is
`c826a2990569e7131950b32e0b1bcad52ca5f98a895f45d5c5edf76c96bd0481`.
Candidate Wasm is
`46783d789b0d6bde2342e9fb9980a1cf2eb9a255a8ff2d4d3e7a7b06813350bc`.
The standard build uses Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127
with identical JavaScript bindings.

The original native fixture saves three different states after physical
passive Work RAM reads and restores them independently. Aliasing the
entry and attempt checkpoints fails the fixture, and the restored source
passes. The existing refresh, cached execution, video journal and Sound
rendezvous fixtures, native and Wasm Clippy, and Chrome A-bus, SH-2 fetch
and CD runtime checks pass.

Across 3,040 private replay fields, the standard Wasm packages match at
38 checkpoints through field 16,860. The comparison covers public SH-2
state and clocks, all work RAM by SHA-256, and the canonical Sound state
byte for byte. Every field contributes to the PCM and pixel digests.

Related to #138 and #17. Private media and raw captures stay local.

## Reuse private SH-2 transaction storage (2026-11-21)

After a verified Master SH-2 burst, the existing Slave polling proof
publishes its translated private transaction using the journal buffers
saved at entry. The translation preserves the pending transfer, replay
values and positions, and absolute guest clocks. If the burst fails,
the original transaction is restored with its contents intact.

Each fresh standard Chrome 157.0.8103.79 run warms through field 12,900
and measures six twelve-second windows on Machi Disc 1. All four runs
use the same 157 controller events, draw every measured field, and keep
the Sound and Video Workers and AudioWorklet active. Browser errors and
audio queue drops are zero.

| Measure | Main to candidate, forward | Main to candidate, reverse |
| --- | ---: | ---: |
| Matched 3,869 fields, fields/s | 53.703 to 53.882 | 53.680 to 53.728 |
| Four matched slow ranges, fields/s | 32.010 to 32.601 | 32.267 to 32.414 |
| Fields 16,231–16,270, fields/s | 22.458 to 22.860 | 22.856 to 22.928 |
| Matched p99 field time, ms | 53.5 to 52.3 | 52.4 to 52.4 |
| Slow ranges p99 field time, ms | 112.0 to 111.0 | 112.3 to 111.4 |
| Worklet underflow sample frames | 326,138 to 317,721 | 324,522 to 322,149 |

In the reverse order, two of the four slower ranges lose under 0.1%
of mean throughput while both of their p99 field times improve. Fields
14,861–14,940 show a higher p99 in the forward order, from 130.4 to
133.2 ms. Sustained real-time execution and continuous audio remain open.

Baseline Wasm SHA-256 is
`46783d789b0d6bde2342e9fb9980a1cf2eb9a255a8ff2d4d3e7a7b06813350bc`.
Candidate Wasm is
`9ebd8377595dd0016eea93b0ae48d1ef53afe79b65f598d137c044e8b10c985f`.
The standard build uses Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127
with identical JavaScript bindings.

The native transaction fixture compares the complete rebased journal
with an independent copy and checks that the original buffers are reused.
Replacing reuse with fresh allocations fails that fixture. The restored
source passes the polling, cached scheduling, video journal and Sound
rendezvous tests, native and Wasm Clippy, and the Chrome A-bus, SH-2 fetch
and CD runtime checks.

The two standard Wasm packages match throughout a separate 3,040-field
replay across 38 checkpoints through field 16,860. The comparison covers
public SH-2 state and clocks, all work RAM by SHA-256, and the canonical
Sound state byte for byte. Every field contributes to PCM and pixel
digests. The replay passes through the former VDP1 error scene.

Related to #138 and #17. Private media and raw captures stay local.

## Select SH-2 DMA requests from the two physical channels (2026-11-21)

The on-chip DMA selector checks its two physical channels directly in
hardware priority order. The CPU contention check asks whether either
channel requests the peripheral bus. A previously accepted DMA unit
retains priority and continues through the existing grant and data phases.

Each fresh standard Chrome 157.0.8103.79 run warms through field 12,900
and measures six twelve-second windows on Machi Disc 1. All six runs
use the same 157 controller events, draw every measured field, and keep
Sound and Video Workers and AudioWorklet active. Browser errors and
queue drops are zero.

| Measure | First forward order | Reverse order | Confirming forward order |
| --- | ---: | ---: | ---: |
| Common fields, fields/s | 53.767 to 53.709 | 53.752 to 54.194 | 53.764 to 53.941 |
| Four matched slow ranges, fields/s | 32.541 to 32.400 | 32.436 to 33.246 | 32.621 to 32.801 |
| Fields 16,231–16,270, fields/s | 22.338 to 22.907 | 23.024 to 23.415 | 22.747 to 22.902 |
| Four slow ranges p99 field time, ms | 111.5 to 108.1 | 111.7 to 106.8 | 111.3 to 107.7 |
| Worklet underflow sample frames | 319,599 to 323,132 | 318,031 to 299,227 | 317,233 to 314,362 |

The first two orders share 3,871 matched fields across all four runs.
The confirming pair shares 3,875 fields. Overall throughput and audio
shortages improve in two pairs. Mean throughput in fields 14,861–14,940
falls by 1.49% and 0.25% in the two forward pairs, with lower p99 field
times in both. The former error scene improves in all three pairs.
Sustained real-time execution and continuous audio remain open.

Baseline Wasm SHA-256 is
`9ebd8377595dd0016eea93b0ae48d1ef53afe79b65f598d137c044e8b10c985f`.
Candidate Wasm is
`0d774eebaeecdcfccea986fd8d8571fa8a31b30289961e9001a1d28555774e2a`.
The standard build uses Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127
with identical JavaScript bindings.

The native regression compares the selected channel and both internal
bus queries across 110,592 combinations. Reversing DMA priority or
losing an accepted request fails the regression. The restored source
passes the DMA, monitor, buffered write, cached execution, video journal
and Sound rendezvous tests, native and Wasm Clippy, and the Chrome DMAC,
SH-2 pipeline, SH-2 reset and DMA startup checks.

The standard packages match over a separate 3,040-field replay at 38
checkpoints through field 16,860, including the former VDP1 error scene.
Public CPU state and clocks, all work RAM by SHA-256, and canonical
Sound state byte for byte agree at every checkpoint. Every field
contributes to the matching PCM and pixel digests.

Related to #138 and #17. Private media and raw captures stay local.

## Bound the Sound retirement-gap check (2026-11-21)

Cached SH-2 execution uses the gaps between actual peer-admissible
retirements to decide whether Sound lookahead needs a rollback checkpoint.
The scheduler converts the existing eight-reference-clock allowance to
its exact phase-independent main-clock limit. The scan stops at the first
gap beyond that limit. Borrowed and materialized retirement positions use
their existing order. Repeated periods retain the same logical timeline.

Fresh Chrome 157.0.8103.79 runs warm through field 12,900, then play six
twelve-second intervals on Machi Disc 1. The four runs share 3,880 matched
fields and the same 157 controller events. Every field is drawn with
Sound and Video Workers and AudioWorklet active. Browser errors and
queue drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Common fields, fields/s | 53.952 to 54.030 | 53.837 to 53.890 |
| Four matched slow ranges, fields/s | 32.775 to 33.049 | 32.715 to 32.621 |
| Fields 16,231–16,270, fields/s | 23.298 to 23.215 | 22.562 to 22.990 |
| Common fields p99 field time, ms | 51.3 to 51.2 | 52.6 to 52.1 |
| Four slow ranges p99 field time, ms | 108.1 to 107.2 | 107.6 to 107.6 |
| Worklet underflow sample frames | 313,210 to 309,145 | 318,427 to 314,673 |

The candidate improves overall throughput and reduces shortages in both
orders. In fields 14,861–14,940 the forward p99 rises from 124.5 to
129.0 ms, and reverse throughput falls by 1.76%. Throughput around the
former VDP1 error also varies by order. Sustained real-time execution and
continuous audio remain open.

Baseline Wasm SHA-256 is
`0d774eebaeecdcfccea986fd8d8571fa8a31b30289961e9001a1d28555774e2a`.
Candidate Wasm is
`4ecdebbe64a5c25e1985c4894dce26b9298a471902cc99c958d0b046db5bbc50`.
The standard build uses Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127
with identical JavaScript bindings.

The native regression compares the bounded check with the literal scan
at each prefix for materialized, repeated and borrowed retirements, and
checks the allowance for all four PLL modes. Making the gap comparison
exclusive fails the exact-boundary regression. The restored source
passes original dual-polling Sound control, HIRQ and physical refresh,
and Sound arbitration fixtures, cached scheduling, video journal and
Sound rendezvous tests, and native and Wasm Clippy. Original Chrome
A-bus timing, refresh arbitration, SCSP clock and SCSP CPU-memory
scenarios pass on the standard candidate.

The standard packages match over a separate 3,040-field replay at 38
checkpoints through field 16,860, including the former VDP1 error scene.
Public SH-2 state and clocks, all work RAM by SHA-256, and canonical
Sound state byte for byte agree at every checkpoint. All fields
contribute to the matching rolling PCM and pixel digests.

Related to #138 and #17. Private media and raw captures stay local.

## Execute resident instructions around passive HIRQ reads (2026-11-21)

An admitted CD HIRQ window can retire register operations, resident branches
and 16-bit HIRQ loads using the existing SH-2 instruction plans. Each load
uses the current operand, sign extension and one shadow plan for the real
BSC and A-bus read. An eight-entry table reuses instruction words inside
this read-only window while applying the original retained-fetch and cache
replacement effects. The scheduler still selects the retirement prefix and
publishes physical refresh, Sound and Slave events at the existing boundaries.

Fresh Chrome 157.0.8103.79 runs warm through field 12,900, then play six
twelve-second intervals on Machi Disc 1. The four runs share 3,886 matched
fields with 157 controller events at the same fields. Every field is drawn
with Sound and Video Workers and AudioWorklet active. Browser errors and
audio queue drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Common fields, fields/s | 53.964 to 53.971 | 53.924 to 54.071 |
| Four matched slow ranges, fields/s | 32.816 to 32.738 | 32.732 to 33.055 |
| Fields 16,231–16,270, fields/s | 22.886 to 23.229 | 22.906 to 23.359 |
| Common fields p99 field time, ms | 51.9 to 51.4 | 52.1 to 50.6 |
| Worklet underflow sample frames | 311,504 to 310,992 | 316,154 to 304,879 |

The former VDP1 error interval gains 1.50% and 1.98% across the two orders.
Its p99 field time changes from 78.4 to 78.7 ms and from 79.5 to 78.1 ms.
Forward throughput falls in three of the four matched slow ranges, with
the largest loss of 0.81% in fields 14,861–14,940. Reverse throughput rises
in all four. Sustained real-time execution and continuous audio remain open.

Baseline Wasm SHA-256 is
`4ecdebbe64a5c25e1985c4894dce26b9298a471902cc99c958d0b046db5bbc50`.
Candidate Wasm is
`eabdb4ae3c77a54e458891ffc87ff40cc8a1528d20a67c7a6b9fd40af2ca257f`.
The standard build uses Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127
with identical JavaScript bindings.

The native regressions compare against literal execution with both NTSC PLL
settings, physical refresh and an armed refresh IRQ, an active Sound CPU
and a pending private Slave transaction. Adding one clock to a read or
swapping the two bytes of the retained instruction halfword fails the
CPU-retirement oracle. The restored source passes cached scheduling, video
journal, Sound rendezvous and native and Wasm Clippy checks. Original
Chrome A-bus timing, refresh arbitration, SH-2 fetch and CD runtime
scenarios pass on the standard candidate.

The standard packages agree over a separate 3,040-field replay at 38
checkpoints through field 16,860. Each checkpoint matches public SH-2 state
and clocks, all work RAM by SHA-256 and full canonical Sound bytes. Every
field contributes to matching rolling PCM and pixel digests.

Related to #138 and #17. Private media and raw captures stay local.

## Skip empty local arbitration during a granted SH-2 DMA beat (2026-11-22)

A granted SH-2 DMA read in Work RAM or buffered video write holds the
external bus. The arbiter can still accept an independent peripheral read
or buffered-write request on either SH-2. The early return checks each
local port. Its slot must already be occupied, blocked by the active DMA
owner, or free of peripheral work in the journals and request selector.
The ordinary allocator handles a queued CPU or DMA contender. Sound
request synchronization precedes the test.

A diagnostic run of Machi Disc 1 found 51,024–68,864 Master SH-2 DMA reads
from Work RAM and comparable VDP2 video writes in each of three long
fields. The Slave SH-2 read its free-running timer about 60,000 times per
field. Those fields had no CD data events. Across the full diagnostic
window, about 70% of missing AudioWorklet output samples occurred near a
CD data event and about 21% near a large VDP2 DMA transfer. The counts use
adjacent PCM producer fields and AudioWorklet report intervals.

In the independent same-instance comparison the allocator guard improves
both 80-field windows in all four pairs. The slower matched field
improves from 144.1 to 135.5 ms in that diagnostic. The production
measurements below use separate, fresh Chrome 157.0.8103.79 runs, the
normal player, Sound and Video Workers, and AudioWorklet. After warmup
through field 12,900, each run measures six twelve-second intervals.
All four runs share 3,882 compared fields and present all 157 scripted
inputs at their requested fields. Every field is drawn. Runtime errors
and audio queue drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Common fields, fields/s | 53.869 to 54.021 | 54.137 to 54.247 |
| Four matched slow ranges, fields/s | 32.825 to 32.937 | 33.380 to 33.564 |
| Common fields p95, ms | 36.1 to 36.0 | 35.7 to 35.4 |
| Common fields p99, ms | 51.4 to 50.8 | 50.5 to 50.6 |
| Common fields maximum, ms | 124.7 to 115.3 | 129.4 to 117.6 |
| Common fields above 100 ms | 11 to 10 | 11 to 10 |
| Worklet underflow output sample frames | 311,729 to 307,792 | 300,721 to 294,224 |

The repeated long field intervals near 13,721, 14,918 and 15,969 improve
by 8.0–11.8 ms across the two orders. The overall gain is 0.20–0.28%.
Sustained real-time throughput and continuous audio remain open.

Baseline Wasm SHA-256 is
`eabdb4ae3c77a54e458891ffc87ff40cc8a1528d20a67c7a6b9fd40af2ca257f`.
Candidate Wasm is
`ba433b16385a3701db52d553e0fd65a9c1e01cc5d05f1a2d3fdf115316be2f35`.
Both use Rust 1.100.0, wasm-bindgen 0.2.129, Binaryen 127 and identical
JavaScript bindings.

The focused native comparison advances real DMA and an independently
queued peer timer status read in both PLL modes with either SH-2 as the
DMA owner. Omitting the shortcut fails the exercised-path assertion.
Ignoring the peer's pending peripheral read fails its arbitration
assertion. The restored candidate passes the DMA, IRQ, video and Sound
suites and native and Wasm Clippy. The five original Chrome groups cover
DMAC bus access, DMA startup, SH-2 pipeline and reset behavior, and video
transactions.

The standard packages agree over a separate 3,040-field replay at 38
checkpoints through field 16,860. Each checkpoint matches public SH-2 state
and clocks, all work RAM by SHA-256 and full canonical Sound bytes. Every
field contributes to matching rolling PCM and pixel digests.

Related to #138 and #17. Private media and raw captures stay local.

## Start CD HIRQ planning at learned resident entries (2026-11-22)

The Master SH-2 can plan a read-only CD status window before its first
HIRQ load. A committed resident prefix of up to 16 instructions can
record its starting PC and opcode when the next decoded instruction
loads the 16-bit status word. A small table uses that observation to
try the existing passive planner on a later visit. The current fetch,
operand and clocks still determine each retirement. The existing
observer horizon and quiet-bus checks govern admission and publication.

An initial controlled comparison over the former VDP1 error interval
finds 13,483 admitted prefixes that retire real HIRQ reads. The measured
40-field interval gains 0.93% across four pairs. The adjacent interval
changes by −0.04%. Both match the independently archived CPU, clock,
RAM, image and PCM endpoints and full canonical Sound state.

The production build uses Chrome 157.0.8103.79, the normal Web player,
active Sound and Video Workers, and AudioWorklet. Each fresh run warms
through field 12,900 and plays six twelve-second intervals of Machi
Disc 1. All four runs share 3,893 compared fields. They apply all 157
scripted inputs at the requested fields and draw every completed field.
Browser errors and audio queue drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Common fields, fields/s | 54.242 to 54.558 | 54.020 to 54.419 |
| Four matched slow ranges, fields/s | 33.501 to 34.015 | 32.998 to 34.046 |
| Fields 16,231–16,270, fields/s | 23.310 to 24.124 | 22.929 to 24.025 |
| Common fields p95 field time, ms | 35.4 to 35.1 | 36.1 to 35.3 |
| Common fields p99 field time, ms | 50.7 to 49.2 | 51.5 to 49.2 |
| Common fields maximum field time, ms | 118.5 to 114.7 | 118.3 to 114.1 |
| Worklet underflow output sample frames over six intervals | 295,760 to 277,437 | 308,560 to 285,403 |

Overall throughput gains 0.58% and 0.74%. Worklet shortages fall 6.20%
and 7.50%. The four slow ranges' p99 field time changes from 102.8 to
103.3 ms in forward order and from 104.1 to 103.0 ms in reverse order.
Fields 14,861–14,940 lose 1.45% in forward order and gain 0.88% in
reverse order. One twelve-second interval in each order has more
missing PCM output samples. Sustained 60 fields/s and continuous audio
remain open.

Baseline Wasm SHA-256 is
`ba433b16385a3701db52d553e0fd65a9c1e01cc5d05f1a2d3fdf115316be2f35`.
Candidate Wasm is
`6fabb12f9099cccb52fee682537c129b81e6eaf40df560338d3ebf00e52bc811`.
Both use Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127 with
byte-identical JavaScript bindings.

The native originals use both PLL modes, the private Slave and active
Sound. A learned entry is also tried with a changed live CD operand.
Suppressing entry learning fails the exercised-path assertion. Accepting
an unrelated operand fails the ordinary CPU state comparison. The
restored source passes the HIRQ, cached scheduling, video and Sound
suites and native and Wasm Clippy. Original Chrome A-bus timing,
refresh arbitration, SH-2 fetch, CD runtime and SH-2 bus pipeline cases
pass on the standard candidate.

The two standard packages agree over a separate 3,040-field replay
through field 16,860. Each of 38 checkpoints matches public SH-2 state
and clocks, all work RAM by SHA-256 and full canonical Sound bytes.
Every field contributes to matching rolling PCM and pixel digests.

Related to #138 and #17. Private media and raw captures stay local.

## Retain bounded playback debt through slow fields (2026-11-22)

The playback Worker retains up to eight guest field periods of pacing debt
when expensive fields overrun the schedule. A gap of at least sixteen field
periods between completions starts a fresh pacing phase. The Worker still
emulates and presents each field using the guest's existing clock, PCM and
frame-credit paths.

Chrome 157.0.8103.79 runs the normal Web player with active Sound and Video
Workers and AudioWorklet. Each fresh run warms through field 12,900 and plays
six twelve-second intervals of Machi Disc 1. Both execution orders share
3,915 presented fields and all 157 scripted input events at the requested
presentation fields. Audio queue drops and browser errors are zero. The
shared Wasm SHA-256 is `6fabb12f9099cccb52fee682537c129b81e6eaf40df560338d3ebf00e52bc811`. The
modified playback Worker SHA-256 is `08ce8a937cf9b388a722b4bf9f665a944cf1f5b9fc63fca74566e8abaa4c1c19`.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Common fields, fields/s | 54.319 to 54.857 | 54.433 to 54.790 |
| Four matched slow ranges, fields/s | 33.813 to 34.475 | 34.098 to 34.289 |
| Common fields p99 field time, ms | 49.6 to 49.5 | 49.3 to 49.6 |
| Common fields maximum field time, ms | 117.1 to 117.5 | 117.3 to 117.5 |
| Worklet underflow output sample frames over six intervals | 295,290 to 261,072 | 286,330 to 265,040 |

Worklet shortages fall 11.59% and 7.44% overall. The third twelve-second
interval increases from 17,194 to 19,015 missing frames in forward order
and from 17,507 to 18,728 in reverse order. The schedule still produces
nine field gaps over 100 ms in each arm. Sustained nominal gameplay rate
and continuous audio remain open.

The focused virtual-clock tests exercise the production pacing loop,
including repeated overruns, a long host stall, a permanently slow host
and uncapped playback. A full-reset variant fails the repeated-overrun
witness. A variant that retains debt across the long gap fails the
long-stall witness.

Related to #138 and #17. Private media and raw captures stay local.

## Fold counter-controlled CD status polling loops (2026-11-22)

The resident CD status executor can advance an observed loop that changes a
single SH-2 register by a fixed immediate. It checks the live instruction body,
comparison, pipeline, retained fetch, cache replacement, A-bus and BSC state.
Each fold ends before the next physical refresh or a change in the branch's
result, including a register wrap. The original retirement times remain
available for selecting the exact peer and Sound endpoint.

In a separate diagnostic trace of Machi Disc 1, 1,380,456 instruction
retirements are folded in the busiest 40-field interval. These account for
60.4% of the 2,285,178 committed typed retirements in that interval. The
following 40 fields fold 31,851 of 65,989. The last 40 fields fold none.
All three checkpoints agree on both exposed SH-2 states, clocks, all work RAM,
full canonical Sound state, and rolling PCM and pixel digests.

Chrome 157.0.8103.79 runs the standard Web player with active Sound and Video
Workers and AudioWorklet. Each fresh run warms through field 12,900 and then
plays six twelve-second intervals of Machi Disc 1. Both orders share 3,917
compared fields and all 157 scripted inputs at their requested presentation
fields. Every field is drawn. Browser errors and audio queue drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Common fields, fields/s | 54.346 to 54.742 | 54.784 to 54.845 |
| Four matched slow ranges, fields/s | 32.714 to 34.120 | 34.101 to 34.337 |
| Common fields p95, ms | 36.3 to 35.6 | 35.4 to 35.3 |
| Common fields p99, ms | 52.5 to 49.7 | 49.7 to 49.2 |
| Common fields maximum, ms | 120.1 to 115.1 | 115.3 to 115.8 |
| Common fields above 100 ms | 11 to 9 | 10 to 11 |
| Worklet underflow output sample frames | 290,543 to 268,368 | 265,808 to 261,999 |

Matched throughput improves 0.73% and 0.11%. Worklet shortages fall 7.63%
and 1.43%. Sustained nominal playback and continuous audio remain open.

Baseline Wasm SHA-256 is
`6fabb12f9099cccb52fee682537c129b81e6eaf40df560338d3ebf00e52bc811`.
Candidate Wasm SHA-256 is
`033b64e541da01ce62521ec0040299493b538ebfb84f1237678a64361679b866`.
Both use Rust 1.100.0, wasm-bindgen 0.2.129, Binaryen 127 and identical
JavaScript bindings.

The focused original covers both PLL modes, real physical refresh and nonzero
Sound. Deliberately shifting the timestamps by one extra loop period fails the
retirement witness. The restored candidate passes the CD HIRQ and private-peer
native suites and the original Chrome A-bus, refresh arbitration, CD runtime,
SH-2 fetch and SH-2 bus pipeline cases.

The two standard packages agree over a separate 3,040-field replay through
field 16,860. All 38 checkpoints agree on public SH-2 state and clocks,
all work RAM by SHA-256, full canonical Sound bytes and rolling PCM and
pixel digests. The unpaced aggregate is 51.925 to 51.896 fields/s (−0.056%).
The scoped PR source rebuild matches both measured package files. Native and
Wasm Clippy pass with warnings denied.

Related to #138 and #17. Private media and raw captures stay local.

## Reuse a settled bus grant after local CPU allocation (2026-11-22)

When an external transfer already owns the bus, the allocator can still grant
an independent SH-2 peripheral operation or write-buffer acceptance. Once that
local allocation has run, another pass at the same clock will see the ports
unchanged or occupied. The scheduler can reuse that result through the first
unadvanced clock boundary. A pass that prepared a local DMA request keeps the
ordinary arbitration and interrupt sampling path. Actual bus operations,
peripheral completion and Sound request synchronization still take place.

The original native witness queues a real peer FTCSR read during a Master
SH-2 DMA transfer in both PLL modes. The compared runs match journals, active
owners, interrupt observations, clocks and the transferred word. A second
original requires an unsettled result when a real local SCI DMA is prepared.
An intentionally omitted DMA preparation guard fails that original witness.
Native and Wasm Clippy pass with warnings denied. The scoped PR source
rebuild matches the measured package bytes.

A separate continuous 1,600-field replay through field 16,460 matches all 40
checkpoints, including public SH-2 state and clocks, full WRAM, canonical Sound
bytes, and rolling PCM and pixel digests. Unpaced throughput changes from
49.670 to 50.259 fields/s (+1.19%), with 34 of 40 windows faster. The measured
producer intervals at fields 14,918 and 15,969 change from 120.6 to 119.2 ms and
from 117.5 to 116.8 ms.

The standard candidate passes the original Chrome SH-2 DMAC, DMA startup,
SH-2 pipeline and video transaction checks. The normal production player uses
Sound and Video Workers and AudioWorklet. Each fresh Chrome 157.0.8103.79 run
warms up through field 12,900 and measures six twelve-second intervals.
Both orders share 3,956 fields and all 157 inputs at their requested
presentation fields. Every field is drawn. Browser errors and audio queue
drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Common fields, fields/s | 54.910 to 55.154 | 54.883 to 55.164 |
| Four matched slow ranges, fields/s | 34.387 to 35.243 | 34.452 to 35.317 |
| Common fields p95, ms | 35.2 to 34.6 | 35.1 to 34.6 |
| Common fields p99, ms | 49.5 to 48.5 | 49.5 to 48.5 |
| Common fields maximum, ms | 116.2 to 114.8 | 119.0 to 116.6 |
| Common fields above 100 ms | 9 to 3 | 10 to 3 |
| Worklet underflow output sample frames | 261,231 to 247,089 | 262,736 to 246,383 |

Matched throughput rises 0.45% and 0.51%. Worklet shortages fall 5.41% and
6.22%. Sustained nominal 60 fields/s and continuous audio remain open.

Baseline Wasm SHA-256 is
`033b64e541da01ce62521ec0040299493b538ebfb84f1237678a64361679b866`.
Candidate Wasm SHA-256 is
`f9fc6c9b269b8e6fdc67b4c474f08162565d44a500ca380d92b9998f0b71a85f`.
Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127 produce identical binding
bytes for both packages.

Related to #138 and #17. Private media and raw captures stay local.

## Issue prepared CD word reads through the physical journal (2026-11-22)

Prepared SH-2 loads for aligned CD words can issue their physical beat directly
through the same bus journal used by ordinary scheduled accesses. The load
still retains its MA timing and checks the live bus width. Arbitration, sampled
data, little-endian conversion and user-break observation use the existing
clocked paths. FIFO reads advance at physical completion and a CR4 read
releases the response latch there.

The original CPU fixture compares the direct path against both an ordinary
instruction replay and the previous prepared-load path. The same fixture exercises the retained longword FIFO path. The candidate
passes the Chrome `cdCopy`, `cdRuntime`, `abusTiming` and `sh2Load` originals.

A continuous 240-field comparison through field 16,420 has six matched
checkpoints. Both builds agree on public SH-2 state and clocks, all work RAM,
canonical Sound bytes and rolling PCM and pixel digests. Unpaced throughput
changes from 43.516 to 43.858 fields/s. Five of six windows improve. The
37-field CD-intensive interval takes 1,914.6 ms on the baseline and 1,894.3 ms
with the candidate. Normal playback is measured separately.

A broader unpaced replay through field 16,860 matches all 3,200 fields
at 80 CPU, clock, full WRAM, Sound, PCM and pixel checkpoints. Its pooled
throughput changes from 52.506 to 52.248 fields/s (−0.49%). The same
37-field CD interval changes from 1,881.2 to 1,884.7 ms in this run.

Chrome 157.0.8103.79 runs the normal Web player with both Workers and
AudioWorklet. Each fresh run warms through field 12,900 and measures six
twelve-second intervals of Machi Disc 1. The four runs share 3,894 fields
and 157 input events at the requested presentation fields. Every field is
drawn. Browser errors and audio queue drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Common fields, fields/s | 54.877 to 54.964 | 54.032 to 54.452 |
| Four matched slow ranges, fields/s | 34.674 to 34.907 | 32.194 to 33.657 |
| Common fields p95, ms | 35.5 to 35.5 | 38.3 to 37.1 |
| Common fields p99, ms | 49.9 to 48.9 | 53.9 to 53.2 |
| Common fields maximum, ms | 115.1 to 113.7 | 120.5 to 121.5 |
| Common fields above 100 ms | 3 to 3 | 3 to 2 |
| Worklet underflow output sample frames | 258,927 to 253,776 | 307,792 to 283,150 |

Matched throughput rises 0.16% and 0.78%. Total audio shortages fall 1.99%
and 8.01%. The third twelve-second interval has more shortages in both
orders. Sustained nominal gameplay and continuous audio remain open.

Baseline Wasm SHA-256 is
`f9fc6c9b269b8e6fdc67b4c474f08162565d44a500ca380d92b9998f0b71a85f`.
Candidate Wasm SHA-256 is
`1a371f6c4c4b3c0ffeeb6947f25432824486f91323fee3b1df54fd89f1d24bcd`.
Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen 127 produce identical
JavaScript binding bytes for both packages.

Related to #138 and #17. Private media and raw captures stay local.

## Plan CD response words after an accepted WRAM write (2026-11-22)

The cached Master can plan a nonconsuming CR2 or CR3 word behind the final
physical beat of its already accepted WRAM write. The planned read starts at
the later of its normal MA boundary and the existing grant's end. The WRAM
beat completes on the real arbiter. The cached span keeps the original
peer, interrupt, CD, Sound, refresh and raster deadlines. The planner can
retire the one following WRAM word store in the same span. It publishes
the response read's BSC and A-bus protocol state before the normal store
acceptance. CR4 still releases the response latch at physical completion.

Original native tests exercise both PLL settings and the actual selected
paths, including a CD response while the Master owns the final WRAM phase.
The literal single-instruction comparison checks CPU and readiness state,
clocks, WRAM, active physical/internal transfers, buffered contents, and
BSC/A-bus protocol. All 60 tests in the cached-execution group pass. Native
all-target/all-feature and Wasm all-feature Clippy pass with warnings denied.
The standard browser fixtures `cdRuntime`, `cdReports`, `abusTiming`,
`sh2Store`, and `refreshArbitration` pass.

The standard Chrome build uses Rust 1.100.0, wasm-bindgen 0.2.129 and Binaryen
127. Stock Wasm SHA-256 is
`1a371f6c4c4b3c0ffeeb6947f25432824486f91323fee3b1df54fd89f1d24bcd`.
Candidate Wasm SHA-256 is
`97da6c95937afe5368538de4960c373fb5e07289d86945bf84799ff17ca3ec75`.
The browser binding and Worker files match stock.

An exact local Chrome comparison on the authorized game and one controller
timeline matches all 520 fields in thirteen checkpoints. It compares both
SH-2 states and clocks, SHA-256 for all WRAM, rolling video and PCM digests,
and the full canonical Sound snapshot size and checksum. Unpaced diagnostic
throughput is **45.9084 → 46.3037 fields/s (+0.86%)**, with nine of thirteen
windows improving. The dense CD interval (37 fields) takes
**1883.6 → 1849.4 ms**. A second correctness-only fixed-field run matches a
frozen exact stock reference in all 80 checkpoints over 3,200 fields, including
the three acute DMA fields, dense CD interval and subsequent story. The first
59 of those stock checkpoints were also reproduced independently from the
same stock package. These diagnostic intervals use the standard Sound and
Video Workers and drain generated PCM directly.

Chrome 157.0.8103.79 runs the normal Web player with its Sound and Video
Workers and AudioWorklet. Each fresh run warms through field 12,900, then
measures six twelve-second intervals of Machi Disc 1. The four runs share
3,966 compared fields and all 157 controller inputs at their requested
presentation fields. Every field is drawn. Runtime errors and Worklet queue
drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Overall playback, fields/s | 55.267 to 55.499 | 55.014 to 55.347 |
| Common fields, fields/s | 55.242 to 55.451 | 55.030 to 55.319 |
| Four matched slow ranges, fields/s | 35.372 to 36.305 | 34.741 to 35.751 |
| Common fields p95, ms | 34.7 to 34.2 | 35.6 to 34.7 |
| Common fields p99, ms | 47.0 to 46.0 | 48.5 to 47.0 |
| Common fields maximum, ms | 111.9 to 113.8 | 115.6 to 115.2 |
| Common fields above 100 ms | 2 to 2 | 3 to 3 |
| Worklet underflow output sample frames | 241,872 to 229,938 | 253,745 to 237,423 |

Matched throughput rises 0.38% and 0.52%. Audio shortages fall 4.93%
and 6.43%. Shortages increase in the third twelve-second interval in
both orders. The candidate still lacks 5.21–5.38 seconds of audio sample
frames at 44.1 kHz over each 72-second run. Sustained nominal gameplay
and continuous audio remain open.

Related to #138 and #17. Private media and raw captures stay local.

## Continue 16-byte SH-2 DMA units from physical completion (2026-11-22)

The scoped path retains the already sampled halves of aligned 32-bit Work
RAM reads inside a 16-byte dual-address SH-2 DMA unit. A pending physical
read is revalidated against the selected channel and live bus width. Each
real phase still uses the ordinary arbiter and external observation. The
fourth logical read can request the first eligible VDP2 buffered store. The
next store is requested after actual internal write acceptance. The final
write acceptance uses the existing channel completion, interrupt, request
acknowledgement and cycle-steal state. Other modes use the ordinary replay.

The native differential checks two PLLs and compares active and internal
transfers, journals, channel state, clocks and video memory at every tick.
It exercises the split reads, read-to-write transition and both complete
16-byte units. Three separate DME withdrawal points preserve the literal
results. The 22 board DMA regressions and three OnChip DMA regressions pass.

The standard Chrome packages use Rust 1.100.0, wasm-bindgen 0.2.129 and
Binaryen 127. Baseline Wasm SHA-256 is
`97da6c95937afe5368538de4960c373fb5e07289d86945bf84799ff17ca3ec75`.
Candidate Wasm SHA-256 is
`1072c0107e01a086435ec4e418eaeeb74a62a7809cfcd96fac9c8cdc745931b8`.
JavaScript bindings and playback Workers match.

A local fixed-field replay of Machi Disc 1 matches 520 fields at 13
checkpoints. The checkpoints compare the public state of both SH-2s,
clocks, the SHA-256 of all WRAM, rolling PCM and pixels, and canonical
Sound checksum and size. Video transport counts and bytes also match
in each checked window. Unpaced throughput improves from 46.306 to
46.599 fields/s (+0.63%), with 11 of 13 windows faster. The long field with
no CD phase changes from 114.8 to 104.9 ms, four adjacent late DMA fields
change from 352.3 to 339.5 ms in total, and the 37-field CD/DMA interval
changes from 1853.4 to 1828.1 ms. These results measure the fixed-field
runner with both playback Workers and direct PCM draining.

A separate correctness replay matches the same stock package in all 80
checkpoints over 3,200 fields. The candidate passes the Chrome `dmacBus`,
`sh2BusPipeline`, `videoTransactions` and `refreshArbitration` originals.
Native all-target/all-feature and Wasm all-feature Clippy pass with warnings
denied.

Chrome 157.0.8103.79 runs the ordinary Web player with both playback Workers
and AudioWorklet. Each independent run warms through field 12,900, then
plays six twelve-second intervals. The four runs share 3,992 fields and all
157 controller inputs at the requested presentation fields. Every field is
drawn. Runtime errors and audio queue drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Overall playback, fields/s | 55.460 to 55.528 | 55.379 to 55.489 |
| Common fields, fields/s | 55.452 to 55.525 | 55.383 to 55.473 |
| Four matched slow ranges, fields/s | 36.079 to 36.404 | 35.859 to 35.951 |
| Common fields p95, ms | 34.0 to 34.1 | 34.6 to 34.1 |
| Common fields p99, ms | 46.5 to 46.3 | 46.7 to 46.3 |
| Common fields maximum, ms | 113.9 to 103.9 | 114.3 to 102.9 |
| Common fields above 100 ms | 2 to 2 | 3 to 2 |
| Worklet underflow output sample frames | 231,760 to 227,536 | 235,600 to 230,608 |

Matched throughput rises 0.13% and 0.16%, and total audio sample shortages
fall 1.82% and 2.12%. The third interval in the forward order and fourth
interval in the reverse order have more shortages. The earlier video-error
range changes by −0.37% and +2.01%, respectively. About 5.16–5.23 seconds
of 44.1 kHz samples are still missing during each candidate run. Sustained
nominal gameplay and continuous audio remain open.

Related to #138 and #17. Private media and raw captures stay local.

## Keep paced catch-up within the AudioWorklet queue (2026-11-22)

The player can retain up to sixteen fields of catch-up after sustained
slow frames. A single long host pause starts a new pacing phase. Each
AudioWorklet acknowledgement reports the number of PCM frames in its ring.
The player reserves space for sent packets until they are acknowledged.
When a packet cannot fit, the Worklet reports available space before the
player sends it and releases its presentation credit. The ring holds
8,192 stereo sample frames and the playback Worker retains at most two
pending fields. Pausing or suspending audio releases blocked playback.

The browser package uses the same Wasm and bindings as the base revision.
Only the five Web player files differ. The original Chrome
`scspCpuMemory`, `scspPcm` and `videoTransactions` groups pass. The
local JavaScript tests exercise both stereo channels, an unacknowledged
packet, exact FIFO recovery after a full ring, presentation credit, and
pause and suspend recovery. A separate Chrome fixture with controls applied
at fixed guest fields produces identical SHA-256 digests over 40 fields
of stereo PCM and packet lengths.

Chrome 157.0.8103.79 runs the ordinary Web player with its Sound and
Video Workers and AudioWorklet. Each run warms through field 12,900
and measures six twelve-second intervals of Machi Disc 1. The runs
match 3,984 fields in the forward order and 3,994 in the reverse,
with all 157 controller events reaching their requested presentation
fields. Every emulated field is drawn. Runtime errors and audio queue
drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Overall playback, fields/s | 55.279 to 55.763 | 55.405 to 55.498 |
| Matched playback, fields/s | 55.272 to 55.730 | 55.416 to 55.489 |
| Four matched slow ranges, change | +1.67% | −1.52% |
| Matched field gap p99, ms | 47.7 to 46.4 | 47.1 to 47.8 |
| Matched field gap maximum, ms | 104.4 to 103.6 | 103.7 to 104.7 |
| Worklet underflow output sample frames | 241,713 to 215,919 | 232,687 to 230,127 |

The two playback orders reduce the missing audio by 10.67% and 1.10%.
Field gaps and individual intervals vary between runs. The candidate
still lacks 4.90–5.22 seconds of sound at 44.1 kHz per 72 seconds.
Sustained nominal gameplay and continuous audio remain open.

Related to #138 and #17. Private media and raw captures stay local.


## Adjust SH-2 DMA read code generation in Wasm (2026-11-23)

Rust emits `advance_dmac_block_read` as a separate function for the Wasm
target. The helper no longer appears as a separate named function after
Binaryen optimizes the module. The verified named build and release package
have identical bytes after removing custom sections. DMA admission, physical
reads and write acceptance retain the same ordering and guest clocks.

With the Sound and Video Workers active, an unpaced Machi Disc 1 comparison
matches 80 checkpoints over 3,200 fields. Each field contributes to the PCM and
pixel digests. Every checkpoint compares both CPUs, clocks, WRAM, and canonical
Sound transport bytes. The diagnostic throughput is 52.439 to 52.745 fields/s.
The 37-field CD-intensive interval takes 1,858.6 to 1,846.0 ms. A separate
profile-guided build using the three DMA functions as its training input did
not improve overall throughput and was held.

Chrome 157.0.8103.79 runs the ordinary paced player with the Sound and Video
Workers and AudioWorklet. Each arm warms through field 12,900 and measures six
12-second intervals. The comparisons match 4,006 fields in forward order and
4,011 in reverse order. All 157 controller events match their requested
presentation fields in both orders. Every emulated field is drawn. Runtime
errors and audio queue drops are zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Overall playback, fields/s | 55.546 to 55.770 | 55.668 to 55.721 |
| Matched playback, fields/s | 55.572 to 55.750 | 55.649 to 55.712 |
| Four matched slow ranges, change | +1.68% | +0.27% |
| Matched field gap p99, ms | 47.4 to 46.5 | 46.6 to 46.1 |
| Matched field gap maximum, ms | 104.8 to 103.3 | 104.8 to 106.3 |
| Worklet underflow output frames | 226,830 to 215,919 | 220,911 to 218,351 |

The audio shortages decrease by about 0.25 s and 0.06 s per 72 s. The forward
median queue delay for an admitted PCM packet is approximately 166 ms on both
packages. The game still has audible shortages and remains below nominal
real-time playback.

Formatting, 42 selected native DMA tests, and 24 Sound rendezvous tests pass.
The standard Wasm has SHA-256
`f979281be5937c6499cc7c69acdd67d81575d182ec8f90b9ab39bd409b68aa57`.
The Chrome `dmacBus`, `dmaStartup`, `cdStream`, and `videoTransactions` original
groups pass with that Wasm. Private media and raw captures stay local.

Related to #138 and #17. Sustained real-time gameplay, continuous audio, and
broader hardware conformance remain open.



## Aggregate BSC timing for private SH-2 cache refills (2026-11-23)

The cached executor stages a 16-byte WRAM refill inside an already admitted
observer window. The BSC planner uses the existing first-beat operation to
establish turnaround and row state, then calculates the duration of the
remaining beats together. Ordinary memory retains the configured wait and CS0
nibble cycles. SDRAM retains the burst length, active row and final precharge.
The literal planner handles held bus phases, refresh recovery, DRAM and
pseudo-static RAM.

An unpaced comparison in Chrome 157.0.8103.79 matches 80 checkpoints across
3,200 fields of Machi Disc 1. Both CPUs, guest clocks, WRAM, canonical Sound and
renderer transport match. Every field contributes to matching PCM and pixel
digests. Throughput rises from 51.361 to 51.740 fields/s across the comparison,
with gains in 64 of 80 windows. The CD-intensive interval takes 1,882.7 to
1,874.5 ms. The four late fields dominated by DMA take 342.7 to 347.1 ms.

The ordinary Chrome player uses the Sound and Video Workers and AudioWorklet.
Each arm warms through field 12,900 and measures six 12-second windows. All
four arms draw every emulated field, apply all 157 controller events and
report zero runtime errors and audio queue drops. Both orders share 4,011
matched presentation fields.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Overall playback, fields/s | 55.737 to 55.890 | 55.668 to 55.751 |
| Matched playback, fields/s | 55.741 to 55.869 | 55.657 to 55.744 |
| Four matched slow ranges, change | +1.52% | +0.50% |
| Worklet underflow output frames | 216,431 to 209,391 | 220,911 to 216,431 |
| Worklet underflow duration, seconds | 4.91 to 4.75 | 5.01 to 4.91 |

The 22 native BSC tests cover ordinary and SDRAM refill timings, all four
longword positions, earlier reads and idle states, open rows, precharge,
refresh recovery and held bus phases. The standard Wasm has SHA-256
`496127abe365a6ed58d2ebd28bae34c880c516a631146cfbe28b9badb40e603e`.
The Chrome `refreshArbitration`, `sh2Fetch`, `sh2BusPipeline` and
`abusTiming` original groups pass against that artifact.

Related to #138 and #17. Sustained real-time gameplay, continuous audio and
broader hardware conformance remain open.


## Avoid repeating VDP1 phase checks for a single clock (2026-11-23)

Every retained VDP1 draw or erase phase has a positive deadline. The single-clock
path uses that fact to advance one clock. Longer intervals still consult the
next deadline, including the final forced-stop edge. The private phase advance
checks the interval in debug builds and reuses the texture and table checks for
VRAM arbitration. The underlying texture, pixel and erase operations still run
at their existing times.

In Chrome 158.0.8127.36, an unpaced comparison covers the same 3,200 fields of
Machi Disc 1 across 80 windows. Both CPUs, guest clocks, WRAM, canonical Sound
and video transport match at every checkpoint. All fields contribute to the
matching PCM and pixel digests. Throughput rises from 52.353 to 52.889 fields/s,
and 76 of 80 windows improve. The CD-intensive 37 fields take 1,861.3 to
1,819.6 ms. The four late fields dominated by DMA take 341.8 to 336.8 ms.

The ordinary Chrome player runs with the Sound and Video Workers and a real
AudioWorklet at 44.1 kHz. Each arm warms through field 12,900 and measures six
12-second windows. All four arms draw every emulated field, apply all 157
controller events and report zero runtime errors and audio queue drops. The
matched results use 4,004 common presentation fields across both orders.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Overall playback, fields/s | 55.600 to 55.792 | 55.528 to 55.806 |
| Matched playback, fields/s | 55.591 to 55.781 | 55.555 to 55.793 |
| Matched p95 field time, ms | 34.4 to 33.6 | 34.4 to 33.4 |
| Matched p99 field time, ms | 47.2 to 45.9 | 47.4 to 46.3 |
| Four matched slow ranges, change | +1.75% | +2.82% |
| Worklet underflow output frames | 225,135 to 214,030 | 227,470 to 213,615 |
| Worklet underflow duration, seconds | 5.11 to 4.85 | 5.16 to 4.84 |

All 52 native VDP1-related tests pass. The standard Wasm has SHA-256
`57764c339d8f537805b8bb4d4b4967e3db4d11f066505bf303c33671cfb97fbc`.
The Chrome `videoTransactions`, `spriteShrink`, `dmaStartup` and `dmacBus`
original groups pass against that artifact. Private media and raw captures stay
local.

Related to #138 and #17. Sustained real-time gameplay, continuous audio and
broader hardware conformance remain open.


## Reuse the selected SCU interrupt output (2026-11-23)

The SCU stores the selected interrupt level and vector and updates them when
IMS or IST changes. The same factor ordering applies across the internal and
A-bus banks. Signal acknowledgement and DMA triggers still execute at their
existing edges. External vector acquisition still selects from the live status
for the accepted level.

An unpaced Machi Disc 1 comparison in Chrome 158.0.8127.36 matches all 3,200
fields and 80 checkpoints. Both SH-2s and their caches, clocks, WRAM,
renderer transport and canonical Sound state match. Every field contributes to
matching PCM and pixel digests. Diagnostic throughput increases from 52.215
to 52.978 fields/s, with gains in 76 of 80 windows. The 37 CD-intensive fields
take 1,826.9 to 1,787.8 ms. The final four DMA-intensive fields take 337.7 to
319.4 ms.

The ordinary Chrome player runs with the Sound and Video Workers and a real
44.1 kHz AudioWorklet. Each arm warms through field 12,900 and measures six
12-second windows. All four arms draw every emulated field, apply all 157
controller events at their requested presentation fields and report zero
runtime errors and audio queue drops. The matched comparisons use 4,000
common fields across both orders.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Overall playback, fields/s | 55.490 to 55.918 | 55.792 to 56.013 |
| Matched playback, fields/s | 55.503 to 55.891 | 55.762 to 55.991 |
| Matched p95 field gap, ms | 35.2 to 32.8 | 33.7 to 32.7 |
| Matched p99 field gap, ms | 47.9 to 45.8 | 46.3 to 44.9 |
| Four matched slow ranges, change | +4.19% | +2.31% |
| Worklet underflow output frames | 230,383 to 207,471 | 215,023 to 202,095 |
| Worklet underflow duration, seconds | 5.22 to 4.70 | 4.88 to 4.58 |

All 88 SCU-related native tests pass, including the exhaustive priority test
across both banks. The Chrome `interruptEntry`, `dmaStartup`, `cdStream` and
`dmacBus` originals pass with the standard Wasm SHA-256
`c3cc1ed49e2f33f606fef5c6543c30f6575cb67c04409c91bf93121dccaeec0f`.
The JavaScript binding bytes match the baseline. Private media and raw
captures stay local.

Related to #138 and #17. Sustained real-time gameplay, continuous audio and
broader hardware conformance remain open.


## Keep resident SH-2 multiply-accumulate execution in the startup burst (2026-11-23)

A bounded cached burst can retire resident CLRMAC, STS MACH, STS MACL and
MAC.L directly. It checks the actual instruction fetch, operands, interlocks
and retirement deadline before publishing each instruction. The Wasm build
keeps this loop out of the shared dispatcher. The path uses the existing
cache replacement, interrupt admission and Sound timing rules.

The ordinary Chrome 158.0.8127.36 player starts with a locally supplied Custom
BIOS and no disc. Both orders use the same 14 stamped controller inputs to
confirm the clock menu and show the startup animation. Every field is drawn
and the 44.1 kHz AudioWorklet reports zero queue drops. The same rendered
output signatures and zero runtime errors are observed through field 900.

| Custom BIOS measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Animation fields 601–720, fields/s | 28.049 to 29.800 | 28.414 to 30.008 |
| Animation p95 field gap, ms | 40.3 to 37.5 | 39.9 to 37.3 |
| Worklet underflow after confirmation through field 720, seconds | 4.165 to 3.807 | 4.097 to 3.720 |

The unpaced Chrome replay covers 720 startup fields at 18 checkpoints and
3,200 Machi Disc 1 fields at 80 checkpoints. The exposed SH-2 states,
clocks, WRAM, renderer transport, and complete Sound snapshots match at
those checkpoints. Rolling PCM and pixel hashes cover every measured
field. Startup throughput rises from 40.818 to 41.611 fields/s. Game
throughput changes from 51.730 to 51.693 fields/s.

In ordinary Machi Disc 1 playback, both orders warm through field 12,900 and
measure six 12-second windows with both Workers and the Worklet active. All
157 controller events land at their requested fields. All fields are drawn
with zero errors or audio queue drops. There are 3,965 common measured fields.

| Game measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Overall playback, fields/s | 54.988 to 55.944 | 55.933 to 55.931 |
| Matched playback, fields/s | 55.012 to 55.881 | 55.868 to 55.881 |
| Matched p99 field gap, ms | 49.1 to 45.6 | 45.3 to 45.5 |
| Worklet underflow, seconds | 5.800 to 4.676 | 4.696 to 4.678 |

All 27 targeted native multiplier tests and the original Chrome
`sh2Multiplier`, `sh2BusPipeline`, `sh2Load` and `interruptEntry`
groups pass. Native and Wasm Clippy pass with warnings denied. The standard
Wasm SHA-256 is
`42e6df52489703592af468218150d4beb3fb396ae663cb9eff55045726e8a1ac`.
The JavaScript binding bytes match the baseline. Private media and raw
captures stay local.

Related to #138 and #17. The startup and game still fall short of real-time
playback with continuous audio. Broader hardware conformance remains open.


## Schedule bus completions on the main clock (2026-11-23)

Granted internal and shared bus phases and CPU-local pipeline waits retain
their completion timestamps on the main clock. At each boundary the board
still completes CPU-local waits, internal phases, and the shared phase in
the established order. A retained Sound RAM phase retries on the next
main clock if the memory result is pending. The private Slave transaction
translates its deadlines along with the existing replay timestamps.

Native validation covers 205 bus transaction tests and 11 private-poll
tests, including a real peripheral transfer across main-clock wrap and
a pending CPU-local wait restored at a later clock. Formatting, native
all-target/all-feature Clippy, Wasm all-feature Clippy, and the standard
build pass. The package is byte-identical to the measured candidate.
The original Chrome groups `busTransactions`, `sh2BusPipeline`,
`dmacBus`, and `refreshArbitration` pass.

Fixed-work Chrome 158.0.8127.36 replays match 3,200 game fields at 80
checkpoints and 720 firmware fields at 18 checkpoints. Both CPU states,
hardware clocks, WRAM, renderer transport, and full Sound state match.
Every measured field contributes to equal pixel and PCM digests. The
game diagnostic rises from 53.319 to 53.625 fields/s. The CD-intensive
37-field interval takes 1,804.6 to 1,784.9 ms. In the firmware diagnostic,
fields 601–720 take 4,302.7 to 4,191.8 ms.

The ordinary player keeps the Sound and Video Workers and the 44.1 kHz
AudioWorklet active. The game pairs compare six twelve-second intervals
after field 12,900. All 157 input events reach their requested fields,
4,027 measured fields are common, and every field is drawn. The custom
BIOS pairs run without a mounted disc, with 14 matched inputs and
matching video signatures through field 900. There are no runtime
errors or audio queue drops.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Game overall playback, fields/s | 55.946 to 56.029 | 55.863 to 56.002 |
| Game matched field gap p99, ms | 45.6 to 44.9 | 45.8 to 44.9 |
| Game audio shortage per 72 s, seconds | 4.673 to 4.571 | 4.774 to 4.612 |
| BIOS animation fields 601–720, fields/s | 30.062 to 30.643 | 30.060 to 30.654 |
| BIOS audio shortage after clock confirmation through field 720, seconds | 3.715 to 3.535 | 3.701 to 3.528 |

The reverse game pair's maximum matched field gap rises from 97.3 to
97.5 ms. The standard Wasm SHA-256 is
`4c99513a3d7e3f0dac52e990db593f7663da16af50d964a0d3029566e6cae46c`.
The JavaScript bindings match the baseline. Nominal real-time playback,
continuous audio and broader hardware conformance remain open.

Related to #138 and #17. Private media and raw captures stay local.


## Reuse cache planning storage for solo SH-2 execution (2026-11-23)

Cached master bursts stage physical bus operations and cache-line versions
until a CPU prefix can retire. Bursts reuse both backing allocations while
the Slave SH-2 is disabled. Discarded attempts clear their staged operations.
A successful prefix publishes its cache versions in order and resets the
lookup heads. The existing dual-CPU path retains its per-burst storage.

Fixed-work Chrome 158.0.8127.36 replays agree at every measured field and
checkpoint, covering 3,200 game fields at 80 checkpoints and 720 firmware
fields at 18 checkpoints. Both SH-2 states, clocks, WRAM, renderer transport,
full Sound state, pixels, and PCM agree. Game throughput is 53.536 to
53.713 fields/s. The CD-intensive 37-field interval takes 1,783.8 to
1,785.4 ms. The following four-field DMA interval takes 320.2 to 323.4 ms.

Fresh ordinary-player runs in both orders use the Sound and Video Workers
and the 44.1 kHz AudioWorklet. Each game pair measures six twelve-second
intervals after field 12,900. All 157 input events reach their scheduled
fields, 4,028 measured fields are common, and every field is drawn. The
custom BIOS runs use no disc, match 14 inputs and render matching video
signatures through field 900. There are zero runtime errors or queue drops.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Game overall playback, fields/s | 55.875 to 56.056 | 56.015 to 56.086 |
| Game matched field gap p95, ms | 32.7 to 32.6 | 32.5 to 32.3 |
| Game matched field gap p99, ms | 46.3 to 44.8 | 45.3 to 44.5 |
| Game audio shortage per 72 s, seconds | 4.774 to 4.545 | 4.591 to 4.496 |
| BIOS animation fields 601–720, fields/s | 30.245 to 31.005 | 30.325 to 31.045 |
| BIOS audio shortage after clock confirmation through field 720, seconds | 3.665 to 3.459 | 3.628 to 3.479 |

Matched throughput in the four slow game intervals improves 1.82% and
0.80%. Their p99 field gap increases from 84.8 to 85.3 ms in reverse order.
The original Chrome `sh2Fetch`, `sh2Load`, `sh2BusPipeline`, and
`refreshArbitration` groups pass. Native coverage includes 73 cached/scheduling
tests and five cache-shadow tests, including repeated publication and discard
with the same storage.

The standard Wasm SHA-256 is
`488b9e8f3d7236853f24b82a998c3d8830377221de9bab5df007ea9d2096b45d`.
The JavaScript bindings match the baseline. Sustained real-time playback,
continuous audio, and broader hardware conformance remain open.

Related to #138 and #17. Private media and raw captures stay local.


## Retire settled DIVU reads within cached SH-2 bursts (2026-11-24)

Master-only cached bursts can include aligned longword reads from an
idle, enabled SH7604 division unit. Each read retains the internal bus
clocks. The first selected read consumes the stored write-to-read
instruction dependency, including its extra clock when the read immediately
follows the write. Rejected prefixes restore the staged dependency.
Division reads are excluded from persistent loop replay. Busy divisions
and accesses outside the admitted observer interval use ordinary scheduling.

Fixed-input Chrome 158.0.8127.36 runs match 720 firmware fields at 18
checkpoints and 3,200 game fields at 80 checkpoints. Both CPU states,
clocks, WRAM, full Sound state, renderer transport, pixels, and PCM match.
The game diagnostic improves from 53.469 to 53.673 fields/s. The
CD-intensive 37-field interval takes 1,802.7 to 1,786.7 ms. In the repeated
firmware diagnostic, fields 601–720 take 4,191.1 to 4,040.1 ms.

The ordinary player uses the Sound and Video Workers and 44.1 kHz
AudioWorklet. The game compares six twelve-second intervals after field
12,900. All 157 inputs land at the requested fields, 4,030 measured fields
are common, and every field is drawn. The custom BIOS pairs with no disc
match all 14 inputs and render the same signatures through field 900.
There are zero runtime errors or audio queue drops.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Game overall playback, fields/s | 56.070 to 56.073 | 55.891 to 56.058 |
| Game matched field gap p95, ms | 32.9 to 32.7 | 33.5 to 32.6 |
| Game matched field gap p99, ms | 45.0 to 44.8 | 45.8 to 45.3 |
| Game audio shortage per 72 s, seconds | 4.533 to 4.524 | 4.725 to 4.550 |
| BIOS animation fields 601–720, fields/s | 30.863 to 31.889 | 31.055 to 31.998 |
| BIOS audio shortage after clock confirmation through field 720, seconds | 3.500 to 3.315 | 3.430 to 3.241 |

The former VDP1 fault interval is 0.96% slower in forward order and
1.53% faster in reverse order. The forward maximum matched field gap
increases by 2.3 ms. Native validation includes 62 cached scheduler tests
and four DIVU tests. All 32 shared Chrome regression groups and the
original `sh2Load`, `sh2BusPipeline`, and `interruptEntry` groups pass.
Both native and Wasm Clippy pass with warnings denied.

The exact standard Wasm SHA-256 is
`3636c34ff6af3e87ccd9cce03e19a771785eb341a9f2024f6109733bfd40c6ce`.
The JavaScript bindings match the baseline. Sustained real-time playback,
continuous audio, and broader hardware conformance remain open.

Related to #138 and #17. Private media and raw captures stay local.


## Retire resident WRAM stores inside cached SH-2 bursts (2026-11-24)

Cached Master SH-2 bursts retire resident word and longword MOV stores to
WRAM through the existing prepared pipeline. The fast path covers direct
and predecrement addressing and longword displacement. Each store uses the
physical write queue and the staged cache versions before the selected
prefix publishes. A pending private Slave SH-2 poll retains the existing
observer deadline and uses the recorded store retirement clocks.

Fixed-work replays cover 3,200 game fields at 80 checkpoints and 720 BIOS
fields at 18 checkpoints. At those checkpoints, the exposed SH-2 states,
WRAM, clocks, renderer transport, and complete Sound snapshots agree.
Rolling hashes cover the pixels and PCM of every measured field.
Game diagnostic throughput is 53.054 to 52.890 fields/s in the full sample
and 53.640 to 53.862 fields/s in a separate 680-field sample. The same
CD-intensive 37 fields take 1,793.7 to 1,806.0 ms in the full run and
1,786.9 to 1,775.9 ms in the focused sample. The full run's last four
fields of that range take 324.1 to 319.9 ms. Fixed-work BIOS fields
601–720 take 4,054.8 to 3,962.8 ms.

Fresh ordinary-player runs in both orders use the Sound and Video Workers
and the 44.1 kHz AudioWorklet in Chrome 158.0.8127.36. Each game comparison
measures six twelve-second intervals after field 12,900. All 157 inputs
land at the scheduled fields, 4,018 measured fields are common, and every
field is drawn. The custom BIOS pairs use no disc, match 14 inputs, and draw
the same video signatures through field 900. All runs finish without
runtime errors or audio queue drops.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Game overall playback, fields/s | 55.724 to 56.097 | 55.862 to 55.876 |
| Game matched field gap p95, ms | 33.9 to 32.2 | 33.8 to 33.1 |
| Game matched field gap p99, ms | 46.6 to 44.3 | 46.0 to 46.2 |
| Game audio shortage per 72 s, seconds | 4.925 to 4.481 | 4.771 to 4.763 |
| Game audio shortage near the CD-intensive 37-field range, seconds | 0.933 to 0.845 | 0.926 to 0.885 |
| BIOS animation fields 601–720, fields/s | 31.831 to 32.870 | 31.890 to 32.535 |
| BIOS audio shortage after clock confirmation through field 720, seconds | 3.308 to 3.078 | 3.314 to 3.154 |

The CD-intensive audio figures use the AudioWorklet reports closest to
the requested boundary fields. Two of the six game intervals in each
order have larger shortages, and matched throughput across four slow
field ranges changes by +3.59% and −0.02%. The peak reverse BIOS animation
field gap increases from 36.8 to 37.7 ms. Continuous audio, nominal
real-time playback, and broader hardware conformance remain open.

Original native tests exercise all five forms across both NTSC PLLs with
a private peer and compare both caches directly. Eleven physical store
cases also pass. The original Chrome groups `sh2Store`, `sh2BusPipeline`,
`interruptEntry`, and `refreshArbitration` pass. Formatting and native and
Wasm Clippy with warnings denied pass. The review worktree reproduces
both measured Web assets byte for byte.

The standard Wasm SHA-256 is
`fd753320327cfd0992ee6f0227b787547f15474523b2784b9cdf1bd319377361`.
The JavaScript bindings match the baseline.

Related to #138 and #17. Private media and raw captures stay local.

## Keep Custom BIOS audio continuous during slow startup (2026-11-24)

After clock confirmation the normal browser player can generate PCM slower
than the audio device consumes it. Custom BIOS playback primes at least
2,400 sample frames, then the Worklet estimates the incoming sample rate
and uses queue depth to adjust playout. Its stereo overlap-add follows the
[waveform-similarity method](https://www.isca-archive.org/eurospeech_1993/roelands93_eurospeech.html).
Both channels use the same alignment. The audio can follow a slower
animation while retaining the pitch of the incoming waveform. The Worklet
still reports a shortage during a prolonged pause in delivery.

The normal Chrome 158 player ran 28 seconds per arm with a local BIOS and
no disc. Every generated field was drawn. The same 14 inputs reached their
requested fields, and decoded video signatures and guest stereo packet
hashes matched through field 900. Both orders reported zero PCM drops and
runtime errors. The Wasm and bindings match those from the startup chime
fix (#235).

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Animation fields 600–720, fields/s | 32.958 to 32.922 | 32.356 to 32.754 |
| Worklet audio shortage from fields 416–900, seconds | 4.375 to 0 | 4.610 to 0 |
| Worklet shortage throughout the capture, output frames | 238,535 to 512 | 254,407 to 1,152 |

The remaining shortages ended by field 130, before the first audible
input response. Queue depth and the current playout rate estimate a
median delay of 97–99 ms and a 95th percentile of about 112 ms during
fields 480–720. This is a queue-based estimate. Real-time emulation
throughput remains open.

The Worklet test feeds a 110 Hz stereo signal at nominal speed, slows its
producer to 32.5 fields/s, and restores nominal speed. It checks pitch,
stereo, sample shortages, mute, a stopped producer and playback after
reset. Existing direct playback and pacing tests also pass.

Related to #138 and #17. Private media and raw captures stay local.

## Issue resident SH-2 instructions during local DMA (2026-11-24)

An active on-chip DMA channel previously blocked the single-instruction
cached path. Per the [SH7604 hardware manual](https://antime.kapsi.fi/sega/files/sh7604.pdf)
(§§7.11, 9.2.4 and 9.3), the CPU can continue executing cache hits while
its DMA controller transfers data. Register instructions and prepared
branches can use the existing resident paths. The scheduler retains all
DMA phases, CPU deadlines and interrupt boundaries. Cache misses, loads,
stores and bulk batches retain their original admission rules.

In normal Chrome 158 with the local Custom BIOS and Disc 1, activating
the slave SH-2 and polling DMA completion produced six slow fields
(1150–1155). The same 14 inputs, sampled video signatures and all 1,185
source PCM packet hashes matched across both comparison orders. All
generated fields were drawn, with zero dropped PCM or runtime errors.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Mean time per field, fields 1150–1155, ms | 150.38 to 117.92 | 149.58 to 117.45 |
| Wall time from field 1 to field 1185, s | 27.729 to 27.456 | 27.425 to 27.182 |
| Worklet output frames missing from fields 900–1185 | 28,032 to 18,560 | 27,776 to 18,176 |

The slow interval contains silent guest PCM. It still exceeds the
16.7 ms field budget. At one-field checkpoints from 1147 through 1158,
both builds matched CPU registers and instruction counts, board clocks,
both WRAM hashes, canonical Sound snapshots, PCM and decoded video.
The native regression exercises both CPUs with active local DMA in
cycle-steal and burst modes. It compares every hardware boundary with
ordinary CPU replay and verifies both completed WRAM transfers.

The standard candidate Wasm SHA-256 is
`bcc947d56a48b026f9c093bb6b188f195ccd1fe3a6069850fc013d4c209efc3d`.
The JavaScript bindings and player assets matched the baseline.

Related to #138 and #17. Private media and raw captures stay local.


## Prepare resident SH-2 reads of active DMA control registers (2026-11-24)

A cached SH-2 instruction that reads CHCR0 or CHCR1 with an aligned
longword can prepare its instruction pipeline in advance. The existing
peripheral bus still samples the value at the real MA completion and
records whether the read saw the transfer-end flag. A pending internal
DMA request keeps its normal bus priority. Other memory operands retain
the existing guard.

Against #237, the regular Chrome 158 player with Custom BIOS and Disc 1
drew every generated field. In each order all 1,185 source PCM packet
hashes, sampled video signatures and 14 input stamps matched. There were
no dropped PCM frames or runtime errors, and both builds delivered audio
without a shortage from clock confirmation through field 900.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Mean time per field, fields 1150–1155, ms | 117.60 to 102.42 | 116.80 to 103.82 |
| Wall time from field 1 to field 1185, s | 27.122 to 26.829 | 26.933 to 26.839 |
| Worklet output frames missing from fields 900–1185 | 17,536 to 13,440 | 16,896 to 14,208 |

Every checkpoint from field 1147 through field 1158 matched both SH-2s,
board clocks, both WRAM hashes, canonical Sound, PCM, and decoded video.
The original native test polls each DMA channel during a real WRAM
transfer and compares the CPU and board against ordinary replay. The
guest verifies that its live read observes TE and permits the following
write to clear it. The transfer contents also match.

The standard candidate Wasm SHA-256 is
`96314b382bade2a8940f413ca1b9b3eb08f749b96e2aec6257a041eb8e485e07`.
The bindings and player assets match #237. The slow fields remain above
the 16.7 ms budget.

Related to #138 and #17. Private media and raw captures stay local.


## Complete buffered DMA words at real write acceptance (2026-11-24)

The on-chip DMA controller can finish an accepted 16-bit WRAM-to-VDP2
unit directly when its journal proves the source read and destination
write. The completion uses the same address, count, transfer-end,
request and interrupt updates as ordinary execution. The real write
buffer retains its publication deadline and all physical bus ownership.

The normal Chrome 158 player with Custom BIOS and Disc 1 drew every
generated field. Both comparison orders matched 14 input stamps,
1,185 source PCM hashes and sampled video signatures. Both had zero
runtime errors and dropped PCM. Audio shortages from clock confirmation
through field 900 were zero.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Mean time per field, fields 1150–1155, ms | 105.70 to 100.93 | 102.95 to 101.15 |
| Worklet output frames missing from fields 900–1185 | 14,848 to 13,440 | 13,952 to 12,928 |
| Wall time from field 1 to field 1185, s | 26.898 to 26.935 | 26.911 to 26.822 |

Twelve single-field checkpoints through the DMA transition matched
both CPUs, board clocks, both WRAM hashes, canonical Sound, PCM, video
and video transport. The native regression compares every hardware clock
through buffer acceptance and external publication in both PLL modes,
under cycle-steal and burst DMA.

The standard candidate Wasm SHA-256 is
`9c3137986fb2f4cb1289ca35b65bae53b799fc36e08c2008cbfb261e19dc4a3b`.
The JavaScript bindings and Web player assets match #238. The six slow
fields remain above 16.7 ms and measured overall boot duration varies.

Related to #138 and #17. Private media and raw captures stay local.

## Defer retained DMA writes behind an occupied buffer (2026-11-24)

A retained SH-2 DMA write already has its complete request and unit
proof. When an earlier write still owns the same buffer, reconsidering
the retained request can neither prepare another phase nor accept the
write. The allocator checks the existing proof and continues to the
other contenders. It can keep its settled result when no other local
DMA work changed the state. The real buffer drain and all later
arbitration run on their original deadlines.

A normal Chrome 158 player replayed Custom BIOS and Disc 1 with the
production Sound and Video workers and AudioWorklet. The local test
harness delivers the controller mask before producing the specified
guest field and records its application. Both comparison orders
matched 157 inputs, all 16,809 common source PCM packet hashes and the
sampled video signatures. Every field was drawn and delivery shortages
totaled zero from clock confirmation through field 900. There were zero
dropped PCM frames and runtime errors.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Mean time per field, fields 16270–16273, ms | 78.40 to 69.48 | 77.80 to 70.40 |
| Worklet output frames missing, fields 16150–16380 | 3,584 to 2,048 | 3,072 to 2,816 |
| Matched throughput, fields 16150–16380, fields/s | 46.897 to 47.418 | 47.115 to 46.897 |
| Full 12-second playback, fields/s | 54.577 to 54.916 | 54.744 to 54.580 |

The ordinary player's input delivery can arrive at different emulated
phases even when the presentation field numbers match. Two runs of the
same control build reproduced an earlier PCM and video difference
observed in the first comparison. The guest-field input harness
records identical applied inputs in the comparisons above.

The 200-field fixed replay matches 20 checkpoints including both
CPUs and board clocks, both WRAM hashes, canonical Sound, PCM, pixels
and video transport. The original native witness exercises a real
wait behind a buffered write and compares the journals, grants,
DMA registers and published VRAM at every clock. It also clears DME
while the retained write is pending. Existing Chrome DMA, bus
transaction and interrupt guests pass.

The standard Wasm SHA-256 is
`555f20495d8e0fa46404a85607136ba86a0d5c0ab66f1ce0e91ec4c2e2832113`.
The reproduced artifact and bindings match the measured build.
The worst fields remain above the real-time budget.

Related to #138 and #17. Private media and raw captures stay local.

## Keep lookahead available for BIOS audio (2026-11-24)

The Worklet needs two input grains to prepare a block of stereo audio.
When the queue is falling quickly, its immediate rate limit now responds
to the frames available beyond those two grains. This protects the
next block while the slower arrival-rate estimate catches up. The
Worklet still reports a shortage if input stops for long enough.

Chrome 158 replayed Custom BIOS with Disc 1 and the production Sound
and Video workers and AudioWorklet. Both comparison orders applied
the same 14 inputs at the specified guest fields. All 1,226 common
guest PCM packet hashes and sampled video signatures matched. Every
field was drawn, with zero dropped PCM frames and runtime errors.

| Worklet output frames missing | Forward order | Reverse order |
| --- | ---: | ---: |
| First 140 fields before audible input | 896 to 0 | 768 to 0 |
| Clock confirmation through field 900 | 0 to 0 | 0 to 0 |
| Field 900 through field 1185 | 14,592 to 9,216 | 14,208 to 9,856 |

The queue-based latency estimate during the animation changed from
118.7 to 118.3 ms for the median and 133.7 to 134.3 ms for the 95th
percentile in forward order. In reverse order the estimates changed
from 120.7 to 115.5 ms and 135.4 to 132.2 ms. The estimate uses queue
depth, the current stretch rate and the length of one output grain.

The regression feeds three consecutive PCM packets at 52 ms intervals.
The earlier Worklet produces a discontinuity on the original stereo
signal. The candidate plays every output frame continuously. Existing
pitch, mute, pause, bounded queue and stopped-producer tests pass.
Both browser arms used the same Wasm and bindings from #240.
Sustained real-time emulation and shorter post-logo stalls remain open.

Related to #138 and #17. Private media and raw captures stay local.

## Reuse cached planning storage with both SH-2s enabled

The cached executor reuses its existing shadow cache and bus-event vector
after initial opcode and operand admission, including when the second SH-2
is enabled. The accepted prefix publishes its cache versions and transfer
effects at the original boundaries. A rejected prefix clears its temporary
versions and events before returning the storage.

A Chrome 158.0.8127.36 fixed-work comparison rendered 640 consecutive game
fields. All 32 checkpoints agreed on both CPUs, clocks, all work RAM, the
complete Sound snapshot, renderer transport and rolling PCM and pixel
hashes. The initial prototype reduced mean processing time from 19.19 to
18.75 ms per field and improved 30 of 32 windows. The two slow subregions
improved from 31.88 to 31.02 ms and from 28.79 to 28.32 ms per field.

The final candidate was compared in both orders with ordinary playback,
the production Sound and Video workers, and the 44.1 kHz AudioWorklet.
Each comparison measured 13 seconds after field 16,150. The same 168
controller events reached their scheduled guest fields. All common PCM
packet hashes and sampled pixel signatures agreed through fields 16,815
and 16,811 respectively. Every field was drawn, with zero queue drops and
runtime errors.

| Measure | Forward order | Reverse order |
| --- | ---: | ---: |
| Presented fields per second | 50.84 to 51.37 | 50.53 to 50.92 |
| First slow subregion, ms per field | 30.35 to 30.07 | 30.92 to 30.53 |
| Second slow subregion, ms per field | 28.43 to 27.53 | 28.82 to 28.24 |
| Field gap p95, ms | 40.4 to 39.1 | 42.1 to 40.2 |
| Field gap p99, ms | 44.4 to 42.5 | 45.4 to 43.2 |
| Worklet output frames missing | 0 to 0 | 256 to 0 |

The ordinary Worklet still stretches audio during both slow subregions.
Sustained real-time emulation and normal-speed audio remain open.
Seventy-five native cached-execution tests, five cache-shadow tests, and
the original browser SH-2 fetch, load, bus pipeline and refresh arbitration
groups pass. The final production Wasm SHA-256 is
`276e2250cc06d3714ac6572c345d774312fa21736b242cd2f1686b2f2459a003`.

Related to #138 and #17. Private media and raw captures stay local.

## Relaxed-timing playback (2026-11-25)

With a Custom BIOS, the browser player ran the BIOS logo animation at 31–41
fields/s and the Machi opening movie at 22–28 fields/s. The AudioWorklet then
slowed playout to 0.45–0.6× (BIOS chime) or its 0.38× floor (movie), which is
heard as lower, unstable audio. Native recordings show that the core already
produces the startup chime at the same pitch as the reference core (spectral
peak ratio 1.000), so the audible problem was emulation speed, not synthesis.

A Chrome profile of the playback Worker during the movie attributed about 98%
of its time to the exact SH-2/bus scheduler. In that scene the master issued
about 42,000 ordinary single-instruction steps per field; 18,000 cached-batch
attempts per field were rejected because a master write to Sound RAM still
occupied the write buffer, and the slave spent the whole movie in an FTCSR
polling loop. Incremental exact-model changes could not close a 3–5× gap.

The player therefore uses a separate relaxed scheduler (`src/fast.rs`,
`Machine::set_fast_mode`). The exact scheduler remains the default for the
library, all hardware tests and debugger instruction steps.

- Each SH-2 runs `Cpu::step` against immediate functional memory for a
  128-reference-clock slice, accumulating instruction states and the existing
  BSC/A-bus/VRAM wait models (bounded per instruction). The devices then
  advance over the same interval. CPUs yield while an SCU DMA owns the bus,
  and a CPU also yields while its own burst DMAC block is active. A
  cycle-steal block returns the bus after each unit, so the CPU keeps
  executing, as in the exact scheduler and Mednafen. Each of its external
  accesses then pays Mednafen's per-access DMA penalty (23 clocks for 16-byte
  units outside High Work RAM, 19 otherwise) for the units it waits behind.
  The DMAC's own beats take the arbiter's timing without that penalty,
  posted-store accounting or a second VDP1 port charge. As in the exact
  scheduler, a CPU that accesses its on-chip peripherals during its own
  16-byte cycle-steal block waits until the block ends.
- External CPU stores are posted as in the exact scheduler's write buffer:
  acceptance costs one clock, and the next external access of that CPU waits
  for the beats to finish.
- Interrupts are sampled at slice starts and after the mask is lowered;
  external vectors are acquired from the SCU at entry.
- A short backward loop that returns to an identical register state without
  any write is idle until the next device update, so polling loops cost
  nothing until the polled state can change.
- Sound runs whole 68K instructions with immediate Sound RAM/SCSP access and
  executes SCSP slots in bulk up to the current tick, without RAM arbitration.
  It hands over from the cycle-level path at an instruction boundary.
- Board devices are stepped only at their own events; DMA beats complete at
  their bus edges while other devices catch up together. VDP1 advances by
  command boundaries rather than per-pixel edges. CPU stores (per 16-bit
  B-bus half) and DMA beats that held VDP1 VRAM or the framebuffer are
  charged as stall clocks at the next catch-up.
- VDP2 renders each line from live memory at scanout (`LineRendering` video
  command) instead of acquiring operands at every VRAM access slot, both in
  the video Worker and on the board.

Measured in the normal Chrome 158 player (Sound/Video Workers, AudioWorklet)
with a local Custom BIOS, Machi Disc 1 and the existing clock-screen input,
4-second windows from cold start through field 5,987:

| Scene | Before (main 4af2a21) | Relaxed playback |
| --- | --- | --- |
| BIOS logo animation | 31–41 fields/s, stretch 0.45–0.61 | 59.7–60.0 fields/s, stretch 1.0 |
| Chunsoft logo | 22–28 fields/s, stretch 0.38, underflows | 59.7–60.2 fields/s, stretch 1.0 |
| Opening movie | 22–28 fields/s, stretch 0.25–0.49, underflows | 59.7–60.0 fields/s, stretch 1.0 |
| All windows | — | 59.83 fields/s combined, p99 field gap 18.7–27.7 ms, zero underflow |

BIOS-only boot (no disc) reaches the system menu at 59.7–60.0 fields/s. The
final production Wasm SHA-256 is
`3727d23075ac02793cf591e68722b5f1ff8af94445510b5341afc34461d213a2`.

Native single-thread measurements on the same Apple M4 Max host use the
same input with video transport enabled and Sound on the board thread
(average fields/s over each scene):

| Scene | Exact scheduler | Relaxed playback | Speedup |
| --- | ---: | ---: | ---: |
| BIOS logo (fields 540–840) | 29.9 | 90.7 | 3.0× |
| Chunsoft logo (1500–1860) | 26.2 | 104.0 | 4.0× |
| Title (2700–3600) | 58.9 | 203.4 | 3.5× |
| Opening movie (3960–4500) | 23.8 | 99.5 | 4.2× |

The locally built Beetle Saturn reference (JIT disabled, full cache
emulation, software renderer) runs this disc at 205–300 fields/s natively,
including rendering.

Relaxed playback is not a conformance oracle: CPU accesses observe devices at
slice granularity, Sound RAM arbitration and VRAM slot timing are not modeled,
and guest-visible timing differs from the exact scheduler. The original
`tests/fast_playback.rs` guests still produce the exact scheduler's game
states, computed hardware-lab results and framebuffer. The startup chime
matches the reference core's spectrum. Independently of this change, both
schedulers omit the low sustained tone the reference core plays under the
Chunsoft logo, and `smpc_transactions::idle_commands_execute_without_fabricating_sf_in_original_firmware`
already fails on main 4af2a21.

Related to #138 and #17. Private media and raw captures stay local.

## Ordered WRAM versions (#422)

The [versioned WRAM experiment](versioned-wram.md) recovered parallel
work on disjoint writes and overlapping stores. A simpler byte-level
control achieved similar capacity. Occasional dependencies repeatedly
discarded predicted turns and starved audio in the player. Keep the
existing runtime and deployment. Related to #138 and #288.

## Adaptive SH-2 synchronization (#413)

The [hybrid experiment](hybrid-synchronization.md) tested conservative
register lookahead, optimistic load prediction and adaptive selection on
the 256-clock scheduler. Backoff reduced wasted work on coupled loops.
On mixed dual-CPU CRT playback at unity audio rate the hybrid delivered
27.0–27.5 fields/s with repeated audio underflows. Main delivered
59.9 fields/s and the #412 optimistic batches delivered 59.9–61.5.
The experiment was rejected. Its source and measurements live outside
the runtime. Related to #138 and #288.

## Ordered SH-2 value validation (#423)

[Value checks at each slave turn](sh2-value-validation.md) recovered
all 9,582,934 slave instructions in the identical-store benchmark.
Intermittent restoration more than doubled the time for the same
work versus stock. The normal deployment also lacks the isolation
needed by the mailbox. Reject the experiment and retain the existing
scheduler. Related to #138 and #288.

## Hot-block SH-2-to-Wasm experiment (#279)

The generated blocks improved a dense ALU guest by 59.1% in a same-binary
comparison. Paced Prism Courier playback presented 59.79–59.85 fields/s
per launch across the production baseline and both experiment settings,
with zero audio underflows. The experiment was rejected for
production adoption. See the [evaluation, correctness checks and reproduction steps](validation-issue-279.md).

## Sparse optimistic SH-2 commits (#421)

The [byte dependency experiment](optimistic-sparse.md) recovered 56,150
slave turns per fixed-work run on disjoint same-line addresses. The
original producer still had real read dependencies. On an intermittent
conflict workload the player fell from 69–70 to 19–20 fields/s with
audio underflows. The experiment remains outside the runtime.

## Bounded optimistic dual-SH-2 execution (#412)

The [optimistic execution experiment](optimistic-sh2.md) retired complete
slave slices on a Worker and discarded invalid predictions. Independent
loops gained uncapped capacity, but master stores repeatedly invalidated
the window and normal mixed Canvas and CRT playback showed no repeatable
gain. The prototype and measurements are archived outside the production
build. Related to #138 and #288.

## Retaining optimistic batches (#425)

The [retention experiment](sh2-result-retention.md) compares main and
the archived #412 Worker with a compact batch format, cancellation before
receive and revalidation across Sound and field returns. It reduced
traffic but still lost throughput on shared polling and needed an isolated
server. The candidate was rejected. Related to #138 and #288.

## Rejected slave SH-2 Worker projection

The [Issue #281 experiment](sh2-worker-experiment.md) evaluated parallel slave
register execution with a shared Wasm mailbox. In the normal player, the mixed
dual-CPU guest fell from 59.81 to 19.97 presented fields/s on desktop Chrome.
The findings, differential controls and reproduction patch are archived with
the report. Related to #138 and #17.

## Predicting and forwarding SH-2 loads (#424)

[The communication experiment](sh2-value-communication.md) recovered
changed-value commits on bidirectional WRAM polling and improved uncapped
throughput there. One-turn forwarding also committed unpredictable inputs,
but the checkpoint traffic and waits cut paced random-input playback to
24–25 fields/s with severe audio starvation. Reject production adoption.
The prototype requires isolation unavailable on the normal Pages path.
Related to #138 and #288.

## Adaptive dual-SH-2 lookahead (#408)

The [conservative lookahead experiment](sh2-lookahead.md) ran proven
cache-resident loops concurrently and published both CPU states at the
existing 256-clock boundaries. Adaptive batching reduced synchronization,
but the uncapped dual-CPU Chrome workload still lost throughput against
main. The report archives the measured costs, fallback cases and
reproduction source. No experimental path is enabled.

## Phone-class playback (#288)

### Approximating a Pixel 7

A Pixel 7 (Tensor G2, Cortex-X1 big core) has about 1/2.7 of the single-thread
performance of the Apple M4 Max measurement host (Geekbench 6 single-core
≈1,450 against ≈3,950). Chrome's CDP CPU throttling cannot approximate it:
Worker targets reject `Emulation.setCPUThrottlingRate` ("Operation is only
supported for pages, not workers"), and all emulation runs in Workers.
`scripts/benchmark-player.mjs --throttle N` therefore throttles the page
through CDP and prepends a prelude to the playback, video and sound Worker
scripts. The prelude times every outermost call of a Wasm export and
busy-waits for (N − 1) times its duration. The debt accumulates across calls,
so coarse Worker timers stay unbiased. JavaScript outside Wasm and the
AudioWorklet thread run at desktop speed. `--throttle 2.7` is the Pixel 7
approximation used below. The benchmark also serves `disc-library.js`, which
the player has imported since it was added; without it the page never became
ready.

Reproduce one window (local Custom BIOS and Machi Disc 1; the private files
are never served beyond the local benchmark page):

```sh
BROWSER_CHANNEL=chrome node scripts/benchmark-player.mjs --bios BIOS \
  --disc "Sound Novel Machi Disc 1 (J) (T-34001G).cue" \
  --track "Sound Novel Machi Disc 1 (J) (T-34001G).bin" \
  --buttons boot-input.tsv --warmup 3960 --fields 300 --runs 1 --throttle 2.7
```

`boot-input.tsv` is the clock-screen input used for the relaxed-playback
measurements (Right six times, then A). The windows start at fields 540 (BIOS
logo), 1500 (Chunsoft logo), 2700 (title) and 3960 (opening movie).

### Direct SH-2 tier

Relaxed playback already issues CPU accesses without a bus clock. Each
instruction still went through the exact interpreter's pipeline machinery:
fetch and load pipelines, MOV access and multiplier scheduling, and the UBC
observation of every fetch and operand. Masters in these scenes retire
228,000–247,000 instructions per field, at about 38 ns each natively.

`Cpu::step_relaxed` (`src/cpu/relaxed.rs`) retires the common instructions
directly:

- register operations;
- branches and delay slots;
- MOV loads and stores, STS.L/LDS.L PR, and MAC.W/MAC.L of RAM or BIOS;
- register multiplies and transfers to or from system registers other than SR.

Fetches, operands, cache refills, write-buffer timing and bus waits use the
same `CpuBus` paths as the ordinary step. Cache hits complete with the same
replacement update and retained instruction word. The tier also keeps the
same load-pipeline and multiplier bookkeeping, execution states,
per-instruction delay and idle-loop rule. The tier runs only while no UBC
comparison is armed or pending, so the skipped UBC observations could not
match. It declines before any side effect on everything else: device and
on-chip accesses, exceptions, SR updates and slot-illegal instructions. The
ordinary step then runs that instruction. While an IRQ or NMI is deferred
by a delay slot or an inhibiting instruction, the tier retires one
instruction at a time, as the ordinary loop retries acceptance after each
instruction. Taken branches clear the CPU's IF pipeline state as the
unscheduled redirect does.

The tier is a pure refactoring of relaxed playback. Per-field framebuffer,
audio and both CPUs' retired-instruction hashes from cold start to field
4,500 of Machi are identical to main 4e16a35. `src/fast/tier_tests.rs` checks
against the ordinary step every field: whole CPU structures (including
pipeline, multiplier and fetch bookkeeping), clocks and audio. It runs the
original mixed hardware guest with caches off and on, and the original disc
game. A further test covers an NMI deferred by a delay slot.

Native board time per field (single thread, video transport, Sound on the
board thread):

| Scene | Before | Direct tier |
| --- | ---: | ---: |
| BIOS logo | 13.7 ms | 9.6 ms |
| Chunsoft logo | 11.5 ms | 7.8 ms |
| Title | 6.5 ms | 5.0 ms |
| Opening movie | 12.2 ms | 8.2 ms |

Paced player at `--throttle 2.7` (Chrome 158, 300-field windows):

| Scene | Before (main 4e16a35) | Direct tier |
| --- | ---: | ---: |
| BIOS logo | 26.5 fields/s | 32.9 fields/s |
| Chunsoft logo | 32.6 fields/s | 41.1 fields/s |
| Title | 54.4 fields/s | 60.9 fields/s |
| Opening movie | 32.3 fields/s | 40.5 fields/s |

The remaining movie board time is CPU external accesses and cache refills
(about 25%), Sound (about 15%), VDP1 (about 8%) and DMA bus transactions
(about 7%). A 256-clock relaxed slice saved under 5%, so per-slice overhead is
not the limit. #288 remains open for the next increments.

### Device operands in the direct tier

The direct tier also retires MOV loads/stores and LDS.L/STS.L PR whose
operand is a device or on-chip register. It uses the ordinary `CpuBus`
operations and faults as the ordinary step does. Operands that the ordinary
step latches as address errors, and the SDRAM mode register, still decline.
After such an access, the tier runs the ordinary after-execution break
check, since a read of the last-written UBC register activates queued break
conditions. The run then returns to the relaxed loop, which checks DMA holds,
resets and NMI before the next instruction.

Each retired instruction counts its on-chip issue before its operands, like
the ordinary step, so DIVU's back-to-back access wait sees the same order. A
first version counted issues only at the end of a run and diverged on Machi
at field 494. The differential tests now compare the on-chip instruction
epochs. They also run an on-chip DIVU program and a UBC break condition
activated by such a read.

Per-field framebuffer, audio and instruction hashes of Machi from cold start
to field 4,500 still match main 4e16a35. Native board time: Chunsoft logo
7.9 → 7.6 ms, movie 8.3 → 8.0 ms; the BIOS logo and title are unchanged.

A result-preserving SCU DSP catch-up was rejected. While the SCU DSP runs,
each of its instructions is a device event, so every device catches up every
two clocks: about 31,000 catch-ups per field in the BIOS logo, against about
6,000 elsewhere. Advancing only the SCU at those boundaries is equivalent only
while no bus beat runs. VDP1 applies a window's port charges before its free
clocks, and DMA beats read and write devices that would then lag further.
With beats, every device must still catch up at each DSP instruction. In the
BIOS logo, DMA runs beside the DSP, and the corrected version saved nothing.

A Wasm build without the branch profile measured the same as the profiled
build at `--throttle 2.7`: BIOS logo 35.4 against 34.6 fields/s, and movie
39.9 against 39.5 fields/s. The profile predates relaxed playback, but it is
not what limits the relaxed paths. A Chrome profile of the playback Worker at
1× during the movie shows 95% of its busy time inside Wasm
`advance_frame_fast`, at about 8.9 ms per field. That is 1.1× the native
board time, so JavaScript and transport overhead are small.

### Character lookups in relaxed line rendering

A gameplay scene of another retail game, Chaos Seed (portrait dialogue,
fields 9,000–11,000 with a local recorded input), needs 10.2 ms of board time
and 10.8 ms of VDP2 rendering per field natively. With
`--throttle 2.7`, the paced player presented only 20.0 fields/s. The renderer
resolves every dot of every normal screen independently: pattern-name address
and read, character base, access checks, palette and flips.

Relaxed playback renders each line from live memory, without access-slot
planning. A character lookup therefore depends only on registers, VRAM and the
retained pattern-name words, and none of these change during one render call.
For eight consecutive source dots of a screen, the group's first dot resolves
the character. The other dots reuse its base, dot row, flip, palette and special
bits. They would re-read the same retained pattern-name words, which changes
nothing. The memo is cleared at every render call, and it applies only to normal
screens drawn from character patterns. Bitmaps, rotation screens and the exact
scheduler's slot-driven acquisition are unchanged.

Per-field renderer images, audio and instruction hashes match main from cold
start to field 11,000 of Chaos Seed and to field 4,500 of Machi. A randomized
test renders 64 scenes over 16 lines with four screens each. The scenes vary
name formats, flips, character sizes, color formats, plane sizes and
fractional scroll, and change VRAM between lines. The test compares the memo
against per-dot lookup.

| Chaos Seed dialogue | Main | Character memo |
| --- | ---: | ---: |
| Native VDP2 rendering | 10.8 ms/field | 8.4 ms/field |
| `--throttle 2.7` player | 20.0 fields/s | 31.7 fields/s |

A per-line memo of the scroll origin and step gave no measurable gain and was
not kept.
### Joined event-free video advances

In the Chaos Seed dialogue, the relaxed board recorded about 63,500 `Advance`
commands per field: one per device catch-up. Most carried VDP1 front-buffer
changes, and the journal reached 1.54 MB per field in 16 transport chunks. The
renderer applies an advance's front changes at its final step, just before
the raster edge. In line rendering it observes the display buffer only at
raster events and at flushes. A run of advances that cross no raster event can
therefore become one advance. Their front changes are kept in order, followed
by the next advance's own changes, and applied before the same edge.

The video domain now holds event-free advances in relaxed line rendering and
joins them into the next advance. Any other command, a drain or the clock
bound first emits the held advance unchanged. The exact scheduler's
slot-driven rendering still records every advance. The joined journal is
0.90 MB in one chunk per field.

Renderer images and instruction hashes match main from cold start to field
11,000 of Chaos Seed and 4,500 of Machi. A domain test pushes overlapping
front changes through a joined and a separate advance and compares the
renderer's front and scan. It fails if the held changes are dropped or
reordered.

| Chaos Seed dialogue | Main | Joined advances |
| --- | ---: | ---: |
| Native board | 10.1 ms/field | 9.6 ms/field |
| Native VDP2 rendering | 10.8 ms/field | 9.2 ms/field |
| `--throttle 2.7` player | 20.0 fields/s | 22.3 fields/s |

Two other journal changes were measured and not kept. One stored front changes
in a single shared buffer instead of one vector per span. The other coalesced
contiguous VDP2 VRAM writes. Both left native board and render time unchanged
or slower.

### Marked front-buffer changes

The joined journal still carried about 63,400 front changes per field in the
Chaos Seed dialogue, each a separate two-byte span. VDP1 draws into the
displayed buffer there, and successive pixels were never adjacent within one
catch-up. Recording a change allocated a span, and holding an event-free
advance moved the spans again. Together these took about a fifth of board
time, and the renderer applied every span separately.

The consumer applies a drained set of front changes at one time, so only each
byte's final value matters. VDP1 now marks changed front bytes in a bitmap.
Taking the journal reads the marked bytes from the current front, as maximal
runs in offset order. A frame change first reads any marks against the front
it replaces. In relaxed line rendering, an event-free advance leaves its marks
in place. They are read when the held advance is next recorded: by the next
advance, before any other command, and when the relaxed field ends. The
renderer observes the front only at those points. The exact scheduler still
reads the marks after every advance.

The dialogue now sends about 270 runs per field. The journal shrinks from 0.90
to 0.40 MB per field; most of the rest is the front snapshot at each frame
change.

| Chaos Seed dialogue | Main | Marked front changes |
| --- | ---: | ---: |
| Native board | 9.4 ms/field | 7.9 ms/field |
| Native VDP2 rendering | 6.7 ms/field | 5.7 ms/field |
| `--throttle 2.7` player | 36.7 fields/s | 41.7 fields/s |

Machi does not draw into its displayed buffer, so its times are unchanged.
Renderer images, audio and instruction hashes match main from cold start to
field 11,000 of Chaos Seed and 4,500 of Machi.

### Catch-ups across quiet front changes

After the marked front changes, the Chaos Seed dialogue still made about
64,000 device catch-ups per field, against about 6,000 in Machi. Each VBlank
erase of the displayed buffer, and each pixel committed to it, was a device
event. The exact scheduler needs these edges: its slot-driven VDP2 can read
the front mid-line for rotation sprite windows. Relaxed playback composes
whole lines and reads the front only at raster events and bus writes.

While the bus is quiet, relaxed catch-ups no longer stop at VDP1 front
changes. Quiet means no beat is active or can be granted, and no on-chip
peripheral phase is in flight. Only a device event or a CPU can end that, and
both happen where every device has caught up. The span therefore contains no
beat that could read or write a lagging device, and no VDP1 port charge.
VDP1 and the other devices advance over it in one step, with the same result
as several. When a beat is pending, catch-ups use every VDP1 deadline as
before. If the bus is ever busy inside a merged span, the board first catches
up at each skipped front change, which reproduces the per-change sequence.

A deadline read at a catch-up stays in force until the next catch-up, even
when a beat completing just afterwards changes a device, for example by
starting VDP1. A span is therefore merged only from a point where no beat has
completed since the deadlines were read: the start of a slice, or a catch-up
made while the bus was quiet. An independent review found that the first
version also merged after a busy catch-up, which moved sprite-draw end when a
DMA beat wrote PTMR at that point. A second board test reproduces that case
with an SH-2 DMAC and with SCU DMA.

| Chaos Seed dialogue | Main | Merged catch-ups |
| --- | ---: | ---: |
| Native board | 7.6 ms/field | 5.6 ms/field |
| `--throttle 2.7` player | 41.7 fields/s | 42.7 fields/s |

Renderer images, audio and instruction hashes match main from cold start to
field 11,000 of Chaos Seed and 4,500 of Machi. A board test erases the
displayed buffer in every VBlank while SH-2 DMAC blocks write VDP1 VRAM or the
drawing framebuffer. It compares VDP1, the clocks and the DMAC with a board
running the previous loop. It fails if catch-ups also skip front changes
while beats run.

The player gains little because the video Worker is now saturated: at
`--throttle 2.7`, a profile of the dialogue shows the video Worker busy 100%
of the time and the playback Worker idle 33%.

### Inlined per-dot and per-step functions

With the board below the renderer in the Chaos Seed dialogue, the video Worker
limited the player. A native time profile of rendering showed no dominant
line: the cost was spread over the entry and exit of small per-dot functions,
such as the window test, the color and palette decode, the sprite reads and
the retained-word fetch. Each dot calls them once per screen.

Those functions are now inlined into the per-dot compositor. This changes
code generation only. Calls cost more in WebAssembly than natively, so the
Worker gains more than native rendering does.

| Chaos Seed dialogue | Before | Inlined |
| --- | ---: | ---: |
| Native VDP2 rendering | 5.5 ms/field | 4.6 ms/field |
| `--throttle 2.7` player | 42.7 fields/s | 59.1 fields/s |

The player figures include the quiet catch-up change above. Machi's windows,
which the board limits, are unchanged: BIOS logo 31.6, Chunsoft logo 42.0,
title 60.4 and movie 39.9 fields/s. A memo of each window's bounds per line
was also tried. It made native rendering slower (5.6 to 6.0 ms/field) and was
not kept.

The 68000's fetch and operand helpers and the SCSP's per-step memory, PCM
and DSP stages are inlined the same way. On Machi's character-select screen
(fields 7,500–8,100), which the board limits, the player at `--throttle 2.7`
rises from 44.4 to 45.8 fields/s.

Renderer images, audio and instruction hashes match from cold start to field
11,000 of Chaos Seed and 4,500 of Machi.

### VDP1 character addresses per dot

On Machi's character-select screen, VDP1 drawing takes about a quarter of
board time. A line-level profile put a fifth of that in the character
address of the next dot. The drawing loop computed it at the top of every
dot, and again after the dot, in the overlapped read of the next character
word. Nothing between the two changes the address, so the loop now reuses
the second result. The per-dot drawing helpers are inlined. Building the
row's raster line before the first address query, rather than once for the
query and again for the dot, gave the same images, but left drawing state
that differs from single-clock stepping at a run cut, so it was not kept.

Native board time on the select screen falls from 6.7 to 6.4 ms/field, and the
player at `--throttle 2.7` rises from 45.8 to 48.5 fields/s.
Renderer images, audio and instruction hashes match from cold start to field
11,000 of Chaos Seed and 4,500 of Machi.

Replacing the per-dot position and shading divisions with incremental
quotient/remainder stepping was also tried. It was exact, but the larger
raster-line state made drawing slower (6.6 to 7.2 ms/field) and it was not
kept.

### Sound on its own Worker

Sound (the 68000 and SCSP) takes a fifth to a third of board time in every
measured scene. Relaxed playback now hands it to a separate owner on the
existing sound Worker (`src/sound/remote.rs`, `src/bus/remote_sound.rs`), so the
board Worker and the Sound Worker run on different cores. No shared memory is
needed: the two Workers exchange ordinary messages, so the site needs no
cross-origin isolation headers or service worker.

Relaxed playback advances Sound once per board slice (128 clocks when this
was written, 256 since the longer slice below), and the main
bus only writes to it between those advances. After a quiet interval without
main reads (16,384 Sound clocks), Main sends the owner Sound's state, as the
4 KiB RAM pages that changed since the last transfer, and stops advancing its
own copy. It then records every main-bus write to sound RAM or the SCSP, and
every SMPC sound enable, with the Sound time at which it would have applied
it. The owner advances the same slices to each record's time and applies it,
and follows frontier records the field sends about every 32,768 clocks. Its
PCM comes back in order, tagged with the handoff it belongs to.

Reads need current Sound. A direct-tier CPU read of sound RAM or the SCSP, or
a write that could enable a Main interrupt (MCIEB), declines before any
effect and the field returns to the host. The host asks the owner for
canonical state at that time and resumes the field. The resume keeps each
CPU's issue time and the relaxed bus state, as if the field had not stopped.
Every other case recomputes the interval locally from Main's retained copy and
the records: a read by DMA, an exception frame or the ordinary step, a DMA beat
to sound DRAM (served by Sound's memory interface), CD-DA becoming audible,
system resets and the exact scheduler. The owner then discards that interval.
A handoff requires MCIEB to be zero, so no Main interrupt can come from Sound
while it is remote. A 68000 that enabled one itself would deliver it late,
when Main next needs Sound. (Since #474, below, Sound stays remote through
CD audio, and with a source enabled in MCIEB while the SCU hides the
request.)

On Machi, the master reads sound RAM about once per field, so a field has about
one return and twelve frontier messages. Native board time without the
owner's share:

| Scene | Local Sound (ms/field) | Remote Sound (ms/field) | Owner (ms/field) |
| --- | ---: | ---: | ---: |
| BIOS logo | 9.42 | 8.33 | 1.46 |
| Chunsoft logo | 7.43 | 6.38 | 1.07 |
| Title | 8.08 | 6.35 | 1.74 |
| Opening movie | 7.51 | 5.68 | 1.84 |
| Character select | 6.37 | 4.58 | 1.82 |

The player at `--throttle 2.7` (fields/s, no audio underflow in any window):

| Scene | Before | After |
| --- | ---: | ---: |
| Machi BIOS logo | ~32 | 37.2 |
| Machi Chunsoft logo | ~42 | 52.3 |
| Machi title | 60 | 59.8 |
| Machi opening movie | ~40 | 49.2 |
| Machi character select | 48.5 | 59.8 |
| Chaos Seed dialogue | 59.3 | 59.8 |

With an in-process owner, renderer images, audio and instruction hashes match
local Sound from cold start to field 11,000 of Chaos Seed and 4,500 of Machi,
including the BIOS's DMA uploads to sound RAM. `src/fast/remote_sound_tests.rs`
compares every field of an original SH-2/68000 program that shares sound RAM
and plays PCM, and of the mixed hardware guest's CD-DA track.

### VDP1 rows at one character dot per screen dot

With Sound on its own Worker, VDP1 drawing became the largest part of the
board on Machi's character-select screen (40% of the board Worker) and in the
opening movie (23%). Each of the 218,000 dots per select field took about
37 host cycles in the general per-dot loop. Every dot in both scenes comes
from scaled-sprite commands drawn at one character dot per screen dot along
horizontal rows, with end codes disabled, replace color mode and a 16-bit
framebuffer. For such a row, `Vdp1::texel_row_span` draws dots with the
per-dot loop's own bookkeeping: one clock per dot, the next character word
read in the current word's overlap (or its partial phase left for the
general loop), and the row's last dot left to the general loop. It replaces
the per-dot interpolation, anti-alias test and general address and decode
steps with increments.

Native board time without the Sound owner's share falls from 4.73 to
3.47 ms/field on the select screen and from 5.83 to 4.92 ms/field in the
movie. At `--throttle 2.7`, the board Worker is busy 65% of the select screen's
wall time instead of 86%. Renderer images, audio and instruction hashes match
from cold start to field 11,000 of Chaos Seed, 4,500 of Machi and Machi's
select screen (fields 7,000–8,200). A randomized test compares wide rows in
each eligible character mode, with and without SPD and flips, against
one-clock execution under random clock cuts and VRAM contention.

Two cheaper changes measured no difference (±3%) and were not kept:
computing Gouraud corrections only for Gouraud commands, with the previous
dot's position cached for the anti-alias test, and compiling the per-dot loop
separately per character mode for replace-mode commands.

`scripts/benchmark-player.mjs` also reports, per window, the fraction of wall
time each Worker spends in (throttled) Wasm calls, to show which thread limits
a scene.

### VDP2 register halfwords

Chaos Seed's dialogue scene is limited by the render Worker (82% busy at
`--throttle 2.7`). Its per-dot screen sampling reads VDP2 registers many times
per dot, and each read assembled a halfword from two bytes. The registers are
now stored as halfwords. The renderer's native time in that scene falls from
4.6 to 4.4 ms/field (about 5%). Renderer images, audio and instruction hashes
match from cold start to field 11,000 of Chaos Seed, 4,500 of Machi and
Machi's select screen (fields 7,000–8,200).

Caching each window's bounds per line while a region renders was slower
(4.6 to 4.85 ms/field) and was not kept.

### Relaxed beats to sound DRAM

A real Pixel 7a showed the BIOS startup logo well below 60 fps. At
`--throttle 2.7` the board Worker was 98% busy there and presented 36
fields/s. During the logo the BIOS streams SCU DSP output into sound RAM by
DMA. Each beat waited for the SCSP's DRAM allocator, so Main took Sound back
from its owner several times per field (3.5 local recomputations per field)
and ran Sound itself between the handoffs.

Relaxed playback now completes main-bus beats to sound DRAM at their bus
timing, without the allocator. Its directly issued CPU writes to sound RAM
already did. A remote owner keeps Sound across the stream, and the beats reach
it as recorded writes. The exact scheduler is unchanged; when relaxed
playback starts while an exact beat's request is posted to Sound, it withdraws
that request, so a later exact beat starts from an idle memory port. Native board time
without the owner's share falls from 8.2 to 6.2 ms/field in the logo, with no
local recomputation.

This changes relaxed results, towards the exact scheduler. The old relaxed
logo animation ran about 100 fields behind the exact scheduler, because the
CPU waited while each DMA beat waited for the allocator. With this change,
captured frames at fields 800–1,500 match the exact scheduler's, and the
per-second audio levels of the first 50 seconds follow the exact scheduler's
within a few percent (the old relaxed audio was several seconds off). Later
checkpoints of Machi's story (fields 3,000–10,000), Shining Force III's
chapter 1 town and Code R's first dialogue are pixel-identical to the
previous relaxed results; Chaos Seed differs only by small timing shifts
before its fields 10,000–11,000, which match.

When Main must still recompute a remote interval, it now replays the records
on its own copy instead of serializing and restoring a full copy first.

### Repeated idle iterations

Relaxed playback stops a CPU at the head of a loop whose iteration wrote
nothing and returned to the same state (an idle loop), for the rest of the
slice. In the next slice it executes one iteration again to find the same
state. In Machi's story and select screens the master's VBlank wait loop
(eight instructions, including a call to an empty hook) was about a third
of all retired instructions.

When such an iteration touched no device, no on-chip register and no
external bus, its fetches and reads hit the CPU's cache, which only that CPU
can change. The relaxed scheduler then records the iteration: its
instruction count, SH-2 clocks and the issue time of its closing branch. It
keeps the record only if repeating those counters on the state before the
iteration reproduces the CPU exactly. It also requires that the iteration
left the cache replacement state, the retained instruction word and the
bus clocks and waits carried to the next instruction as it found them, and
that no instruction of the run touched a device or on-chip register (only the
closing delay slot could). In later slices, the recorded counters are applied
instead of executing the iteration only while the whole CPU, its loop head
(including the count of writes by any CPU) and that bus state are exactly as
the recorded iteration left them, so state that an executed iteration would
normalize, after an interrupt or exact steps for instance, is never carried
past it.

Native board time without the Sound owner's share falls by about 5% in
Machi's select screen and story (3.15 to 2.97 and 3.11 to 2.94 ms/field).

The checks stay off the per-instruction path: the direct tier records a
device access only at the idle branch (any earlier one stops the run), the
cache-miss counter is kept on the miss paths, a slice at a CPU away from its
idle head rejects before copying any state, a head found unrepeatable twice
is not probed again, and the record is boxed. A first version counted every
external access and every instruction's device flag; it slowed Machi's
opening scenes by 2–3%. With these changes the Chunsoft logo, title and
movie measure the same as before the repeats, the BIOS logo 1.7% slower
(5.95 to 6.05 ms/field), and the select screen and story 5% faster.
Per-field video, audio and instruction hashes are unchanged over Machi's
story route to field 12,000, its opening to field 4,500 and Chaos Seed to
field 11,000. A test compares the mixed hardware guest with and without the
repeats, field by field, for whole CPUs, clocks, on-chip issue epochs, audio,
work RAM and video.

### Retained SH-2 DMA beats during relaxed playback

Related to #288 and #17. A picture upload in the Machi story route
(field 8,418, counting from zero) took 179,175 iterations of the relaxed
device loop. Timing the individual phases attributed 8.27 ms to allocation
and 9.18 ms to completion in an instrumented 34.3 ms field. Those figures
include timer overhead. Ordinary execution of this field took 20.98 ms
on the board thread (median of 24 forked repetitions, Sound owner excluded).

An SH-2 that already owns the external bus for a unit takes priority over
refresh and SCU DMA. During a relaxed slice the CPUs have no scheduled
requests. When the other DMAC is quiescent and both peripheral buses are
idle, the owner can continue its retained Work RAM reads or buffered VDP2
VRAM writes until the next device or slice boundary. The implementation
rechecks the retained operation, keeps each BSC reservation and completes
each physical beat separately. It preserves the internal write acceptance
one clock after issue and returns to arbitration if acceptance allows a
new request. A beat ending exactly at the boundary stays with the ordinary
loop so device sampling still precedes completion. Sound DRAM, VDP1 ports,
new units and the exact scheduler retain their existing paths.

The same native upload took 17.24 ms. At Chrome throttle 2.7 the median
maximum gap in the 1,200-field story window fell from 60.7 to 49.6 ms,
with three gaps over 33.4 ms both before and after. Median presentation
rose from 58.33 to 58.51 fields/s. Each figure uses three separate
launches. This change does little for the sustained decompression workload
at fields 8,280–8,312 (mean board time 7.98 ms before and 8.12 ms after).
The Pixel 7a stability target remains unmet.

Per-field renderer, PCM and instruction-count hashes agreed with eafc87b
over the story route through 12,000 fields, the opening through 4,500
and Chaos Seed through 11,000. The reconstructed portrait route also
reproduced all 11,000 original baseline records. The same one-field
brightness drop at field 9,392 remains in both relaxed builds. This
prevents clearing the zero-dark-field compatibility check.

## Inlining the relaxed SH-2 instruction path

The BIOS logo window (540–839) averaged 199,446 master instructions per
field. The Chunsoft, title and movie windows each averaged over 200,000.
In the logo, weighting short backward branches by their instruction
span gave at most 8,512 instructions per field for any one span. This is
an estimate. Timed calls to the underlying memory
paths on fetches, reads and writes accounted for about 1.18 ms per logo
field and 1.70 ms per decompression field (8,280–8,311). The latter
includes about 0.55 ms of instruction fetches. These are approximate
measurements with timer overhead subtracted.

Inlining only the instruction step and scalar execution had little effect.
In a native comparison, inlining the bus helpers alone reduced mean logo
board time from 6.37 to 5.96 ms. Adding cache and timing helpers reduced
it to 5.74 ms. Including the direct step, store preparation and scalar
helpers brought it to 5.61 ms. A separate full route with the final hints
averaged 5.77 ms in the logo and 7.04 ms during decompression, compared
with 6.39 and 7.85 ms on a reference run. Board time excludes the remote
Sound owner and video replay. These changes leave the interpreter, bus
transactions and idle checks intact. The threaded Wasm grew from
3,278,887 to 3,332,179 bytes.

Three Chrome launches at throttle 2.7 with the same Wasm code section
gave a median of 50.28 fields/s in the logo, up from 45.55. The median
number of gaps over 20 ms fell from 225 to 143. In the 1,200-field story
window the count fell from 129 to 113, but three gaps still exceeded
33.4 ms and the median maximum rose from 60.7 to 62.6 ms. The profile
build included extra hints removed after isolation. Both final Wasm
variants have byte-identical executable sections to their respective
profile builds and differ in 26 data bytes each.

Per-field video, PCM and both instruction counts matched eafc87b through
12,000 story, 4,500 opening and 11,000 Chaos Seed fields. The same
brightness dip at portrait field 9,392 occurs on main and this branch.
The performance work checks for new or worsened defects. The existing
dip and the stable 60 fps target remain open.

## Low RAM to VDP2 block transfers in relaxed playback

On the picture upload, field 8,312 alone had 45,479 retained reads and
45,479 retained writes. Of the spans that started with the DMAC in
control, 3,473 issued 14 beats. A run of these beats can use one timing
plan when the processor already owns the bus, the destination grants all
slots and no competing request or device boundary can intervene.

The plan reuses the BSC timing function on a copy. It admits only a
complete 16-byte unit from low Work RAM to VDP2 VRAM and stops before
the fourth longword store. Previously sampled data comes from the
journal, including a first halfword if the slice ended midway through a
read. Each physical write still reaches VRAM at its own clock. The last
store uses the ordinary buffer and arbiter for acceptance, completion,
interrupts and release. A tie with the next event takes the ordinary path.
Sound DRAM, peripheral transfers and CPU execution are outside this plan.

In 24 forked repetitions of field 8,418, median native board time fell
from 17.63 to 13.93 ms. Across three Chrome launches at throttle 2.7 the
median maximum gap over the 1,200-field story window fell from 48.0 to
34.0 ms. The count over 20 ms rose from 107 to 111. The busy decoding
fields still need separate work. The 27,500 per-field comparisons of
video, PCM and both instruction counts matched the original reference.

## Relaxed high Work RAM cache refills

After the DMA change, a native count in the logo window showed about
30,500 high RAM refill beats per field. During picture decompression
it reached 38,600. The measured cost of the external read groups was
about 0.86 and 0.69 ms per field respectively, after subtracting the
timer cost. These are upper bounds on the savings.

When the CPU can read all four longwords of a high RAM line without a
scheduler cut or peer bus monitor, the relaxed path now reads the line
once. It reserves the real wrapped first beat, so ownership, row selection,
posted store drain and cycle-steal costs still apply. The two middle SDRAM
words take one base clock each. The last access uses normal timing for the
requested longword and precharge. The BSC sees the original address pins
even when the backing storage is mirrored. Cache lookup, replacement and
publication use the existing cache code. Scheduled transfers, narrower
interfaces and devices keep the per-beat path.

Native mean board time fell from 5.71 to 5.38 ms in the logo window and
from 7.12 to 6.39 ms on fields 8,280 through 8,311. Median throughput in
three Chrome launches at throttle 2.7 rose from 48.20 to 53.51 fields/s
in the logo and from 59.23 to 59.73 in the story. The story count above
20 ms fell from 111 to 43. The median maximum rose from 34.0 to 35.5 ms.
Upload spikes and the remaining CPU work still prevent stable 60 fps.

## Single-beat Work RAM stores

The fast CPU issued about 19,900 high RAM stores per logo field. The
external write groups took about 0.53 ms per field in the instrumented
run after subtracting timer overhead. For an aligned Work RAM operand
that fits the physical bus width, the relaxed tier can write directly
to the existing RAM port. It still issues the external observation with
the guest address, charges the store and updates matching cache ways.
Longwords on a word-wide bus still use the original split transaction.

Mean native board time over the logo window fell from 5.38 to 5.00 ms
and standalone Wasm board time fell from 6.62 to 6.09 ms. Over three
Chrome launches per scene at throttle 2.7, median logo throughput rose
from 53.51 to 57.04 fields/s. Gaps above 20 ms fell from 107 to 79 there
and from 43 to 11 in the story. The movie median moved from 8 to 20 gaps
with counts of 31, 20 and 4 on the new build. Timing varied with host
load. The story passed every limit in one launch out of three.

## Direct retirement of register operations and branches

Register-only scalar operations and branches together accounted for 67%
of relaxed instructions in the Chunsoft window, 71% on the title and in
the movie, and 70% during picture decompression. These counts describe
the instruction mix. A native profile of the movie attributed 792 of
2,084 samples in the reported hot functions to the CPU loop itself,
including inlined work. The sample also includes Sound and video replay.

The relaxed tier now completes these two classes before constructing the
operand and multiplier dispatch. All paths share fetch commitment, issue,
load interlocks and retirement. A conditional branch still inhibits the
appropriate interrupt even if it does not redirect. The fast loop checks
its clock and idle criteria after each instruction as before.

Mean native board time fell from 6.42 to 5.91 ms during decompression
and from 4.34 to 3.86 ms in the movie. At throttle 2.7, the median of
three Chrome launches had one gap above 20 ms in both the Chunsoft and
movie windows, down from 62 and 20 respectively. All three title runs
kept audio at full speed. Each still had a gap above 33 ms. The story
median fell from 11 to 4 gaps above 20 ms, but its three maximum gaps
were 34.7, 33.3 and 33.9 ms. The BIOS logo still needs separate work.

## VDP2 updates within a retained DMA prefix

At the largest story upload, the three longwords handled inside 6,384
prefixes took 1.59 ms in the six physical writes alone, out of 3.58 ms
inside the instrumented prefix. All six fall strictly before the next
device event. The raster cannot advance between them.

Flush pending video at the same raster position once. Still publish the
two halves of each longword to local VRAM at their own clocks, retain the
CPU journal and bus observations, then send the renderer one contiguous
12-byte update. The last longword follows normal arbitration. The burst
test now also compares replayed VRAM against the bus after every slice.

Over 24 forked repeats of the upload field, median board time fell from
12.62 to 11.58 ms. In standalone Wasm it fell from 13.55 to 12.14 ms and
the field's video transport shrank from 1,298,821 to 979,457 bytes.

In Chrome at throttle 2.7 the maximum gap fell from a median 33.9 ms to
31.8 ms over three story runs and from 34.5 to 32.1 ms at the title.
The story count above 20 ms increased from 4 to 18 during this sweep
with concurrent tests. The shorter peak alone does not meet the target.
In a separate lower-load comparison alternating the two builds, the
median story maximum fell from 34.4 to 30.0 ms. Counts above 20 ms
were 4, 5, 7 before and 7, 4, 4 after. All three new runs passed the
story limits, with an unchanged median rate of 59.83 fields/s.

## Inlining cache and physical address helpers

During the active part of the startup logo, 869 of 1,917 native samples
were in the fast CPU loop. Fetch, operand reads and writes accounted for
17.3%, 14.0% and 13.9% of that loop respectively. Keep physical address
decoding, the four-way tag search, replacement updates and write-through
helpers visible at the call sites. The lookup and update rules stay the
same. In particular a speculative lookup still defers its replacement
update until commitment.

In a second logo profile, fetch, reads and writes took 13.7%, 13.3% and
12.6% of 904 CPU samples. Across the full logo window mean board time
changed from 4.81 to 4.70 ms natively and 5.76 to 5.45 ms in standalone
Wasm. Decompression was flat natively (5.88 to 5.90 ms) and improved in
Wasm (6.89 to 6.63 ms).

In three Chrome launches at throttle 2.7 the median logo rate improved
from 56.34 to 57.19 fields/s. The median story maximum fell from 31.8
to 29.3 ms. The concurrent sweep also had a large spread in gaps above
20 ms, including 38, 27 and 0 in the Chunsoft window.

## SCU uploads from high Work RAM to VDP1

Profiling the startup logo attributed 401 of 1,929 native samples to
board advancement, including 174 in the bus grant path. Across 300
fields, the SCU averaged 2,483 aligned high RAM reads and 4,967 VDP1
halfword writes per field. In the active portion of the logo this work
concentrated on alternating fields.

Relaxed playback can consume complete longwords when the highest-priority
channel already has read-ahead credit and increments both addresses
contiguously. No other request, monitor or partially sampled unit may
intervene. Each read still drives the 32-bit BSC and consumes its waits.
Read-ahead makes one clock visible and each B-bus write takes one clock.
Charge both VDP1 port clocks and leave two clocks of credit on this
channel only. Stop strictly before device deadlines and slice ends.
Normal arbitration handles the last transfer, interrupt and descriptor
changes, as well as crossings into another region.

The original guest test compares with one-beat arbitration after varying
slice lengths, including preemption, narrow reads and a different stride.
It checks physical bus state, transfer progress, video data, port clocks,
read-ahead, Sound grant IDs and interrupts. A second profile attributed
13.9% of samples to board advancement, down from 20.8%. Full-window
mean board time fell from 4.70 to 4.19 ms natively and from 5.45 to
5.12 ms in standalone Wasm.

In three Chrome launches at throttle 2.7 the median logo rate improved
from 57.19 to 59.85 fields/s and the median count above 20 ms fell
from 80 to 29. All three maxima were at most 25 ms. The count still
exceeds the limit of three.

## Work RAM bus reservations in relaxed playback

During the active logo, 909 of 1,757 native samples were in the fast
CPU loop. Writes accounted for 13.2% of this loop. The two admission
checks for aligned, single-beat RAM stores and 32-bit high RAM refills
already establish that the CPU is accessing Work RAM. Neither port can
reach an A-bus device, a display slot or a VDP1 port.

Specialize the common reservation function at these two calls. Retain
bus ownership, the unmirrored BSC pins, wait clocks, cycle-steal penalty
and posted store timing. Check for an active external monitor before
publishing store data to the peer, retaining the normal shared-bus
condition and physical address. A mirrored write test checks the break
request with and without partial sharing.

In a second native profile writes took 11.1% of 839 CPU samples. Mean
time across the logo fell from 4.19 to 3.98 ms natively and from 5.12
to 4.92 ms in standalone Wasm. Decompression results were mixed at 6.05
to 5.68 ms natively and 7.03 to 7.15 ms in Wasm.

In the initial sweep at throttle 2.7 all six windows after the logo met the strict limits in
each of three Chrome launches. Median story gaps above 20 ms fell from
five to one. The logo's median playback busy fraction fell from 0.757
to 0.697 but its count above 20 ms increased from 29 to 32.

After the SCU boundary correction, the logo's median playback busy
fraction fell from 0.749 to 0.701 with this specialization. The count
above 20 ms increased from 26 to 40. The story still had a median of
one gap above 20 ms. The measurements use three independent launches
per window. The logo needs work on the variability of alternating fields.

## Overlap renderer replay at a Sound yield

During the logo the two field parities averaged 15.52 and 13.52 ms of
emulation in the first 226 fields. After that, emulation averaged less
than 9 ms but renderer replay took about 8 ms. The renderer usually
received just one chunk per field, close to the end of emulation.

When paced playback has both a field period and a measured replay cost,
estimate when the renderer will need to start to fit inside that period.
Allow one millisecond for transport and the next Sound yield. If relaxed
playback reaches a yield after that time, flush the existing journal once.
The final chunk and ordered field marker still follow at the boundary.
This adds no wait or queued field. The estimate never changes the guest
clock, input sampling, producer timer or when a ready frame is presented.

In three alternating Chrome launches at throttle 2.7 the median logo
count above 20 ms fell from 40 to 14. The limit is three. A comparison
with forced journal drains at every Sound yield preserved all 27,500
field records across the three routes.

A host may also request a prefix while the relaxed field is suspended.
Before returning a yield or hold, attach any VDP1 front changes to the
pending raster advance. Draining that advance without the changes would
leave a following register write able to scan the previous front.

## Stop retained DMA at whole longwords before a deadline

At the story picture upload near field 9,270 the old low RAM to VDP2
path completed 6,356 prefixes and declined 7,082 attempts. A short
slice had to leave all remaining beats to the ordinary path whenever
the third write would reach the device deadline.

Commit only pairs of physical beats that finish strictly before that
deadline. If the high half was already sampled, keep the journal value.
Resume at the next read or buffered write. A nonterminal auto-request
can also finish the fourth write when no other channel or bus master
can take the released slot. Update the controller one clock after the
third write drains and publish the two external halves at their own
clocks. Leave the terminal transfer and any contested release to the
ordinary arbiter.

On matched local replays the upload took 11.84 then 8.23 ms on the
native board thread and 12.43 then 9.32 ms in standalone Wasm. Three
paced Chrome traces per build at throttle 3.5 reduced median Main time
for this upload from 40.9 to 31.1 ms and its presentation gap from
37.2 to 27.8 ms. This is an additional stress test. The factor has not
been calibrated against a phone. The usual 2.7 test still applies.

The preceding decompression still took over 21 ms per field on Main.
Sampling the latest Worklet report at each presentation caught a median
minimum stretch rate of 0.767 around the transition, with no reported
underflow or drop. The end-of-window rate alone missed that slowdown.
The change leaves audio, presentation and input timing unchanged.

## Advance quiet slices directly to a device event

The relaxed scheduler used to ask for a device deadline before checking
bus activity, again after recognizing a quiet bus, and once more after
advancing to the end of the slice. During the BIOS logo it queried
deadlines 16,836 times and entered the grant path 11,233 times per field.

Choose the deadline after checking the bus when the devices are current.
When relaxed playback has no grant, pending request or pipeline wait,
advance directly to the earlier of that event and the slice end. Recheck
all bus masters there. A beat in progress still requires taking the next
deadline before completing it. Entering relaxed mode still withdraws stale
Sound requests. The change preserves every device advance and CPU slice.

The logo averages dropped to 8,486 deadline queries and 6,392 grant
attempts, with the same 8,486 device advances. During story decompression
the counts fell from 13,230 to 5,966 queries and from 11,429 to 7,675
grant attempts. There were 5,966 device advances in both cases.

Across three paired replays, median mean board time in the logo went
from 3.93 to 3.86 ms natively and 4.76 to 4.51 ms in standalone Wasm.
For the 33 fields of picture decompression it went from 5.73 to 5.58 ms
and from 6.66 to 6.48 ms, respectively. This removes redundant host work
but leaves the cost of executing the guest instructions.

## Uncontested SCSP cycles in relaxed playback

On a USB-connected Pixel 7a, the story picture transition took 36.25 ms
per field in the main emulation calls, up from 15.89 ms in the preceding
86 fields. Video replay took 18.63 and 18.83 ms respectively. The remote
Sound worker spent 15.41 ms per field processing records over the full
9,630-field route. These worker times overlap. A single CPU throttle
factor does not reproduce their relative costs.

This diagnostic used a separate player instance with persistence off,
S-Video rendering and a live AudioWorklet at zero output gain. A separate
instrumented run measured worker costs. In three uninstrumented runs the
median minimum reported stretch rate during the 33-field transition was
0.295. Underflow and dropped sample counts stayed flat during that window.
The end-of-window rate alone can miss much of the slowdown.

The relaxed scheduler runs the 68K before advancing the SCSP through
part of a sample. Without DMA, reset or outstanding refresh, the only
claimants before cycle 124 are PCM on even cycles and DSP on odd cycles.
Check these conditions once per range. Keep the PCM operand grant and
completion on separate cycles, execute every DSP instruction at its
usual position and resume ordinary arbitration for refresh and the
sample boundary. A potentially faulting program keeps ordinary arbitration
so the failing cycle still exposes its memory owner.

In three paired local runs the median mean Sound owner time per field
fell from 1.60 to 1.21 ms natively and from 2.02 to 1.71 ms in standalone
Wasm during the BIOS logo. The story window went from 1.98 to 1.69 ms
and from 2.50 to 2.16 ms respectively. The main emulation calls during
picture decompression still took 6.46 ms in standalone Wasm. The phone
measurements above predate this change.

## Forward VDP1 bank-color rows

The one-to-one row loop handled an average of 166,663 dots per field in
the selection window. It used about 0.29 ms of the native board's
2.53 ms per field. The movie averaged 151,571 such dots and 0.26 ms.
Both windows used forward rows of four-bit or eight-bit bank indices.

For an unclipped run of at least 12 dots, draw the remaining indices
from the latched character word, then consume whole words from VRAM.
Each whole word supplies at least two clocks for the overlapping fetch.
Keep the following word latched, even when the read wraps to address
zero. Short initial overlaps, partial tails, runs crossing the end of
VRAM and other modes retain the individual dot path. The final dot
still goes through the ordinary row completion logic.

Across three paired runs, median mean board time per field fell from
2.53 to 2.32 ms natively and from 3.17 to 2.85 ms in standalone Wasm
in the selection window. Movie times fell from 3.68 to 3.49 ms and
from 4.44 to 4.15 ms respectively. The BIOS logo had no qualifying
rows. The story picture decompression interval still took 6.18 ms
per field in standalone Wasm before throttling.

## Four-bit VDP2 tile lines

The portrait dialogue averaged about 261,000 normal screen lookups per
field. These cost about 2.08 ms of the 4.65 ms spent replaying a field
on the native video owner. The common case was a four-bit tile screen
with a unit horizontal increment.

Resolve the scroll origin, vertical mosaic group, palette offset and
transparency once per rendered span on eligible screens. Quantize
horizontal mosaic using the absolute display column. A register change
between spans therefore takes effect even within a mosaic group. Keep
the per-dot tile, color, priority and special-function decisions. Windows,
line and cell scroll, bitmap modes, high resolution and scheduled fetches
keep their existing paths.

In three paired runs the median mean native replay time in that window
fell from 4.65 to 2.72 ms per field. A separate Wasm replay measured
5.76 and 3.91 ms. These timings exclude emulation on the producer,
audio and presentation.

## Consecutive zero instructions in relaxed Sound

In the story scene the SCSP averaged 69 zero program words in the first
124 cycles of each sample. About 59 of these followed another zero word.
A zero word still writes the accumulator and consumes a pending memory
read. The accumulator result depends on TEMP, DEC and the fraction.
None of these changes between successive zero words within one sample.
Two steps cover both delayed read stages.

Within an uncontested range, retire the first two zero words in sequence.
Keep every PCM grant and completion. Resume DSP execution on the next
live instruction and restart the count at each range boundary. PCM updates
the slot mixer but cannot wake a quiescent DSP in this interval. A sample
boundary or an opportunity to write registers ends the interval. Refresh,
DMA, reset and potential faults retain the ordinary arbitration path.

Across three paired runs, median mean Sound time per story field fell from
2.16 to 1.98 ms in standalone Wasm. A native comparison measured 2.01 to
1.62 ms. A repeat using the same build directory for both versions measured
2.02 to 1.93 ms. The native savings varied considerably. Main still took
about 6.2 ms per field in standalone Wasm during picture decompression.

## Retained block transfers into VDP1 RAM

Three continuous runs on a Pixel 7a at c7a69d6 reported audio underflows
just before character selection. The fixed selection window starts after
the transfer. A separate instrumented run measured 74.8 ms per field in
the board Worker across the two affected fields. The corresponding local
replay started 7,424 and 3,867 SH-2 DMA units of 16 bytes each, from low
Work RAM to VDP1 command and texture RAM.

Relaxed playback can use the existing low RAM block plan for this port.
The plan records the end of the reads so only the clocks spent writing
charge VDP1. Each completed halfword reaches RAM at its original clock.
The write request and its acceptance both invalidate idle-loop reuse,
and acceptance still notifies the issuing DMA monitor. The remaining
buffered writes use ordinary arbitration. Framebuffers, device registers
and mirrored VDP1 destinations stay outside this plan.

In three paired runs the two fields averaged 14.14 then 7.13 ms each on
the native board thread and 18.65 then 8.77 ms in standalone Wasm, taking
the median of the per-run means. A second native build comparison measured
14.59 then 7.60 ms. Sound runs on a separate owner. Native story Sound
time varied with the build, rising from 1.59 to 1.92 ms in the first pair
of builds and falling from 2.01 to 1.94 ms in the second. Standalone Wasm
story Sound time was 1.93 then 1.94 ms. No input or audio scheduling
parameters changed.

In three continuous paced Chrome runs per build at 2.7×, the upload
started between fields 7,436 and 7,495. Over fields 7,101 through 7,500
the median peak board time fell from 55.7 to 24.7 ms and the median
maximum presentation gap from 43.8 to 18.0 ms. The three new maxima
were 19.5, 18.0 and 18.0 ms. This measures the transition in Chrome.
The phone was disconnected before the change could be tested on it.
The earlier word transfers to VDP2 and the BIOS logo still miss the
pacing target.

## SH-2 load dependencies at instruction issue

Related to #288 and #17. In a playback Worker profile, the direct CPU
loop accounted for about 68% of active time during the BIOS logo and
62% during the opening movie. Both include fetch and operand accesses.
The instruction table already held two register-use masks for EX. Only
ordinary MOV loads can forward store data. STS from MACH or MACL and
LDS.L to PR must select the other mask.

The preceding instruction now supplies a single bit index into the two
masks. Index zero always reads zero. A split fetch still consumes the
interlock. The exhaustive table check covers all 65,536 opcodes, both
fetch states and all 35 indices against the literal issue rules.

For 20.48 million dependency checks on synthetic instruction words, the
median of nine Chrome 159 trials fell from 22.7 to 11.3 ms. Across three
paired 9,450-field runs, the median of the per-run means in standalone
Wasm fell from 3.187 to 3.145 ms per field. Native time was essentially flat
at 2.580 and 2.579 ms. At throttle 2.7 the logo still had 25, 14 and 20
presentation gaps above 20 ms in three independent Chrome launches.
This change does not adjust input sampling, audio or presentation timing.

## SH-2 region compilation in relaxed Wasm playback

Related to #288 and #17. In the web build the master SH-2 can run
dynamically compiled Wasm during a relaxed slice. The exact scheduler,
native builds, the slave CPU and short or interrupt-sensitive runs keep
their existing execution paths. Input sampling, audio settlement,
presentation and queue limits are unchanged.

The compiler needs repeated work to recover its startup cost. At a
completed field boundary the board compares retired instructions with
direct instruction fetches and reads that missed or bypassed the cache.
It admits a run after 64 consecutive fields with at least 131,072 retired
instructions and fewer than one such external access per 64 instructions.
A sound yield leaves the sample open. An isolated burst followed by a
change of workload previously caused a series of expensive compilations
as execution moved into cold code. A 32-field trial still admitted two
short bursts during startup. Raising the threshold avoided those bursts
and preserved compilation through the much longer video workload.

A worker receives copies of instruction lines, issue metadata and layout
constants. It emits code for scalar operations, branches, delay slots,
multiplication and memory accesses. A private table links at most 4,095
nonzero slots. When full it still accepts replacements and resolves warm
addresses after dispatch-map collisions. Every linked entry checks the instruction cache tag and
contents before issue, even if a different machine supplied the code.
A worker failure or missing Wasm tail calls leave the interpreter available.
No compiled code or guest words are persisted.

Generated code runs synchronously against one borrowed CPU and bus. It
checks the remaining slice time, accounts for load interlocks and multiplier
latency, and preserves the retained instruction halfword. Stores need a
real bus reservation before generated code can extend a sequence of
native-width writes in the same 1 KiB window. A cache miss or other
external access revokes that permission. The bus sees posted writes and
occupancy before callbacks or return. A device or on-chip access returns
to the ordinary path before issue. For a short backward branch the idle
test compares PC, the general registers, SR, PR, GBR, MACH, MACL and the
write count. Reusing an iteration across slices still requires the existing
full CPU comparison and bus checks in the scheduler.

After building the web package, run `node --test scripts/sh2-regions.test.mjs`.
The original reset programs exercise linked entries, a guest modifying
its own instructions, interrupted loops, conditional delay slots, cache
misses and a multiply immediately followed by a result read. The tests
compare registers, clocks, memory and audio with compilation disabled and
require generated instructions, direct stores and a failed code guard.
Other cases exercise a full link table and the compatible package without
tail calls. Native tests cover address decoding, instruction dependencies
and the bus protocol for a sequence of generated writes.

### Measurements against ea85682

Three 9,450-field runs per build used the same controller input. The
median of the mean board times fell from 3.075 to 2.944 ms per field in
standalone Wasm and from 2.530 to 2.463 ms in native. Only the web build
runs generated code. The native result includes the shared operand
decoder change.

The paced comparison used Chrome 159, the normal player with an
AudioWorklet and three independent launches per build and window at
`--throttle 2.7`. The benchmark server models compiler Worker occupancy
by adding a proportional delay after each job. A module can reach the
player before that delay, so the first response latency is unscaled.
Generated code executes inside the measured playback export. Local
observation recorded presentation intervals, Worklet rates and board
durations. Each cell gives control and candidate medians.

| Window | Mean board ms | Fields/s | Gaps >20 ms |
| --- | ---: | ---: | ---: |
| BIOS logo | 11.957 → 11.948 | 59.859 → 59.858 | 24 → 21 |
| Chunsoft | 12.199 → 12.317 | 59.805 → 59.803 | 1 → 0 |
| Title | 10.723 → 9.818 | 59.814 → 59.818 | 0 → 0 |
| Movie | 11.220 → 9.447 | 59.829 → 59.862 | 0 → 0 |
| Selection | 7.818 → 7.899 | 59.815 → 59.815 | 0 → 0 |
| Story | 8.353 → 8.608 | 59.814 → 59.815 | 0 → 0 |
| Chaos Seed | 7.796 → 7.809 | 59.816 → 59.815 | 0 → 1 |

Both builds had 71 gaps above 20 ms across their 21 windows, zero above
33.0 ms and a minimum Worklet rate of 1.00. The maximum gap rose from
24.3 to 29.2 ms. Both met the tighter pacing target in 18 of 21 launches.
All logo runs missed the 1% limit. Logo counts were 18, 25, 24 and
23, 21, 20 respectively. Across the same 300 fields in all 18 Machi
launches per build, including warmups, the median was 21 on both. At
3.5× the three logo trials gave median rates of 58.89 and 58.90 fields/s
and 24 and 22 gaps. Stable logo pacing and the phone target remain open.

The compiler retired about 98,000 instructions per title field and
152,000 per movie field. It stayed inactive during the measured logo
and story windows. The picture transition at fields 9,237–9,269 took
15.636 and 15.391 ms per field, with zero gaps above 20 ms in the
median run. Across all 9,450 fields including warmup, mean board time
fell from 9.269 to 8.711 ms per field. Completed presentations had
72, 76 and 100 gaps over 20 ms on the control and 73, 86 and 83 on the
candidate. Median counts over 33 ms were 12 and 13. The measured gain is
in execution time. Presentation intervals still vary.

The native and compiled Wasm runs each matched the relaxed reference
for 12,000 story, 4,500 intro and 11,000 Chaos Seed fields using CPU
instruction counts, sampled video signatures and PCM hashes. All three
Wasm routes executed generated code. Further Wasm replay checks matched
the current relaxed RGB hashes for 26,805 frames across five routes.
Native fast and exact comparisons retained the existing 36 selection
differences, zero fade flashes and one dark field at 9,392. Shining
Force III and Code R reached their gameplay windows in both modes.

### Direct multiply and paired MAC.L reads

The BIOS logo alternates between fields with different amounts of
multiply and accumulate work. The region compiler stays off here. In
the direct tier, the end of a multiplier operation is one clock after
its base execution states and load interlock. There is no scheduled
fetch split or memory stretch. STS and CLRMAC still wait for the prior
operation without issuing a new result. MAC.L can look up both operands
under one cache borrow. Both must hit before publishing either
replacement update. A miss takes the ordered bus path for both reads.

Compared with `094dc0d`, the median per-run mean over 9,450 fields fell
from 2.958 to 2.934 ms in standalone Wasm and 2.482 to 2.446 ms on native
across three runs per build. Logo times fell from 4.260 to 4.067 ms in
Wasm and 3.453 to 3.371 ms on native. The paced Chrome 159 comparison
used the same windows and 2.7× slowdown as above.

| Window | Mean board ms | Fields/s | Gaps >20 ms |
| --- | ---: | ---: | ---: |
| BIOS logo | 11.997 → 11.452 | 59.853 → 59.859 | 17 → 20 |
| Chunsoft | 12.614 → 12.461 | 59.804 → 59.804 | 1 → 1 |
| Title | 9.859 → 9.954 | 59.814 → 59.814 | 1 → 0 |
| Movie | 9.779 → 9.505 | 59.861 → 59.785 | 0 → 0 |
| Selection | 7.982 → 8.267 | 59.816 → 59.814 | 0 → 1 |
| Story | 8.424 → 8.315 | 59.815 → 59.815 | 0 → 0 |
| Chaos Seed | 8.170 → 8.263 | 59.815 → 59.814 | 2 → 0 |

Both builds passed 18 of 21 launches, all except the logo. Worklet
stretch stayed at 1.00. Across the scored windows, gaps over 20 ms
rose from 63 to 68, none exceeded 33.0 ms and the maximum changed
from 29.1 to 29.2 ms. Including warmup in all 18 Machi launches per
build, the same 300 logo fields had 339 and 324 gaps over 20 ms.
The 9,450-field continuous route took 8.695 and 8.708 ms per field
in paced Chrome with 68 gaps over 20 ms in both median runs. The
picture transition took 15.885 and 15.552 ms per field.

Three more paired logo runs at each throttle gave six dedicated launches
per build. At 2.7× the median gap count over 20 ms rose from 17 to 22.
Across all 21 logo samples including warmups the median stayed at 19,
with 404 and 402 total gaps and none above 33.0 ms. Median board time
fell from 12.099 to 11.592 ms. At 3.5× the six-run median rate rose
from 58.31 to 59.19 fields/s and gaps over 20 ms fell from 35 to 19.5.
The control had one gap above 33.0 ms and the candidate had two under
this heavier load. Neither met the pacing target. These measurements
show lower logo execution cost. They do not establish smoother playback
or physical Pixel 7a performance.

Native and JIT-enabled Wasm matched the same 27,500 reference fields
each. The extra 26,805 Wasm RGB hashes and all ten native fast and exact
runs matched their controls. New tests compare every supported direct
multiply encoding at seven ready times and verify cache replacement
order and miss fallback on both CPUs.

### Earlier replay with an empty presentation queue

During the BIOS logo, alternating fields can leave the renderer idle
even as the board approaches its deadline. A later section spends
about 7 ms replaying video after a shorter board update. If the last
presentation has already drained when advancement starts, use the
previous renderer receipt to decide whether to send the one allowed
prefix earlier. After at least eleven Sound yields, a renderer idle for
at least 1.5 ms at the start can resume 14 ms after its last receipt.
A previous replay over 5 ms can instead start the next replay up to
3 ms earlier. The original deadline always applies, even before those
yields. Input sampling, presentation, pacing, queue limits and the
ordered field marker are unchanged.

Three independent launches per build and window compared this policy
with `e4a3445` at 2.7× in Chrome 159. The table gives medians for the
specified field ranges, aligned by field number from the start of each
run. Four launches started the benchmark counter one field late. Using
the counter directly gave the same gap counts and pass decisions.

| Window | Mean board ms | Fields/s | Gaps >20 ms |
| --- | ---: | ---: | ---: |
| BIOS logo | 11.365 → 11.292 | 59.854 → 59.848 | 20 → 9 |
| Chunsoft | 12.161 → 12.163 | 59.802 → 59.805 | 0 → 0 |
| Title | 9.619 → 9.629 | 59.849 → 59.815 | 0 → 0 |
| Movie | 9.298 → 9.235 | 59.858 → 59.785 | 0 → 0 |
| Selection | 7.758 → 7.792 | 59.847 → 59.849 | 0 → 0 |
| Story | 8.192 → 8.119 | 59.816 → 59.814 | 0 → 0 |
| Chaos Seed | 7.749 → 7.720 | 59.852 → 59.815 | 1 → 0 |

Each build passed 18 of 21 launches. The three logo runs went from
22, 20 and 16 gaps over 20 ms to 9, 7 and 9, still above the limit
of three. Across all scored windows the total fell from 62 to 27.
No gap exceeded 33.0 ms, the maximum fell from 29.2 to 29.1 ms and
Worklet stretch stayed at 1.00. Across all 18 Machi launches per
build, including warmup, the logo had 353 and 168 gaps over 20 ms.
The median mean time from applying input to completing the draw in
those fields fell from 14.716 to 14.200 ms. This measures software
timing only.

In the continuous 9,450-field route, median board time changed from
8.441 to 8.422 ms and mean time from input application to drawing from
30.667 to 30.660 ms. Median gaps over 20 ms fell from 71 to 53. Gaps
over 33.0 ms rose from 12 to 13, all in the first 1,500 fields.
The story picture transition took 15.206 and 15.158 ms per field
with no gaps above 20 ms.

At 3.5× the first three logo launches per build had 12 and 14 gaps
over 20 ms by the median run. With six more launches each the medians
were 10 and 13, totals 97 and 112 and maximum gaps 24.8 and 23.8 ms.
Field-aligned median rates were 59.724 and 59.732 fields/s. In a
separate diagnostic the earlier transfer triggered in only two of 900
logo fields at 3.5× and 137 of 300 at 2.7×. This leaves the cause of
the higher stress count uncertain. Stable pacing and physical Pixel 7a
performance remain open.

Both Wasm binaries and the generated bindings matched the control
byte for byte. Native and JIT-enabled Wasm matched all 27,500 reference
fields each. Forcing a flush at the eleventh yield in 27,158 fields
with the same Wasm preserved all records with no early completion.
The extra 26,805 RGB hashes and ten native compatibility runs matched.

### Retain completed Work RAM words for VDP2 DMA

During startup, a single field can issue nearly 40,000 SH-2 DMA word
reads from Work RAM followed by buffered VDP2 VRAM writes. After the
physical beat completes, relaxed playback can retain its sampled word
and request the write directly. The channel, endpoints, access width
and outstanding journal must still describe that same read. The logical
read reaches the issuing processor's bus monitor once. The scheduled
write still determines byte order, acceptance, interrupt and drain
timing. Each unit goes through arbitration. Exact playback keeps the
ordinary read path.

Against `2b0291a`, the mean board cost of fields 1,107–1,113 fell
from 13.834 to 11.834 ms on native and 18.679 to 15.138 ms in
standalone Wasm, taking the median of three runs per build. In 15
paced Chrome 159 launches per build at 2.7× that include this part of
startup, the median mean fell from 45.214 to 37.043 ms. The median
maximum gap there fell from 48.2 to 41.1 ms. All seven gaps still
exceeded 33.0 ms in every launch. Across fields 1,107–1,150 the
median number of fields reporting Worklet stretch below 1.00 fell
from 20 to 17. Startup still interrupts playback.

The primary comparison used three independent launches per build
per scored window. Medians use the requested field numbers. Using
the player counters gave the same gap counts and pass decisions.

| Window | Mean board ms | Fields/s | Gaps >20 ms |
| --- | ---: | ---: | ---: |
| BIOS logo | 11.511 → 11.415 | 59.827 → 59.847 | 14 → 11 |
| Chunsoft | 12.197 → 12.258 | 59.804 → 59.859 | 0 → 1 |
| Title | 9.645 → 9.691 | 59.815 → 59.815 | 0 → 0 |
| Movie | 9.327 → 9.292 | 59.860 → 59.858 | 0 → 0 |
| Selection | 7.801 → 7.803 | 59.815 → 59.814 | 0 → 1 |
| Story | 8.168 → 8.199 | 59.831 → 59.832 | 0 → 0 |
| Chaos Seed | 7.894 → 8.283 | 59.816 → 59.816 | 1 → 2 |

Both builds passed 18 of 21 launches. Only the logo exceeded its
limit. Total gaps over 20 ms fell from 50 to 43. None exceeded 33.0 ms,
the maximum changed from 28.8 to 29.1 ms and Worklet stretch stayed
at 1.00. At 3.5× the median logo rate changed from 59.715 to 59.673
fields/s with 14 and 12 gaps over 20 ms respectively.

Three further paired launches of Chaos Seed and story all passed.
Over six launches each, Chaos Seed measured 7.880 and 7.865 ms with
7 and 11 total gaps over 20 ms. Story measured 8.197 and 8.242 ms.
For the continuous 9,450 fields the medians were 8.508 and 8.533 ms,
59 and 62.5 gaps above 20 ms, 14 and 12.5 above 33.0 ms and 47.55 and
44.75 ms maximum gap. The picture transition measured 15.264 ms in
both builds. The gain is concentrated in the upload. Stable 60 fps
on a physical Pixel 7a remains unverified.

Native and JIT-enabled Wasm matched 27,500 reference fields each.
The 26,805 additional Wasm RGB hashes and ten native compatibility
runs matched their controls. Per-clock tests on both processors compare
burst and cycle-steal transfers, including bus monitoring, interrupts,
controller disable and source changes between read and write.

## Regroup hot SH-2 calls in the Wasm recompiler

Related to #288 and #17. A hot call can leave the current module
even when the next line is already compiled. This tier groups up to
14 frequently entered instruction lines in a new module. Returns and
indirect branches can reach another member by a direct branch after
checking the actual destination. The receiving code still checks the
cache tag and all instruction bytes.

Sampling starts after 61,440 entries. The dispatcher records 4,096
entries per 65,536 calls, with a minimum of 48 hits per line. The
worker accepts one regrouping job at a time. A mutable Wasm global
holds a guest JSR address as a hint. A constant-space vote picks one
candidate. The hint cannot select a host function or address guest RAM.
The generator may start an additional trace partway through a line at
that predicted callee.

Before issuing a predicted JSR or RTS, the trace checks the live
register or PR. A mismatch exits before committing any effect of
the instruction, including cache replacement state. A taken delayed
conditional exits at the slot with its target and interrupt inhibition
preserved. Existing deadlines and single-instruction exits still apply.

The compiler checks the copied instructions against its current lines.
The dispatcher checks them again before replacing existing link slots.
The same set of addresses does not trigger another compilation on its
own. If a line is later replaced or the most frequent callee changes,
this can miss an optimization until the set changes. It avoids repeated
rebuilds when inlined calls stop contributing samples.

Two original fixtures exercise four call sites, a changing callee,
delayed conditional exits and a callee that writes PR before RTS.
Both compare registers, instruction counts, pending branches, clocks
and PCM with the interpreter after each field. Locally removing the
JSR guard caused both fixtures to diverge. Removing only the RTS
guard caused the PR overwrite case to diverge.

The release Wasm binary is byte-identical to 60d9730. The change is
in the JavaScript generator and the Wasm it emits at run time. Native
playback stays on the same execution path. No changes were made to
field deadlines, input sampling, buffering or audio.

Three independent launches per build measured standalone board time
against 60d9730. Values are medians of per-run means in ms per field.
The largest measured gain was in the movie.
Native differences indicate run-to-run variation.

| Window | Native | Wasm |
| --- | ---: | ---: |
| Logo | 3.374 → 3.395 | 4.086 → 4.055 |
| Title | 3.148 → 3.167 | 3.559 → 3.443 |
| Movie | 3.111 → 3.134 | 3.303 → 3.088 |
| Picture transition, fields 9,237–9,269 | 4.867 → 4.846 | 5.805 → 5.773 |
| Fields 61–9,450 | 2.442 → 2.452 | 2.927 → 2.881 |

Over fields 3,001–4,500, Wasm board time fell from 3.782 to 3.438 ms.
The three runs measured 3.782, 3.848 and 3.750 ms before and 3.420,
3.511 and 3.438 ms after. In the differential run, the JIT executed
about 99,800 instructions per field in the title and 151,100 in the
movie across both compilation tiers. It did not execute during the
logo or the picture transition.

Paced Chrome 159 at 2.7×, three independent launches per build per
scene. Values are medians for 60d9730 and the new generator. The gap
thresholds in the last two columns are in milliseconds.

| Scene | Board ms | Fields/s | Gaps >20 | Gaps >33.0 |
| --- | ---: | ---: | ---: | ---: |
| BIOS logo | 11.218 → 11.300 | 59.833 → 59.842 | 6 → 11 | 0 → 0 |
| Chunsoft | 12.191 → 12.108 | 59.804 → 59.862 | 0 → 0 | 0 → 0 |
| Title | 9.647 → 9.426 | 59.815 → 59.883 | 0 → 0 | 0 → 0 |
| Movie | 9.264 → 8.851 | 59.823 → 59.858 | 0 → 0 | 0 → 0 |
| Selection | 7.766 → 7.729 | 59.815 → 59.815 | 0 → 0 | 0 → 0 |
| Story | 8.189 → 8.176 | 59.832 → 59.814 | 0 → 0 | 0 → 0 |
| Chaos Seed | 7.760 → 7.740 | 59.815 → 59.815 | 1 → 1 | 0 → 0 |

Both builds passed 18 of 21 launches. Total gaps over 20 ms rose from
27 to 30. The largest gap rose from 23.6 to 24.9 ms. Worklet stretch
stayed at 1.00 in every scored window. The logo missed the gap limit
on every launch. Across all 18 Machi launches per build, including
warmups, the logo had a median of eight gaps over 20 ms on both builds,
145 and 155 total and none over 33.0 ms. At 3.5× the three dedicated
logo trials measured 59.658 and 59.731 fields/s with median gap counts
of 11 and 10. Six more paired logo launches at 2.7× brought the
dedicated sample to nine per build. The median gap counts over 20 ms
were 9 and 10, with 79 and 83 total. None exceeded 33.0 ms.

Over three continuous 9,450-field runs per build, median board time
fell from 8.474 to 8.375 ms, gaps above 20 ms from 77 to 55 and gaps
above 33.0 ms from 14 to 12. The median maximum gap fell from 49.7
to 45.2 ms. Mean software time from input sampling to presentation
measured 30.652 and 30.646 ms by the median run. The picture transition
still required 15.152 and 15.245 ms of board time per field. The final
build has no physical phone measurement. Stable 60 fps remains open.

Native and JIT-enabled Wasm each matched all 27,500 reference fields
by SH-2 instruction counts, sampled image signatures and PCM hashes.
All three Wasm routes ran generated code. Another 26,805 full RGB hashes
matched. In ten native fast and exact runs, Shining Force III and Code R
reached gameplay. The selection comparison retained its 36 differences,
the fade had no flashes and Chaos Seed retained the dark field at 9,392.

## Reuse unchanged VDP2 scanlines in relaxed video replay

Related to #288 and #17. At HBlank the video worker can reuse a complete
progressive line if the renderer has yet to draw any of its dots. It
compares the registers, TV region, line-start table latches and all
1,024 bytes of the corresponding 16-bit VDP1 front row. A changed VRAM
or CRAM byte invalidates every row. An identical write still flushes
the beam. Before reuse is enabled, writes copy their data directly.

The first observation records inputs. The next identical observation
records the rendered pixels, horizontal gradation history and held
display words. Further matches restore all three. A width change can
restart scanout on the same line after a VRAM write. In a regression
test, restoring only pixels and gradation history changed a held red
dot to green. The next line sees the updated dot in both cases.

Clock resets and line-rendering switches discard eligibility. Clocked
reads, partial lines, size transitions, interlace, rotation screens and
existing display-port words take the regular path. Each renderer holds
at most 256 rows. It still consumes the journal in order. CPU and device
clocks, audio settlement, input sampling, queue capacities and presentation
deadlines are unchanged.

Reusing the second appearance of a two-field animation made rendering
cost alternate sharply. A third appearance avoids that pattern.
Short startup intervals still led to uneven presentation in trials with
a 64-field threshold. The renderer now enables reuse after 256 consecutive
fields with display enabled and no partially scanned visible line. It
disables reuse after 256 consecutive fields with a blank or partly
scanned line. Enabling or disabling clears all valid bits. The threshold
only controls when to try reuse. The checks on each line still apply.

### Replay cost

Compared with 4c6eac2, mean video replay time over fields 61–9,450
fell from 2.296 to 1.092 ms in standalone Wasm and from 1.735 to
0.812 ms on native, taking the median of three runs per build. Board
time changed from 2.982 to 2.987 ms in Wasm and from 2.520 to 2.533 ms
on native. The harness runs these stages serially. The browser runs
them on separate workers.

### Paced desktop trials

Paced desktop Chrome 159 at 2.7×, with three independent launches
per build and scene. Each entry shows the median for 4c6eac2 and
the median with reuse. The video column is the fraction of time the
video worker was busy. Maximum gaps are in milliseconds.

| Scene | Video busy (%) | Fields/s | Gaps >20 ms | Gaps >33.0 ms | Max gap |
| --- | ---: | ---: | ---: | ---: | ---: |
| BIOS logo | 21.5 → 20.6 | 59.842 → 59.831 | 7 → 9 | 0 → 0 | 22.0 → 22.4 |
| Chunsoft | 20.3 → 20.4 | 59.807 → 59.858 | 1 → 0 | 0 → 0 | 20.4 → 19.7 |
| Title | 31.0 → 11.9 | 59.851 → 59.815 | 0 → 0 | 0 → 0 | 19.1 → 18.1 |
| Movie | 32.9 → 11.7 | 59.860 → 59.783 | 0 → 0 | 0 → 0 | 19.1 → 18.8 |
| Selection | 28.4 → 18.5 | 59.815 → 59.815 | 0 → 1 | 0 → 0 | 19.7 → 23.0 |
| Story | 32.8 → 9.8 | 59.815 → 59.814 | 0 → 0 | 0 → 0 | 19.2 → 17.9 |
| Chaos Seed | 51.4 → 12.9 | 59.815 → 59.813 | 1 → 1 | 0 → 0 | 23.1 → 23.2 |

Both builds passed 18 of 21 scored launches. The logo missed the
20 ms limit in every run. There were 33 → 34 gaps over 20 ms in all,
none over 33.0 ms and worst gaps of 29.2 → 27.1 ms. Worklet stretch
held at 1.00 in every scored window. At 3.5× the logo still missed
the target, with median counts of 15 → 16 gaps over 20 ms. Across
all 18 launches of this title at 2.7×, including the warmup portions,
the logo had 201 → 180 gaps over 20 ms and none over 33.0 ms.

In three continuous runs of 9,450 fields the median counts were
64 → 59 over 20 ms and 13 → 16 over 33.0 ms. All of the latter
occurred during startup. Across all 15 launches reaching field 1,860,
the first 1,860 fields had 200 → 198 gaps over 33.0 ms in total, with
a median of 13 each. Mean software time from input sampling to
presentation measured 30.626 → 30.648 ms by the median continuous
run, with the same 35.1 ms 95th percentile.

These measurements use one complete rerun. A previous set was stopped
when host load rose mid-run. The unchanged control dropped to 34.1
fields/s in the logo. No results from the interrupted set are pooled
with the new set.

### Compatibility

Native and JIT-enabled Wasm each matched 27,500 reference fields by
SH-2 instruction counts, sampled picture signatures and PCM hashes.
All three Wasm routes executed generated code. Another 26,805 RGB
hashes matched. Ten native fast and exact runs confirmed gameplay in
Shining Force III and Code R, the same 36 selection differences, no
fade flashes and one inherited dark field at 9,392 in Chaos Seed.

### Instrumented Pixel 7a trials

Six pairs used the same Chrome player on one USB-connected Pixel 7a.
Temporary workers ran the release Wasm and compiler factory with timing
hooks. Each launch used the same inputs and display, with the AudioWorklet
running at zero output volume and save writes disabled. The order varied.
Five sets also included a third build from before #336. The sixth set
completed both builds below before the unrelated control was interrupted.

Each entry shows the median for 4c6eac2 and the median with reuse. Counts
use strict gap thresholds and can have half units with six runs. The
continuous sample covers fields 61–9,630. These trials did not cover
Chaos Seed on the phone.

| Scene | Fields/s | Gaps >20 ms | Gaps >33.0 ms |
| --- | ---: | ---: | ---: |
| BIOS logo | 39.70 → 38.91 | 220 → 219 | 28 → 30 |
| Chunsoft | 34.32 → 34.01 | 255 → 255 | 144.5 → 140 |
| Title | 31.09 → 34.44 | 522 → 470 | 287 → 221 |
| Movie | 33.57 → 40.34 | 509 → 387 | 194.5 → 44 |
| Selection | 38.83 → 43.97 | 432 → 341.5 | 60.5 → 54.5 |
| Story | 37.18 → 48.99 | 1,081.5 → 368.5 | 181 → 135.5 |
| Picture transition | 22.62 → 25.68 | 33 → 33 | 33 → 29.5 |
| Continuous | 37.70 → 43.96 | 7,576 → 4,704.5 | 1,733.5 → 1,113.5 |

Every pair improved continuous throughput, by 3.53 to 7.00 fields/s.
The median maximum gap was 111.3 → 109.6 ms. Rates varied considerably
even with a normal thermal status at the start. Neither build sustained
60 fps and both reached a minimum stretch rate of 0.25.

Startup remains a concern. Over fields 61–1,860 the median rate changed
from 40.94 to 40.71 fields/s. Median audio underflow counts over the
whole run rose from 8,768 to 9,408 samples. Three pairs improved and
three worsened. The median of the paired changes was −384 samples.
All six runs with reuse reported zero additional underflow after field
1,860. Neither build reported audio drops. These results leave startup
audio quality unresolved.

In a separate instrumented native run with matching instruction counts,
reuse became eligible at field 2,740. The first hit was at field 2,743
and there were 1,254,873 hits through field 9,450. The startup samples
precede that first hit. This does not exclude costs from checking
eligibility or differences in compilation before reuse starts.

## Longer relaxed slice (256 clocks)

The relaxed scheduler ran each CPU for 128 reference clocks before the
devices caught up: 3,510 slices per NTSC field. The slice is now 256 clocks,
about 1,755 per field. The remote Sound owner follows the same length, so
its result still equals Main's local recomputation.

An earlier trial (see "Direct tier" above) saved under 5% and was dropped.
Since then the CPU side has become cheaper, and the fixed work per slice is
a larger share.

### Why not event-driven stops instead

A prototype let a CPU run on after a device access unless a recheck was
needed (SCU DMA, CPU reset, standby, UBC tier, a DMAC holding the bus). It
was bit-identical to main and cut CPU run entries by 50–69% per field.
Main-thread time changed by −3% to +1%. Leaving and re-entering the CPU
loop is cheap; the per-slice device advance is what costs.

### Measurements

Per-field main-thread time of the release Wasm (non-PGO, remote Sound
excluded), Machi with the story route, minimum of four runs per field on an
M4 Max under Node:

| Scene | 128 clocks | 256 clocks | Change |
| --- | ---: | ---: | ---: |
| BIOS logo | 4.05 ms | 3.82 ms | −5.7% |
| Chunsoft logo | 4.47 ms | 4.07 ms | −8.9% |
| Book menu | 3.09 ms | 2.49 ms | −19.5% |
| Guide text | 2.15 ms | 1.76 ms | −18.2% |
| Story | 2.06 ms | 1.67 ms | −18.7% |
| Picture transition | 5.57 ms | 5.09 ms | −8.5% |

On a Pixel 7a (Chrome 159) both builds ran in one Worker and alternated
field by field, so they shared the thermal state. One run, before the Sound
owner's step was matched: −6.0%, −10.1%, −16.4%, −20.9%, −21.1% and −9.8%
for the same scenes. Absolute times in that setup are not comparable with
the player.

In guide text and story both CPUs retire about 17% fewer instructions. Those
are polling iterations: pictures sampled every 60 fields after field 4,500
were identical at the same field.

### Compatibility

Timing changes, so results are not bit-identical to the 128-clock slice.
Six local retail routes ran in relaxed mode with the remote Sound owner and
were compared with main:

| Route | Fields | Same picture at the same field | Within ±10 fields |
| --- | ---: | ---: | ---: |
| Machi story | 14,000 | 91.7% | 99.4% |
| Machi text fades | 14,000 | 91.9% | 99.4% |
| Code R | 7,500 | 78.9% | 98.7% |
| Shining Force III | 9,300 | 72.1% | 75.9% |
| Chaos Seed | 14,000 | 73.1% | 95.3% |
| Virtua Fighter 2 | 9,000 | 20.0% | 23.0% |

- Every route reached the same scenes as main in pictures sampled every 120
  fields. Virtua Fighter 2 plays normal matches whose course differs, as
  expected when timing shifts by a few fields.
- Shining Force III's town scene differs in about 8% of pixels with the
  camera at rest: a few textured polygons are shaded slightly lighter. Both
  pictures are coherent and the cause was not traced. Agreement
  with the exact scheduler's frames there fell (43% → 28% of fields within
  ±3), so this route no longer matches exact as often as before.
- Fade flashes and dark fields: the same counts as main on every route,
  and none on the Machi fade and Chaos Seed routes.
- Audio: equal sample counts (±7 frames), the same number of silent runs
  and comparable click counts. It was not judged by ear.
- Machi's relaxed-versus-exact agreement is unchanged (95.7% of fields
  within ±3 on the fade route).

Coarser interleaving is inherent: interrupts are sampled at slice starts, so
their worst-case latency doubles to about 256 clocks. With TVMD bit 2 set
(31 kHz modes) HBlank lasts 144 or 212 main clocks and can now fall wholly
inside one slice, so a guest polling TVSTAT for HBlank there can miss
lines. Ordinary modes keep HBlank longer than a slice.

Chaos Seed first hung during boot with the longer slice. The cause was the
SMPC model, not the slice: an unanswered INTBACK status continuation kept
SF set forever (#338). With that fixed the route runs as on main.

The browser suite was not run locally for this change.

## Three per-field costs outside the SH-2 (#341)

A line-level profile of the Machi logo scenes against a faster reference
emulator showed several small costs that are not SH-2 execution. Three of
them were removed without changing any result.

- **Sound transfer check.** The delta and snapshot packets between Main and
  the remote Sound owner end in a checksum that was computed one byte per
  multiply, on both sides. It now takes eight bytes per multiply. The
  packets are same-build transfers; no stored format carries the value.
- **68000 prefetch queue.** The two-word queue stored two optional entries
  that every fetch shifted; it is now a length and two words. The queue's
  behaviour, including a stale prefetched opcode after a write, and its
  transfer form are unchanged.
- **Sound RAM words.** A word access to Sound RAM decodes the DRAM address
  once instead of once per byte.

A fourth candidate, joining adjacent VDP2 VRAM writes into one video
journal command, was dropped: every recorded write is preceded by a flush
command, so two writes are never adjacent in the journal.

### Measurements

Machi story route, relaxed mode with the remote Sound owner, M4 Max.
Native: Main + Sound + renderer thread time per field, minimum of three
runs. Wasm (Node): Main + Sound owner time per field, minimum of three runs
per field; the renderer is not included.

| Scene | Native before | Native after | Change | Wasm before | Wasm after | Change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| BIOS logo | 5.89 ms | 5.50 ms | −7% | 5.28 ms | 5.02 ms | −5% |
| Chunsoft logo | 5.60 ms | 5.18 ms | −7% | 5.05 ms | 4.82 ms | −5% |
| Book menu | 5.73 ms | 5.17 ms | −10% | 4.40 ms | 4.07 ms | −8% |
| Guide text | 3.49 ms | 3.16 ms | −9% | 3.65 ms | 3.31 ms | −9% |
| Story | 3.23 ms | 2.93 ms | −9% | 3.51 ms | 3.19 ms | −9% |
| Picture transition | 6.61 ms | 5.93 ms | −10% | 7.07 ms | 6.73 ms | −5% |

In Wasm most of the gain is on the Sound owner (−13% to −21% of its time);
Main's own time fell 0.5% to 4%. The three changes were measured together,
not one at a time. The Wasm figures were taken while the dropped journal
candidate was still compiled in; its joining branch never ran. No phone
measurement was taken.

### Compatibility

Six local retail routes (five titles, 7,500 to 14,000 fields, relaxed mode,
remote Sound owner) produce the same picture digest on every field and the
same audio bytes as main. With the journal candidate compiled in, the Wasm build's per-field picture and audio
digests over 9,272 fields of the Machi story route equal main's.

## Lean SH-2 tier (#343)

Against a faster reference emulator the largest remaining difference in
the heavy scenes is not instruction decoding but the SH-2 timing models
that relaxed playback still runs per instruction: the cache, external bus
waits, the prefetch, load-use delay and multiplier latency. `Machine::
set_lean_cpu` selects a relaxed tier without them. The library leaves it
off; the web player turns it on unless the page is opened with
`?cpu=timed` (see "Lean by default in the web player" below).

An instruction costs its execution states, one clock per memory operand,
the on-chip DMAC's cycle-steal share, and a refill charge from a small
pace map described below. The cache is bypassed while the tier is active
and treated as purged when the modelled tiers return. The exact scheduler
is unaffected.

Guest code therefore runs faster than on hardware, and three titles
depended on the difference:

- **Machi**: the master strobed the slave's input capture twice within one
  slice; the slave saw one capture. The master now stops at a strobe so the
  slave catches up before the next one. This applies to the default tier
  too and leaves all six routes bit-identical there.
- **Virtua Fighter 2**: the master started a cycle-steal DMA and read the
  destination before the DMA had written it. Memory operands now pay the
  cycle-steal share, as the modelled tier's bus accesses do.
- **Chaos Seed**: the VBlank-out handler reads VDP2's VCNT and issues
  INTBACK only once the counter has wrapped. On hardware, per-frame cache
  misses delay the read past the wrap. A 256-entry direct-mapped map of
  recently used 16-byte lines charges six clocks for a line not in it,
  which restores that pace without modelling the cache's contents.

The region compiler rechecks the instruction cache on every entry, so it
does not run in this tier. Where generated code is available, lean playback
instead hands a resident workload to it (#345, below).

### Measurements

Native, six retail routes, Main thread time per field averaged over each
sixth of the route, lean against the default tier of the same build:

| Route | Change by sixth |
| --- | --- |
| Machi story | −10% −24% −11% −14% −8% −10% |
| Machi fade | −10% −29% −12% −7% −5% −1% |
| Code R | −3% −13% −13% −9% −8% −13% |
| Shining Force III | −11% −2% −4% +2% −7% −12% |
| Chaos Seed | −4% −11% −13% −7% −10% −12% |
| Virtua Fighter 2 | −12% −14% −15% −7% −11% −15% |

Wasm (Node), Machi, Main thread time per field, minimum of three runs per
field:

| Scene | Default | Lean | Change |
| --- | ---: | ---: | ---: |
| BIOS logo | 4.08 ms | 3.04 ms | −26% |
| Chunsoft logo | 4.34 ms | 3.84 ms | −12% |
| Book menu | 2.65 ms | 3.32 ms | +25% |
| Guide text | 1.83 ms | 1.71 ms | −7% |
| Story | 1.72 ms | 1.63 ms | −5% |
| Picture transition | 5.59 ms | 4.13 ms | −26% |

The book menu is the one scene where the region compiler carries the
default tier, and lean loses there. The slowest scenes, which bound what a
phone can sustain, gain the most. No phone measurement was taken.

### Compatibility

- With the tier off, pictures and audio of the six routes are
  byte-identical to main.
- With it on, all six routes run to their end and reach the same scenes
  as the default tier in pictures sampled every 120 fields. Timing shifts:
  on the Machi fade route 39% of fields show the same picture at the same
  field and 96% within ±60 fields. Shining Force III and Virtua Fighter 2
  diverge from the default tier's frames as they already do between
  builds whose timing differs.
- Audio lengths, silent runs and loudness are comparable. Audio was not
  judged by ear.
- Entering or leaving the tier invalidates both caches' address arrays,
  so a guest reading the address array sees no valid lines afterwards.
- While the other CPU's break controller monitors external bus cycles, a
  CPU runs the default tier: lean reads make no cycles to observe.
- Only these five titles were tried. Other titles can depend on SH-2
  timing in ways the pace map does not cover.

### Hand-over to generated code (#345)

Lean interpretation beats the default tier where the guest keeps missing
the cache, and loses to the region compiler where the guest sits in a few
resident loops: Machi's book menu took 30% longer in lean than in the
default tier. In the Wasm build lean playback therefore takes turns with
generated code, choosing once per field:

- The lean tier counts the master's pace-map refills. After 64 consecutive
  fields of at least 128 Ki instructions with fewer than one refill per 32
  instructions, the next field runs the default tier and the region
  compiler, with the caches live again.
- There the existing criterion applies (at least 128 Ki instructions and
  fewer than one cache miss or cache-through access per 64). The first
  cached field mixes the two counts and is not judged; the first judged
  field that fails returns the master and the slave to the lean tier.
- The pace map is direct-mapped and overstates misses differently from
  the four-way cache, so the two can disagree. Each time the cached tier is
  rejected for missing before it has held for 64 fields, the lean tier
  waits twice as long before nominating again (up to 4096 fields); 64 held
  fields restore the first patience.
- The tier is chosen when a field starts and kept across its Sound yields.
  A change of tier drops the learned idle iterations, whose clocks belong
  to the tier that learned them.

The inputs are the master's instruction, refill and external-access
counts at field ends, so on one host the choice replays identically. It
does not depend on when a region finishes compiling: generated code and
the default interpreter must retire the same instructions and count the
same external accesses, and the region test now runs its linked-code
fixture under lean playback, where the forced interpreter has to leave
and rejoin the lean tier at the same fields as generated code. Host
capability is an input, though: a host whose compiler fails runs the
default tier from the nominated field until the failure is seen and stays
lean afterwards, and native builds, which have no generated code, always
stay lean. Their guest timing then differs from a host that hands over.
The policy itself is platform-independent and tested natively with the
default interpreter standing in for generated code.

Wasm (Node), Machi, Main thread time per field, minimum of four runs per
field, all four configurations interleaved:

| Scene | Default | Lean before | Lean with hand-over |
| --- | ---: | ---: | ---: |
| BIOS logo | 3.95 ms | 2.92 ms (−26%) | 2.92 ms (−26%) |
| Chunsoft logo | 4.28 ms | 3.71 ms (−13%) | 3.72 ms (−13%) |
| Book menu | 2.48 ms | 3.23 ms (+30%) | 2.47 ms (−1%) |
| Guide text | 1.76 ms | 1.64 ms (−7%) | 1.64 ms (−7%) |
| Story | 1.66 ms | 1.58 ms (−5%) | 1.58 ms (−5%) |
| Picture transition | 5.36 ms | 3.99 ms (−26%) | 4.02 ms (−25%) |

- With lean off, the Wasm build's picture and audio hashes over 9,272
  fields of the Machi route and the native pictures and audio of the six
  routes are identical to main.
- With lean on, native output of the six routes is byte-identical to main
  (no hand-over there). In Wasm the Machi route hands over for the book
  menu and its 9,272 picture and audio hashes equal plain lean's.
- A native build with the hand-over forced (default interpreter as the
  cached tier) runs all six routes to their end. Machi hands over for the
  menu (fields 3119–4203), Code R for 50 fields and Chaos Seed for 18;
  Shining Force III and Virtua Fighter 2 never do. Machi, Shining Force III
  and Virtua Fighter 2 stay byte-identical to plain lean, Code R differs
  in 2 of 7,500 pictures, and Chaos Seed shows the same picture at the
  same field on 86.5% of fields (98.6% within ±3) with the same end state.
- Each hand-over invalidates both caches' address arrays, as entering or
  leaving the lean tier already does.
- Only the Machi route was run in Wasm. No browser or phone run was made.

### Pad selection within a slice (#349)

The SMPC keeps a digital pad's previous bank for 54 clocks after a TH/TR
selection. Relaxed playback advances the SMPC after the CPUs' 256-clock
slice, so a selection and a read inside one slice saw no time pass: the
read returned the previous bank. The bundled Star Collector waits 32 loop
iterations between the two. In the default tier they happened to straddle
a slice boundary; in the lean tier they do not, the direction bank was
read as Start, and the game restarted every frame.

A selection and a pad read now carry how far the issuing CPU stands ahead
of the board, and the selection settles at the CPU's own time. The lead
is in main clocks and the countdown in reference clocks: in the 352-dot
mode a selection can settle up to about 17 clocks late across a slice
boundary, never early. The analog pad's handshake delay takes no lead;
guests poll its TL line. The exact scheduler is unaffected. The six retail routes, which read their pads
through INTBACK, stay byte-identical in both tiers.

### Lean by default in the web player (#347)

With the hand-over in place no measured scene is slower with lean on, so
the web player selects it for relaxed playback. `?cpu=timed` keeps the
cache and bus models for a title that depends on them; `?timing=exact`
still selects the cycle scheduler, where the lean setting has no effect.
`Machine` itself still defaults to the modelled tier, so native callers
and the test suite are unchanged.

The first attempt at this default froze the bundled Star Collector: the
lean tier read a pad bank before its selection had settled (#349, above).
That was found by the browser suite, not by the retail routes, which read
their pads through INTBACK. The compatibility evidence is otherwise the
sections above: five retail titles, of which three needed pace fixes, and
the bundled guests the browser suite plays through the player. A title
outside them can misbehave under the new default and should be retried
with `?cpu=timed`. `?cpu=lean` is no longer needed and is ignored.

`scripts/benchmark-player.mjs` opens the player as a user does and so
measures the lean tier from this change on; pass `--cpu timed` to compare
with earlier baselines.

## Audio reserve against late fields (#352)

BIOS-boot playback time-stretches the sound when PCM arrives late. On a
Pixel 7a the sound of Sound Novel Machi slowed for a moment around screen
changes while the picture kept its pace. Two things cause it.

The first is real: a picture transition runs about 34 heavy fields and
three picture uploads, which a 5.5x CPU slowdown cannot produce at 60
fields per second. Audio control does not remove that; see the last
table row.

The second is in the rate control. When the output device's clock runs a
little faster than the producer's, the queue drains over minutes to the
depth where the control holds it. That depth was 2,400 frames, just above
what the stretcher needs, so one late field slowed playout at once. On a
machine whose clock runs the other way the queue sits full and hides the
effect.

The Worklet now refills a reserve. When the queue falls below 3,600
frames playout runs at 0.98 until 4,800 are queued, then returns to
exactly unity. At a clock 0.3% fast that is an episode of under a second
about every five seconds. Arrivals are averaged over four rate intervals,
so one late field barely moves the estimate. A computed rate of 0.997 or
more becomes exactly 1: the stretcher aligns grains only below 0.997 and
continues the source only at unity, and a rate between the two joined
grains unaligned.

Two stronger designs were tried and rejected. A continuous refill of up
to 1.5% kept the rate just under 1 in steady playback: review measured 93
unaligned joins in 30 s on a two-tone signal and a residual of −27 dB
against −46 dB before. Letting queue depth outweigh the arrival estimate
shortened the slow time in sustained stretches but deepened the lowest
rate from 0.66 to 0.38.

The steady audio delay on a device with a fast clock rises from about
55–75 ms to about 75–110 ms; the queue's 8,192-frame capacity, where it
already sits on other devices, is unchanged. Picture and input delay are
not affected.

Field arrival times were recorded from the player in Chrome on an M4 Max
(Machi, fields 7300–9100, book selection into the first story pages) and
replayed through both Worklets. "Fast clock" consumes 0.3% fast from a
2,948-frame start; "full" starts from 7,400 frames with no drift. Time
under 0.97 excludes the refill episodes, which run at 0.98.

| Recording | Queue | Lowest rate before → after | Seconds under 0.97 before → after |
| --- | --- | --- | --- |
| 4x slowdown, run A | fast clock | 0.63 → 0.87 | 1.91 → 0.74 |
| 4x slowdown, run B | fast clock | 0.72 → 0.93 | 1.61 → 0.54 |
| 4x slowdown, run C | fast clock | 0.82 → 0.79 | 2.65 → 1.87 |
| 4x slowdown, run C | full | 0.87 → 0.90 | 0.93 → 0.73 |
| 5.5x slowdown | full | 0.77 → 0.76 | 3.43 → 3.53 |
| 5.5x slowdown | fast clock | 0.52 → 0.65 | 4.21 → 3.93 |

Review measured one synthetic late field at 24 phases of the refill
cycle with a 0.3% fast clock, lowest rate at the worst phase: late by
17 ms 0.90 → 0.98, 30 ms 0.72 → 0.97, 40 ms 0.54 → 0.90, 50 ms
0.37 → 0.66. On the two-tone signal the residual is −46.3 → −44.3 dB,
no 256-frame window is worse than −30 dB (before: 0.7–1.8% of them),
and the alignment search runs on 20% of blocks instead of 7%.

One case is worse. After a complete stall of 240–400 ms from a full
queue the averaged estimate reacts later and 30–45 ms more sound is
missing (240 ms: none → 1,280 frames). Stalls up to 200 ms from a full
queue, and every length from a drained one, are equal or better.

Sustained slow stretches are unchanged, as the 5.5x rows show. Not
measured on a phone and not judged by ear.

## Counted polling loops in lean playback (#354)

The [shared WRAM experiment (#426)](shared-wram-polling.md) tests longer
unrolled probes on main and in the archived #412 runtime. A saved pipeline
difference after exact stepping rules out the measured extension.

A picture transition of Sound Novel Machi runs about 34 fields in which
the master SH-2 retires 180,000 to 215,000 instructions instead of 50,000
to 65,000. A trace of executed program counters showed where they go: the
game's CD driver issues about 364 CD commands in such a field and waits
for each one's completion bit in a nine-instruction loop that reads the CD
block's interrupt register, masks it and counts towards a time-out. The
loop runs about 11,000 iterations a field.

Devices advance only between slices in relaxed playback, so the iterations
within one slice read the same value and take the same path; only the
counter differs. The idle rule does not apply to them because the counter
changes, and every register read ends a lean run.

The lean tier now learns such a loop and applies the iterations a slice
still holds without executing them (`src/fast/poll.rs`).

- **Learning.** When two successive heads of a short backward branch
  differ in one register, the next iteration is traced one instruction per
  run. The trace accepts only instructions whose effects it can account
  for: register arithmetic, loads from Work RAM or from the CD block's
  interrupt registers, and branches. The counter may reach only its own
  `ADD #imm` or `DT` and comparisons. A comparison is recorded with the
  outcome it had if a branch reads it or if it decides the T bit an
  iteration ends with. A store, an untracked use of the counter, or any other
  instruction ends the trace, and a head that keeps failing is not traced
  again.
- **Applying.** At the loop's head, if SR, the registers the iteration
  uses, its instruction words and its operands are as traced, and the bus state
  that decides an access's clocks is as the traced iteration left it, the
  iterations that fit before the slice end are applied up to the first
  whose counter comparison would change: the counter, the instruction and
  SH-2 clock counts, the CPU's time, the count of uncached reads and the
  occupancy the accesses leave on the SH-2 bus and the A-bus advance by
  the traced iteration's amounts. The loop's own instructions then run
  again.

The result is meant to equal execution exactly, and the checks below
compare against it field by field. Independent review compared random
loop bodies slice by slice, with and without interrupts, and found two
defects, both fixed with tests that fail without the fix: the T bit was
not left as execution leaves it when the last comparison of an iteration
is a counter comparison no branch reads, or when a known loop is entered
with another T; and a count of unsettled arrivals overflowed in builds
with overflow checks. With the fixes its 80,000 random cases, and about
560,000 in a second review of the fixes, show no difference. The slave CPU, loops containing calls and the hand-over
between tiers were reasoned through, not tested by that comparison.

### Measurements

Machi story route, fields 7300–9100, lean tier with the remote Sound
owner, M4 Max, minimum of three runs per field. "Heavy" are the 144 fields
in which the master retires more than 150,000 instructions. Main time per
field:

| Fields | Native before | Native after | Change | Wasm (Node) before | Wasm after | Change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Heavy (144) | 3.24 ms | 2.63 ms | −19% | 3.62 ms | 3.11 ms | −14% |
| Others (1,656) | 1.42 ms | 1.35 ms | −5% | 1.66 ms | 1.64 ms | −1% |

About 640 iterations a field are applied in story fields, and 2,100 to
2,500 a field averaged over each 100-field window of the transition.

Chrome at a 5.5x CPU slowdown, one run each, 30-field windows of the
transition in which the board is the limit:

| Window from field | Fields/s before | After | Board time before | After | Lowest stretch rate before | After |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8290 | 44.8 | 53.1 | 22.2 ms | 18.8 ms | 0.70 | 1.00 |
| 8380 | 47.3 | 56.2 | 19.0 ms | 15.4 ms | 0.91 | 1.00 |
| 8500 | 45.1 | 55.7 | 22.2 ms | 17.9 ms | 0.76 | 1.00 |

These windows still miss 60 fields per second. The windows in which the
picture fades in (from field 8440: 54 fields per second before and after)
and the three picture uploads (single fields of 37 to 42 ms) are not
changed: their limits are the renderer and the upload, not this loop. No
phone measurement was taken.

The first version checked on every instruction whether a trace was
running, and called the learning code inline. Natively that cost nothing,
but in Wasm the other fields became 12% slower and the heavy ones gained
1%. Tracing through one-instruction runs and keeping the learning code
out of the run loop removed that.

### Compatibility

Five local retail routes (Machi 9,100 fields, Chaos Seed 6,000, Virtua
Fighter 2 3,300, Code R 8,200, Shining Force III 9,700; lean tier, remote
Sound owner) retire the same number of instructions on each CPU in every
field as main and give the same per-field digest of both CPUs' registers,
the framebuffer and the PCM. The Wasm build's digest of the video journal
and the audio over 9,100 fields of the Machi route equals main's.

Three defects found by that comparison were fixed before it passed, each
with a test that fails without the fix: the closing branch's own clocks
(a branch that starts an instruction line the tier does not hold pays for
its refill once), the idle rule's record of the last loop head, and the
bus occupancy, which the next slice's turnaround and the slave's accesses
see.

## Re-composing retained rows during a fade (#356)

A retained VDP2 row was rendered again in full whenever any register
differed from the one it was stored with. A fade changes a color
calculation ratio or a color offset value every field, so every row was
rendered every field although the images under each dot were the same.
Sound Novel Machi does this in the picture fade-in of a transition (a
crossfade of NBG0 and NBG1 through CCRNA) and on the animated
book-selection screen (a sprite ratio in CCRSA).

A retained row now also keeps what the last stage of composition takes
for each dot (`Tap` in `src/vdp2.rs`): the top image, the image below it
after the line color screen is inserted, the top image's screen, which
screen or sprite ratio applies, whether calculation applies and whether
the dot is shaded. When a row's other inputs are equal and its registers
differ only in the ratios (CCRSA to CCRLB) and the color offset values
(COAR to COBB), `compose_taps` in `src/vdp2/retained.rs` runs only that
stage: color calculation, color offset and shadow, through the same
function the renderer uses.

- Taps are taken only once such a difference has been seen for a row, in
  the render that it causes, so an unchanging or scrolling screen does
  not pay for them. The first changed field renders in full and later
  ones compose.
- Rows with gradation or extended color calculation are not composed:
  those take more than two images. They render in full every field of a
  fade, as before. Rows with a rotation screen are not retained at all.
- Any other difference (another register, color RAM, VRAM, line tables,
  the sprite row) renders the row in full as before, and taps are then
  taken again at the next fade.
- A row's taps take 11 bytes a dot.

### Measurements

Machi story route, fields 7300–9100, lean tier, M4 Max, native render
time per field, minimum of three runs:

| Fields | What | Before | After |
| --- | --- | ---: | ---: |
| 7495–7623 (129) | book selection, appearing | 2.01 ms | 0.79 ms |
| 7643–7708 (66) | book selection | 2.00 ms | 0.30 ms |
| 8314–8357 (44) | picture fade-in | 1.91 ms | 0.49 ms |
| 8421–8464 (44) | picture fade-in | 2.98 ms | 0.61 ms |
| 8527–8573 (47) | picture fade-in | 2.91 ms | 0.72 ms |
| the other 1,470 | | 0.25 ms | 0.15 ms |

Chrome at a 5.5x CPU slowdown, one run each, 30-field windows of the
transition in which the picture fades in. Both runs are without the
counted polling loops of #354:

| Window from field | Fields/s before | After | Lowest stretch rate before | After |
| ---: | ---: | ---: | ---: | ---: |
| 8410 | 52.0 | 60.6 | 0.79 | 0.81 |
| 8440 | 54.0 | 66.3 | 0.89 | 1.00 |
| 8530 | 50.7 | 67.2 | 0.78 | 0.76 |
| 8560 | 62.9 | 59.5 | 0.91 | 1.00 |

Rates above 60 are the player catching up on fields it owed. Windows
8410 and 8530 each begin with a picture upload of 36 to 40 ms and
board-limited fields, which this change does not touch, so their lowest
rate is unchanged. No phone measurement was taken.

With the counted polling loops as well (this change on top of #354, one
run), every 30-field window of the transition from field 8260 to 8620
keeps a stretch rate of 1.00; the slowest windows run at 56.5 to 57.8
fields per second with the board at 15 to 18 ms, and the picture-upload
fields still take 36 to 39 ms each. Over the 1,800 fields, 29 took more
than 20 ms against 99 before both changes.

Scenes that never fade share the renderer's per-dot code. Code R, fields
5000–8200, native render time, minimum of two runs: main 4.05 ms, another
build with an unchanged renderer 4.07 ms, this change 4.13 ms; the
difference of about 2% is close to the spread between builds. An earlier
form that compiled a second copy of the renderer for taking taps cost 5%
there and was replaced by one copy with an optional tap list. Render time
in the browser's worker for scenes that do not fade was not measured
separately.

### Compatibility

Five local retail routes (Machi 9,100 fields, Chaos Seed 6,000, Virtua
Fighter 2 3,300, Code R 8,200, Shining Force III 9,700) give the same
per-field digest of CPU registers, framebuffer and PCM as main in every
field. Of these only Machi was seen to compose rows; the others exercise
the unchanged outcome. A unit test composes rows over seeded memory with
sprites, two or four normal screens, the back screen and the line color
screen while the ratios and offsets change, under eleven settings, and
compares every field with a full render; it fails under each of six
deliberate faults (a stale sprite, line color, back, NBG0/NBG1 or
NBG2/NBG3 ratio; a priority register treated as last-stage).

Independent review found no difference between composed and rendered
rows in a random comparison of 15,000 configurations (sprite types,
special priority and color calculation modes, windows, mosaic, color RAM
modes, color offsets, VRAM, color RAM and sprite changes between fields)
with about 147,000 composed rows per seed. About a tenth of its
configurations were rejected by the renderer and skipped, and it did not
confirm that the 640-dot and mosaic ones reached composition. Its
findings were that the test did not cover the NBG2 and NBG3 ratios and
that an untappable row was copied once more per field than on main; both
are changed here.

## Whole DMAC units into a displayed VDP2 bank (#359)

Relaxed and lean playback take an SH-2 DMAC transfer of 16-byte units
from low work RAM to VDP2 VRAM a whole unit at a time (`block_prefix` in
`src/bus/transactions.rs`) instead of sixteen bus beats. That path was
refused whenever the destination bank did not grant the CPU all eight
access timings, and every beat then went through the ordinary grant.

Sound Novel Machi uploads the picture of a transition into a bank whose
timings the display owns. Such a transfer advances only during blanking,
and it did so beat by beat for three consecutive fields.

A write waits for an access timing only in the displayed part of a line
(`Raster::vram_wait_clocks`). `Raster::vram_unwaited` now tells whether
no write can wait at any clock of the span being granted: either the
display mode's timings are all granted (four in high resolution, which
the test for all eight also refused) or the span lies wholly inside one
horizontal or vertical blanking interval. `block_prefix` takes whole
units in those cases. Partly granted patterns inside the displayed part
of a line stay on the ordinary path, as does a span that leaves the
blanking interval it starts in. The exact scheduler does not use this
path.

The video transport then carries one VRAM command a unit instead of one
a halfword for these transfers, so its byte stream differs while the
frames replayed from it do not.

### Measurements

Machi story route, lean tier, M4 Max, board time per field, minimum of
three runs:

| Fields | What | Before | After |
| --- | --- | ---: | ---: |
| 8528–8530 | upload into a displayed bank | 5.42 ms | 2.86 ms |
| 7493, 8314, 8421 | upload into a bank the CPU owns | 6.16 ms | 6.11 ms |
| the other 1,237 of 7300–8539 | | 1.52 ms | 1.51 ms |

The Wasm build in Node, one run, time of the emulator call per field
without the Sound owner: fields 8528–8530 6.33 ms before and 3.30 ms
after; fields 8314 and 8421 7.00 and 6.92 ms; fields 8388–8410 3.20 and
3.21 ms.

Chrome, one run each, the 30-field window from field 8530:

| CPU slowdown | Longest board time before | After | Lowest stretch rate before | After |
| ---: | ---: | ---: | ---: | ---: |
| 5.5x | 34.8 ms | 18.9 ms | 0.94 | 1.00 |
| 7x | 45.6 ms | 23.8 ms | 0.52 | 0.84 |

At 5.5x every window of fields 7300–9100 then keeps a stretch rate of
1.00 except one reading of 0.98 at field 8110, which the run before the
change did not show; 36 fields took more than 20 ms against 47. At 7x
the windows in which the game waits for the CD (from fields 8080, 8290,
8380 and 8500) run the board at 18 to 22 ms a field and the rate falls
to 0.75–0.87 with or without this change. No phone measurement was
taken.

The uploads into a bank the CPU owns already used whole units and are
unchanged: about 9,700 units a field at roughly 300 ns each. The CD wait
windows execute about 127,000 instructions a field against 51,000 in an
ordinary one, with 3,700 device accesses against 1,000 and an SCU DMA
from the CD block's data port that is granted beat by beat (about 4,000
bus iterations a field). A trial that ran `LDC Rm,SR` and `MOVA` in the
lean tier, which the game executes about 1,400 times a field there
through the ordinary step, changed neither their board time (2.84 ms and
2.87 ms, three runs each) and was not kept.

### Compatibility

Five local retail routes (Machi 9,100 fields, Chaos Seed 6,000, Virtua
Fighter 2 3,300, Code R 8,200, Shining Force III 9,700) give the same
per-field digest of CPU registers, framebuffer and PCM as main in every
field. Only Machi was seen to reach the new cases. The Wasm build gives
the same framebuffer in each of 8,600 Machi fields and the same PCM as
main's, replaying the video transport into a renderer in Node.

`relaxed_vdp2_spans_follow_the_display_access_timings` runs a 512-word
transfer into a displayed bank under six cycle patterns and two display
modes, starting in the displayed area and near vertical blanking, with
and without the video transport, and compares clocks, bus state, DMAC
registers and VRAM with single beats after every step; it requires whole
units to have been taken. `an_unwaited_span_has_no_vram_wait_at_any_of_its_clocks`
checks the predicate against `vram_wait_clocks` at every clock of each
accepted span over twelve modes. Between them they fail under five
deliberate faults: accepting any span, accepting a partly granted
pattern, and a span two clocks, one line or one blanking line too long.
The bus test alone does not see the span bound, because the caller never
grants past the next raster event.

## Whole longwords of an SCU DMA from the CD data port (#361)

In Machi's CD wait windows an SCU DMA copies sector data from the CD
block's data port (0x05818000) to High Work RAM. A longword is two A-bus
halfword reads and one RAM longword write, 11 clocks with the game's bus
settings, and each of the three beats went through the ordinary arbiter.
`fast_scu_cd_words` (`src/bus/transactions.rs`) now takes the longwords
that complete strictly before the next device event in one step, when the
bus is free, no CPU, DMAC, refresh or external monitor is waiting, and
the channel is not fetching a table entry, has a fixed source at the data
port, a longword aligned destination in High Work RAM and nothing
buffered. The data transfers of an indirect channel qualify like direct
ones. Each beat
asks the BSC and the A-bus for its timing in the order the ordinary grant
does and moves the board clock before its read or write; a longword that
does not fit is given back by restoring the two bus protocol states. The
last longword of a transfer, with its interrupt, stays on the ordinary
path.

In a Machi CD wait field about 1,100 longwords are taken this way in
about 140 steps. Board time, minimum of three native runs and of two
Wasm runs in Node, Machi fields 7,300 to 8,540:

| fields | main | this change |
|---|---|---|
| native, 123 fields above 200,000 master instructions | 2.79 ms | 2.64 ms |
| native, other fields | 1.42 ms | 1.41 ms |
| Wasm, CD wait windows at 8,283, 8,388 and 8,496 | 3.07, 3.05, 3.08 ms | 2.92, 2.88, 2.90 ms |
| Wasm, fields 8,330 to 8,380 | 1.48 ms | 1.49 ms |

In Chrome at seven times CPU throttling, one run each, the lowest audio
rate in the four windows was 0.76, 0.99, 0.74 and 0.84 against 0.76,
0.87, 0.75 and 0.84: within what one run can show. The remaining cost of
these fields is the instructions the game executes. The single upload
fields before each page (about 9,200 DMAC units, 6.4 ms native) were
examined and left: a third of their units are cut by the refresh timer,
which fires about every 238 clocks, or by the end of a 256-clock slice,
and continue beat by beat.

### Compatibility

The five local retail routes of the previous section give the same
per-field digests as main in every field, and the Wasm build gives the
same framebuffer in each of 8,600 Machi fields and the same PCM.

`relaxed_scu_cd_download_preserves_each_visible_bus_boundary` runs
transfers of the disc's table of contents with three wait settings, with
and without refresh requests between the beats, with a channel that
preempts, an odd length, a destination at the end of RAM and one that is
not aligned, and compares clocks, bus and A-bus protocol state, SCU
registers, the refresh counter, the FIFO position and RAM with single
beats after every step. It fails when a longword is taken at a tie with
the device event, when either protocol state is not given back, when the
transfer runs past the end of RAM and when the beat count seen by Sound
is wrong. Most eligibility conditions are not exercised by it: the test
has no CPU request, lock, external monitor, pipeline wait, A-bus wait or
other CS2 width, so removing those checks leaves it passing.

The independent review of the change compared the batch with single
beats in about 15,500 random cases that do vary those (BSC and SCU bus
registers, real and self refresh, up to three channels started by writes
or by blanking and timer events, CPU requests and locks between slices,
external monitors, DMAC channels, indirect tables, steps of 1 to 20,000
clocks) and found no difference. Its test fails when any of the bus-free,
owner, inhibit, pending-wait, unit, width, alignment or source checks is
removed, and a directed case shows the external monitor check is needed.
Three guards were not shown to be needed and are kept as conservative:
the bus lock, the read-ahead credit and leaving the last longword to the
ordinary path. The batch does not expose a Sound rendezvous boundary as
the ordinary grant can; relaxed playback does not enable the rendezvous,
and the same holds for the two older batches. That test is not in the
tree.

`the_longest_unwaited_blanking_span_ends_at_the_first_waited_clock`
closes a gap the review of #359 found: the predicate test there did not
detect a span one clock too long. It checks the exact end of the longest
accepted span in both field parities and fails under that fault.

## One run loop a tier (#368)

`Machine::fast_relaxed_run` chose between the lean step and the relaxed
step inside its loop, so one function inlined both, together with the
paths few instructions reach: device and on-chip operands, BIOS reads and
the stores that go through the bus. The Wasm build is sensitive to the
size of this function, and every field pays for it.

The loop is now `fast_tier_run::<LEAN>`, one copy a tier, and those paths
are cold functions outside the step (`lean_fetch_bios`, `lean_read_bios`,
`lean_write_bus`, `device_read`, `device_write`). `lean_ram`, the Work
RAM lookup they were split from, is always inlined. Behaviour does not
change.

Board time in Wasm (Node), Machi story route, lean tier with the remote
Sound owner, minimum of four runs per field:

| Fields | Before | After | Change |
| --- | ---: | ---: | ---: |
| 300–1,500 | 2.36 ms | 2.26 ms | −4.4% |
| 1,500–4,000 | 2.38 ms | 2.31 ms | −3.1% |
| 4,000–7,300 | 1.76 ms | 1.72 ms | −2.3% |
| 8,330–8,380 (story) | 1.47 ms | 1.43 ms | −3.2% |
| CD wait windows at 8,283, 8,388 and 8,496 | 2.88, 2.88, 2.86 ms | 2.77, 2.78, 2.81 ms | −3.8%, −3.7%, −1.8% |
| 300–8,600 | 2.05 ms | 1.99 ms | −3.1% |

Code that runs from the BIOS ROM now pays a call for every fetch. The
first 100 fields after power-on, in which the BIOS itself runs, are 3.6%
slower in the same runs (3.23 ms to 3.35 ms); fields 100 to 300 are 0.8%
faster. No browser or phone measurement was taken for this change alone.

Two neighbouring ideas were measured and left out. Refreshing the
profile the tail-call package is optimised with from a current run made
the build no faster. Taking `LDC Rm,SR` and a `MOVA` in a delay slot in
the lean step, the two ordinary-step instructions of Machi's CD wait
loop, showed no gain.

### Compatibility

The five local retail routes (Machi 9,100 fields, Chaos Seed 6,000,
Virtua Fighter 2 3,300, Code R 8,200, Shining Force III 9,700; lean tier,
remote Sound owner) retire the same number of instructions on each CPU in
every field as main and give the same per-field digest of both CPUs'
registers, the framebuffer and the PCM. The Wasm build gives the same
video journal and the same PCM as main's in each of 9,100 Machi fields.
The routes were not run in the relaxed tier, whose loop and device
operands the change also moves; there the existing tier tests are the
evidence, and the independent review ran an original BIOS-resident
program through both tiers in eight configurations and found the same
CPU state, tier time, counters and Work RAM as with main's sources.

## Held CD waits in lean playback (#370)

After #354 and #361 the master SH-2 still retires 210,000 to 225,000
instructions in each of the 20 to 25 fields in which Machi waits for the
drive, against 50,000 to 65,000 in a story field. A trace of the CD
block's commands showed what they are: the game's driver asks the block
the same three questions about 45 times a field, Get Sector Number (0x51)
and Get CD Status (0x00) twice. One round is about 2,720 instructions and
9,200 clocks. It stores to Work RAM 370 times and writes the block's
registers 15 times, and at the start of every round every register and
all of Work RAM are as they were at the start of the one before. Between
two sectors, which arrive about 190,000 clocks apart, the rounds can do
nothing but repeat.

Lean playback now holds the master through such rounds
(`src/fast/wait.rs`).

- **Recognising.** Each time a command is issued to the CD block, the
  master's registers are noted. When they equal those at one of the last
  16 issues, no more than 2^16 clocks ago, and no SCU DMA channel
  waits for a start factor or has a transfer requested or running, the
  SCU's DSP does not run and no on-chip DMA is enabled (a
  transfer could write Work RAM and end before the iteration is
  verified), the iteration from here is executed under a record: every
  Work RAM store of the master is logged with the longword it replaced,
  every write is counted, and every access outside Work RAM and the BIOS
  is checked against what a wait may touch. That is the CD block's
  interrupt factors and their mask, a write of CR1 to CR3, a write of CR4
  that issues a query, a read of CR1 to CR4 while they hold the response
  to a command, and a read of the master's free-running timer status.
  Anything else marks the record as foreign, and so does a read of CR1 to
  CR4 once a report of the block's own has replaced the response.
- **Verifying.** At the next issue with the same registers and VBR, the
  iteration counts as repeating if no exception was taken, the record is
  not foreign, every counted write of the machine is in the record, the
  CD block was accessed by nobody else, every logged longword holds what
  it held at the start, and the block's interrupt factors other than
  command completion, its count of events and, if the loop read it, the
  timer status are unchanged. The command at the issue must be one of the
  two queries that change nothing in the block (the set of
  `sound_neutral_query`).
- **Holding.** The master's time then moves to each slice's end without
  executing. Devices, the slave CPU and the 68000 run on. The hold ends
  at the first slice in which an interrupt at any level, NMI, a reset or
  a bus hold awaits the master, an SCU DMA channel waits for a start
  factor or has a transfer requested or running, the SCU's DSP runs, an
  on-chip DMA is
  enabled, a CPU wrote memory or a device, the CD block was accessed,
  its event count or interrupt factors changed, or the timer status
  changed for a loop that reads it. The block counts as an event
  everything a query's answer can show: a sector read or buffered, a
  sector of CD audio played, a seek, scan, pause or standby transition,
  the cover, the medium, a recognition or authentication ending, and any
  interrupt factor newly set. A wait that verifies while one of these
  conditions stands is not recorded again at every issue; it backs off
  as a wait that did not repeat does.
- **Ending before a report.** One thing the block shows is transient.
  Its periodic report replaces a released response only if it falls
  between that release and the next response, and a master held at the
  issue would meet every report there and never read one. A hold
  therefore ends one iteration and a pseudo-random part of another
  before the next report is due, and the loop executes through the
  report at a phase execution could have had. The part is derived from
  the guest's clock, so a run replays. The block counts the reference
  clock; the time to its report is converted to the main clock, which
  leads it under the 352-dot clock and trails it in PAL, rounding
  early. A hold also ends after 2^18
  clocks, about half a field, whatever else happens.
- **Releasing.** The held master stands at the issue of its query. If
  the query has completed meanwhile and no other host touched the block,
  it is issued again, so the loop reads an answer with the command's
  ordinary latency from now, as its next iteration would. The next
  iteration is executed and recorded at once, and the wait is held again
  if it repeats.

Leaving lean playback and the hand-over to generated code release a
hold first. A machine reset drops it without re-issuing the query.

### What it changes

A held wait is not a replay of the skipped iterations. An executed round
is not a whole number of slices, so the released master is at another
phase of its round than execution would have it, by up to one round, and
what the loop does on seeing a change happens up to about 9,000 clocks
(0.3 ms of guest time) earlier or later. The answers it reads are those
the CD block gives at that moment; no answer is invented. Sound and the
other CPU are not held and see the master's writes only when it executes
them.

A loop that leaves only when it reads a periodic report differs by
more. Whether a report falls in the short interval in which such a loop
can read one depends on the phase of its round, so the held and the
executed loop catch different reports, whole report periods apart: in
the tests' loops, up to a dozen fields earlier or later, in either
direction.
Neither misses reports the other sees.

### Measurements

Machi story route, lean tier. In the three CD wait windows (fields 8,283
to 8,306, 8,388 to 8,411 and 8,496 to 8,518) the master retires 112,000
to 136,000 instructions a field in place of 221,000: about half of each
wait is held. An interrupt, the block's periodic report or a sector
ends a hold, and each costs the iterations that react to it and the one
that verifies the wait again. (Before the independent review's findings
were corrected, with reports and armed SCU transfers not yet accounted
for, the figure was 102,000 to 122,000.)

Board time in those windows. The machine was under other load for all of
these, so each pair ran at the same time and only the ratios are meant:

| Build | Before | After | Change |
| --- | ---: | ---: | ---: |
| Native, minimum of three runs | 2.42, 2.35, 2.40 ms | 1.86, 2.01, 1.86 ms | −23%, −14%, −23% |
| Wasm (Node), remote Sound owner, minimum of three runs | 2.82, 2.80, 2.77 ms | 2.20, 2.39, 2.19 ms | −22%, −15%, −21% |
| Chrome at seven times CPU throttling, median field, one run each | 19.5, 19.6, 19.6 ms | 14.7, 15.5, 16.0 ms | −25%, −21%, −18% |

A second Chrome run after the change gave 15.9, 15.5 and 16.2 ms: the
wait fields are within the 16.7 ms budget at that throttle, which they
were not before. In the run before the change the audio rate fell to
between 0.80 and 0.85 at each of the three waits. After it, it stayed at
0.98 or above at the first and third, and fell to 0.98 and to 0.91 in
the two runs for the half second after the single 47 to 50 ms picture
upload field that follows the second wait. Both builds dip to about 0.84 at a
scene change near field 8,090, which is not a CD wait. No phone
measurement was taken. The Chrome runs were taken before save states
(#364) were merged into this change; the native and Wasm rows and the
route comparison below were repeated after it, against the build with
save states, with the same instruction counts and digests.

The checks themselves cost nothing measurable: with holds switched off
for a whole run by a temporary switch, an earlier variant of the build
ran every window within noise (3%) of the build without the change. The
fields after a wait can still differ, by the game's own work. In this
route the 50 story fields after the first wait retire 131 more master
instructions a field and take 2% to 5% longer natively and in Wasm, and
with the earlier variant they still did when holds were switched off
from the end of that wait: the block's periodic report now falls just
after the field boundary and not just before it, and the game does a
little more a field in that state. With the page left open, both builds
reach the same instruction counts and times.

### Compatibility

Five local retail routes, lean tier, remote Sound owner, against the
previous section's build:

| Route | Fields | Master instructions | Fields with other PCM | Fields with another picture |
| --- | ---: | ---: | ---: | ---: |
| Machi | 9,100 | −3.8% | 0 | 37 |
| Chaos Seed | 6,000 | −0.3% | 0 | 0 |
| Virtua Fighter 2 | 3,300 | −4.1% | 0 | 0 |
| Code R | 8,200 | 0 | 0 | 0 |
| Shining Force III | 9,700 | 0 | 0 | 0 |

Code R and Shining Force III hold nothing and keep every per-field
digest. Each of Machi's 37 fields shows the picture the baseline shows
in the field before: an animation starts a field late. That is the phase
shift described above crossing a field boundary; which fields it touches
changes with any detail of the rule (other variants moved 11, 85 and 161
fields, and one of them the start of a piece of music by a field). The
Wasm build's PCM equals the previous build's in all 9,100 fields.

The tests in `src/fast/wait_tests.rs` run original guest loops held
beside the same loops executed, with the bound of 2^18 clocks and the
end before each report switched off except where they are the subject,
so that only the change under test can release. A held wait gives the
same response with under 1% of the instructions, also with the block's
clocks deferred between its events as production builds run it. A loop
that counts
after it has left shows when it left: within 0.1 ms of the executed
loop when the cover opens, when a cleared interrupt factor is raised,
when the other CPU stores to a longword the loop reads, when CD audio
reaches a position and when it reaches the end of its range, at six
phases of the drive. It leaves in the same field when the timer's
overflow flag sets. A loop that leaves only when it reads a periodic
report, at three lengths of the interval in which one can be read and
under the NTSC and the PAL clock, does read one. A wait is not held
while an SCU transfer waits for V-blank, and the longword it copies is
seen in the same field. A transfer of the SCU's DSP or of the master's
DMA controller that was started before the wait and stores to the
longword the loop polls is seen within 0.1 ms, for 256 lengths of the
DSP's program and 100 of the transfer. A loop whose registers alternate
between two states, and which returns Work RAM only every other round,
is executed. Every V-blank
interrupt is taken. A loop that counts in Work RAM or in a register,
touches another device or issues another command is executed in full,
and an iteration in which the block had an event is not taken as
repeating. The exact scheduler takes over a held master. `src/cd.rs`
tests the two counts, the re-issue, and that whatever Get CD Status
answers changes only with an event, through the end of a play and its
repeat.

The independent review of the first version found three ways a held
loop could miss a change, each demonstrated with a guest loop: a
periodic report (the response registers were readable at any time), the
position and end of CD audio (they moved without an event), and an SCU
transfer started by a factor (only a transfer already running was
checked). The second review found a transfer of the SCU's DSP that ends
inside the recorded iteration (only verification and the hold looked at
the DSP), and that the bound on a restored hold compared a time of the
main clock with the reference clock, which rejected every state saved
during a hold once a 352-dot mode had been used. The tests above
include those demonstrations.

A saved state carries the wait (`docs/save-states.md`, board revision
05): a machine restored from a state taken while a wait is recognised,
recorded or held continues byte for byte as the saved one, also under
the 352-dot clock and after a return from it, and a restored record or
hold this build could not have left is rejected.

Twenty-nine deliberate faults each make a test fail: skipping the Work
RAM comparison; ignoring a foreign access, the write count or the host
access count of the record; not comparing the registers at
verification; not releasing on an interrupt, on a change of the
devices, on a write by anyone or at the bound; not comparing the timer
status, comparing it for a loop that does not read it, or not comparing
the block's event count, while held or at verification; not re-issuing
the query; leaving relaxed playback without releasing; accepting any
command; raising no event at a sector of CD audio; beginning a record
while a transfer is under way; accounting for a read of CR1 to CR3 or
of CR4 at any time, or not marking the registers at a report of the
block's; not ending a hold before a report, or ending it at a fixed
phase before one; not saving the wait or its record; not validating a
restored record's longwords, its start and length, or a restored hold;
and bounding a restored hold by the reference clock. Nine are not shown
to be needed by a test and are kept as conservative or redundant: the
exception count, the interrupt factors (a factor newly set is also an
event, one cleared a host access) and the timer status at verification,
the check there that a query is awaited (the record already refuses the
issue of any other command), the on-chip DMA guard and the SCU guard at
verification and while held (a record does not begin during a transfer,
and whatever starts one later is a counted write), not re-issuing after
another host used the block, the conversion of the time to a report
from the reference to the main clock (no loop was found that misses a
report without it, under either clock), and the back-off of a wait that
verifies while something awaits the master, which saves work and guards
nothing.

## Whole DMAC units across device edges (#373)

When Sound Novel Machi turns a page it uploads the new picture with the
master SH-2's own DMA controller: a cycle-steal block of 16-byte units
from low Work RAM into a VDP2 bank the CPU owns, which occupies the bus
for a whole field (about 9,200 units; fields 7160, 8314 and 8421 of the
local story route). The master retires about 7,600 instructions in that
field, yet the board took 7.7 ms against 2.4 ms for a story field. After
#370 this field was the longest left around a page turn.

`block_prefix` (#359) already took a unit whole when it fits before the
next device edge. Relaxed playback stops the bus at every device edge
and every slice end, though, and in this field one falls about every 100
clocks while a unit takes 49: about 1,870 slice ends, 2,170 requests of
the refresh timer and 720 raster events, 4,700 in all. Fewer than a
third of the units fitted. Every other unit met the arbiter beat by
beat, with a journal replay, a grant, a completion and a pass of the
device loop for each beat, and the video transport carried a flush and
a VRAM command for every unit.

Three changes (`block_units`, `span_beat` and `dmac_span` in
`src/bus/transactions.rs`):

- **Whole units from a boundary.** At a unit boundary with nothing else
  in flight, consecutive whole units that end strictly before the next
  device edge are taken in one pass without the DMAC's journal: the
  sixteen beats are timed on a copy of the BSC (`plan_dmac_unit`), the
  eight source halfwords are read, the channel is advanced
  (`complete_whole_block_unit`) and the bytes are written. This is the
  transfer #359 describes, begun one step earlier, and it is refused in
  the same cases: a displayed bank whose write could wait in the span,
  mirrored addresses, a second enabled channel, a waiting CPU, SCU DMA,
  a pending refresh. The last unit of a block always takes the ordinary
  path, which ends the transfer.
- **Beats that only time separates from their end.** A granted refresh,
  a DMAC read of Work RAM or a DMAC write to VDP2 VRAM that ends
  strictly before the limit of the span is completed inside the span,
  and the span continues, instead of returning to the caller for each.
  Both of these equal the single beats at every clock.
- **Lean playback: a unit across an edge.** In the lean tier a unit that
  does not end before the next device edge is taken whole all the same,
  at its start, and the external bus stays occupied until the clock at
  which its last beat would end (`Owner::DmacUnit`, a grant that
  completes to nothing). The devices advance over the held bus as they
  do over any other grant. A unit then never meets the arbiter. This is
  not taken when the destination bank could make a write wait at any
  clock, that is, unless the display mode grants the CPU every access
  timing of the bank, nor when the refresh timer's period is not longer
  than the unit, where two requests inside one unit would become one.
- Consecutive units reach the renderer as one VRAM command after one
  flush.

**The lean hold is not a beat-for-beat replay.** The bytes of a held
unit are in VRAM, and the DMAC's registers advanced, up to one unit (49
clocks, 1.7 µs, nine pixels of a line) early, and a refresh requested
inside a held unit is served when it ends instead of between its beats.
Against the exact scheduler the count register is never behind and at
most one unit ahead at every step, and a block ends at the same clock:
for 320 units over 81 refresh periods from 52 to 1,012 clocks and
without a timer, under two patterns of span lengths, and for the 9,200
units of a page upload at two timer periods and without a timer. The
exact scheduler and relaxed playback outside the lean tier do not hold.

The relaxed single beats, which relaxed playback outside the lean tier
takes for whatever is not a whole unit and which the other tests
compare with, are further from the exact scheduler than that. They end
the 320 units at its clock in 59 of those 164 cases and up to 44 clocks
earlier in the others, and over a page they get up to eight units ahead
of it (#375; this is on main and not from this change). Against them
the lean hold therefore ends a block later by as much.

### Measurements

Machi story route, lean tier, M4 Max. One field replayed 300 times from
a save state, both builds running at once:

| Field | What | Board before | After | Renderer before | After |
| --- | --- | ---: | ---: | ---: | ---: |
| 8314 | page upload | 7.70 ms | 3.46 ms | 1.71 ms | 1.02 ms |
| 8350 | story | 2.35 ms | 2.34 ms | 2.09 ms | 2.07 ms |
| 8395 | CD wait | 3.25 ms | 3.26 ms | 1.94 ms | 1.93 ms |

Over the whole route, minimum of three runs with both builds running at
once on a loaded machine, the three upload fields 7160, 8314 and 8421
take 3.95, 3.69 and 3.80 ms against 8.10, 8.22 and 7.99 ms, and the
mean board time of fields 0–9100 is 2.97 ms against 3.02 ms.

The Wasm build in Node, time of the emulator call per field without the
Sound owner, minimum of three runs, both builds at once:

| Fields | Before | After |
| --- | ---: | ---: |
| 7160 | 6.35 ms | 2.75 ms |
| 8314 | 6.70 ms | 2.71 ms |
| 8421 | 6.78 ms | 2.69 ms |
| story 8330–8380 | 1.52 ms | 1.49 ms |
| CD wait 8388–8411 | 2.37 ms | 2.35 ms |
| all of 300–8600 | 1.98 ms | 1.97 ms |

Chrome at a 7x CPU slowdown, two runs of each build, the two 30-field
windows of fields 7300–8600 that hold a page upload (from fields 8290
and 8410):

| | Longest board time | Lowest stretch rate | Smallest audio queue |
| --- | ---: | ---: | ---: |
| before | 44.9–46.9 ms | 0.95–1.00 | 4,348–5,871 frames |
| after | 23.9–25.9 ms | 1.00 | 6,130–6,655 frames |

The upload field itself takes 19 to 26 ms there against 45 to 47 ms,
and the stretch rate stayed at 1.00 in all four windows after the
change, where three of the four before fell to 0.95–0.97. No phone
measurement was taken.

A profile of field 8314 after the change: the Sound thread 26%,
`block_units` 23% (timing a unit on the BSC 7%, recording the VRAM
command 4%, reading the bank's access timings 3%), the renderer's
replay 26% (two thirds of it the flush before each run of units), the
master and slave CPUs 9%, the device catch-up 7%.

### Compatibility

Five local retail routes (Machi 9,100 fields, Chaos Seed 6,000, Virtua
Fighter 2 3,300, Code R 8,200, Shining Force III 9,700), lean tier,
against main: the framebuffer and the PCM are the same in every field
of every route. Chaos Seed, Virtua Fighter 2, Code R and Shining Force
III also keep the digest of CPU registers in every field. Machi's
differs in 1,039 fields, with 232 fewer master instructions of 994
million: a held unit moves the master's release from the DMAC by up to
a unit. The Wasm build gives the same framebuffer and PCM as the
previous build's in all 9,100 Machi fields, replaying the video
transport into a renderer in Node; the transport's bytes differ in 42
fields.

The tests in `settled_dmac_grant_tests` run a 512-longword block into a
bank the CPU owns beside the same block in single beats, in steps of 1
to 256 clocks:

- `relaxed_whole_units_equal_the_single_beats_through_refresh`: without
  a refresh timer and with one whose requests fall between units, inside
  every unit (no whole unit can then be taken) and rarely. Clocks, bus
  owner, grants, journals, DMAC registers, BSC state, write counts and
  VRAM are equal after every step, and a renderer fed from the video
  transport holds the board's VRAM.
- `relaxed_whole_units_keep_burst_tail_and_peer_order`: the same in
  burst mode (no whole unit is taken), with a count that leaves half a
  unit, and with the slave CPU reading Work RAM between the units.
- `lean_whole_units_cross_device_edges_at_most_one_unit_early`: with the
  hold, without a refresh timer and with requests 160 clocks apart,
  every unit but the last is taken whole. At every step the count
  register is never behind and at most one unit ahead of the single
  beats, the same holds for the halfwords in VRAM, the bus belongs to
  the DMAC during a hold, and the block ends at the same clock. A board
  serialised during a hold restores to the same hold and continues like
  the board it was saved from.
- `lean_whole_units_end_a_block_at_the_exact_scheduler_s_clock` and
  `lean_whole_units_follow_the_exact_scheduler_over_a_page_upload`: the
  comparison with the exact scheduler described above, with the same
  VRAM at the end; they also assert that the single beats end no later
  than the exact scheduler, at most 48 clocks earlier over 320 units,
  and get more than two units ahead over a page.
- `relaxed_whole_units_keep_the_previous_owner_and_a_waiting_cpu`: a
  block whose first beats are whole units, and blocks beside which the
  slave reads High Work RAM or a byte of its on-chip peripherals, equal
  the single beats at every step.
- `a_lean_machine_uploads_a_page_in_whole_units_and_restores_a_hold`: a
  lean machine whose master runs a guest loop takes more than 9,000
  units whole, ends with the VRAM of a machine that takes none, and a
  state saved through the envelope during a hold continues with the
  same clock, grant, count and CPU. `cargo test` otherwise runs the
  machine-level tests with these paths off, as it does #359's.
- `a_restored_whole_unit_hold_is_bounded_by_the_main_clock`: a restored
  hold that ended before the main clock, one of more than 1,024 clocks
  and one for the DMAC of a slave that is off are rejected.
- `lean_whole_units_leave_a_displayed_bank_to_its_access_timings` and
  `lean_whole_units_leave_a_fast_refresh_timer_to_the_single_beats`:
  into a displayed bank under two cycle patterns, and with a refresh
  request every 36 clocks, the lean tier holds nothing and equals the
  single beats at every step.
- `a_whole_unit_hold_ends_with_its_dmac` and
  `the_exact_scheduler_continues_after_a_whole_unit_hold`: clearing DME
  or cancelling the DMAC's transaction leaves the held unit complete and
  frees the bus, and the exact scheduler ends the hold at its clock and
  finishes the block beat by beat.

Twenty deliberate faults each make a test fail: holding a unit outside
the lean tier, into a bank whose writes can wait, or under a refresh
timer faster than a unit; ending a hold a clock early or late; taking
units over a pending refresh or while a CPU waits; completing a beat,
or taking a unit, that ends exactly at the limit; completing a span
beat while an on-chip access is in flight; not claiming the bus for a
unit after a refresh; not recording the DMAC as the previous owner;
keeping a hold through a cancelled transaction; rejecting a restored
hold, or accepting one of any length or for any processor; sending the
renderer less than a unit; miscounting the fast writes or the Sound
rendezvous; and taking a unit with less than a unit left to count.
Ten are not shown to be needed by a test and are kept as conservative
or redundant: the flush before a run of units (the tests compare VRAM,
not pictures, and Machi's route gives the same picture in every field
without it, with the renderer on the video transport or inside the
board); releasing the bus in the timing plan before a unit's first
shared beat (the refresh that leaves the bus unowned has already reset
the BSC's history); the two refusals of burst mode (no whole unit was
taken in a burst with either or both removed); the refusal of a second
enabled channel and of mirrored addresses; reading the bank's access
timings over the whole span instead of what is left of it; keeping an
on-chip access of the holding processor from starting during a hold, in
the CPU's and in the DMAC's allocation (the DMAC's own request for the
internal bus already keeps a journalled access out until the hold and
the next unit's reads are over, and lean playback issues none); and
refusing to hold a unit of more than 1,024 clocks (none is that long).

A save state can hold a unit in flight. `Owner::DmacUnit` is appended
to the owner's variants, so boards of revision 05 written before this
change load as before and the tag stays (`docs/save-states.md`). A
restored hold must end at or after the board's main clock and within
1,024 clocks of it, more than any unit takes, and belong to the master
or to an enabled slave.

### The Sound owner runs ahead to the next read (#388)

Machi's menus and story read one longword of sound RAM, the sound
driver's interface table, once a field and write nothing to Sound in
between. Each read stops the board until the owner returns canonical
Sound. On a Pixel 7a (main at 8dd1bdb, the story route driven from a
script, lean tier) the board Worker spent 9.5–11.6 ms a field in Wasm
there and another 2.7–3.1 ms waiting for the owner, and the Sound Worker
was busy for 10–11 ms. Of the wait in the menus, 1.3 ms passed before the
owner started on the last records, 0.6 ms computed them and the rest
returned the state. The owner followed Main's records and needs about as
long for a field of Sound as Main for the rest of the board, so it was a
batch behind whenever Main read. A frontier every 8,192 clocks instead of
32,768 did not help (2.4–3.2 ms): the owner then spends more of its time
on messages.

The owner now runs ahead of the records between them
(`RemoteOwner::run_ahead`, `src/sound/remote.rs`). It advances by the same
256-clock slices that Main's frontiers would ask for, up to the time it
expects the next read, and Main's frontiers then confirm slices that are
already computed. The read finds the owner a few slices short of it.
Main's side and the records are unchanged.

- **What is kept.** At a handoff the owner keeps Sound's state without
  its RAM; the delta's mirror already holds the RAM of the handoff. A
  write, an enable or a read whose time is before the owner's returns to
  that state and advances to the record's time instead. A write or an
  enable ends the interval's run, so no record is applied twice.
- **Output.** The owner notes the length of its output at every slice it
  runs ahead and releases only what a record confirms. After a return the
  output is computed again and the part the host already took is dropped.
- **The expected read** (`Cadence`). The owner keeps the times of the
  last six reads. The period is the shortest spacing at which three of
  them lie, where two spacings are the same within two slices or one
  sixty-fourth. A read is expected one period after each read of the last
  period, so a guest that reads twice a field is expected twice. The owner
  stops a margin before the earliest: three slices, a field not being a
  whole number of them, plus twice the largest recent distance of a read
  from its expected time. With a margin above a quarter of the period it
  only follows. When Main's frontier passes an expected time by the margin
  without a read, the owner goes on to the next.
- **How far.** No spacing above 4,608 slices, two PAL fields and a
  little more, is a period, and no read after a handoff is kept: Sound's
  time begins again at a system reset or a clock change, and the reads
  before it are dropped at the next handoff. The owner is therefore never
  more than 4,608 slices ahead of a handoff, holds at most that much
  output, and a record before its time costs at most that much Sound
  again. A host that settles Sound now and then, as the page does for a
  checkpoint every 30 s, shows no period.
- **What a return costs.** The owner computes the interval again from the
  handoff to the record, inside the call that receives it, and releases no
  output until then. An owner that only follows had computed that part
  already and was a batch behind at most; one that ran ahead is up to the
  planned run behind, a field of Sound for a guest that reads once a
  field. A record in the first half of the run counts as cheap.
- **When it only follows.** For four reads after an interval with a write
  or an enable, and after one that Main recomputed itself. A record that
  arrives before the owner's time in the second half of the run is a
  miss: the owner follows for four reads after the first, and for twice
  as many after each further one, up to sixty-four. Thirty-two
  undisturbed intervals that ran ahead take one doubling back. A guest
  that writes every few fields is therefore followed almost always, and
  one that reads at no steady time is followed after a few misses.

The browser's sound Worker runs ahead in tasks of 128 slices, posted to
itself through a message channel, so a record or a read waits for one
task at most before the owner starts on it (`web/sound-worker.js`).

Results are the same as with an owner that only follows. On the Machi
story route, 9,100 fields, the per-field digest of both CPUs, the
picture and the audio and the instruction counts are equal for an owner
that runs ahead by at most 1, 37 or any number of slices after each
batch, for one that only follows, and for Sound inside the board. With no
bound, the owner ran 12,125,326 of about 15.97 million slices ahead,
11,443,312 of them were confirmed, and it returned to a handoff 518
times. Most returns come from a second read that the menus make in one
field of eleven, typically a fifth to a quarter of a field after the
first: it costs that part of the field again, about what the wait was
before.

Board Worker time a field in a desktop Chrome whose Workers' Wasm calls
are slowed seven times (M4 Max, the same route). One run alternates
4-second blocks with and without running ahead, to compare both under
the same conditions; the first 0.4 s of a block are left out:

| Fields | Following: board, of it waiting | Running ahead: board, of it waiting |
| --- | --- | --- |
| 5,000–5,900, menus | 13.28 ms, 2.82 ms | 11.81 ms, 1.32 ms |
| 6,200–7,000, menus | 13.56 ms, 3.07 ms | 11.73 ms, 1.12 ms |
| 7,300–8,700, story | 13.72 ms, 1.88 ms | 12.67 ms, 1.28 ms |
| 3,000–4,200, intro | 18.29 ms, 0.90 ms | 16.30 ms, 0.45 ms |

The blocks of the story and the intro hold different scenes, so only
their waits compare: a run of the change's first revision gave 15.64 ms
and 16.26 ms of board time in the intro, in the other order. Whole runs
of that revision gave 3.1, 3.5, 3.0 and 3.3 ms of waiting a field in the
first menu window without it and 1.2, 1.3, 1.2 and 1.4 ms with it. What
remains is the return of the state (0.5 ms), its restore, and the second
reads. A phone measurement is still to be made.

Tests (`src/sound/remote_tests.rs`) drive the owner beside one that only
follows, as it was before, with the same records; after every batch and
every read the two must report the same time, release the same output
and return the same state or the same error:

- `a_steady_reader_finds_the_owner_a_margin_short_of_every_read`: a
  reader whose seventh read comes a slice early finds the owner two to
  eight slices short of every read, with everything it ran confirmed and
  no return.
- `two_reads_a_field_are_both_met_without_a_return`, with a frontier
  every slice, some within the margin of an expected read.
- `a_write_ends_the_run_and_is_applied_once`: a write behind the owner
  and one ahead of it both end the run, and a second write finds the
  first applied; only a write late in the run counts as a miss.
- `the_owner_follows_for_four_reads_after_an_interval_with_a_write` and
  `…_after_an_interval_main_recomputed`.
- `a_read_that_costs_most_of_a_run_holds_the_owner_back_longer_each_time`:
  4, 8, 16, 32, 64 and 64 reads, and a read early in the run does not.
- `the_owner_runs_no_further_ahead_than_the_longest_period` and
  `reads_of_a_sound_whose_time_began_again_are_forgotten`.
- `a_fault_met_ahead_is_left_to_the_record_that_reaches_it`: a 68000
  gives a DSP step a reserved input; the owner meets the fault ahead,
  returns, and fails at the same record as the follower, twenty slices
  into its advance, with the same output released; both reject what
  follows alike and return the same Sound at the fault's time. An owner
  with little time, which still has its plan at the fault, does the same.
- `a_read_before_the_handoff_is_rejected_as_before` and
  `a_write_that_is_rejected_is_not_held_against_the_owner`.
- `any_course_of_records_and_any_time_to_spare_leave_the_follower_s_sound`:
  24 seeded courses of 60 intervals with periods of 40 to 1,754 slices,
  early, late and displaced reads, writes, enables, intervals Main
  recomputes and budgets from none to unbounded.
- Five tests of `Cadence`: one and two reads a field, a second read in
  some fields, the margin, the holds and the longest period.

Two machine tests (`src/fast/remote_sound_tests.rs`) run a guest that
polls a 68000 counter once a field, writes a sample in one pass of
thirty-two and reads a second time in another, with an owner that runs
ahead beside one that follows: the machine must equal one with local
Sound every field, for an owner with time to spare and for two slower
ones, and while Main resolves the reads of every eighth field itself.

Twenty-eight deliberate faults each make a test fail: releasing output
that no record confirmed; keeping output the host took, or the RAM, or
the count of confirmed samples, across a return; planning again at every
frontier; keeping the plan after a write ahead of the owner or after a
return; no hold after an Abandon, after a costly read or write, or after
a write; a limit without the margin, or passed by 64 slices; any spacing
as a period; keeping the reads of an earlier Sound time; the speculative
time reported by an idle owner; after a fault while following, the old
bookkeeping as a whole, the records' time, the output or the plan kept;
no return after a fault met ahead; a miss held no longer than
a write; every read before the owner's time counted as a miss; a write
that shortens a hold; undisturbed intervals counted when the owner did
not run ahead, or across a miss; a rejected write counted as a miss; and
a read before the handoff that underflows.

### The SCSP gain's high fraction bits are tabled (#391)

`sound::synthesis::exp2` gives 2^x in Q30 for a Q16 exponent as the
product of up to sixteen tabled roots, one for each set fraction bit,
highest first, each product rounded down. TL attenuation, the EG and the
pitch LFO call it, the first two for every active slot of every sample.
The compiled loop had no branch: it multiplied fifteen times for every
call and selected each product or its operand. The function was 3.7% of
Sound's own samples in a native profile of the Machi story.

TL is a multiple of 1/16 octave and the EG level one of 1/64 octave, so
the low eight fraction bits are zero for both; only an amplitude LFO
value that is not a multiple of sixteen and the pitch LFO set them. The
256 products of the high eight bits are now built at compile time by the
same loop, and the roots of the low eight follow only when one is set:
one lookup for most gains, and a loop that branches on its data for the
others. Alone, the function takes about a fifth of the time for a gain
without low bits and up to half as long again for a pitch LFO's
(reviewer's microbenchmark: 5.1 ns before, 1.0 ns and 7.1–7.5 ns after),
which is one of a slot's three calls. Every exponent gives the same
integer as before, because the products are taken in the same order:
`every_gain_is_the_rounded_product_of_the_roots_its_fraction_selects`
compares the function with the sixteen-product definition for every
fraction over 27 octaves, where the callers use 21.

Machi story route, lean tier, remote Sound owner, native on an M4 Max,
8,700 fields, three rounds with both builds running at the same time and
the lower sum of each kept. The per-field digest of both CPUs, the
picture and the audio is unchanged in every field:

| Fields | Sound owner before | After |
| --- | --- | --- |
| 3,000–4,200, intro | 1,326 µs a field | 1,168 µs (−11.9%) |
| 5,000–5,900, menus | 1,328 µs | 1,168 µs (−12.0%) |
| 6,200–7,000, menus | 1,306 µs | 1,159 µs (−11.3%) |
| 7,300–8,700, story | 1,132 µs | 1,044 µs (−7.8%) |

The rest of the board and the renderer are within 1% in each window.
On a phone the Sound owner has its own core, where it was busy for
10–11 ms of a 16.7 ms field: this shortens its work and the wait of a
read that the owner had not run ahead to, but it was not measured there.

## Scheduling sealed raster and Sound events (#411)

The [dependency graph experiment](event-graph-experiment.md) released
ordered Sound batches and immutable raster prefixes alongside subsequent
board execution. In mixed AV playback it increased measured same-field
overlap from 0.20 to 1.18 ms per field. In longer paced runs the number
of presentation gaps over 20 ms rose from 40 to 60 per 600 fields.
The experiment was rejected. The production scheduler is unchanged.

## Direct tiers under an armed user break (#440)

Fighting Vipers arms User Break Controller channel A for the whole of a
fight: `BARA = 06100000H`, `BAMRA = 002FFF40H`, `BBRA = E4H` (CPU and
DMAC cycles, data access, read) in the SH7604's own mode. It guards
reads past the end of High Work RAM and never matches.

Relaxed playback declined both direct tiers while any comparison was
armed, so every master instruction took the ordinary step. Under lean
playback the caches are bypassed, and that step fetched each instruction
from the external bus and was charged the access: the master retired 40%
of the instructions a field holds, too few for the 128K that a hand-over
to the cache-model tier needs. The fight ran in slow motion at 60
presented fields a second.

- A comparison of data accesses now leaves the tiers running. The tier
  holds the address, mask and direction of each armed channel
  (`Ubc::data_watch`); an operand that these can match declines, and the
  ordinary step makes the access and the real comparison, with its size,
  data and sequence conditions. The watch ignores the low two address
  bits, which a wider access covers, so it never matches less than
  `Ubc::observe`.
- A pending break and a comparison of instruction fetches still decline
  every instruction. While either CPU compares its fetches or holds a
  pending break, lean playback returns to modelled timing from the next
  field, where the ordinary step is timed over the cache model. A CPU in
  standby issues nothing and is left out.
- Generated code makes no comparison. While the master's break is armed,
  a resident workload stays in the lean tier instead of being handed
  over.
- The watch is read from the controller at the start of every run of a
  tier. Programmed conditions take effect at a register read or with the
  on-chip clock, and both end a run. A learned idle iteration or counted
  wait is dropped when the watch changes.

`src/fast/watch_tests.rs` runs 600 programs of loads, stores,
multiply-accumulates and a PR load under random conditions of both
channels, some armed by the program itself in the middle of its run,
through the tier and through the ordinary step alone. In the modelled
tier the CPU, its clocks, the bus epochs, the break state and memory are
equal; in the lean tier the registers, break state and memory are. A
break is raised in about a fifth of the programs and taken in a tenth;
the others leave it pending behind the mask. The conditions a program
arms itself compare data cycles only (see the limits). Further tests
cover:

- a guard that is never met: no instruction leaves the lean tier, and
  the count equals the unguarded run;
- a guarded resident loop, which stays in the lean tier;
- a fetch comparison on either CPU, a break pending behind the mask and
  a CPU in standby, for the choice between lean and modelled timing;
- the slave CPU reading under its own comparison;
- a break armed by the host, by the on-chip clock or by an interrupt
  handler in the middle of a counted wait or an idle loop. The wait
  armed by the on-chip clock is run with the arming write at four places
  in the slice: written early, the wait is learned again within the
  slice, and only dropping it when the watch changes keeps the next
  slice from applying iterations past the armed comparison.

Twenty of twenty-three deliberate faults in the watch, the operand
checks, the tier selection and the handling of learned loops each fail a
test. The three that pass are guards of a learned idle iteration that
overlap: the iteration is dropped when the watch changes, and both the
probe and the repeat check that the watch is the one it was learned
under. With either of the others in place, the third decides only if a
DMAC or external cycle raises a break while the CPU idles behind the
mask.

Fighting Vipers, same input route as Ymir v0.3.3, fight scene, native on
an M4 Max, per 250 fields:

| | VDP1 command table changes | Master instructions a field | Board, median |
| --- | --- | --- | --- |
| Ymir v0.3.3 | 249 | | |
| Modelled timing | 249 | 117K–126K | |
| Lean before | 83–108 | 47K–51K | 8.6–9.2 ms |
| Lean after | 247–249 | 114K–125K | 9.2–9.6 ms |

The host was busy with other work, and the two lean builds ran at the
same time. The fixed build retires 2.4 times the instructions in a
field for about 5% more board time. In the web player in Chrome,
unthrottled and presenting 60 fields a second in both builds, the first
vertex of the first 384 commands changes in 50 of 300 fields before and
in 151 after, at 50K and 121K master instructions a field: the
instruction count of modelled timing above. No reference figure was
taken for the sampled changes in the browser. The playback Worker is
busy for 0.64 of the time in both.

Limits:

- A title that compares instruction fetches, or leaves a break pending
  behind the interrupt mask, runs every instruction of that CPU through
  the ordinary step. From the field after the comparison is armed or
  the break raised its pace is the modelled one, and its cost that of
  the timed step; the rest of that field keeps the bypassed caches.
- A fetch comparison that the program arms in the SH7604's compatible
  mode, with the read-back in the first word of a longword, breaks one
  instruction earlier in the lean tier than under modelled timing:
  entering the lean tier drops the prefetched word, and the next
  ordinary step fetches it again under the new conditions. `main`
  behaves the same; the 600 programs arm data comparisons only.
- An ordinary step's retained EX clock is left in the CPU by lean steps,
  which neither use nor clear it, while applied iterations of an idle
  loop or a counted wait shift it. It is not a register and the next
  ordinary step replaces it, but a lean idle iteration that follows such
  a step is not learned, and the applied and executed CPUs differ in
  that one field until then.

## Whole longwords of an SCU DMA into VDP2 VRAM (#443)

Panzer Dragoon's opening movie uploads each picture from High Work RAM
into VDP2 VRAM with a direct SCU level-0 DMA (`060Dxxxx`/`060Exxxx` to
`05E3xxxx`–`05E5xxxx`, address add `101H`). Relaxed playback took whole
longwords for an upload into VDP1 VRAM (`fast_scu_words`) and from the CD
data port (#361), but this one went through the ordinary arbiter beat by
beat: a sample of the board thread in the movie spent about 55% in
`grant_bus_transaction`, `advance_bus_transaction`,
`complete_bus_transaction`, `write_from`, `Vdp2::cpu_access_slots` and
the SCU's cycle preparation.

`fast_scu_vram_words` (`src/bus/transactions.rs`) takes the longwords
that complete strictly before the next device event in one step, under
the conditions of `fast_scu_words`: the bus is free, no CPU, DMAC,
refresh or external monitor is waiting, the channel stands at a whole
longword with a stride of `101H` and nothing buffered, and its source
read is pipelined behind the previous unit's writes. A longword is one
credited read clock and two halfword writes of one clock each plus the
wait for a CPU access timing (`Raster::vram_wait_clocks`). Devices, the
raster among them, catch up only at the next device event, so every
write of a span finds the raster where the first did and waits the same
clocks; the span is bounded with that unit and the renderer is flushed
once. A span stops at the boundary between the two halves of VRAM, whose
cycle patterns differ, before the last longword of the transfer, and at
the end of High Work RAM. `Scu::take_vdp1_words` is now the VDP1 case of
`Scu::b_bus_words`, which both paths share.

Panzer Dragoon, no input after the BIOS clock screen, lean tier, native
on an M4 Max that was busy with other work, both builds run at the same
time. Board time a field in milliseconds, per 1,000 fields:

| Fields | main, median / 95th / mean | this change, median / 95th / mean | mean |
| --- | --- | --- | --- |
| 0–2,999 (before the movie) | 1.2–2.4 / 2.8–4.9 / 1.9–2.4 | 1.1–2.3 / 2.7–4.9 / 1.8–2.3 | −4…−7% |
| 3,000 | 6.2 / 16.2 / 7.3 | 3.2 / 7.9 / 4.0 | −46% |
| 4,000 | 8.4 / 16.3 / 12.0 | 3.8 / 7.9 / 5.5 | −54% |
| 5,000 | 8.4 / 16.7 / 11.6 | 3.7 / 7.9 / 5.2 | −55% |
| 6,000 | 12.9 / 16.6 / 12.2 | 3.8 / 7.9 / 5.6 | −55% |
| 7,000 | 16.0 / 42.6 / 17.0 | 3.9 / 8.1 / 5.6 | −67% |
| 8,000 | 8.7 / 17.0 / 11.7 | 3.8 / 8.0 / 5.3 | −55% |

The rows before the movie differ by what two concurrent runs on a busy
host differ. In the movie a span carries 36 longwords on average. After
the change a sample of the board thread shows about 30% in the SH-2
tier, 16% in bus transactions with the spans among them, 12% in Sound
and 6% in VDP1.

In the web player in Chrome, unthrottled, both builds at the same time,
three windows of ten seconds from field 3,600: both present 59.7 to 59.9
fields a second; the playback Worker is busy for 0.71 to 0.75 of the
time before and 0.37 to 0.39 after, the video Worker for 0.23 and 0.16,
and the 95th percentile of the presentation interval is 27 ms and 23 ms.
No throttled or phone measurement was taken.

Code R's route has the same kind of upload. Both builds at the same
time, board time a field, mean of 1,000 fields: 6.9 to 2.8 ms from field
2,000, 6.0 to 2.6 ms from 3,000 and 11.8 to 3.8 ms from 8,000; the other
windows differ by −9% to +11%, which is what the host's other work
moves them. Chaos Seed is unchanged (within 3% in every window).

### Compatibility

Nine local retail routes give the same per-field digest of CPU
instruction counts, CPU registers, framebuffer and PCM, the same picture
hash and the same hash of the VDP1 command table as `main` in every
field: Machi (9,100 fields), Chaos Seed (6,000), Virtua Fighter 2 (3,300
and a 5,000-field fight route), Code R (8,200), Shining Force III
(9,700), Fighting Vipers (4,000) and Panzer Dragoon (6,000 fields into
the game and 9,000 of the opening movie).

`relaxed_scu_vram_upload_preserves_each_visible_bus_boundary` runs a
3,072-byte upload under sixteen combinations of display resolution,
cycle patterns of the two halves, destination, starting line, video
transport, refresh timer and stride, with a second channel that preempts
it and a slave CPU that claims the external bus between beats, and
compares with single beats after every step: the board clock, raster
counters, the active transfer, the external bus owner, the BSC's read
bus state, the read-ahead credits, the sound rendezvous identifiers, SCU
registers and VRAM, on the board and as the renderer replays it. Six
cases show the destination as a bitmap screen and compare the composed
picture until the field after the transfer.
`relaxed_scu_vram_upload_follows_the_board_around_it` repeats five of
them with CS3 as the BIOS sets it up (synchronous DRAM, refreshed), with
the line renderer relaxed playback runs with, with a 16-bit High Work
RAM, with a memory that enters and leaves self-refresh, with a CPU that
holds the bus lock for stretches, and with a second upload that follows
on the channel between two longwords while the read-ahead of the first
still stands; the BSC's registers are compared too, and all of VRAM at
the end. `relaxed_scu_vram_upload_composes_the_line_before_its_writes`
changes the width of the picture between two slices of an upload, so
that the span's flush is the only one before its writes, and compares
the picture of that field with and without the line renderer and the
video journal. `relaxed_scu_upload_stops_at_the_end_of_vdp1_vram` covers
the shared bound of the VDP1 path.

Twenty-five of twenty-seven deliberate faults fail a test, eight of them
taken from the independent review (the lock, self-refresh and bus-width
conditions, the flush left out or moved behind the writes, a source
access not marked as the last of its cycle, and the two alignment
conditions). Two pass, and change nothing a later step can see: a
read-ahead credit of two clocks instead of twice the write, and leaving
the other channels' credits alone. The credit is only tested for zero
and taken by the read that follows the span, and a channel can only
reach a span after a write of its own cleared the others.

The review ran about 16,400 random uploads (board set-up, display mode,
cycle patterns, indirect tables, start factors, preempting channels,
refresh, pipeline waits, an SH-2 DMAC beside the upload) and a guest
loop on a whole machine against single beats, and found no difference
in board state, replayed VRAM or pictures. Its limits:

- The video journal is coarser than with single beats: a span sends one
  flush and one VRAM range where the beats send two commands a halfword.
  The chunk boundaries inside a field and the clocks pending in the
  video domain at an arbitrary instant therefore differ; the replayed
  VRAM and the pictures do not.
- The conditions for a busy SCU unit, a cached pipeline wait and an
  external monitor are kept from `fast_scu_words`; no case was found in
  which leaving one out changes a result, and none is proven redundant.
- A hand-over to the exact scheduler in the middle of an upload was not
  tested.
- With an SH-2 DMAC block beside the upload, `main` and this change
  agree with each other and differ from single beats in the DMAC's
  timing in a few of the random cases. It exists without this change
  and was not analysed; #375 records such a drift of single beats.

## SCU spans beside a standing SH-2 DMAC (#451)

After #441 a Fighting Vipers fight has the guest pace of the reference
(249 changes of the VDP1 command table in 250 fields, as Ymir v0.3.3 on
the same input route) and about 1.7 times its host cost. Lean tier,
native on an M4 Max that was busy with other work, both programs at the
same time, CPU time of one field of a fight from a sampling profile of
each:

| Part | ours (`a6f0951`) | Ymir v0.3.3, single thread |
| --- | --- | --- |
| All threads | 12.3 ms | 7.1 ms |
| VDP2 composition | 5.3 ms | about 3.3 ms |
| SH-2 | 1.9 ms | about 1.9 ms |
| Bus arbitration, SCU DMA and SH-2 DMAC | 2.4 ms | not visible |
| VDP1 | 1.4 ms | about 0.6 ms |
| Sound | 0.8 ms | about 0.6 ms |

The picture is 704 by 480 interlaced with RBG0 and three normal screens.
Ymir's shares are those of its `sample` top-of-stack symbols, grouped by
name; they are not an ablation. In the web player in Chrome on the same
machine the playback Worker is busy for 0.68 to 0.86 of a fight and the
video Worker for 0.52 to 0.69, with 56 to 60 fields a second presented;
at a CPU slowdown of 2 the player presents 24 to 31.

The bus share is the one a reference does not pay. A count of the
completed bus transactions of a fight gives, per field:

- about 580 indirect SCU level-0 transfers of 30 bytes, one VDP1 command
  table each, from High Work RAM into VDP1 VRAM: 5,800 longword reads,
  three of each transfer for its table entry, 8,100 halfword writes and
  1,150 byte reads and writes;
- 896 sixteen-byte units of the master's DMAC from High Work RAM into
  VDP2 VRAM (CHCR `5E01H`) and 1,024 longword units into VDP1 VRAM (CHCR
  `5A01H`): 4,600 longword reads and 9,200 halfword writes.

`fast_scu_words` took none of the SCU longwords: it asked for a bus free
of everything else, and whenever one of these transfers is pending a
DMAC block is in progress. The DMAC cannot move meanwhile. Its next unit
waits for an external beat, or its last write waits in the buffer for
the bus, and `allocate_bus_transaction` grants a pending SCU cycle
before a DMAC that does not own the bus; the allocator passes such a
DMAC by without preparing or accepting anything. `Bus::dmac_stands`
names that state from the allocator's own conditions and
`Bus::scu_precedes_dmac` lets `fast_scu_words` take its longwords beside
it. The spans into VDP2 VRAM and from the CD data port still ask for a
free bus.

Per field of a fight the SCU's halfword writes through the arbiter fall
from 8,100 to 1,720 and its longword reads from 5,800 to 2,600. Board
time a field over 6,000 fields of the route, both builds at the same
time, the lower mean of three runs each:

| Fields | main | this change |
| --- | --- | --- |
| 2,000–3,899 (first fight) | 9.46 ms | 8.96 ms (−5.3%) |
| 5,500–5,999 (second fight) | 8.74 ms | 8.30 ms (−5.0%) |
| 4,050–5,049 (between fights) | 4.04 ms | 4.11 ms (+1.7%) |
| 1,700–1,899 (loading) | 4.87 ms | 4.98 ms (+2.1%) |

Five such comparisons of three runs each, on slightly different forms
of the predicate, gave −4.5 to −6.2% in the fights and +1.4 to +2.8%
outside them. Outside a fight `fast_scu_words` is entered about 30 times
a field, against 6,000 in one, so the change adds no work there; the
difference was not traced further and may be the placement of the code
around it. The runs include the harness's own per-field digest. No
browser measurement of the change was taken.

### Compatibility

Nine local retail routes give the same per-field digest of CPU
instruction counts, CPU registers, framebuffer and PCM, the same picture
hash and the same hash of the VDP1 command table as `main` in every
field: Fighting Vipers (6,000 fields), Machi (9,100), Chaos Seed
(6,000), Virtua Fighter 2 (3,300 and a 5,000-field fight route), Code R
(8,200), Shining Force III (9,700) and Panzer Dragoon (6,000 fields into
the game and 9,000 of the opening movie).

### Evidence and limits

`relaxed_scu_upload_passes_a_standing_dmac` runs twenty-two set-ups
with the new path and with a test-only flag that makes
`scu_precedes_dmac` refuse, which is `main`. A DMAC copies sixteen-byte,
longword, word and byte units from High or Low Work RAM into VDP2 or
VDP1 VRAM, in cycle-steal or burst mode, on the master, the slave or
both, or from and to the free-running timer, while SCU transfers of 30
to 64 bytes into VDP1 VRAM follow each other, direct or through an
indirect table of one or two entries. Each set-up runs in two runtimes:
as a build without tests arbitrates, where a DMAC whose last write waits in
the buffer is passed by, and with that switched off, as the bus tests
have it by default. A digest of the arbiter, both on-chip units, the SCU
and the clocks is compared at every step, and the whole serialised bus
at every sixteenth and at every start. Spans are taken beside the DMAC
in every set-up as a shipped build arbitrates; with the switch off none
is taken beside a DMAC that reads the timer, whose on-chip beat needs no
external bus and does not stand. In seven set-ups the DMAC is cancelled
and started again in the middle of every third transfer. A relaxed guest
cannot do that, because both CPUs are held while an SCU transfer is
pending; those set-ups only reach more states of the arbiter.
`relaxed_scu_upload_passes_a_standing_dmac_under_a_running_cpu` repeats
the comparison on a whole machine in both tiers, arbitrating as a
shipped build: an original guest loop starts its DMAC again whenever its
block has ended and stores to High Work RAM and to the B-bus meanwhile,
and an SCU transfer, direct or indirect, starts at every H-blank. The
same digest is folded at the end of every relaxed slice
(`Bus::fold_slice_digest`) and compared after every field with the
CPUs and the whole bus. The guest does not rewrite its DMAC inside a
block: that stops relaxed playback on `main` as well (#454).

Twenty faults were injected into the two predicates, one at a time,
against these tests. Six fail one: a buffered DMAC write taken as
standing without its retained wait, or never taken as standing; a DMAC
with an internal request; an idle DMAC journal taken as standing
whatever else; and the loss of the active grant or of the refresh
request, which both tests catch. Fourteen pass: an owning DMAC, a DMAC
in reset, a waiting on-chip beat and a write not yet accepted; the
other DMAC, a CPU's buffered write on either processor and the need for
any standing DMAC; an on-chip cycle in flight, a CPU group, the reset
owner and drains, and a CPU's pending write, waiting request or vector
fetch. Each of the fourteen only widens the span, and neither the
set-ups above nor the guest loop reach a state where it decides: the
allocator grants an owning DMAC and starts an on-chip beat before a span
is asked for, and it serves a pending SCU transfer before any CPU. They
are the allocator's and `fast_bus_free`'s own conditions and are kept
for that reason; that each is needed is not shown.

An independent review compared the two paths over about 440 random
programs of both DMACs and the SCU at the bus level, in both runtimes,
and over 21 machine runs with a per-slice digest, and found no
difference; its findings on the tests are the ones closed above. The
retail routes are compared once a field, not once a slice.

Not measured: the web player and a phone with this change. The
comparison with Ymir is of one input route on one host.

## Whole DMAC units from High Work RAM (#453)

The larger part of the bus share that #451 left is the master's on-chip
DMAC. Fighting Vipers copies a screen of 896 sixteen-byte units a field
from High Work RAM into VDP2 VRAM (CHCR `5E01H`), in fights and outside
them, and each unit went through the arbiter as four longword reads and
eight halfword writes. `Bus::block_units` (#374) takes such a unit whole
between two device edges, but it asked for a 16-bit source, which is Low
Work RAM, and `OnChip::plan_dmac_unit` timed eight halfword reads. A
count of the reasons why `block_units` declined gave, per field of a
fight, 893 units with the source as the only reason: no SCU transfer was
pending and no second channel enabled at those moments.

`block_units` now also takes a unit whose source is High Work RAM when
the BSC has it as longword synchronous DRAM, as the BIOS leaves it.
`plan_dmac_unit` times the reads at the width of the source: four
longwords, the first and the fourth marked as the DMAC's `dma_read32`
marks them. A unit is twelve grants then, not sixteen, for the grant
count the sound thread follows. High Work RAM in any other set-up
stays on the ordinary path: the ordinary 32-bit area a reset leaves,
which a boot without a BIOS keeps, DRAM, pseudo-SRAM and a 16-bit area.
So do the partial units of `block_prefix`.

Board time a field over 6,000 fields of the Fighting Vipers route, lean
tier, native, against the branch of #451, both builds at the same time:

| Fields | #451 | this change |
| --- | --- | --- |
| 2,000–3,899 (first fight) | 9.14 ms | 8.10 ms (−11.4%) |
| 5,500–5,999 (second fight) | 8.41 ms | 7.59 ms (−9.7%) |
| 4,050–5,049 (between fights) | 4.27 ms | 3.09 ms (−27.6%) |
| 1,700–1,899 (loading) | 5.01 ms | 3.86 ms (−23.0%) |

The figures are the lower mean of three runs each; the three runs of a
build differ by at most 0.02 ms. The BIOS logo, which has no such block,
is unchanged (1.04 ms).

In the web player in Chrome on the same machine, the same route, this
change and #451 together against the build before both, both players
running at the same time, three windows of ten seconds in the first
fight each:

| | before both | #451 and this change |
| --- | --- | --- |
| Playback Worker busy | 0.66–0.68 | 0.54–0.57 |
| Fields presented a second at a CPU slowdown of 2 | 42.9–44.0 | 49.5–51.1 |

The guest's pace is the same in both: the VDP1 command table changes in
the same number of fields and the master runs the same instructions a
field. The video Worker is not affected (0.51 busy).

### Compatibility and evidence

Nine local retail routes give the same per-field digest, picture hash
and VDP1 command table hash as `main` in every field: Fighting Vipers
(6,000 fields), Machi (9,100), Chaos Seed (6,000), Virtua Fighter 2
(3,300 and 5,000), Code R (8,200), Shining Force III (9,700) and Panzer
Dragoon (6,000 and 9,000).

The tests of the Low RAM units run with a High RAM source as well, and
their set-up now arbitrates as a build without tests does (the skip of a
blocked local DMA write was off in it):

- `relaxed_whole_units_equal_the_single_beats_through_refresh`: outside
  lean playback whole units equal the single beats in every compared
  part of the bus at every step, with refresh periods of 9, 40 and 54
  counts. No unit is taken from High RAM as a 16-bit area, nor as a
  32-bit ordinary area, DRAM or pseudo-SRAM.
- `relaxed_whole_units_keep_burst_tail_and_peer_order`: burst mode, a
  count that leaves less than a unit, and the slave reading between the
  master's units.
- `lean_whole_units_cross_device_edges_at_most_one_unit_early`: in its
  set-ups lean playback is never behind the single beats, at most one
  unit ahead, and ends the block at their clock; a save state keeps a
  held unit. This is not a bound against the single beats in general,
  which run ahead of the exact scheduler themselves (#375): over random
  blocks under the BIOS's BSC set-up the review below saw lean playback
  a unit behind them at some step in 425 of 2,875 cases from High RAM
  and in 602 of 2,875 from Low RAM, which is `main`'s.
- `lean_whole_units_follow_the_exact_scheduler_over_a_page_upload`: the
  same bound against the exact scheduler over a block of 9,200 units,
  and the block ends in the same step.
- `a_lean_machine_uploads_a_page_in_whole_units_and_restores_a_hold`: a
  whole machine ends with the same VRAM as one that takes no unit, from
  either RAM. A page from High RAM ends within its first field, so a
  block of 50,000 units from High RAM to one destination gives the field
  that ends inside a held unit; the state saved there continues as the
  machine it came from.
- `lean_whole_units_end_a_block_at_the_exact_scheduler_s_clock`: against
  the exact scheduler lean playback is never behind and at most one unit
  ahead at every step, over 46 set-ups from High RAM beside the 166 from
  Low RAM. From High RAM it ends the block at the exact scheduler's
  clock in 45 of them and one clock early in one. The last unit of a
  block is not a whole one and its relaxed beats can end early; the
  single beats that `main` uses for the whole block end up to 24 clocks
  early in the same set-ups. One clock is what these set-ups show, not a
  bound: over random blocks the review saw one clock in 20 of 7,700
  cases from High RAM and in 21 of 2,875 from Low RAM under the BIOS's
  set-up, and two clocks in 9 of about 12,900 with other wait settings.

Nine faults were injected one at a time. Eight fail a test: sixteen
grants counted for a unit, the first or the last read not marked, the
reads timed as halfwords or the Low RAM reads as longwords (a test then
does not end), High RAM admitted at any width or at any 32-bit set-up,
and High RAM refused. The ninth, Low RAM admitted at any width, passes
and cannot do otherwise: area 0 is always sixteen bits wide, and the
condition is `main`'s.

An independent review compared whole units with the single beats
outside lean playback over about 120,000 random bus-level cases (BSC
set-ups, sources and destinations at the ends of their memories and in
mirrors, both channels, the slave's DMAC, SCU transfers, CPUs reading
memory) and 1,200 whole machines under a guest loop, and lean playback
with the exact scheduler over about 31,000 cases, and found no
difference and no case outside the bound of one unit where High RAM is
synchronous DRAM. It found that the change first admitted every 32-bit
High RAM, where lean playback with DRAM or pseudo-SRAM drifts as the
single beats do, and that no test covered those set-ups; the admission
is now the synchronous DRAM alone and the first test has their rows.
With a CPU's write or on-chip read in flight during a span the review
saw relaxed spans differ from single beats in 335 of 6,000 cases, the
same with this change switched off; playback takes spans only at a CPU
boundary and does not reach that state.

Not measured: a phone. The longword units into VDP1
VRAM (CHCR `5A01H`, 1,024 a field) still go beat by beat.

## VDP1 rows, erase words and command words in runs (#472)

The question behind this change was whether VDP1 could draw on the GPU
as VDP2 now composes there (#470). The measurement says no. Share of the
board thread's CPU samples over the last 1,000 fields of nine local
retail routes, `main` at `d7aa698`, native, lean tier:

| Route | VDP1 share of the board thread |
| --- | --- |
| Code R, race | 49–51% |
| Shining Force III, battle | 45–47% |
| Virtua Fighter 2, fight | 26% |
| Fighting Vipers, fight | 14–15% |
| Chaos Seed | 10% |
| Virtua Fighter 2 menu, Panzer Dragoon (two routes), Machi | 8–10% |

Storing the pixel (`plot`) is 5–10% of that. With the framebuffer stores
removed and the timing kept, VDP1's time fell by 0–16% in these routes.
What a GPU rasteriser could take over is therefore small, and what
remains cannot move: the time a command takes depends on its character
data (an end code ends a row, a transparent dot still takes its clock, a
colour calculation leaves a six-state pixel), the CPUs read the
framebuffer and the status while a command draws, and the scheduler
needs to know at which clock a command ends. The walk over the dots has
to stay where the clock is.

The cost was in that walk. For every dot `draw_dot` divided out the
screen position, the Gouraud correction and the character address from
the start of the row (seven divisions), `try_draw_run` rebuilt the row's
geometry when it was not retained, and tried the one-to-one row span
(above, "VDP1 rows at one character dot per screen dot") that the
distorted sprites of these scenes never qualify for. They walk
37,000–162,000 dots a field in calls of 16–127 clocks. Chaos Seed and
the idle Panzer Dragoon route spend their VDP1 time in the blank erase,
one word an event (32,000–57,000 events a field), and every command
table was fetched one word an event (8,000–13,000 events a field).

`Vdp1::draw_rows` now walks a command's rows for the clocks it is given:

- the screen position and the Gouraud correction step by their
  remainders, as `Point::lerp` and `lerp` would give them for each dot,
  and the character dot by `TextureLine`'s own increment; a call that
  resumes inside a row divides once to find where it is;
- the row's cursors live in locals while its dots run and are put back
  as the one-clock engine leaves them; the row itself is built in place
  and dropped again where that engine would not have retained it;
- a dot that needs neither a framebuffer read nor a six-state write is
  stored after `plot`'s own clipping tests, on values hoisted to the
  command;
- the row span is tried once a row, for commands that can qualify.

`advance_erase` takes the words its clocks have time for as a row run
(`erase_span`, which the display erase already used under another
name), and `advance_with_bus` gives a VDP1 that is not running all its
clocks at once. `fetch_command_words` reads the words of a command table
that precede the decoding one in a run.

The one-clock engine (`advance_phase`, `draw_next`, `overlap_fetch`) is
as it was, and a call of one clock goes through it: no row run, no
command run, and one erase word dot by dot as before. Three things it
shares with the runs did change in form and not in result: `lerp`
returns an end that equals the other without dividing, `draw_dot`
decodes a character dot through two helpers that the runs use too, and
a VDP1 that is not running reaches `advance_erase` without the event
loop around it.

### Measurements

Native, lean tier, the last 1,000 fields of each route, `main` and this
change running at the same time. The machine was shared and loaded, so
the figures are shares of each process's own CPU samples (1 ms apart),
and the change of VDP1's time is taken against the rest of the board
thread, which does the same work in both builds:

| Route | VDP1 share of board, before | after | VDP1 time | board time |
| --- | --- | --- | --- | --- |
| Code R, race | 48.5% | 32.1% | −50% | −24% |
| Shining Force III, battle | 44.7% | 31.6% | −43% | −19% |
| Virtua Fighter 2, fight | 26.1% | 16.2% | −45% | −12% |
| Fighting Vipers, fight | 14.9% | 9.9% | −37% | −6% |
| Chaos Seed | 10.2% | 3.0% | −73% | −7% |
| Panzer Dragoon | 7.7% | 3.4% | −58% | −4% |
| Virtua Fighter 2, menu | 7.8% | 4.3% | −46% | −4% |
| Panzer Dragoon, idle | 8.7% | 5.7% | −37% | −3% |
| Machi | 9.9% | 7.9% | −21% | −2% |

CPU cycles of the whole process over the whole route (boot, loading and
the render thread included) fall by 0.1–4.5%: Chaos Seed −4.5%, Shining
Force III −4.0%, Virtua Fighter 2 fight −3.3%, Fighting Vipers −2.6%,
Code R −2.6%, Panzer Dragoon −1.9% and −2.5%, Machi −0.8%, the Virtua
Fighter 2 menu −0.1%.

A command of 200 by 200 dots in isolation, in a temporary benchmark that
is not in the tree, cycles a command on the same machine: a distorted
sprite with end codes 1.92M to 0.98M (about 45 to 23 a dot), with
Gouraud shading 2.02M to 1.19M, a polygon 1.23M to 0.55M; a distorted
sprite of 14 by 14 dots 15,100 to 7,900.

In the web player in Chrome on the same machine, both players running
at the same time, three windows of ten seconds each:

| Route | Playback Worker busy, `main` | this change |
| --- | --- | --- |
| Code R, race | 14.6% | 12.3% (−16%) |
| Shining Force III, battle | 13.8% | 12.5% (−9%) |
| Virtua Fighter 2, fight | 53.0% | 49.9% (−6%) |
| Fighting Vipers, fight | 53.7% | 51.5% (−4%) |

At a CPU slowdown of 5.5 the Virtua Fighter 2 fight presents 21.4 fields
a second instead of 20.1 (each of the three windows is higher, by
5–9%), and Shining Force III 42.8 instead of 40.7. The guest runs the
same instructions a field in both. The gain is smaller than native: the
profile that guides the WebAssembly build (#251) has no counts for the
new functions.

### Compatibility and evidence

Nine local retail routes give the same per-field digest of both CPUs,
the picture and the audio as `main` in every field: Machi (9,100
fields), Chaos Seed (6,000), Virtua Fighter 2 (3,300 and 5,000), Code R
(8,200), Shining Force III (9,700), Fighting Vipers (6,000) and Panzer
Dragoon (6,000 and 9,000).

`row_runs_match_one_clock_execution_on_generated_command_tables`
advances 200 generated command tables in random chunks, with and without
the runs' own character reads, and compares the whole state with one
advanced a clock at a time at every cut, 6.8 million clocks in all. The tables hold every command code and CMDPMOD bit, all eight
colour modes, characters dense in end codes and transparent dots,
vertices on, across and outside the clipping areas, every framebuffer
layout, both interlaced fields and both parities of a high-speed shrink.
The ports are busy at random, VRAM words change under a command, and
blank erases of random length begin beside the commands and go on after
the last one. Three smaller tests take what its tables do not reach: one
call longer than the erase's 32-bit phase counter holds, characters that
start in the last word of VRAM, and a command table address that only a
restored state can hold, which the command-word run leaves alone.

Forty-five faults were injected into the new code one at a time;
forty-three fail a test (one by not ending). They cover the extra dot's corner, the
remainders at a resumed dot, the direct store's conditions and clipping
tests, the end-code rules, the six-state overlap, each cursor's
write-back, the character address of a flipped or half-sampled row, the
erase's word budget, row setup, idle advance and its split, and every
condition of the command-word run. The two that pass change nothing that can be
observed: an erase run that stops one word short of the row's end leaves
that word to the next step, and the test for a row that is not a whole
number of words cannot fail, since the registers give an erase area's
edges in units of sixteen dots (or the framebuffer's width) and a save
state with an odd edge is refused.

An independent review ran its own generator against the change:
602,000 command tables and machine states (far and wrapping tables,
undefined mode bits, vertices to the 16-bit limits, register and VRAM
writes and frame changes between calls, single calls of up to a million
clocks) with no difference between runs and single clocks, and 300,000
of them through `main` as well with identical results from both builds,
which is the check that the one-clock engine itself did not change. It
compared `advance_erase` with `main`'s loop over 200,000 erase states
and `erase_span` with repeated `erase_dot` over 200,000 spans. Of its
38 injected faults the tests of the tree left three that matter, on the
three paths named above, which have their tests now.

Not measured: a phone, and the same comparison in a wasm32 build. The
WebAssembly profile (#251) is not regenerated here.

## The rejected parallel designs, measured on retail routes (#474)

Twelve experiments tried to run part of the board beside the rest: a
slave SH-2 Worker (#281), conservative lookahead (#408), a two-phase
slice (#410), an event graph (#411), optimistic slave batches (#412)
with their refinements (#421–#426), and an adaptive hybrid (#413). All
were rejected on measurements. This section looks at them again from
`main` at `1a1a811`, asks what they had in common, and records the
decision for each. The change it led to is the next section.

### What the archived results have in common

- **Every workload was a generated guest.** None of the twelve reports
  measured a retail title, and none counted how often the two SH-2s of
  a real game depend on each other. The rejections and the gains both
  describe loops written for the experiment.
- **The unit of work is smaller than a hand-off.** Relaxed playback
  cuts time into 256-clock slices, about 1,755 a field, and each slice
  is a chain: the master runs, then the slave, then the devices, and
  the next slice's master sees all three. A slave slice is 1–2 µs of
  host work. A blocking hand-off cost 5–20 µs in the archived Chrome
  runs (#281: 6.2–6.5 µs per job; #424: 13–15 µs per one-slice job).
  #281, the fixed arm of #408 and every arm of #413 synchronised once a
  slice and ran at a half to a quarter of `main`, with no misprediction
  at all in the hybrid's independent case. Prediction was not what
  failed.
- **Batching pays for the hand-off and meets the dependency.** #412
  hands over sixteen slices at a time and computes one batch ahead, and
  is the only design with a repeatable uncapped gain (+33% to +97% on
  independent loops). It commits nothing once the master stores to
  memory or either CPU polls a shared word. #421–#425 narrowed the
  check to bytes and values and made cancelling cheaper; a restart
  still blocks on a sixteen-slice reply (45–75 µs against 4–6 µs to run
  the turn serially), and one success resets the back-off, so an
  intermittent dependency is slower than a constant one.
- **Three of the twelve were not parallel.** #410 journals a slice on one
  thread, in the timed tier that the player no longer selects by
  default; #411 regrouped host tasks around the same board thread.
  #426, the last of the series, replaced long counted polls on one
  thread.
- **Cross-origin isolation was a secondary reason each time.** The
  Worker prototypes need `SharedArrayBuffer`, which GitHub Pages cannot
  enable with headers. A service worker can add them, which no report
  considered; that is a change to how every user loads the site and is
  not made here.

### What the retail routes show

Native, lean tier, last 1,000 fields of nine local retail routes: host
time per field in the three parts of a slice.

| Route | Master (ms) | Slave (ms) | Devices (ms) | Slave share |
| --- | ---: | ---: | ---: | ---: |
| Virtua Fighter 2, fight | 3.15 | 2.88 | 9.11 | 19% |
| Fighting Vipers, fight | 2.37 | 2.10 | 6.60 | 19% |
| Virtua Fighter 2, menu | 1.62 | 1.53 | 5.49 | 18% |
| Shining Force III, battle | 3.65 | 2.36 | 6.01 | 20% |
| Chaos Seed | 2.58 | 5.63 | 3.92 | 46% |
| Panzer Dragoon | 3.73 | 0.88 | 1.96 | 13% |
| Panzer Dragoon, idle | 3.49 | 0.63 | 5.70 | 6% |
| Code R, race | 1.19 | 0.38 | 2.17 | 10% |
| Machi | 1.43 | 0.46 | 1.35 | 14% |

The slave SH-2, the only part the twelve experiments tried to move, is
a fifth of the board thread in the heavy 3D scenes; the devices are
three fifths. A slave that never touched shared memory could free no
more than its share.

How often the CPUs depend on each other was counted on the same routes.
A batch of slices is dependent when a CPU loads a 16-byte granule of
work RAM that the other CPU stored within the batch, in the order the
board runs them. Only the lean tier's loads and stores of work RAM are
counted, so device registers, the input-capture strobe and DMA come on
top. Share of the batches in which the slave touched work RAM:

| Route | Slave active (slices) | 1 slice | 4 | 16 | 64 | 256 | a field |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Virtua Fighter 2, fight | 95% | 2.9% | 13.3% | 34.6% | 57.1% | 71.8% | 99.2% |
| Fighting Vipers, fight | 97% | 0.8% | 4.2% | 17.4% | 33.2% | 44.0% | 90.4% |
| Virtua Fighter 2, menu | 99% | 0.9% | 3.6% | 9.9% | 17.9% | 30.6% | 94.0% |
| Shining Force III, battle | 43% | 10.5% | 51.0% | 73.7% | 89.8% | 96.4% | 100% |
| Chaos Seed | 39% | 0.0% | 0.2% | 0.6% | 3.0% | 11.9% | 77.7% |
| Panzer Dragoon | 9% | 2.2% | 8.4% | 28.1% | 71.1% | 97.6% | 100% |
| Code R, race | 3% | 47.1% | 55.6% | 71.2% | 85.8% | 95.8% | 100% |
| Machi | 0.6% | 34.5% | 63.8% | 87.2% | 96.4% | 98.7% | 100% |

In the 3D fighters the slave works in nearly every slice and is
independent of the master's stores of the same slice 97–99% of the
time. The dependency is real but short: it appears as soon as slices
are grouped, at sixteen (the batch #412 needs to pay for its hand-off)
in a tenth to a third of the batches, and over a field always. Sega's
library streams work from the master to the slave through a buffer in
work RAM within the frame, which is this pattern.

So the two requirements exclude each other. A hand-off that sleeps
needs batches of sixteen slices or more, where a tenth to a third of
the work is discarded and the discarded batch is the expensive case. A
single slice is independent but lasts 1.2–1.6 µs, less than one
sleeping hand-off. Two threads on this host exchange a spinning
hand-off in 70–95 ns and a sleeping one (mutex and condition variable)
in 4.5–4.9 µs, so only a slave thread that never sleeps could run slice
beside slice. In the browser that needs shared memory, hence
cross-origin isolation, and a core held at full load for a gain bounded
by the slave's share. The phone this player is tuned for is limited by
its total CPU work under a thermal cap, and a waiting core adds to that.

Other emulators agree. Ymir, Mednafen, Kronos, Yabause and MAME's ST-V
driver run both SH-2s on one thread, in steps of at most 32 cycles or
one instruction, and move one-way consumers to other threads: the VDP
renderers behind a queue of writes, and the SCSP with its 68000.
Deterministic multithreading (CoreDet, Kendo) pays for its barriers
with quanta of 10,000 to 200,000 instructions; a slice here holds about
a hundred.

### Decisions

| Design | Decision | Reason |
| --- | --- | --- |
| Slave SH-2 projection (#281), hybrid (#413) | Rejected | One sleeping hand-off a slice costs more than the slice; the hybrid falls back to the same hand-off. |
| Conservative lookahead (#408) | Rejected | Proves independence only for loops that read no data memory and declines the lean tier. |
| Two-phase slice (#410) | Rejected | Not parallel; timed tier only; slower in every browser run. |
| Event graph (#411) | Rejected | Regroups host tasks; the board thread stays the bottleneck. |
| Optimistic slave batches (#412, #421–#425) | Rejected | 10–35% of sixteen-slice batches of the 3D routes hold a dependency (57% at sixty-four); the gain is bounded by the slave's fifth. |
| Long counted polls (#426) | Rejected | Not parallel; slower reader/writer pairs and a state defect; #354 covers the polls that matter. |
| Slave thread that spins, slice beside slice | Not built | Needs shared memory (cross-origin isolation through the service worker) and a core at full load; ceiling a fifth of the board thread in three titles, less in the others. |
| A one-way consumer on its own thread: Sound | Adopted, below | Same state as local Sound; the owner existed and was idle in the heaviest titles. |

## Sound stays with its owner through CD audio and a hidden request (#474)

The remote Sound owner (`src/sound/remote.rs`) is the one cross-thread
design in the runtime. It fits the findings above: Sound's inputs are
Main's writes, which are recorded with their time, and Main takes Sound
back before it reads it. In the two heaviest local titles it was never
engaged. Two hand-off rules declined it, and neither was about what the
games do.

**An enabled interrupt request.** A hand-off required the SCSP's MCIEB
to be zero, so that Sound could not interrupt Main while remote. Virtua
Fighter 2 and Fighting Vipers keep MCIEB at 0x20, the request the 68000
makes by a write. Over the last 1,000 fields of both routes the request
was raised on none of 1.75 million slices, and the SCU masked it on
more than 97% of them. The rule is now about what Main can observe.
With a source enabled in MCIEB, Main hands Sound off only while the SCU
masks the request (IMS bit 6) and no DMA channel waits for it (start
factor 5): a raised request then only latches IST bit 6. Whoever
computes the interval, the owner or Main's local recomputation, reports
whether any of its slices ended with the request raised, and Main
signals it when Sound returns. The accesses that could tell the
difference return Sound first: a read of IST, a write that clears IST
bit 6 or unmasks the request, and a write that makes a channel wait for
it. A direct-tier CPU access holds before the instruction, as a Sound
read does; any other access recomputes the interval locally. Main's own
write to MCIEB is an ordinary record while the SCU hides the request,
and needs canonical Sound otherwise, as before. So does the write that
starts an SCSP DMA, which can copy a value from sound RAM into MCIEB;
the review found that `main` did not watch it. Main does not hand Sound
off while such a transfer is in flight. With no source enabled
nothing changes: the SCU accesses hold nothing, which is what Code R,
Chaos Seed and Machi do several times a field. The case the earlier
text admitted remains, narrower: a 68000 that enables a source itself
while Sound is remote raises a request Main does not expect. It is
exact while the SCU hides it and is signalled when Sound returns
otherwise, where it used to be lost if the request had been reset by
then.

**CD audio.** The SCSP captures one external sample from the CD block
at the start of each sample period, and the capture moves the CD
block's play position. The hand-off therefore required a silent CD
block, and CD audio played on 99% of the slices of a Virtua Fighter 2
fight, 46% in Fighting Vipers and 45% in Panzer Dragoon. Main now keeps
the CD block and takes the samples itself. Which slices capture a
sample follows from Sound's time alone, on the fast path and on the
exact one, so Main takes the same samples in the same slices as local
Sound would, and records those of a playing track for the owner, which
replays them into the slices they were taken for. An interval that
changes Sound's enable carries no CD audio: Main recomputes it. This is
a precaution, since the 68000's reset leaves the fast path; the review
found the same captures on both paths. An owner that receives a sample
for a slice that captures none reports an error instead of playing it.

Each sample is a record, on the owner and in the log from which Main
can recompute the interval, and an interval ends only when Main reads
Sound. A guest that plays a track and never reads Sound would keep one
interval, with a log of 575 KiB a second. Main therefore takes Sound
back at a slice boundary once the log reaches 256 KiB, 27 fields of CD
audio, as it does for a read. This bounds the log of Main's writes too,
which `main` did not: 16,384 word writes. A first limit of 64 KiB cost
2–4% more hand-offs on the three routes that play a track and seldom
read Sound (Machi, Code R, the Panzer Dragoon title); at 256 KiB Machi
has six more in 9,100 fields and the others none.

With CD audio arriving in every other slice the owner cannot run ahead
to the expected read (#388) in those intervals: it follows the records.

### Measurements

Native, lean tier, last 1,000 fields of each route, `main` and this
change at the same time. Board time excludes the owner's share, which
runs on another thread in the player:

| Route | Board, `main` (ms/field) | Board, this change | Change | Owner, `main` | Owner, this change | Returns per field |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Virtua Fighter 2, menu | 5.97 | 4.15 | −30% | 0 | 1.56 | 1.48 |
| Panzer Dragoon | 3.99 | 3.37 | −16% | 0.59 | 1.08 | 0.33 |
| Fighting Vipers, fight | 5.86 | 5.01 | −15% | 0 | 0.88 | 1.36 |
| Virtua Fighter 2, fight | 7.68 | 6.63 | −14% | 0 | 1.01 | 1.04 |
| Chaos Seed | 6.33 | 6.18 | | 0.86 | 0.87 | 0.88 |
| Panzer Dragoon, idle | 5.71 | 5.83 | | 0.80 | 0.80 | 1.46 |
| Shining Force III, battle | 4.80 | 4.70 | | 1.12 | 1.13 | 0 |
| Code R, race | 2.33 | 2.29 | | 0.95 | 0.96 | 1.02 |
| Machi | 2.21 | 2.19 | | 1.72 | 1.83 | 1.08 |

Four such paired runs during the work gave −22% to −30% for the menu,
−16% to −20% for Panzer Dragoon, −15% to −17% for Fighting Vipers and
−14% to −15% for the fight. The last five routes hand Sound off as on
`main`, with the same hand-offs and returns a field; their differences
(−6% to +2% over the four runs) are the spread of the paired runs.

Web player in Chrome on the same host, `main` and this change in two
players at the same time, three windows of ten seconds, the GPU
compositor on. Busy share of the Playback Worker and of the sound
Worker, which holds the owner:

| Route | Playback Worker, `main` | this change | Sound Worker, `main` | this change |
| --- | ---: | ---: | ---: | ---: |
| Virtua Fighter 2, fight | 48.4% | 41.5% | 0.0% | 7.4% |
| Fighting Vipers, fight | 46.3% | 40.6% | 0.0% | 6.6% |
| Panzer Dragoon | 23.6% | 20.7% | 3.4% | 6.7% |
| Shining Force III, battle | 13.9% | 13.9% | 4.7% | 4.8% |
| Machi | 12.7% | 12.8% | 5.3% | 5.3% |
| Code R, race | 12.6% | 12.7% | 7.7% | 7.7% |
| Chaos Seed | 9.8% | 9.8% | 6.1% | 6.1% |

All fourteen players hold 59.8–59.9 fields a second with no audio
underrun. With the CPU throttled 5.5 times, the nearest this host comes
to the phone:

| Route | Fields/s, `main` | this change | Playback Worker, `main` | this change | Sound Worker, `main` | this change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Virtua Fighter 2, fight | 22.1 | 26.5 | 99.7% | 98.8% | 0.0% | 12.8% |
| Fighting Vipers, fight | 22.0 | 26.2 | 99.7% | 98.9% | 0.0% | 11.4% |
| Panzer Dragoon | 43.4 | 53.2 | 92.6% | 90.6% | 9.1% | 23.9% |
| Code R, race | 59.7 | 59.7 | 53.3% | 53.3% | 31.7% | 31.6% |
| Machi | 59.7 | 59.7 | 52.1% | 52.4% | 21.7% | 21.9% |

Two players that run below full speed do not reach the same field at
the same time; the windows of each pair lie in the same fight or
flight. Two players of `main` side by side differed by less than 0.1
points of Playback Worker share on Machi, so the pairs are not biased
by their order.

Two costs showed up in these pairs during the work and were removed.
Returning Sound at every SCU access that could observe a request, also
with no source enabled, cost Code R 0.8 points of Playback Worker share
unthrottled and 4.7 throttled: it opens the mask every other field.
Asking the CD block in every slice whether a track plays cost Code R
and Machi 0.6–0.9 points throttled, in the search for the track of the
current sector; Main now asks once for each captured sample, as local
Sound does. A small difference remains on the titles that gain nothing;
the last paragraph of this section has its size.

The pairs above were taken before the review's fixes, which add the
bound on the log. With the first of them, Panzer Dragoon repeated at
43.5 and 52.5 fields a second throttled; unthrottled, Virtua Fighter 2
read 48.7% and 42.8% and Fighting Vipers 39.3% and 33.4% of the
Playback Worker. The fighters' throttled pairs had left their common
scene by the windows.

On the final code, three throttled pairs each of Code R and Machi read
52.4% and 52.9%, 53.4% and 54.0%, 54.3% and 54.0% for Code R, and 52.3%
and 52.9%, 52.1% and 52.4%, 51.7% and 52.1% for Machi: 0.3 to 0.4
points more of the Playback Worker on average at 5.5×, under 0.1 point
unthrottled, with the same 59.7 fields a second and frame times. The
native board time of the two routes does not show it (−1% to −2% in
three pairs). Its source was not isolated.

### Compatibility and evidence

Nine local retail routes give the same per-field digest of both CPUs,
the picture and the audio as `main` in every field: Machi (9,100
fields), Chaos Seed (6,000), Virtua Fighter 2 (3,300 and 5,000), Code R
(8,200), Shining Force III (9,700), Fighting Vipers (6,000) and Panzer
Dragoon (6,000 and 9,000). Sound is with its owner for most of every
field of the four routes the tables show.

The tests run original guests on three machines, one with the owner,
one that recomputes every interval itself, and one with local Sound,
and compare the master CPU, the clocks, the audio and work RAM field by
field (`src/fast/remote_sound_tests.rs`):

- a 68000 that raises its request under the SCU's mask, with the source
  enabled by the 68000 or by Main, and a master that reads IST and
  clears the latch many times a field;
- the same request with a master that opens the mask, where the handler
  must run at the opening or at the request, at three timings;
- the host reading IST, clearing the latch and taking Sound back
  between fields;
- a DMA channel set to wait for the request, by its mode and by its
  enable, which keeps Sound local until the transfer has run;
- no source enabled: the same SCU accesses leave Sound with its owner
  for the whole run;
- a source that Main enables while the SCU shows the request, by a CPU
  write and by the host, which returns Sound first, and under the mask,
  by a CPU write and by the host's word, straddling longword and low
  byte, which are records and arm the interval;
- an SCSP DMA the host starts that copies a source into MCIEB, while
  the SCU shows the request and under the mask, by word, longword and
  bytes, and one still in flight when Sound gets its owner;
- a request that a host read showed by a local recomputation and that
  must stay latched when that recomputation becomes Main's Sound;
- the mixed guest's CD track through the owner, with no local
  recomputation, SNDOFF/SNDON under it, which recomputes, and 200
  fields of it with no read, where the log stays within its bound and a
  machine without the owner recomputes each interval from its samples.

`src/sound/remote_tests.rs` checks the owner alone: the request a
return reports is that of its own interval and of no slice it ran
ahead; `captures` gives the samples Sound takes in each of 20,000
slices, with Main's writes among them; a sample is replayed into its
slice and rewinds an owner that ran ahead; a sample for a slice that
captures none is refused by both owners with the same error.

Forty-one faults were injected one at a time into the new code: each
condition of the hand-off rule and of `sound_request_observed`, the
arming at the hand-off and by Main's record, the holds and the settles,
the signal at each kind of return, the owner's request across run-ahead,
rewind and hand-off, the capture count, the sample's record, its
channels and its slice, the feed check, the log's bound, the SCSP DMA
start and the transfer in flight. All of them fail a test. The first pass left four, each a test
that was missing: the latch after a local recomputation without the
owner, a channel's enable alone, an enable change under CD audio, and a
record of Main's that held instead.

An independent review read the change against `main` and tried to
break the equivalence with tests of its own. A randomized run took four
guests through eight seeds of 140 fields on three machines each (an
owner that runs ahead on random budgets, a machine that recomputes, and
local Sound), with random host actions between the fields: IST reads
and clears, mask changes, MCIEB by word, longword and byte, MCIRE and
MCIPD, DMA modes and enables on the request's factor, SNDON and SNDOFF,
and sound RAM reads. It compared the CPUs, the SCU, the CD block, the
SMPC and Sound. It repeated the request scenarios on the lean tier and
with every instruction on the ordinary step, and compared `captures`
with the fast and the exact path over 40,000 slices with SNDOFF and
SNDON among them. Nothing diverged. What it did find is fixed: the
unbounded log, the SCSP DMA start, and four of its 24 injected faults
that the tree's tests passed (the straddling longword and the low byte
of MCIEB, a request dropped when a recomputation becomes Main's Sound,
and a record of Main's that does not arm the interval). A second pass
over the fixes found the bound and the DMA rule sound, asked for the
limit to be measured against write-heavy intervals, which led to the
256 KiB above, and for the hand-off to wait for a transfer in flight.

Not measured: a phone, and browsers other than Chrome. The WebAssembly
profile (#251) is not regenerated here.

## Shared memory on an isolated page (#476)

The player's threads exchange messages, and a message is taken only when
the receiving thread returns to its event loop. The Playback Worker does
not while it computes a field. `SharedArrayBuffer` and `Atomics.wait`
remove that limit, but only on a cross-origin isolated page, which needs
two response headers that a static host such as GitHub Pages cannot
send. This section records what the messages cost, what shared memory
changes, and how a browser turns it on.

### What the messages cost

Chrome, an isolated page, no slowdown, per field of the Playback Worker
in the web player (local retail routes, one run each):

| Route | Field (ms) | In WebAssembly | Wait at a read of Sound | Record posts | Video chunks | PCM replies |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Virtua Fighter 2, fight | 7.72 | 7.12 | 0.20 | 0.13 | 0.07 | 0.014 |
| Fighting Vipers, fight | 8.01 | 7.48 | 0.17 | 0.10 | 0.06 | 0.014 |
| Machi | 2.61 | 2.10 | 0.13 | 0.09 | 0.05 | 0.014 |
| Panzer Dragoon | 3.66 | 3.36 | 0.05 | 0.07 | 0.05 | 0.014 |

About 0.12 ms of each remainder is the measuring harness's own per-field
log. The transport is therefore 0.2 to 0.45 ms of a field, 3 to 6% of
the heavy ones, and replacing it cannot gain more than that. The wait at
a read is about one hand-over a field: 0.08 ms until the owner starts on
the request, 0.05 ms of its remaining computation and 0.05 ms back
(Virtua Fighter 2).

The larger cost of messages is not time on a thread. An input report
that the page posts while a field is computed is applied when that field
has ended, or where the field happens to wait for Sound. The nine local
retail routes all collect their pads once a field, at raster line 208
(Machi, Chaos Seed, Virtua Fighter 2, Fighting Vipers, Panzer Dragoon)
or 224 (Code R, Shining Force III) of 263. A report that arrives before
that point of the field in progress could still be seen by it; one that
is applied after it is seen a field, 16.7 ms, later.

### What is built

`web/shared-ring.js` is a queue of whole entries in shared memory for
one writer thread and one reader thread, with a bell the reader can
sleep on. Three of them are used where `crossOriginIsolated` is true:

- **The relaxed Sound link.** Main's records and requests go to the
  owner in one queue; its PCM, its returned state and its errors come
  back in another. The owner serves its queue from one message per
  field until Main's end entry, running ahead to the expected read
  while it has nothing to serve, as before. Main waits for a return
  with `Atomics.wait` and so computes a relaxed field without leaving
  it. The Rust interface (`advance_remote_sound_field`,
  `RemoteSoundOwner`) is unchanged, and so are the records, the
  returned packets and what each side computes. An entry is never
  split and may fill at most half its queue, which is what an empty
  queue can take wherever its head stands; a batch of records over
  that (a hand-off of all of sound RAM is 530 KB against the 1 MiB
  queue) travels in pieces that the owner joins. A queue that stays
  full, an owner that reports an error or does not answer through
  fifty whole waits of 100 ms end the link as a transport failure
  does: Main recomputes from its own log and keeps Sound until the
  next boot or state load. Only waits that ran their whole time count,
  so a suspended page does not end the link.
- **Input reports.** The page queues each report as it posts it. The
  Playback Worker reads the queue at the start of a field and at each
  of the field's yields, eleven or more a field, and applies what it
  finds. Each report carries a serial number and is applied once, in
  order, from whichever of the two routes delivers it first. The queue
  delivers a report only as the direct successor of the last one seen
  by either route. A report the full queue could not hold, or one of
  an epoch the Worker has not reached, is therefore left to its
  message, as before, and so is every report after it until that
  message has arrived.

Without isolation none of this is used and the threads exchange
messages as before; no path was removed.

Isolation is a setting of the browser, off by default. The service
worker keeps it as the presence of a cache outside the shell's prefix,
so it outlives a release, and while it is on adds
`Cross-Origin-Opener-Policy: same-origin`,
`Cross-Origin-Embedder-Policy: require-corp` and
`Cross-Origin-Resource-Policy: same-origin` to the shell's responses,
from its cache or from the network. `?isolate=1` turns it on and
`?isolate=0` off; without the parameter the page only asks. A page
that is not in the state the setting asks for reloads itself once (a
session flag stops a second attempt): that is the page that turned the
setting on or off, and a forced reload, which bypasses the service
worker. It does not reload once play has begun. The player loads
nothing from another origin, so `require-corp` blocks nothing.

### Measurements

Each pair is the same build twice at the same time, in Chrome with the
GPU compositor, served with the isolation headers, one side with the
shared paths switched off. The machine ran other work throughout, so
only the pairs are compared, never one run with another pair's.

The Sound link alone, transport per field (ms), three pairs a route:

| Route | Wait at a read | Records | PCM replies | Field |
| --- | --- | --- | --- | --- |
| Virtua Fighter 2, fight | 0.16 → 0.14 | 0.09 → 0.07 | 0.013 → 0.019 | 7.05 → 6.95, 7.45 → 7.47, 7.38 → 7.18 |
| Machi | 0.14…0.31 → 0.11…0.18 | 0.11…0.21 → 0.07…0.10 | 0.02 → 0.03 | 3.37 → 3.39, 2.55 → 2.52, 3.97 → 3.71 |
| Panzer Dragoon | 0.07 → 0.05…0.07 | 0.11…0.14 → 0.08…0.09 | 0.02 → 0.03 | 4.09 → 4.08, 5.71 → 5.68, 5.36 → 5.31 |
| Fighting Vipers, fight | 0.33 → 0.25…0.27 | 0.15…0.20 → 0.11…0.14 | 0.02 → 0.04 | swamped by the machine's load |

The link saves 0.05 to 0.15 ms of transport a field, every time, and
the field changes by less than the pairs scatter: about 1% at best. A
shorter yield interval (4,096 clocks, so that the owner lags less) cost
0.4 to 0.9 ms a field and was dropped. With WebAssembly slowed
sevenfold, the phone's proxy, the Machi field was 12.53 → 12.56 and
13.13 → 13.06 ms, at 59.7 fields a second on both sides: the wait at a
read is then the owner's remaining computation (0.44 ms), which a
transport cannot shorten. Slowed tenfold, where the player no longer
keeps up, five pairs ran at 55.98 → 55.07, 56.86 → 57.42, 56.75 → 57.09,
54.82 → 55.42 and 57.69 → 58.46 fields a second, and three more with
both shared paths and an input report every 16.7 ms at 56.10 → 56.65,
57.00 → 58.53 and 56.97 → 58.08, and three with a report every 7.3 ms
at 57.19 → 57.93, 55.76 → 55.84 and 56.24 → 56.17: about 1% more
fields where every field counts. (Two earlier pairs under the sevenfold
slowdown ran 3 to 4% fewer fields on the shared side, 44.2 → 42.9 and
43.7 → 41.9, at a moment when both sides took 22.5 ms a field against
12.5 in every other run of that setting; the eleven saturated pairs
above did not repeat it.) So the link alone is not a speed-up worth its own change.
It is adopted for what it allows: a field that no longer leaves its
thread can only take input from shared memory, and with both paths the
player is not slower anywhere it was measured.

Input, with the page re-sending its current state every 7.3 ms so that
reports fall anywhere in a field. "In time" is the share of reports
applied before line 208 of a field that was being computed when they
were sent; each of those is seen one field earlier than a report
applied after that field:

| Route (field) | In time, messages | In time, shared queue | Wait until applied, messages | Shared queue |
| --- | ---: | ---: | ---: | ---: |
| Virtua Fighter 2, fight (8.0 ms) | 0.7% | 32.1% | 1.64 ms | 0.22 ms |
| Virtua Fighter 2, fight (11.0 ms) | 1.2% | 51.0% | 3.24 ms | 0.39 ms |
| Fighting Vipers, fight (6.2 and 8.4 ms) | 0.5% | 36.3% | 1.09 ms | 0.27 ms |
| Fighting Vipers, fight (11.0 ms) | 0.7% | 47.4% | 3.74 ms | 0.45 ms |
| Machi (2.0 ms) | 0.0% | 6.7% | 0.12 ms | 0.05 ms |
| Machi, WebAssembly slowed tenfold (17.6 ms), a report every 16.7 ms | 0.0% | 56.5…60.8% | 8.7…12.9 ms | 1.4…1.5 ms |

Of the reports that arrive while a field is computed, messages deliver
1 to 2% in time, because a field seldom waits for Sound before its pad
collection, and the queue 56 to 80%; the rest arrive after line 208 or
after the field's last yield. The longer a field takes, the larger the
share of all reports that gain a field: a third at 8 ms, half at 11 ms,
more where a field fills the frame, as on a phone. Averaged over all
reports that is 5 to 9 ms less from a press to the picture that shows
it on this desktop, and about 10 ms where fields fill the frame.

The Sound link without the input queue is worse than messages here: a
field that never leaves its thread takes no message at all, and the
share in time fell from 0.7% and 0.5% to 0.0%, the wait rising from
1.27 to 1.54 and from 1.17 to 1.36 ms. The two are therefore adopted
together or not at all.

### Compatibility and evidence

The results are the same with and without shared memory. In
`scripts/pwa.mjs`, on a page the service worker has isolated, a player
on the shared paths is compared with an emulator in the page that
keeps Sound to itself, on two original guests, each through two cold
boots, stepped fields and free-running ones: the clocks and the picture
of every field, the PCM as a stream, and both CPUs, the 68000 and
Sound's registers at each paused return. One guest leaves Sound with
its owner for whole runs; the other (a master that reads a 68000
counter in sound RAM a few times a field and writes it back) takes
Sound back inside fields, about 600 times. Input reports sent
meanwhile must each be applied once, and some by a field in progress.
The same comparison passes in Firefox 146 and in a WebKit 26 build
when the test server sends the headers itself (local runs; CI runs
Chromium).

Five local retail routes were stepped the same way on the shared paths
against local Sound in the page: Virtua Fighter 2's fight (5,000
fields, 721 returns of Sound), Code R (8,200, 1,117), Shining Force III
(9,700, 1,444), Chaos Seed (6,000, 748) and Fighting Vipers (6,000,
4,623). Four are identical throughout. Fighting Vipers is identical in
its clocks, its pictures and its state, and in its PCM except at its
two SMPC clock changes (fields 2469 and 3415). A clock change replaces
Sound and discards the PCM not yet drained, and a machine whose Sound
is with its owner has more of it undelivered than one with local
Sound: 1,474 and 1,420 samples more on the message link, which `main`
loses as well, and 1,258 and 346 to 1,098 on the shared link, which
delivers sooner. The pictures of that route have the same digest on
both links. That loss is `main`'s and is recorded as #478.

Fourteen faults were injected one at a time into the browser
comparison: a record batch lost, a PCM reply dropped, the PCM of a
return dropped, a return asked for one slice early, a returned state
not restored, an owner's error not reported, the queue's wrap marker
ignored, the end entry not sent, a report applied by both routes (each
fence removed in turn), the yields not reading the queue, a piece of a
split batch dropped, the pieces joined out of order (both with every
batch forced into pieces of 61 bytes, which by itself changes
nothing, also on the Virtua Fighter 2 route), and an owner that does
not run ahead. Thirteen fail. Several of them end in Main's local
recomputation, with correct results, and are caught by the counts the
test takes. The fourteenth, the owner that does not run ahead, is a
difference of speed only. `scripts/shared-ring.test.mjs` checks the
queue against a model through 240,000 random operations at four sizes
and across two threads with replies, an entry of the limit at every
head position, a split batch, and the input routes for order, single
application, epochs, a report the queue missed and a full queue. Six
more faults injected there each fail a test: the queue applying past a
missed report, the epoch not checked, a message of another epoch not
counted, the handed-over serial ignored, a limit over half the queue,
and a writer that sleeps through a release.

The independent review of this change found the three defects those
last tests cover, all on the shared paths and none changing a result:
a batch of records over half the queue could be refused for ever on an
empty queue (the review reproduced it with a hand-off of all of sound
RAM: a 5 s stall, then local Sound for the rest of the boot), a report could be
applied not at all after the input queue had been full, and a writer
could sleep 100 ms through the release it waited for.

The same test covers the setting: off on a first visit, on with
`?isolate=1` after one reload, still on without the parameter and
offline, on again after a forced reload, off with `?isolate=0`.

Not measured: a phone, and Safari. The slowdown used as the phone's
proxy stretches WebAssembly only, so what a message costs on a phone's
slower cores is not in these numbers. Safari runs the nested module
Workers behind a service worker today, with or without this setting
(WebKit bug 322883 concerns that combination), and has not been tried
with the setting on. An installed copy on iOS keeps its own storage,
so the setting has to be turned on from inside it. Turning the setting
on for everyone is a separate decision and not part of this change.

## Isolation by default (#479)

#476 left isolation off unless a browser turned it on. The project owner
decided on 2026-12-29 that it is to be the default. The service worker
now adds the headers to the shell's document unless this browser turned
them off: the choice is the presence of a cache
`saturn-rust:isolation-off:<scope>`, set by `?isolate=0` and removed by
`?isolate=1`. The page writes that cache itself before it asks the
active worker, so the choice also holds when the active worker is still
a release from before the setting. The opt-in cache of the one release
that had it the other way round is deleted on activation.

Every other response of the shell carries the headers whatever the
choice. A page that was isolated before the choice changed (it was in
use and did not reload, or another tab turned isolation off) still
needs them on the Workers it starts: without them an isolated page's
Video and Sound Workers are blocked and the player does not start. They
cost a page that is not isolated nothing.

What a visitor sees:

- **A browser that already runs a release** gets the new one as before,
  once its tabs have closed, and is isolated from that visit's first
  response. Nothing reloads.
- **A first visit** is answered by the network, before the service
  worker exists. When the offline player is ready the page reloads
  itself once into the isolated page. It does so only while nobody has
  used it: after an event of a pointer, a key, a control (`click`,
  `input`, `change`, which is what assistive technology delivers) or a
  drag, with a dialog open, or once play has begun, it stays as it is,
  plays with messages as before, and the next visit is isolated. The
  same holds after a forced reload, which bypasses the service worker.
- **A browser that cannot be isolated** (the reloaded page is still not
  isolated) is remembered in `localStorage`, and its later tabs do not
  reload; a page that finds itself isolated clears the note. With the
  note set, `?isolate=1` takes effect at the visit after. A page inside
  a frame, and a browser without `crossOriginIsolated`, do not reload
  at all and write no note.
- **A browser whose isolated player cannot start** notes that in a
  cache of its own, `saturn-rust:isolation-failed:<scope>`, which turns
  isolation off, and reloads once. If the player then starts, the note
  stays until the next release activates, which tries isolation again,
  or until `?isolate=1`; it is not the browser's own choice and
  `?isolate=0` is not set. If the player fails again without isolation,
  isolation was not the reason: the note is taken back and the failure
  is shown. Where the server sends the headers itself the reload
  changes nothing and the note is taken back the same way. The page
  first waits for its own decision about the setting, so the two
  reloads cannot follow each other. This is the way back for the
  engines listed below as not verified; a start-up that hangs instead
  of failing is not covered.
- **A page its service worker does not control whose player cannot
  start** reloads once, plainly. A forced reload is answered from the
  network while the Workers it starts come from the service worker's
  cache, which are two releases while an update waits: the review
  reproduced `Unknown playback message` that way between the releases
  before and after #482. The plain reload is answered by one release.
- **A browser that refuses the service worker or its storage** is not
  isolated and plays with messages.

A shared Sound link that did not carry its entries in time (#476: a
queue that stays full, an owner that does not answer) is not opened
again by that page; the next boot uses the message link, where before
it would have tried the queues again. Other failures of Sound's
transport leave the link in use.

`scripts/pwa.mjs` now expects:

- the first visit to become isolated, and both guests to be identical
  on the shared paths of that default page;
- isolation offline, at an address with a fragment, and after a forced
  reload;
- `?isolate=0` off and still off without the parameter, `?isolate=1` on
  again;
- a page that received an event before it could ask for its setting not
  to reload, and to be isolated at its next visit;
- such a used page given `?isolate=0` to stay isolated with a player
  that starts, and its next visit not to be isolated;
- a page whose Workers cannot be created while it is isolated to end
  not isolated, with a player that starts, the note set and the
  browser's own choice untouched;
- a page whose Workers cannot be created at all to end with the failure
  shown and no note;
- a used page whose Workers cannot be created while its service worker
  does not control it, after a forced reload, to end controlled and
  isolated with a player that starts.

Each of these fails with its part removed: the used-page condition, the
headers on every other response, the fragment, the note read by the
service worker, the note taken back, the plain reload of an
uncontrolled page (seven mutations). The save-state scenarios that run with the service worker
now run on the isolated page. Tests and probes that opened the player
with a plain browser context raced the first visit's reload
(`scripts/ci-runner.test.mjs` failed two runs in three); they block the
service worker now, as the suite's contexts do.

The independent review found the dead player after `?isolate=0` on a
page that does not reload, the activations without a pointer or key
event, the fragment, the reload of every new tab where isolation cannot
be had, the choice lost to an older active worker, and the missing way
back, and in a second pass that the way back must not be the browser's
permanent choice and must not race the page's own reload; it found no
reload loop, no loss of stored data across an
interrupted start-up (a saved session resumed on the same timeline in
every round), and no break in the transition from the previous release.
It injected three faults into the Sound link over three boots each (an
owner that does not answer, one that sleeps seven seconds, one that
throws): the failing boot stayed identical to local Sound after its
stall, and the next boots were identical on the message link. Since
then only the first two end the link for the page.

The real player through its own service worker (no headers from the
server) was tried locally in three engines: one reload into isolation,
then the comparison of the two guests on the shared paths against local
Sound, identical in each.

| Engine | First visit | Shared paths |
| --- | --- | --- |
| Chromium 145 | one reload, isolated | identical, 9 and 602 to 609 returns of Sound |
| WebKit 26 (Playwright's build) | one reload, isolated | identical, 9 and 602 to 609 |
| Firefox 146 (Playwright's build) | one reload, isolated | identical, 9 and 602 |

In those builds a Worker and a Worker it creates are both isolated and
exchange a `SharedArrayBuffer` when their scripts come from the service
worker with the headers. Firefox did not start the player at all when
this was first tried, isolated or not; that was the display canvas's
hand-over, fixed separately (#481). WebKit once logged two aborted
Worker script loads of the page that was reloading; the reloaded page's
player was complete.

Not verified: a phone, Safari itself (the WebKit build is not Safari's
process model, and WebKit bug 322883 about nested module Workers behind
a service worker stays open), an installed copy on iOS, which keeps its
own storage and so makes its own first visit, in-app browsers, and
assistive technology itself (the review used `element.click()` and
synthetic drag events). The speed and input measurements are those of
#476; they were not repeated for this change, which alters no path of
the isolated or of the plain page.
