# Native desktop player (#483)

The project's player runs in a browser. `native/` is a second player for
the desktop, written to answer one question: what does the same machine
cost when nothing of the browser is around it. It was built and measured
on macOS (Apple M4 Max); nothing else was tried.

It is a trial. It has no interface beyond a window and the keyboard, and
it is not built or tested by CI.

The same crate also builds as an Android package: see
[Android trial](#android-trial), which has controls of its own.

## Layout

The threads are the browser player's Workers:

| Thread | Browser counterpart | Work |
| --- | --- | --- |
| board | Playback Worker | owns the `Machine`, paces its fields, takes the input |
| sound owner | Sound Worker | `sound::remote::RemoteOwner`: follows the board's records, runs ahead between them, answers held reads |
| video | Video Worker | replays the video commands into a capturing `Renderer`, composes on the adapter (`gpu::Compositor`), develops and shows (`gpu::Screen`) |
| main | page | window and keyboard (winit), the sound device (cpal) |

The library is used as the browser player uses it: relaxed timing, the
lean SH-2 tier, the video transport, the remote Sound owner with the same
admission settings (`configure_remote_sound(16384, 32768)`) and the same
run-ahead chunk, the adapter verified with the same eight generated scenes
before use, pacing by the same rule with the same reference clock.

`native/` is its own package with its own lock file. The library and its
browser build resolve no window or audio library, and no code of the
library changed. The package is a library (`src/lib.rs`: the threads in
`player.rs`, the sound device in `audio.rs`, the options and the machine
they ask for in `setup.rs`, the scheduling requests of `scheduling.rs`)
and the desktop binary on it (`src/main.rs`: the window and the keys).

What it does not have: a software picture when the adapter is refused (it
stops), television filters, save states, a second pad, analogue pads,
PAL, and on the desktop a disc change. A window that is not the picture's size is
scaled by the system, bilinearly.

## Use

```sh
sh scripts/build-native.sh
native/target/release/saturn-native <bios> [<disc.cue|disc.chd|disc.iso>] --save console.sav
```

Without a disc the console starts with its drive empty.

Keys are the browser player's: arrows, Z X C (A B C), A S D (X Y Z), Q W
(L R), Enter (Start). Space pauses; Tab held runs unpaced. Without
`--save` nothing is stored and the console starts at the BIOS clock screen
every time. The file holds the internal backup memory and the SMPC clock
with the time it was written and a checksum, and is replaced as a whole.
A file that is not one, or is damaged, stops the start and is left alone.

`--cartridge <none|memory|ram1|ram4>` puts a Power Memory cartridge or 1 or
4 MiB of expansion RAM in the slot; without it the slot is empty. A Power
Memory cartridge's contents are a file of their own beside the save file,
`<file>.cartridge`, written with it and read when that cartridge is in the
slot: taking the cartridge out leaves the file as it is, as the cartridge
would lie in a drawer. The browser player keeps the cartridge apart from
the console in the same way.

`sh scripts/build-native.sh --train <bios> <disc> [<route> [<fields>]]`
builds with branch counts from a run on local media (below). The counts
stay under `native/target`; they come from private media and are not
committed.

## What a native program added

Each was measured by itself. "Board" is the board thread's time in a
field without its wait for the owner.

| Measure | Result | Kept |
| --- | --- | --- |
| `-C target-cpu=native` | board −0.3 % (VF2, Fighting Vipers): nothing | no |
| `--inline-threshold=1000`, the browser build's setting | board −2…−7 % | yes, in the build script |
| Branch counts from a local run (`--train`) | board a further −4…−14 % on titles it was not trained on, −24 % on the one it was; the owner −16…−28 % | yes, optional |
| The scheduler's deadline class for the board thread (`THREAD_TIME_CONSTRAINT_POLICY`) | field starts at p99 16.723 ms instead of 18.4–18.7 ms, with no spinning | yes |
| Spinning before each deadline instead | 2.5 ms of spinning gives the same p99 at 0.57 ms a field of CPU; 0.3 ms and 1 ms give nothing | no (`--spin`, default 0) |
| Spinning for the owner's answer before sleeping | wait 0.085 → 0.074 ms a field at 50 µs, 0.069 at 500 µs (VF2, one read a field) | 50 µs |
| The owner on its own thread | board 5.93 → 5.50 ms a field (VF2) against Sound inside the board | yes |
| Half the browser's sound reserve (2,400 frames, 54 ms) | no underrun in seven 30 s windows but one (Shining Force III, one) | yes |
| Handing resident scenes to the timed tier without generated code (a library switch, tried and removed) | no title faster, Panzer Dragoon 2.18 → 2.46 ms | no |

The foreground scheduling class (`QOS_CLASS_USER_INTERACTIVE`) is asked
for on the three threads and was not measured apart; on the board thread
the deadline class replaces it while playback is paced. The deadline
class is dropped while Tab is held or with `--unpaced`: a thread that
computes without pause has no deadlines. The period asked for is a
field's and the computation half of it, the least the scheduler grants.

## Against the browser player

Method. Both players ran the same input route at the same time, paced,
each showing its picture through the adapter: Chrome 159 headless with the
release build of `main` (45d00fe: isolated page, GPU display), the native
player in a window with its sound device open at volume 0. Two pairs ran
at once. The window is 1,800 fields after the route's warm-up (three 10 s
windows in the browser). The browser's figures are its bench's: the time
each Worker spends inside the Wasm module. The native figures are the
time each thread spends working. Neither counts waits. "Process" is the
CPU time of every process of the player (Chrome with its GPU and utility
processes; the native program with its driver threads) over the same
seconds, from `ps`.

What the two sides do not share, and the figures do not correct for:

- The browser runs resident scenes on code its Wasm tier generates; the
  native player has no such tier and interprets every scene lean.
- The native video figure of this table stops before the surface's
  presentation (about 0.1 ms a field), which the browser's includes. The
  player's report has counted it since.
- Chrome ran headless, so its GPU process's work is counted and no
  display path of the system; the native window is composited by the
  system's window server, which is not counted.
- The native build had branch counts from Chaos Seed, one of the seven.
- Each cell is one run of 1,800 fields; the spread between runs was not
  measured, and differences of 0.1 ms are within it.
- `--no-clock-sync` (below) and the process sampling are in the local
  bench, not in the repository's.

The scenes are the same or close: the master SH-2 retires a similar
number of instructions a field in both (last column; Fighting Vipers and
Code R differ by 5–8 %).

| Title | Board, browser → native | Sound owner | Video | Process | Master instructions a field |
| --- | --- | --- | --- | --- | --- |
| Virtua Fighter 2, fight | 6.81 → 5.62 ms (−17 %) | 1.24 → 0.69 | 0.61 → 0.52 | 11.32 → 7.74 ms (−32 %) | 144–154 k / 153 k |
| Fighting Vipers | 6.28 → 4.79 (−24 %) | 1.08 → 0.62 | 0.55 → 0.47 | 11.02 → 6.75 (−39 %) | 119–121 k / 114 k |
| Panzer Dragoon | 3.80 → 2.31 (−39 %) | 1.14 → 0.70 | 0.37 → 0.28 | 7.85 → 4.04 (−49 %) | 256–258 k / 257 k |
| Shining Force III | 5.83 → 4.32 (−26 %) | 1.35 → 0.91 | 0.34 → 0.28 | 9.52 → 6.26 (−34 %) | 144–159 k / 152 k |
| Chaos Seed | 6.53 → 4.02 (−38 %) | 0.97 → 0.60 | 1.90 → 1.27 | 12.02 → 6.68 (−44 %) | 156–171 k / 153 k |
| Code R | 3.69 → 2.32 (−37 %) | 1.42 → 0.78 | 0.46 → 0.34 | 7.98 → 4.29 (−46 %) | 59 k / 64 k |
| Machi | 2.49 → 1.52 (−39 %) | 1.91 → 1.23 | 0.41 → 0.33 | 7.33 → 4.08 (−44 %) | 54–66 k / 65 k |

