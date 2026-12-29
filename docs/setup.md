# Build, run and test

Use a Rust stable toolchain managed by rustup, its `wasm32-unknown-unknown`
target, and Python 3.10+ for building the homebrew disc and static serving. Node.js 18.17+ and npm are needed only for
the automated browser check. There is no application backend or JavaScript bundle
step. Run commands from the repository root.

## Install build tools

```sh
rustup toolchain install stable --profile minimal --component rustfmt --component clippy
rustup target add --toolchain stable wasm32-unknown-unknown
export PATH="$(rustup run stable rustc --print sysroot)/bin:$HOME/.cargo/bin:$PATH"
cargo install wasm-bindgen-cli --version 0.2.129 --locked
```

The PATH line selects rustup's compiler and Cargo together, including on systems
that also have Homebrew Rust. The CLI must match the crate version pinned in
`Cargo.toml`. Cargo and npm lockfiles are committed; no emulator-core dependency
is used. Initial tool/dependency installation needs network access.

## Native checks

```sh
cargo fmt --check
cargo build --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

The test profile uses optimization level 3 with debug assertions and overflow
checks explicitly enabled. Hardware guests still execute every emulated clock;
optimization keeps the complete native integration suite practical in CI.

The Rust library is browser-independent. Tests cover instructions/flags/delay
slots, synthetic BIOS vectors, RAM/VRAM/MMIO, digital-pad selection, VDP2 pixels,
ISO parsing/errors and actual guest gameplay/completion/restart. The shared
original synthetic ROM also exercises guest trap/illegal/slot-illegal
handlers, RTE and bounded SLEEP in native and Wasm execution. An additional original
synthetic BIOS tests address errors from data, branch slots and odd fetches,
guest-written exception traces, RTE recovery and reset of a pending error.
The original dual-SH-2 ROM additionally tests independent register/stack state,
shared RAM, timed SSHON/SSHOFF, bidirectional FRT capture interrupts, SLEEP wake,
slave restart and NMIREQ in both native and browser Wasm execution.
An additional original SH7604 guest computes signed division, copies RAM through
on-chip DMA, handles DMA/WDT IRQs and a DMA address error, polls serial completion,
proves stale-cache/purge behavior, triggers watchdog manual reset and handles
misaligned exception stacking. It executes in native and browser Wasm tests.
An additional original SCU guest executes DSP product/sum programs, direct and
indirect DMA, timer IRQs, and reset/fault checks natively and in browser Wasm.
The interrupt/latch ROM additionally exercises SH-2 signed DIV1 sequences,
ICR auto/external vectors, SCU DMA acknowledgement and both TH/PAD/VDP2 latch
inputs. The sound family ROM checks twenty-four complete fault frames and partial
transfers, including MOVEM terminal reads and deferred instruction fetch, plus
self-modifying instruction prefetch. UNLK's A7 alias now has a source-authored
family case and frame-literal mutation, retaining all other family/fault records.
Independent native vectors cover every UNLK address register, flags, user/supervisor
stacks, first/second-word faults and separate four-clock sound-bus sampling.
Both ROMs run in native and Wasm.
The sound reset builder also reproduces two original guests: SH-2 changes the
sound PC vector after SNDON completes, and a traced 68k RESET records its saved
SR/PC and retained operand from the guest trace handler. The video transaction
builder additionally reproduces command-word retention and local-memory
ownership guests; FRT distinguishes framebuffer contention from independent
VRAM access during untextured drawing. Native and browser checks include
operand changes, missing/reordered guest-write controls and cold resets.
An original HLE service disc also executes vector/callback/mask/semaphore/priority
calls, nested IRQs, both CPU views and NMI/SYSRES retention. Native and browser
Wasm compare authored records and changed guest data/priority operands.
No proprietary files are required. See [Issue #17 coverage](hardware-conformance.md),
[current validation](validation-issue-17.md) and
[earlier SH-2 validation](validation-issue-11.md). The committed sample can be rebuilt and
verified without an
external cross compiler or SDK:

```sh
python3 homebrew/star-collector/build.py
sh scripts/check-fixtures.sh
```

This is the complete 108-command CI reproducibility registry, including all three
homebrew discs, HLE code, hardware guests and standard-size media. Individual
`python3 ... --check` commands in that script remain usable for focused checks.

## Build and serve the browser client

```sh
sh scripts/build-web.sh
cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings
python3 -m http.server 8000 --bind 127.0.0.1 --directory web
```

Every browser build runs Binaryen 127 `wasm-opt -O4` after wasm-bindgen. Install
[Binaryen 127 from the official release](https://github.com/WebAssembly/binaryen/releases/tag/version_127)
for your platform and add its extracted `bin` directory to `PATH` before building:

```sh
wasm-opt --version  # wasm-opt version 127
sh scripts/build-web.sh
```

No optimization option or environment variable is needed. The build fails with
installation instructions if the optimizer is missing or has a different version;
it never silently emits an unoptimized release. Downloads are an explicit setup
step, not part of the build. The optimizer preserves the existing Wasm features
and trap semantics, replaces the output only after success, and cleans temporary
output on failure. See the
[paired performance evidence](runtime-performance.md#binaryen-postprocessing).

Open <http://127.0.0.1:8000>. The build regenerates the original licensed ISO and
its public license, then creates
`target/wasm32-unknown-unknown/release/saturn_rust.wasm` and the generated
`web/pkg/saturn_rust.js`, `saturn_rust_bg.wasm` and
`saturn_rust_compatible_bg.wasm`. The generated bindings select the first Wasm
file when the browser validates a WebAssembly tail-call instruction. Other browsers
load the compatible Wasm file with the existing instruction requirements.
Serve both files together. [WebAssembly feature status](https://webassembly.org/features/)

The last build step generates `web/service-worker.js` from the final runtime
files. After editing static assets, rerun `python3 scripts/build-service-worker.py`
and close all player windows to let an update activate. For live edits, use
the browser developer tools to bypass the service worker. Offline setup
requires HTTPS or a trustworthy loopback origin. Check **Help** for readiness.

The accelerated build uses measured branch counts with the standard compiler
arguments on Rust 1.100.0 (`0ef1bc386`). Other compiler builds and custom
`RUSTFLAGS` use the regular optimizer settings. The checked-in compressed
profile contains LLVM counters from fields 122–571 of an original guest. It
uses both SH-2s and the existing Sound and Video Workers. Generate this guest
from the repository sources.

```sh
python3 scripts/build-wasm-profile-fixture.py target/wasm-profile.hex
```

The underlying indexed LLVM profile has SHA-256
`b11ace23302b3ac0433ba96c8e2edf5a8fe90745a92f5fe14d6ae432b8172ea0`.

Git ignores the generated WebAssembly package and tracks the reproducible ISO
and its license. Rebuild after changing Rust or guest source. Serve
`index.html` over HTTP. The client needs browser support for ES modules, module
Workers, Wasm SIMD and the `wasm-unsafe-eval` CSP directive.
[Browser validation results](validation-issue-9.md)

`build-web.sh` enables `sound-worker`, which includes `video-worker`. One module
Worker owns the original Rust Machine during playback, pause and debugging;
another consumes its ordered video commands. A third Worker can own the original
Rust Sound domain between verified shared-input boundaries. It returns canonical
Sound state before input effects and completed fields. Transport failure recovers
the verified prefix locally and continues synchronously. Serve all Worker modules
alongside the other `web/` assets. Shared memory and cross-origin isolation headers
are not required.

They are used where the page is cross-origin isolated: the relaxed Sound link
and the page's input reports then travel through `SharedArrayBuffer` queues
(`web/shared-ring.js`) with the same results. A host that sends
`Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp` gets that directly. On a static
host the service worker adds the headers to the shell's document unless the
browser turned that off, and to the shell's other responses always:
`?isolate=0` turns it off and `?isolate=1` on again.
A page that is not in the state the setting asks for (a first visit, or a
forced reload, which bypasses the service worker) reloads once while nobody
has used it
([measurements](runtime-performance.md#shared-memory-on-an-isolated-page-476),
[the default](runtime-performance.md#isolation-by-default-479)).
`scripts/benchmark-player.mjs` serves an isolated page as well;
`--not-isolated` measures the message paths.

`build-web.sh` also enables `gpu`. Where the browser offers a graphics adapter
that composes generated probe scenes exactly as the software renderer does, the
video Worker composes fields on it through `wgpu` and draws them on a canvas of
its own; the software renderer remains the owner of video state and the fallback
([design and evidence](gpu-rendering-issue-470.md)). Open the player with
`?video=software` to keep the software renderer. A native host uses the same
compositor: `cargo run --release --features gpu --example gpu_compare` compares
it with the software renderer on the local graphics adapter.

The debugger's `emulator` export from `app.js` returns promises for native
operations; await their results. Independent reads can use `Promise.all` to share
an ordered batch. Input setters remain synchronous host updates. Pause waits for
already committed fields to finish without resetting the Machine.

The idle screen offers **Insert Disc** and **Select BIOS**. The media slots
sit beside the player on wide desktops and follow it on narrow screens.
Use **More → Media** to reach them directly. See the
[mobile player measurements](validation-issue-367.md).

- **Insert/Change disc** opens **My discs**. Choose a saved copy or use
  **Open local disc…** to open a multi-file picker. You can also drop files on
  the Disc slot. Choose a self-contained CHD v5 CD-ROM (cdlz/cdzl/cdfl/none, up to
  1,058,400,000 bytes), a cooked ISO (18–450,000 sectors of 2048 bytes), or a
  CUE and all its referenced BINARY tracks (up to 1,058,400,000 track bytes plus
  a 1 MiB CUE). A lone raw BIN requires its CUE. A CUE can explicitly reference
  an optional SRW1 diagnostic companion. Large images need browser memory for
  local input and the retained Wasm medium. The player restores the last saved
  selection and loads it when you select **Play**. **Clear** keeps the saved
  copy. **Remove** inside **My discs** deletes it. See [media formats](media.md).
- **Insert/Change BIOS** opens **My BIOS files**. Choose a saved copy or use
  **Open local BIOS…** for an authorized raw 524288-byte file. The player
  restores the last saved selection and waits for Play. A BIOS takes precedence
  and can boot with or without a disc. The size check cannot verify authenticity,
  region or compatibility. Pending and rejected BIOS selections block Play. If
  a saved BIOS cannot be read, reopen the original, choose another saved copy
  or use **Clear**. Clearing keeps the library and returns to BIOS-less HLE
  with the accepted disc. Removing the selected copy also clears the selection.
  Replacing or clearing the disc preserves the firmware selection.
- **Play** starts accepted media or loads and validates a saved disc selection.
  The same action becomes **Pause** while playing and **Resume** after pausing.
  **Reset** (under **More** on mobile) cold-boots accepted media and
  resumes an existing session when the advanced tools are closed. Play and
  Resume request sound during the gesture. After automatic resume, use a game
  key, the picture or touch controls. A gamepad alone may not unlock audio.
  The speaker shows **Start sound** while waiting and **Mute** once ready.
  Mute preserves the selected 0–100% volume. Use the speaker to retry and
  check **More** for problems or **Advanced** for audio diagnostics.
- **More → Keep screen awake while playing** uses the
  [Screen Wake Lock API](https://developer.mozilla.org/en-US/docs/Web/API/Screen_Wake_Lock_API)
  in secure contexts. It defaults to on and applies immediately. A browser or
  battery policy can revoke the lock. The status in More reflects the current
  request. [WebKit added Home Screen web app support in iOS and iPadOS 18.4](https://webkit.org/blog/16574/webkit-features-in-safari-18-4/).
  The browser tests use mock locks. They cannot verify physical display
  timeouts. To check on a supported Android or iOS device, set a short display
  timeout and let a muted game run without input past that interval. Repeat
  in the browser and installed app, in both orientations and fullscreen.
  Check that Pause, backgrounding and switching the option off each allow
  the screen to sleep again.
- **Fullscreen** sizes the picture to the available space with a separate
  **Exit fullscreen** action. Touch buttons remain available with safe-area
  padding. Exit returns focus to the toolbar button. **Display filter** can
  change during playback or pause. **CRT S-Video** is the default, with **Clean**,
  **CRT Composite** and **CRT RGB** also available. The player falls back to
  Clean if WebGL 2 or the shader is unavailable. See the
  [CRT design and validation](validation-issue-254.md).

See [automatic boot selection validation](validation-issue-135.md) for file-state
and race coverage, and [BIOS-only startup validation](validation-issue-101.md)
for the original synthetic firmware and guest regression oracles. Authentic BIOS menu
behavior remains unverified.

Focus the display for keyboard input: Arrows for directions, Z/X/C for A/B/C,
A/S/D for X/Y/Z, Q/W for L/R, Enter for Saturn Start. These are physical key
positions, unaffected by Shift, Caps Lock or layout. The second pad's partial
keyboard mapping uses I/K/J/L directions, U/O/P for A/B/C and Right Shift for
Start; X/Y/Z/L/R require a gamepad. Standard Gamepad input is supported on both
ports. Focus loss releases held input. Hiding the tab suspends running playback,
which resumes when you return. On coarse-pointer screens, the Player 1 touch
controller provides the same thirteen digital controls. The player starts with
**Fixed joystick** and **Slide input** enabled. In **More**, you can choose
**D-pad** or **Floating joystick** independently of slide input. A touch just
beside the pad stays neutral until you slide onto the D-pad or fixed stick.
The floating stick uses the initial touch as its center. With slide input on,
start on or near the face buttons, slide between them to switch presses and
move into a gap to release. With slide input off, only a touch starting on a
button presses it, and it stays pressed until you lift your finger. Touch,
keyboard and physical gamepad can be held together.

Every video mode is presented at 4:3, as on a television; resolution changes
do not resize the picture.

Under the player, **Debug** reveals CPU R0–R15 and special registers,
retired instructions, exceptions, pending delay target, machine state, Step,
Run (1–10000 whole machine turns), Reset and frame advance. Opening Help, Advanced or Debug releases input and pauses play. Use Resume
to continue after closing them.
Frame advancement requires a ready, paused disc or user-BIOS machine.
Sleeping/resetting CPUs retain controls when an implemented hardware event can
wake them. CPU/device faults
stop the machine until reset. Invisible registers are not updated during Play.
**Load HLE bootstrap fixture** explicitly replaces selected media with the
original debugger fixture. Reset and Run 6 yields `R0=4`, `R1=7`,
`PC=0x0600000E`; further runs stay in the BRA/NOP loop. It is not firmware.

**Cartridge** sits beside **Disc** and **BIOS** and shows **No cartridge inserted**
by default. Select **Power Memory (512 KiB)** for backup saves or **Expansion RAM
(1 MiB)** / **Expansion RAM (4 MiB)** for games that need work RAM. Select **None**
to remove an installed cartridge. A change pauses playback, releases input and
cold-boots the accepted media. Select **Resume** when ready.

**Save management** handles two whole-device raw images in ascending odd-address
order. Internal memory accepts exactly 32768 bytes and the detached or installed
backup cartridge accepts exactly 524288 bytes. The files have no wrapper or
header. A normal import pauses and commits the replacement before installing it.
Clear erases a device after confirmation. Export a copy first and use the game
or supplied firmware to format the cleared device if prompted. The HLE library
uses [SRBUP001](../src/hle/README.md#independent-backup-library).

Local storage is shared across all games and BIOS choices under the site's origin.
The player shows storage failures next to the playback status. Select **Open
Save management** to export the current RAM and clock settings or retry after
fixing permission or capacity problems. If retry restores local saves after
startup, select **Reset** to boot the selected media with the recovered data.
After a conflict, export the files you want to keep and reload to accept the
newer stored revision. You can then explicitly import individual files.
**Import clock and settings** replaces the RTC and SMEM from a validated
`saturn-clock-settings.bin` export and advances the clock by elapsed time since
export. After a successful import, select **Reset** to boot the selected media
with the imported settings. During a storage failure, **Import for
this session only** keeps imported data and subsequent console changes in
memory until reload while preserving the stored records. Changing browsers,
private browsing, eviction and clearing site data can affect availability. A
process kill can interrupt the last write.

The BIOS library stores firmware bytes, filenames and the last selection in a
separate IndexedDB database scoped to this browser and origin. Removing a copy
leaves the original file and console data intact. Browser storage can be cleared
or unavailable. Keep the original files. If a valid BIOS cannot be saved, the
player reports that it is available for the current session only.

The disc library stores original files in the Origin Private File System
(OPFS). A separate IndexedDB database keeps disc metadata and selection.
**My discs** shows copy sizes, total library storage and an estimate of free
site storage when the browser supplies one. Copies use the site's local
quota. Clearing site data can remove them, so keep the originals. If saving
fails, the accepted disc stays available for that session and the player
shows a warning. Other ROMs and traces stay in session memory.

The player stores up to 16 manual [save states](save-states.md) across games
and one automatic checkpoint in IndexedDB for this browser and origin.
Snapshots include expansion RAM when installed, shared console saves and
clock settings. They require the matching media and do not contain whole
disc images or BIOS files. Clearing site data or browser eviction can remove
them. Export manual states you want to keep and treat exports as private.

The player fetches public static runtime assets and has no
upload, network sync, analytics, CDN or automatic BIOS/game downloads. Local
media work offline after the runtime loads. Licensed sample discs in the
static tree are available for explicit use and fixture reproduction.

## Automated browser smoke test

After building `web/pkg`:

```sh
npm ci --ignore-scripts
npx playwright install chromium
node --test scripts/ci-runner.test.mjs scripts/playback-pacing.test.mjs scripts/playback-audio.test.mjs scripts/sh2-regions.test.mjs
npm run test:browser
```

On a machine with Google Chrome already installed, skip the browser download and
use `BROWSER_CHANNEL=chrome npm run test:browser`. Linux hosts may need Playwright's
documented browser system dependencies. The script starts and stops its own
loopback static server on a free port and runs the real UI/Wasm in a headless
browser mounted at `/saturn-rust/`, matching the GitHub project page. It rejects
unexpected files or links in `web/` before upload and checks nonempty runtime
assets, HTML/CSS/JS/Wasm responses and MIME types, stylesheet loading and Wasm
initialization. It checks fixture results, controls, invalid run counts,
missing/invalid BIOS, synthetic reset vectors, visible execution faults,
reset/mode transitions, offline execution and the absence of requests carrying
BIOS/disc data. Run `npm run test:browser -- --group=pwa` for the focused
installability, offline guest, wake lock lifecycle and release update checks. The `biosLibrary`
group checks keyboard and mobile picker
behavior, deduplication, guest execution after BIOS restore, clear and removal,
and recovery from missing data and failed writes. The `discLibrary` group
checks original ISO, CHD and CUE files in OPFS, metadata-only startup and listing,
guest playback, copy sizes, deduplication, bounded copying, deletion and fallback
when storage fails. The external startup group also verifies live insertion of
a saved disc with the cover open. See [Issue #275 validation](validation-issue-275.md).
The shared trace boots an ISO
through Wasm, drives two distinct keyboard sequences, verifies guest-written
position/score/completion/update counters and Canvas pixel differences,
completes and restarts, rejects malformed
local discs, checks overlapping-file, cancellation and replacement races, and
loads a local ISO offline. It uses
only original licensed guest content and no Sega firmware. It also checks the
idle player, keyboard and touch media actions, multi-file CUE drops, Help focus
return, fullscreen at emulated phone/tablet sizes, Web Audio gain and
guest-visible multi-touch input. It also checks advanced disclosure,
CPU/media/diagnostic preservation, pause and held-key release, hidden register
updates, loading/view races, player Reset and Debug frame advancement. At
the hardware boundary it also executes an original backup/port-2 guest as a
synthetic ROM and temporary local ISO, checks local backup import/export bytes,
reset retention, rejected/read-failing imports and stale-read cancellation,
second-pad input release and same-origin save recovery. It also executes the original
dual-SH-2 ROM, checking independent CPU registers/stacks, shared guest computation,
FRT IRQ/capture results, two slave starts/stops, master NMI and a visible sticky
slave exception-entry fault. At
1440×900, 768×1024 and 390×844 it asserts native canvas dimensions, rendered 4:3
ratio, pixelated scaling, no document horizontal overflow and reachable controls
in Play, Debug and expanded settings (including a selected BIOS).

The test exercises actual Fullscreen API entry/exit and focus restoration when
the headless browser allows it, and reports the path taken. It always checks
unavailable feedback and, when the API is enabled, a deterministic rejected
request. Responsive checks use Chromium desktop viewports and emulated touch
phones and tablets, including rotation, fullscreen and safe-area insets. CDP
touch input drives the virtual controller and checks the guest's SMPC reports.
This evidence is scoped to Chromium emulation. Nonzero exit means failure.
See [Issue #257 validation](validation-issue-257.md#browser-evidence) for the
tested configurations and input coverage.

## GitHub Pages

The [Browser Pages workflow](../.github/workflows/pages.yml) uses stable Rust,
the committed Cargo/npm lockfiles, matching `wasm-bindgen-cli 0.2.129`, Binaryen 127, and
`scripts/build-web.sh`. The independent `native` job checks every registered
fixture and runs formatting, build, tests and native Clippy. The test profile
uses optimization level 3 while retaining debug assertions and overflow checks.
The independent `wasm` job builds Wasm once, runs Wasm Clippy and retains the immutable
`web-build` artifact. Its bindgen CLI cache has one exact version/OS/architecture
key, no fallback keys, and the existing build always verifies CLI version
0.2.129. Binaryen is installed from its pinned Linux release archive with a
checked SHA-256; the build always verifies optimizer version 127 and runs `-O4`.
The browser tests and Pages publication consume that same optimized artifact.
A cold cache performs the original locked install. Two `browser` matrix jobs
download that same artifact. `shared` runs the dependent UI trace followed by
`chd`, `cdStream`, `externalStartup`, `scspMvol` and `largeMedia` (35 groups
total). `scenarios` runs the other 44 modules,
including `biosLibrary`, `discLibrary` and `pwa`. Every independent module receives a fresh browser
context. Both jobs use Chromium. Runner regression tests execute once in `shared`.
The retained `build` status depends on native, Wasm and **both** browser jobs.
Its always-run first step explicitly fails on any failed, skipped or cancelled
dependency, so a skipped aggregate cannot appear as a green required check.
It then rejects missing/duplicate/failed groups or shard reports, stale revision IDs,
and a SHA-256 digest that does not match every tested artifact byte and path.
On main pushes only, `site` waits for all those jobs and uploads that same
artifact; `deploy` still checks current main. PRs cannot publish. Main runs are
serialized and superseded PR validation can be canceled.

The direct `npm run test:browser` command runs **all 79 registered groups** with
at most two independent Node/Chromium process trees. Each owns its loopback
server, browser contexts, media and console storage. The scenario shard creates a fresh
context for each module and closes it before the next; the shared UI trace
retains its original order and page lifecycle. No callbacks run concurrently on
a shared page. CI uses separate Ubuntu 24.04 runners for the two browser shards;
at most three validation runners overlap (native plus two browsers). Each shard
has a 20-minute failure timeout (60 minutes for raw transport), with no retries
or performance pass threshold.

```sh
# Complete parallel suite (default), with coverage/artifact aggregation:
npm run test:browser
# Complete original single-process order, useful for parity and fallback:
npm run test:browser -- --serial
# Reproduce one independent module, including all of its assertions:
npm run test:browser -- --group=scspMvol
# Shared UI groups have ordering dependencies; reproduce the whole trace:
npm run test:browser -- --shard=shared
# Run the remaining independent modules, each in a fresh context:
npm run test:browser -- --shard=scenarios
# Original lossless/raw protocol fallback, also running the complete suite:
BROWSER_TRANSPORT=raw npm run test:browser -- --serial
# Repeat both complete modes with raw logs, CPU time and sampled tree RSS:
python3 scripts/measure-browser.py target/ci-profile/comparison 3
python3 scripts/ci-time.py native-tests cargo test --locked
```

`BROWSER_TRANSPORT=compact` remains the default lossless numeric-array transport.
Neither mode changes emulation, guest clocks, operands, expected pixels/PCM or
fixture data. `scripts/browser-groups.json` is the required group inventory and
`scripts/browser-shards.json` maps each group to one shard.
Unknown selections fail. Single-group selection is available for all 49
independent modules; dependent UI groups deliberately stay in `shared`.

Timings are always printed, including on failure. `BROWSER_GROUP_START` identifies
the active group even if a worker crashes or times out; `BROWSER_TIMING` reports
group segments, `BROWSER_MANIFEST` aggregates them, and `BROWSER_TOTAL` reports
shard duration and required group count. Replicated startup is marked `setup`
in the scenario worker and is excluded from coverage, but its assertions still
run and its duration is included. `BROWSER_SUITE` measures the executed parallel
wall time. `BROWSER_OPERATIONS` separates page initialization, polling, assertion
methods and evaluate wall/browser time; these inclusive measurements must not be
summed as CPU percentages. `BROWSER_WASM` measures guest stepping, frames, reset,
media and frame/audio reads on each instrumented page. `CI_TIMING` records stage
commands and `NATIVE_TIMING` records each native harness's duration.

To reproduce the CI report barrier locally:

```sh
npm run test:browser -- --shard=shared --report=target/browser-results/shared.json
npm run test:browser -- --shard=scenarios --report=target/browser-results/scenarios.json
node scripts/browser-suite.mjs --verify target/browser-results
```

Reports are written only after successful coverage validation and cleanup, and
bind the run to its Git revision and exact `web/` content. A previous report is
removed before a worker starts. No rebuild or asset modification is allowed
between validation and aggregation. When running native fixture checks and
`build-web.sh` concurrently, use separate source checkouts as CI does: both
commands access generated homebrew media, so different Cargo target directories
alone do not isolate them. The default full command uses a new temporary
report directory so stale local results cannot satisfy it. Worker exit codes,
rejections, signals, timeouts and absent reports all fail the full command.
The Pages dependency barrier also fails closed on required job cancellation.
See [performance evidence](ci-performance.md) for actual measurements, resource
cost, remaining bottlenecks and the unexecuted hosted verification requirement.

One-time administrator setup may be required: **Settings → Pages → Build and
deployment → Source: GitHub Actions**, with Actions and deployments permitted.
The workflow does not enable Pages itself. The expected URL is
<https://takahirox.github.io/saturn-rust/>; it is not live until Pages is enabled
and the first successful deployment completes. On failure, inspect **Actions →
Browser Pages** and the `github-pages` environment, correct the failing build/test
or repository setting, then push a fix or rerun the latest `main` workflow.
The existing relative asset URLs and `wasm-unsafe-eval` CSP work at the project
prefix; no custom domain or backend is required.

Issue #17 requires no human post-merge verification. Mandatory checks run before
merge using native/Wasm tests and the headless browser against the same static
assets under `/saturn-rust/`. An optional automated deployed-site smoke check may
report publication defects after merge; it is not an approval/closure gate.
Local results do not prove a production deployment succeeded. Updating a draft
implementation PR does not publish or verify a new live revision.

The hosted build supports Star Collector and the documented synthetic diagnostic
subsets, including SCU DSP/DMA/interrupts, MC68EC000/direct SCSP PCM, SMPC
RTC/INTBACK and NTSC raster timing. The original game has no soundtrack; a
bounded AudioWorklet path plays emulated PCM when explicitly enabled. External
BIOS mode supports local/private firmware-only Play and reset-vector stepping
but does not promise a Sega BIOS splash screen or game boot. No proprietary BIOS/security
code or commercial disc is distributed. See [architecture](architecture.md) and
[game license/provenance](homebrew-provenance.md).

The original sound and SMPC fixture builders use the existing original SH-2
assembler plus literal independently authored 68k encodings, with the adjacent
MIT license. Their native/browser tests assert computed stereo samples, 68k timer
IRQ/RTE, RTC/SMEM status, timed INTBACK/SCU IRQ and digital/analog packets. The
browser suite enables the real AudioWorklet via a click and checks nonzero render
instrumentation, drain/underflow, mute and suspended-context feedback. Synthetic
Gamepads exercise two independent ports and focus release. These fixtures are
diagnostics and do not replace the two required original demonstration discs.

Explicitly select `web/prism-courier.iso` locally and select **Play** to run the
original MIT-licensed VDP1+VDP2+SCSP disc.
Steer the cyan prism through the red barrier's gap to the green dock; collision
turns the banner red, delivery turns it green, and Enter/Start restarts. The
separately executing 68k supplies a computed stereo tone. The source,
license, reproducible SHA-256 and guest contract are in its
[README](../homebrew/prism-courier/README.md). The native and browser suites now
test this disc's pixels, VDP1 IRQ, input, loss/win/restart, 68k computation and
nonzero stereo; the browser also verifies real Canvas and AudioWorklet delivery.
Mutating its original texture changes native and Wasm pixels. This is the first
required new demonstration; the hardware exerciser disc remains required.

When the display has focus, the first two connected Gamepads take free ports;
a connected pad keeps its port when another disconnects. Standard buttons
0/1/2/3/4/5/7/6/9 map to A/B/C/X/Y/Z/L/R/Start and buttons 12–15 to directions.
Standard-mapped Gamepads with at least two axes expose a 3D-pad ID16 report:
X/Y are bounded to the circular stick range, and buttons 7/6 supply independent
right/left analog trigger levels. The emulated controller applies the documented
trigger hysteresis. Other mappings retain the ID15 X/Y/Z joystick report. Axis
levels map from [-1,1] to [0,255]; missing Z is zero. Focus loss/pause releases
buttons, centers X/Y and sets triggers/Z to zero. Keyboard controls remain independent.


The original BSC and four-layer tile fixtures also execute in native and browser
Wasm checks. They cover BCR1 processor identification, refresh interval IRQ/RTE,
module stops, NBG0–3 pattern names/characters and actual Canvas output. The
builders above verify the committed source/hex; license and reproducible ROM
hashes are recorded in the [conformance matrix](hardware-conformance.md#additional-original-review-fixtures).

The original advanced-video and direct-controller fixtures also execute in native
and browser Wasm checks. They cover guest-created RBG0 matrix/coefficient data,
line scrolling, line-window composition and changed matrix pixels on the actual
Canvas, plus both ports' clock-delayed analog handshake/ID/data and changed axis
input. Their reproducibility commands are listed above; licenses, hashes,
implementation and limitations are in the [conformance matrix](hardware-conformance.md#original-advanced-video-and-controller-fixtures).


Hardware Lab is the original mixed-track diagnostic in
[homebrew/hardware-lab](../homebrew/hardware-lab/README.md). Select the three
`web/hardware-lab` CUE/ISO/audio files together in **Select disc**. It computes
slave SH-2, SCU DSP and runtime CD/FIFO/DMA/IRQ results, starts the independent
68k sound guest, uploads/executes its SCSP effects program, mixes CD-DA through
the effects path, displays the advanced VDP2 scene and
increments backup RAM on controller-driven restart. Native and browser checks
assert those results, exact wet stereo/changed-coefficient results, changed-sector
checksums and changed-audio buffers; the
browser exercises the actual Canvas/AudioWorklet path and missing-file rejection.
Full SCSP synthesis/DSP conformance and the other mandatory Issue #17 criteria
are still required. CI also verifies the original independent HLE
slave reset trampoline; external BIOS mode never installs that trampoline.


The original slot-synthesis and dual-rotation fixtures also run natively and in
browser Wasm. The 68k programs FM, TL and amplitude/pitch LFO, with independent
stereo expectations, guest-operand mutations, internal noise/zero sources and
production AudioWorklet delivery. The SH-2 RBG1 guest writes VRAM-B0 characters,
VRAM-B1 pattern names and both matrices; tests assert dual-layer pixels, changed
parameter-B pixels and actual Canvas output. Both fixtures are original MIT
content, reproducible using the builders listed above. Timed envelopes, full
video timing and the other mandatory umbrella requirements remain pending in the
[conformance inventory](hardware-conformance.md).

The original gradation and two-way-cache fixtures run in native and browser Wasm
checks. The gradation guest writes both bitmaps, palettes and CCCTL through MMIO;
tests compare top/second-screen filtering, changed controls, repeated reset and
actual Canvas pixels. The cache guest executes from P1, verifies RAM ways0/1
cannot satisfy cache tags or receive cache-hit writes, and mutates guest source
operands. The builders listed above reproduce both original MIT-licensed ROMs;
[the conformance entries](hardware-conformance.md#gradation-and-cache-refillram-implementation)
record primary specifications, hashes, evidence and remaining deviations.

The original PCM read and PCM/EG/noise arbitration guests run in native and browser
Wasm checks. The 68k changes actual waveform RAM between the two retained
interpolation operands; the SH-2 separately times internal DMA with 32 PCM voices,
maximum attenuation and noise. The browser verifies the arithmetic midpoints,
FRT bounds, mutations, repeated boots, omitted-KEYON silence and production
AudioWorklet output. Reproduce both with the PCM builder listed above; source,
license and primary-specification evidence are linked in the
[PCM conformance entry](hardware-conformance.md#separately-retained-pcm-operands-and-sound-memory-ownership).

The SCSP clock builder also reproduces the original repeated-effect-store guest.
Its 68k-uploaded DSP program overwrites positive, negative and zero effect
register values and computes separate left/right samples. Native and browser
checks include three operand pairs, an omitted-store control, cold resets and
production AudioWorklet delivery. The [effect-store conformance entry](hardware-conformance.md#scsp-effect-register-store-semantics)
links the primary rule, source, license, hash and deadline vectors for all sixteen
registers.

The original MVOL fixture builder also reproduces mixed data/audio media outside
`web/`. Its SH-2/68k guest and executing DSP run natively and in production browser
Wasm, with independent stereo expectations for isolated and combined sources,
intermediate global gains, mute/resume continuity and AudioWorklet delivery.
See the [numerical contract](scsp-mvol.md) and [validation record](validation-issue-29.md).


The original CPU sound-memory fixture also runs natively and in production Wasm
under `/saturn-rust/`. A real SH-2 DMAC fills sound RAM subject to an independently
bounded 512-cycle DRAM budget; a separately executing 68k reads the shared data,
changes PCM waveform words and runs a half-gain DSP. Tests assert guest records,
three operand pairs, omitted DMA start, repeat boots and actual AudioWorklet
rendering/underflow/blocked feedback. See the
[transaction contract](scsp-cpu-memory.md) and [validation](validation-issue-41.md).


The original video-write guest runs the same bytes on both SH-2s and their
on-chip DMACs in native Machine tests and production browser Wasm. It computes
readback/FRT records and performs a timed CRAM longword whose separately
published words render a two-dot black interval between old blue and new
red/green. Changed operands, omitted writes, repeated cold boots, native
advancement chunks and actual Canvas pixels are checked. Reproduce it with
`python3 tests/fixtures/build_video_writes.py --check`; see the
[transaction contract](sh2-video-writes.md) and [validation](validation-issue-43.md).


The original slave-raster diagnostic starts the slave with SMPC, installs normal
IRL autovectors and computes separate HBlank/VBlank records through actual
SLEEP/exception/RTE execution. Native and production Wasm checks include re-entry
within a blank, changed arithmetic, SR masking, omitted startup and repeated cold
boots. The fixture reproduction command above is registered in CI; see
[Issue #47 validation](validation-issue-47.md).

The original DMA-startup mixed-disc diagnostic runs natively and in production
Wasm under `/saturn-rust/`. Its SH-2 performs finite overlapping bitmap writes
while Timer0 requests CD-FIFO-to-video DMA, computes source/readback records and
executes the DMA-end handler. Tests include changed operands, omitted trigger,
repeated cold boots and actual Canvas output. Reproduce its source and media with
`python3 tests/fixtures/build_dma_startup.py --check`; see the
[startup contract](scu-dma-startup.md) and [validation](validation-issue-51.md).

The original ordinary MOV store guest runs on both SH-2s in native Machine and
production browser Wasm. It measures warmed alignment/dependency kernels, checks
readback and exchanges a shared-data acknowledgement through guest stores/loads.
Reproduce its source/bytes/hashes with
`python3 tests/fixtures/build_sh2_store.py --check`; see the
[store stage contract](sh2-store-pipeline.md) and
[Issue #63 validation](validation-issue-63.md).


The original sampled-VBE fixture is reproduced by
`python3 tests/fixtures/build_vdp1_vbe.py --check` (registered in
`scripts/check-fixtures.sh`). The existing required `videoTransactions` browser
group executes the same bytes as native Machine, including actual SCU raster
interrupts, FRT measurements, guest framebuffer checksums, changed operands,
omitted enable, repeated boots and production Canvas output. See the
[timing reconciliation](vdp1-vbe-timing.md) and
[Issue #65 validation](validation-issue-65.md).


The original [IF/ID guest](sh2-fetch-pipeline.md) is reproduced with
`python3 tests/fixtures/build_sh2_fetch.py --check` and runs as the required
`sh2Fetch` browser scenario. The current inventory is 66 groups (30 shared,
36 independent scenarios), and the fixture registry contains 95 commands;
older inventory counts above describe earlier records.


The original level7 rearm fixture is reproduced with
`python3 tests/fixtures/build_m68k_irq.py --check`, registered in
`scripts/check-fixtures.sh`. Its native Machine tests and required `m68kReset`
browser group run the same SH-2/68k bytes, guest-computed SR/PC/result/count
records, omitted-clear/assertion controls, changed operands and cold boots. See
[the retained input contract](m68k-interrupt-input.md) and
[Issue #71 validation](validation-issue-71.md). The registry now contains 95
commands; the browser inventory remains 66 groups.

The original HDTV/31 kHz command and automatic-erase diagnostics are reproduced
by `python3 tests/fixtures/build_vdp1_hdtv.py --check`, registered in
`scripts/check-fixtures.sh`. Identical native/browser bytes supply real VDP1
commands, guest checksums/status/IRQ, all four exclusive sprite outputs and exact
VBE-clear erase boundaries. The required `videoTransactions` group checks
production Canvas pixels, changed operands, omitted draw and cold boots. The
registry now has 96 commands; the browser inventory remains 66 groups. See the
[mode contract](vdp1-hdtv.md) and [executed validation](validation-issue-73.md).


The original timed R–W diagnostic is reproduced with
`python3 tests/fixtures/build_cd_rw.py --check`, registered in
`scripts/check-fixtures.sh`. Its guest enables decoding, handles SCDQ/A-bus and
DMA-end interrupts and computes pack word/checksum/sequence/error records using
CPU and SCU DMA transfers. Native and the required production `cdRw` browser
group execute identical media, changed/omitted/corrected/error controls and cold
boots. Local CUE selections can include an explicit `.srw` companion using
`REM SATURN_RW "filename.srw"`; select it with all track files.
See the [representation and timing contract](cd-rw.md) and
[validation](validation-issue-75.md). The current inventory is 97 fixture commands
and 67 browser groups (30 shared, 37 scenarios); no publication gate is removed.

The original MIT timed interrupt guest is reproduced with
`python3 tests/fixtures/build_interrupt_entry.py --check`. Its native Machine test
and required `interruptEntry` browser group execute identical bytes, compare
primary-derived FRT timestamps and saved PC/SR, return on both CPUs, and exercise
master SCU DMA vector acquisition with timing/source and omitted-trigger controls.
See the [phase contract](sh2-interrupt-entry.md) and
[validation record](validation-issue-81.md).


The original BIOS-initialization/no-media software-startup fixture is reproduced
by `python3 tests/fixtures/build_bios_initialization.py --check` and runs inside
the required `externalStartup` browser group. It executes shared MMIO, DMA, DSP,
68000 clear-loop acknowledgement and CD WAIT/periodic NODISC checks with identical
native/Wasm bytes. See the [contract](bios-startup.md) and
[validation record](validation-issue-113.md). That validation covered the
106-command fixture registry and the then-current 74 browser groups.
