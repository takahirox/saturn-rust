# Saturn state files and resume

A save state belongs to one console configuration and its mounted media.
The browser retains up to 16 manual entries across all games, one automatic
checkpoint and one set of pre-load recovery files per origin. To free a slot
without the original media, open **Save state → Other games and configurations**.
Use the preview and date to choose a state, export it and confirm deletion.
Only entries matching the active game and configuration can be loaded or
overwritten. The picker pauses playback and restores the prior Play
or Pause intent on close. Selecting a preview only chooses the destination.
Save overwrites that destination or creates an entry for **New state**.
Import always creates another entry after checking both owners and rendering
the preview. Delete requires confirmation. Export before clearing site data.

## Playback boundary

The playback Worker serializes commands. It finishes an in-flight field,
takes canonical Sound back (including recorded writes and pending sample
work), and waits for the bounded presentation and PCM receipts. In relaxed
playback the active Sound owner returns its state at the final field clock
after the preceding writes and PCM replies. Main checks the reply count
before accepting the delta. A failed return or missing audio falls back to
local replay of the outstanding interval, which can still stall playback.
A Sound acknowledgment fences earlier replies before encoding. A renderer
request follows the last flushed video chunk on the same ordered channel.
The renderer checks the field count and captures its own raster, scanout,
sprites and memory. The board keeps its producer-side journal state.
Neither side advances to the next field during capture. The Worker can
restart playback while hashing and saving the owned bytes.

The board includes both SH-2s, caches and pipeline state, readiness clocks,
pending bus transactions, interrupt sampling, DMA, SCU, RAM, cartridge,
CD block and audio, VDPs, 68000 and SCSP, SMPC and RTC. The machine retains
emulated PCM still in the device. Host input levels, AudioWorklet buffers,
browser pacing, generated code, lookup templates and retained rendering
optimizations are excluded. Controller protocol work already sampled by
the guest remains part of the device. The CPU compiler starts with an
empty map and fresh profiling data. If compilation failed before capture,
resident workloads stay on lean timing after restore. Fresh video row
caches rebuild on scanout. The SH-2 cache keeps its resident instructions,
but its process-local code revision is written as zero and ignored on load.
Rebuilt polling templates must check the actual instruction bytes again.

Loading prepares a separate board against the already mounted immutable
media and stages a separate renderer. The player validates both records,
their shared raster position, clock, TV mode, rendering configuration and
the output image before installation. Sound transport resets at the
settled boundary. The renderer holds the old instance for rollback while
the console transaction runs. Presentation sequence numbers
remain monotonic, a new epoch rejects old input and output, and the page
clears held input and queued audio before showing the restored pixels.
Automatic playback can continue silently until a game key, screen click or
touch control lets the browser start sound. The speaker also offers a retry.
Mute and zero volume remain in effect.

## Version 1

The portable browser envelope is at most 32 MiB plus 44 bytes. It contains
eight ASCII bytes `SRPLAY01`, a big-endian u32 board length, the board,
the renderer, then a SHA-256 digest of all preceding bytes. Each inner
record has a 16 MiB limit, an eight-byte tag (`SRMACH06` or `SRVIDE02`),
32 identity bytes (zero for the renderer), fixed-width little-endian
bincode 1 data and a little-endian CRC-32/ISO-HDLC of the preceding record
bytes. Reject trailing bytes, incompatible tags and failed integrity or
device shape checks. Checksums detect corruption and do not authenticate
a sender. Only import trusted files.

