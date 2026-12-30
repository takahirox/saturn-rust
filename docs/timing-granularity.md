# Which timing has to be fine (#485)

The owner asked (2026-12-29) what this emulator has to reproduce finely and
what it does not, from other emulators, from the hardware's documents and
from what titles do, and for any speed that follows to be adopted. This is
the record: what was read, where relaxed playback spends its time, what was
tried, what was kept and what is left.

It is about relaxed playback with the lean SH-2 tier, the browser player's
default. Nothing here changes what the exact scheduler does.

## What other emulators model

Read from the sources of Ymir v0.3.3 and Mednafen 1.32.1 (Beetle Saturn),
two emulators that run the library at speed, with their per-title tables and
the comments that say why an entry exists; Kronos, MAME and the MiSTer
core's history for further named titles; Sega's and Hitachi's manuals for
what the hardware does. Nothing in the table is a finding of this project.

| Detail | Ymir | Mednafen | Titles named as needing it |
| --- | --- | --- | --- |
| Master and slave SH-2 interleave | at most 32 cycles; 64 broke two titles | per instruction on a shared bus clock | Virtua Fighter, Fighters Megamix, Sonic Jam and a short list in MAME |
| Cost of an instruction | one cycle and its accesses, a load-use stall | one cycle a fetch, part of the pipeline, a write buffer | two titles (interrupt atomicity) |
| Cache | off, on for 11 titles | data cache on; full or with coherency call-backs for about 120 titles | those lists; Chaos Seed and Fighting Vipers are in Mednafen's |
| Cost of a bus access by area | a fixed table | additions on the shared bus clock | both directions break named titles: Virtua Fighter 2 loses sound effects when the SH-2 is too fast |
| Synchronous DRAM refresh, the exact pipeline, SCI, UBC | not modelled | not modelled | none |
| SH-2 DMAC | the whole transfer at once at a slice's end | unit by unit against a time budget; a burst halts the CPU | about 27 titles need the bus to be held ("bus hogging"); one needs it not to be |
| SCU DMA | data at once, the end interrupt delayed by a formula; about 20 titles carry their own delay | chunks of at most 127 cycles against a budget, both SH-2 halted | several titles read the destination soon after, or need the interrupt late |
| VDP1 drawing time | a budget of cycles from rough estimates for each command | a budget, one cycle a pixel | Virtua Racing and four more; the erase limit: Panzer Dragoon |
| A CPU access slowing VDP1 | off, one title | off, about 15 titles | those lists |
| VDP2 access timings (cycle patterns) for the picture | modelled | modelled | Capcom's fighters and others |
| VDP2 access timings for a CPU access to VRAM (a wait) | **not modelled** | **not modelled** | **none found** |
| VDP2 registers and rendering | by the line | by the line | none needs less than a line |
| SCSP and the 68000 against the SH-2s | by the sample | within 128 SH-2 cycles | Virtua Racing; two titles for the 68000's pace |
| SMPC | a fixed time a command, INTBACK placed before VBLANK-IN | microseconds | about 30 titles |
| CD block | fixed command and seek times | by command and distance | four named |

Neither project says of anything that it may be ignored. The nearest is
Ymir's remark that most titles run without the cache.

Statements of the hardware that bear on it: the slave SH-2 asks for the bus
for each access and gives it back after the cycle (SH7604 §7.10); a
cycle-steal DMAC gives the bus back after each unit (§9); a CPU access to
VDP1's VRAM stops drawing (ST-013); a CPU read of VDP2 VRAM in a timing
without CPU access is held, and "the CPU can write up to two long words to
VRAM without having to wait" (Sega technical bulletin SOA-6).

## What follows for relaxed playback

Has to be about right, for many titles:

1. The SH-2s' overall pace against video and sound, in both directions.
2. How long VDP1 draws and erases.
3. How long an SCU DMA takes and when its end interrupt arrives.
4. SMPC command and INTBACK timing.
5. CD seek and status timing.
6. VDP2's access timings as they decide the picture, by the line.

Needed by named titles only: the cache, bus arbitration between the two
SH-2s and a DMAC holding the bus, an interleave near 32 cycles, the 68000's
pace.

No dependence found in any source: an interleave finer than 16 cycles,
VDP2 registers within a line, exact instruction times, refresh, a CPU's wait
for a VDP2 VRAM access timing, and which beat of a transfer a refresh or
another bus master falls between.

