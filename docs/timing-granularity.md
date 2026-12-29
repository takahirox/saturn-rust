# Which timing has to be fine (#485)

The owner asked (2026-12-29) what this emulator has to reproduce finely and
what it does not, from other emulators, from the hardware's documents and
from what titles do, and for any speed that follows to be adopted. This is
the record: what was read, where relaxed playback spends its time, what was
tried, what was kept and what is left.

It is about relaxed playback with the lean SH-2 tier, the browser player's
default. The exact scheduler is not changed by anything here.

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

One beat costs about 120 ns on the machine used (from the first change
below: 3,950 beats a field fewer, 0.47 ms less).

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

The unit is now also held if it ends inside the blanking interval the span
began in (`Raster::vram_unwaited` over the span and the unit). A raster edge
inside vertical blanking does not end the interval, and no CPU runs while
the bus is held, so no register that decides the timings can change.

Against `main` at 45d00fe, this change alone, two pairs:

| Title | Pair 1 | Pair 2 | Recorded fields |
| --- | --- | --- | --- |
| Virtua Fighter 2, fight | 7.00 → 6.54 (−6.7 %) | 7.02 → 6.53 (−7.0 %) | identical |
| Fighting Vipers | 9.82 → 9.10 (−7.4 %) | 9.79 → 9.11 (−6.9 %) | identical |
| Panzer Dragoon | 2.88 → 2.93 | 2.90 → 2.92 | identical |
| Shining Force III | 6.13 → 6.07 | 6.12 → 6.07 | identical |
| Chaos Seed | 6.06 → 6.06 | 6.06 → 6.06 | identical |
| Code R | 2.95 → 2.93 | 2.93 → 2.91 | identical |
| Machi | 2.15 → 2.15 | 2.15 → 2.16 | four fields differ, see below |

Only the two fighters upload this way in the measured scenes. In Machi a
page upload moved by a few instructions: in four consecutive fields the
SH-2s retired different numbers of instructions (68 more of 116.7 million
for the master over the window, 159 more of 15.1 million for the slave) and
the combined hash differed in one of them; every picture was equal, and
from the fifth field on everything recorded was equal again. A held unit
is complete up to one unit before the single beats would have completed
it, which is what the first shortcut of this kind already accepted (#374).

In a later run with eight more processes and a browser bench beside it the
gain in Fighting Vipers was 3 % (8.45 → 8.20, 8.46 → 8.19) and in Virtua
Fighter 2 6.6 %; in a third, Fighting Vipers alone, 6.3 % (6.35 → 5.95,
6.36 → 5.96).

The test that pinned the old rule
(`lean_whole_units_leave_a_displayed_bank_to_its_access_timings`) compared
every step with the single beats and so forbade any hold on a displayed
bank. It is now `lean_whole_units_hold_a_displayed_bank_only_inside_blanking`:
while a unit is held the remainder must lie in blanking and the single
beats must be inside that unit; at every other step the two machines are
equal as before; the block starts on a displayed line, so both cases occur.
Holding a unit outside blanking fails it.

### Kept: the access timings of a VRAM half, kept until a register is written

`Vdp2::cpu_access_slots` walks the cycle patterns of the addressed half of
VRAM. Relaxed playback asked it for every CPU write to VRAM, before knowing
whether the raster is in blanking. Chaos Seed, which fills VRAM by CPU
writes, spent 3.7 % of the board's time there. The answer depends on the
registers alone and now lives in the existing access cache, which every
register write clears.

Both changes against `main`, two pairs, and the first change alone from
the table above for comparison:

| Title | Pair 1 | Pair 2 | First change alone |
| --- | --- | --- | --- |
| Chaos Seed | 9.36 → 9.03 (−3.5 %) | 9.39 → 8.98 (−4.4 %) | 0.0 % |
| Virtua Fighter 2, fight | 10.83 → 10.12 (−6.6 %) | 10.87 → 10.15 (−6.6 %) | −6.7 %, −7.0 % |
| Panzer Dragoon | 3.67 → 3.71 | 3.65 → 3.68 | |
| Shining Force III | 5.38 → 5.41 | 5.40 → 5.40 | |
| Code R | 2.47 → 2.48 | 2.46 → 2.46 | |
| Machi | 1.59 → 1.59 | 1.60 → 1.59 | |

The recorded fields are as with the first change alone: identical in six
titles, the same four fields in Machi. Only Chaos Seed gains. Fighting
Vipers with the first change and with both, side by side: 5.95 and 5.96
against 5.96 and 5.96.

### In the browser

The browser player from `main` and from this branch, at the same time on
the same route in Chrome (headless, the picture through the adapter, clock
synchronisation off so that the routes reach their scenes), four windows of
ten seconds, once. The Playback Worker's busy share of its time:

| Title | `main` | Both changes |
| --- | --- | --- |
| Virtua Fighter 2, fight | 59.7 % | 54.9 % |
| Fighting Vipers | 83.9 % | 80.7 % |
| Chaos Seed | 60.8 % | 59.7 % |
| Machi | 12.9 % | 12.9 % |

The master SH-2 retired the same instructions a field in both. The machine
was loaded by the native runs beside it, so the shares are high and a pair
is all they compare; Fighting Vipers ran at 57.9 fields a second on `main`
and 59.5 on the branch.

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