Compatibility follows the serialized Rust field order, enum variants and
execution semantics. Bump the tags for incompatible changes. There is no
migration from unknown versions. Board revision 04 preserves the Wasm
compiler fallback decision that determines lean playback timing. Board
revision 05 adds the master's wait for the CD block that lean playback
holds (#370): the recent issues, the iteration being recorded with its
record of stores, and the hold. A hold shifts the phase of the guest's
poll, so a restored board continues as the saved one only with all of
it. A record that names anything but Work RAM, a record without a
recorded iteration, one that begins later or spans more issues than a
record can, and a hold that ends later than a hold can, by the board's
main clock, are rejected. Earlier revisions lack these and are rejected. Within revision 05, a
bus held for the rest of an SH-2 DMAC unit that lean playback took whole
(#373) is one more variant at the end of the bus owner's enumeration:
boards written before it load unchanged, and a build from before it
rejects a board saved during such a hold. Such a hold that ended before
the board's main clock, ends more than 1,024 clocks after it or belongs
to the DMAC of a disabled slave is rejected. The board also records when
Sound last restarted so its local time can be checked against the board
clock even after SYSRES or a PLL change.
Board revision 06 and renderer revision 02 (#393) drop the second set of
rotation line starts and coefficients that VDP2 kept for mosaic pictures:
rotation pictures step once per raster line in either field. The same
change plays through a track/index play end and shifts DAC18B output, so a
restored title would continue differently. Earlier revisions are rejected.
Within revision 06, the main CPU's wait for the SCSP on a sound-area read
(#395) changes only the clocks charged to reads issued after a restore:
boards written before it load unchanged.
The board retains each controller protocol and any sampled handshake
packet. Live buttons, axes and triggers return to neutral.

The identity binds boot mode, cartridge,
fast and lean switches, video transport, TV standard, region, target and
build features to the SHA-256 digests of the BIOS and mounted medium when
present. For lean playback the identity also distinguishes the tail-call
and compatible Wasm builds. A missing tail-call instruction can force a
resident loop back to lean timing on a later field. Each build rejects
lean states from the other build and older lean states that omit the
variant. Timed playback remains compatible across these builds.

A resolved track layout includes timing, indices, modes, flags,
offsets and strides. Hash each referenced file, the CHD container or ISO,
and any SRW1 data. Cache the digest with the immutable medium. File names
alone cannot establish a match. Reattachment preserves cover, recognition,
pickup and FIFO state. No whole images or firmware are bundled, although
RAM and buffered sectors can contain parts of them.

## Storage and recovery

Schema 2 adds a states store beside the unchanged version 1 battery records
in IndexedDB. Manual Blobs and the small index of 160×120 RGBA previews
commit together with strict durability. The automatic record contains its
own Blob, generation, media selection IDs, cartridge, timing, playback
intent, target ID and console revision. Checkpoint writes are serialized
and coalesce pending transitions. They run shortly after Play, every 30
seconds during play, on Pause, on live media changes and on visibility
loss or departure when possible. Reset and media changes invalidate the
old checkpoint in IndexedDB. While that write is pending, a temporary
localStorage marker identifies the discarded timeline in case navigation
interrupts the write. A killed process can interrupt the last save. The
service worker caches only public runtime assets.

A manual restore always asks before replacing shared progress. It checks
the console revision and session generation inside the write transaction,
stores the previous internal memory, Power Memory and clock recovery file,
installs the replacement devices and retires the previous resume point.
Use the three **Recovery** downloads with the ordinary raw import controls
before loading again. Session-only mode cannot commit a restore.

The player tries automatic resume before applying the **Date & Time**
preference. Cold boot with sync off keeps the usual offline advancement.
With sync on, the player samples local time once before executing the
first guest instruction. Synchronizing checks the console revision and
session generation, saves the staged clock and retires the old resume
point in one transaction. **Sync now** then requests a new checkpoint
for eligible sessions. Manual Load restores the clock from the state.

Automatic restore requires the retained library selections, timing and
cartridge, both matching backup images and a compatible console revision.
Every native commit still replaces the console token. When only the RTC
ticks or the host timestamp changes, the battery head can carry the
generation, original token and 16-byte clock image of the checkpoint this
Worker last committed or successfully restored. Simply reading a session
does not grant that permission. A backup write, a change through SETTIME
or SETSMEM, or an explicit import breaks the link. Older records without
a link still need an exact token and clock match.

The Worker takes the token, clock and device revisions after flushing
native saves at the stopped board boundary. Native polling continues
during hashing. Before publishing, the Worker waits for pending native
writes and holds further polls through the strict transaction. A change
to a committed device revision cancels publication. If only the RTC
advanced, the new checkpoint and its link commit together. The transaction
also checks the observed session generation and latest native token.
An abort leaves the previous checkpoint in place. Native writes need
no copy or rewrite of the checkpoint Blob.

On reopen, a linked checkpoint must match the original clock image,
including phase, and the current clock-set flag and settings. Gameplay
continues at the captured field with the latest committed RTC, without
adding offline time. Normal boot keeps its existing offline clock policy.
If a newer shared save prevents resume, use **Play** to boot with that
save. Export unsaved console data before reloading after a tab conflict.
For quota errors export and delete unneeded states, then retry. Clearing
site data removes all local copies.

## Reproducing the checks

Run `cargo test --locked --all-features --lib -- private_poll remote_sound_tests`
for the fresh-process polling regression and Sound owner checks. Run
`cargo test --locked --all-features --test save_states --test cdda --test chd --test scsp_dma`.
These original guests exercise the two processors, ordered video and Sound,
mid-transfer DMA and 68000 output, mixed data and audio, mid-sector
de-emphasis, open cover and ejection, and media and format rejection.
After the [web build](setup.md), run `node --test scripts/sh2-regions.test.mjs`
to compare uninterrupted and restored ROM and writable loops on the
compatible Wasm build without tail calls and check rejection of a resident
lean state from the tail-call build. Run `npm run test:browser -- --group=pwa`
for the state picker, interrupted transactions, cross-tab conflicts,
configuration and media mismatches, and offline Play and Pause.
Run `npm run test:browser -- --group=consoleSaves` for the Tokyo local
clock, original INTBACK and SETTIME guests, interrupted checkpoint,
storage failure and raw save management checks. The full browser suite
also checks local libraries, live disc exchange and playback.

Run `BROWSER_CHANNEL=chrome node scripts/benchmark-player.mjs --scsp-checkpoints`
to exercise the original scsp-clock guest through startup, two scheduled
saves 30 seconds apart and Pause. The regression checks that Sound returns
from the worker without local replay over the full interval. Timing is
reported separately so a busy host does not set the performance target.

### Interrupted automatic resume (#377)

On `8dd1bdb`, the PWA regression ran Star Collector in one Chrome 159
tab, waited for the scheduled running checkpoint and advanced several
more fields. It dispatched pagehide and held the next checkpoint hash.
IndexedDB showed a different RTC image and console token with the same
checkpoint generation. Closing the page and reopening offline produced
“Resume unavailable. Console saves changed since the last checkpoint.”
The old timestamp exception required an identical clock image. Even
ordinary subsecond progression broke that match. Separately, stamping
a Blob at commit could associate it with writes made after capture.

With the fix the same check restored the exact recorded field, disc and
Play intent. The test also reloads a paused checkpoint, forces native
polling during hashing, checks the restored RTC and exercises visibility
loss. A looping original SH-2 guest writes internal memory during hashing
to check refusal and preservation of the newer byte. Explicit clock
replacement and a truncated automatic Blob also prevent restore.

Local CI checks passed for fixtures, formatting, native and Wasm builds
and Clippy, 1,722 native tests and 37 Node tests. The shared run in
Chrome 159 timed out waiting for fullscreen focus. Both shards passed
with the pinned Chromium 145 headless shell, including console saves
and PWA. The aggregate verifier confirmed all 79 groups on the same
web build.

With Chrome 159, the scsp-clock check advanced 1,793 fields between
the two periodic saves, with no local Sound replay, audio drops or
underflows. The second periodic save took 16.7 ms to capture and
26.1 ms through commit. The maximum overlapping presentation gap was
29.9 ms. Timings depend on the host and workload.

The original device sequence remains unknown. These local checks do not
measure OS process kills or installed mobile PWAs. The merge-triggered
Pages revision and published online and offline reopen still need
post-merge verification.

## Local measurements

On an Apple Silicon desktop host, the all-feature native Hardware Lab
round trips used 5,353,953 to 5,364,232 bytes including Power Memory.
One run took 14–15 ms to capture and about 12 ms to prepare. Concurrent
test load increased individual observations to 29 ms.

Browser capture time includes stopping at a field boundary, settling Sound,
draining presentation, flushing console saves and capturing both records.
The full request includes hashing and the IndexedDB commit. The longest
presentation gap overlapping each request includes the next frame after
the receipt. Playback can restart before the commit.

In Chrome 159, scsp-clock advanced 1,794 fields in 30.002 seconds between
scheduled saves. Sound returned once over that interval with zero local
replays. The second scheduled save used 6,443,186 bytes, took 25.5 ms to
capture and 35.6 ms through commit, and had a 31.4 ms presentation gap.
The startup save had a 71.7 ms gap. Neither 31-second window added audio
underflows or dropped frames. The earlier synchronous replay had produced
a 1,907 ms gap and 75,264 additional underflow frames in review.

The original runtime-loop workload in Chrome 159 with
`node scripts/benchmark-player.mjs --states --warmup=30 --seconds=4 --runs=2`
produced a 6,440,242-byte running checkpoint. Capture took 51.2 ms and
the full request took 61.2 ms. The paused checkpoint took 12 and 19.4 ms
respectively. Restore took 77.3 ms. Wasm linear memory high-water marks
were 21,102,592 bytes for playback, 13,041,664 for video and 4,259,840 for
Sound. These exclude JS, browser storage buffers and graphics allocations.
The two windows averaged 59.5 fields/s with no observed audio drops or
underflows. Maximum presentation gaps were 61.5 ms during the window with
capture and 19 ms during the next window. The 30-second interval limits
these hitches and write volume while leaving room for lifecycle saves.
The player hashes large media on mount, which can increase load time.
Pixel 7-class performance and installed mobile PWA storage behavior still
need physical measurements.
