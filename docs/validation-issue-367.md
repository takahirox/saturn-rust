# Issue #367 · Saturn player layout

## Picture measurements

I used the same optimized Wasm package and original Prism Courier ISO with
the web sources from `3e813a0` and this change. Playwright 1.58.2 ran Chromium
Headless Shell 145 on macOS arm64 with the Clean filter and device scale 1.
Each link shows a running normal window. Dimensions come from the visible
canvas bounding rectangle in CSS pixels. Parentheses give approximate area
in thousands of CSS px². Desktop starts with pads hidden. Phones start
with the D-pad visible.

| Usable viewport | Before | After | Change in area |
| --- | --- | --- | ---: |
| 1280×720 desktop | [749.3×562](issue-367/before-1280.png) (421.1) | [749.3×562](issue-367/after-1280.png) (421.1) | 0% |
| 390×844 portrait | [366×274.5](issue-367/before-390.png) (100.5) | [390×292.5](issue-367/after-390.png) (114.1) | +14% |
| 844×390 | [362.7×272](issue-367/before-844.png) (98.7) | [520×390](issue-367/after-844.png) (202.8) | +106% |
| 640×360 | [322.7×242](issue-367/before-640.png) (78.1) | [360×270](issue-367/after-640.png) (97.2) | +24% |
| 568×320 | [259.6×194.7](issue-367/before-568.png) (50.5) | [288×216](issue-367/after-568.png) (62.2) | +23% |
| 480×240 | [162.7×122](issue-367/before-480.png) (19.8) | [200×150](issue-367/after-480.png) (30.0) | +51% |
| 480×286 inside 568×320 | [200×150](issue-367/before-568-safe.png) (30.0) | [200×150](issue-367/after-568-safe.png) (30.0) | 0% |

The inset case applies 44 px on each side, 14 above and 20 below. The
old 480×240 page scrolled 60 px when Play brought the stage into view.
The new mobile stage starts at the top. At 844×390 the gain over the
[old native fullscreen](issue-367/before-844-native.png) is 41%.

### Matching conditions

I held viewport and insets fixed while entering native fullscreen, exiting,
then disabling the fullscreen API to exercise the full-window fallback.
The two expanded modes agreed before and after. In each cell the first
size is **pads shown** and the second is **pads hidden**. All three new
phone modes agreed on picture and control positions. The centered 4:3
picture has the entire usable height available in landscape. Shorter
pictures reflect the width left between the controls.

| Usable viewport | Previous normal | Previous expanded | New normal, native and fallback |
| --- | --- | --- | --- |
| 390×844 | 366×274.5 both | 374×280.5 both | 390×292.5 both |
| 844×390 | 362.7×272 both | 437.3×328 both | 520×390 both |
| 640×360 | 322.7×242 both | 344×258 / 397.3×298 | 360×270 / 480×360 |
| 568×320 | 259.6×194.7 / 269.3×202 | 272×204 / 344×258 | 288×216 / 426.7×320 |
| 480×240 | 162.7×122 both | 184×138 / 237.3×178 | 200×150 / 320×240 |
| 480×286 | 200×150 / 234.7×176 | 200×150 / 314.7×236 | 200×150 / [356×267](issue-367/after-568-safe-hidden.png) |
| 260×568 inside 320×568 | 260×195 both | 260×195 both | 260×195 both |

Desktop keeps the adjacent slots in normal mode. With pads explicitly shown
the normal desktop picture measures 672×504, previously 688×516. The equal
gutters accommodate the wider shoulders and separate Start row. Desktop
native and fallback both measure 880×660 with and without pads, previously
877.3×658. The inline toolbar remains below the desktop picture.

### Controls and limits

- Directions and face buttons stayed 44×44. Shoulders went from 64×44 to
  72×44 and Start from 68×44 to 72×44. Start has its own row with 8–18 px
  clearance below the faces. Mobile Play measures 72×44 (60×44 with pads
  hidden in landscape), More about 46×44, mute and fullscreen 44×44.
  The previous landscape Play and More measured 80×44 and about 59×44.
  Volume now stays inline at 390×844 and in 320 px or taller landscape
  gutters. Shorter gutters with pads and portrait widths below 340 px
  put the same slider in More.
- The media panel intentionally follows the mobile stage in page flow.
  Below 432 usable landscape pixels the groups move below the picture.
  Below 240 px of width they stack. The 480×240 window with all four
  simulated insets left 392×206, so the 372 px stage required scrolling.
  Landscape gutters also allow scrolling below 240 px of usable height
  with pads. Long warnings can scroll separately under the picture.
