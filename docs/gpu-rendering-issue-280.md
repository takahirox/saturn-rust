# VDP2 color calculation on WebGPU

The desktop player retains software composition after this WebGPU experiment.
The comparison uses the production Wasm and ordered video Worker from main
`8248825c460492e6cd24bc5d8a5d23f4e1e75d61`. The GitWeave input checkpoint
`fc111e6fc3731e358916dc9a6455ca6daead46d1` had the same tree. [Issue #280](https://github.com/takahirox/saturn-rust/issues/280)

## Profile and prototype

A six-second Chrome V8 sampling trace per guest started after 180 presented
fields. The normal player used relaxed timing, the default CRT S-Video display
filter and its AudioWorklet. Hardware Lab exercises rotation, coefficients,
windows and sound from the original CUE. Prism Courier exercises VDP1 drawing
and RGB555 bitmap composition with original PCM. Both used neutral controller
input. The symbolized comparison build adds only a Wasm name section; all
other Wasm sections match the profiled production artifact byte for byte.

| Guest | Video Worker active samples | VDP2 composition inclusive | Composition function self | Machine Worker active samples | Named VDP1 stack samples |
| --- | ---: | ---: | ---: | ---: | ---: |
| Hardware Lab | 5,084 | 4,596 (90.4%) | 3,002 | 8,574 | 9 |
| Prism Courier | 9,618 | 8,279 (86.1%) | 2,971 | 5,422 | 28 |

Active samples exclude idle, program and GC. The VDP1 count includes all named
VDP1 frames and can miss inlined drawing. Composition self time includes
layer selection and other inlined work. A separate software build isolates the
final blend, RGB offset and shadow arithmetic in a named Wasm function for
sampling. It keeps the window tests, layer selection, line color, gradation,
extended color and shadow eligibility in the compositor. The sampled function
also includes the software renderer's blend and offset register reads.

The same Mac and Chrome sampled three six-second windows per build and guest
after 180 warmup fields, alternating the order of the stock and instrumented
software builds. The player used relaxed timing, neutral input, CRT S-Video
and the AudioWorklet. Summing the intervals assigned to Video Worker samples
with the color function on the stack and dividing by presented fields gives
the estimated time per field. The instrumented build raised median Worker
replay from 1.8 to 2.2 ms for Hardware Lab and from 3.5 to 4.0 ms for Prism
Courier. The separate per-dot call changes inlining and adds overhead, so
the estimates apply to the profiling build.

| Guest | Final color time per field, median (range) | Share of active Video Worker samples, range |
| --- | ---: | ---: |
| Hardware Lab | 0.116 ms (0.112–0.118) | 5.3–5.7% |
| Prism Courier | 0.125 ms (0.124–0.130) | 3.1–3.3% |

The prototype captures three 32-bit words per dot after the CPU resolves
coverage, the priority stack, windows, gradation and extended/line color
inputs. A WebGPU integer compute pass applies ratio blending or saturating
addition, signed RGB offsets, and shadow in that order. The ordered Worker
continues to replay all register, VRAM, CRAM and VDP1 front-buffer events at
their original scanout boundaries. CPU-facing VDP1 drawing, reads, writes,
swaps and erase remain in the existing scheduler. Captured operands follow
historical scanout across mode changes, including retained interlace rows.

The GPU result is read back once per captured field because the existing
image/PCM join, debugger and Canvas/CRT presentation consume owned RGBA bytes.
Uncaptured fields issue no GPU work. The prototype reuses GPU buffers at a
stable resolution and waits on the staging map, with no separate queue
completion wait. The CPU renderer handles startup without a hardware
adapter. After a backend failure, Rust resolves the retained operands for
the affected field and following fields in order. No guest or audio timing
changes are needed.

## Desktop measurement

The host was an Apple M4 Max Mac16,5 with 64 GiB on AC power, macOS 27.2.1
(26B131), and headless Chrome 158.0.8127.89 using the Apple Metal 3 hardware
adapter. Both artifacts used the production build with Rust 1.100.0
(`0ef1bc386`), LLVM 23.1.5, wasm-bindgen 0.2.129 and Binaryen 127. The PGO
build reported existing stale-counter warnings on both revisions. Node
26.12.1 and Playwright 1.58.2 drove fresh browsers in A–B, B–A, A–B order on
each guest. Both sides used the original relaxed timing mode and neutral
input. The paced player waited for at least 180 presented warmup fields, and
fixed work started at field 180. The data includes artifact and guest hashes,
per-run values and both sets of exact oracle receipts. [Measurement summary](experiments/issue-280-results.json)

In the normal player, Play starts the original image/PCM pipeline, default
CRT S-Video filter and a live AudioWorklet. Every measured field goes through
Canvas and CRT. Each fresh browser supplies one eight-second window. Both
served builds carry the same benchmark timing probes in the player and video
Workers. Latency
runs from the start of the Machine Worker's field to completed main-thread
Canvas/CRT submission. Presentation gap is the time between submissions.
These are software timestamps; display scanout and physical speaker latency
are outside the measurements. Startup includes new-page navigation to Ready
and Play to the first Canvas update. Video Worker linear memory is the
allocated Wasm buffer, and GPU storage is the application-requested buffer
size. Main-page used JS heap varies with GC, and these values exclude driver
and browser-process overhead.

The uncapped benchmark uses the same frozen Wasm packages, video Worker
transport and Canvas with the two-field bound. It advances 360 fixed fields,
drains every generated PCM frame, then compares guest clocks, PCM SHA-256 and
the last displayed field SHA-256 across variants. The uncapped path has no
wall-clock audio consumer. Normal-speed audio is measured separately in the
production player with its unchanged queue backpressure.

| Guest | Baseline fixed fields/s, median (range) | WebGPU fixed fields/s, median (range) | Baseline paced fields/s range | WebGPU paced fields/s range |
| --- | ---: | ---: | ---: | ---: |
| Hardware Lab | 340.59 (335.88–343.05) | 347.56 (345.49–348.84) | 59.73–59.86 | 59.74–59.85 |
| Prism Courier | 314.25 (311.10–314.33) | 225.72 (225.23–226.03) | 59.75–59.86 | 59.72–59.86 |

| Guest | Baseline paced field p50 / p95 / p99 (ms) | WebGPU paced field p50 / p95 / p99 (ms) | Baseline paced gap p50 / p95 / p99 (ms) | WebGPU paced gap p50 / p95 / p99 (ms) |
| --- | ---: | ---: | ---: | ---: |
| Hardware Lab | 4.6 / 5.4 / 6.0 | 5.8 / 6.1 / 6.3 | 16.7 / 18.5 / 19.7 | 16.7 / 18.4 / 19.6 |
| Prism Courier | 5.0 / 5.5 / 5.9 | 6.6 / 7.0 / 7.6 | 16.6 / 18.7 / 19.5 | 16.6 / 18.6 / 19.1 |

Percentiles in the table are medians of the three per-run percentiles. No
paced field or inter-field gap exceeded 50 ms in any window. The largest
baseline and WebGPU field latencies were 7.9 and 9.8 ms. The largest gaps were
20.3 and 20.9 ms. Every paced window rendered 352,256–354,304 stereo Worklet
frames at 44.1 kHz with nonzero signal, a playback rate of 1, zero underflows
and zero drops. Each 360-field uncapped window drained 265,370 stereo PCM
frames with zero guest audio drops. The licensed guests ran without eligible
Sound Worker jobs in the normal player.

On both guests a 320×224 field uploads 860,160 bytes and reads back 286,720
bytes. The median host upload call was 0.2 ms. Median queue completion plus
staging map was 0.6–0.7 ms, with a p95 of 0.8 ms. The owned readback copy had
a p95 of 0.1 ms. A separate Prism Courier run with hardware timestamps had
a quantized compute-pass p95 of 0.066 ms and a 1.1 ms median for the full
GPU path from Wasm operand extraction to owned pixels. The primary paced
comparisons measured 0.9–1.0 ms for that path with timestamp queries disabled.
Video Worker replay p50 rose from 1.6 to 1.9 ms on Hardware Lab and from 3.2
to 3.6 ms on Prism Courier. Main-thread presentation submission p95 was
0.1 ms for both variants. The replay measurement includes CPU operand packing
and the same ordered transport operations as before.

The video Worker's allocated linear memory increased from 6.38 to 7.56 MiB.
WebGPU allocated another 1.37 MiB of I/O and staging buffers at 320×224.
Used main-page heap was 2.97–3.01 MiB for the baseline and 3.61–3.64 MiB for
the instrumented candidate. Startup medians (Ready / first Canvas update)
were 78 / 157 ms versus 78 / 170 ms on Hardware Lab, and 78 / 158 ms versus
79 / 160 ms on Prism Courier. Individual startup observations varied across
launches.

## Correctness and acceptance

The strict exact-scheduler browser comparison uses a separate pair of
release Wasm diagnostic builds from the same baseline and corrected candidate
sources. Both export the inherited `kernel-experiment` state hashes. The
verifier requires and compares all 22 device-state hashes after every field.
It rejects packages that omit the diagnostic export. The measurement data
also retains the earlier frozen production-build comparison of CPU registers,
guest clocks, PCM and pixels. Nine original ROMs cover rotation tile/coefficients and
RBG1, rotated sprites, double-density interlace, gradation, line color,
sprite calculation and window effects. Each ROM runs twice from cold reset.
The harness checks CPU registers, guest clocks, PCM, field sequence, dimensions
and every pixel, for 78 fields per configuration (234 across the three
configurations). The fallback cases simulate adapter unavailability or
destroy the device on the second submission while two fields can be in
flight. Device loss checks fallback for the failed field and later fields,
including after reset. Prism
Courier also continued at 59.94 fields/s in the normal player after device
loss with zero audio underflows and drops in the 180-field measurement
window. Existing out-of-order command and invalid-Wasm startup controls
still reject. A separate GPU test compares 12,289 authored dots
covering all ratios, blend modes, RGB extremes, signed offset endpoints,
shadow and a partial workgroup. The native composition oracle compares
deferred Rust fallback and its gradation history over 11,520 configurations.

Hardware Lab's fixed-work gain ranged from 0.7% to 3.9% across pairs with a
baseline spread of 2.1%.
Prism Courier lost 27.6–28.2% in every fixed-work pair. Both already reached
their paced field rate with continuous audio on this host, and median field
latency rose by 1.2–1.6 ms on the GPU path. The CPU still resolves the stack
and packs a larger field. In the frozen comparison, replay including operand
packing rose by 0.3–0.4 ms at the median. The 0.9–1.0 ms median GPU path from
operand extraction through readback exceeded the roughly 0.12 ms per field
attributed to software color processing on either guest. Queue completion
and staging map alone took 0.6–0.7 ms at the median. These results support
retaining the software renderer. The results apply to these two original
desktop workloads. Android was untested. Issues #138 and #17 remain open.

Local validation includes 1,558 all-feature native tests against the candidate,
the focused native color oracle, production Wasm builds, native and Wasm
Clippy, the fixture registry and 18 runner and pacing tests. After the
review fixes, all 13 unmodified audio and pacing tests passed against the
applied patch, including asynchronous PCM admission ordering in Node. The
baseline and candidate production Wasm packages rebuilt byte for byte.
The frozen performance receipts retain the hashes of the assets originally
served, including the candidate client before the Node compatibility fix.
A separate run with the corrected client selected WebGPU from the browser
query parameter and presented all 180 measured Prism Courier fields through
WebGPU, with zero audio underflows or drops.

All 78 registered browser smoke groups passed across local runs on the
restored production build. The first run with Chrome 158 timed out during
the shared fullscreen check and the CRT player surface check. The full
shared shard and five scenario groups that had failed or were still pending
then passed using the repository's pinned Chromium 145.0.7632.6. Hosted CI
on the final commit remains part of the normal review workflow.

## Reproduction

Use a separate checkout of `8248825c` with Rust 1.100.0, the matching CLI and
optimizer on `PATH`, and Chrome. Freeze the baseline before applying the
candidate and its measurement and verification scripts. [Build setup](setup.md#build-and-serve-the-browser-client)
[Experiment patch](experiments/issue-280-vdp2-colors.patch)

```sh
npm ci --ignore-scripts
sh scripts/build-web.sh
mkdir -p target/issue-280
cp -R web target/issue-280/baseline
git apply --unidiff-zero /path/to/issue-280-vdp2-colors.patch
sh scripts/build-web.sh
cp -R web target/issue-280/candidate
export BROWSER_CHANNEL=chrome
for guest in hardware-lab prism-courier; do
  node scripts/benchmark-vdp2-colors.mjs --guest "$guest" \
    --baseline target/issue-280/baseline --candidate target/issue-280/candidate
done
node --test scripts/playback-audio.test.mjs scripts/playback-pacing.test.mjs
```

Build the diagnostic packages in the clean baseline and patched candidate
checkouts respectively, setting `diagnostic_pkg` to a different absolute
output path for each.

```sh
cargo build --locked --release --target wasm32-unknown-unknown --lib --features kernel-experiment
wasm-bindgen --target web --out-dir "$diagnostic_pkg" --no-typescript \
  target/wasm32-unknown-unknown/release/saturn_rust.wasm
```

Run the strict oracle from the patched checkout with the two output paths.

```sh
for mode in on unavailable lose; do
  node scripts/verify-video-worker.mjs --gpu-colors "$mode" --web web \
    --pkg "$candidate_diagnostic_pkg" --reference-pkg "$baseline_diagnostic_pkg"
done
```

For paced runs, launch `scripts/benchmark-player.mjs` once per variant in
counterbalanced order with `--warmup 180 --seconds 8 --runs 1 --gpu
--field-latency`, and the corresponding `--web` root. Use `--gpu-colors on`
for the candidate. Supply `--disc web/prism-courier.iso` for Prism Courier,
or `--disc web/hardware-lab.cue --track web/hardware-lab.iso --track
web/hardware-lab-audio.bin` for Hardware Lab. A separate candidate run with
`--gpu-colors timestamps --seconds 6` reads GPU pass timestamps together with
the field. Enable `--profile /path/to/local-trace.json` on a separate
six-second baseline run for each guest. For function names, rebuild the
baseline with `-g` added to the existing `wasm-opt -O4` command and match
the optimized function indices with `wasm-objdump -x`.

For the isolated color-stage profile, apply only the player harness and the
[profiling patch](experiments/issue-280-vdp2-color-profile.patch) in a separate
clean checkout of `8248825c`.

```sh
git apply --unidiff-zero --include=scripts/benchmark-player.mjs \
  /path/to/issue-280-vdp2-colors.patch
git apply --unidiff-zero /path/to/issue-280-vdp2-color-profile.patch
```

Build with `scripts/build-web.sh`, adding the options below before `-O4` in
its `wasm-opt` command. Confirm `wasm-objdump -x` shows
`profile_final_dot_color` in the optimized main Wasm.

```sh
--no-inline '--pass-arg=no-inline@*profile_final_dot_color*' -g
```

Use the same player command and discs as above with `--seconds 6` and
`--profile trace.json`, and save stdout as `player.json`. Run both builds
with software rendering in A–B, B–A, A–B order for each guest, with the stock
production build as A and the instrumented build as B. Summarize the Video Worker samples in each trace
with `python3 scripts/profile-vdp2-color-samples.py trace.json player.json`.
