# WebGPU submission, indexed scanout and partial composition

[Issue #458](https://github.com/takahirox/saturn-rust/issues/458) · Related to #138 and #288.

**Keep the software player.** The new queue schedule removes the large
page-tick delay and the new indexed decoder does real work on the adapter.
Neither result establishes reliable delivery or recovery. All five changes
remain in the [archive](../experiments/issue-458/). There is no new
production code, setting, dependency or runtime choice of renderer.

The [checked matrix](../experiments/issue-458/results.py) contains 447
windows (213 paced), 24,152 measured fields, 16,664 direct receipts
and 824 differential display checks. Counts include deliberate reuse
and separately identified diagnostic runs. No experiment independently
clears the release gate. The indexed decoder and batched history pass
are the strongest candidates for future work if presentation ownership
and recovery are solved.

## Scope and controls

All arms used `4b828af750d0070f350491065af9b299ba0c0140`. The
[builder](../experiments/issue-458/build.sh) uses public merge
`83f1dda8caf0cc79d3ad33ffc13b851d40ae898a` with the identical Git tree. The player,
core, fixtures and build inputs match the tree used by
[#456](gpu-rendering-issue-456.md). We rebuilt software (accelerated Wasm
byte-identical to the normal web build), [#449](gpu-rendering-issue-449.md)
and #456 here. The harness uses the existing instrumented software page,
a separate Wasm package per build and fresh player instances. No private
firmware or game data entered the measurements.

The [driver](../experiments/issue-458/windows.mjs) selects these fixed
programs before launching a player. Names occur in the raw labels.

| Name | Program |
| --- | --- |
| off | Software scanout and normal Canvas or WebGL display |
| rows64 | #449 retained rows with grouped prefixes |
| rowsrotdelta | #456 packed spans and sampled rotation, immediate whole fields |
| rowsrotdelta64 | #456 with grouped prefixes |
| rowsrotdeltaring | #456 with the page tick |
| rowsrotdeltalab | Same features as immediate #456 in the candidate build |
| + early | Submit private work without waiting for the PCM admission message |
| + index | Indexed NBG0, character memory and CRAM |
| + batch | One GPU history update pass |
| + arena | Reusable packet and one indexed source upload |
| + tile | Binned composition, sharing the compact JS layout with arena |
| + earlyindexbatcharenatile | Combined candidate |

The [overlay](../experiments/issue-458/lab.patch) applies on top of #456.
Individual experiments share a Wasm build. Comparisons to the rebuilt
#456 binary include code generation differences. The tile arm includes the
combined compute pass and staging array, without the Wasm arena. The
combined arm can consume borrowed Wasm bytes synchronously. The arena-only
arm copies them before it can yield. No code chooses an arm from the
workload. All arms retain normal unsupported-operation handling.

## Design and Saturn constraints

### Queue and credit

[Brimir's GL notes](https://github.com/coredds/brimir/blob/master/src/gpu/gl/README.md)
describe per-context fences and delayed CPU reads. The
[paraLLEl update](https://www.libretro.com/index.php/parallel-rdp-update/?noamp=mobile)
explains the cost of advancing a frame context too early and the benefit
of issuing useful batches promptly. Here a generation is the packet,
sequence, epoch and any host observations. GPU destinations can be shared
in [queue order](https://gpuweb.github.io/gpuweb/#queues). The producer
still owns at most two unacknowledged fields.

1. Pack the sealed field in the Video Worker, submit its changed sources
   and composition into private storage and suppress view redraw during
   partial work. No page request or animation tick occurs.
2. Wait for the matching PCM admission message if still pending. On a
   stale generation drain partial work and invalidate continuity.
   Acquire the canvas only for the final draw. Refuse a repeated
   GPUTexture object in the early path. This identity check cannot
   detect compositor coalescing across textures.
3. The draw follows composition on the same queue. Both submissions
   share a validation scope and one [completion notification](https://developer.mozilla.org/en-US/docs/Web/API/GPUQueue/onSubmittedWorkDone).
   Continue replay while these settle. Reuse needs no synthetic draw.
   Deliver in FIFO order behind prior retirements. The page joins PCM
   and releases credit after its synchronous callback. Saves drain the
   work. Device, submission and transport errors remain observable.
4. The timestamp diagnostic separately tests two mapping buffers indexed
   by generation. The queue orders resolve and copy, while a mapped
   buffer belongs to its slot until unmap. Neither timing queries nor
   pixel readback run in normal trials.

### Resident data

[Ymir's D3D12 changes](https://github.com/ymir-emu/Ymir/releases)
illustrate the importance of latching scroll at the correct boundary.
YabaSanshiro describes [explicit coverage and fetch](https://www.yabasanshiro.com/blog/2026-05-09_vdp1_emulation_with_compute_shader)
and [per-pixel composition](https://www.yabasanshiro.com/blog/2026-05-31_new_vdp2_emulation).
The new coverage is a 512 × 256 four-bit NBG0 bitmap, bank zero,
RGB555 CRAM, unit scale, constrained windows, priorities and no colour
calculation. Each captured row owns 256 unscrolled VRAM bytes, 16 palette
words, the relevant VDP1 front surface, registers and latched back
colour. The common stride includes padding. The GPU receives only changed
word intervals plus changed latches after initialization. Its shader
addresses the scrolled nibble, looks up CRAM, handles index-zero
transparency and composes with sprite, priority, window and back screen.
The [guest](../experiments/issue-458/guest.py) modifies scroll, palette
and bitmap in the MIT Prism Courier loop.

Historical versions of the same guest addresses can coexist at different
beam positions. CPU memory remains authoritative. The last eight dots
reproduce both held words. The new native negative control failed state
equality with the direct-colour two-dot tail even though the on-screen
comparison passed. It now mutates both VRAM and CRAM after each beam
edge and compares serialized state after reconstruction.

This is a cache of sampled memory ranges. There is no general VDP1 VRAM
mirror, GPU command interpreter or speculative read of live guest state.
VDP1 command order, clipping, mesh, feedback, erase, CPU reads and swaps
stay with the existing core. The archived rotation path still evaluates
coordinates, coefficients and fetched samples on CPU. Pattern names,
other palette banks, unsupported formats, partial beam writes, mosaic
and clocked fetches outside the capture predicates keep the software
journal path. These restrictions limit the potential benefit.

### History, encoding and tiles

Double density keeps the same three RGBA8 surfaces. The old raw weave
must be readable by both opposite-parity neighbours until motion finishes.
A second compute pass reads an independent list of changed rows and
updates the prior texture. This saves commands while retaining the
full raw traffic. It avoids a parity-only swap that would expose stale
unchanged rows. The exact affected set, correction reversion, edges,
threshold, integer fade, rounding and discontinuity rules stay in #456.

One Rust vector retains packet capacity. JS validates intervals and
destinations, adds offsets and optional bins, and issues one write.
Scatter and composition share a compute pass in compact modes, with a
dispatch boundary for storage dependencies. Bind groups and pipelines
are reused. Bundling a single final triangle would leave compute untouched.
The [paraLLEl tile strategy](https://github.com/Themaister/parallel-rdp-standalone)
inspired the binning experiment. A CPU-built list of aligned 16 × 8 bins
drives one VDP2 compute workgroup per tile. Each bit enables a row of
16 pixels. Combine both input spans, round out to tile edges, and
invalidate all columns on a latch or software replacement. The indexed
arm also invalidates the row on any bitmap interval since it may include
palette data. No hash, approximation or inter-workgroup barrier is needed.
Motion still uses exact dirty rows and retained presentation.

## Measurements

Apple M4 Max, macOS 27.2.1, headless Chrome 159.0.8154.113 with
`--enable-gpu`, Apple metal-3, bgra8unorm, non-fallback. Node 26.12.1,
Playwright 1.58.2, Python 3.13.13, Rust 1.100.0, wasm-bindgen 0.2.129,
Binaryen 127. All builds used the same SIMD, tail-call and PGO settings.
LLVM reported discarded stale profile counts. All windows run real
AudioWorklet and the original producer. Only capacity and diagnostic
windows remove pacing. Each comparison goes forward then backward.
Numbers separated by slashes give the two runs in order. Two repeats
show spread but do not support a precise population tail estimate.

### Fixed work

Clean, 40 warmup plus 48 measured fields. Fields per second include
delivery of every field. Absolute rates over these short windows are
sensitive to initialization and browser load.

| Arm | Mixed | Sparse | Indexed |
| --- | ---: | ---: | ---: |
| Software | 497 / 475 | 377 / 368 | 317 / 416 |
| #449 | 1086 / 1146 | 842 / 1253 | 275 / 322 |
| #456 immediate | 791 / 853 | 848 / 1185 | 229 / 281 |
| Early | 833 / 795 | 1067 / 868 | 268 / 291 |
| Index | 797 / 712 | 956 / 1096 | 770 / 653 |
| Batch | 928 / 878 | 1013 / 1157 | 305 / 339 |
| Arena | 805 / 750 | 1091 / 978 | 314 / 315 |
| Tile | 755 / 744 | 1200 / 1218 | 310 / 331 |
| Combined | 914 / 968 | 1188 / 1168 | 934 / 947 |

* **Schedule.** Both combined mixed runs used 96 submissions and
  48 validation/queue joins. Immediate #456 used 48 of each. The
  extra submission has no consistent throughput advantage.
* **Resident memory.** On indexed scroll, 10,752 rows per run changed
  from software uploads to GPU composition. The combined arm sent
  3,324,672 source bytes and 150,912 index bytes versus 13,762,560
  software RGBA bytes in #456. The gain is real within this subset.
  It does not remove the cost of CPU-visible captures and saved-state
  reconstruction or solve the shared presentation failures.
* **History.** Over 24 double-density mixed fields, 2,700 copies became
  24 dispatches. Both update 8,064 rows (10,321,920 bytes written).
  The new list adds 32,256 bytes. Both retain 2,293,760 source texture
  bytes across the two sizes. Batch alone improved this window but
  still trailed #449. GPU queries are quantized in 0.065536 ms steps
  here. The new update measured 0 at p50 and one step at p95 in both
  combined mixed diagnostics. Zero is below resolution. The old copies
  are outside the pass timers, so use whole-window costs for the choice.
* **Preparation.** Arena reduced mixed source write calls from 144 to
  48 and packing from 9.1 / 9.5 to 7.4 / 8.8 ms total. Staging and
  validation remain, as do per-row snapshots. Throughput changed in
  opposite directions across the pair. One compact compute pass times
  both scatter and composition, while #456 times composition alone.
* **Tiles.** Sparse updated 517 groups of 16 pixels instead of
  384 × 20 groups under scanline reuse. Index bytes grew from 1,728
  to 2,216. Combined mixed still needed 268,800 groups plus binning,
  with index bytes rising from 53,952 to 215,424. The tile-only arm
  lost to #456 in both mixed runs. Sparse results overlap the control's
  spread. There is no general win to adopt.

S-video fixed-work capacity gave 515 / 563 versus 1000 / 856 fields/s
on mixed, 653 / 636 versus 701 / 704 on dynamic rotation and
260 / 286 versus 276 / 282 on the low-video loop (software versus
combined). The loop still uses uploaded software output. Repeated
Prism frames exercise retention and count as unchanged in the archive.
Do not use them as redraw throughput.

### Playback, overlap and audio

In the S-video mixed control (40 + 48 fields), median start-to-callback
time was 2.7 / 2.9 ms software, 1.9 / 1.6 #449, 33.4 / 33.4 ring,
1.8 / 1.7 #456 immediate prefixes, 2.3 / 1.9 early, 1.8 / 1.9 combined.
Pacing held near 60 fields/s. The ring packed during the wait. Neither
the ring nor the new schedule submitted a consecutive final draw before
the previous join. Removing the tick wait accounts for most of the
latency reduction versus the ring.

**PCM ordering.** The previous counter only established whether the
Video Worker had processed an admission message. The page can already
have accepted PCM while the worker is busy. We reran the paced
controls, timestamping acceptance on the page when the audio callback
returns or its promise resolves. The worker brackets `queue.submit()`
after encoder finalization. Both use `performance.timeOrigin + performance.now()`.
We use the same 0.31 ms cross-worker margin as the overlap analysis.
A return more than 0.31 ms before acceptance counts as before, a start
more than 0.31 ms later counts as after, and the rest are uncertain.

| Private submissions across both run orders | Before | After | Uncertain |
| --- | ---: | ---: | ---: |
| Mixed early | 0 | 72 | 24 |
| Mixed combined | 0 | 65 | 31 |
| Sparse early | 0 | 3 | 93 |
| Sparse combined | 0 | 2 | 94 |

The worker had yet to process the message for all 384 batches. The
[timestamps](../experiments/issue-458/admission.csv) show that 142
submissions began after page admission. None clearly preceded it. The
remaining 242 are uncertain. These host timestamps cannot establish
when shaders executed or when the Worklet played the samples.

The separate paced ablation also benchmarks the new build with all
five additions disabled. On mixed its p50 was 2.8 / 2.5 ms. Early
alone gave 2.7 / 2.3, index 3.0 / 2.1, batch 2.2 / 1.8, arena
2.2 / 2.2, tile 1.9 / 2.3 and combined 2.0 / 1.7 ms. The latter
had p95 2.4 / 2.4 ms, against 3.3 / 3.5 on software. The #456
immediate control had one 38.2 ms outlier and 189 underflow frames.
On sparse after just 40 fields, the candidate build with no additions
was already at 1.7 / 1.5 ms and combined was 1.6 / 1.5. Early
measurements overstate the benefit versus warmed software. On the new
indexed guest the paced decoder alone reached 2.0 / 1.9 ms and combined
1.7 / 1.8, versus 3.9 / 4.1 for the same build without the additions
and 2.9 / 3.5 for stock software.

In the unpaced mixed [pool experiment](../experiments/issue-458/profile.mjs),
6 / 8 consecutive draws and 17 / 16 private batches started before
the previous validation/queue join without queries. With queries these
counts were 9 / 15 and 21 / 22. Capacity fell from 1028 / 992 to
894 / 841 fields/s. Of 47 adjacent pairs, the submission-to-join
interval intersected the next producer field 37 / 40 times with queries
enabled. Both rotation trials contained one entire such interval within
a subsequent field allowing 0.31 ms cross-worker clock slack. These
intervals include runtime and callback time, and producer time includes
yields. Each timestamp window also contained a GPU clock discontinuity
over 100 ms relative to host deltas. No reliable shader/CPU simultaneous
execution fraction can be recovered from those clocks. Do not treat
pending promises as GPU busy time.

Sustained trials measured application latency in milliseconds over 480 fields after 40 warmup fields.

| Guest and path | Fields/s | p50 | p95 | p99 | Worklet underflow delta |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mixed software | 59.58 / 59.59 | 2.8 / 2.7 | 3.6 / 3.6 | 3.9 / 3.8 | 0 / 601 |
| Mixed combined | 59.60 / 59.66 | 1.9 / 1.7 | 2.3 / 2.0 | 2.6 / 2.3 | 508 / 649 |
| Stress software | 59.57 / 59.58 | 2.8 / 2.8 | 3.0 / 3.1 | 3.5 / 3.4 | 860 / 726 |
| Stress combined | 59.56 / 59.56 | 1.6 / 1.7 | 2.0 / 2.1 | 2.2 / 2.5 | 749 / 793 |

All eight windows had one gap over 33 ms and zero dropped audio frames.
Mixed startup readiness took 90 / 81 ms software and 105 / 103 ms
combined. End-of-window queued audio represented 12.5 / 15.2 ms and
13.1 / 10.5 ms respectively at 44.1 kHz. This is a buffer-depth proxy.
Physical A/V offset, sound leaving the DAC and photon time are unknown.
The timed SH-2 stress control had a 28.2 ms combined p99 and 258
underflow frames in one run, 5.8 ms and zero in the other. Software
had 3.7 / 3.5 ms and zero. These samples cannot exclude audio harm.
Fourfold host throttling on mixed reduced median application time from
10.6 / 10.7 to 4.7 / 4.6 ms with the candidate. This is a desktop
sensitivity test.

**Light workload regression.** After 340 warmup fields the moving
sprite's Clean median was 1.1 / 1.1 ms software and 1.6 / 1.6 ms
combined. p95 rose from 1.5 / 3.1 to 3.8 / 3.8 ms. S-video with
scripted keyboard transitions also regressed at p50, from 1.0 / 0.8 to
1.7 / 1.5 ms. Both delivered all 12 input transitions, with median
event-to-callback times of 17.0 / 15.8 and 15.6 / 16.2 ms respectively.
No consistent input improvement follows. Warm Prism S-video instead
reused the last image, with medians of 0.9 / 1.2 and 0.8 / 0.9 ms.

### Browser observation

Both paths paint the same 8-bit identity. The independent readers are
a canvas capture stream and decoded Chrome trace screenshots. Each has
its own sample opportunities, and both share upstream work. Latencies
below are from field start to the first trace observation among observed
identities. Misses are IDs absent from **both** streams during the
bounded interval. All 96 application callbacks arrived per window.

| Probe | Joint misses | Trace p50 ms | p95 | p99 |
| --- | ---: | ---: | ---: | ---: |
| Changed software | 9 / 6 | 7.7 / 19.0 | 18.1 / 21.8 | 21.8 / 22.3 |
| Changed combined | 10 / 0 | 6.6 / 17.5 | 20.1 / 20.2 | 21.0 / 20.6 |
| PCM delayed software | 11 / 19 | 16.1 / 18.6 | 18.7 / 21.4 | 19.7 / 22.6 |
| PCM delayed combined | 23 / 21 | 17.9 / 18.4 | 21.0 / 21.6 | 21.7 / 22.6 |
| Held software | 0 / 0 | 8.4 / 18.4 | 22.5 / 20.5 | 22.8 / 26.0 |
| Held combined | 0 / 0 | 2.2 / 2.3 | 4.0 / 4.3 | 4.3 / 4.5 |

The matched PCM test delays every ninth admission by 24 ms. A separate
asymmetric fault also delays every ninth GPU completion delivery on
the candidate, giving 24 / 24 joint misses versus 11 / 21 software.
Three-field holds include 31 complete identities per trial. The software
trace sampled those same IDs 60 / 59 extra times while retained WebGPU
had no extra samples. Repeated observations of a hold do not imply
duplicate guest frames. No trace reversals occurred in the matched
probes. Median stream reading cost 0.1 ms software and 0.3 ms combined.
Marking, capture, tracing and screenshot encoding add overhead beyond
that read. Neither stream guarantees physical presentation. The
consistent excess of missed observations under matched PCM delay is
sufficient to reject delivery parity.

### Where the time and bytes went

The identical-chunk replay diagnostic alternates renderer order on each
field, measures 64 fields per sample and checks terminal state bytes.
On mixed, software replay p50 was 2.040 ms, #456 0.180 and arena 0.178.
Packing was 0.160 on #456 and 0.152 on arena. Indexed replay fell from
2.237 software to 0.219 ms with 0.140 ms packing. On warmed sparse
replay fell only from 0.257 to 0.218, before JS submission. The arena
diagnostic measures the Wasm length call, excluding JS staging.

Sustained mixed producer time p50/p95/p99 was 0.7/0.8/0.9 ms in both arms,
including producer yields. Worker Wasm busy fractions for video fell
from 10.5 / 10.6% to 2.5 / 2.4%. Median queue completion delay was
0.5 ms. Reported Video Worker linear memory grew from 14,548,992 bytes
to 17,301,504 / 16,711,680. Combined mixed retained 2,293,760 bytes
of source textures, 1,786,184 bytes of counted GPU buffers, plus a
723,528-byte JS staging array. Those GPU figures exclude uniforms,
canvas backing and driver allocations. The size-transition check reached 2,195,144 GPU buffer bytes.
The short-window Worker sampler
runs every 200 ms, so missing samples are unknown. No precise browser
heap peak, driver-only duration, physical memory bandwidth or power
counter was available.

## Correctness and failure handling

* The native resident subset passed 18 tests including the new held-word
  regression. The paired Wasm differential ran 128 fields each on ten
  disc configurations and another 46 across five fixture controls.
  It alternates machine order, checks both CPU register sets, peripheral
  clocks, video boundaries, sound registers, PCM, framebuffer, presentation,
  periodic save bytes and load continuity. These comparisons cover
  serialized memory. They do not establish every possible CPU access.
* 11 guests × four filters × 16 measured fields passed on Chrome. Raw
  source and Clean comparisons are byte-exact. The existing CRT display
  tolerance is one channel level. Separate 65 ms delayed notifications
  every third draw exercised another five × 24 paced Clean checks.
  All passed, including 24 reused Prism results and 12 raw woven checks
  each for mixed and parity. The readback windows also resize, pause,
  inject buttons and advance exactly eight fields.
* The DPR 2 view test recorded four different filter screenshots and
  matched 880 × 660 screen/overlay geometry. Its fullscreen flag was
  false, so this trial alone cannot certify fullscreen. The save probe
  completed. The boundary probe matched four checkpoints each on sparse
  and parity, including the restored debugger state, memory, PCM and
  full-size screenshots. The first sparse refresh after restore wrote
  224 rows, followed by eight. **The half-size parity PNG still differs.**
  The two-slot reset trial blocked PCM and completion independently.
  The second startup field reused black, so the test waits for slot
  occupancy even when the second field needs no draw. Only post-reset sequences 2 and 3
  invoked callbacks, in order with exact output and no pending credit.
* The [control log](../experiments/issue-458/functional.txt) covers six
  delivery orders, delayed PCM and stale epochs. Disconnect, duplicate
  transfer, device destruction, invalid encoding and canvas unconfigure
  each ended in a reported failure with matching callback/credit prefixes,
  zero pending frames and 32,768 identical backup RAM bytes. Disconnect
  used the five-second watchdog. Chromium headless shell 145.0.7632.6
  passed digital input (including both emulated gamepad ports), wake lock
  and mobile UI probes including touch,
  focus, visibility and fullscreen. [All 24 process-isolated shell
  trials](../experiments/issue-458/shell.csv) passed on Prism and sparse,
  including the earlier CRT case. These are stability checks. Do not
  compare their throughput with Chrome.
* The [late-failure diagnostic](../experiments/issue-458/fault.mjs)
  holds the outcome of the real device, validation or context failure
  at sequence 24 until 25 needs the same device, then fails the dependent
  slot too. It uses #456's diagnostic snapshot journal. With the prior
  receipt drained before injecting, all nine combinations across stress,
  mixed and parity matched software at 24–27 and subsequently rendered
  64 software fields. See the [hashes](../experiments/issue-458/handoff.jsonl).
  An earlier trial assumed only one occupied slot on entry to 24. The
  count can be two if 23 has yet to retire. With this assumption removed,
  the undrained stress/loss trial hit a presentation timeout at 24. The
  test interlock itself can wait on a dependent field. The result does
  not attribute the timeout to normal playback. The isolated run cannot
  clear that failure or establish a general handoff. The timed candidate
  does not pay for a recovery journal and cannot claim its guarantees.

## Local checks

The stock web build supplied the runtime for the production checks. The
first runner invocation lacked generated files in the worktree. After
copying the complete stock package and service worker, the two web
directories compared equal and the rerun passed all 37 runner, audio,
pacing and SH-2 checks. All 79 browser groups passed. The fixture
registry, formatting, locked native build, 1,781 all-feature tests,
all-target native Clippy and wasm32 all-feature Clippy with warnings
denied also passed. These are local results. Hosted CI, review and merge
are outside this checkpoint.

## Reproduction and limits

Use the repository's [build prerequisites](setup.md) and a clean
`target/445`. The default shell used a different compiler and CLI. These commands
select the versions used on this host.

```sh
npm ci --ignore-scripts
cargo install --offline --locked --root target/cli wasm-bindgen-cli --version 0.2.129
export PATH="$PWD/target/cli/bin:$(dirname "$(rustup which --toolchain 1.100.0 rustc)"):$PATH"
e=experiments/issue-458
sh "$e/build.sh"
(cd target/445/lab && cargo fmt --check && cargo test --locked --lib resident &&
 cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings)
node "$e/probe.mjs" differential
WARM=24 sh "$e/sweep.sh" verify
WARM=40 sh "$e/sweep.sh" ablate gpu control trace delayed held capacity clean paced timed slow sustain
sh "$e/sweep.sh" cached1x inputs ui states
sh "$e/check.sh"
WARM=40 sh "$e/sweep.sh" individual
python3 "$e/results.py" --complete
```

Run one browser driver at a time. To repeat just the scheduling comparison
after building, start with an empty `target/445/runs458` and run
`WARM=40 sh "$e/sweep.sh" control` followed by `python3 "$e/results.py"`.
The scripts reuse #456's launch, guest generation and observers under
`target`. The recorded Clean rotation and indexed groups and S-video
mixed, size and parity groups were rerun
in both orders after runner setup to avoid contention. Fault, screenshot
and UI checks may run alongside stock CI. Set `UNISOLATED458=1` on
`node "$e/probe.mjs" recovery` to remove the diagnostic pre-fault drain.
That negative control may fail. A failed process does not qualify as a
timing trial.

[Raw windows](../experiments/issue-458/windows.jsonl.gz) include served
hashes, browser, adapter, warmup, field ranges, frame identities, worker
samples and observer data. Run `python3 experiments/issue-458/results.py --archive --complete`
without a browser to check them and emit `target/results458.csv`,
`target/admission458.csv` and `target/presentation458.csv`. Rows include
p50/p95/p99 where sampled, counters, audio deltas and input measurements. The checked-in
[per-window table](../experiments/issue-458/results.csv),
[admission table](../experiments/issue-458/admission.csv) and
[observation table](../experiments/issue-458/presentation.csv)
are those same reductions. The [manifest](../experiments/issue-458/SHA256SUMS)
identifies the built artifacts. See also [CPU replay](../experiments/issue-458/replay.csv)
and [boundary evidence](../experiments/issue-458/boundaries.jsonl).

* `timeline` records sequence, epoch, start, worker admission wait end, tick,
  submission return, FIFO retirement, callback and reuse. `dependencies` adds
  private batch start, draw submit return, queue/validation join,
  occupied slots, `beforeAdmitMessage` and packing during retirement.
  The message flag records whether the worker had yet to process the
  admission message when it started preparing the private batch. The
  `early` total counts private submissions regardless of PCM order.
  The 24 paced `control` windows were rerun in both orders. Their
  early and combined arms record `pcmOrder` as sequence, page admission,
  private submit start and return, relative to the page time origin.
  Other windows retain the original measurements with the message flag
  relabeled. Their batch start precedes encoder finalization and they
  provide no page admission time. The reducer retains the original
  display and worker hashes for those windows.
  Profile windows add field duration, draw submission start and the raw
  GPU intervals. Times are milliseconds. Null means unavailable.
* `generations` records sequence, source and draw versions, in-flight
  draw depth, dirty, captured and composed rows, motion, parity, height,
  updated and retained rows. Writes count source API calls. Parity,
  history index and uniform bytes are separate. The old dispatch counter
  excludes motion. The reducer adds those motion passes for the controls.
  GPU buffer sizes exclude browser-owned memory and JS staging.
* Two Chromium versions shared one Apple integrated GPU. The locally
  available WebKit 26.0 build lacked page WebGPU and gave no nested
  worker result in ten seconds. The pinned Firefox and WebKit packages
  were absent. The [probe](../experiments/issue-458/capabilities.mjs)
  accepts `WEBKIT458` pointing to the available Playwright launcher.
  No second adapter, physical mobile, different refresh environment,
  extended thermal run or physical scanout measurement was available.
