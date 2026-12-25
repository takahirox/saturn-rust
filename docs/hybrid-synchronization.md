# Bounded SH-2 synchronization experiment (#413)

**Reject this prototype.** It avoided almost all bad predictions on
alternating workloads but could not recover the cost of synchronizing
every productive slice. Even with no rollback, the independent dual
guest ran at about half the throughput of main. In the paced player the
mixed guest missed both video and unity-rate audio deadlines. No runtime
code or deployment change is proposed.

## What was evaluated

The question was whether enough independent slave work survives Saturn's
ordering constraints to pay for a second CPU Worker. The
[experiment](../experiments/hybrid/README.md) runs outside the production
build. It extends the idea behind [#281](sh2-worker-experiment.md) to the
current direct tiers with a persistent helper, a load predictor, guarded
commit, and a controller. The [patch](../experiments/hybrid/prototype.patch)
contains the Rust changes. No external emulator code, firmware or disc is
needed. Scope is the existing relaxed scheduler. Exact execution stays the
hardware reference.

[Piccione et al.](https://philipp-andelfinger.net/pdfs/piccione2023hybrid.pdf)
motivated using different synchronization strategies where coupling varies.
Here a single board selects by time interval. A bounded variant of the
[Time Warp](https://doi.org/10.1145/3916.3988) rollback idea needs
only one unpublished suffix. The dependence question from
[DDA-PDES](https://www.informs-sim.org/wsc25papers/con269.pdf) is which
instructions have exclusively private inputs. As in the
[temporal decoupling discussion](https://publications.rwth-aachen.de/record/1003220/files/1003220.pdf),
the synchronization interval matters. Widening the board's existing
interval would change guest timing and invalidate the comparison.

At the frozen revision #408, #410, #411 and #412 were open with no fixed
SH-2 synchronization implementation in main. The two fixed controls use
the same code and mailbox as the adaptive run. They isolate the conservative
and optimistic alternatives for this dependence domain. No conclusion
about every possible implementation of those issues follows.

- **Main** runs the unmodified package. In the experimental package a
  serial decision publishes nothing. The master can still use generated
  code. The existing tier selection, lookahead in Sound (#388/#390), video
  journal and device ownership remain in force.
- **Conservative** (#408/#411) proves a private functional prefix as it
  executes. Starting from copied registers, SR, delayed target, PC and a
  256-byte immutable ROM window, the helper can evaluate scalar operations
  and follow BRA, BT and BF. The first data access, unsupported instruction,
  invalid slot or exit from the image ends lookahead. It makes no
  assumption that the board will issue the entire prefix. Even a proven
  private result can be unnecessary at a deadline or interrupt.
- **Optimistic** (#412) can cross ordinary `MOV.L @Rm,Rn` by predicting
  the old destination value. The actual board performs the read in order
  and compares its value. On failure it keeps the real load, discards the
  remaining trace, and executes from the last committed state. Rollback
  never copies RAM or unwinds a device. Stores and unsupported operations
  end the prefix in both modes.
- **Hybrid** starts conservative. Three consecutive productive jobs promote
  it to the longer optimistic window. Fewer than 24 useful scalar results
  or two successive collections over 50 µs trigger 12 serial visits.
  A conflict triggers 32. The next probe starts conservative. The caps
  are 96 and 224 instructions. A sensitivity run uses 32 and 64 with
  an eight-result threshold. These are experimental choices. Single CPU,
  sleeping slave, no issue budget and PCs outside the BIOS or its
  cache-through alias do not launch work.

## Commit and recovery

At each existing 256-reference-clock slice or resume, publish at most one
request before running the master. Collect before any slave catch-up.
The helper uses Rust's register semantics in its own Wasm instance.
As in #410 the functional work is separate from timing. The live CPU
still issues each operation through its selected tier. At a scalar
retirement compare PC, fetched opcode, SR, Rn and Rm with the row's
inputs before substituting SR and Rn. Immediate logic and immediate
equality with implicit R0 are excluded. The supported ALU operations
have no other register inputs or outputs. Branches retire locally.
Fetch side effects, delay slots, clocks, IRQ checks, DMA holds, cache
state, idle skips and strobe catch-up therefore remain the owner's.
A guard miss abandons the suffix. Discard the trace also on slice exit,
Sound hold or fault. Policy history is skipped by serialization and
cleared on reset. Restored boards start serial unless the host attaches
a helper.

An isolated module Worker sleeps on one atomic phase word. Only the
mailbox is shared. The sender fills the request before publishing REQUEST,
the helper fills the response before DONE, and the collector copies the
result before releasing the slot. Recheck after wakes against a single
50 ms collection deadline. Timeout or invalid length retires the entire
mailbox. Missing isolation or startup failure leaves execution local.
The helper runs trusted build code. Input guards protect against stale
work. Arbitrary corruption of computed values is outside this model. No helper restarts
occur in a timed window.

## Controls and reproducibility

The worktree at `02b26baab8e4ca1ed86a503ec4b76c3452ed54de` had no file
differences from remote main `d4a8996facada3b8ef334ad263c76330f93449cd`
when checked on 2026-12-25. Both packages used `scripts/build-web.sh`,
Rust 1.100.1 (20ddd0171), wasm-bindgen 0.2.129 and Binaryen 127. This
compiler does not select the 1.100.0 branch profile. The packaged Wasm
variants and JS, guest ROMs, helper and patch have a
[SHA-256 manifest](../experiments/hybrid/SHA256SUMS). One experimental
binary serves all nonzero policies. A Clippy annotation added after
compilation preserves the measured two-byte ROM copy loop. Host was
arm64 macOS 27.2.1 (26B131), Apple M4 Max, 16 CPU cores and 64 GiB,
Node 26.12.1 and Playwright 1.58.2. No phone, thermal or power data.

[Reproduction commands and column definitions](../experiments/hybrid/README.md)
accompany the [individual trials](../experiments/hybrid/results.csv).
All runs use original MIT inputs. The existing dual guest starts the
slave by SMPC and both CPUs perform division. Mixed adds VDP2 bitmaps,
SCSP effects and a running 68K. The new phase guest alternates 2,048
private division iterations with 8,192 iterations consuming a changing
cache-through longword. The conflict guest stays in the latter regime.
The resident variant gives the master a cache-resident store/load loop
and leaves division on the slave. No clocks, frame counts or eligibility
rules for production tiers were changed.

## Correctness

- The native threaded test compared four fields in each of the lean
  and cache-model relaxed tiers on ten guests with and without assistance.
  Each field checked all serialized board bytes, framebuffer and PCM,
  including continuation through detached restore after field two.
- Browser Wasm checked the same ten inputs against the separately built
  main package in lean, cache-model relaxed and exact modes. It compared
  SHA-256 of complete saves, pixels and PCM, registers, instruction counts,
  interrupt/exception counts and reference clocks at corresponding cold,
  continued, restored and reset boundaries. Reset was compared to reset.
  Main itself can retain different state across boots. The independent
  exact DMAC oracle requires all 15 golden words on each CPU and eight
  exceptions on each. Exact mode issued no helper requests.
- The ten guests were cpu-single, cpu-dual, mixed-dual, phases, conflict,
  dual-poll (device polling with shared RAM traffic), dual-sh2 (capture
  handshakes and slave restart), cache, dmac-bus and slave-raster.
  In a separate four-field PlaybackClient run each fixed policy and the
  hybrid were checked against main with real video and Sound transports.
  This checks field clocks, frame hashes, CPU and Sound snapshots, PCM
  length and ordered sample hash. Packet boundaries alone differed in
  preliminary tests because delivery is asynchronous. The check settles
  Sound and includes the pending tail. Save and restore checks use the
  local device owners so all state can be compared at one boundary.
- In the lean dual guest the forced early control collected 1,738 of
  1,738 replies already complete. Delaying job 128 beyond the deadline
  caused one timeout after 27,257 reused results. A malformed length
  retired the mailbox once. Stale PCs caused 54 conflicts, 5,184
  discarded rows and no applied results. An unavailable helper submitted
  zero jobs. All these first-field observations came from runs checked
  through restore and reset. On the first lean phase field the controller
  switched 163 times, reused 152,950 ALU results and discarded 666 rows
  on three conflicts.

### Repository checks

The unchanged production tree passed `cargo fmt --check`,
`cargo build --locked`, `sh scripts/check-fixtures.sh`, the web build and
native all-targets and Wasm Clippy with warnings denied. Both Clippy
checks also passed in the isolated tree (Wasm with `sound-worker`).
The original `cargo test --locked` failed at
[the pending RESDISA assertion](../tests/smpc_transactions.rs#L64).
Rerunning that target and all remaining targets with `--no-fail-fast`
reproduced that one failure, as did running the test alone with one
test thread. All 1,247 library tests and the other 112
integration targets passed. The failing test uses exact single steps
and requires busy with fewer than 807 clocks remaining. This was the
unpatched source, before any experiment code could execute. Its cause
remains unresolved. No test or timing rule was changed.

System Chrome timed out entering fullscreen in the UI and CRT browser
groups. The pinned Playwright Chromium 145.0.7632.6 headless shell passed
both shards of `npm run test:browser` (35 shared and 44 scenarios, 428 s
aggregate wall time). This includes the browser hardware oracles. The
pacing, audio and SH-2 region Node tests passed. The CI runner tests
initially lacked the default browser executable and passed all 13 with
the pinned shell. These local results do not establish hosted CI status.

## Fixed-work capacity

Each row ran main, conservative, optimistic, hybrid, then the reverse
order, inserting short hybrid last in the forward order where shown.
Each launch used a fresh browser context. The uncapped harness drives
the real PlaybackClient in batches of eight with direct presentation
receipts, video replay, Sound and PCM delivery. It times 32 fields after
eight warm-up fields (72 for resident), including final inspection and
settlement. There is no wall-clock audio consumer in this capacity test.
Final snapshots and PCM counts must match main. The table gives the
two fields/s observations in chronological order within each cell.

| Guest | Main | Conservative | Optimistic | Hybrid | Short hybrid |
| --- | ---: | ---: | ---: | ---: | ---: |
| cpu-single | 107.3 / 110.4 | 99.7 / 98.5 | 94.7 / 105.9 | 100.4 / 108.8 | — |
| cpu-dual | 57.2 / 60.4 | 30.8 / 31.4 | 25.4 / 28.0 | 29.9 / 29.9 | 34.6 / 30.3 |
| dual-poll | 145.8 / 155.3 | 52.2 / 58.4 | 65.8 / 52.8 | 123.1 / 123.1 | — |
| phases | 90.4 / 93.1 | 34.4 / 30.1 | 23.6 / 22.5 | 38.3 / 34.2 | 42.3 / 37.7 |
| conflict | 95.1 / 75.6 | 34.9 / 25.9 | 25.5 / 26.0 | 53.7 / 75.7 | 68.3 / 77.4 |
| mixed-dual | 52.3 / 56.6 | 32.5 / 27.6 | 29.8 / 28.1 | 25.5 / 26.0 | — |
| dmac-bus | 1017.2 / 1077.6 | 592.3 / 704.0 | 645.1 / 689.7 | 646.4 / 651.5 | — |
| timed | 119.8 / 133.8 | 32.7 / 34.5 | 30.9 / 32.4 | 31.6 / 31.2 | — |
| resident | 193.9 / 175.5 | 43.4 / 34.6 | 34.1 / 33.2 | 31.3 / 35.3 | — |

**Independent compute still paid for synchronization.** Both cpu-dual hybrid runs
used 56,151 optimistic windows, matching 224 rows per job and applying
12,215,962 scalar results, with zero conflicts. The mailbox moved
385,869,672 bytes per 32 fields. Only 5,080–5,401 replies
were ready when the master finished. Publishing took 76–79 ms,
collection 429–437 ms (321–333 ms waiting), and policy bookkeeping
13 ms. Helper computation took about 145 ms, including 9–11 ms on the
already-ready replies. All the local fetch, timing and guard work still
had to run. The shorter cap helped more in the forward
ordering. Both orders remained well below main.

**The faster the master, the less work overlapped.** The timed row
keeps the relaxed cache and bus model on the same guest. Only 21–74
hybrid replies arrived early. In the resident row the master executed
10.9–11.7 million generated instructions cumulatively, with asynchronous
compilation and identical final guest observations. Just 28–34 hybrid
replies were early, and collection cost 562–646 ms. In mixed playback
7,926–7,927 were early but collection still cost 496–504 ms. Sound and
rendering did not provide a longer CPU dependency horizon.

**Coupling justified backoff.** On phases, fixed optimistic lost
6,197,514 rows to 28,131 conflicts (50.1% of jobs) each run. Hybrid
spent about 47% of visits serial, 4% conservative and 49% optimistic.
It switched 4,230–4,233 times, reused 5.93 million scalar results and
lost 19,868 rows to 90 conflicts (0.30% of jobs). Selection and feedback
cost 11–13 ms, collection 323–351 ms. The short policy improved the
forward run but its reverse result overlaps the longer policy.
Continuous conflict invalidated all 56,151 fixed optimistic jobs,
discarding 12,465,522 rows. The helper spent 155–157 ms computing those
jobs, for one applied scalar per job. Hybrid never promoted there.
On dual-poll all 4,319 hybrid probes were empty. Existing idle handling
can do better than repeatedly asking a Worker whether a device poll
is private. The DMA/IRQ diagnostic finished its active transfers during
warm-up. Its measured window tests idle overhead only. Even without
a job the instrumented controller cost 8–9 ms in that window. The
cold differential and golden oracle cover the actual transfers.

## Paced production player

Headless Chrome 159.0.8154.113 used the same forward and reverse orders
in separate launches. Clean Canvas and RGB CRT (ANGLE Metal on M4 Max)
ran at normal clocks with a real AudioWorklet. The unity control selects
the Worklet's existing no-stretch option at startup. The normal row
retains the production BIOS time stretcher. Each window required one
draw per field, a running consumer, and, on mixed guests, actual Sound
handoff without replay. RGB required one upload per field and real GPU
draws. No measured run dropped samples. Underflow counts are missing
sample frames. Worklet reports are asynchronous
and can straddle a window. The 3× overload row uses the existing
benchmark's page throttle and Worker export delays on phases, without
active guest synthesis. It is a desktop stress control.

| Scenario (warm + measured) | Main | Conservative | Optimistic | Hybrid |
| --- | ---: | ---: | ---: | ---: |
| Mixed single, clean, unity (12 + 48) | 59.94 / 59.85 | 59.94 / 59.74 | 59.85 / 59.84 | 59.73 / 59.91 |
| Mixed dual, clean, unity (12 + 48) | 60.00 / 61.42 | 31.76 / 28.79 | 28.83 / 27.44 | 32.30 / 24.18 |
| Mixed dual, RGB, unity (72 + 96) | 59.92 / 59.90 | 33.69 / 23.88 | 26.46 / 24.68 | 24.93 / 28.12 |
| Mixed dual, RGB, normal (12 + 48) | 50.46 / 59.79 | 23.71 / 21.25 | 25.18 / 23.36 | 26.75 / 22.10 |
| Overload, RGB, unity (12 + 48) | 28.11 / 25.90 | 9.19 / 8.45 | 7.55 / 6.58 | 12.63 / 11.34 |

Short paced windows include scheduling jitter and can briefly exceed
60 fields/s. The longer RGB comparison shows the cost directly.

| RGB unity trial | Gap p50 / p95 / p99 ms | Board to draw p50 / p95 / p99 ms | Gaps over 33.4 ms | Underflow | First draw ms |
| --- | --- | --- | ---: | ---: | ---: |
| Main forward | 16.6 / 17.8 / 18.9 | 7.8 / 9.1 / 9.2 | 0 | 0 | 349 |
| Hybrid forward | 36.3 / 63.2 / 67.1 | 38.8 / 65.1 / 70.6 | 63 | 99,218 | 499 |
| Hybrid reverse | 35.0 / 40.7 / 43.2 | 37.4 / 43.0 / 45.5 | 73 | 80,438 | 671 |
| Main reverse | 16.7 / 17.6 / 18.4 | 8.0 / 9.4 / 10.8 | 0 | 0 | 534 |

Playback Worker Wasm occupancy rose from 40–41% to 98–99% in these
windows. Video fell from 13% to 7% and Sound from 5% to 3% as fewer
fields arrived. The helper took 17–18 ms to start. Sampled linear
memory totaled 25.69 MB on main and 40.37 MB on hybrid. Only 1.90 MB
was the helper's initial memory. Main and renderer memories also grew
in the slower runs, which had two Sound handoffs versus one. Wall-time
checkpoint scheduling remained enabled. These measurements cannot
attribute all growth to a single cause. In the clean mixed-dual case
the corresponding totals were 25.69 and 27.66 MB. Normal stretching
avoided underflow in both hybrid runs but still left 33 and 48 long
gaps. Under overload every hybrid gap exceeded 33.4 ms and the worse
p99 reached 179 ms.

## Decision and limits

At this horizon even correct register predictions move thousands of
bytes to save a few hundred simple operations. They leave the bus,
cache and event work on the board. Polling already has fast local
handling, and generated master code further reduces the time available
to hide synchronization. The hybrid often beats always requesting
a helper on coupled inputs. It cannot reliably beat even the simpler
fixed helper on compute, and falls far short of the sequential owner.
The slower runs also show what underflow protection can hide if only
audio glitches are counted.

Two orders expose substantial spread. The measured losses justify
rejection, while small differences remain inconclusive. Timer instrumentation
is included in experimental costs. Results are specific to this host,
these original guests, ROM execution and this per-slice transport.
Nothing here establishes that independent devices, writable code or
another synchronization design have the same limits. There is no
change to relaxed timing accuracy, hardware completion, #138 or #288.
No post-merge player check is required for this report.
