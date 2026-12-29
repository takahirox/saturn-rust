# Native desktop player (#483)

The project's player runs in a browser. `native/` is a second player for
the desktop, written to answer one question: what does the same machine
cost when nothing of the browser is around it. It was built and measured
on macOS (Apple M4 Max); nothing else was tried.

It is a trial. It has no interface beyond a window and the keyboard, and
it is not built or tested by CI.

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
library changed.

What it does not have: a software picture when the adapter is refused (it
stops), television filters, save states, a second pad, analogue pads, a
disc change, PAL, cartridges. A window that is not the picture's size is
scaled by the system, bilinearly.

## Use

```sh
sh scripts/build-native.sh
native/target/release/saturn-native <bios> <disc.cue|disc.chd|disc.iso> --save console.sav
```

Keys are the browser player's: arrows, Z X C (A B C), A S D (X Y Z), Q W
(L R), Enter (Start). Space pauses; Tab held runs unpaced. Without
`--save` nothing is stored and the console starts at the BIOS clock screen
every time. The file holds the internal backup memory and the SMPC clock
with the time it was written and a checksum, and is replaced as a whole.
A file that is not one, or is damaged, stops the start and is left alone.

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

- Any machine but one Apple M4 Max; any system but macOS. The crate
  compiles its scheduling calls only there; elsewhere it would run with
  ordinary sleeps, and that was not tried.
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
