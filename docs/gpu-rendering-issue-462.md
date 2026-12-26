# Incremental WebGPU checkpoints and canvas delivery

[Issue #462](https://github.com/takahirox/saturn-rust/issues/462) · Related to #138 and #288

**Keep software playback.** Reusing checkpoint storage removed most of the
periodic pause. The RGB888 decoder also cut replay cost. The fastest fixed
GPU path still loses changes in browser observations. Spacing canvas
submissions recovered those identities at a cost of tens of milliseconds
in some runs. Neither path clears the input, audio, memory and warmed
latency gate. The [archive](../experiments/issue-462/) contains all changes.
No player setting or workload switch was added.

## Comparison

The [builder](../experiments/issue-462/build.sh) uses the #461 merge
`cd0d15355569d564a99fd55f64b77646511bdc5c`, identical in tree to
`064e7011ae7a71ccf3cdf78164bdff0c91a3f304`. Stock accelerated Wasm
matched the standard web build. Stock and the rebuilt
[#449](gpu-rendering-issue-449.md), [#456](gpu-rendering-issue-456.md),
[#458](gpu-rendering-issue-458.md) and [#460](gpu-rendering-issue-460.md)
modules matched their #460 manifest hashes. The prior sweep was repeated
after an early run picked up the unoptimized #458 build during compilation.
The [manifest](../experiments/issue-462/SHA256SUMS) identifies the rebuild
with the redraw fix. The 459 performance windows predate that fix. The
reducer pins their original worker hash separately. The recovery probes
below were rerun with the fixed worker.

Apple M4 Max, macOS 27.2.1, headless Chrome 159.0.8154.113, Apple metal-3
non-fallback adapter. Rust 1.100.0, wasm-bindgen 0.2.129, Binaryen 127,
Node 26.12.1, Playwright 1.58.2 and Python 3.13.13. The inherited SIMD
tail-call PGO builds reported discarded stale counts. No second physical
adapter, phone, scanout instrument or power measurement was available.
The slow trials throttle the desktop CPU fourfold.

Each [series](../experiments/issue-462/windows.mjs) starts fresh players
forward then backward. Arms are fixed before launch. The initial sweeps
overlapped other browser groups and some local builds and tests. The
final solo and isolated sweeps ran separately. Reported pairs preserve
run order. Two trials show spread and large failures, with little power
to rank small differences. Unless specified, latency is field start to
page receipt in ms, including audio admission and real validation and
queue completion on changed GPU fields. S-video uses the CRT filter.
No skips, guest speed changes, extra credits or larger playback audio
queues were used.

The [tables](../experiments/issue-462/results.csv) include the following arms.

| Label or suffix | Work |
| --- | --- |
| off | Stock Wasm and instrumented software player |
| rows64, rowsrotdelta, lab…tile, guard | #449, #456, #458 combined and guarded #460 respectively |
| exp | Instrumented #460 journal, with separate resolve and save clocks |
| exp without recover | Unsafe diagnostic only |
| pages | Incremental recovery |
| lean | Direct compact packet upload |
| color | RGB888 and zero-front records, including pages and lean |
| local | Combined, adding canvas scheduling |
| local without encode | Two queue submissions instead of one |

## What the checkpoint costs

The [implementation](../experiments/issue-462/player.patch) splits
the old save into row resolution and serialization including the return
copy to JS. In early sparse Clean the two median phase times were
3.6 / 3.8 and 6.0 / 6.6 ms across orders. Clearing the deferred rows
also destroys sharing on the live renderer. Even a held field has a
fresh journal prefix and must preserve the previous woven picture.
Texture reuse never avoided that save.

At the first chunk of a segment the video owner synchronously detaches
seven planes, serializes the remaining scalar and device state into a
reused Vec, restores the planes and clones immutable Arc references for
the scanning and completed rows. It saves completed parity explicitly.
The second synchronous call compares 4 KiB pages of both VRAMs, both
VDP1 surfaces, CRAM and the two RGBA planes, copying changed pages
and replacing resized planes. No yield, message, guest work or sampling
from a later generation occurs between calls. A fault reconstructs an
independent renderer, resolves deferred rows and replays through the
previous and failed boundaries. The previous presentation primes motion
only across a continuous epoch. Live software handoff, stale epoch
invalidation and ordered error retirement retain #460's rules.

The pool rotates after 32 fields or 4 MiB of owned chunks, only between
fields. Each outstanding slot pins its base and end index until FIFO
retirement. A shared segment may grow beyond that index. The two-credit
limit permits two different pinned segments. A third unavailable slot,
over 4,096 chunks, oversized backing stores or a segment exceeding its
8 MiB chunk or 8 MiB snapshot budget stops the experiment. No eviction.
Snapshot accounting includes actual Vec capacities, row data, estimated
Arc headers and both sets of row pointers, charging shared rows twice.
The limit is checked after sealing. A field that cannot fit is a deployment
limitation, including potential larger valid transport chunks.

* Retained payload is capped at 32 MiB across both slots. Separately
  allow 8,192 chunk views, two maps of up to 32 field ends, two pool
  records and two outstanding packet owners. No replay chain across bases.
  The observed high water is in `peakPool`. This includes Wasm storage,
  so adding it to linear memory would double count. JS collection delays,
  allocator slack outside Vec capacity and object headers are unmeasured.
* Only one restore runs at once. Budget separately for a cloned base
  (up to 8 MiB), one chunk crossing into Wasm (up to 8 MiB), decoded
  commands, temporary VDP1/VDP2 scratch during resolution, deinterlace
  history and output. At 704 × 512 each RGBA plane is at most 1,441,792
  bytes. These temporary allocations share linear memory. Neither these
  component limits nor the sampled memory counters establish a hard
  process peak. Snapshot resizing can transiently retain old and new
  allocations. Unknown peak costs count against adoption.
* Early sparse compared 2,150,400 bytes and copied zero plane bytes at
  the median rotation. Mixed copied 1,150,976 in the forward pages run.
  Both sustained mixed trials rotated 33 times in 360 fields, with
  rotation work p50/p95/p99 of 0.6/0.8/0.9 and 0.7/0.8/1.2 ms.
  The combined mixed worker reached 20,578,304 linear bytes versus
  14,548,992 stock, plus 2,293,760 source texture bytes and 2,290,184
  counted GPU buffer bytes. Its largest pooled charge was 8,979,856.
  Uniform buffers, browser canvas storage and driver allocations are
  additional. The unpaced mixed run reached 17,119,360 pooled bytes.

## Fixed field costs and Saturn coverage

The lean arm reserves 1,800 bytes ahead of the Wasm payload. The owner
validates rows, writes the right-aligned index over that prefix and the
consumed parity byte, then issues one writeBuffer directly from the view
before any memory growth. This eliminates the 888,392-byte JS staging
arena and its payload copy. Queue order protects the retained records.
One workgroup updates and shades a row, with the existing barrier and
separate motion and batched history dependencies. Cached bindings, exact
reuse, CSS sampling, final render, validation and retirement stay active.

On warmed Clean the cost sweep gave software medians 1.0 / 1.0,
pages 1.8 / 1.7 and lean 1.8 / 1.6. Lean still paid 0.7 / 0.4 for
completion and 0.2 / 0.2 for validation, overlapping. Packing rounded
to zero and replay to 0.3. Timestamp diagnostic compute medians were
zero with 0.06554 ms steps in the readings. Mapping serialized the
diagnostic. Neither those values nor host promise timing reliably
resolve GPU duration.

With two submissions, private compute can start as soon as immutable
data exists. Of 64 mixed and 64 sparse private submissions, none clearly
preceded page acceptance within the inherited ±0.31 ms clock margin.
All mixed and 22 sparse starts followed it, with the rest uncertain.
Sustained combined mixed had zero draws before the preceding join.
The immediate color arm in unpaced mixed had 19 such pairs, six after
rotation. Pending callbacks alone cannot establish GPU overlap.

The [new guest](../experiments/issue-462/guest.py) scrolls a four-bit
NBG0 bitmap, mutates VRAM and writes individual CRAM halfwords in RAMCTL
mode 2. The beam captures 16 four-byte palette entries. WGSL extracts
the historical index, uses index zero for transparency and selects the
eight-bit channels directly for a winning background. No RGB555 round
trip. This subset requires bank zero and no color calculation, with the
existing clock, sprite, window and split-row safeguards. The CPU still
performs the tail fetches for held words. An all-zero changed front
plane sends a clear tag, preserving its place in the ordered update.
In forward mixed this saved 368,640 bytes across 576 rows.

All 7,168 wide rows in each 32-field color ablation ran on the GPU.
Payload fell from 9,175,040 to 2,246,784 bytes, replay from 2.2 to
0.3 ms in the forward run and latency from 3.9 / 4.0 to 2.0 / 2.0.
The ordinary four/eight-bit decoders remain active. General tiles,
rotation addressing and unsupported operations retain CPU handling.

The [VDP1 mirror](../experiments/issue-462/mirror.mjs) adds 2× nearest
sampling for four decoded sprites and stops inside the final blended
sprite after dot 24. It maps eight bytes, checks committed and untouched
neighbours, replaces x=66 with green, preserves x=67 and resumes at
dot 25. An independent command-major loop checks the final scoped or
full read. [Results](../experiments/issue-462/mirror.json) cover 68 fields
and four mutations. Omitting the interrupting write failed all 34 full
reads. The smaller final pair excludes x=66. Reversal, opaque blending
and omission of the initial write failed both scopes. After four warmups
the intermediate map cost 0.2/0.5/0.6 ms, before the final read. The
mirror uses 1,626,640 buffer bytes, 320 update bytes and three submits
plus erase. A known split is required. It cannot predict arbitrary bus
reads or partially retired blend clocks. Blocking the guest on this
round trip is untenable. The player keeps VDP1 execution on the CPU.

## Delivery and observed identity

The first scheduling attempt raised NotSupportedError for rAF on the
nested video worker. The revised page publishes an independent clock
sample with at most one in transit. The worker acknowledges the sample
without returning any field credit. It can prepare private data before
PCM admission and before the preceding completion. After a draw it waits
for a pulse later than submission plus the clock margin, or a 24 ms
timeout, before another canvas use. The first version reacquired a stale
texture on a size change. The measured version yields one worker task after
a pulse. Review exposed a separate race when a filter change tried to
redraw on a lost device before the pending field could recover. The fix
waits for FIFO retirement and the canvas opportunity before redrawing,
then rechecks the view, generation and pending work. A new field uses the
latest view itself. A redraw failure enters the next field's recovery
path without issuing a credit. The same-device queue,
texture identity guard, generation checks, two producer credits and FIFO
retirement remain in force. This design can still delay later replay
and cannot guarantee a rendering opportunity on timeout.

Missing identities per 90 fields are shown below. The
[observation table](../experiments/issue-462/presentation.csv) also gives
first-observation p50/p95/p99, gaps, repeated samples and individual
observer losses. The dual probe uses the union of canvas stream and captured
compositor images. Held uses only complete three-field identities.

| Probe | Stock | Immediate color | Combined |
| --- | --- | --- | --- |
| Both, normal | 0 / 0 | 2 / 0 | 0 / 0 |
| Both, isolated repeat | 11 / 7 | 19 / 18 | 0 / 0 |
| Stream alone | 2 / 2 | 20 / 19 | 0 / 0 |
| Compositor alone | 0 / 0 | 0 / 12 | 0 / 0 |
| Both at 50 Hz | 1 / 0 | 0 / 0 | 0 / 0 |
| Stream, delayed PCM | 10 / 12 | 12 / 23 | 0 / 0 |
| Compositor, delayed PCM | 21 / 11 | 21 / 15 | 0 / 0 |
| Both, delayed PCM and GPU notification | 13 / 29 | 24 / 20 | 0 / 0 |
| Held | 0 / 0 | 0 / 0 | 0 / 0 |

With delayed admission and completion, the immediate arm's missing IDs
had a median 0.6 ms to the next submission in both trials. Seen IDs
had 17.4 / 17.1 ms. Of 44 misses, 40 had no page rAF timestamp even
within the expanded interval. A 24 ms delay every ninth field can
release two changes almost together. In the isolated normal runs only
15 of 37 immediate misses lacked an intervening timestamp. A page tick
can precede canvas readiness. The GPU traces in that repeat had just
three DrawFrame events before measurement despite continuing screenshots.
Those events cannot identify canvas swaps. Repeats occurred on stock,
with no observed reversal. The two observers often missed the same
changes. Sampling loss and compositor coalescing remain confounded.

In the isolated pair, first compositor observation p50/p95/p99 was
19.0/21.9/22.4 and 19.4/22.5/25.0 stock, 17.9/22.5/23.0 and
7.1/22.0/23.1 immediate, 36.5/39.6/41.0 and 36.7/41.6/42.5 combined.
Missing identities are excluded from percentiles. Combined waited on
all 180 fields with median waits of 14.9 / 15.6 ms. The delayed dual
observer medians reached 50.0 / 51.4 ms. The bare control retained
markers and the page clock without either image observer. Large waits
also occurred there. Neither completion nor any observer proves physical
scanout.

## End-to-end decision

Each cell gives both trials' p50/p95/p99 in ms. Warm runs used 340
warmup fields and 96 measured. Sustained used 48 and 360.

| Workload | Software | Combined |
| --- | --- | --- |
| Warm moving Clean | 0.9/1.1/1.9 · 1.0/1.4/1.7 | 1.8/5.3/6.3 · 2.1/5.4/6.9 |
| Warm moving S-video | 1.1/1.2/1.3 · 1.1/1.6/4.4 | 3.8/7.6/9.7 · 1.8/3.2/5.0 |
| Warm held Clean | 1.1/1.3/2.5 · 1.0/1.2/2.0 | 1.0/1.8/2.1 · 0.9/1.6/1.9 |
| Sustained mixed S-video | 3.0/3.9/4.1 · 3.6/5.6/8.4 | 2.3/5.0/6.8 · 2.4/4.1/5.3 |
| Sustained stress S-video | 3.3/4.6/6.4 · 2.9/3.5/4.2 | 2.2/3.8/5.0 · 2.4/7.9/9.0 |
| Timed SH-2 stress S-video | 3.3/3.8/5.9 · 3.1/3.6/3.9 | 1.8/4.8/6.7 · 1.8/3.4/5.0 |

The full #460 journal gave warm moving Clean p95 of 11.9 / 12.0,
versus 2.5 / 2.4 with pages alone. On held Clean these were 11.4 /
11.1 versus 2.0 / 3.3. The separate solo moving Clean sweep showed
substantial spread even without competing benchmark drivers. Medians
were 2.8 / 1.1 stock, 2.1 / 2.6 guarded, 3.9 / 3.1 immediate and
3.9 / 1.7 combined. At 4× CPU slowdown both mixed combined medians
exceeded 33 ms versus 10.6 / 10.9 stock.

The **unpaced** throughput control produced all PCM into the inherited
finite sink. In 64 fields after 24 warmups, mixed S-video delivered
558 / 536 fields/s stock, 925 / 979 immediate and 60 / 60 combined.
Wide gave 493 / 486, 977 / 1,074 and 60 / 60 respectively. Even
without speaker pacing the canvas gate imposes the browser cadence.
Immediate capacity gains cannot compensate for undelivered changes.

All eight transitions per input trial reached callbacks. Median delays
were 16.3 / 16.7 stock and 16.3 / 16.8 combined, p95 18.6 / 18.5 and
17.9 / 17.6. These short trials cannot rule out extra input lag when
the pulse blocks. Mixed sustained Worklet underflow deltas were 621 /
805 sample frames stock versus 848 / 1,045 combined. Callback gaps
reached 64.8 ms. No window reported dropped samples.

The eight 180-field audio probes reported 47 distinct shortage samples,
each with an empty ring and received equal to rendered at 44.1 kHz,
stretch off. Of 26 candidate reports only three arrived within 50 ms
after a measured rotation started. Six arrived within 50 ms of the
field start following a callback gap above 20 ms. The probe includes
startup and the reporting interval alone spans about 46 ms. This
correlation cannot assign individual underruns to a worker. Shorter
rotation and paced canvas access did not cure starvation. The experiment
keeps the original ring capacity, PCM and acknowledgment rules.

## Correctness and recovery

* All 1,274 candidate native library tests passed, including the page
  edge/reuse and historical palette tests. Formatting and Wasm Clippy
  with warnings denied passed. The [paired Wasm test](../experiments/issue-462/differential.txt)
  ran 128 fields per disc setup across 12 setups plus 46 fixture fields.
  It checks registers, timing, PCM, video boundaries, framebuffers,
  presentations, saved machines and restored continuity. Periodically it
  also compares the frozen reconstruction to a fresh live save.
* Chrome compared 13 guests × four filters × 16 fields, plus 13 × 24
  Clean fields with delayed completions. All 1,144 passed including
  reuse, byte-exact sources and Clean, the existing one-level CRT
  allowance and raw weave checks on mixed and parity. The
  [process-isolated shell runs](../experiments/issue-462/shell.csv)
  passed all 24 trials on Chromium 145.0.7632.6.
* [Lifecycle tests](../experiments/issue-462/boundaries.jsonl) matched
  full and half-size parity screenshots. Two occupied slots across
  reset delivered only sequences 2 and 3 afterward with zero pending.
  [Controls](../experiments/issue-462/controls.txt) covered mobile UI,
  touch, gamepads, visibility, fullscreen, wake lock and transport.
  Disconnect hit the deliberate watchdog and duplicate transfer failed
  immediately. Both preserved all 32,768 backup bytes and stopped at
  matching credit and callback prefixes.
* [Undrained failures](../experiments/issue-462/recovery.jsonl) destroyed
  the device, encoded an invalid clear or unconfigured the context on
  parity and RGB888 at sequences 30, 31 and 32. All 18 trials recovered
  two fields, including across the rotation at 31. Restore took 3.5–10.3
  ms and replay through presentation 1.8–29.2 ms. No pre-fault drain
  or dependent fault.
  [Held loss](../experiments/issue-462/held-loss.jsonl) destroyed the
  device during reuse and awaited the actual lost signal.
  [Near-limit invalid encoding](../experiments/issue-462/near.jsonl)
  moved only the rotation threshold to 90% of 8 MiB, keeping the hard
  limit. Replaying 19 chunks took 44.3 ms at 35. Field 36 used the new
  base. Neither the worst possible chunk nor every interleaving is proven.
* [Loss with a filter change](../experiments/issue-462/view-loss.jsonl)
  held completion for 65 ms after device loss at sequence 30. The page
  changed Clean to S-video while the field was outstanding. The original
  worker stopped with `lost destroyed`. The fixed worker received the view
  during the delay, recovered sequences 30 and 31 in order and continued
  in software. All 166 callbacks returned one credit each, with two slots
  occupied at peak and none pending at pause.
* The original recovery probe compared four images starting at injection.
  The [revised probe](../experiments/issue-462/recovery.mjs) compares
  SHA-256 hashes of the raw canvas after every software callback from
  the first recovered field through sequence 143 against a paired
  software run. All 2,370 comparisons passed, including all 64 measured
  fields (sequences 80–143) in each of the 21 trials. Draw and fallback
  counters independently check software execution. The filter-change
  probe also checks CRT activity. Its hashes cover the raw image before
  filtering.
* [Delayed PCM fault saves](../experiments/issue-462/fault-saves.jsonl)
  injected at 24 and delayed the following audio callback 24 ms. All
  six parity and RGB888 cases matched software through save, debugger
  step, restore and resume, including PCM, backup RAM, board and renderer
  state, preview and screenshots.

## Reproduction

The [raw archive](../experiments/issue-462/windows.jsonl.gz) contains
459 windows and 27,728 measured fields. The [reducer](../experiments/issue-462/results.py)
checks activation, served hashes, FIFO work, counters, reverse order,
readbacks, recovery and the matrix. Blank metrics are unavailable.
`phases` columns are packet availability relative to the page origin,
opportunity wait, total rotation, resolve, serialize, seal, page update
(all ms), metadata length, retained row charge, compared, copied,
plane capacity, pooled bytes, chunk count, linear bytes and front clears.
`cost` in fault records gives sequence, rotation flag, chunk count, pooled
bytes, restore and replay ms. Each `samples` entry contains sequence,
guest field and raw RGBA digest. The `range` end is exclusive. Callback
and credit totals include fields completed while pausing. Other raw
columns follow #460.

```sh
e=experiments/issue-462
python3 "$e/results.py" --archive --complete
cmp target/results462.csv "$e/results.csv"
cmp target/presentation462.csv "$e/presentation.csv"
```

For a fresh run use the [prerequisites](setup.md), Chrome and Playwright
shell with a fresh target/445. Run from the repository root. The
benchmark server omits nonessential assets including the service worker,
producing expected HTTP 404 messages. Review any manifest drift before
comparing new measurements.

```sh
npm ci --ignore-scripts
cargo install --offline --locked --root target/cli wasm-bindgen-cli --version 0.2.129
export PATH="$PWD/target/cli/bin:$(dirname "$(rustup which --toolchain 1.100.0 rustc)"):$PATH"
e=experiments/issue-462
sh "$e/build.sh"
sh "$e/manifest.sh" >target/build462.sha256
diff "$e/SHA256SUMS" target/build462.sha256
(cd target/445/exp && cargo fmt --check && cargo test --locked --lib &&
 cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings)
node "$e/probe.mjs" differential
node "$e/mirror.mjs" >target/mirror.json
sh "$e/faults.sh"
sh "$e/sweep.sh" verify overlap ablate warm trace clean paced split timed inputs
sh "$e/sweep.sh" profile capacity slow ui states bare stream screens pal pcm light delayed held
sh "$e/sweep.sh" prior sustain audio cost throughput
WARM=80 FIELDS=48 node "$e/probe.mjs" shell >target/shell.csv
sh "$e/sweep.sh" solo isolated
python3 "$e/results.py" --complete
```

These are local results. Hosted CI, review and merge are outside this
checkpoint. No claim of physical-device readiness or umbrella completion.
