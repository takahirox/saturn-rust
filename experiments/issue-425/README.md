# Reproducing the retention experiment

Use a fresh checkout of `4306fc338a8ac1a0f6f7decf3b982677d777b813` with
this directory copied in, or the report revision with the same runtime.
Follow [setup](../../docs/setup.md) for Rust, wasm32-unknown-unknown,
wasm-bindgen 0.2.129, Binaryen 127 and Chrome. Use an empty target directory.
The original MIT guest generators and fixtures are already in the tree.

```sh
set -e
export PATH="$(rustup run stable rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
export BROWSER_CHANNEL=chrome
exp=experiments/issue-425
old=experiments/issue-412
npm ci --ignore-scripts
sh scripts/check-fixtures.sh
sh scripts/build-web.sh
cp -R web target/base
python3 experiments/sh2-workers/make-guests.py target/guests
python3 "$old/guests.py" target/guests
for arm in frozen lab; do
    mkdir -p "target/$arm"
    git archive HEAD | tar -x -C "target/$arm"
    git apply --directory="target/$arm" "$old/prototype.patch"
done
git apply --directory=target/lab "$exp/retention.patch"
for arm in frozen lab; do
    (cd "target/$arm" && sh scripts/build-web.sh)
    (cd "target/$arm" && cargo run --locked --profile test --example optimistic -- ../guests) >"target/$arm.txt"
done
(
    cd target/lab
    cargo fmt --check
    cargo test --locked --lib optimistic -- --nocapture
    cargo clippy --locked --lib --tests --example optimistic --features sound-worker -- -D warnings
    cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings
    node "$old/verify.mjs" ../base web ../guests
    node "$old/verify.mjs" ../base web ../guests --plain
    node "$old/verify.mjs" ../base web ../guests --capacity
    PLAIN=1 node scripts/benchmark-player.mjs --web web --label Bplain \
        --bios ../guests/mixed-dual.bin --runs 1 --fields 32 --warmup 12 --display-filter clean
)
(
    cd target/frozen
    node "$old/verify.mjs" ../base web ../guests
    node "$old/verify.mjs" ../base web ../guests --capacity
)
python3 "$exp/measure.py"
python3 "$exp/measure.py" --csv >target/player.csv
python3 "$exp/cost.py"
```

The driver takes optional guest/mode pairs such as `mixed-dual/crt`.
It resumes completed trials in `target/trials`. Use a fresh directory for
a new comparison. Each JSON is a fresh launch. The CSV and
`target/hashes.json` retain per-run measurements and the common file hashes.
A is main, B is #412, C is #425. The patched harness uses its B switch in
both experimental directories to attach that directory's owner and Worker.
For compatible Wasm, copy the base and lab packages into separate directories,
replace each copy's `pkg/saturn_rust_bg.wasm` with its own
`pkg/saturn_rust_compatible_bg.wasm`, and pass those paths to verify.mjs. Use no flags for the oracle and
`--capacity --shared-poll` for the handshake replay. The archived
`plain-player.json` keeps the measurement window and final counters.
In the inherited oracle and capacity files B always means the arm under
test (frozen in files ending in 412, candidate otherwise).

The separate [cost probe](cost.rs) runs after the comparisons.
Its [driver](cost.py) temporarily inserts a native test into each disposable
tree and restores the source on exit. It times a warmed checkpoint,
one reply clone, encoding and decoding in isolation with 100 warm-ups
and 2,000 iterations. The cancellation sample withholds the actual
response for 10 ms on another thread and times only the owner's discard
call, excluding join and cleanup. Values are nanoseconds and bytes.
The compact format has a 32-byte receipt and a non-blocking cleanup
operation. The driver inserts that operation only for C.

## Reading the records

- The native example prints guest, lean selection, serial and experimental
  microseconds over six fields, then counters. Each field resets counters.
  The vector follows the CSV columns from `slices` through `lean` for #412
  and through `applyNs` for #425. Native peak entries sum the six field peaks.
- Player gap and submission percentiles are milliseconds. Over33ms counts
  gaps above 33.4 ms. Ready and first measure boot to Play and Play to
  first draw. Audio counters are deltas. Busy fractions sample calls into
  Wasm. Linear memory totals include the reported main, Sound and Video
  heaps and the experimental Worker peak plus mailbox where present.
  They exclude JS heaps, GPU, stacks and process overhead.
- Presentation windows count exactly the given fields. Producer counters
  run from a Worker snapshot after warm-up through pause and include
  queued work. `produced` and `slaveRetired` give actual denominators.
  Sound jobs and peak reply size are cumulative through pause. Empty
  cells mark unavailable or inapplicable measurements.
- `slices` counts starts including retries. `commits` and `lean` count
  accepted turns and their lean subset. `rollback` counts failed turns,
  classified by DMA, bus, cache, writes, IRQ, state or unsupported.
  Failure retires the port and can also result in an empty turn.
  Inactive, cooldown and quarantine count serial starts. Reuse counts
  accepted records already buffered or in flight at a previous return,
  once per record. Clocks are slave issue-time deltas in the main clock
  domain. Each scheduled interval is 256 reference clocks. Instruction
  overrun and clock ratios can make the two counts differ.
- `inputBytes` and `logBytes` count request and reply payloads crossing
  the Rust owner boundary. Their sum divided by useful committed slave
  instructions gives bytesPerInstruction. `predicted` counts decoded
  records. Discarded clocks include completed obsolete batches once
  collected, separately shown as obsoleteClocks. A pending tail at the
  measurement cutoff can cross windows. No estimate for unfinished
  instructions is added.
- Checkpoint includes request encoding. Publish measures sending. Receive
  includes wait and binding copies. Separate JS wait and owner payload
  copy times overlap those totals. WorkerUs includes the nested Wasm call,
  request copy, encoding and any injected delay. RequestDecodeNs and
  encodeNs are Worker subsets. DecodeNs, validationNs (preflight),
  applyNs (bus publication), discardNs (local invalidation and drain of
  ready records) and replayNs (serial rejected turn) are owner times.
  Timing is instrumented and subject to browser clock resolution.
