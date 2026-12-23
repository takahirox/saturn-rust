# Issue #363 mobile player validation

## Picture and controls

Measured in Playwright 1.58.2 with Chromium Headless Shell 145 on macOS arm64.
The links show the repository's Prism Courier running with Clean selected.
Measurements are the visible canvas rectangle in CSS pixels, rounded to the
nearest pixel. The last two rows use the same full-window fallback with
44 px left and right, 14 px top and 20 px bottom insets.

| Capture | Viewport | Picture | Touch controls |
| --- | --- | --- | --- |
| [Desktop](issue-363/desktop.png) | 1280×720 | 749×562 | Off by default, media on the right |
| [Portrait](issue-363/portrait.png) | 390×844 | 366×275 | D-pad below |
| [Short landscape](issue-363/landscape.png) | 568×320 | 260×195 | D-pad on the left |
| [Native fullscreen](issue-363/fullscreen.png) | 844×390 | 437×328 | Fixed joystick |
| [Full window with insets](issue-363/insets.png) | 568×320 | 200×150 | Fixed joystick |
| [Same window with pads hidden](issue-363/hidden.png) | 568×320 | 315×236 | Hidden via More |

The 4:3 picture grows until it hits a width or height limit. Hiding pads
can free space without changing picture size when the other dimension
already limits it. Start shares the right shoulder row. On touch or below
1100 px, More opens a scrollable native dialog with Reset, audio and filter
controls. A blocked audio prompt or an error can use additional space.

The existing layout checks also exercise 320×568, 768×1024, 480×320,
500×320, 540×320 and 1440×900, including rotation and fullscreen.
They check hit testing, disjoint rectangles, aspect and 44×44 or larger
Saturn targets. Below 410 px of usable landscape width the pads move
under the picture. Below 248 px the two clusters stack. Exceptionally
short or narrow windows can require scrolling to reach all actions.

## Interaction evidence

- [Digital input](../scripts/digital-input.mjs) drives captured touch
  sequences through the production player and reads active-low SMPC INTBACK
  bytes from the original polling guest. Both sticks engage at 12 px and
  release below 8 px. A sweep of both sides of all eight sectors found
  and verified the fix for an angle wraparound at Left. Guest tests cross
  a boundary from both sides, drag beyond the pad and combine diagonals with
  A, L and Start. The guest keeps its digital device ID. Existing coverage
  includes all buttons, lost capture, cancellation, rotation, focus loss,
  fullscreen and both physical controller ports via the Gamepad API mock.
  More and direction changes release held input. Lifting A under an open
  menu must leave Reset untouched.
- [Mobile player](../scripts/mobile-player.mjs) checks the settings round
  trip, invalid values and JSON, unavailable local storage, automatic and
  explicit persistence requests, grant, prior grant, denial, exceptions
  and unavailable APIs. A separate race probe resolved the initial status
  after three concurrent requests and observed a single permission call. It checks normal and expanded pad visibility,
  safe areas, keyboard access, event cancellation, native slider input,
  scrolling and mouse selection of Help and a real BIOS validation error.
  The shared smoke trace also exercises rejected fullscreen requests.
- [Offline player](../scripts/pwa.mjs) checks the explicit pad choice and
  floating style on offline reopen and after an update. The generated
  shell inventory includes both new modules. Release hashing, activation
  and media storage use the existing paths. In a separate 568×320 touch
  context I opened Prism Courier, chose Floating and Clean, hid the pads
  and closed the page. With the context offline a fresh page restored the
  disc and all three choices and reached Running. The normal page's picture
  width increased from 259.6 to 269.3 px when hiding the pads.

## Pacing

Compared the 42ef1db web sources with this change using the same optimized
Wasm package, the original runtime-loop guest and the repository benchmark.
Ran baseline, change, change, baseline with the following options, using
`--web` to select each source directory.

```sh
node scripts/benchmark-player.mjs --web web --pkg web/pkg --display-filter clean --warmup 90 --fields 120 --runs 2
```

| Sources | Fields/s per run | Window p95 gaps | Peak pending frames |
| --- | --- | --- | --- |
| 42ef1db | 59.78, 59.82 | 18.0–18.4 ms | 2 |
| Updated | 59.91, 59.85 | 18.0–18.1 ms | 2 |

All 960 measured fields were drawn with zero gaps over 33.4 ms. These
short paced runs check for regressions on this fixture. They do not measure
maximum throughput or establish physical phone performance. All new logic
runs on initialization or events, outside presentation and gamepad polling.

## Local checks

- Fixture registry, Rust formatting and locked native build passed. The
  workflow's all-features native tests passed (1,647 tests), as did its
  all-features native and Wasm Clippy commands with warnings denied. The
  separate default-feature Clippy command in setup reported unused
  `keep_slave_strobe` and `yields` in unchanged Rust code.
- `sh scripts/build-web.sh` passed with wasm-bindgen 0.2.129 and Binaryen
  127. The 34 runner, pacing, audio and SH-2 JavaScript tests passed.
- Both CI browser shards passed. The shared trace covered 35 groups
  including playback, audio, live CD exchange, large media, Reset and
  Debug. The scenarios shard covered 44 groups including CRT, cartridge,
  save import/export, BIOS and disc libraries, offline and update tests.
  `npm run test:browser -- --verify target/browser-results` verified all
  79 groups against the same web artifact. Initial runs exposed a
  synthesized Reset click on touch release and stale test assumptions
  about inline controls. The final checks exercise the corrected behavior.
- Playwright's browser installer stalled during extraction. I unpacked
  the pinned Chromium Headless Shell archive locally. After intermittent
  page initialization timeouts with Python 3.13's static server, the
  complete checks used Python 3.15.3. No browser or server changes are
  needed in the published player.

## Remaining verification

Headless touch emulation does not establish physical Android or iOS gesture
behavior, Bluetooth feel or installed-app behavior. The headless browser
did not expose standalone display mode during the offline check.

After merge, confirm the Pages deployment succeeds and record its deployed
revision. On the published player, use an authorized sample disc to check
portrait and landscape layout, all three direction controls, hide/show,
preference restoration and offline reopen. Follow the
[post-merge defect lifecycle](development-flow.md#6-perform-required-post-merge-verification-if-any)
if a regression is reproduced. Deployment and published-site checks remain
pending.
