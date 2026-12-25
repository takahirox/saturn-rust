# Bounded optimistic SH-2 playback (#412)

**Reject for production.** The Worker can retire real slave
instructions fast enough to help independent loops. Normal mixed playback
showed no reproducible gain, and repeatedly sharing memory can make even
uncapped execution slower. Keep the current scheduler and deployment.

Related to #138 and #288. The [source patch](../experiments/issue-412/prototype.patch)
and drivers live outside the build. The reference throughout is the existing
relaxed scheduler with the same tier selection. The exact scheduler remains
the hardware reference.

## What ran

The [previous projection](sh2-worker-experiment.md) still fetched and retired
the slave locally. Here a dedicated thread (native) or nested Wasm Worker
(Chrome) retires it. The owner installs the resulting CPU, clock and memory
effects directly. The design borrows the virtual-time frontier and cancellation
of dependent future work from [Jefferson](https://doi.org/10.1145/3916.3988)
and the idea of validating shared resources at process boundaries from
[SCale 2.0](https://www.sciencedirect.com/science/article/pii/S0167926021000031).

* The order in `run_fast_fields` makes the first transaction irrevocable.
  Main launches the slave before the master runs. The master has its own
  CPU, cache and clock and runs on the authoritative memory view, isolated
  from all slave predictions. It commits first even at equal time. There is
  no need to undo a master instruction because the earlier slave turn is
  always settled before the next master runs. This asymmetry avoids a second
  board copy. A slave capture strobe cancels the batch before catch-up.
* One batch holds up to 16 predicted 256-clock slices. While Main consumes
  them, the Worker executes at most one successor batch from its private
  end state. A changed actual deadline invalidates the first affected slice.
  This bounds the queue to 32 slices (8,192 reference ticks), with the
  ordinary instruction crossing the issue deadline allowed to finish.
  The Worker returns complete slices only. It stops on a declined instruction,
  short backward branch (idle and counted polling), cold fetch, unsupported
  operand or fault. A partial slice never publishes.
* The first request contains the slave CPU and issue time, retained word,
  cache image for timed execution, lean pace map, up to 1 KiB of immutable
  guest code and a private 256-byte high WRAM page at 06002000. A continuation
  has zero input bytes. Timed execution accepts retained words and cache
  hits, carrying lookup and LRU changes. Lean fetches and reads must already
  be warm. Stores must be direct width and stay on that page. Effects within
  each private turn execute in program order. No other agent can observe an
  intermediate store in that turn, so the page after the last store and
  the write count suffice. Read counts and the instruction epoch advance too.
* The owner validates at every slave turn. It checks CPU and issue time,
  cache revision, purge and wait state, bus width and monitors, posted
  ownership, DMA, reset, standby, IRQ eligibility, pending retries and
  loop state. Code in writable RAM is covered by the page comparison.
  Even an unrelated functional write can invalidate the batch through the
  global write count. Aliases and writes outside the functional counter
  cannot hide changed page bytes. A master read before a slave write already
  sees the correct earlier version. DMA and device clocks advance only
  through the original owner after both CPUs. Their effects are tested
  again before accepting the next turn. No timed external bus grant is
  predicted. An access requiring one ends the supported interval.
* The first failing turn discards its entire dependent suffix. The original
  serial function runs that turn. Repeated misses defer the next attempt
  by 2, 4, …, 128 turns. An inactive slave gets no jobs. Any return from
  the scheduler, including a Sound hold or yield, drains and drops outstanding
  work. The speculative memory adapter has no device, interrupt, PCM, video,
  persistence or state-export endpoint. Reset vectors and clock or CPU
  discontinuities invalidate predictions before publication.
* [Main](../experiments/issue-412/owner.js) and the
  [Worker](../experiments/issue-412/slave.js) have separate Wasm heaps and
  one 64 KiB shared mailbox with a 32-byte header. A single outstanding
  sequence, atomic phase and bounded length protect publication. A stale
  sequence, missing reply (100 ms), invalid size or initialization failure
  leaves local execution in charge. A failed channel is retired. The peers
  trust their same-build Rust payloads. This protocol is unsuitable for
  untrusted senders. Both arms used isolated loopback HTTP with COOP
  same-origin and COEP require-corp. The normal static deployment does not
  supply those headers.

## Differential controls

The native unit test warms a WRAM loop, commits a slice, then intervenes
before the second slave turn. It compares serialized machines after the
first commit and after serial recovery. Cases include a changed operand
(RAW), an earlier read of the last committed store followed by another
write on the page (WAR plus conservative invalidation), WAW, overwritten
instruction, cache purge, same-turn outstanding bus clocks at a different
address, SCU DMA start, unmasked HBlank, and manual reset. For the negative
control the test substitutes a fresh page guard while keeping the old
prediction. The slave then loads the wrong R4 and the independent register
comparison detects it. The test also checks that discarded clocks are
positive for each forced rollback.

The native example compares scheduler on/off in one binary over six fields
per guest and tier. It compares both CPU states, clocks, rendered pixels,
drained samples and entire save bytes, restores after field three and takes
an exact step after field five. The [native log](../experiments/issue-412/native.txt)
records the guest, lean flag, serial and experimental microseconds inside
advance_frame, then counter sums in the order from `slices` through `lean`
in the browser CSV. Here the per-field peak reply entries are summed too.
These are diagnostic timings on a busy build host. They include cold start
and a mode transition and carry no weight in the adoption decision.

The [browser oracle](../experiments/issue-412/oracle.js) loads separate frozen
Wasm packages and compares PCM, pixels and every state byte after each of
four advances per guest and tier, including restoration, an exact step and
a fresh BIOS reset. Normal, delayed, wrong-sequence and nonresponding
Workers run in fresh owners. The delayed case forces a wait inside the
Worker. Stale and missing results must produce zero commits and one
transport failure with identical serial outputs.

## Protocol

Tested 2026-12-25 on an Apple M4 Max, 64 GiB, macOS 27.2.1, headless
Chrome 159.0.8154.113 (ANGLE Metal), Playwright 1.58.2 and Node 26.12.1.
A fresh remote main lookup returned
`d4a8996facada3b8ef334ad263c76330f93449cd`. Its tree and the assigned
checkpoint tree were both `028b23e3bdaf5f64647c27b7080f53807247ccd0`.
Both packages used rustup stable rustc 1.100.1 (20ddd0171), locked crates,
wasm-bindgen 0.2.129 and Binaryen 127, with the production build script
(including the toolchain-dependent choice to omit PGO). A is stock.
B adds the archived patch and connects the Worker only on the local
benchmark server. No private files or third-party emulator code were used.

Each browser performance comparison uses A1 B1 B2 A2 in that order.
The warm-up target is 12 fields (80 for the compiled loop). The UI can
pass that threshold while the host starts sampling. Each trial measures
32 fields, except for the 128-field follow-up below. These short repeats
show spread. They do not establish confidence bounds. The host was shared
and other builds and tests could contend for cores. No mobile or thermal
data were collected.

* [Machine capacity](../experiments/issue-412/capacity.js) uses fresh browser
  Workers with local rendering and Sound. It retains every framebuffer
  and PCM packet. The timer excludes hashing. Across the four runs it requires
  identical output and final state SHA-256 and slave retirement count.
* The player measurement extends `scripts/benchmark-player.mjs`. Each launch
  drives the UI, playback Worker, Video and Sound clients, real Canvas and
  continuous AudioWorklet. The harness requests unity playout by passing
  false for stretch at audio start. This makes starvation visible. Free and
  timed rows request unpaced production, with timed retaining the cache and
  pipeline model. Canvas and RGB CRT run with normal pacing. CRT requires
  actual uploads and draws. Every measured field must be presented.
* Player percentiles are nearest rank, in ms. Gap is between presentations
  and submission measures the synchronous player frame callback. In a
  32-field window p99 is the maximum. The stall count uses 33.4 ms. Audio
  counts are deltas of Worklet reports, which arrive asynchronously.
  Startup splits navigation through input setup and Play through first draw.
  Wasm MiB sums sampled linear-memory high-water sizes and the mailbox.
  It excludes JS heap, code, graphics allocations and browser RSS.
* Worker busy fractions sample time inside Wasm exports. Producer counters
  bracket the window on the playback Worker, through Pause, and can include
  queued fields. Use `produced` and `slaveRetired` as denominators there.
  Sound jobs are the older transport's cumulative count. Handoffs, returns
  and replays refer to remote Sound. JIT retirement is the master's region
  counter delta. `workerUs` covers the slave export including private
  serialization. Publish and receive include copying and synchronization,
  receive includes any wait, and neither includes Rust reply decoding.
  The checkpoint timer covers initial image creation. Log bytes count
  all reply payloads. The peak is the largest single reply since startup.
  Replay covers the serial slave call on a miss. Discarded clocks count
  complete predicted slices dropped on conflict or scheduler exit, excluding
  unfinished instructions in a declined slice. Committed instructions
  measure work actually transferred from the parallel owner. They cannot
  identify simultaneous hardware core occupancy.

### Compatible Wasm

The [compatible runs](../experiments/issue-412/compatible.jsonl) forced
the optimized non-tail-call packages in both arms. The
[oracle](../experiments/issue-412/compatible-oracle.jsonl) covers both
tiers on twelve guests, plus three adversarial transport runs. The
compiled-loop guest stays interpreted here.

| Guest | A1 | B1 | B2 | A2 | B committed instructions per trial |
|---|---:|---:|---:|---:|---:|
| Independent ALU | 69.8 | 120.9 | 121.8 | 69.6 | 13,975,111 |
| Mixed 68k, SCSP and VDP | 57.7 | 90.7 | 90.1 | 57.8 | 13,975,111 |
| Master stores, slave loads | 94.4 | 87.3 | 87.2 | 94.5 | 0 |
| Slave stores, master loads | 96.8 | 141.6 | 139.1 | 95.6 | 9,582,933 |
| Dual polling | 157.3 | 159.0 | 158.5 | 166.4 | 0 |
| Inactive slave | 140.2 | 138.2 | 138.3 | 139.4 | 0 |
| Resident master | 101.1 | 127.0 | 132.4 | 104.9 | 13,975,111 |

### Production packages

Both [tail-call](../experiments/issue-412/oracle.jsonl) and compatible
differentials passed 24 guest/tier pairs apiece, with 46,395 commits,
676 serial recoveries and 10,725,710 transferred instructions per variant.
Delayed collection repeated the independent lean run's 5,251 commits and
1,306,916 transferred instructions. Both failure modes fell back as required.

The [uncapped results](../experiments/issue-412/capacity.jsonl) below are
fields/s. All four final states, output hashes and slave counts agreed per
guest. The synchronous capacity loop did not return to the event loop for
region compilation during measurement. Use the player rows for JIT effects.

| Guest | A1 | B1 | B2 | A2 |
|---|---:|---:|---:|---:|
| Independent ALU | 65.22 | 86.73 | 98.07 | 65.54 |
| Mixed | 54.53 | 76.05 | 73.72 | 54.33 |
| Master stores | 83.66 | 78.12 | 77.37 | 84.08 |
| Slave stores | 82.63 | 120.04 | 117.41 | 90.22 |
| Dual polling | 152.19 | 140.56 | 136.88 | 154.79 |
| Inactive slave | 125.21 | 128.95 | 124.94 | 115.05 |
| Resident master | 94.77 | 103.07 | 92.48 | 93.71 |

[Player samples](../experiments/issue-412/player.csv) retain per-launch
percentiles, audio, startup, transport, Worker and memory counters.
[SHA-256 inventory](../experiments/issue-412/sha256.json) identifies the
packages and guests. The harness adds the same Wasm timing wrapper to
the three production Workers after hashing. The table gives presented
fields/s with totals across both B producer samples. Even unpaced
presentation can be limited by host display and queue backpressure.

| Guest and mode | A1 | B1 | B2 | A2 | Commits | Rollbacks |
|---|---:|---:|---:|---:|---:|---:|
| Independent, free | 62.95 | 64.60 | 64.43 | 66.28 | 128,093 | 0 |
| Independent, timed | 62.16 | 64.30 | 66.43 | 62.97 | 128,094 | 0 |
| Mixed, free | 65.59 | 69.44 | 66.96 | 66.81 | 126,340 | 0 |
| Mixed, Canvas | 60.33 | 60.08 | 58.95 | 61.34 | 121,074 | 0 |
| Mixed, CRT | 60.40 | 59.76 | 59.77 | 61.58 | 121,074 | 0 |
| Resident master, free | 59.91 | 59.91 | 59.92 | 58.63 | 122,830 | 0 |
| Master stores, free | 68.88 | 71.87 | 68.65 | 67.15 | 0 | 1,406 |
| Slave stores, free | 67.36 | 63.02 | 64.23 | 67.18 | 128,093 | 0 |
| Dual polling, free | 61.47 | 61.08 | 61.80 | 60.23 | 0 | 1,387 |
| Inactive slave, free | 61.80 | 62.75 | 62.32 | 68.34 | 0 | 0 |

All 40 measured windows rendered audio, with zero reported underflow,
drops or presentation gaps over 33.4 ms. Across launches the median
navigation/setup time was 384 ms A and 416.5 ms B. Median Play to first
draw was 229 ms in each arm. Maximum sampled linear memory was 36.62
and 38.56 MiB respectively. The active slave used 1.875 MiB plus the
mailbox. Inactive runs do not sample its idle heap. The largest reply
was 8,818 bytes. Timed hits require both replacement and lookup state,
costing 35.2 MB of replies in B1 versus 13.4 MB on lean.

In mixed Canvas the playback Worker spent 92–98% of its sampled time
inside Wasm in A and 69–72% in B. Sound and Video remained active
(7–10% and 16–20% respectively). The mixed runs returned Sound without
replay. Canvas p95 gaps were 21.23 and 20.30 ms in A, 19.90 and
22.36 ms in B. The first CRT B run lowered p95 to 18.43 ms but the
second reached 21.97 ms. On the resident master each B run retired
15,356,607 compiled instructions. The slave had switched away from lean,
sending 37.9 MB of replies per producer sample without a clear throughput gain.

### Where the time went

Take the first B launch of each free-running player trial. Counting only
predictions with a complete slice makes the distinction between validation
failure and wasted lookahead visible.

| Guest | Accepted / predicted | Misses | Discarded clocks | Input / log bytes | Ready / jobs | Publish / receive ms |
|---|---:|---:|---:|---:|---:|---:|
| Independent | 63,169 / 63,936 | 0 | 196,352 | 91,008 / 13,394,592 | 3,859 / 3,996 | 6.37 / 47.44 |
| Mixed | 63,170 / 71,424 | 0 | 2,113,024 | 1,274,112 / 14,963,328 | 3,812 / 4,464 | 9.76 / 65.83 |
| Master stores | 0 / 11,248 | 703 | 2,879,423 | 1,777,296 / 2,358,036 | 1 / 703 | 3.32 / 33.40 |
| Slave stores | 63,169 / 63,936 | 0 | 196,352 | 91,016 / 29,771,180 | 3,875 / 3,996 | 8.29 / 21.70 |

The independent guest transferred all 15,722,063 slave instructions in
the producer sample. Its checkpoints cost 0.245 ms total and Worker
execution took 132.4 ms, much of it overlapped. The mixed guest transferred
15,722,312 instructions, with 1.405 ms checkpoint time and 155.8 ms Worker
execution. Sound returns to the host shorten usable windows. Discarded
predictions rose from 1.2% to 11.6% even with zero validation misses.
Reversing communication direction matters. A master store forced rollback
on every attempt, with 1.87 ms of checkpointing and 2.98 ms of serial
replay. Backoff skipped 64,221 of 64,924 turns. The slave-store direction
committed 10,780,843 instructions but sent the updated page every slice.
The inactive slave skipped all 64,924 turns and sent no jobs. It still
incurs Worker creation in the experiment.

### Longer paced check and adoption

A [128-field repeat](../experiments/issue-412/long.csv) crossed the lean
handover. Both B repeats per display transferred 91,244 lean slices each
and at least 136,864 timed slices each. Each cell lists measured fields/s
and the p99 presentation gap in milliseconds.

| Display | A1 | B1 | B2 | A2 |
|---|---:|---:|---:|---:|
| Canvas | 61.065 / 22.985 | 59.948 / 22.455 | 59.477 / 33.335 | 59.982 / 23.030 |
| RGB CRT | 60.374 / 23.930 | 59.776 / 19.780 | 59.930 / 25.140 | 61.478 / 23.390 |

Canvas B2 recorded one gap above 33.4 ms. CRT A2 recorded 2,202 underflow
frames. All other windows recorded zero underflow and none dropped audio.
A single starvation event in the baseline is insufficient to infer a
repeatable improvement. Short-window rates above nominal include queue
drain and catch-up. The player still submitted every field.

The useful case is sustained resident work with little interaction. Even
in that case faster retirement often leaves presentation unchanged. Timed
independent execution had a small positive signal, but on the slave-store
guest both B launches presented fewer fields/s than either A launch.
The uncapped master-store and polling cases regressed in both pairs on the
tail-call build. One failed dependency check can cost a whole batch, and even
a clean end to a Sound interval can throw away the next batch. A further
attempt would need cheaper cancellation at host returns and a predictor
that stops submitting persistently conflicting loops across field boundaries.
The extra Worker also depends on cross-origin isolation. The observed gains
do not justify shipping this path.

This finding is bounded to original guests and these tiers. It gives no
new cycle-accuracy, hardware-completion or retail compatibility evidence.
No deployment or post-merge verification is needed for this archive.

## Local validation

* On the original runtime, `sh scripts/check-fixtures.sh`, formatting,
  locked native build, native all-target Clippy and Wasm Clippy with
  warnings denied passed. Both production-script web builds passed. The
  patched tree also passed formatting, focused native and Wasm Clippy with
  sound-worker enabled, the rollback test and the native differential.
* On unmodified main, `cargo test --locked` stopped on the default-feature
  SMPC test `idle_commands_execute_without_fabricating_sf_in_original_firmware`
  at `remaining < 807`. It failed again in isolation. The same test passed
  with `cargo test --locked --all-features --test smpc_transactions
  idle_commands_execute_without_fabricating_sf_in_original_firmware`.
  This is the [previously recorded configuration difference](validation-issue-378.md#checks).
  The remaining 22 integration targets passed in a separate run, covering
  all 113 integration targets across both default-feature invocations.
  No production code or tests were changed.
* The four CI Node test files (runner, pacing, audio, SH-2 regions) passed
  all 37 tests after the baseline build completed and Chrome was selected.
  Earlier runs used incomplete generated assets or lacked the matching
  Playwright Chromium executable. The existing exact browser groups
  `slaveRaster`, `dmacBus`, `hleDual` and `sh2ResetBus` passed in Chrome.
  These exercise independent expected results. The new paired tests check
  equivalence within the selected playback tier.
* Full hosted CI, both complete browser shards and full all-features
  testing were not run locally. Normal review and CI on the proposed
  revision remain required.

## Reproduce

Use a disposable checkout of the recorded main revision with this report's
`experiments/issue-412` directory copied into it. Follow [setup](setup.md)
for the rustup toolchain, Wasm target, wasm-bindgen 0.2.129, Binaryen 127
and Chrome. Keep the two web directories frozen. These commands assume
a fresh target directory.

```sh
export PATH="$(rustup run stable rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
export BROWSER_CHANNEL=chrome
exp=experiments/issue-412
npm ci --ignore-scripts
sh scripts/check-fixtures.sh
sh scripts/build-web.sh
cp -R web target/base
python3 experiments/sh2-workers/make-guests.py target/guests
python3 "$exp/guests.py" target/guests
git apply --check "$exp/prototype.patch"
git apply "$exp/prototype.patch"
cargo fmt --check
cargo test --locked --lib earliest_conflict
cargo run --locked --profile test --example optimistic -- target/guests
cargo clippy --locked --lib --example optimistic --features sound-worker -- -D warnings
cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings
sh scripts/build-web.sh
node "$exp/verify.mjs" target/base web target/guests
node "$exp/verify.mjs" target/base web target/guests --capacity
sh "$exp/compare.sh" target/base web target/results
python3 "$exp/summarize.py" target/results
FIELDS=128 sh "$exp/compare.sh" target/base web target/long mixed-dual/canvas mixed-dual/crt
python3 "$exp/summarize.py" target/long
```

For the compatible comparison use copies of both packages with
`saturn_rust_compatible_bg.wasm` copied over `saturn_rust_bg.wasm` and
repeat both verify commands. The measured compatible packages used the
same optimized Wasm files with the single-variant glue and region helper,
before the tail-call selector was installed. The recorded runs built the
candidate in a separate archive of the same tree. Relative checkout paths,
toolchain changes and test-only edits can affect artifact hashes.
