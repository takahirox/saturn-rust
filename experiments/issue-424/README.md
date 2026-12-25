# Reproduce #424

Use a disposable checkout of 4306fc338a8ac1a0f6f7decf3b982677d777b813
with this directory copied into it. Follow [setup](../../docs/setup.md).
Use stable Rust 1.100.1, wasm-bindgen 0.2.129 and Binaryen 127. These
commands use one checkout sequentially to keep the packages distinct.
The serial profile uses a separate directory so the logging hooks can
never enter the timed builds. All new guest source is MIT. The existing
fixture licenses apply to the original guests.

```sh
set -eu
export PATH="$(rustup run stable rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
export BROWSER_CHANNEL=chrome
e=experiments/issue-424
npm ci --ignore-scripts
sh scripts/check-fixtures.sh
python3 experiments/sh2-workers/make-guests.py target/guests
python3 "$e/guests.py" target/guests
mkdir -p target/profile target/results
git archive HEAD | tar -xf - -C target/profile
(cd target/profile && python3 ../../"$e/profile.py" &&
 cargo build --locked --profile test --example profile)
python3 "$e/analyze.py" target/profile/target/debug/examples/profile target/guests > target/profile.csv

sh scripts/build-web.sh
cp -R web target/base
git apply experiments/issue-412/prototype.patch
sh scripts/build-web.sh
cp -R web target/frozen
git apply "$e/communication.patch"
cargo fmt --check
cargo test --locked --lib fast::optimistic
cargo run --locked --profile test --example optimistic -- target/guests > target/native.txt
cargo clippy --locked --lib --tests --example optimistic --features sound-worker -- -D warnings
cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings
sh scripts/build-web.sh
node "$e/verify.mjs" target/base web target/guests target/frozen > target/oracle.jsonl
node "$e/verify.mjs" target/base web target/guests target/frozen --plain > target/plain.jsonl
node "$e/verify.mjs" target/base web target/guests target/frozen --capacity > target/capacity.jsonl
node "$e/verify.mjs" target/base web target/guests target/frozen --boundaries > target/boundaries.jsonl
sh "$e/player.sh" target/base target/frozen target/results
sh "$e/player.sh" target/base target/frozen target/results jit-dual/jit producer/clean
python3 "$e/summarize.py" target/results > target/player.csv
```

For the compatible comparison, copy each web directory and copy
`pkg/saturn_rust_compatible_bg.wasm` over `pkg/saturn_rust_bg.wasm` in
each copy. Repeat the oracle and capacity commands with those directories.
Use `ONLY=shared-poll` then `ONLY=cpu-dual,mixed-dual,stride,random,producer`
for the two capacity invocations. During the actual compatible run the three
first-stage builds used their single-variant bindings with sh2-regions.mjs
appended. The optimized Wasm hashes matched the fallback files in the final
packages. Stock checks use a clean tree, before applying either patch.

The [report](../../docs/sh2-value-communication.md) gives the interpretation.
Use ONLY=stride,random to select capacity guests. Additional player arguments
select guest/filter pairs. Each launch uses a fresh owner. In capacity rows,
transport is ready replies, blocking receives and Worker execution in µs.
Heap and peer are linear memory bytes. Times for fields are milliseconds.
The 16-field p95 and p99 are both the maximum. State and output hashes
cover the final state and ordered framebuffer/audio arrays respectively.

Use `--boundaries` for the sustained instruction-cache, DMA and IRQ
comparison. It runs A C B B C A twice per guest, with six warm-up and
16 measured fields per fresh owner. `master` and `slave` count instructions
retired during measurement. `events` is the R11 delta on the master for
checked DMA transfers and on the slave for checked opcode replacements
or VBlank entries. The driver requires progress and equal work across
arms, plus Worker commits and measured fallback on C and B. The original
`--capacity` rows for cache, dmac-bus and interrupt-entry cover the period
after the short fixtures have finished.

The native lines give guest, lean flag, mode, serial and candidate advance
times in µs and six-field counter sums (including summed per-field peaks).
Modes 1–5 are P, F, B, N and the forced wrong guess. Counter arrays in
native, oracle and capacity results follow the player CSV from slices
through stale. The first 26 retain [#412](../../docs/optimistic-sh2.md)
semantics. Counters 26–39 are head predictions tested, correct values,
changed predictions committed, forwards committed, changed forwards
committed, offers, owner offer time, Worker acquisition time for returned
head observations, committed prefix instructions before forwarded loads,
validation time, discarded complete instructions, suffix clocks discarded
on incorrect predictions, verified prediction commits and result-tag
mismatches. Times ending in Ns are nanoseconds. A stale word drops the
slice in the Worker before result validation. Early counts replies whose
Worker saw an empty slot on demand. Neither early nor prefix alone
measures CPU time saved.