Milliseconds a field of 16.7. The native board also waits 0.00–0.14 ms a
field for the owner's answers.

The builds by themselves, unpaced and without a window, three at a time
on each route (board, ms a field):

| Title | Plain | With the inlining threshold | With local counts as well |
| --- | --- | --- | --- |
| Virtua Fighter 2 | 6.16 | 5.75 | 5.50 |
| Fighting Vipers | 5.42 | 5.15 | 4.80 |
| Panzer Dragoon | 2.85 | 2.73 | 2.34 |
| Shining Force III | 5.10 | 4.92 | 4.59 |
| Chaos Seed (the training title) | 5.62 | 5.31 | 4.03 |
| Code R | 2.22 | 2.17 | 1.92 |
| Machi | 1.48 | 1.41 | 1.23 |

This table is unpaced and the one above paced (the paced board is slower:
caches are colder between fields), so the two do not subtract. Read
loosely, a plain native build is 10–15 % below the browser's Wasm on the
board in Virtua Fighter 2, Fighting Vipers, Shining Force III and Chaos
Seed and 25–40 % below it in Panzer Dragoon, Code R and Machi; the
inlining threshold and the counts, which the browser build has too, add
the rest. The process figure is where the browser itself shows.

The native board is 17–39 % cheaper and the whole player 32–49 %. The
profile-guided build was trained on Chaos Seed only: its −38 % is the
trained title's, and the other six are not in its counts.

Timing. The native board starts its fields 16.72–16.73 ms apart at the
99th percentile in every title. Like for like, pictures reach the
display's queue 17–23 ms apart at the 95th percentile natively and
19–27 ms in the browser; both are the display's refresh meeting a 59.8 Hz
source, and the largest gaps were not compared.
From a field's production to its presentation call the browser takes
0.2 ms and the native player 0.3–1.1 ms at the median; the native figure
includes its composition, the browser's is taken after it.

Both players run every title at full speed on this machine, so none of
this shows as speed here. It is head-room: for a slower machine, for
less heat, for work the board cannot do today.

### A correction to earlier browser figures

The browser player sets the console's clock from the host when it starts
(`Sync clock`, on by default). The BIOS then does not show its clock
screen, and the input routes of Shining Force III, Chaos Seed, Code R and
Machi, which were recorded natively and begin by answering that screen,
leave the browser at a BIOS screen instead of in the game. The browser
bench reported a light, steady load there (9–19 % of the Playback Worker)
that was not those games. Virtua Fighter 2 and Panzer Dragoon reached
their scenes either way. The comparison above turns the synchronisation
off (`--no-clock-sync` in the local bench), which makes every route reach
its scene: the master's instruction counts agree.

Browser figures for those four titles in earlier records that used these
routes with the player's own interface are to be read with this in mind.
With every route in its scene, the browser player at a 5.5× slowdown of
its Workers (the phone proxy of earlier records) runs:

| Title | Fields a second | Playback Worker busy |
| --- | --- | --- |
| Virtua Fighter 2, fight | 24.6 | 98 % |
| Chaos Seed | 26.7 | 98 % |
| Shining Force III | 30.7 | 99 % |
| Fighting Vipers | 31.6 | 97 % |
| Panzer Dragoon | 47.8 | 96 % |
| Code R | 59.2 | 94 % |
| Machi | 59.7 | 63 % |

Shining Force III and Chaos Seed are below full speed there, which the
runs that stopped at the BIOS screen had hidden.

## Against another emulator

The same routes were replayed in Ymir v0.3.3, a fast native Saturn
emulator, through a local headless harness around its core (not committed;
it loads the same BIOS and disc, feeds the same route and counts nothing
itself). The figure is processor time of the whole process, every thread,
per field over a window of 1,800 fields: a run to the window's end minus a
run that stops at its start. Nothing is paced. The four programs of one
title ran at the same time on the loaded machine, once.

| Title | Ymir, its threads | Ymir, one thread | This emulator, software picture, one thread | This player |
| --- | --- | --- | --- | --- |
| Virtua Fighter 2, fight | 8.12 | 7.44 | 14.72 | 7.85 |
| Fighting Vipers | 7.33 | 6.67 | 12.36 | 6.54 |
| Panzer Dragoon | 5.21 | 4.19 | 9.19 | 4.07 |
| Shining Force III | 6.72 | 5.47 | 11.91 | 6.34 |
| Chaos Seed | 5.13 | 3.35 | 9.07 | 7.48 |
| Code R | 6.20 | 5.12 | 7.68 | 3.61 |

Milliseconds of processor time per field. Ymir's own configuration draws
VDP1 and VDP2 on threads of their own, which costs more processor time in
total than its single thread and finishes sooner.

What the table says and does not say:

- With the picture composed in software on both sides, Ymir needs 0.5 to
  0.8 of this emulator's processor time (0.37 in Chaos Seed, 0.67 in Code
  R).
- This player, which leaves composition to the graphics adapter, is level
  with Ymir's default configuration in five titles and 1.5 times heavier in
  Chaos Seed. The adapter's work is not processor time and is not in the
  table; Ymir composes on the processor. The two columns therefore do not
  compare like with like: they say what each program asks of the processor
  as it ships.
- The rest of the machine is where this emulator is heavier. In the
  Virtua Fighter 2 fight a profile of the board puts about 45 % in the two
  SH-2s, 20 % in the bus arbiter that carries DMA beat by beat and 19 % in
  VDP1's drawing.
- The scenes are close, not equal. Both emulators run the same inputs, and
  timing differences move a fight apart: VDP1 commands per field were 498
  and 521 (Virtua Fighter 2), 510 and 406 (Fighting Vipers), 205 and 182
  (Panzer Dragoon), 372 and 372 (Shining Force III), 6 and 6 (Chaos Seed),
  82 and 83 (Code R), Ymir first. Machi is left out: its route reached
  different screens (34 and 5 commands).
- Single runs on a machine that other work was loading. A difference of a
  few per cent between two columns is not a finding.

## Identity

With `--digest` the board thread digests the pictures a software renderer
makes of every field's video commands, and all the sound. For each of the
seven routes (warm-up plus 1,800 fields) the digests, the number of sound
frames and both CPUs' instruction counts are the same with the owner on
its thread, with the owner on the board thread, and with Sound inside the
board, on Shining Force III, Chaos Seed, Code R and Machi.

On Virtua Fighter 2, Fighting Vipers and Panzer Dragoon the pictures and
the instruction counts are the same and the sound with the owner on its
thread is 684 frames (15 ms) short, the same number in each, lost between
fields 1,000 and 1,300 of the boot, paced or not. That is #478: the SMPC
clock change replaces Sound and with it the output that had not reached
the board, which is more when Sound is at its owner. The browser player
has it on `main`; it is not changed here.

## Not verified

- Any machine but one Apple M4 Max; any desktop system but macOS. The
  crate compiles the scheduling calls of the table above only there;
  elsewhere it would run with ordinary sleeps, and on a desktop that was
  not tried. Android is below.
- The sound a person hears. The device ran at volume 0 during the
  measurements; underruns were counted, the sound was not listened to.
