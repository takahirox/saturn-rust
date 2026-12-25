# Ordered value validation for optimistic SH-2 execution (#423)

**Reject for production.** Checking the right value at the right turn
recovered all slave work on repeated identical stores. In the paced
player it recovered performance lost by two other speculative designs.
The same strategy more than doubled fixed-work time versus stock when
the master alternated a change and a restoration. The extra Worker
also needs isolation unavailable in the normal static player. Keep
the current runtime and deployment.

Related to #138 and #288. The exact scheduler remains the hardware
reference. The functional comparison here uses the existing relaxed
scheduler with the same CPU tier and clocks.

## What can change between observations?

[SMTX §4.2](https://llvm.org/pubs/2010-03-ASPLOS-SpeculativeParallelization.pdf)
checks loads by replaying an ordered trace against private versions.
[The HPCA study of value communication](https://www.cs.cmu.edu/~zhaia/publications/tlds_hpca02.pdf)
motivates testing silent stores separately from value prediction.
On Saturn even a silent write may change grant order or invalidate a
polling shortcut. This experiment executes the master normally and
never suppresses a store on the strength of its value.

Start with [#412's bounded Worker](optimistic-sh2.md). Each job begins
with the slave and its own copy of the 256 bytes at 06002000. The
Worker may run ahead. Only the owner publishes, one complete turn at a
time. The order in `run_fast_fields` is master, slave, devices. The
validation point is **after this master turn and before this slave
turn**. A capture strobe abandons the window. The first rejected turn
runs locally and discards all dependent results. Host returns drain
the window. No prediction crosses a restore or reset.

* Only warm direct lean operands qualify. The Worker executes in
  instruction order against private bytes. Three 256-bit masks record
  data consumed before a local write to that byte, code fetched and
  bytes stored. A later store cannot erase an earlier input. A load
  after a partial store uses the forwarded bytes and still depends on
  untouched bytes. Width, alignment and big-endian order follow the
  ordinary tier. The original page plus every committed slave store
  gives the owner the exact predicted input bytes by induction.
  No other agent can write inside a supported slave turn. This permits
  deduplicating repeated observations of the same input within one
  turn. The masks reset at every turn.
* Record direct high WRAM master stores using the ordinary physical
  offset, including mirrors and the uncached alias. Carry touched bytes
  forward until overwritten by the slave or a new checkpoint. Check
  the functional write count against the logged count, and reject
  unexplained page differences outside that mask. On input overlap D
  rejects regardless of data. V checks every overlapping byte against
  live WRAM. A restoration before the observation can pass. An
  intervening read of a different value fails immediately. No hash or
  end-of-batch comparison participates in acceptance.
* Overlap with lean instruction bytes rejects even for identical stores.
  BIOS code is immutable. Timed fetches use retained words and the
  slave cache with its revision guard and hit bookkeeping. A hit can
  legitimately differ from backing RAM. No timed data grant qualifies.
  A slave operand alias outside the canonical page, TAS.B, device
  access, misalignment or cold line ends prediction. DMA, interrupt,
  cache, wait, CPU and deadline guards still apply.
* Only after validation, install CPU and clock state and cache touches,
  add all direct read and write counts, and copy only the final bytes
  actually stored. This preserves unrelated master bytes. Intermediate
  private stores have already executed, including repeated identical
  ones. Direct lean stores have no other bus action in this tier.
  This proof would fail if devices could interleave within the turn.

## Evidence and measurement protocol

Remote main was `4306fc338a8ac1a0f6f7decf3b982677d777b813`. The assigned
checkpoint `f38c1a6adc0ef6744ec7a1481aa4bb82d6754e6d` had the same tree
`78a0ea3602995f1d67abff84e9da0214270310a2`. No other SH-2 experiment
was enabled. Measurements on 2026-12-25 used a shared Apple M4 Max
with 64 GiB on macOS 27.2.1, Node 26.12.1, Playwright 1.58.2, headless
Chrome 159.0.8154.113, rustup stable rustc 1.100.1 (20ddd0171),
locked dependencies, wasm-bindgen 0.2.129 and Binaryen 127. The installed
CLI was 0.2.130. The build script refused that version, so the matching
CLI was installed under target. All three builds used the same production
script and its non-PGO branch for this compiler. No device, throttling,
power, thermal or private media data.

Use [the archive](../experiments/issue-423/) to audit the measurements.
A is stock, F the frozen #412 patch, D address only, V value. D and V
use the same Wasm and masks. The only policy difference is the response
to a data input overlapping the master dirty set. Trial order within
each case is A F D V V D F A. Player labels prefix the three experimental
arms with B. The host was heavily loaded, with other builds and validation
running concurrently. The short repeats show spread. They do not give
confidence intervals, and small timing differences are inconclusive.

* Machine capacity uses a fresh Chrome Worker per trial. It warms 12
  fields then times 32 consecutive fields, retaining all pixels and PCM.
  The SHA-256 digests of the concatenated output and final save, plus
  retired slave instructions, must agree across arms. Hashing is outside
  the timer. The independent byte comparisons below supplement the
  digests. Each row includes individual field-time quantiles in ms.
* The benchmark player drives the real UI and playback, video and sound
  paths. Clean Canvas and RGB CRT use normal pacing and continuous
  AudioWorklet with stretch off for 1× playout. Free requests unpaced
  production. No change to guest clocks, inputs or tier selection.
  Each launch targets 12 warm fields before sampling (the UI may pass
  this threshold). The harness requires a draw for every measured field,
  and an upload for every CRT field. Submission measures synchronous
  frame callback duration. Gaps are between presentations, with stalls
  above 33.4 ms. Player timings and percentiles are in ms. Startup splits
  navigation through setup and Play through first draw. Worklet counters
  arrive asynchronously. The producer snapshots bracket presentation
  through pause and can include extra produced fields. Use capacity for
  strictly equal work. Wasm MiB sums sampled Worker linear memories,
  including the nested Worker peak and mailbox for experimental arms.
  It excludes JS heaps, graphics and process overhead.
* The first 26 counters retain [#412's meaning](optimistic-sh2.md).
  See the CSV header from `slices` onward for array order. Indices 26–30
  are address rejection, equal overlap accepted, changed overlap rejected,
  validation ns (including the original guards) and code veto.
  Conflict counters count turns. F lacks these five measurements,
  padded with zeros in CSV. A runs no speculation. Peak reply bytes
  records the high-water mark.
  Committed instructions measure slave work the owner avoided executing.
  Replay ns times immediate serial retries, excluding subsequent cooldown.
  Discarded clocks include unused lookahead at host returns.

## What the checks distinguish

The native differential uses the same example as #412 with five extra
[original guests](../experiments/issue-423/guests.py). Per policy it runs
17 guests in both tier settings for six fields each, comparing both
CPU states, clocks, framebuffer, PCM and full save bytes after each
advance. It restores after field three and steps the exact scheduler
after field five. Timings in the native logs are diagnostic microseconds
(serial then experimental), followed by the counter vector summed over
fields, including the sum of field peaks. They include startup and a
tier transition.

On the lean equal guest the native V path committed 8,767 turns and
1,496,235 instructions. The partial guest repeated a zero store to
byte 3 through the master alias and committed 1,351,438 instructions.
A separate focused test starts a warm slave turn with a byte store
of 13 at offset 0 followed by a longword load. The Worker predicts
R4 = `0x0d000000`. The master writes 9 at offset 3 through an uncached
mirror. Before validation the visible word is still 9. V must reject
once for changed input and commit nothing. Both serial execution and
the retry must leave R4 and memory at `0x0d000009` and produce identical
serialized machines. Dropping the whole load dependency on seeing
the slave store would accept the stale low byte.

In the restore loop the master can finish on either side of its
restoring store. V accepted 445 overlapping turns
and rejected 827 changed inputs. The changed producer and the two-way
flag handshake each rejected 94 changed inputs and committed zero.
The handshake checks both processors make progress in lockstep and
actually poll. The single-CPU guest submitted no jobs.

Six focused native tests passed. The archived guard, timeout and
master-first tied grant tests still run. The new tests cover masks
(including a read before overwrite), unsupported operations, same
stores, actual changes through an alias, restoration, lean code
mutation and timed incoherence. In the negative control the broken
owner waits for restoration before checking the turn. Final RAM agrees
and the guard accepts, yet serial R4 is 9 and the predicted R4 is 0.
The proper ordering rejects. The timed warm loop continues to execute
the cached instruction after a backing change. Purge, SCU DMA start,
HBlank IRQ and manual reset force serial recovery in the inherited
test. These compare serialized machines, including hidden scheduler,
cache and device state. They sample boundaries and do not prove every
possible interrupt or DMA interleaving.

The browser oracle runs stock and experimental Wasm side by side,
including the additional JIT guest. It compares every byte of saves,
audio and pixels over four advances including restore, an exact step
and fresh BIOS reset. One outstanding request precludes two valid
responses overtaking one another. Injected prior and future sequence
numbers test both directions of misordering. A bad length and missing
reply exercise channel retirement. The trusted peers use the same
build. This does not test malicious payloads.

## Uncapped results

All [160 trials](../experiments/issue-423/capacity.jsonl) agreed on
state, output and retirement within each workload. These are fields/s,
first and reverse pass. The last column counts accepted turns with
an equal data conflict and rejected turns with changed input in **each**
V trial. All rows in this table request lean playback except the last.
No master region instructions retired in these windows.

| Workload | A | F | D | V | Equal / changed |
|---|---:|---:|---:|---:|---:|
| Identical | 76.4, 75.8 | 60.7, 62.7 | 57.3, 57.7 | 98.2, 90.6 | 56150 / 0 |
| Restore loop | 76.3, 79.8 | 60.3, 63.5 | 59.7, 59.4 | 32.5, 35.3 | 2785 / 5239 |
| Disjoint same page | 73.5, 73.4 | 61.4, 57.9 | 100.9, 91.7 | 97.3, 95.6 | 0 / 0 |
| Partial + alias | 75.2, 77.6 | 56.1, 60.2 | 58.7, 60.9 | 80.7, 83.7 | 56150 / 0 |
| Mixed identical | 62.3, 59.8 | 48.0, 46.8 | 47.0, 44.6 | 74.6, 70.9 | 56150 / 0 |
| Independent | 52.1, 58.2 | 84.9, 85.6 | 73.8, 74.2 | 73.4, 76.2 | 0 / 0 |
| Mixed independent | 49.8, 47.3 | 69.4, 63.6 | 65.8, 61.1 | 64.2, 62.8 | 0 / 0 |
| Changed producer | 75.2, 82.8 | 57.0, 74.6 | 60.8, 71.6 | 62.3, 66.7 | 0 / 608 |
| Shared handshake | 75.0, 79.8 | 63.8, 66.3 | 66.4, 68.6 | 70.5, 68.7 | 0 / 608 |
| Single CPU | 124.8, 122.5 | 123.6, 118.8 | 123.6, 116.7 | 121.0, 122.0 | 0 / 0 |
| Independent timed | 118.7, 120.5 | 127.2, 139.2 | 129.5, 103.2 | 110.7, 106.6 | 0 / 0 |

The decisive comparison is identical stores. F and D both rejected
608 attempts, discarded 9,728 predicted turns and spent 55,542 turns
in cooldown. V committed all 9,582,934 slave instructions, 56,150
turns from 56,832 returned. The remaining 682 turns were excess
lookahead. Validation took 18.59 and 20.44 ms in total, receive took
26.44 and 31.27 ms. In the first D trial validation cost 0.87 ms,
receive 49.19 ms and immediate serial retries 5.71 ms, followed by
the cost of local execution throughout cooldown. On disjoint data
both D and V committed everything. That gain belongs to address
tracking alone. The partial case saved 8,655,553 instructions per V
run. The handshake made 56,150 transfers per CPU despite zero commits.

**The same policy amplifies intermittent conflicts.** On restore, each
success clears the failure streak. Repeated short successes restart
lookahead, then the next changed observation cancels it. D sent 608
jobs. V sent 7,106, received 113,696 turns, committed only 2,785
(475,306 instructions), and discarded 28,393,195 predicted clocks.
V moved 34.8 MB of replies and spent 330–378 ms receiving them.
One cannot fix this by delaying validation until the end of a batch.
The negative control explains why.

Independent lean execution still beats stock, but all three masks
cost 96 bytes per predicted turn even for pure ALU loops. At identical
retirement (13,975,111 instructions), reply volume rose from 11.9
to 17.4 MB versus F. V also spent 17–20 ms validating. In timed
execution the hit metadata already makes replies larger, 31.3 MB
for F and 36.8 MB for V. V was slower than stock there. These costs
are shared with D. The trials cannot isolate compiler layout effects
or host scheduling. Even unsupported loops cost jobs. The slave raster
guest returned no complete turns and retried 608 times per run. The
single CPU submitted none. See the log also for paired readers, two
writers, consuming slave stores, on-chip polling and short hardware
fixtures. The 12 warm fields exhausted sh7604, dual-sh2 and slave-raster.
They retired zero slave instructions during measurement. Their retries
give no evidence of performance at active hardware boundaries.

The [compatible subset](../experiments/issue-423/compatible.jsonl)
also separated identical stores (V about 117 fields/s versus D 76–77
and stock 92–93) from changed producer and shared polling (zero V
commits). Both [compatible](../experiments/issue-423/compatible-oracle.jsonl)
and [production-selected](../experiments/issue-423/oracle.jsonl) browser
oracles passed all 36 guest/tier cases. Normal and delayed equal runs
committed 5,251 turns each. Every invalid or missing reply case had
one failure, zero commits and serial-equivalent results.

### Sustained hardware boundaries

Two additional [guests](../experiments/issue-423/guests.py) keep working
through the same 12-field warm-up and 32-field measurement. The timed
`purge` guest runs a cacheable instruction loop and writes 0x11 to
the slave CCR every 96 iterations. The lean `boundaries` guest adds
master SCU DMA0 and unmasks slave HBlank and VBlank interrupts. The
handler increments a counter and returns with RTE. The master counts
a copy only after reading its new sequence number at the uncached
destination. The capacity driver subtracts the warm-up register values
and compares all three event counts to stock. An IRQ count measures
handler entries, including repeated entries while a level stays high.

The three rebuilt production packages matched the original hashes.
These are fields/s from the last 16 [capacity trials](../experiments/issue-423/capacity.jsonl).

| Guest | A | F | D | V |
|---|---:|---:|---:|---:|
| Timed purge | 122.2, 98.2 | 71.1, 66.3 | 59.7, 71.0 | 68.8, 69.0 |
| Lean boundaries | 48.6, 66.4 | 30.1, 47.9 | 40.6, 45.4 | 49.1, 44.5 |

* Every timed run executed 3,079 purges. F, D and V each committed
  11,462,680 of 12,431,477 slave instructions with 3,082 unsupported
  retries. A retry counts a failed turn and can include cold fetches.
* Every combined run completed 6,239 DMA copies, entered the handler
  54,508 times and executed 1,888 purges. Each speculative arm committed
  2,196,324 of 7,784,992 slave instructions. Of 7,181 retries, 1,981
  hit DMA, 3,333 IRQ, 1,863 unsupported and four bus guards. The
  guards test at validation points. Events during cooldown can run
  entirely on the serial path.
* All arms agreed on final saves, output and retirement. V had no
  equal-value conflicts here. It lost throughput on the timed loop
  and showed no consistent gain on the combined guest.

A guest CCR access ends prediction as unsupported. To exercise the
distinct cache revision guard, the [native benchmark](../experiments/issue-423/cache.txt)
injects a slave CCR purge between two 256-clock timed turns. S calls
the serial CPU runner directly in the same test binary. V submits a
window, commits the first turn and must reject and replay the second.
Each arm warms four pairs then times 32 pairs in S V V S order. The
nanosecond samples include the purge and window teardown. Building the
warm machine and comparing its complete serialized result with the
serial reference are outside the timer. Both V runs had 32 commits,
32 cache revision rejections and zero channel failures. All results
matched S. Median times per pair were 7.1 and 7.7 µs in S and 6,119
and 1,154 µs in V. Concurrent builds and scheduling delays affected
these short samples (even S reached 66.5 ms). Use them as evidence of
the exercised fallback path. They cannot estimate an isolated cache
penalty or its frequency in a guest.

## Player results

[All player trials](../experiments/issue-423/player.csv) use 64
presentations per launch. Rates above nominal can reflect presentation
queue drain during the short window. The table gives fields/s in launch
and reverse order. The final column gives V's p95 gap in ms.

| Guest and display | A | F | D | V | V p95 |
|---|---:|---:|---:|---:|---:|
| Mixed identical Clean | 59.8, 59.9 | 51.2, 53.0 | 52.5, 55.0 | 59.8, 59.8 | 22.9, 22.6 |
| Mixed identical CRT | 59.8, 59.7 | 57.4, 50.4 | 51.8, 48.2 | 59.6, 60.4 | 19.9, 21.2 |
| Mixed independent Clean | 62.3, 62.0 | 59.7, 59.6 | 59.7, 59.9 | 60.0, 60.0 | 18.9, 17.7 |
| Mixed independent CRT | 61.6, 61.6 | 59.7, 59.9 | 60.4, 63.0 | 60.1, 59.8 | 21.1, 18.5 |
| Boundaries Clean | 58.8, 32.6 | 45.6, 11.2 | 27.3, 11.2 | 23.6, 15.9 | 50.2, 89.0 |
| Boundaries CRT | 34.8, 48.9 | 14.9, 28.9 | 36.5, 24.4 | 22.5, 23.1 | 56.3, 51.5 |

**V recovers lost ground against D and F on identical stores.**
All four D windows starved the Worklet (2,089–10,135 frames), as did
F (612–8,034). Neither stock nor V starved there. On Clean the V
playback Worker was busy 72–79% versus stock 69–70%, and stock p95
was 18.4–19.0 ms. V had one gap above 33.4 ms. On CRT the corresponding
busy samples were 63–67% versus 67–70%. The
[compatible player](../experiments/issue-423/compat-player.csv) showed
more headroom (V 50–61%, A 65–71% across both displays) but similar
presentation rates. The alternative build does not establish a general
win on the production selector.

Independent work shows useful CPU headroom even with audio and video.
On Clean the main Worker occupied 66–73% in V versus 97–98% in A.
D and F also freed time here. No equal data conflict contributed.
One V CRT launch had a gap over 33.4 ms. The mixed runs used actual
Sound execution. The legacy soundJobs column can be zero while the
remote Sound return count and sampled Sound Worker busy fraction show
activity. Playback busy time excludes the additional slave thread.

Across the original mixed paced V launches the nested Worker reported
238–346 ms of execution. The additional heap plus mailbox alone took 1.94 MiB.
Sampled totals were 26.44–38.56 MiB in V versus 24.50–36.62 in A.
Play to first draw ranged from 284 to 1,435 ms versus 276 to 685 ms.
Startup was variable on this shared machine. These windows do not
exclude a startup penalty. Submission p95 stayed within 0.05–0.11 ms
in A and V. Each mixed paced run returned remote Sound once
without replay. No primary run dropped audio.

Free presentation also failed to reproduce
the Machine capacity advantage. V presented 60.6 and 59.9 fields/s
on identical stores (A 63.6 and 64.2), and 63.1 and 59.9 on independent
work (A 60.9 and 66.0). The first A independent free window starved by
2,179 frames. Free presentation still includes the UI and audio queues.

The additional 16 boundary launches all underflowed the Worklet,
including stock (4,289–40,314 frames in A and 72,088–129,689 in V).
They exercised playback with silent audio and no remote Sound returns.
All 12 speculative launches recorded DMA and IRQ rejections alongside
useful commits. V committed 4.36–4.43 million slave instructions
per producer window, with 3,863–3,923 DMA and 6,326–6,426 IRQ retries.
The host was heavily contended and the producer advanced 66–75 fields
across arms for 64 presentations. Stock itself varied by 26 fields/s
on Clean. These windows show no production benefit. They give a poor
estimate of the size of the slowdown.

## Deployment

The isolated benchmark sends COOP same-origin and COEP require-corp
on loopback. That enables the nested Worker to use #412's 64 KiB
SharedArrayBuffer with a bounded synchronous wait. The existing static
player has no corresponding isolation setup. With both headers omitted,
[the fallback oracle](../experiments/issue-423/plain.jsonl) matched
stock and [the player](../experiments/issue-423/plain-player.json)
verified that the playback Worker was non-isolated. All speculation
counters and nested memory remained zero. The 64-field mixed identical
Clean run presented 59.93 fields/s with continuous audio. This demonstrates
local fallback only. There is no evidence of an acceleration on Pages.
No deployment or post-merge verification is required for this archive.

## Checks and limits

* Stock passed fixture regeneration checks, formatting, locked native
  build and all-feature native all-target and Wasm Clippy with warnings
  denied. `cargo test --locked --all-features --no-fail-fast` passed
  (1,248 library tests and 113 integration targets). All three
  production-script web builds passed. The patched
  experiment passed formatting, native and Wasm Clippy with sound-worker,
  the focused unit tests and both native differential runs
  ([V](../experiments/issue-423/native.txt) and
  [D](../experiments/issue-423/address.txt)).
* All 37 CI Node tests passed. In system Chrome the scenarios shard
  timed out entering fullscreen in crtDisplay. The two-shard retry also
  timed out on that condition in the shared UI and CRT checks. The
  pinned Playwright Chromium headless shell 145.0.7632.6 download
  stalled during extraction. Unpacking that same archive locally and
  running `npm run test:browser` with it passed both unchanged shards
  (35 shared and 44 scenarios) and their aggregate. This includes the
  independent slave raster, DMAC, reset, dual-CPU and bus pipeline
  checks. The Chrome 159 fullscreen discrepancy remains unexplained.
* Replaying both patches produced byte-identical source and driver
  files. The archive audit checks trial completeness, equivalence and
  activation. Hosted CI on the eventual PR head remains pending.
  This is an experiment on original fixtures, with no new hardware
  accuracy or retail compatibility claim.

## Reproduction

Use a fresh disposable checkout with the archive. The
[value patch](../experiments/issue-423/value.patch) is incremental
over [the original prototype](../experiments/issue-412/prototype.patch).
Apply it only after freezing that package. Follow [setup](setup.md)
with rustup stable, Binaryen 127, wasm-bindgen 0.2.129 and Chrome.

```sh
export PATH="$(rustup run stable rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
export BROWSER_CHANNEL=chrome
e=experiments/issue-423
p=experiments/issue-412
npm ci --ignore-scripts
sh scripts/check-fixtures.sh
sh scripts/build-web.sh
cp -R web target/base
python3 experiments/sh2-workers/make-guests.py target/guests
python3 "$e/guests.py" target/guests
git apply "$p/prototype.patch"
sh scripts/build-web.sh
cp -R web target/frozen
git apply "$e/value.patch"
cargo fmt --check
cargo test --locked --lib optimistic
cargo test --locked --lib cache_rollback_cost -- --ignored --nocapture
cargo run --locked --profile test --example optimistic -- target/guests
cargo run --locked --profile test --example optimistic -- target/guests address
cargo clippy --locked --lib --tests --example optimistic --features sound-worker -- -D warnings
cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings
sh scripts/build-web.sh
node "$p/verify.mjs" target/base web target/guests target/frozen
node "$p/verify.mjs" target/base web target/guests target/frozen --plain
node "$p/verify.mjs" target/base web target/guests target/frozen --capacity
sh "$e/player.sh" target/base target/frozen web target/guests target/results
sh "$e/player.sh" target/base target/frozen web target/guests target/results boundaries/clean boundaries/crt
python3 "$p/summarize.py" target/results
node scripts/benchmark-player.mjs --web web --bios target/guests/mixed-equal.bin \
  --warmup 12 --fields 64 --runs 1 --label Bplain --display-filter clean
python3 "$e/audit.py" "$e"
```

To repeat just the additional browser measurements, prefix the capacity
command with `CASES=purge,boundaries` and use the second player command.
The native cache log retains the four lines beginning with `S ns` or
`V ns` from the ignored benchmark. Each has 32 durations followed by
the same 31 counters used in the capacity log.

[Hashes](../experiments/issue-423/sha256.json) use the original run's
paths. Main was built in the assigned tree and copied to target/base.
The frozen and candidate sources were separate archives of the same
tree in target/frozen and target/lab. The player keys identify common
assets and the benchmark-injected
playback Worker for each experimental label. The candidate patch also adapts
the #412 drivers in that disposable copy. The measurements used that
one set of drivers with all packages. Native tests added during the
build are test-only. Paths and toolchain can affect build hashes.

For the compatible check, freeze each package between the first
optimization and the final selector, append `scripts/sh2-regions.mjs`
to the single-variant glue and copy its Wasm to both package filenames.
The three optimized binaries matched the compatible files from the
completed builds byte for byte. Run verify with these packages, then
repeat with `CASES=equal,producer,shared-poll,mixed-equal,cpu-dual`
and `--capacity`. Pass `mixed-equal/clean mixed-equal/crt` after
the output directory to repeat the compatible player subset.
