# Ordered WRAM versions for optimistic dual SH-2 execution (#422)

**Reject for production.** Checking individual bytes recovered real work
that the page snapshot discarded. The simpler single-image control
matched most of the gains. Intermittent sharing cut uncapped playback
to 17–24 fields/s and starved audio. Paced mixed playback showed no
reliable headroom improvement. Leave the runtime and deployment unchanged.

Related to #138 and #288. The [experiment files](../experiments/issue-422/)
extend the [archived #412 prototype](optimistic-sh2.md) in a disposable tree.
The reference for all comparisons is the ordinary relaxed scheduler at the
same tier. Exact execution remains the hardware reference.

## Which value can a slave read?

The relevant idea from [Block-STM](https://arxiv.org/abs/2203.06871) is to
exploit a known serialization order. [Work on speculative value
communication](https://www.cs.cmu.edu/~zhaia/publications/tlds_hpca02.pdf)
motivates separating actual dependencies from the cost of communicating
them. Here the order comes from `Machine::run_fast_fields`. For a normal
slice all master instructions run before the slave turn, **including a
tie**, then devices advance. Sorting individual accesses by either host
arrival or CPU issue time can violate that order. The master remains
irrevocable and cannot start the next slice until the current slave has
committed or run serially. Strobes cancel before catch-up.

* One fresh checkpoint assigns a monotone epoch. The Worker appends one
  row per predicted reference-clock boundary, with a predicted main-clock
  deadline in the corresponding delta. Each subsequent reference start
  advances by 256. The owner checks both clocks, epoch and slave starting
  state before publication. A different main-clock span declines at the
  first affected turn. The #412 single outstanding mailbox also checks the
  reply sequence. Native timeout retires the channels.
* The owner holds the authoritative board. The Worker has only the
  checkpoint plus its ordered slave versions for the 256 physical high
  WRAM bytes at `06002000`. Resolve mirrors and P1 using the bus's high
  mask and physical RAM wrap. Keep the original virtual line for lean
  warmth and bypass rules. Aligned accesses split into big-endian bytes.
  Within the open turn, execute every store immediately into private lanes.
  A load or lean code fetch uses the last preceding store per lane, then
  searches preceding rows newest first, then the private base. Only the
  current turn's own writes are certain. Record the first other value read
  per lane, even if overwritten later. A subsequent store cannot change
  that dependency.
* Before accepting a turn compare every exposed byte to the live board
  **after** its master, including all intervening device effects. Even
  values forwarded from a previous slave turn undergo this check. Publish
  only final dirty lanes, advancing the live write counter by the full
  store count and the external read count by the full operand read count.
  Equal values and blind overwrites are safe here because the supported
  operations have no intermediate observers or additional bus effects.
  No master or device reads a speculative image.
* Retain #412's CPU, IRQ, DMA, reset, wait, monitor, width, cache and
  posted-bus guards. Timed mode accepts retained words and instruction
  cache hits with their replacement effects. Timed external operands,
  cold lean lines, unsupported instructions, other data pages and MMIO
  decline. Device advancement, grants, faults and interrupt delivery stay
  local. A failed check drops the entire dependent suffix, then the
  original slave path runs. No learning or value predictor was added.

## Bounds and lifetime

The Worker builds at most 16 rows. At batch handoff it folds their writes
in order into its **private** continuation base. The owner retains the
unresolved deltas independently. The Worker may predict one successor while
the owner consumes the first batch. Thus at most 32 complete turns (8,192
reference ticks) are outstanding. An instruction can finish across its
issue deadline. Each delta holds at most 256 byte/value input pairs and
256 output pairs, at most 32 KiB of logical lane payload across both
batches, plus CPU/cache data, vector metadata and serialization copies.
The browser mailbox is 64 KiB, with oversize replies failing closed.
Consumed deltas are freed at the committed frontier. Discard drains any
in-flight job. A short batch has no continuation. Exiting a scheduler call
(including a sound yield), restore, reset or transport replacement cannot
reuse a suffix. The next non-continuation request replaces Worker state.
No history is saved in a machine image.

## Reproduce

Use a disposable checkout of `4306fc338a8ac1a0f6f7decf3b982677d777b813`
and copy in this report's [archive](../experiments/issue-422/). The
assigned checkpoint `3a85f15eb9eab8ebabcbc42fbbe2ac69c476be40` and remote
main had the same tree `78a0ea3602995f1d67abff84e9da0214270310a2`.
Neither intervening scheduler experiment changed production. Follow
[setup](setup.md) for prerequisites and start with an empty target directory.
Use the pinned wasm-bindgen CLI (the system installation here was newer).
For the DMA/IRQ follow-up use main `9e035f73f550cebcacdbdf48429f90050e645b1e`
with the updated archive. Only docs and experiments changed between those
main revisions. The manifest tracks the current drivers and guest generator.
The original driver hashes are in the manifest at `5cf122d`.

```sh
set -e
export PATH="$(rustup run stable rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
export BROWSER_CHANNEL=chrome
exp=experiments/issue-422
old=experiments/issue-412
npm ci --ignore-scripts
sh scripts/check-fixtures.sh
python3 experiments/sh2-workers/make-guests.py target/guests
python3 "$exp/guests.py" target/guests
sh scripts/build-web.sh
cp -R web target/base
git apply "$old/prototype.patch"
sh scripts/build-web.sh
cp -R web target/snapshot
git apply "$exp/versions.patch"
cargo fmt --check
cargo test --locked --lib optimistic
cargo test --locked --lib history::tests::costs -- --ignored --nocapture
cargo run --locked --profile test --example optimistic -- target/guests
cargo clippy --locked --all-features --lib --tests --example optimistic -- -D warnings
cargo clippy --locked --target wasm32-unknown-unknown --all-features -- -D warnings
sh scripts/build-web.sh
cp -R web target/multi
ONE_IMAGE=1 sh scripts/build-web.sh
cp -R web target/fine
for mode in oracle fallback capacity; do
  node "$exp/measure.mjs" "$mode" target/base target/snapshot target/fine target/multi target/guests
done
COMPAT=1 node "$exp/measure.mjs" oracle target/base target/snapshot target/fine target/multi target/guests
node "$exp/measure.mjs" boundaries target/base target/snapshot target/fine target/multi target/guests
sh "$exp/player.sh" scripts/benchmark-player.mjs target/base target/snapshot target/multi target/boundaries dma-irq/free
python3 "$exp/summarize.py" target/boundaries
sh "$exp/player.sh" scripts/benchmark-player.mjs target/base target/snapshot target/multi target/player
python3 "$exp/summarize.py" target/player
FIELDS=128 ORDER="A1 B1 B2 A2" sh "$exp/player.sh" scripts/benchmark-player.mjs \
  target/base target/snapshot target/multi target/long mixed-overlap/clean \
  mixed-overlap/crt mixed-dual/clean mixed-dual/crt
python3 "$exp/summarize.py" target/long
FINE=target/fine FIELDS=96 ORDER="A1 F1 B1 B2 F2 A2" sh "$exp/player.sh" \
  scripts/benchmark-player.mjs target/base target/snapshot target/multi \
  target/followup cpu-single/free jit-dual/free sparse/free
python3 "$exp/summarize.py" target/followup
```

The recorded builds used separate source copies under target for snapshot
and candidate, sharing the fixture directory. See the [SHA-256 manifest](../experiments/issue-422/results/SHA256SUMS).
Here target/snapshot/web and target/lab/scripts correspond to target/snapshot
and scripts in the commands. Paths can affect binary hashes.
The [incremental patch](../experiments/issue-422/versions.patch) applies
**after** [#412](../experiments/issue-412/prototype.patch). The harness
uses the same archived JS owner and nested Worker in all enabled arms.
The extra [MIT guests](../experiments/issue-422/guests.py) also generate
#412's loops. No private media or third-party emulator code is needed.

## Native checks

Five focused tests passed. They cover per-byte lookup across 16 turns and
folding, actual channel timeout and replacement, equal-time uncached grants
(master then slave), stale reads and writable code, WAW and WAR, cache
purge, DMA, IRQ, reset, reordered replies and rollback. Two intentionally
wrong paths were detected. Clearing the exposed set let a stale read change
R4. Substituting the **last** completed store set for the first one made
a master read at the first boundary disagree with serial. Swapping the
first two deltas without forging validation fell back with equal machines.

The [native differential](../experiments/issue-422/results/native.txt)
passed all 15 guests in lean and timed playback. In one binary it toggles
the Worker, compares both CPU states, clocks, pixel and PCM buffers and
entire save images at six field boundaries, restores after field three and
takes an exact step after field five. This includes the original polling,
slave raster and SH7604 fixtures. The logged elapsed pair is serial and
candidate microseconds in frame advance, including cold startup and mode
changes. Treat them as diagnostic only. Each following array sums the
per-field counters defined below (including the sum of reply peaks).

The [native cost probe](../experiments/issue-422/results/costs.txt)
observed 16 × 584 = 9,344 bytes of Worker row storage. After one warm-up,
five repeats of 2,000 full batches measured 12.07–13.21 ns per first byte
lookup, 2.24–2.26 ns per byte insertion and 202–224 ns to fold and clear
a batch retaining capacity. Each row initially wrote one distinct byte,
then the last row looked up lanes 0–127 and wrote all 128. This stresses
misses through the chain. These are amortized test-profile loop timings,
including timer and black-box overhead. They exclude serialization,
transport and owner validation.

## Browser protocol

On 2026-12-25 the host was an Apple M4 Max with 64 GiB running macOS
27.2.1, Chrome 159.0.8154.113 headless through Playwright 1.58.2 and
Node 26.12.1. All four builds used Rust 1.100.1 (20ddd0171), locked crates,
wasm-bindgen 0.2.129 and Binaryen 127 with the production script, which
omits PGO on this compiler. No throttling or emulated clock changes.
This was a shared, heavily loaded desktop. Compilations and suites could
contend for cores. The short repeated windows characterize spread on this
host, without statistical or mobile extrapolation.

* A is current main, S frozen #412, F the same byte dependencies and
  publication as B with the private image folded after **every** turn,
  B the bounded chain. F isolates the benefit of retaining several rows
  versus the simpler design. All run the same guest work with unchanged
  tier selection. A has no speculative slave Worker.
* The [browser driver](../experiments/issue-422/measure.mjs) compares
  every PCM sample, pixel and save byte after each of four advances
  (restore, one exact step and BIOS reset included) in both tiers of
  17 guests. [Default](../experiments/issue-422/results/oracle.jsonl)
  and [compatible](../experiments/issue-422/results/compatible.jsonl)
  packages passed including late, wrong-sequence and missing replies.
  Late committed 5,251 slices. Stale and failed each recorded a transport
  failure with zero commits. [Without isolation](../experiments/issue-422/results/fallback.jsonl)
  all 34 pairs agreed with zero jobs committed or rolled back. This
  verifies the local fallback. The enabled path requires COOP same-origin
  and COEP require-corp on the local server. There is no evidence of
  an enabled path on the normal Pages deployment.
* Capacity uses fresh Workers in A S F B B F S A order, 12 warm-up fields
  (80 for jit-dual), then exactly 32 unpaced complete fields retaining
  every framebuffer and PCM packet. Hashing follows measurement. The
  driver checks final save and output SHA-256, slave retirements and
  handshake progress across arms. It also requires committed own and
  prior-version reads on overlap.
* The [player driver](../experiments/issue-422/player.sh) uses #412's
  instrumented production UI and playback Worker with real presentation,
  Video and Sound, continuous 1× AudioWorklet (stretch off), 12-field
  warm-up target (80 for jit-dual), all fields drawn, CRT uploads checked. Free and timed
  request uncapped production, the latter retaining timed CPU playback.
  Clean and RGB CRT are paced. A pilot using `--expect-sound-worker`
  failed because it checks legacy forecast jobs. The current remote
  path can own Sound throughout with zero such jobs. The
  [extractor](../experiments/issue-422/summarize.py) requires measured
  Sound and Video busy time, Sound enabled and a remote return in every
  mixed paced run, rendered audio in all runs, and own and forwarded
  bytes in B's mixed-overlap runs.

Use the [#412 metric definitions](optimistic-sh2.md#protocol). CSV gaps
and synchronous presentation submission times are nearest-rank ms.
Over33 counts gaps above 33.4 ms. Startup splits setup and Play to first
draw. Audio reports are asynchronous. Memory is sampled Wasm high-water
plus mailbox, excluding JS heap, graphics, code and browser RSS. Playback
counters through Pause can include queued fields, so normalize by
`produced`. In the native and capacity arrays slots 0–25 correspond to
CSV columns `slices` through `lean`. Slot 15 (`writes`) counts snapshot
vetoes in S and exposed-byte mismatches in B/F. Slots 26–31 add timed
validation, committed input and output bytes, own-byte reads, distinct
forwarded inputs and publication time. These two timers include clock
overhead and are absent from S. F and B share their instrumentation.
Ready replies and committed work indicate overlap opportunity. They do
not measure simultaneous core residency.

## Production playback

[32-field trials](../experiments/issue-422/results/player.csv) ran A1 S1
B1 B2 S2 A2. Each cell reports both presented fields/s measurements in
order. These include actual player backpressure even when unpaced.

| Unpaced guest | Stock A | Snapshot S | Versions B |
| --- | --- | --- | --- |
| Independent | 58.2 / 63.1 | 61.4 / 66.6 | 72.9 / 71.9 |
| Independent timed | 65.4 / 67.7 | 68.9 / 59.9 | 59.5 / 67.7 |
| Single | 69.7 / 74.5 | 71.4 / 65.1 | 59.9 / 59.9 |
| Disjoint lanes | 72.0 / 77.3 | 51.1 / 70.4 | 70.1 / 67.4 |
| Overlapping stores | 68.2 / 69.7 | 69.4 / 73.8 | 69.1 / 66.7 |
| Occasional conflict | 49.4 / 72.0 | 48.1 / 44.2 | 17.4 / 23.5 |
| Producer | 68.8 / 68.1 | 66.4 / 68.2 | 66.4 / 64.0 |
| Handshake | 71.2 / 70.9 | 65.3 / 68.1 | 62.2 / 65.2 |
| Mixed independent | 64.4 / 67.6 | 66.6 / 71.6 | 73.7 / 71.4 |

The paced rows cluster near the pacing target. To check headroom and
outliers, [128-field repeats](../experiments/issue-422/results/long.csv)
used A1 B1 B2 A2 with Clean and RGB CRT (ANGLE Metal). Mixed-overlap
uses the same original SCSP/video scene as mixed-dual, but runs the
overlapping WRAM guest. A ranged from 59.80–59.95 and B 59.80–59.89
fields/s there. Clean playback Worker busy fractions were 63–68% in A
and 58–67% in B, CRT 65–69% and 60–69%. The spread precludes a clear
headroom win. For mixed-dual, B's playback Worker was 72–75% busy
against A's 64–72%. B had one 53.23 ms gap in mixed-dual CRT and one
34.55 ms gap in mixed-overlap CRT. A had none over 33.4 ms. All long
runs had zero reported audio underflows and drops. Short windows and
queued fields can produce rates above nominal.

Even successful overlap has costs. In mixed-overlap Clean B1 the
speculative Worker retired 33,468,495 committed instructions, forwarding
467,894 input bytes. 13,103 of 16,084 replies were ready on collection.
It spent 596 ms in slave exports. The owner spent 192 ms receiving,
36 ms validating and 37 ms applying across 131 produced fields.
222,846 of 251,968 predicted turns survived. Scheduler exits such as
Sound yields discard the rest even with zero conflicts. Sampled Wasm
plus mailbox reached 32.5 MiB against 24.5–30.56 MiB for A in that pair
of repeats. High-water samples vary with collection time and allocation.

## Fixed-work results and regression diagnosis

All [136 capacity windows](../experiments/issue-422/results/capacity.jsonl)
matched their stock output and state digests, retirement totals and
applicable handshake counts. Selected fields/s pairs follow. Every
B commit count is per 32 fields, identical in both repeats.

| Guest | A | S | F | B | B commits |
| --- | --- | --- | --- | --- | ---: |
| Independent | 69.1 / 70.1 | 115.3 / 115.8 | 104.3 / 108.1 | 105.1 / 107.7 | 56,150 |
| Single | 129.0 / 128.5 | 123.1 / 133.5 | 126.3 / 131.9 | 123.8 / 128.3 | 0 |
| Readers | 87.5 / 86.8 | 117.6 / 139.3 | 91.2 / 103.5 | 94.6 / 91.1 | 56,150 |
| Master produces | 96.3 / 89.2 | 74.1 / 72.0 | 69.3 / 67.7 | 70.7 / 72.4 | 0 |
| Slave produces | 87.9 / 87.3 | 111.3 / 112.2 | 113.6 / 111.2 | 104.3 / 113.9 | 56,150 |
| Both write | 85.4 / 91.5 | 70.5 / 81.6 | 106.5 / 121.3 | 112.9 / 110.2 | 56,150 |
| Disjoint | 92.6 / 93.5 | 80.9 / 79.2 | 99.7 / 99.9 | 98.6 / 92.3 | 56,150 |
| Overlap | 92.8 / 97.4 | 89.7 / 85.2 | 123.7 / 123.5 | 126.7 / 121.8 | 56,150 |
| Occasional conflict | 82.8 / 83.1 | 76.4 / 76.8 | 29.1 / 29.9 | 28.9 / 29.1 | 6,544 |
| Handshake | 77.1 / 82.8 | 74.9 / 77.1 | 69.6 / 73.1 | 69.0 / 73.0 | 0 |
| Mixed overlap | 74.8 / 68.9 | 70.5 / 61.7 | 91.1 / 82.6 | 93.0 / 84.9 | 56,150 |

Independent work still gains over stock, but loses ground to S. Even a
register-only turn now opens and seals a row and incurs extra protocol and
instrumentation costs. Both-write and disjoint are useful isolates. S
constructed 9,728 turns then discarded all of them on 608 write conflicts
in each case. B accepted 56,150 and retired 9.58 million slave instructions.
Overlap loads the old long, stores a long, overwrites a P1 byte and a
mirrored halfword, then reads its own merged long. Each B run served
9,010,952 own bytes and 117,901 distinct forwarded inputs. S declines the
aliases, so this comparison also includes coverage. F achieves similar
throughput without the chain. For the supported closed turns, a private
image with exact exposed reads and masked publication already represents
the latest eligible predecessor. Older rows add little when the master
must wait at every turn and no consumer queries an arbitrary earlier time.

With a producer changing the input every turn, B discarded 9,728 turns
on 608 conflicts. Both handshake peers still completed 56,150 handoffs
each through serial recovery. Sparse is worse. The master changes the
long once per 350 increments. Intermittent success resets #412's backoff.
Each of F and B sent 14,645 jobs, accepted 6,544 of 234,320 turns,
rolled back 9,406 times and discarded 58,310,428 clocks. Receive alone
cost 567–593 ms. The near-identical counts and timings implicate repeated
dispatch and cancellation in both designs.

This persisted in production. Each sparse B trial sent 15,566 jobs and
received 63.27 MB of logs for 6,958 commits and 9,996 rollbacks. Only
75–79 replies were ready. Receive cost 789–1,030 ms versus 24–28 ms
checkpointing and 41–56 ms replay. Even allowing for the queued-field
difference, the 32 visible gaps had p95 of 58.9–80.0 ms and 31–32 stalls.
Audio underflow reached 37,370–57,850 frames against A's 0–5,198.
There were no drops. The history cannot supply future master writes.
Changing the scheduling policy to hide these cases is outside this test.

### DMA and interrupt boundaries during speculation

The original capacity windows recorded zero DMA and IRQ rejections.
Slave-raster finished in field one and sh7604 stayed in `error_wait` with
no slave jobs. Neither measures sustained boundary costs.

The new `dma-irq` guest runs both CPUs continuously. The master increments
a sequence number, starts a level-0 SCU DMA from `06002080` to `06002084`
and counts the copy only after an uncached destination read matches.
Between transfers it increments a separate work counter. The slave
increments a longword at `06002040` on that same page. It masks HBlank,
counts VBlank vector `0x43` entries and waits for the level to drop before
returning. A pilot with a short TVSTAT loop stopped committing after
the first interrupt. The final handler does 40 register increments
between polls to stay outside short-loop detection.

The [native differential extension](../experiments/issue-422/results/boundaries-native.txt)
passed the same six-field comparisons in both tiers. Lean committed 6,149
turns with 439 DMA and five IRQ rejections. Timed playback declined all
114 attempts as unsupported. The measurements below use lean playback.

All four production builds matched the archived JS and Wasm hashes on
the same desktop and Chrome version. The [eight capacity windows](../experiments/issue-422/results/boundaries.jsonl)
ran A S F B B F S A. From field 12 to 44 every arm verified 3,303 new
copies and counted 32 VBlank entries matching 32 slave exceptions.
Each retired 13,350,482 master and 9,338,287 slave instructions with
1,830,349 slave updates. The final destination held sequence 4,542.
All final save hashes and combined pixel/PCM hashes matched stock.
The guest enables display but draws no scene and programs no sound.
The guest counters establish progress independently of output.

| Arm | Fields/s | Field p95 (ms) | DMA rejections | IRQ rejections | Unsupported |
| --- | --- | --- | ---: | ---: | ---: |
| A | 80.09 / 79.97 | 12.77 / 12.73 | — | — | — |
| S | 49.89 / 67.33 | 24.35 / 17.17 | 2,835 | 26 | 174 |
| F | 57.25 / 68.73 | 20.45 / 15.83 | 2,815 | 26 | 194 |
| B | 61.18 / 65.33 | 18.93 / 16.79 | 2,815 | 26 | 194 |

Counts are per window. Each enabled arm sent 5,878 jobs, committed
39,389 turns (6,722,847 instructions), rolled back 3,035 times and
skipped 13,726 turns during cooldown. A rejection counts only the first
failed check on an attempted turn. S checks DMA before testing for
an empty prediction. F and B test for an empty prediction first.
Events can also arrive during serial recovery. B forwarded 76,616 inputs
but spent 122–129 ms receiving replies and lost throughput against A
in both orders. No transport failures occurred.

The [unpaced player runs](../experiments/issue-422/results/boundaries-player.csv)
used the same guest, 12-field warm-up target and 32 presented fields in
A1 S1 B1 B2 S2 A2 order. A delivered 68.05 / 71.55 fields/s, S
64.46 / 57.53 and B 65.09 / 66.42. Each B window covered 35 produced
fields through Pause with 3,078 DMA rejections and 30 / 29 IRQ rejections.
All six runs rendered audio without reported underflows or drops. The
fixed-work runs above supply the state and output comparisons because
the player queues different numbers of fields. These results reinforce
the rejection decision.

### Follow-up on single CPU, compiled regions and intermittent conflicts

The single-CPU short run looked worse despite zero Worker jobs. The
capacity loop also recorded zero compiled retirements on jit-dual because
it never yielded to install the compiled region. To separate these cases
and check the retry diagnosis, [96-field player repeats](../experiments/issue-422/results/followup.csv)
ran A1 F1 B1 B2 F2 A2, using 80 warm-up fields for jit-dual.

* Single CPU gave 60.6–60.7 fields/s in A and 59.7–60.9 in B, with zero
  jobs in B and near-identical p95 presentation gaps. The earlier gap did
  not reproduce. An enabled owner still starts a Worker and reserves a
  mailbox even if it never sends a job.
* Jit-dual retired 43–46 million compiled master instructions per window
  (rounded). All arms presented 59.7–60.8 fields/s. B committed 171,961
  and 177,225 slave turns. This is active parallel work without a clear
  visible gain.
* Sparse repeated the regression. A delivered 62.9–64.7 fields/s without
  underflow. F delivered 26.6–34.2 and B 27.6–30.7. B reported 75,619
  and 90,919 underflow frames. The magnitude varies with host load and
  tier changes, but neither retaining rows nor folding immediately
  solves the cancellation cost. This alone disqualifies both designs.

## Scope and validation

* Stock passed fixture verification, `cargo fmt --check`, `cargo build --locked`,
  `cargo test --locked --all-features` (1,248 library tests and 113
  integration targets), native all-target and wasm32-unknown-unknown
  all-feature Clippy with warnings denied. All four production-script
  web builds passed. The patched tree passed formatting, focused tests,
  the native example and both Clippy commands above.
* On stock with Chrome 159, the four CI Node files passed 37 checks.
  Focused `node scripts/browser-suite.mjs --group=NAME` runs passed
  slaveRaster, dmacBus, hleDual, sh2ResetBus, interruptEntry and sh2Fetch.
  These exercise independent expected results. The full Chrome suite
  timed out awaiting fullscreen and screen focus in play-ui and crt-display.
  The shared timeout repeated. Playwright's pinned Chromium headless
  shell 145.0.7632.6 passed the complete `npm run test:browser` including
  coverage verification (35 shared and 44 scenario groups, 513 s total).
  The installer stalled extracting the downloaded archive, so it was
  unpacked locally with unzip and selected with PLAYWRIGHT_BROWSERS_PATH
  and BROWSER_CHANNEL unset. No timeout or assertion changes. All
  performance trials used Chrome 159.
* The paired oracles compare architectural results at boundaries. They
  do not establish every intermediate bus phase. The trusted mailbox
  assumes matching same-build peers. These are original guests on one
  desktop, with no phone, thermal, retail or live deployment measurements.
  No hardware-completion or cycle-accuracy claim follows.
* Keep this as a negative experiment outside the build. There is no
  production or Pages change and no post-merge verification. Hosted
  checks for the eventual review revision remain required. This local
  worktree run did not publish a branch or trigger CI.
