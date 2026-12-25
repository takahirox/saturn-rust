# Retaining optimistic SH-2 batches (#425)

**Reject for production.** Retaining validated turns eliminated nearly all
discarded mixed work and cut bytes per useful timed instruction by 77%. The independent gain
over main survived, but the complete player did not consistently improve
on #412. Shared polling still lost to main, two measurement attempts
reported Worker failures and the normal static player cannot use this
transport. Keep the runtime and deployment unchanged. Related to #138
and #288.

## Experiment

[Reproduction and counter definitions](../experiments/issue-425/README.md) ·
[Incremental patch](../experiments/issue-425/retention.patch) ·
[Player driver](../experiments/issue-425/measure.py)

All three arms start at main `4306fc338a8ac1a0f6f7decf3b982677d777b813`
(tree `78a0ea3602995f1d67abff84e9da0214270310a2`). A is the current
relaxed scheduler, B adds the archived [#412 patch](../experiments/issue-412/prototype.patch)
unchanged and C applies the linked increment over B. The experiments
are disposable copies outside the build. The exact scheduler remains
the hardware reference. See the [original report](optimistic-sh2.md).
The [projection](sh2-worker-experiment.md) and
[hybrid](hybrid-synchronization.md) experiments motivated keeping complete
retirement on the Worker and avoiding a rendezvous per instruction or turn.
No other follow-up or scheduler policy is combined with C.

### What changes

The [dependence list](https://www.cs.mcgill.ca/~carl/dlist.pdf) and
[throttled lazy cancellation](https://m.actapress.com/Abstract.aspx?paperId=30616)
suggest separating a possible invalidation from irreversible cancellation.
Here all speculative effects stay private. A host return by itself says
nothing about whether the next slave input changed.

1. B serializes CPU, retained fetch, warm map, code, WRAM and optional
   timed cache at each restart. A full batch continues without a new
   checkpoint. On every completed turn B sends a fixed-width CPU record,
   all 64 LRU and lookup entries for timed execution or the entire
   256-byte WRAM page on any lean store. The Worker builds a vector,
   encodes it and copies it out of Wasm into a shared slot. The owner
   copies it into JS, across the binding, then decodes the vector even
   when `Window::drop` just needs to discard it.
2. C omits the unused timed warm map. It still needs a full timed cache
   on a cold restart. It encodes the batch with variable-width integers,
   preserving every CPU field. A bitmap selects the final LRU and lookup
   values for sets actually fetched. A second bitmap selects aligned
   16-byte lines modified by the supported direct stores. The owner updates
   its guarded copy and live WRAM together, retaining the exact write count.
   Same-address stores in a turn have no intermediate observer. No change
   to CPU frequency, device advancement or page validation is required.
3. The owner parks at most one window per thread. A fresh machine ticket
   identifies the only legal continuation. Save bytes exclude the ticket.
   Reset, exact entry, restore, switching machines or threads, and hardware
   slave transitions invalidate continuity. A Sound hold can interrupt the
   master before its turn ends. The master finishes first on resumption.
   Only at the slave turn can a retained result commit. The preflight covers
   the tier, deadline, slave CPU and issue time, retained fetch, lean line,
   cache revision and purge, writes and page bytes, bus widths and monitors,
   wait and posted ownership, IRQ eligibility, reset, DMA, retries and idle
   state. The response must also advance instructions and reach the exact
   deadline within the existing overrun limit. A cold or external access
   outside #412's adapter ends the usable prefix.
4. The authoritative machine after the last published turn is the recovery
   point. A known conflict cancels **before** receive. Serial execution
   performs that slave turn once. Every successor consumes the previous CPU,
   timing and memory state, so the entire dependent suffix is invalid.
   An input capture still forces catch-up. The original bounded miss backoff
   applies. Recovery needs no whole-machine save, reverse execution or
   inference about whether a changed branch would converge.
5. A 64-bit request ID covers each batch including continuations. Chrome
   additionally checks the atomic mailbox phase, length and sequence.
   At most 16 buffered and 16 pending slices occupy 8,192 reference clocks
   of scheduled work. There is one 64 KiB mailbox. Discard releases the
   ready records immediately and marks a pending slot obsolete. The owner
   can run serially while the Worker finishes. A subsequent start polls and
   takes just a 32-byte receipt with the ID, completed clocks and codec
   timings. No other job can overtake or overwrite it. A missing obsolete
   reply at a poll after 100 ms retires the channel. Useful replies retain
   B's blocking deadline (100 ms browser, two seconds native). A bad
   identity, closed channel or timeout disables speculation. Native drops
   both ends and Chrome terminates the Worker. The peers trust same-build
   payloads. There is no attempt to interrupt a slice already executing.

### Correctness

The native rollback tests compare serialized machines after master reads
and writes, code replacement, cache purge, tied external grants, DMA,
interrupt and reset. Substituting a fresh guard for an old result still
produced the deliberately wrong R4. Additional tests withheld a reply
until serial recovery finished, injected it again for the next request,
closed a channel, expired a cancelled job and changed the deadline, tier
or WRAM before turn 16. The delayed timeout test re-enabled execution
with a changed operand at the same deadline.

An eight-field native guest adds a slave loop to the repository's 68000
counter and SCSP duet. It parked work on 278 real holds, 6,073 yields
and seven field ends. Of 12,121 committed turns, 11,829 crossed a return
(3,028,226 slave clocks). There were 280 write rejections and one
unsupported turn. CPU, RAM, reference clocks, non-silent PCM, pixels and
serialized machines agreed with a serial run using the same Sound owner.

[Seven focused tests](../experiments/issue-425/unit.txt) and the
[native C](../experiments/issue-425/native425.txt) and
[native B](../experiments/issue-425/native412.txt) examples passed. Each
example compares against serial execution in its own binary for 12 guests,
both tiers and six fields each, comparing both CPUs, clocks, pixels,
drained samples and save bytes. Restore follows field three, an exact
step follows field five. Treat these instrumented times as diagnostics.
The two examples ran at different loads.

The [Chrome C oracle](../experiments/issue-425/oracle.jsonl),
[B oracle](../experiments/issue-425/oracle412.jsonl) and
[compatible C oracle](../experiments/issue-425/compat.jsonl) compared
framebuffers, PCM and save bytes with the unmodified package over four
fields, including prepare/restore, exact stepping and reset. Thirteen
guests include the SH7604 cache, DMAC error and IRQ fixture and the slave
raster guest. These short oracles restart between fields and exercise
little cross-field reuse. The longer runs below exercise continuity.

In Chrome C, delaying the Worker still allowed 5,209 commits. Wrong
sequence, wrong request ID and nonresponse each retired the channel once
with no commits. Delaying the producer guest's invalid results cancelled
56 jobs, collected 55 obsolete receipts and committed none. The last
receipt need not be drained on termination. The single producer slot
prevents out-of-order delivery by construction. The native duplicate and
browser identity substitutions exercise the checks against accepting a
reply for the wrong slot.

## Measured performance

Desktop Apple M4 Max, macOS 27.2.1, rustup stable 1.100.1, wasm-bindgen
0.2.129, Binaryen 127, Node 26.12.1, Playwright 1.58.2 and headless
Chrome 159.0.8154.113. The ordinary build script generated compatible
and tail-call Wasm for each arm. This rustc revision skips the script's
1.100.0-specific profile. All inputs are the original redistributable
fixtures. The host was shared and heavily loaded. The all-features native
suite overlapped part of the player measurements. These are observed
ranges with two samples per arm. Small differences and individual stalls
cannot reliably be attributed to the patch.

### Fixed work in a browser Worker

The [A/B/B/A runs](../experiments/issue-425/capacity412.jsonl) and
[A/C/C/A runs](../experiments/issue-425/capacity.jsonl) retain all pixels
and PCM with local Sound, then hash the outputs and final save outside
the timer. Across all eight trials per guest, those hashes and slave
instruction counts matched. Warm-up was 12 fields (80 for JIT), followed
by 32 timed fields. Each comparison has its own contemporaneous control.
These rates exclude presentation.

| Guest | A with B | B | A with C | C |
|---|---:|---:|---:|---:|
| Independent | 55.7–60.5 | 91.7–99.6 | 57.9–60.7 | 83.2–85.1 |
| Mixed | 49.9–50.8 | 69.6–71.9 | 48.4–50.0 | 64.8–69.8 |
| Master stores | 78.7–80.9 | 72.1–74.7 | 79.5–82.6 | 78.1–78.3 |
| Slave stores | 79.5–80.7 | 106.9–106.9 | 81.0–81.2 | 79.8–92.2 |
| Shared handshake | 78.5–78.7 | 69.3–69.9 | 75.7–76.2 | 74.3–75.3 |
| Single | 117.3–128.1 | 115.8–123.0 | 118.5–120.8 | 117.1–119.0 |

The [compatible handshake](../experiments/issue-425/compat-poll.jsonl)
also completed exactly 56,150 handoffs per CPU with 2,639,050 polls each.
C could account for 1.76–1.78 million discarded clocks from receipts
without decoding a single rejected batch.

### Where the savings went

- In unpaced mixed playback B discarded 2,113,024 slave clocks per
  sample with zero conflicts. C discarded zero measured complete clocks,
  reusing 2,981,888 and 3,329,536 across 481 yields and 37 field returns
  in each producer interval. Traffic fell from 1.033 to 0.407 bytes per
  committed instruction. B sent 1.27 MB of requests for 36 produced
  fields. C sent about 32 KB for 37. Its continuations carry just the
  eight-byte ID. No fresh checkpoint was needed inside those C intervals.
- For independent timed hits, the same metric fell from 2.258 to 0.509.
  Yet C spent 87–89 ms in explicit waits, 34–41 ms decoding and 23–30 ms
  in preflight per producer interval (41–47 fields). B's entire receive
  cost was 116–131 ms over 37–43 fields. A smaller message can still
  arrive late. Separate timers also add overhead to C, especially the
  per-turn validation and publication probes.
- On slave stores, bytes per instruction fell from 2.770 to 0.637.
  In the two 37-field samples receipt fell from 35.4 to 14.2 ms, but C
  spent 25.6 ms decoding, 17.1 ms validating and 10.5 ms applying bus
  effects. Each turn still allocates a line vector and decodes a whole
  CPU. B lacks those separate timers. These components help explain why
  payload savings alone predict throughput poorly. They do not establish
  a causal split of the slowdown.
- For unpaced shared polling, C cancelled 476 and 675 batches with no
  blocking receives. Local discard took about 0.08 and 0.12 ms total.
  B spent 122 and 61 ms receiving. Both committed zero. The master
  changes the word before the slave can consume the prediction. Even in
  C, rebuilding the private view, sending 1.21–1.84 MB of requests and
  competing with the real CPUs for execution time buy no useful work.
  The number of attempts also falls because C preserves backoff across
  returns and executes serial turns while a slot is occupied.

The [native cost probe](../experiments/issue-425/cost.txt) separately
withheld a real batch for 10 ms. Across lean reads, lean writes and timed
hits B blocked 11.76–12.10 ms during discard. C returned in 1.00–1.75 µs
and later consumed the receipt. For timed hits the 16-turn reply shrank
from 8,780 to 1,878 bytes and the checkpoint from 6,963 to 5,947.
Re-encoding that batch took 57.2 versus 5.7 µs, decoding 36.4 versus
17.7 µs and a native buffer clone 151 versus 45 ns. Costs were uneven.
C's lean-write decode averaged 57.9 versus B's 29.2 µs despite the smaller
message, and its timed checkpoint took 81.2 versus 23.5 µs. These are
sequential microbenchmarks on a busy host. The deterministic finding
is removal of the wait for an obsolete reply. These samples provide no latency guarantee.

### Production player

[All 102 completed samples](../experiments/issue-425/player.csv) and
[package and guest SHA-256](../experiments/issue-425/hashes.json) cover
17 guest/mode pairs. Each pair ran A B C C B A in fresh launches,
with the same COOP same-origin and COEP require-corp loopback server
settings. The player uses the real playback, Video and Sound clients.
Each measured field had to be drawn. The harness kept AudioWorklet
running at unity without stretching. Unpaced production still includes
the presentation queue and audio output. It is distinct from the local
capacity measurement. Normal Clean and RGB CRT runs required 128
presentations after 12 warm-up fields. CRT used ANGLE Metal and required
a GPU upload and draw per field. Unpaced runs required 32 presentations
after 12 warm-up fields (80 for JIT).

The table gives unpaced fields/s for both launches in each arm.

| Guest | A | B | C |
|---|---:|---:|---:|
| Independent | 61.8 / 63.4 | 75.7 / 67.7 | 71.0 / 69.9 |
| Mixed | 58.2 / 55.6 | 72.0 / 73.4 | 71.3 / 69.4 |
| Single | 59.9 / 64.5 | 59.9 / 63.6 | 60.1 / 63.7 |
| Readers | 74.7 / 69.4 | 65.1 / 64.0 | 63.5 / 66.9 |
| Master stores | 70.7 / 70.0 | 64.7 / 68.6 | 69.6 / 70.3 |
| Slave stores | 69.3 / 73.4 | 64.9 / 68.0 | 67.5 / 65.5 |
| Both store | 69.4 / 69.6 | 65.1 / 62.1 | 69.6 / 66.7 |
| On-chip polling | 59.3 / 61.9 | 69.3 / 63.7 | 60.2 / 63.0 |
| Shared handshake | 61.2 / 69.4 | 56.2 / 62.0 | 54.2 / 59.6 |
| Independent timed | 58.4 / 71.5 | 65.9 / 72.2 | 63.5 / 63.4 |
| Resident JIT | 59.9 / 59.9 | 74.2 / 59.9 | 59.9 / 68.2 |

The production JIT guest retired over 14 million master region
instructions in every sample. C committed 61,415 and 61,414 timed
turns. The separate capacity harness had zero JIT retirement on this
guest. C sent no single-CPU or SH7604 jobs. The timed raster guest
declined all 476 jobs in each run. These fixtures bound fallback and
compatibility. They provide no evidence of accelerating DMA or IRQs.

Paced results show fields/s and the playback Worker's fraction of time
in Wasm. Each entry gives the two samples.

| Guest | A | B | C |
|---|---|---|---|
| Mixed Clean | 59.96 / 60.36, 63 / 72% | 59.87 / 59.94, 56 / 72% | 59.90 / 59.79, 55 / 63% |
| Mixed CRT | 60.07 / 59.99, 68 / 65% | 59.94 / 59.93, 59 / 66% | 59.88 / 59.92, 58 / 54% |
| Shared Clean | 59.69 / 59.76, 72 / 72% | 59.94 / 59.78, 84 / 82% | 59.80 / 59.77, 73 / 70% |
| Shared CRT | 59.80 / 59.86, 71 / 72% | 59.70 / 59.83, 81 / 84% | 59.82 / 59.80, 73 / 76% |

C shows some pacing headroom on mixed CRT. Across the four paced mixed
C runs, Sound was 6–8% busy and Video 15–17%. Remote Sound returned
once without replay in each. The legacy jobs column excludes these
intervals. Each run included one state rejection and both lean and timed
commits. C reused 40,581–42,877 turns and discarded 4,096–7,680
clocks. Its median presentation gaps were 16.74–16.99 ms, p95
18.58–19.76 and p99 20.26–22.95. Main's p99 was 20.53–22.11 ms.
The CSV includes callback percentiles, worst gaps and stall counts.
Only mixed Clean A2 crossed 33.4 ms in the paced samples. It also
underflowed by 3,030 audio frames. Unpaced mixed A2 and shared C1
underflowed by 1,213 and 568. All completed windows rendered audio and
none dropped frames from the audio queue.

Across 34 completed launches per arm, median setup / Play-to-first-draw
times were 556 / 340 ms (A), 625 / 325 (B) and 568 / 343 (C).
Median sampled Wasm plus mailbox memory was 30.56, 32.50 and
32.50 MiB. Compact messages leave the cost of an extra Wasm instance
and Worker in place even for inactive workloads.

**Two additional C attempts failed.** The harness caught one Worker
error in shared readers C2 and again in mixed Clean C1. Its zero-error
assertion fires before JSON export. It cannot distinguish initialization
failure, timeout and invalid reply in these attempts. The shared host's
one-minute load average varied from about 88 at launch to over 500
during the study. Scheduling pressure is plausible. The cause remains
unresolved. The readers comparison resumed at C2. The entire Clean
comparison was repeated. The interrupted Clean A1 and B1 controls had
59.95 and 59.97 fields/s, p99 21.54 and 22.91 ms and no underflows.
The CSV describes successful windows only. These failures count against
adoption even though the differential fault injections recovered safely.

## Deployment and limits

The isolated trials use separate Wasm heaps, a nested Worker,
SharedArrayBuffer and Atomics. The standard static deployment supplies
no isolation headers. The [plain oracle](../experiments/issue-425/plain.jsonl)
matched state and output, and the [plain player](../experiments/issue-425/plain-player.json)
presented 32 Clean fields with zero SH-2 jobs, active Video and Sound
and continuous AudioWorklet. This is a functional fallback. It supplies
no parallel benefit on Pages. No deployment change, live inspection,
phone, desktop slowdown, private firmware or retail software was used.

The Worker can only retire #412's supported warm loops. Its writable view
is still a single page. External grants, idle recognition, interrupts and
device traffic remain authoritative. A single master store can invalidate
the whole forecast. Further reuse after divergence would require proof of
every later input including control flow, an expense this prototype avoids.
The paired tests establish bounded agreement within the chosen relaxed
tier. They cannot establish cycle accuracy, arbitrary software support or
mobile power and thermal behavior. No post-merge verification is required
for this archive.

## Validation record

- On the unchanged main runtime, `sh scripts/check-fixtures.sh`,
  `cargo fmt --check`, `cargo build --locked` and
  `cargo test --locked --all-features` passed (1,761 tests across the
  library and 113 integration targets). Native all-target and wasm32
  all-feature Clippy passed with warnings denied. All three
  `sh scripts/build-web.sh` builds passed. C also passed formatting and
  the native and Wasm Clippy commands in the reproduction guide.
- The four CI Node test files passed all 37 tests. Chrome 159 passed
  the independent `slaveRaster`, `dmacBus`, `hleDual` and `sh2ResetBus`
  groups. In the complete `npm run test:browser` on main, Chrome 159
  timed out waiting for fullscreen in `ui-bios-and-exceptions` and
  `crtDisplay`. Running the shared shard separately reproduced the
  first timeout. Neither test loads the experimental code.
- The pinned Chromium 145.0.7632.6 headless shell was missing. Playwright's
  download completed but extraction stalled. The downloaded ZIP passed
  CRC verification and was unpacked locally. The pinned run used the
  unchanged site, assertions, timeout and shard split. All 79 groups
  passed in 531.5 seconds, including both fullscreen checks. Performance
  comparisons used Chrome 159 throughout.
- Applying the increment to a new copy of B reproduced the 12 edited
  files byte for byte. Relative links, staged whitespace, CSV sample
  counts and cross-arm capacity hashes were checked. Hosted checks on the
  final commit remain pending because this task excludes pushing or opening
  a PR. Normal review and required CI still apply.