- The [empty picture](issue-367/after-390-empty.png) opens the existing
  libraries. The More dialog links to the media slots and tools. Its
  panel links are the compact location for #364's manual save/load entry
  when available. This revision has native save management in Advanced
  and no save-state or auto-resume changes.

## Browser evidence

Headless Chrome 159 launched with a temporary profile and `--app` on
the localhost project path. The page matched `(display-mode: standalone)`
and Chrome reported no installability errors. I opened both libraries in
native fullscreen, chose Prism Courier and verified that Play was still
required. Standalone matched both pad columns above at 390×844, 844×390,
640×360, 568×320, 480×240 and the inset 568×320 case. An
[offline reload](issue-367/standalone-offline.png) came from the service
worker, kept the hidden pads and stored disc, and reached Running at
356×267 after Play. This exercises a standalone browser window. OS
installation, physical notches, touch comfort, Android/iOS browser chrome
and Bluetooth controllers remain untested.

[Player layout checks](../scripts/play-ui.mjs) compare normal and native
fullscreen and test control bounds, hit testing, disjoint rectangles and
Start clearance. [Mobile player checks](../scripts/mobile-player.mjs)
exercise the empty actions, both toolbar placements, keyboard access, focus,
inset geometry including fallback, preference restoration, selection,
rotation, browser-height changes, scrolling and recovery. A separate sweep
of the eight viewports above, both pad choices and three modes found no
clipped or overlapping gameplay targets in 48 final layouts.

The initial runs exposed outdated assumptions about the audio controls and
a race when rotating back from fullscreen. Landscape placement now follows
the CSS viewport and container directly. The resize observer moves the
single volume control when necessary. The [polling guest](../scripts/digital-input.mjs)
checks guest-visible controller reports through simultaneous touches,
diagonals, all three styles, rotation with held input, fullscreen, keyboard
and simulated Gamepad API changes.

In a separate 568×320 touch run I selected the repository's original
`bios-only.hex` loop through Select BIOS in native fullscreen and chose
Play. More → Media returned focus to the slots. I opened the cover and
inserted Star Collector while running, then exchanged it for Prism Courier
while paused from full-window mode. Each insertion left the cover open
until I closed it. The running and paused states survived their respective
exchanges. Help, Advanced and Debug from More each paused playback and
left Resume available after closing.

## Playback comparison

I used the original runtime-loop guest with the same optimized package
in baseline, change, change, baseline order. Local suites were also
running. Each invocation used two consecutive measurement windows.

```sh
node scripts/benchmark-player.mjs --web web --pkg web/pkg --display-filter clean --warmup 90 --fields 120 --runs 2
```

For baseline runs, `--web` selected a copy of the original web sources.

| Sources | Fields/s | Window p95 gap | Gaps over 33.4 ms | Peak pending frames |
| --- | --- | --- | ---: | ---: |
| 3e813a0 | 59.83, 59.82 | 17.9–18.1 ms | 1 | 2 |
| Updated | 59.82, 59.88 | 18.0–18.2 ms | 0 | 2 |

All 960 measured fields were drawn. These short paced runs showed no
consistent throughput or queue regression. They do not measure maximum
speed or physical phone performance. The change leaves field presentation,
emulation, worker topology, pacing, media and storage formats unchanged.

## Local checks

- The fixture registry, Rust formatting, locked native build, all 1,647
  all-features native tests and all-features Clippy for native and
  `wasm32-unknown-unknown` passed with warnings denied.
- `sh scripts/build-web.sh` passed with wasm-bindgen 0.2.129 and Binaryen 127.
  I regenerated the offline inventory with `python3 scripts/build-service-worker.py`
  after the UI edits. All 34 JavaScript tests passed.
- Playwright stalled extracting the browser, so I unpacked its downloaded
  Chromium Headless Shell archive locally. The final shared shard passed
  35 groups and the scenarios shard passed 44, including CRT, console
  saves, both media libraries, offline reopen and update activation.
  `npm run test:browser -- --verify target/browser-results` verified both
  reports against the same web artifact.

## After merge

Confirm the merge-triggered Pages deployment succeeded and record its
revision. On the deployed player, repeat matched normal/fullscreen geometry,
touch styles and hide/show, media selection and live exchange, then reopen
offline with authorized media. Record measurements and limitations and
follow the [post-merge defect lifecycle](development-flow.md#6-perform-required-post-merge-verification-if-any)
for any reproduced defect. These checks are pending.
