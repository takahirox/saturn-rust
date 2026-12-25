# Replaying #426

Use a disposable checkout at `4306fc338a8ac1a0f6f7decf3b982677d777b813`
with this directory copied in. Follow [setup](../../docs/setup.md), including
the Wasm target, Binaryen 127, wasm-bindgen 0.2.129, Chrome and Node.
Use a fresh target directory. The four production builds below can also be
made in separate clean copies. Freeze the entire web output each time.
The test-only fault switches and unit tests do not enter the player.

```sh
set -eu
export PATH="$(rustup run 1.100.0 rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
export BROWSER_CHANNEL=chrome
exp=experiments/issue-426
old=experiments/issue-412
npm ci --ignore-scripts
sh scripts/check-fixtures.sh
python3 experiments/sh2-workers/make-guests.py target/guests
python3 "$exp/guests.py" target/guests
sh scripts/build-web.sh
cp -R web target/a

git apply "$exp/poll.patch"
cargo fmt --check
GUESTS=target/guests cargo test --locked --lib fast::poll_tests -- --include-ignored --nocapture
cargo clippy --locked --lib --tests --features sound-worker -- -D warnings
cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings
sh scripts/build-web.sh
cp -R web target/b
git apply -R "$exp/poll.patch"

git apply "$old/prototype.patch"
cargo test --locked --lib fast::optimistic
cargo run --locked --profile test --example optimistic -- target/guests
sh scripts/build-web.sh
cp -R web target/c
git apply "$exp/poll.patch"
git apply "$exp/test-counters.patch"
cargo test --locked --lib fast::optimistic
git apply -R "$exp/test-counters.patch"
cargo run --locked --profile test --example optimistic -- target/guests
sh scripts/build-web.sh
cp -R web target/d
git apply "$exp/player.patch"
node "$old/verify.mjs" target/a target/d target/guests >target/oracle.jsonl
```

Each capacity line records a fresh Worker. The timer includes all 32 fields,
pixel and PCM retrieval, and excludes the final hashes. The harness checks
equality with the first arm for that guest. The arrays have the following
order.

* `retirement` gives master and slave instructions, peripheral clocks, R11
  on master and slave, R12 on both and region-compiled instructions. R11 and
  R12 mean reads and turns only for the handshake guests. Register differences
  are signed host subtractions, so a wrapping register may give a negative delta.
* `poll` gives rejected first opcodes, successful batch calls, complete loop
  iterations applied, instructions, main clocks, loads, known PC with no
  batch, and other eligible heads without a batch. These last two include
  cases with too little slice remaining, changed inputs and unsuccessful
  learning. Empty arrays mean the module lacks the corresponding export.
* `worker` follows the #412 counter order, the 26 CSV columns starting at
  `slices`. Time columns ending in Ns are nanoseconds. Peak reply size is a
  high water mark. The array is zero on non-isolated fallback.
* `ms` gives nearest-rank p50/p95/p99 per field. `bytes` is owner Wasm
  linear memory. The player CSV also includes reported Worker memories
  and the #412 mailbox when connected.

The player driver retains the #412 audio, startup and presentation checks.
Use the CSV with the [report](../../docs/shared-wram-polling.md). Each
launch gets its own browser. Run each comparison sequentially and retain
individual trials. No controller input is needed.

```sh
node "$exp/capacity.mjs" shared-poll cpu-dual cpu-single mixed-dual dual-poll \
  reads writers producer consumer alias short cached work timeout \
  shared-poll/timed sh7604 dual-sh2 slave-raster jit-dual >target/capacity.jsonl
ARMS=abcd RESUME=1 node "$exp/capacity.mjs" cached shared-poll work alias short timeout >target/resume.jsonl
ARMS=abcd PLAIN=1 node "$exp/capacity.mjs" shared-poll cpu-dual >target/fallback.jsonl
LABELS="a1 b1 b2 a2" sh "$exp/player.sh" shared-poll/free shared-poll/clean shared-poll/crt \
  cpu-dual/free mixed-dual/clean mixed-dual/crt cpu-single/free shared-poll/timed
LABELS="c1 d1 d2 c2" sh "$exp/player.sh" shared-poll/free shared-poll/clean shared-poll/crt \
  cpu-dual/free mixed-dual/clean mixed-dual/crt cpu-single/free shared-poll/timed
python3 "$exp/player.py" target/player >target/player.csv
```

`RESUME` adds a restore after field one and an exact step before field three.
It checks retirement, SR, pixels and PCM, prints **all** save differences
and records the per-field hashes. The expected failure in this experiment
is the cached loop upon reentering lean execution. The native diagnostic
prints private CPU difference masks for unequal saves.

The #412 native speculation tests compare the entire test machine, including
instrumentation absent from release builds. On D the serial fast path
increments `poll_repeats` and reduces `direct` when the Worker predicts
the same loop literally. Reproduce the initial two assertion failures on D
with the unmodified tests. Apply `test-counters.patch` for that test run
only and repeat. It excludes just those two test-only counters from
serialization. The guest instruction and access counters remain checked.
On B apply `pipeline.patch` separately and repeat the native polling suite
to test the pipeline diagnosis with strict equality.

For the extra native conflict timer use a fresh D copy. This reassigns
the peak reply slot (23) to wall nanoseconds around `Window::conflict`
including timer overhead. It is separate from all player measurements.

```sh
# BSD sed on the measurement host
sed -i '' -e '/self.stats\[23\] =/d' \
  -e 's/if let Some(reason) = self.conflict(m, end) {/let start = port::ns(); let conflict = self.conflict(m, end); self.stats[23] += port::ns() - start; if let Some(reason) = conflict {/' \
  src/fast/optimistic.rs
cargo run --locked --profile test --example optimistic -- target/guests
```

The additional upper-case runs froze the optimized compatible package
during each build, after the first wasm-opt and before the tail-call
selector. Copy the compatible `web/pkg` into `target/compatible/A/pkg`
(and B, C, D respectively), duplicate the Wasm as
`saturn_rust_compatible_bg.wasm` and append `scripts/sh2-regions.mjs`
to the single-variant JS glue. Use a separate directory for upper-case
arms on case-insensitive filesystems.

```sh
ROOT=target/compatible ARMS=ABBA PLAIN=1 node "$exp/capacity.mjs" shared-poll cpu-dual timeout cached
ROOT=target/compatible ARMS=CDDC node "$exp/capacity.mjs" shared-poll cpu-dual timeout cached
node "$old/verify.mjs" target/compatible/A target/compatible/D target/guests
mkdir -p target/early
for label in A1 B1 B2 A2; do
  node scripts/benchmark-player.mjs --web web --pkg "target/compatible/${label%?}/pkg" \
    --label "$label" --bios target/guests/shared-poll.bin --warmup 12 --fields 32 \
    --runs 1 --unpaced >"target/early/shared-poll-free-$label.json"
done
python3 "$exp/player.py" target/early
```

To repeat the longer regression checks after the short windows, run

```sh
OUT=target/long-player FIELDS=128 sh "$exp/player.sh" mixed-dual/crt shared-poll/free
python3 "$exp/player.py" target/long-player
ARMS=baabdccd node "$exp/capacity.mjs" cpu-dual producer consumer
```

The focused hardware checks used on B are

```sh
cargo test --locked --lib
cargo test --locked --test dual_sh2 --test dmac_bus --test sh2_bus_pipeline --test sh2_reset_bus --test sh2_timing
for group in sh2BusPipeline dmacBus interruptEntry slaveRaster sh2ResetBus; do
  npm run test:browser -- --group=$group
done
```
