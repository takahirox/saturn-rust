# Byte dependencies and ordered SH-2 stores (#421)

**Reject for production.** Disjoint writes no longer cancel the slave,
but the original master-store/slave-load loop really does overlap.
Intermittent dependencies cut player throughput from 69–70 to 19–20
fields/s with severe audio starvation.

Related to #138 and #288. The [incremental patch](../experiments/issue-421/sparse.patch)
applies **after** the [frozen experiment](optimistic-sh2.md). Both stay
outside the build. The reference for equivalence is the unchanged relaxed
scheduler in the same tier. The exact scheduler remains the hardware reference.

## Which conflicts matter?

[Burcea, Steffan and Amza](https://www.eecg.toronto.edu/~steffan/papers/mspc08.pdf)
motivate varying the granularity of conflict checks.
[Steffan and Mowry](https://www.cs.cmu.edu/afs/cs.cmu.edu/user/tcm/www/tcm_papers/hpca98.pdf)
motivate distinguishing a speculative read of older data from an ordered
overwrite. The proof here depends specifically on the Saturn playback
scheduler. The master runs first on authoritative memory, even at a tie.
No device advances inside the published slave turn. Only direct lean stores
that fit one beat and have no bus observer can be replayed as byte copies.

* Keep #412's private snapshot of high WRAM at physical 06002000–060020ff,
  immutable boot code, CPU, pace map and timed cache. The Worker still
  predicts up to 16 complete slices plus one successor batch. No access
  crosses a thread boundary individually.
* On checkpoint, arm four 64-bit dirty words on the owner. The array write
  paths in `src/bus.rs` see decoded offsets for ordinary, direct WRAM,
  wait-recording and lean writes, including DMA through the bus. Compiled
  Wasm stores bypass those paths, so a nonzero store count on discharge
  dirties the entire page. A missing watch fails closed. A clean page
  needs no range checks. Otherwise intersect with the next slice's exposed
  bytes. No data comparison clears a conflict, even on same-value writes.
  The experiment pays an address check at the sinks. Stock pays nothing.
* The Worker decodes mirrors through `Bus::physical` while retaining virtual
  addresses for warm-line tests. Each lean WRAM load and instruction fetch
  adds just the lanes it takes from the initial image of **that slice**.
  Earlier private stores supply the other lanes. A later store never erases
  an earlier read. Changes outside the current read set stay dirty across
  slices and continuations until overwritten or re-snapshotted. For example,
  a master store to bytes 2–3 still conflicts with a longword read after
  the slave stores bytes 0–1.
* Record each store as offset, width and big-endian value (six bytes on
  the wire). On success replay in order and clear only replaced dirty bits.
  Add the number of stores to the **current** wrapping functional counter.
  Repeated writes count repeatedly. This can send more than a page per
  slice. A master read already saw the right earlier state. Blind writes
  can overlap, including a subsequent private read of those bytes.
* Timed execution only uses cache hits and the retained word. Validate
  cache revision and retained word, then apply lookup and replacement
  state. An external grant, unsupported operand, cold fetch or partial
  slice cannot be committed. Keep #412's checks for DMA, CPU state,
  interrupts, bus ownership, clock boundaries and reset. Discard the
  dependent suffix on failure, replay locally and back off. The queue
  drains at scheduler exit. No device, PCM or video state is speculative.

## Measurement protocol

Remote main was `4306fc338a8ac1a0f6f7decf3b982677d777b813`.
Its tree and the assigned checkpoint tree were both
`78a0ea3602995f1d67abff84e9da0214270310a2`. A is stock, F adds
only the #412 prototype, B adds the patch above. The same patched driver
serves all three frozen packages. No other follow-up is enabled.
Apple M4 Max, 64 GiB, macOS 27.2.1, rustup stable 1.100.1 (20ddd0171),
locked crates, wasm-bindgen 0.2.129, Binaryen 127, Node 26.12.1,
Playwright 1.58.2 and headless Chrome 159.0.8154.113. The production
build script skips profile guidance on this rustc. This is a shared
desktop host. There is no artificial slowdown, phone, thermal, private
firmware or retail measurement.

Each workload runs A F B B F A, with a fresh Worker or player per sample.
The fixed window is 32 fields after a 12-field warm-up target (80 for
the resident JIT case). UI warm-up can overshoot while collecting counters.
The capacity loop retains every pixel and PCM packet, then compares
SHA-256 of output and final save plus slave retirement across all six
runs. It uses local video and Sound and does not yield to the region
compiler during the loop. Player launches exercise the normal playback
UI and Workers with continuous unity-rate AudioWorklet output, identical
clock settings and one draw per field. Free and timed request unpaced
playback, timed keeps the cache and pipeline model. Canvas (Clean) and
RGB CRT keep pacing. The driver checks actual CRT uploads and draws.

Capacity percentiles cover advance and output collection. Player p50,
p95 and p99 are gaps between presentations in ms, with separate synchronous
submission latency and a 33.4 ms stall threshold. In 32 observations p99
is the maximum. Audio counts are asynchronous Worklet report deltas.
Startup separates navigation through setup from Play through first draw.
Memory covers sampled Wasm linear heaps and the mailbox, excluding JS,
graphics and RSS. Producer counters can include queued work through
Pause. Use produced fields there. Short repeats expose spread, without
establishing confidence bounds.

The capacity counts array follows the player columns starting at
`slices`. F ends at `lean`. Extra CSV columns are zero-filled for A
and F. Index 15 (`writes`) means the old global/page veto in F, exposed
overlap in B. DMA, bus, cache, IRQ, state/deadline and unsupported
fallbacks have separate counters. B counts operand reads, WRAM fetches
and ordered store operations and payload bytes across complete predictions,
including discarded work. Merged bytes count each store's width.
`intervened` counts accepted turns with a counter change or outstanding
dirty bytes. It is a diagnostic, not a count of independent attempts
that F would have made under backoff. Validation and merge timers include
counter overhead. Worker microseconds include execution and serialization.
Receive includes waiting and copying, excluding Rust deserialization.
Replay is the serial call on a miss. Discarded clocks include scheduler
exit waste but exclude incomplete slices. Peak reply is cumulative.

## Correctness checks

The [new guests](../experiments/issue-421/guests.py) extend #412's original
loops. Each independent pair has the same increment and backward branch.
`line` moves the master's longword to the next longword in the same 16-byte
line. `apart` moves it one page away. `byte-raw` changes just lane 3,
`mirror` writes lanes 2–3 via 27f02002, `partial` makes the slave
overwrite only lanes 0–1 before its full read, `own` overwrites all four
and `split` supplies byte 0 privately and reads bytes 0–1 while the master
changes bytes 2–3. The inherited `writers` and `consumer` cover blind WAW
and master-read-before-slave-write (WAR).

All five focused tests passed. The range test walks every aligned byte,
word and longword position on the page against individual alias writes.
The ordered merge test checks 12345678 → 1234abcd → 1234efcd, a live
counter wrapping from MAX to 2 and a still-dirty neighbor read later.
The scheduler tests compare serialized machines on acceptance and
recovery, including pending and completed SCU DMA, modified WRAM code,
cache purge, IRQ, reset, ties and timeout with re-enable. The tied
uncached loads must return 1111 and 2222 with the slave the last owner.
Changing the retained word independently trips the cache guard. Removing
just lane 227 from a real predicted read lets an alias change escape
and the register oracle detects wrong R4. Restoring a stale untouched
word after publication breaks the independent WAR copy check.

The [native example](../experiments/issue-421/native.txt) passed the
original 38 guest/tier pairs and four additional boundary cases below.
The two elapsed columns are serial and enabled
microseconds accumulated over six advances in one test-profile executable.
They include startup and an exact transition and serve only as diagnostics.
Counters use the same order as capacity and sum even the per-field peak.
Each field compares both CPUs, clocks, pixels, drained audio and full save
bytes. It restores after field three and takes an exact step after field
five. The handshake guest ended at 9,940/9,939 turns in lean mode and
9,936/9,936 timed.

The [production selector](../experiments/issue-421/oracle.jsonl) and
[forced compatible](../experiments/issue-421/compatible.jsonl) comparisons
each passed 40 guest/tier pairs against a separate stock package.
They check every PCM, pixel and save byte after four advances including
restore, exact step and fresh BIOS reset. Each transferred 14,363,737
instructions in 68,306 commits with 2,518 serial recoveries. Delaying
the Worker retained 5,251 independent commits. Future sequence,
previous sequence on the second request and missing response each
retired the channel with one error and zero commits. Only one request
is outstanding so out-of-order delivery is tested by sequence injection.
[Without isolation](../experiments/issue-421/plain.jsonl) the owner
returned before creating the mailbox. The independent lean comparison
matched A with zero commits, rollbacks or errors.

## Fixed-work results

[All six samples](../experiments/issue-421/capacity.jsonl) matched in
output, final state and slave retirement per guest. Rates are fields/s.
The final columns count commits in each F and B trial.

| Guest | A1 | F1 | B1 | B2 | F2 | A2 | F | B |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| line | 87.9 | 67.4 | 100.2 | 76.1 | 71.8 | 86.9 | 0 | 56,150 |
| apart | 82.5 | 67.8 | 103.9 | 116.2 | 68.2 | 86.3 | 0 | 56,150 |
| byte-raw | 84.7 | 71.7 | 69.3 | 68.6 | 68.2 | 79.9 | 0 | 0 |
| mirror | 77.4 | 67.9 | 67.9 | 64.5 | 67.4 | 82.4 | 0 | 0 |
| own | 86.0 | 68.2 | 18.1 | 18.7 | 65.8 | 82.5 | 0 | 9,712 |
| split | 85.7 | 70.0 | 99.3 | 92.7 | 75.5 | 82.4 | 0 | 56,150 |
| partial | 82.8 | 70.6 | 67.0 | 65.1 | 70.6 | 87.4 | 0 | 0 |
| writers | 81.8 | 65.0 | 83.5 | 85.2 | 74.9 | 91.1 | 0 | 56,150 |
| reads | 84.6 | 133.0 | 109.7 | 113.8 | 127.0 | 88.0 | 56,150 | 56,150 |
| cpu-dual | 66.6 | 93.0 | 86.3 | 92.3 | 93.0 | 59.7 | 56,150 | 56,150 |
| mixed-dual | 52.0 | 69.9 | 67.1 | 54.1 | 69.7 | 47.8 | 56,150 | 56,150 |
| producer | 81.6 | 70.6 | 68.2 | 71.1 | 70.3 | 76.1 | 0 | 0 |
| consumer | 82.8 | 100.8 | 83.0 | 81.5 | 114.2 | 81.0 | 56,150 | 56,150 |
| dual-poll | 148.7 | 142.8 | 129.3 | 136.1 | 137.4 | 149.9 | 0 | 0 |
| shared-poll | 75.1 | 67.1 | 66.3 | 67.6 | 68.1 | 78.8 | 0 | 0 |
| cpu-single | 119.4 | 121.6 | 125.8 | 128.5 | 125.7 | 120.7 | 0 | 0 |
| jit-dual | 95.1 | 96.4 | 96.0 | 92.0 | 119.6 | 94.2 | 56,150 | 56,150 |

* In **each** of line, apart, split and writers, F rejected 608 attempts
  (9,728 complete predictions) per run. B had zero rollbacks, including
  56,150 accepts with intervening writes. The line trial transferred
  9,582,934 instructions. Its two B rates beat both F rates but straddled
  stock. The off-page and split trials exceeded both stock samples.
* The original producer has a genuine address dependency. B still rejected
  all 608 attempts, skipped 55,542 turns in backoff and discarded 2,490,368
  clocks, just like the real shared handshake. Byte, mirror and partial
  each also failed 608 overlap checks. A same-value store deliberately
  counts. Timed external loads have no complete supported prediction,
  even on disjoint addresses. They cannot be rescued by finer masks.
* On split, B logged 2,815,935 data bytes and applied 2,782,142 instead
  of copying 14,374,400 page bytes across 56,150 turns. But on writers
  it logged 18,377,676 bytes and applied 18,157,136 (4,539,284 ordered
  stores). Each address may recur many times. The independent CPU gain
  survived, but the incremental cost is visible on already successful
  controls. At equal 56,832 predictions, reads took 77.5/81.8 ms of
  Worker time in F and 100.7/109.3 ms in B for 4,594,419 logged reads.
  Consumer took 130.5/117.4 vs 153.6/143.6 ms for 4,594,419 stores.
  Reply bytes rose from 26.46 to 41.30 MB on consumer. B1 validation
  and publication took 9.46 and 39.50 ms. These are wall-time costs of
  the tracking and encoding paths together, including scheduling noise.
* **Own** shows why some success can cost more than none. A turn starting
  with the store supplies the subsequent read. A turn starting between
  them must see the master's latest value. Success resets backoff. B1
  launched 21,137 jobs, logged 182.24 MB, waited or copied for 1.124 s,
  replayed for 48 ms and discarded 84,086,089 clocks. Of 338,192 complete
  predictions only 9,712 committed. There were 12,680 real conflicts.
  This explains the collapse in both repeats. Relaxing that cross-turn
  check would expose stale data.

## Player results

[Presented fields/s and per-launch counters](../experiments/issue-421/player.csv)
use the same order. The first 14 workloads were followed by a separate
six-launch probe of own. [Package and guest hashes](../experiments/issue-421/sha256.json)
include both Wasm variants. The rebuilt stock and frozen tail-call
binaries match #412's stock and shared-poll candidate hashes respectively.
The benchmark adds the same export timing wrapper after hashing.
The local native and browser regression suites and other shared-host
activity could contend with trials. The short mixed windows in particular
have wide spread. Rates above nominal can reflect queue drain.

| Guest and mode | A1 | F1 | B1 | B2 | F2 | A2 |
|---|---:|---:|---:|---:|---:|---:|
| consumer-free | 76.6 | 63.2 | 67.9 | 68.2 | 65.1 | 69.0 |
| cpu-dual-free | 60.7 | 66.2 | 76.0 | 69.7 | 71.6 | 58.4 |
| cpu-dual-timed | 62.0 | 65.8 | 62.8 | 63.9 | 66.6 | 59.3 |
| cpu-single-free | 63.7 | 63.5 | 62.1 | 62.9 | 61.7 | 62.4 |
| dual-poll-free | 65.0 | 63.5 | 63.4 | 63.1 | 65.2 | 64.6 |
| jit-dual-jit | 59.9 | 59.9 | 68.3 | 59.3 | 59.9 | 64.7 |
| line-free | 71.1 | 66.5 | 69.0 | 65.9 | 67.5 | 69.2 |
| mixed-dual-canvas | 56.8 | 53.1 | 62.3 | 61.7 | 59.8 | 39.3 |
| mixed-dual-crt | 55.0 | 43.6 | 60.3 | 55.3 | 59.8 | 61.5 |
| mixed-dual-free | 59.5 | 69.1 | 74.9 | 72.4 | 79.6 | 63.3 |
| own-free | 70.4 | 68.2 | 19.9 | 18.8 | 68.0 | 69.1 |
| producer-free | 67.6 | 65.8 | 68.7 | 66.4 | 54.9 | 69.9 |
| shared-poll-free | 70.5 | 60.7 | 61.0 | 61.6 | 66.7 | 72.6 |
| split-free | 69.5 | 71.2 | 66.2 | 66.5 | 66.0 | 70.6 |
| writers-free | 70.2 | 61.4 | 68.6 | 67.6 | 64.6 | 69.5 |

All 90 windows presented every field, rendered AudioWorklet output and
reported zero drops or channel failures. Mixed runs required remote Sound
returns and nonzero Sound and Video Worker activity. The legacy Sound job
counter alone is zero. The resident B launches retired 16.23 and 14.92
million compiled master instructions. Inactive B sent zero jobs.

* B recovered 63,169 and 64,924 line commits and 64,924 in both split
  samples, all without rollback. Neither improved presentation over
  stock. Producer had 684 true conflicts in both B samples and no
  commits. Shared polling rolled back 665/722 times and lost throughput
  in both directions of the comparison.
* On own, each B sample received 193.59 MB over 22,453 jobs, committed
  10,324 slices and replayed 13,471. Receive took 1.02/1.11 s and replay
  52/52 ms. All 32 gaps in both windows exceeded 33.4 ms. The p99 gaps
  were 58.44/67.46 ms and underflows 48,092/50,140 audio frames. Neither
  A nor F had any stalls or underflow here. The independent fixed-work
  result and both orders of this player test implicate repeated
  cancellation and resubmission even with host noise.
* Across all short launches, A/F/B had 1/19/66 stalls and
  12,852/10,674/98,232 underflow frames. Navigation/setup medians
  were 553/658/603 ms and Play to first draw 320/322/322 ms.
  Maximum sampled memory was 36.62/38.56/38.56 MiB.

[Longer mixed playback](../experiments/issue-421/long.csv) measured 128
fields per launch, crossing from lean to timed execution. Each B sample
committed at least 91,244 lean and 135,109 timed slices.

| Guest and mode | A1 | F1 | B1 | B2 | F2 | A2 |
|---|---:|---:|---:|---:|---:|---:|
| mixed-dual-canvas | 53.7 | 59.9 | 59.9 | 59.7 | 59.9 | 60.0 |
| mixed-dual-crt | 60.2 | 59.9 | 59.9 | 59.7 | 59.9 | 59.9 |

Clean p99 gaps were 28.26/21.51 ms A and 18.77/21.88 B. CRT
gave 21.64/20.49 A and 22.81/20.83 B. Clean A1 and F1 reported
17,569 and 202 underflow frames respectively. F1 had one stall.
All other windows had neither and none dropped audio. CRT playback
Worker busy fractions were 0.665/0.628 A and 0.648/0.629 B. These
samples give no consistent headroom gain on CRT.

## Active DMA and interrupt boundaries

The original capacity and player samples recorded zero DMA and IRQ
rejections. The native `sh7604` fixture ran with the slave off. Two
additional dual-CPU [guests](../experiments/issue-421/guests.py) exercise
those guards during sustained playback.

* **dma** interleaves master arithmetic with software starts of SCU
  channel 0. Each transfer copies 64 bytes from high WRAM 06003000 to
  06002040 while the slave loops on loads from the destination. The
  master changes the first longword before each start and increments R11
  only after reading the expected value through the uncached alias.
* **irq** runs independent division loops. The slave masks HBlank
  and takes level-6 VBlank through autovector 67. The handler increments
  R11, waits for TVSTAT to leave blanking and returns with RTE. The
  master enables display so the status bit tracks the raster.

The native rerun passed all 42 pairs. The last four archived rows
come from that rerun. In lean mode B committed 7,012 slices on dma and
5,971 on irq, with 587 DMA and four IRQ rejections respectively.
Timed dma had 14 DMA rejections, 99 unsupported slices and one state
rejection with zero complete predictions. Timed irq committed 1,482
slices with one IRQ rejection. The native comparisons include restore
and an exact step and do not measure steady-state throughput.

Both browser rounds used the host, tools, isolation and 12-field warm-up
target above. Rebuilding all three packages reproduced the recorded
hashes. Each row shows fields/s over 32 fields in launch order. The
first capacity driver stayed open after all 12 checked samples were
written and was stopped. The repeat exited normally. Shared-host
throughput varied widely between rounds, including on A.

| Guest and window | A1 | F1 | B1 | B2 | F2 | A2 |
|---|---:|---:|---:|---:|---:|---:|
| dma capacity | 42.8 | 35.6 | 29.9 | 32.4 | 32.0 | 43.7 |
| dma capacity repeat | 75.9 | 70.7 | 68.5 | 65.1 | 71.2 | 78.6 |
| irq capacity | 32.3 | 37.2 | 37.0 | 35.7 | 35.5 | 32.0 |
| irq capacity repeat | 60.9 | 75.3 | 71.6 | 72.3 | 75.5 | 60.2 |
| dma free player | 71.3 | 47.7 | 32.4 | 35.7 | 51.0 | 64.7 |
| dma free player repeat | 68.4 | 70.6 | 65.0 | 60.6 | 65.0 | 70.9 |
| irq free player | 56.9 | 71.8 | 72.2 | 67.9 | 69.0 | 61.0 |
| irq free player repeat | 65.7 | 72.1 | 73.4 | 69.1 | 71.7 | 66.4 |

In the [fixed-work runs](../experiments/issue-421/boundaries.jsonl)
and [repeat](../experiments/issue-421/boundaries-repeat.jsonl), every
sample matched stock on final save, combined pixel and PCM hash, slave
retirement and R11 delta (`events`). A separate forced-compatible check
also passed all 12 samples against compatible stock. Save hashes differed
between Wasm variants even on stock, so equivalence here is within each
variant. F and B recorded identical work and fallback counts per guest
in both measured rounds.

* **dma** completed 3,744 checked copies and retired 8,306,229 slave
  instructions. Each experimental run committed 44,918 of 120,800
  predicted slices (7,666,005 instructions), rejected 3,744 on DMA
  and skipped 7,488 in backoff. The pending transfer veto comes before
  byte validation. B logged 9,765,135 loads without recovering any
  additional work.
* **irq** entered the handler 32 times and retired 11,943,934 slave
  instructions. Each run with speculation committed 29,887 of 33,664
  predictions (7,438,543 instructions). Of 368 rollbacks, 20 hit the
  live IRQ check and 348 hit the state/deadline checks. Backoff covered
  25,895 turns. The IRQ counter only sees requests at validation.
  Serial execution can service interrupts too.

The [player windows](../experiments/issue-421/boundaries.csv) and
[repeat](../experiments/issue-421/boundaries-repeat.csv) all drew 32
fields with AudioWorklet output, zero drops and zero channel failures.
Producer counters span 35–39 fields. F and B each committed over 49,000
slices with 4,095–4,212 DMA rejections on dma and over 31,000 with
21–24 IRQ rejections on irq. On dma B trailed both paired controls in
both orders and rounds. First-round B underflows reached 19,675/16,061
frames with 6/3 stalls versus 6,478/3,375 frames and no stalls on F.
Stock had neither. No stalls or underflows recurred in the repeat or
on irq. Both speculative arms beat stock on irq, with no consistent
incremental gain from sparse tracking. These results support rejection
without attributing the size of the first-round slowdown to DMA alone.

## Decision and limits

Reject. Byte precision saves real work but cannot remove a dependency
on a master-produced value or grant the same bus twice. Repeated dense
stores cost more to encode than #412's page and intermittent success
can be much worse than sustained rejection. Even setting aside the
measured regressions, both Worker paths require isolated loopback
(COOP same-origin and COEP require-corp). Normal Pages hosting lacks
that mailbox prerequisite. Only serial fallback was verified without
isolation. No benefit is claimed there.

This measures one private WRAM page, direct-width lean operands, warm
code and timed cache hits. The generated-store fallback can reject
independent reads. Exact arbitration, complete hardware compatibility
and untested workloads cannot be inferred from matching relaxed states.
No production runtime change or post-merge deployment check is needed.

## Local validation

* Stock passed fixture checks, formatting, locked native build,
  `cargo test --locked --all-features` (including 113 integration targets),
  all-target all-feature native Clippy and all-feature Wasm Clippy with
  warnings denied. All three production-script web builds passed.
* All 37 CI Node tests passed with Chrome after the complete stock build.
  An early attempt read incomplete glue. Both stock browser shards timed
  out on fullscreen waits in Chrome 159. The complete rerun using
  Playwright's pinned Chromium headless shell 145.0.7632.6 passed the
  aggregate (35 shared and 44 scenario groups). These include independent
  slave raster, DMA bus, HLE dual and SH-2 reset/bus expectations. Only
  the stock browser regression rerun used the shell. Measurements all
  used Chrome 159.
* The candidate passed formatting, native and Wasm Clippy, focused tests
  and differentials above. The two patches reapplied cleanly to a fresh
  archive of the recorded commit and reproduced the tested sources.
  Hosted checks on the proposed commit remain for normal PR CI. This
  report records local evidence only.

## Reproduce

Use a disposable checkout of the main revision above with
`experiments/issue-421` copied in. Follow [setup](setup.md) and pin
the tools above. Start with a fresh target directory. The patches
change only the disposable tree. The second patch also extends the
#412 drivers in place. The three packages can be built in separate
archives of the same revision as in this run. The harness loads owner
and slave scripts from the final tree for both Worker arms. The
additional fault hook is inactive during measurements.

```sh
export PATH="$(rustup run stable rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
export BROWSER_CHANNEL=chrome
exp=experiments/issue-412
new=experiments/issue-421
npm ci --ignore-scripts
sh scripts/check-fixtures.sh
sh scripts/build-web.sh
cp -R web target/base
python3 experiments/sh2-workers/make-guests.py target/guests
python3 "$new/guests.py" target/guests
git apply "$exp/prototype.patch"
sh scripts/build-web.sh
cp -R web target/old
git apply --check "$new/sparse.patch"
git apply "$new/sparse.patch"
cargo fmt --check
cargo test --locked --lib optimistic
cargo run --locked --profile test --example optimistic -- target/guests
cargo clippy --locked --lib --tests --example optimistic --features sound-worker -- -D warnings
cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings
sh scripts/build-web.sh
node "$exp/verify.mjs" target/base target/old web target/guests --plain
node "$exp/verify.mjs" target/base target/old web target/guests
for site in target/base target/old web; do
  mkdir -p "$site-compat/pkg"
  cp "$site"/pkg/* "$site-compat/pkg/"
  cp "$site/pkg/saturn_rust_compatible_bg.wasm" "$site-compat/pkg/saturn_rust_bg.wasm"
done
node "$exp/verify.mjs" target/base-compat target/old web-compat target/guests
node "$exp/verify.mjs" target/base-compat target/old-compat web-compat target/guests --capacity --boundaries
node "$exp/verify.mjs" target/base target/old web target/guests --capacity
for round in boundaries boundaries-repeat; do
  node "$exp/verify.mjs" target/base target/old web target/guests --capacity --boundaries >"target/$round.jsonl"
  sh "$exp/compare.sh" target/base target/old web "target/$round" dma/free irq/free
  python3 "$exp/summarize.py" "target/$round" >"target/$round.csv"
  python3 "$new/inventory.py" target/base target/old web target/guests "target/$round"
done
sh "$exp/compare.sh" target/base target/old web target/results
sh "$exp/compare.sh" target/base target/old web target/results own/free
FIELDS=128 sh "$exp/compare.sh" target/base target/old web target/long mixed-dual/canvas mixed-dual/crt
python3 "$exp/summarize.py" target/results
python3 "$exp/summarize.py" target/long
python3 "$new/inventory.py" target/base target/old web target/guests target/results
```