This project's own experience agrees with the first group. The lean tier
at first ran the guest faster than the console, and three titles broke
until a pace came back: Machi (two starts of the slave merged in a slice),
Virtua Fighter 2 (the destination of a cycle-steal transfer read at once)
and Chaos Seed (a VBLANK-OUT handler that reads the line counter).

## Where relaxed playback spends its time

A profile of the board thread in four scenes (in-process sampler, native
build of `main` at 45d00fe, lean tier, Sound on its owner, the picture on
the video transport), as shares of the board's time:

| Part | Virtua Fighter 2, fight | Fighting Vipers | Shining Force III | Chaos Seed |
| --- | --- | --- | --- | --- |
| The two SH-2s | 45 % | 44 % | 49 % | 51 % |
| Bus arbiter: DMA beats and refresh | 20 % | 25 % | 10 % | 15 % |
| VDP1 drawing | 19 % | 12 % | 30 % | 4 % |
| VDP2 writes and the video queue | 3 % | 4 % | 1 % | 13 % |
| On-chip timers | 5 % | 6 % | 5 % | 7 % |
| CD block | 4 % | 3 % | 0 % | 4 % |

The lean tier already has no cache, prefetch, bus beat, load-use or
multiplier timing. Its time is the interpreter's own structure (decode
tables, the step's bookkeeping, the loop that looks for polling), of which
the pace map that stands for cache misses is about 7 %. VDP1's time is
almost all drawing, not timing. Neither is a question of how fine the
timing is.

The arbiter is. It carries every beat of a transfer that no shortcut takes:
a grant, the allocator's walk through its masters and a completion for each.
Counted over 300 fields, beats a field:

| Beat | Virtua Fighter 2 | Fighting Vipers | Chaos Seed | Shining Force III |
| --- | --- | --- | --- | --- |
| Refresh | 2,204 | 2,204 | 2,073 | 2,073 |
| SCU DMA, High Work RAM to VDP1 VRAM | 5,563 | 28 | 288 | 1,881 |
| SH-2 DMAC, 16-byte units to VDP2 VRAM | 4,173 | 3,983 | 0 | 0 |
| SH-2 DMAC, CD data port to Low Work RAM | 0 | 1,320 | 3,243 | 0 |
| SH-2 DMAC, other | 526 | 1,100 | 216 | 594 |

One beat costs about 100 ns on the machine used (from the first change
below: 3,950 beats a field fewer, 0.40 ms less).

## Tried

Every comparison ran both builds at the same time on the same route, twice,
because the machine was loaded by other work throughout. A native harness
replays the route from power-on with the change in place, then records 1,800
fields: the board's time, the instructions each SH-2 retired, one hash of
both SH-2s' registers with the picture and the field's sound, the picture's
own hash and a hash of the head of VDP1's VRAM. "Identical" below means
that all of these agree in every field. Times are milliseconds of the board
thread a field; they differ between runs with the machine's load and are to
be read within a pair.

### Kept: a unit held across a device edge inside blanking

