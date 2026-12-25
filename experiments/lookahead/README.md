# Reproducing Issue #408

This is an isolated experiment for [the lookahead report](../../docs/sh2-lookahead.md).
Use a fresh checkout with an empty target directory and the
[project build prerequisites](../../docs/setup.md). The generator for the
existing DMAC fixture needs Python 3.12 or newer. These commands expect
Chrome and the Rust toolchain on PATH. Run at the repository root.

```sh
npm ci --ignore-scripts
sh experiments/lookahead/prepare.sh
export BROWSER_CHANNEL=chrome
(
  cd target/B
  cargo fmt --check
  cargo clippy --locked --all-targets -- -D warnings
  cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings
  cargo test --locked --lib
  cargo test --locked --test dmac_bus --test dual_sh2 --test fast_playback --test slave_raster --test sh2_reset_bus
  for group in dmacBus slaveRaster sh2ResetBus; do
    node scripts/browser-suite.mjs --group="$group" || exit 1
  done
)
python3 experiments/lookahead/run.py verify
node experiments/lookahead/compare.mjs --jit > target/results/jit.jsonl
python3 experiments/lookahead/run.py native
python3 experiments/lookahead/run.py wasm
python3 experiments/lookahead/run.py player
node experiments/lookahead/compare.mjs --wasm > target/results/repeat.jsonl
```

The archive operation requires the recorded main commit locally.
`prepare.sh` materializes three copies under target. Only the lab copy
gets the diagnostic slice counters. The baseline gets a native example
driver, with the production library and web build unchanged. The B copy
gets the same driver with mode selection and counters, the Rust experiment
and test hooks. `player.py` instruments a temporary copy of the existing
benchmark server. It serves the extra modules only to B. The Wasm comparison
serves the same link and peer from a dedicated Worker with no player pacing.
Both servers bind to loopback and use cross-origin isolation. No generated
guest, Wasm package or production runtime edit belongs in the report commit.

## Reading the evidence

Each line in target/results is one trial in execution order. Modes 0, 1
and 2 mean main, fixed and adaptive. Native runs use one guest per process.
Wasm uses one new module Worker per sample. Player uses a fresh browser per
sample. The driver stops on a differential mismatch, a failed activation
expectation or a failed player assertion. Use `node experiments/lookahead/compare.mjs --trial`
for a quick timed-tier transport check. A timed mixed guest and a lean
mixed guest after tier handover have different admission behavior.
The archived JSONL retains repetitions. Times in ms, memory in bytes,
audio counts in stereo frames, busy fractions per Worker. The latter come
from the player's periodic reports, so intervals can straddle the edges.

- Native checks are final reference clocks, master and slave instruction
  counts and SHA-256 over per-field little-endian PCM, RGBA and final state.
- Wasm checks begin with final state SHA-256, clocks, CPU instruction counts,
  generated and dropped audio. The two DMA guests append their IRQ mailbox
  counts. Verification appends restored-and-advanced state, cold reset plus
  one field and all collected PCM/RGBA digests. JIT counters come from
  `region_stats`. Wasm startup counters cover the warm-up only.
- In the player, look contains counters sampled at field 132 with the
  measurement counters cleared at field 72. CPU counts, clocks, Sound
  handoffs/returns/replays, replies and region stats are cumulative.
  The player finishes the last field and settles Sound at Pause before
  recording generated and dropped frames. The settled digest covers both
  SH-2 register arrays and counts, master special registers, slave PC,
  sound PC, instructions and registers, and those two audio counts.
  The legacy projection job count in sound does not count remote playback.
  Player startup covers navigation to ready with input loaded and click
  to first presentation separately. Memory covers sampled Wasm linear
  memories and the peer separately. It excludes browser and GPU allocations.
- For the diagnostic profile, the first twelve columns are slices, slave
  enabled, master and slave instructions, direct-tier external accesses,
  stores, busy bus, DMA/DSP, IRQ request or NMI, pending reset vector,
  short idle-head sample and paired instruction upper estimate. The final
  ten are run counts in powers-of-two slice bins starting at 1 and ending
  at 512 or more. The native lab writes alternating count and timing lines
  to target/profile.txt. Only the count lines are used.

The `stats` arrays (player `look.counts`) contain the following values.

| Index | Value |
| --- | --- |
| 0–3 | Original slice starts, successful sends, published slice pairs, published slave instructions |
| 4–8 | ns in planning, serialization and send, local job, wait including result copy, decode |
| 9–11 | Payload bytes both directions, transport failures, safe but too short |
| 12 | Reserved |
| 13–18 | Proven candidate lengths 1 through 6 before cost filtering, sampled only on a new plan |
| 19–22 | Slave work ns, positive intersection ns, slave finished before local end count, positive intersections |
| 23 | Lean slice starts |

The intersection uses the coordinator and consumer's measured execution
intervals. Chrome uses time origin plus performance.now across Workers.
Sub-tick intervals can round to zero. This is evidence of concurrent jobs,
not a hardware utilization counter. Timing the calls itself has a cost.
