# Reproducing the SH-2 synchronization comparison

Related to [#413](https://github.com/takahirox/saturn-rust/issues/413).
See the [evaluation](../../docs/hybrid-synchronization.md) for the design,
results and limitations. This directory is outside the player build. Use
the [repository toolchain](../../docs/setup.md) with the exact bindgen
and Binaryen versions. Run at the repository root with the production
tree at d4a8996, this experiment directory present and a fresh target
directory. Fetch the two experiment commits if absent with
`git fetch origin refs/pull/414/head refs/pull/415/head`. The hybrid patch
has zero context to keep embedded diff whitespace out of the repository. Apply only to the indicated source in a scratch tree.

```sh
export PATH="$(rustup run stable rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
export BROWSER_CHANNEL=chrome
npm ci --ignore-scripts
for tree in lab opt look; do
  mkdir -p target/$tree
  git archive d4a8996facada3b8ef334ad263c76330f93449cd | tar -xf - -C target/$tree
done
git archive 9714af75dca04764f1528be5141226f9a97cda44 experiments/lookahead | tar -xf - -C target
git archive d8e4ce872a22197ed473ab714cd84c1e3d697139 experiments/issue-412 | tar -xf - -C target
git apply --check --unidiff-zero experiments/hybrid/prototype.patch
git apply --directory=target/lab --unidiff-zero experiments/hybrid/prototype.patch
python3 experiments/hybrid/guests.py target/guests
git apply --directory=target/opt target/experiments/issue-412/prototype.patch
(cd target/look && python3 ../experiments/lookahead/install.py && cargo fmt && sh scripts/build-web.sh)
(cd target/opt && sh scripts/build-web.sh)
sh scripts/build-web.sh
cp -R web target/base
(cd target/lab && cargo fmt --check && sh scripts/build-web.sh)
(cd target/lab && cargo test --locked --release --lib hybrid_differential -- --ignored --nocapture)
(cd target/lab && cargo clippy --locked --all-targets -- -D warnings)
(cd target/lab && cargo clippy --locked --target wasm32-unknown-unknown --features sound-worker -- -D warnings)
node experiments/hybrid/probe.mjs >target/check.jsonl
node experiments/hybrid/probe.mjs bench >target/bench.jsonl
python3 experiments/hybrid/player.py
python3 experiments/hybrid/results.py >target/results.csv
shasum -a 256 -c experiments/hybrid/SHA256SUMS
```

Run the performance commands serially with no other validation in flight.
The checksum list identifies this run. Compiler version and path differences
can affect binary digests. For the separate repository checks use
`cargo fmt --check`, `cargo build --locked`, `cargo test --locked`,
`sh scripts/check-fixtures.sh` and the native and Wasm Clippy commands
in [setup](../../docs/setup.md). Run `npm run test:browser` with the pinned
Chromium installed and `BROWSER_CHANNEL` unset. The CI Node checks use
`node --test scripts/ci-runner.test.mjs scripts/playback-pacing.test.mjs scripts/playback-audio.test.mjs scripts/sh2-regions.test.mjs`.

Keep the generated JSON local. Compare the per-trial CSV to
[the archived measurements](results.csv). CPU scheduling and browser startup
vary. Check the presence of all rows and the correctness assertions before
interpreting timings. Both servers bind only to loopback, with COOP/COEP
on every asset. Playwright supplies the generated guest bytes locally.
The browser harness inserts the helper at Worker initialization in the
served copy only. There is no switch in the shipping player.

## Reading the CSV

One row per trial in execution order within each scenario. The policies
are 0 main, 1 conservative projection, 2 optimistic projection, 3 hybrid,
4 short hybrid, 5 #412 optimistic batches, 6 #408 fixed lookahead and
7 #408 adaptive lookahead. Run all scenarios in a fresh target directory
to avoid stale JSON from earlier comparisons.
Blank cells are inapplicable or unmeasured. Times are milliseconds.
Rates are fields per second. Policy counters cover only the measured window.
The start and end columns give actual field, reference clock and cumulative
master and slave instruction counts. The reducer checks both boundaries,
order, and settled player snapshots against main for each scenario.
`dma-active` starts at reset. Its IRQ columns count exceptions during the
first field. The harness also requires zero initial mailboxes and the full
independent DMAC records on both CPUs at the end.

- `warm` and `fields` count warm-up and measured fields. `gap` gives
  inter-presentation quantiles, `lat` the time from starting the board
  field to return from the draw callback. `stalls` counts gaps over
  33.4 ms. Quantiles are nearest ranks within each trial.
- `firstMs` measures navigation through first draw. `wasmBytes` sums
  last sampled linear memory sizes of playback, renderer, Sound and
  the helper (initial for the projection, peak reported by #412 and last
  reported by #408, unavailable for those peers without replies).
  This excludes shared mailboxes (8 KiB projection, 64 KiB #412,
  16 KiB #408), JS heaps, browser and GPU memory.
  `helperMs` includes nested Worker creation and module initialization.
- `pcm` counts stereo sample frames delivered including the settled tail
  for uncapped runs, and Worklet-reported arrivals for paced runs.
  Rendered frames, underflow and drops are deltas of Worklet statistics.
  The three busy fractions sample outer Wasm calls every 200 ms.
  Handoffs and replays are cumulative Sound counters at inspection.
  `jit` is the cumulative generated SH-2 instruction counter.
- `serial`, `conservative`, `optimistic` count scheduler visits including
  resumes. `switches` counts changes from the previous mode. `issued`
  counts forecast rows including branches and predicted loads.
  `matched` counts rows passing the input guard, `applied` counts only
  scalar executions reused on the board. `unused` is the unconsumed
  suffix, `rolledBack` its subset on conflicting jobs, `conflicts` the
  number of such jobs and `empty` jobs yielding no scalar reuse.
- `policyMs` times admission and feedback, including transitions.
  `collectMs` covers the result call including waits and copying back to
  Rust. `slow` counts collections over 50 microseconds and `failures`
  counts retired mailboxes. `jobs` counts publications, `early` replies
  ready on entry to collection, `bytes` actual request and reply payload,
  `compute` the helper Wasm call, `wait` the result wait including phase
  checks, `publish` mailbox publication and `roundTrip` publication to
  collection including master work. `earlyCompute` counts helper time
  on early replies only. Intervals overlap. Do not sum them or interpret
  the timers as CPU time. The main and helper measure durations locally.

For the external policies, `jobs` counts dispatched batches, `commits`
counts accepted slices and `slaveWork` counts slave instructions committed
through them. #412 also reports the lean subset of commits, validation
conflicts and discarded slave clocks. `bytes` sums both payload directions.
`publish` and `collectMs` use the source experiments' send and receive
timers (#408 includes serialization on send). #408 also measures peer
computation, planning time (`planMs`) and safe plans below the
admission threshold (`tooShort`). Different units of work and timer
boundaries limit comparisons between protocols. A zero commit count
can reflect a decision to stay local or failed validation. Transport failures invalidate a trial.