`Bus::block_units` takes whole 16-byte DMAC units to VDP2 VRAM when nothing
but time separates their beats (#374, #455). Lean playback also takes the
unit that crosses the next device edge and holds the bus until its last
beat would end, but did so only if the destination bank could never make a
write wait, that is, if every access timing of the bank belonged to the
CPU. Titles upload to banks the picture reads, during vertical blanking,
where no write waits either. The edge is the end of a scheduler slice, a
few hundred clocks away, so about every fourth unit crossed one and went
beat by beat: 247 of 889 units a field in Virtua Fighter 2 and 242 of 889
in Fighting Vipers, 16 beats each.

The unit is now also held if it ends inside the blanking interval the
raster is in (`Raster::vram_unwaited`). A raster edge inside vertical
blanking does not end the interval. The raster is where the devices were
last advanced to; the bus is ahead of it by the beats completed since, and
the unit ends that much later than its own clocks say, so the span asked
about starts at the raster (`Bus::fast_devices_at`).

A first version left that out and asked from the bus's own clock. An
independent review found it: after a held unit ends, the bus is up to a
unit ahead of the raster, and the next unit could be held across the end
of horizontal blanking or of the field, where its beats skip the wait the
single beats take. In the reviewer's sweep of start positions 828 of 1,344
runs differed from the single beats at some step, and in 167 of them the
block ended in another slice, up to 1,370 clocks early; with the correction
no run differs. The first version's measurements are not reported here. It had been
identical to `main` on six titles and had moved a page upload of Machi by
a few instructions over four fields, which was this defect.

A CPU can run while a unit is held: a cycle-steal block stops its own CPU
only in the case `Bus::fast_dmac_holds_bus` describes. A write to TVMD in
that time which turns the beam's position from blanking into display lets
the rest of the held unit, at most 16 bytes, reach VRAM without the wait.
The rule before had the same exposure through the display bit and the
cycle patterns.

The test that pinned the old rule
(`lean_whole_units_leave_a_displayed_bank_to_its_access_timings`) compared
every step with the single beats from one start position and so forbade any
hold on a displayed bank. It is now
`lean_whole_units_hold_a_displayed_bank_only_inside_blanking`, a sweep: a
block started at 14 positions of a displayed line, of the last displayed
line, of a line in vertical blanking and of the field's last line, in
slices of four sizes, for two settings of the cycle patterns. While a unit
is held its remainder must lie in blanking and the single beats must be
inside that unit; at every other step the two machines are equal. For each
setting it requires that single beats on displayed lines, holds in a
displayed line's horizontal blanking, holds across a line's end in vertical
blanking, holds in the field's last line and a block that goes on in the
next field all occurred. The first version's rule fails it at once, as do
holding always and the first version's rule in vertical blanking alone.

The second review ran the same comparison wider, uncommitted: seven
display modes with both field parities in interlace, 28 start positions,
five slice patterns, and the block on either CPU's DMAC, 11,200 runs
without a difference. It also compared lean playback with the exact
scheduler where the single beats are no reference, with the refresh timer
running and from High Work RAM: the hold adds one unit of lead over the
rule before (8 longwords against 4), and the block ends at most 43 clocks
before the exact scheduler's (30 with the rule before; 1,465 with the
first version). No committed test pins the hold in those two set-ups, nor
in PAL or with the 352-dot clock.

### Kept: the access timings of a VRAM half, kept until a register is written

`Vdp2::cpu_access_slots` walks the cycle patterns of the addressed half of
VRAM. Relaxed playback asked it for every CPU write to VRAM, before knowing
whether the raster is in blanking. Chaos Seed, which fills VRAM by CPU
writes, spent 3.7 % of the board's time there. The answer depends on the
registers alone and now lives in the existing access cache, which every
register write clears.

### Results

