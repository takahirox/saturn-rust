# saturn-rust

An independently implemented Rust SH-2 interpreter and minimal Saturn devices,
compiled to WebAssembly. Open the [saturn-rust player](https://takahirox.github.io/saturn-rust/),
insert an authorized local disc or BIOS, then select **Play**.

## Install and play offline

Installation is optional. On Android, choose **Install app** or **Add to Home
screen** in the browser menu. In Safari on iPhone or iPad, choose **Share →
Add to Home Screen** and enable **Open as Web App** if offered. On desktop,
use **Install** in the address bar or browser menu where available.

Open the player online in the app or browser you plan to use. Wait for
**Help → Ready for offline use**, then check that your authorized media is
available locally. The offline cache contains only the player. Updates take
effect after you close all player tabs and windows and reopen it.

The app shares libraries and saves when it uses the same site storage as the
browser. Some platforms, including iOS and iPadOS, can give a Home Screen app
separate storage. You may need to reopen your files and import exported saves.

Where supported, the player automatically requests persistent storage when
you play or reset, import media or saves, save a state, or retry local storage.
It checks for permission first and asks at most once per page load. The browser
decides for the entire origin, including other projects hosted there. Play and
local saving still work on a best-effort basis without permission.

Persistence reduces the risk of automatic eviction but cannot guarantee
retention. Clearing site data can erase offline files and saves. Keep your
original media, export save states, and back up console data under
**Advanced → Save management**.

## Native Android app (APK)

For Android phones there is also a native app. It is a separate program, not
the installed web player described above, and it runs demanding games faster
than a phone's browser can. Download `saturn-<version>.apk` from the
[latest release](https://github.com/takahirox/saturn-rust/releases/latest)
and follow the [installation notes](docs/android-install.md). It needs
Android 11 or later on a 64-bit ARM processor and your own BIOS file.

The two do not share discs, BIOS files, saves or settings, and both can be
on one phone: on the home screen the web player is named **saturn-rust** and
the native app **Saturn**.

## Playing

Choose **Insert Disc** or **Select BIOS** in the empty picture to open your
library, then **Play** when ready. **More → Media** takes you to the Disc,
BIOS and Cartridge slots, including from fullscreen.

- **Disc** accepts a supported self-contained CHD v5 CD-ROM, a cooked ISO, or
  a CUE and all referenced BINARY tracks. **Insert/Change** opens **My discs**,
  where you can select a saved copy or choose **Open local disc…**. You can also
  drop files onto the Disc slot. The player remembers accepted discs when
  browser storage is available and restores the last selection for **Play**.
  **Clear** empties the slot. **Remove** in **My discs** deletes a saved copy.
- **BIOS → Insert/Change** opens **My BIOS files**. Open an authorized raw
  512 KiB file or choose a saved copy. The player restores the last saved
  selection and waits for **Play** unless a session resumes. A BIOS can boot with or without a disc.
  Pending or rejected BIOS selections block Play. Replace or clear the BIOS
  to recover. **Clear** keeps the library and returns to BIOS-less HLE with
  a disc. Changing firmware stops playback.
- During a BIOS session, choose **Open cover**. Select a saved disc, open or drop
  local files, or **Remove** the current disc, then choose **Close cover**. The running guest
  detects the change and decides what to do next. A paused session stays
  paused until **Resume**. BIOS-less HLE uses cold disc selection.
- **Cartridge** sits beside Disc and BIOS. The slot is empty by default. Choose
  **Power Memory (512 KiB)**, **Expansion RAM (1 MiB)** or **Expansion RAM
  (4 MiB)** to insert or exchange a cartridge, or **None** to remove it. A
  change cold-boots the loaded media and leaves playback paused.

On desktop, the media slots sit beside the 4:3 picture. On phones, they
follow the player. In portrait, the controls sit below the picture. In
landscape, use **Play** and **More** on the left and the speaker and
fullscreen buttons on the right. The same layout applies in fullscreen and
in the installed app. Very small windows can require scrolling.

On touch screens, **Slide input** is on by default. You can start in a gap
or just beside the X/Y/Z and A/B/C buttons, then slide onto a button to
press it. Slide between buttons to switch presses. Move into a gap to release and
back onto a button to press again. Use multiple fingers for simultaneous
presses. Turn off **Slide input** in **More** to hold the original button
until you lift your finger. L and R sit above the thumb controls and Start
sits below the face buttons.

Open **More** to choose **Fixed joystick** (default, move from the center),
**Floating joystick** (drag from where you touch) or **D-pad** (slide for
diagonals). You can start beside the pad in all three modes. Slide onto
the D-pad or fixed stick to engage it. The floating stick measures movement
from your first touch. Both sticks send eight digital directions at normal speed.
The browser remembers both input settings when storage is available.
Use **Hide touch pads** or **Show touch pads** in the same menu, including
in fullscreen.
Connecting a controller leaves the pads as you set them.

Focus the display for keyboard input. Player 1 uses the arrows, Z/X/C for
A/B/C, A/S/D for X/Y/Z, Q/W for L/R and Enter for Start. Player 2 uses I/K/J/L
for directions, U/O/P for A/B/C and Right Shift for Start. Standard gamepads
provide full digital controls on both ports. See **Help** for the physical
gamepad mapping and media details.

**Play** changes to **Pause** or **Resume**. Use **More** for **Reset**
and **Display filter** on small screens. On wide desktops these appear inline.
Volume moves into **More** when space is tight. **Help**, **Advanced** and
**Debug** pause playback. Select **Resume** to continue.
**Play** and **Resume** request sound when the volume is above zero and
mute is off. **Mute** preserves the volume setting. Fullscreen fills the
browser window when native fullscreen is unavailable. Choose **Exit** to return.

**More → Keep screen awake while playing** is on by default. During visible
playback, even when muted, the player requests a screen wake lock. Pause,
switch apps or turn the option off to release it. Check the status under
the option. Your browser or device can decline or revoke the request.

When local preferences are available, the player remembers this choice, volume,
mute, display filter, direction control and your choice to hide or show the pads.

Choose **More → Save state** on touch and smaller screens or **Save state**
on the desktop toolbar. Playback pauses while you choose a target. Select
**New state** or a dated preview and press **Save**. Only **Load** restores the
selected point. **Export** downloads an `.srs` file and **Import** adds a
separate entry. Import only trusted states and keep exports private because
they contain live console memory.

**Loading replaces shared saves for every game**, including detached Power
Memory and the clock. Cancel the prompt to keep current progress. After a
load, download the previous devices from **Save state → Recovery** and use
**Advanced → Save management** to put them back. The next load replaces
that recovery copy.

The player keeps one separate automatic checkpoint. With the same local
media, configuration and unchanged shared saves and settings, reopening
restores Play or Pause, even offline. Normal clock progression is retained.
Automatic saves are silent. Restore and manual save confirmations disappear
after a few seconds. If resume fails, open **More** to see the reason after
the message fades. Storage warnings include **Open Save management** there.

After automatic resume, the game can run while the browser waits for a
gesture to allow sound. Press a game key, click or tap the picture, or use
the touch controls. A physical gamepad alone may not count. The speaker
with a play symbol means **Start sound**. Select it to retry without
changing mute or volume. Unmuting or raising the volume from zero can
also start sound. Check **More** or **Advanced** if sound fails to start.

Reset discards the previous timeline. An abrupt exit can lose progress since
the last successful checkpoint. See [save states](docs/save-states.md) for
compatibility, storage limits and troubleshooting.

**Display filter** defaults to **CRT S-Video**, which keeps more color detail
than **CRT Composite**. Composite softens horizontal edges and blends dithering
most. **CRT RGB** preserves the sharpest edges with a subtle phosphor mask.
**Clean** shows the original pixels. Switch during playback or pause. If WebGL 2
or the shader is unavailable, the player shows Clean.

Where the browser offers WebGPU and a graphics adapter that reproduces the
software renderer's pictures exactly in a check at start, the player composes
the picture on that adapter, which frees most of the renderer's processor time.
Otherwise it composes in software as before; add `?video=software` to the
address to choose that yourself.

The player's threads share memory: a field that is being computed takes your
input as it arrives, and sound passes between the threads through shared
queues. That needs a page the browser isolates from other sites, which the
offline player arranges. On a first visit the page therefore reloads itself
once when the offline player is ready, unless you have already begun to use
it: then it stays as it is and the next visit is isolated. Opening the player
with `?isolate=0` turns this off for the browser, and `?isolate=1` on again.

**Debug** reveals CPU registers, Step, bounded Run, Reset machine and frame
advance. **Advanced** contains Save management and audio diagnostics.
Help, Advanced and Debug pause playback and release held input. Select
**Resume** to continue after these pauses. Losing focus releases input. Hiding
the tab suspends running playback, which resumes automatically when you return.
Player Reset cold-boots accepted media and restarts an existing Play session
when Advanced and Debug are closed. Debug's Reset machine stays paused.
Reset and cartridge changes retain internal memory, backup cartridge saves and
console settings.

**Advanced → Date & Time** uses your device’s local time offline, including
with your own BIOS. **Sync clock on startup** defaults to on, even if the
Saturn clock was set before upgrading. The player remembers your choice
and applies it on the next cold boot or Reset. Turn it off to keep a date
set in the BIOS or imported from a clock backup, with the usual offline advancement.
An unset clock stays unset with sync off.

After startup the Saturn clock advances with emulation. Automatic resume
keeps the latest committed clock, even if gameplay resumes a few fields
earlier. Manual Load restores the clock captured in the state. Pausing
and changing discs live leave the clock alone. **Sync now** works with
either setting. It clears the old automatic resume point when saving the
clock and requests a new checkpoint for eligible sessions. Manual states
stay available.

The display is rasterized in Rust from guest-written video state, and input
goes through emulated SMPC hardware. Play uses
[relaxed CPU/device interleaving](docs/runtime-performance.md#relaxed-timing-playback-2026-11-25)
for real-time playback. Debug instruction steps and tests use the exact
scheduler. Volume applies after the bounded Web Audio consumer, leaving guest
PCM, emulation timing and pitch handling intact.

- [Build, run, test and Pages setup](docs/setup.md)
- [Native player: desktop and Android, measurements](docs/native-player.md)
- [Android package: installing and releasing](docs/android-install.md)
- [Mobile layout, input and preferences validation](docs/validation-issue-363.md)
- [Player and touch controller validation](docs/validation-issue-257.md)
- [Cartridges and persistent saves](docs/validation-issue-260.md)
- [Supported CPU, disc boot and hardware; limitations and primary manuals](docs/architecture.md)
- [Local BIOS startup, private ZIP probe and compatibility limits](docs/bios-startup.md)
- [Live CD cover behavior and validation](docs/cd-cover.md)
- [Hardware conformance matrix and outstanding Issue #17 scope](docs/hardware-conformance.md)
- [Hardware implementation and automated validation](docs/validation-issue-17.md)
- [Historical address-error implementation and automated validation](docs/validation-issue-15.md)
- [Historical backup RAM and second-pad validation](docs/validation-issue-13.md)
- [SH-2 expansion validation](docs/validation-issue-11.md)
- [Game source, reproducible ISO build and MIT license](homebrew/star-collector/README.md)
- [Redistribution/provenance audit](docs/homebrew-provenance.md)
- [Play/Debug validation and pending deployment verification](docs/validation-issue-9.md)

Use **My discs → Open local disc…** to load one supported
self-contained CHD v5 CD-ROM, one cooked ISO, or one CUE
with its referenced BINARY tracks selected together. Ordinary discs need no
emulator-specific sidecar, extracted executable or per-title metadata. Adding
local firmware automatically switches to BIOS boot. See the
[media formats, codec/size limits and diagnostic SRW1 exception](docs/media.md)
and [sector-addressed boot contract](docs/architecture.md#disc-and-bios-less-hle-boot).
Image mounting alone does not establish commercial-game compatibility.
Full hardware and BIOS/CD-library compatibility remain pending. The packaged
sample is MIT licensed, including its original visuals
and generated disc image. No Sega security objects, SDK libraries or firmware are
bundled; this is not a stock-console authenticated disc.

The original **HLE bootstrap prototype** debugger fixture remains available in
**Debug → Load HLE bootstrap fixture**. Loading this diagnostic
clears both image selections. Reset machine, then Run 6 yields `R0=4`, `R1=7`,
`PC=0x0600000E`. **User-provided BIOS** accepts a local raw 512 KiB file and uses
its actual reset vectors, with or without a disc. Play advances the real guest;
BIOS-only eligibility does not guarantee an authentic firmware menu. Native Sega
BIOS boot/game support is incomplete and often faults on unimplemented devices
or bus behavior. BIOS mode never silently changes into HLE.

The browser stores internal backup memory (32 KiB), Power Memory saves (512 KiB),
the SMPC clock and settings in one IndexedDB database per origin. Games and
boot modes share the same console. The cartridge preference is stored
separately. A separate IndexedDB library keeps BIOS copies and the selected
BIOS for this browser and origin. Removing a copy leaves the original file and
console saves intact. **My discs** stores original disc files in the Origin
Private File System (OPFS) and disc metadata and selection in a separate
IndexedDB database. Copies consume this site's local storage quota. Clearing
site data can erase both libraries, so keep your original disc and BIOS files.
Save states also capture volatile memory such as expansion RAM. The
player fetches its public runtime assets and has no uploads, automatic firmware
or disc downloads, network sync or analytics.

**Advanced → Save management** exports and imports complete packed raw images.
Export a copy before replacing or clearing either device. The cartridge's saves
are available even when the slot is empty or contains expansion RAM. HLE uses
its own [SRBUP001 format](src/hle/README.md#independent-backup-library). Use the
game's save menus or your supplied firmware for individual files.

Keep exported copies if you change browsers or origins, or if your browser
restricts or clears site data. The player reports a save as stored when
IndexedDB commits it. An abrupt browser or process exit can lose outstanding
changes.

The **Browser Pages** workflow validates native Rust, Wasm and Chromium on pushes
to `main` and PRs targeting `main`; successful `main` revisions deploy only `web/`.
Generated `web/pkg/` bindings are not committed. The build regenerates the sample
from source, and smoke tests allow only known public assets in the upload.
A repository administrator may need to select **Settings → Pages → Build and
deployment → Source: GitHub Actions** and permit Actions/deployments. Check
**Actions → Browser Pages** and the `github-pages` environment for failures.
Local tests do not prove live publication. [Optional automated deployment checks](docs/setup.md#github-pages)
are separate from Issue #17's native/Wasm/browser acceptance requirements.

Contributor and AI agent guidance:

- [Development flow and English collaboration convention](docs/development-flow.md)
- [Review and merge guidelines](docs/review-guidelines.md)
- [Test and CI principles](docs/ci-performance.md#test-and-ci-principles)
- [Runtime profiling, benchmarks and measured limits](docs/runtime-performance.md)
- [Issue template](.github/ISSUE_TEMPLATE/issue.md)
- [Pull request template](.github/pull_request_template.md)

## UI/UX

Apply these principles to the browser Play/Debug views, boot settings and controls,
diagnostic messages, and documented commands and examples.

1. **Keep it simple.** Show only necessary information and actions; avoid
   unnecessary UI elements.
2. **Show, don't tell.** Prefer layout, spacing and visual hierarchy over
   explanatory labels or prose to communicate structure.
3. **Intuitive and predictable.** Keep appearance and behavior consistent with
   user expectations; don't interrupt the user's work.

Preserve necessary control labels, accessible names, error messages, and
information needed to use the interface. Simplification must preserve meaningful
consent, destructive-action safeguards, necessary warnings, and necessary user
decisions.