- The picture a person sees: frames were compared as digests, and the
  adapter's composition against the software renderer was established for
  #470, not again here.
- Long sessions, sleep and wake, a display or sound device that changes,
  real key input, a window that loses focus or is covered.
- Sound after a stall. A queue deeper than the reserve by four fields is
  cut back to it at once (the clock change of a boot stalls the board
  140–155 ms and does this); how that sounds was not listened to.
- An owner or adapter that fails ends the run with its message; the
  browser player's fallbacks (Sound back inside the board, the software
  picture) are not here.
- Whether the gain holds on a phone-class CPU. It is the same Rust code
  without the Wasm compiler and the browser's processes; nothing here
  says how a slower core divides its time.

## Android trial

The crate also builds as a shared library for Android on arm64, packaged
around the system's own `NativeActivity` without Gradle. It was written to
see how a phone's CPU divides its time with nothing of the browser around
the machine. A Java part was added afterwards so that the package can be
used on the phone alone: it lays the browser player's controls over the
native picture (#497).

No phone was there when it was written. Everything down to
[On a phone](#on-a-phone) was done on an emulator on the desktop of the
measurements above, and says that the package builds, starts, runs the
machine correctly, shows its pictures and opens the sound device. A phone
was connected later; its figures are in that section alone.

### Layout

- `native/src/android.rs` holds `android_main`, which the activity's glue
  (the `android-activity` crate) runs on a thread of its own. That thread
  has the desktop main thread's part: the window, the input, the sound
  device. The board, the sound owner and the video thread are the same code
  as on the desktop.
- `native/android/AndroidManifest.xml`: the package `org.saturnrust.player`
  with two activities. The trial's package is debuggable, so that `run-as`
  and profilers work on it; a release is not, and has the first activity
  only.
- `PlayerActivity` (`native/android/java`) is what a person starts. It is a
  `NativeActivity`: the picture is its window, drawn by the library. Over
  the window it lays a web view with a page of the package's own
  (`native/android/assets`): the browser player's markup for the picture's
  surround, the touch pads, the toolbar and the media panel, styled by the
  browser player's stylesheet (`web/style.css`, copied in at build time, as
  is `web/joystick.js`). The page is see-through where the picture is. It
  is loaded from the package and can load nothing from anywhere else.
  The web view takes no keys: they reach the library as before.
- The page tells the activity what a person asks for. The BIOS and the disc
  are chosen with the system's document picker; the activity keeps the
  choice with the permission to read it, holds the file open and names the
  descriptor (`fd:<n>`) to the library. Nothing is copied. Everything else
  goes to the library as lines through a pipe the activity makes before the
  library is loaded (the environment variable `SATURN_CONTROL` names its
  ends): start, stop, the cover, pause, the buttons held, the volume, and
  where in the window the page has left room for the picture. The
  library's events come back through a second pipe. `session` in
  `android.rs` lists both.
- The library keeps the window and its surface from one run to the next. A
  start reads the BIOS and, if one is chosen, the disc, restores
  `console.sav`, and sets the console's clock to the device's local time,
  as the browser player does, so that the BIOS does not ask for the date.
  The cover and the disc of a running machine are changed by the board
  before its next field (`player::Live`).
- `android.app.NativeActivity` itself is declared as a second activity, in
  a process of its own (`:measure`), without controls: started over `adb`
  it reads `args.txt` as the package did before it had a Java part.
- `scripts/build-android.sh` builds the library with the desktop's inlining
  threshold and packs, aligns and signs the package.

What differs from the desktop:

- The activity's events are read from `android-activity` directly, not
  through winit. winit's loop on Android does not pass on the end of an
  activity and cannot be made twice in a process, and Android makes an
  activity again in the process of the last one (the measurement activity's;
  `PlayerActivity` ends its process when it is destroyed, which gives the
  disc's memory back at once). `android-activity` was in
  the lock file already, as winit's own dependency; the desktop build does
  not compile it and the Android build does not compile winit.
- The pictures go to a Vulkan surface: the library's `gpu` feature has no
  OpenGL ES backend.
- Android takes the window away while the program is not in front. The
  surface is dropped before its window and a new one is made on the next
  window (`player::Target`); meanwhile the board makes no fields and the
  sound stream is paused. The machine is kept and goes on where it was.
  The time away is inside a report's window.
- Android stretches a surface over the whole window. The surface is
  therefore given the window's shape in the picture's own pixels, and the
  picture is copied into its middle, black around it, so that it is shown
  at 4:3. Where the surface takes no copies the picture fills the window.
  Under the page the picture goes where the page says instead
  (`Target::place`): the surface is the window measured in the pixels the
  frame has at that place, so the frame lies there to within one of those
  pixels, which is several of the screen's.
- The disc is read into memory whole, as on the desktop, by the board
  thread; one put into a running console by a thread of its own, beside
  the machine. A chosen file is read by position, so that two threads may
  read one descriptor. Through the emulator's shared storage a 453 MB disc
  took 10–35 s before the first field.
- The screen is kept on while a machine runs.

### Build

```sh
sh scripts/build-android.sh
# native/target/android/saturn-native.apk
sh scripts/build-android.sh --release
# native/target/android/saturn-<version>.apk
```

The first is the trial's package: debuggable, with the measurement
activity, signed with the debug key. The second is the one for other
people: neither, and signed with the key that the environment names
([installing and releasing](android-install.md)). The workflow "Android
package" builds the first for every change to the player, with the
crate's tests and its lint for the Android target, which the Browser Pages
workflow does not run.

It needs, and installs nothing of: the Rust target `aarch64-linux-android`,
an Android SDK with an NDK, build tools and a platform, a JDK (`javac` for
the activity, which the build tools' `d8` turns into the package's
`classes.dex`, and `apksigner`), `zip`, and Android's debug key, or for a
release the key that the environment names. The page
and the two files it takes from `web/` are packaged as assets. The comment
at the top of the script names the variables that choose them. The package
here was built with NDK 26.1.10909125, build tools 36.0.0 and platform
`android-36`. Build tools before 35 cannot align the library for 16 KiB
pages, and the script stops there. The package targets the platform's API
level, of which only 36 was run, and the workflow names that platform and
build tools 36.0.0 (its runner's newest were 37; its NDK is the runner's,
27.3.13750724, and no package built with that one was run); it loads on Android 11 (API 30) and later,
on arm64 only. The library is built with
`--lib`: a bare `cargo build` for the Android target fails at the desktop
binary, which has no window library there.

### Use

On the phone: start "Saturn". The screen is the browser player's: the
picture with Insert Disc and Select BIOS on it while nothing runs, the
touch pads, Play, Reset, the sound, and the media panel with a Disc and a
BIOS slot. Held upright the panel lies under the player; held sideways the
picture fills the height between the pads. More opens the player's
settings, and held sideways the media panel with them.

- Select BIOS, or Insert in the BIOS slot, opens the system's picker. A
  file that is not 512 KiB is refused where the provider tells its length.
- Play starts the console. With no disc chosen it starts with its drive
  empty, as a console without a disc does.
- A disc is a CHD or an ISO image, told apart by its first bytes; a cue
  sheet with its track files cannot be chosen, because the picker gives one
  file. Insert Disc on the empty picture also starts the console when a
  BIOS is there.
- While the console runs, the Disc slot has Open cover and Close cover.
  With the cover open, Insert puts another disc in and Clear takes the disc
  out; the console sees the change when the cover is closed. With the cover
  closed both are disabled, as in the browser player. The cover cannot be
  closed while a disc is read. A disc chosen in the moment Play or Reset
  is pressed is in the drive of that start if the choice came first, and
  otherwise is not put in: the slot says that the change waits for the
  next reset.
- Play and Pause; Reset starts the console again from the chosen files.
  Clearing the BIOS switches the console off. A BIOS chosen while it runs
  is used from the next reset.
- The pads are the browser player's: a D-pad, a fixed joystick (as the
  program comes) or a floating one that begins where the thumb comes down;
  slide input, by which a finger moving from one button to the next
  presses that one, can be turned off; and the pads can be hidden for a
  keyboard or a pad. These are in More, and are kept. `player.js` has its
  own reduced copy of that code from `web/app.js`, which a change there
  does not reach. A keyboard or a pad's keys work as below; Space pauses
  and the Play button follows.
- More also has the cartridge slot: empty, Power Memory, or 1 or 4 MiB of
  expansion RAM. A console that is on starts again with the change, as one
  would be switched off for it. The Power Memory's contents are kept in
  `console.sav.cartridge`.
- The program's icon is the browser player's.
- Back closes the settings where they are open. While a console is on it
  then says that Back again leaves, and leaves on a second Back within
  three seconds: a swipe from the screen's edge, where the pads are, is
  Back too. With no console on it ends the program at once. The console's
  backup memory and clock are kept in `console.sav` in the package's
  external files directory, written when the game saves, when the program
  leaves the front and when the console stops.
- The page keeps the sound's level; the activity stores it.
- The choices stay until others are made. A file that has been moved or
  deleted is said to be missing at the next start of the program.

The page is in English, as the browser player is.

For a measurement there is no command line. The options are read from
`args.txt` in the package's external files directory, in the desktop's
syntax (`setup.rs` lists them); a word with spaces is put in double quotes,
and file names are taken from that directory. The report goes to
`report.json` there, or where `--report` says. A run that fails writes
`{"error": "..."}` to the same file instead, and a file of that name from an
earlier run is removed when the run starts. The directory exists once the
package has been started once.

```sh
adb install -r native/target/android/saturn-native.apk
adb shell am start -n org.saturnrust.player/android.app.NativeActivity   # once: makes the directory, ends with an error
dir=/sdcard/Android/data/org.saturnrust.player/files
adb push bios.bin $dir/bios.bin
adb push disc.chd $dir/disc.chd
adb push route.tsv $dir/route.tsv
echo 'bios.bin disc.chd --route route.tsv --fields 3600 --measure-from 1800' > args.txt
adb push args.txt $dir/args.txt
adb shell rm -f $dir/report.json
adb shell am start -n org.saturnrust.player/android.app.NativeActivity
# ... until the report is there
adb pull $dir/report.json
adb logcat -d -s RustStdoutStderr     # progress, warnings and errors
```

A run ends after `--fields`, or when Back is pressed, and writes its report
either way; the activity then closes. Without `--fields` the report has no
per-field times, as on the desktop. `adb shell am force-stop
org.saturnrust.player` ends a run without a report.

Input of the measurement activity, when no `--route` is given (the
player's own activity takes keys the same way and touch through its page):

- A keyboard's keys as on the desktop.
- A pad's keys: the direction keys, A B C X Y Z, L1, R1, Start. A pad's
  axes are not read. A direction axis is left to the system, which turns
  it into direction keys where no program takes it; that was not tried.
- Touch, with nothing drawn. The window is cut in three across. The left
  third is the direction pad: a finger presses the directions it lies in
  from that third's centre, beyond a sixth of the third's width, so corners
  press two. The middle third is Start in its upper half and L and R in the
  left and right of its lower half. The right third is a grid: X Y Z above
  A B C.
- Back, also as the system's swipe from the screen's edge, ends the run.

Every change of the buttons is written to the log.

### Verified on the emulator

The emulator is Android Studio's (36.4.10) with the `Pixel_7a` device image
of Android 16 (API 36, arm64, four cores, 2 GB), without a window of its
own, on the Apple M4 Max while other work ran on it. The media were Code R
and the boot route of the measurements above.

| Check | Result |
| --- | --- |
| The package installs and starts | yes; the library loads from the package without extraction |
| Digests, `--video none --unpaced --digest --fields 1500`, with `--owner inline`, `local` and `thread` | pictures, sound, sound frames and both CPUs' instruction counts equal the desktop binary's, in all three |
| Paced with the sound device open at volume 0, `--video none`, fields 600–1800 | 59.94 fields a second; field starts 16.59 ms apart at the median, 23.3 ms at the 99th percentile; 3 underruns |
| A window on the emulator's software Vulkan (SwiftShader, `-gpu swiftshader_indirect`) | the adapter passes the eight generated scenes; 272,098 lines composed on the adapter and 7,048 by the software renderer in fields 600–1800; frames reach the surface |
| The same on the emulator's host Vulkan (MoltenVK 1.4.0 on the Mac's GPU, `-gpu host`) | refused: the compositor's fragment shader does not compile there (below) |
| The surface's shape | buffers of 533 by 224 for a 320 by 224 frame in a 2,400 by 1,080 window, stretched over the window by the system: the frame is 1,441 by 1,080 on the display |
| Home, then back to the activity | the board, the owner and the video thread show 0 % of a core while away (the board wakes twenty times a second to look); a new surface is made; frames reach it again; the run goes on |
| Home with `--save` | the save file, removed by hand during the run, is there again when the activity has gone out of sight |
| A second run in the process of the first | runs |
| Back | the run ends and the report is written |
| Keys and single touches sent with `adb shell input` | every zone and key gave its button in the log. Touch needs the window: with `--video none` only keys are read |
| A run that fails, with `--report <name>` and an older file of that name | the older file goes when the run starts and the error is written under that name |
| `--save` | the file is written and a second run restores it |

The player's own activity was checked later on the same emulator, with
files in its Downloads and taps and keys sent with `adb shell input`. Where
a picture was on the screen, a screen capture was sorted by colour and
counted; it was looked at only while no console ran.

| Check | Result |
| --- | --- |
| The page over the window, upright | the browser player's controls; the picture's place is across the window under the camera's cutout, 1,080 by 810 of 1,080 by 2,400; both slots and the player fit without scrolling |
| The same, turned | the picture's place is 1,356 by 1,017 between the pads, the toolbar's two groups above them; More lays the panel over it |
| Select BIOS, a 512 KiB file | named in the BIOS slot; Play is enabled; the choice is there after the package is installed again |
| A 10-byte file chosen as the BIOS | refused with its length, and the BIOS chosen before stays |
| Play with the BIOS alone | the console runs with its drive empty and shows the BIOS's pictures. Before the clock was set at the start, the BIOS asked for the date; afterwards the colours of that screen are not at the places sampled |
| Open cover, Insert (a 410 MB CHD), Close cover | "Cover open", then "Reading locally…" for some seconds, then "Disc inserted"; closed again the slot says so and Insert and Clear are disabled. The library did not refuse the change. The BIOS's screen stayed, also after Start was held: whether and how the BIOS goes on to a disc put in at its own screen was not followed |
| Open cover, Clear | "Cover open · Empty" |
| Play with the BIOS and the disc | the console runs about ten seconds later (the disc is read whole) and the picture goes on from the BIOS's to bright full ones without asking for the date |
| The picture's place | lit pixels on every edge of the place the page left, upright (rows 118 to 927) and turned (columns 581 to 1,936), and after turning while the console ran |
| The pads | A, Right and Up on the stick, Start and L each gave its button in the log; so did a key |
| Pause | two captures two seconds apart are the same |
| Pause on a bright picture, then Home and back, then turned and upright again | the same lit pixels at the picture's place each time (11 % of it, at the same bounds; turned, the same share in the turned place). Before the video thread showed a paused console's last picture again, the place was black after each of these |
| Space on a paused console | it runs and the button says Pause |
| More, upright and turned | the settings over the player; turned, the media slots above them, two by two, inside the short side |
| D-pad chosen; Up, Right, and the corner between them held | `0001`, `0008`, `0009` reach the machine; the choice is there again after the program was ended and started |
| Floating joystick; a finger down at the pad's lower left corner and moved up | `0001`: the stick begins under the finger |
| Slide input off; a finger from A to B | `0040` and nothing after it |
| Hide touch pads, upright and turned | the pads are gone, the toolbar and the panel move up; Show touch pads brings them back |
| Power Memory chosen, the BIOS started and left | `console.sav.cartridge` of 524,304 bytes beside `console.sav` |
| Expansion RAM of 4 MiB chosen, a start with BIOS and disc | the running picture; no cartridge file is written |
| The icon | the system's page of the program shows the planet in a circle, whole |
| Back while a console is on, again after four seconds, again at once | the program stays, stays, and ends; `console.sav` is written |
| Play, then Back twice while the disc is read | the program is gone within three seconds: it does not wait for the read |
| Clear in the BIOS slot while the console runs | the console stops, the empty picture is back, `console.sav` is written |
| Back with the panel open (turned), then again | the panel closes; then the program ends, its process is gone and `console.sav` is written |
| `am start -n org.saturnrust.player/android.app.NativeActivity` with an `args.txt` naming the BIOS alone | runs what the file says and writes its report; a second start runs in the same process |

The host Vulkan's refusal is the emulator's translation, not the library's
shader on a Vulkan driver of its own: MoltenVK turns the shader into Metal
source that does not compile (`no matching function for call to
'spvArrayCopyFromStackToStack'`), `vkCreateGraphicsPipelines` returns
`VK_ERROR_INITIALIZATION_FAILED`, wgpu reports the device lost, and the
player stops with `The frame could not be read back: Unexpected error
variant (driver implementation is at fault)`. SwiftShader, a complete
Vulkan in software, accepts the same shader. Whether a phone's driver does
is not known.

With SwiftShader the video thread took 69 ms a field, so the paced window
ran at 14 fields a second with 191 underruns: a software rasteriser's
figures, which say nothing about a phone's GPU. The board's figures on the
emulator (2.4 ms a field paced in Code R's boot) are a Mac's core under a
hypervisor.

### The package for other people

`sh scripts/build-android.sh --release`, with a key made for the trial and
thrown away, on the same emulator:

| Checked | Result |
| --- | --- |
| The package's description | version 0.1.0, code 1000; not debuggable; `PlayerActivity` and no `android.app.NativeActivity`; the signer is the key named; aligned to 16 KiB |
| Installed where no package was, started | the page is there; `run-as` says the package is not debuggable; the measurement activity does not exist |
| A BIOS chosen, then version 0.1.1 (`ANDROID_VERSION_NAME`) installed over it | accepted, code 1001; the BIOS is still chosen |
| Version 0.1.0 over 0.1.1 | refused: `INSTALL_FAILED_VERSION_DOWNGRADE` |
| Version 0.1.1 over the trial's package, which the debug key signed | refused: `INSTALL_FAILED_UPDATE_INCOMPATIBLE` |
| Without the key's variables | the script stops before building |
| A key named by a path from the directory the script is called in | found |
| A wrong password | the script stops at the signing and leaves no `saturn-<version>.apk` |
| Version codes 0, 2100000001 and `x` | refused; `0042` is 42 |
| `sh scripts/check-android-release.sh` on that package, on none, with another API level or signer asked for, and on a debuggable package given the release's name | passes; fails with the reason each time |
| The trial's package built afterwards | debuggable, with the measurement activity, as before |
| That package, code 1000, over a trial's package from before this change, code 1 | accepted; the chosen files are still chosen |

The workflow's `package` job does the same for every change: it builds a
release package with a key made on the runner and thrown away, and checks
it with that script.

Not done: a release signed with the owner's key, the workflow's release
job (it needs the repository's secrets), an installation from a browser's
download with the questions Android asks there, and anything on a phone.

### Scheduling requests

`scheduling.rs` has three, each asked for by its own option and off
without it. The emulator accepted all of them, which says that the calls
are right and nothing about their effect: its cores are all alike and
belong to a busy desktop. What became of each request is in the report
(`"scheduling"`, only when something was asked for) and in the log.

| Option | Request | On the emulator |
| --- | --- | --- |
| `--nice <n>`, `--nice-helpers <n>` | the nice value of the board thread; of the sound owner and the video thread (`setpriority`) | set (−12 and −6 were tried) |
| `--pin prime\|big\|<cpu,...>`, `--pin-helpers ...` | the cores the board thread may run on; the owner and the video thread (`sched_setaffinity`). `prime` is the cores with the highest top frequency (`cpufreq/cpuinfo_max_freq`, or `cpu_capacity`), `big` all but those with the lowest | a list is applied and read back; `prime` and `big` find no core faster than another and change nothing |
| `--hint <milliseconds>` | a performance hint session (`APerformanceHint`, Android 13 and later) for the board thread: the target is the time a field's work may take, and every paced field reports the time it took, waits for the owner included | the session opens and takes the reports |

Without any of them the three threads ran at nice −10 on the emulator:
they are started from the activity's thread while it is in front and keep
what it had then. The macOS calls of the desktop player (the foreground
class, the deadline class) do nothing on Android; the hint session is the
nearest thing Android has to the second.

A thread begins with the cores and the nice value of the thread that made
it. The board therefore makes the owner and the video thread first and
applies its own requests after: `--pin` and `--nice` are the board's alone,
and the two others keep what the activity's thread had unless their own
options say otherwise.

### On a phone

A Pixel 7a (Android 17, API 37; Tensor G2: four cores to 1.80 GHz, two to
2.35 GHz, two to 2.85 GHz; Mali-G710) was connected on 2026-12-30 and
driven over `adb` with the package built from `main` at 04e20db, plus a
probe that is not committed and times every field. Every run was paced
with the sound device open at volume 0 unless it says otherwise, and runs
that are compared alternated. The phone charged over USB throughout and
its battery was between 25 and 36 °C.

**The compositor.** The adapter is `Mali-G710 (Vulkan, IntegratedGpu)`; it
passes the start-up scenes and takes the same lines as the emulator's
software Vulkan did (Code R's boot, fields 600–1800: 271,923 lines on the
adapter, 7,047 by the software renderer), at 59.91 fields a second with
1,165 to 1,188 of 1,200 frames shown. The video thread is busy 6.2 to
7.3 ms a field.

**The scheduling requests** (board work a field, two runs or more each):

| Request | Code R's boot | Virtua Fighter 2, a fight |
| --- | --- | --- |
| none | 10.5 ms | 14.4 to 15.9 ms |
| `--pin prime` | 10.3 to 10.4 ms; the thread was on those cores already | no difference |
| `--pin big --pin-helpers big` | 10.1 ms | — |
| `--hint 8` | 7.0 ms | no difference |
| `--hint 8 --pin prime --pin-helpers 4,5` | 6.9 ms | no difference |

The hint session makes the system raise the frequency in a scene that
leaves it low, and that scene keeps its pace without it. Where the board
is short of time nothing helped. None is on by default.

**Virtua Fighter 2's fight** (fields 4000–5200) is at the edge: 14.4 to
15.9 ms of board work in a field of 16.7 (12.8 to 14.2 of them the
thread's own CPU time, the rest waits for the sound owner), 59.94 fields a
second with up to six underruns in 1,200 fields. The sound owner is busy
7 to 9 ms a field and the video thread 6 to 7. Unpaced, the same window
runs at 63.6 to 66.3 fields a second. During a run the system held the
fastest cores' top frequency at 2.40 to 2.63 GHz of 2.85 (thermal status
1), and the board's time rose with the temperature. The same window takes
about 5.7 ms of board work on the desktop above.

**A profile-guided build** (`-Cprofile-use` with the desktop player's
training profile; the library grows from 10.9 to 12.3 MB) changed nothing
that could be measured: 12.72 to 12.84 ms of board CPU time against 12.78
to 12.92 paced, and 64.9 to 65.4 fields a second against 63.6 to 66.3
unpaced, four runs each. The desktop gains 4 to 14 % from the same
profile.

**Heavy fields.** Code R's boot has 30 to 32 fields of 1,200 that start
more than 25 ms after the one before, up to 61 ms. Three runs of six or
seven fields are the SH-2 DMAC filling VDP2 VRAM in word units, beat by
beat (#489); with those units taken whole the count is 13 to 14, the 99th
percentile of the gap between fields 25.1 to 25.7 ms instead of 32.0 to
34.1, the longest 42 to 46 ms and the underruns 3 to 6 instead of 7 or 8.
What is left there is the BIOS running from its ROM during the disc check
(about 250,000 instructions a field, fetched through the general read
path): 9 to 12 ms a field on the desktop, 25 to 44 ms on the phone. With
the ROM read directly (#491), three alternating runs of each build in a
later session: the longest gap 35 to 38 ms instead of 42 to 46, 8 to 12
late fields instead of 11 to 12, 2 to 7 underruns instead of 7 or 8, the
99th percentile of a field's board work 23.2 to 24.2 ms instead of 23.6 to
25.0. The same fields stay the longest, and the mean board work does not
change (10.3 to 10.4 ms against 9.9 to 10.3).

### What the graphics driver keeps (#501)

On the same phone on 2026-12-31 and 2027-01-01, with the trial package
built from `main` at 4a93de6, its own controls on screen, and Virtua
Fighter 2 taken into a match by touches over `adb`. Memory is
`dumpsys meminfo`'s, in MB: the whole process (PSS), its native heap, and
the driver's graphics memory (`GL mtrack`). The disc is 410 MB of the heap
from the start; it is read whole.

| Build | At the match's start | Six minutes later |
| --- | --- | --- |
| `main` | PSS 1,159, heap 625, graphics 388 | not run |
| `main` with `MemoryHints::MemoryUsage` | PSS 1,106, heap 622, graphics 335 | PSS 1,549, heap 791 a minute before, graphics 635 |
| the same with at most 16 bands a field | PSS 800, heap 503, graphics 141 | PSS 935, heap 557, graphics 225 |
| `main` with at most 4 bands a field (two runs) | PSS 805 and 807, heap 486 and 489, graphics 162 and 167 | PSS 823, heap 492, graphics 179 (one run; the other was ended after four minutes at 827, 492 and 177) |

The first row's build was not run for six minutes: the rise before the
change is the second row's, whose hint is not on `main`. With four bands
most of what is gained comes in the first minute (graphics 167, then 175,
175, 176, 177, 178 and 179 at each minute of one run; 162, 173, 174, 176
and 177 in the other).

With the machine paused nothing rises (two minutes with 16 bands, every
figure within 1 MB). The allocator's report of what wgpu itself holds is
small and steady in every build: 13 to 14 MB allocated, 80 MB reserved in
two blocks (32 MB in four with `MemoryHints::MemoryUsage`, which took
about 50 MB off the process's graphics memory and nothing off its rise;
it is not part of the change). The device had no more than one field
outstanding.

**The source** was named by allocation backtraces (a local build whose
`wrap.sh` sets `LIBC_DEBUG_MALLOC_OPTIONS=backtrace`, two dumps by
`am dumpheap -n` two minutes apart, compared by stack; the machine runs at
a quarter to a half of its pace under it). Of 111 MB that the heap grew by
with 16 bands, 90 MB were blocks of 444,776 bytes that the driver takes
in `vkAllocateCommandBuffers`, called from
`wgpu_hal::vulkan::CommandEncoder::begin_encoding` at four places in
wgpu's own code: the start of a render pass, the commands before it, a
submission, and the queue's pending writes. The player's own were 160 of
them at the first dump and 368 at the second (another 11 to 13 belong to
the system's drawing of the controls). wgpu records every render pass in
command buffers of its own, allocates them sixteen at a time, resets a
pool after its submission without trimming it, and keeps every encoder
for the next use; so an encoder holds as many as its largest field asked
for, and the encoders reach that one after another, which is the rise.

`Compositor::compose` draws each band of a field in a pass of its own.
Most fields of the match have one or two bands; a field in which the game
writes VRAM or color RAM before most of its lines has a band a line, and
217 were counted in one field and 18 to 30 in others.

**The bound.** `Renderer::capture_fields_in_bands` lets a player bound the
bands of a field: where memory changes before a line once the field has
them, that line and the rest of the field are composed in software and
travel as pixels, and the changes reach the program with the next field's
first band. The native player asks for four. With four, the player's
command buffers were 160 at both dumps, ten blocks of sixteen (68 MB),
and the heap grew by 0.9 MB, half of it one vector of the board's. A
band takes about three command buffers by the places above (the pass,
the commands wgpu puts before it, the copies between two passes), so
four bands stay inside the sixteen an encoder allocates at once; that
is read from wgpu 31.0.1, and the count on the phone agrees with it.
With sixteen, 46 to 544 lines in a window of 900 fields (about 200,000
lines) went to the software renderer in the windows that had such a
field.

On the desktop above, the same title from its start into the match (7,000
fields, unpaced, no window): 23,894 of 1,567,624 lines are the software
renderer's without a bound, 24,575 with sixteen bands and 26,459 with
four, which is 2,565 lines more. The video thread's time does not show
them: 0.400, 0.421 and 0.420 ms a field without a bound against 0.400,
0.425 and 0.422 with four, three pairs run side by side.

The pace did not change: 60.0 pictures a second in windows of a second at
the start and the end of each run, with none later than 25 ms but one in
the run with sixteen; board 58 to 73 % of a core, the sound owner 38 to
46 %, the video thread 42 to 46 % (three samples with four bands; 74 to
79, 33 to 39 and 36 to 52 on `main` the day before).

The browser player's capture is not bounded: its passes are recorded by
the browser's WebGPU implementation, whose memory was not examined.

### Against the browser player on the phone

The same phone ran the browser player in Chrome 159 and the package in
turn on 2026-12-30: the page built from `main` at ab53f9b, the package
from 89a51e2, which differs from it in tests, a comment and a diagnostic
digest only. The page was served from the desktop over `adb reverse` with
the headers that isolate it, so it had shared memory, the GPU display and
its three Workers; its storage was emptied before and after each run, the
console's clock was left unset as in the package, and the sound ran
through a gain of zero. The route was keyed in by field. The board
Worker's time is the time it spends inside the Wasm module, its waits for
the sound owner included (about 1 ms a field in the fight).

| Scene | Browser | Package |
| --- | --- | --- |
| Code R's boot, fields 600–1800 | 59.83 and 59.88 fields a second; board 9.6 to 9.7 ms a field | 59.91 and 59.92; board work 10.2 to 10.3 ms, 9.3 to 9.4 of them CPU time |
| Virtua Fighter 2, a fight, fields 4000–5200 | five runs: 36.4, 36.5 and 37.0 fields a second with the board's Worker at 25.1 to 25.8 ms a field, and 29.8 and 28.2 with 31.5 and 33.2 ms | 59.94 to 59.95; board work 14.8 to 15.9 ms, 12.9 to 14.7 of them CPU time |

The master SH-2 retires the same instructions a field in both: about
92,000 in Code R's boot and 150,000 in the fight. Code R's row does not
compare the code: a thread with time to spare is left at a lower
frequency (the hint above takes that scene from 10.5 to 7.0 ms), and the
frequency was not sampled there. The fight leaves no time to spare, and
there the browser's board takes 1.7 to 2.2 times the package's CPU time,
from one pair of neighbouring runs to another.

The two slowest browser runs were in one session of six alternating runs,
in which the browser's board time rose from 25.8 to 31.5 and 33.2 ms
while the package's CPU time rose from 14.0 to 14.2 and 14.7, the battery
going from 29.6 to 34.5 °C; a browser run of another session at 32.0 °C
took 25.8 ms again. What slowed the browser more than the package there
was not examined; in the session with the switch below the fastest
cores were lower ahead of the last run's window than ahead of the
third's, but the samples in between do not follow the runs' times.

**Where the thread runs.** In one pair of runs, sampled seven and nine times
during the fight, Chrome's Worker for the board and the package's board
thread were both on the two fastest cores, at 2.05 to 2.25 GHz, 88 to
95 % and 78 to 95 % busy. The other pairs were not sampled.

**By function.** The board's CPU time in one further pair, from Chrome's
sampling profiler on the Worker (a build whose module keeps its function
names; every other section of it is byte for byte the shipped one) and
from `simpleperf` on the package's board thread. The last column is the
desktop's Chrome alone: the same profile with
`--js-flags=--wasm-enforce-bounds-checks` over the default's, in two
pairs of runs made at once.

| Function | Phone, package | Phone, browser | Ratio | Desktop Chrome, checks forced over default |
| --- | --- | --- | --- | --- |
| `Machine::fast_tier_run` (the SH-2 loop) | 4.75 ms | 9.17 ms | 1.93 | 1.27 and 1.31 |
| `Vdp1::advance_with_bus` | 1.96 | 2.88 | 1.47 | 0.99 and 0.95 |
| `Machine::advance_frame_fast_part` with `Bus::fast_advance` | 0.90 | 2.82 | 3.12 | 1.53 and 1.72 |
| `Bus::grant_bus_transaction` | 0.44 | 1.73 | 3.96 | 1.43 and 1.67 |
| Everything else | 4.97 | 9.15 | 1.84 | 1.23 and 1.31 |
| All | 13.02 | 25.75 | 1.98 | 1.23 and 1.28 |

Milliseconds a field. The browser's column leaves out 1.05 ms a field in
which the Worker waits for the sound owner, and has 1.18 ms of the page's
own JavaScript on the Worker in "Everything else"; the module's functions
alone are 24.57 ms, 1.89 times the package's. The compilers inline
differently, so the third row joins what the browser's build has in one
function and the package's in two. This pair's package run was the
fastest of the day (12.9 ms of CPU by its own report), which is why its
ratio is among the higher ones.

**With the checks switched off on the phone.** Chrome's
`--js-flags=--no-wasm-bounds-checks` leaves the checks on memory accesses
out of the generated code; V8 keeps it for measuring, and with it an
access outside the memory is not caught. The phone's Chrome took the
switch from `/data/local/tmp/chrome-command-line` while it was the
system's debug app (`am set-debug-app`), and its `chrome://version`,
read before each run (after it for the first), showed the switch in each
run with it and not in the others; the file and the setting were removed
afterwards. Six runs of the fight in one session, fields 4000–5300,
Chrome restarted before each but the first, with the build that keeps
its function names, no package run among them:

| Run | Checks | Battery, °C | Fields a second | Board Worker, ms a field |
| --- | --- | --- | --- | --- |
| 1 | as shipped | 27.5 to 28.1 | 37.45 | 25.12 |
| 2 | off | 29.1 to 30.2 | 46.52 | 19.91 |
| 3 | as shipped | 30.8 to 32.0 | 28.52 | 32.83 |
| 4 | off | 32.6 to 33.7 | 38.07 | 24.35 |
| 5 | off | 34.0 to 34.8 | 31.44 | 29.39 |
| 6 | as shipped | 35.0 to 35.6 | 25.57 | 36.29 |

A run with the checks takes 1.26, 1.35 and 1.23 times the run without
them that it is paired with (1 with 2, 3 with 4, 6 with 5); run 3 is 1.65
times run 2 before it. The phone warmed all through and every run was
slower than the one of its kind before it, so no two runs are at one
temperature. The run without the checks is the later of the two in the
first two pairs, which would make their ratios too small, and the earlier
in the third, which would make it too large; yet the third is the
smallest. The runs do not slow evenly (run 5 took 1.21 times run 4, three
minutes before it and also without the checks; run 6 took 1.11 times
run 3), so what differs between like runs is as large as what the switch
changes, and the three ratios do not bound its effect. Each run without
the checks was faster than the as-shipped run before it and the one
after it. The sound owner's and the picture's Workers, the same module,
took 6.84 and 8.04 ms a field in run 1 and 5.80 and 6.82 in run 2.

The cores were sampled in runs 3 to 6: six samples within about five
seconds, two minutes into each run. That fell a few seconds before field
4000 in runs 3 and 5, more than half a minute before it in run 6 and
at it in run 4, so the samples are of the scene leading to the window,
with the Worker 88 to 100 % busy, and not of the window. The two fastest
cores stood at 2.05 to 2.25 GHz in five of six samples of run 3, at
2.05 GHz in three of run 4 with 1.28 in two, at 2.05 GHz in four of
run 5 and at 1.75 GHz or less in all six of run 6; the Worker was on a
middle core in one sample each of runs 3 to 5 and in three of run 6. The
samples do not follow the runs' times: run 4, the fastest of the four,
has lower ones than run 5.

Runs 5 and 6 by function, from the same profiler:

| Function | Checks off (run 5) | As shipped (run 6) | Ratio | Desktop Chrome, checks forced over default |
| --- | --- | --- | --- | --- |
| `Machine::fast_tier_run` | 11.49 ms | 13.57 ms | 1.18 | 1.27 and 1.31 |
| `Vdp1::advance_with_bus` | 3.98 | 4.46 | 1.12 | 0.99 and 0.95 |
| `Machine::advance_frame_fast_part` | 2.60 | 3.86 | 1.49 | 1.53 and 1.72 |
| `Bus::grant_bus_transaction` | 1.47 | 2.23 | 1.52 | 1.43 and 1.67 |
| Everything else | 11.19 | 13.31 | 1.19 | 1.23 and 1.31 |
| All | 30.72 | 37.44 | 1.22 | 1.23 and 1.28 |

The waits are left out as before (0.87 and 1.22 ms). "Everything else"
has the page's own JavaScript on the Worker, which carries no such
checks: 2.02 ms in run 5 and 1.95 in run 6; the module's functions alone
are 28.70 and 35.49 ms, 1.24 times. Whether all of that is the checks is
not shown. The JavaScript did not slow from run 5 to run 6, but it is no
steady measure (1.18 ms in the cool profile above and 1.65 times that in
run 6, while the module as shipped rose 1.44 times); the VDP1's function,
which the forced checks leave alone on the desktop, took 1.12 times; and
run 6 retired 1.5 % more master instructions a field than run 5 (152,491
against 150,247; runs 1 to 3 are as run 5, run 4 as run 6). In
proportion the switch takes most from the functions the forced checks
add most to on the desktop; of the 6.7 ms between the two runs, 2.1 are
in the SH-2 loop and 2.1 in "Everything else".

Run 1 is what the cool runs of the earlier sessions took (25.1 to
25.8 ms), beside which the package's CPU time was 12.9 to 14.5 ms.
Against those, run 2's 19.91 ms is 1.4 to 1.5 times the package, and the
checks are 5.2 of the 11 to 12 ms between browser and package: about
half, the browser's figures having about 1 ms of waiting in them that the
package's have not. That is one pair; by the other two pairs' ratios the
5.2 would be 4.8 to 6.5. It is also across sessions: the package was not
run in this one.

As far as it was measured:

- The desktop has part of the difference. With the three programs
  running at once on a loaded machine, the native player built with the
  package's flags took 8.5 ms of board CPU time a field, Chrome's Worker
  11.1 ms and Chrome's with the checks forced 13.7: 1.31 and 1.61 times.
  That is one run each, and the native figure is the thread's CPU time
  while Chrome's is time spent inside the module. The quiet comparison
  above has 1.21 for this scene, against a native build with branch
  counts.
- V8 has no trap handler on Android. On a desktop it reserves guard pages
  beyond a module's memory and lets the processor fault on an access
  outside it, so the generated code carries no check.
  `src/trap-handler/trap-handler.h` (V8's main branch on 2026-12-30)
  leaves Android out of every native platform it lists and stops the
  build with `The V8 trap handler should not be enabled on Android` if it
  were on, with the comment that a careful security review would have to
  be made first. A load or store whose address is not a constant below
  the memory's declared size therefore carries a compare and a branch
  there. That was read in the source, not seen in the phone's generated
  code; that the switch above changes the time shows they are there, and
  what they cost. Forcing the same on the desktop adds 23 to 26 % to the
  board Worker's time in three sets of runs, most in the functions that
  reach their state through pointers and nothing in the VDP1's.
- The phone's 1.7 to 2.2 is more than the desktop's 1.61 in most pairs,
  by a few per cent to a third, and that part is not explained. In the
  profiled pair it lies more in the many small functions (about half of
  it) than in bus arbitration and the device hold (about a third), and
  the VDP1's function has some although the checks cost it nothing on
  the desktop. Whether a check costs a larger share on the phone's cores
  is not settled: the switch above gives 1.23 to 1.35 for the board
  Worker on the phone, at no one temperature, against 1.23 to 1.26 forced
  on the desktop; a native kernel with one explicit compare and
  branch before each access takes 1.38 times its unchecked time on the
  phone's fastest cores and 1.36 on the middle ones, and the same kernel
  in three desktop runs, too uneven under the machine's other load to
  keep, took 1.9 to 2.2 times.

The module is not left in V8's baseline compiler. The desktop with
`--js-flags=--liftoff-only` takes twice the default's board time, and
4.7 and 6.9 times in `complete_bus_transaction` and `grant_cpu_internal`;
code left there would be at least that much slower than native code, and
the phone's ratios to its package in those two are 1.7 and 2.3.

No declaration of the memory was found to matter: small kernels
take the same time in the phone's Chrome with a growable, a fixed-size
and a shared memory (3.54, 3.53 and 3.55 ns a step of an interpreter
kernel). What reduces the checks is what reduces memory accesses in the
paths that run most.

### Not verified

- Against the browser on the phone: the package beside the browser
  without its checks in one session, and so what is left between the two
  without the checks (1.4 to 1.5 across sessions) and why that is more
  than the desktop's 1.2 to 1.3; the switch at one temperature, or in
  enough runs to bound its effect (three pairs in one session; on the
  desktop it undoes the forced checks: 6.27 ms of board time by default,
  7.74 forced, 6.33 forced and switched off again, four runs at once); a
  profile without the checks while the phone is cool; frequency and cores
  inside a measured window of that session, and at all in its runs 1
  and 2. Nor: why the phone's ratio varies between pairs; what slows the
  browser as the phone warms and why the package rose less; frequency
  and cores of the package in any pair but one; a per-function profile of
  the desktop's native player inside a paced window (the one taken fell
  before the window and was not used); another browser on Android, an iOS
  browser, another title or scene.
- The player's own activity: on a phone, by a person's fingers, more than
  one at once; the sound's level and mute by ear; Android 11 to 15 (only
  API 36 was run) and a device whose web view is older than the emulator's
  or missing; a tablet, split screen, a large font, a screen reader; a
  game started from a disc put in at the BIOS's own screen, and a disc
  changed while a game that asks for the next one waits for it; a game
  that uses the expansion RAM or the Power Memory (only that the machine
  has the cartridge, and that its file is written and read); the icon on
  a launcher other than the emulator's;
  files from a provider other than the device's own storage (an SD card,
  another program; cloud files are not offered); a provider that does not
  tell a file's length or does not keep the permission; whether the kept
  permission survives a restart of the phone; a disc too large for the
  phone's memory, which is read whole; the program ended by the system
  while the picker is in front (the kept and the new choice are then
  opened one after the other; not run); a provider that does not answer,
  behind whose file the next choice waits; a disc chosen in the moment
  Play is pressed, and a disc whose file cannot be read (the page's script
  was run with those events outside the program, not the program); a
  start that ends by itself while Reset is pressed; a provider that hands
  out a pipe, which can be read once; what a person makes of the library's
  own failure messages, which are passed on as they are. Every file a
  person chooses stays open until the program ends.
- On a phone: sound latency as a person has it, touch with real fingers
  and more than one at once, a real pad, more titles than the two above,
  a phone that is not charging, another phone.
- The picture and the sound as a person has them. Pictures were compared
  as digests and counted as lines; nothing was looked at or listened to.
  In particular the 4:3 placement was checked by the surface's size only.
- A Vulkan driver other than the Pixel 7a's with the compositor's
  shaders. If one refuses them the player stops with the device's message;
  there is no software picture to fall back to, as on the desktop.
- With the bands of a field bounded (#501): more than six minutes, and
  what the graphics memory still gains after the first minute (about a
  megabyte a minute, 175 to 179 MB from the first minute to the sixth);
  the six minutes of `main` itself, without the hint; another title, and
  one that writes memory before its lines in every field, whose lines
  past the fourth band are then the software renderer's in every field
  (its cost on the phone was not measured; Virtua Fighter 2 has such
  fields now and then); memory on the desktop's adapters, with or without
  the bound; the driver's memory under the browser player; whether a
  later wgpu or another Vulkan driver keeps as much.
- A window that changes size other than by turning, split screen, a call or
  another program's sound arriving, a sound device that changes
  (headphones), the system ending the process while it is away.
- A profile trained on the phone itself (`--train` there); the build
  tried used the desktop's.
- What is left when the system ends the process out of sight. Going out of
  sight writes the save file at once; the console's clock, which runs on
  emulated time, is behind by the time spent away afterwards, as after a
  pause on the desktop.
- A measurement run ended while the disc is still being read: the
  activity's thread waits for the board, which reads the whole disc first
  (10 to 35 seconds on the emulator), and the system may call that
  unresponsive.
- After every run the log has a few lines `Ignoring spurious JVM callback
  after last activity reference was dropped!` from the glue: the activity
  is closed by returning from `android_main`, and its last events arrive
  after that. They were left as they are.