Both changes against `main` at 45d00fe (the library is the same at the
branch's base), two pairs:

| Title | Pair 1 | Pair 2 | Recorded fields |
| --- | --- | --- | --- |
| Virtua Fighter 2, fight | 6.14 → 5.73 (−6.7 %) | 6.15 → 5.76 (−6.3 %) | identical |
| Fighting Vipers | 5.41 → 5.02 (−7.2 %) | 5.41 → 5.00 (−7.6 %) | identical |
| Chaos Seed | 5.59 → 5.36 (−4.1 %) | 5.58 → 5.36 (−3.9 %) | identical |
| Shining Force III | 5.36 → 5.30 (−1.1 %) | 5.35 → 5.29 (−1.1 %) | identical |
| Machi | 1.53 → 1.50 (−2.0 %) | 1.53 → 1.50 (−2.0 %) | identical |
| Panzer Dragoon | 3.86 → 3.87 | 3.89 → 3.88 | identical |
| Code R | 2.49 → 2.47 | 2.50 → 2.49 | identical |

The fighters' gain is the held units, Chaos Seed's the kept access timings:
with the first version of the hold alone Chaos Seed did not move (6.06 →
6.06 twice), and the two fighters were the same with and without the
second change. In a run with eight more processes and a browser bench
beside it Fighting Vipers gained 3 % and Virtua Fighter 2 6.6 %: under
load the saving is not a fixed share.

### In the browser

The browser player from `main` and from the branch, at the same time on
the same route in Chrome (headless, the picture through the adapter, clock
synchronisation off so that the routes reach their scenes), three windows
of ten seconds, once. The Playback Worker's busy share of its time:

| Title | `main` | Both changes |
| --- | --- | --- |
| Virtua Fighter 2, fight | 41.5 % | 38.9 % |
| Fighting Vipers | 38.1 % | 35.2 % |
| Chaos Seed | 40.2 % | 38.8 % |
| Machi | 12.3 % | 12.1 % |

Every window of the first three titles is lower on the branch than its
partner on `main`; both ran at full speed. Virtua Fighter 2 again, two
of each at the same time: 42.7 and 43.0 % on `main`, 39.6 and 39.5 % on
the branch. The master SH-2's instructions in the sampled fields were
equal between the two players in the other three titles. In Virtua
Fighter 2 a run takes one of two sequences that part during the fight,
whichever player it is: of the six runs, two of `main` and two of the
branch took one, one of each the other. The route's inputs reach the
browser player by the clock, a field apart from one run to the next. A pair is all the shares
compare: the same measurement with the first version of the hold, beside
native runs that loaded the machine, read 59.7 → 54.9 %, 83.9 → 80.7 %,
60.8 → 59.7 % and 12.9 → 12.9 %.

### Not kept

- **Completing consecutive SCU DMA beats in one call** (`scu_span`, a loop
  inside `grant_fast_span` that granted and completed beat after beat without
  returning to `fast_advance`). Identical on five titles; no gain (Virtua
  Fighter 2 board 13.46 against 13.46 ms and 13.19 against 13.20 ms). The
  cost is the grant and the completion themselves, not the loop around them.
- **No refresh cycles** (measurement only, not a candidate as it stands).
  The board's time fell 2 to 5 % in six titles and 8 % in Machi. The picture
  changed in five of seven titles, because a refresh moves the beats of a
  transfer that is under way. Refresh is the largest single kind of beat in
  every title, and no source names a title that needs it; an exact shortcut
  for a refresh on an idle bus would get part of this.
- **No wait for a VDP2 access timing on a CPU write** (measurement only).
  Identical in Virtua Fighter 2 and Chaos Seed, where no write waited, and
  the whole gain there was the look-up that is now cached. Pictures changed
  in the other five. Not adopted: both reference emulators leave the wait
  out, but nothing is gained beyond the cache.

## Later: whole word units into VDP2 VRAM (#489)

A phone showed what the per-field averages above do not: single fields
that take several fields' time. On a Pixel 7a, Code R's boot has three runs
of six or seven fields with 30 to 60 ms of board work each, and a profile
of the same fields on the desktop has 69 % of the board in the bus arbiter.

The SH-2 DMAC fills all 512 KiB of VDP2 VRAM there from one word of High
Work RAM: word units, cycle steal, auto-request (CHCR 0x4601), 262,144
units, about 39,900 a field for seven fields. Counted over the seven
routes, by the size, source and destination of every unit:

- The BIOS makes this fill once at every boot, in every title.
- Code R makes it again at changes of scene: 46 such fields of 9,000 on
  its route.
- Virtua Fighter 2, Fighting Vipers and Shining Force III copy 350,000 to
  440,000 words from High Work RAM to VRAM over their routes, 48 to 96 a
  field in play. Word units to colour RAM are 72 to 144 a field.

So this is a matter of single fields, not of the pace in play. Only
16-byte units were taken whole; a word unit went through the general
grant and completion three times (a read, the buffer's acceptance, its
drain), and every write reached the renderer as an update of its own.

`word_units` takes them as `block_units` takes 16-byte units: at a unit
boundary, with nothing else on the bus, the units that complete strictly
before the next device edge. A unit is its read and its drain; the buffer
accepts the word in the drain's first clock. The drain waits for an access
timing as its ordinary grant would, from the raster where the devices
stand (the same position for every unit of a span) and after the BSC's own
waits, and the wait extends the access for the BSC as it does there, so
units are taken whole on displayed lines too. The unit that ends the block
and sets TE stays on the ordinary path. The slot a finished unit offers
(`dmac_yield`) is no obstacle: with no CPU, SCU or refresh request, which
the entry conditions exclude and which cannot arise while the devices
stand still, the allocator starts the next unit at once.

The test `relaxed_whole_word_units_equal_the_single_beats` compares the
whole units with the single beats after every slice, by clocks, raster,
registers, arbiter and BSC state and VRAM: two settings of the access
timings (none in the display, and some), five kinds of block (a fill from
one word of High Work RAM, copies from High and Low Work RAM, a copy across
the two halves of VRAM whose timings differ, a copy to falling addresses),
four start lines, five offsets in the line and four slice patterns, 800
runs of 120 words. It requires that units were taken whole from every
start line, while a write waited on the displayed lines, in both halves
where the block crosses, and between refreshes of High Work RAM.

A second test, `relaxed_whole_word_units_beside_other_activity_equal_the_single_beats`,
sets other activity beside the block and compares the serialized arbiter,
both on-chip units, the SCU, the raster and all of VRAM after every slice,
and the video chips whole after the block: the picture showing the words
as they arrive, composed dot by dot and line by line; a renderer following
through the transport, to rising, falling and fixed addresses, its VRAM
compared with the board's; a user break on the block's read, alone and
watching the external bus; an SCU DMA into VRAM; a scheduled read of the
other SH-2 and a scheduled store of the DMAC's own; the bus locked; and
accesses of the DMAC's CPU in relaxed playback with the DMAC stopped and
resumed. It requires that units were taken whole in every case but the
watched bus, and that each activity stood beside the unfinished block.

An independent review switched 26 changes of `word_units` in one at a
time. The first test fails 12 of them, among them a unit one clock longer,
a tie with the device edge taken instead of left, the wait asked without
the BSC's waits or from another raster position, the access not extended
by the wait, the first half's timings for both halves, and no claim of the
bus. Ten more passed it and fail the second: no report of the read to the
user break, no flush before the first write, no update for the renderer or
one unbroken range, and the entry taken beside an SCU DMA, a pending
scheduled access, a lock, a watched bus, the CPU's own bus time, or an
internal or buffered access. Four change nothing that any sweep of the
review could tell and are kept as the conservative choice: leaving
`dmac_yield` as found, taking the block's last unit whole, taking units
with the other channel enabled, and taking them through a mirror of the
addresses.

The review also found a difference that is not this change's (the same
with the entry for word units disabled, and with 16-byte units): beside a
block, a scheduled access of the other SH-2 is granted a clock or more
later on the span path than with single beats. It is recorded as #493.

Measured as above, `main` at 04e20db against the branch, each pair run at
the same time; the machine was busier than for the tables above, so only
the pairs compare. The recorded fields are identical on all seven routes
over their windows (two pairs), and from the first field over 1,200 fields
of five boots and 4,300 fields of Code R.

| Fields with 30,000 word units or more | `main` | Branch |
| --- | --- | --- |
| Virtua Fighter 2, the boot (6 fields) | 18.3 ms | 6.4 ms |
| Fighting Vipers, the boot (6) | 18.2 ms | 6.5 ms |
| Shining Force III, the boot (6) | 18.8 ms | 6.0 ms |
| Sound Novel Machi, the boot (7) | 14.9 ms | 5.0 ms |
| Code R, the boot and the fills after it (41) | 20.2 ms | 6.6 ms |

With one pair alone on the machine, Code R's seven fill fields of the boot
take 3.7 to 4.1 ms instead of 11.3 to 11.8, where the fields before them
take 3.4; over fields 600–1800 the 99th percentile of a field's board time
is 10.1 ms instead of 14.6 and the mean 2.12 instead of 2.24. In the
windows of play nothing changes: −2.8 to +3.0 % with no direction, two
pairs of seven titles.

On the Pixel 7a the three runs of fill fields leave the list of late
fields ([the native player's record](native-player.md#on-a-phone)): 13 to
14 fields of 1,200 start more than 25 ms after the one before instead of
30 to 32, and the longest gap is 42 to 46 ms instead of 58 to 61. The rest
is the BIOS running from its ROM during the disc check, 250,000 to 300,000
instructions a field. Lean playback fetched each of them through the
general decoder, which tries every device's range before the ROM: 44 % of
the board in those fields. Read from the ROM directly (#491), the fields
0–1100 of the seven boots take 2.30 to 2.76 ms of board time on average
instead of 2.96 to 3.41, and the fields of Code R's disc check (860–1030)
5.4 ms at the 90th percentile instead of 9.3, with identical recorded
fields from the first to the last of every route.

Not measured: the browser player (the Wasm build runs the same code), and
longword units, with which Shining Force III fills VRAM (295,000 units on
its route) and which still go beat by beat.


## Left

In order of the time they would return, from the beat counts above:

1. An SCU indirect transfer taken whole. Virtua Fighter 2 makes 458 a field
   of 30 bytes each; the shortcut for whole longwords (#444) covers the
   middle, and the table fetch, the first and last longword and the two-byte
   tail go beat by beat: about 5,500 beats, an estimated 8 to 10 % of the
   board there and 3 % in Shining Force III.
2. Longword units from the CD block's data port (Chaos Seed, Fighting
   Vipers): about 3,200 beats a field in Chaos Seed, an estimated 6 %.
3. Refresh on an idle bus: 2,100 to 2,200 beats a field everywhere.

Each needs the exact scheduler's timing reproduced for the whole run of
beats and a test against the single beats, as the shortcuts before it.

The SH-2s are half of the board everywhere. An earlier rebuild of the
interpreter (2026-12-17, not committed) gained 10 % natively and lost in
Wasm, so that is a different piece of work from this one.
