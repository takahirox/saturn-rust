# SPDX-License-Identifier: MIT
"""Build #412 and original warm, byte-sharing workloads."""
import runpy
import sys
from pathlib import Path

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
old = runpy.run_path('experiments/issue-412/guests.py')
g = old['g']
for name, address, store, read in [
    ('equal', '0x06002020', 'mov.l r2,@r8', 'mov.l @r8,r4'),
    ('restore', '0x06002020', 'mov.l r3,@r8\nmov.l r2,@r8', 'mov.l @r8,r4'),
    ('disjoint', '0x06002028', 'mov.l r3,@r8', 'mov.l @r8,r4'),
    # Master writes byte 3 through the uncached alias. Slave overwrites
    # byte 0 and consumes both its private byte and the exposed suffix.
    ('partial', '0x26002023', 'mov.b r2,@r8', 'mov.b r3,@r8\nmov.l @r8,r4'),
]:
    master = f'load {address},r8\nmov #0,r2\nmov #7,r3\nsend:\n'
    master += (store + '\nadd #1,r12\n') * 18 + 'bra send\nnop\n'
    slave = 'load 0x06002020,r8\nmov.l @r8,r4\nmov #13,r3\nreceive:\n'
    slave += (read + '\nadd #1,r12\n') * 18 + 'bra receive\nnop\n'
    old['write_guest'](name, master, slave)
    if name == 'equal':
        scene = g['SCENE']
        source, _, rom = scene['build'](normal=True, sound_busy=True)
        setup = source.split('normal_park:', 1)[0]
        code = scene['assembler'].assemble(
            g['START'] + setup + g['ENABLE_SLAVE'] + master + g['SLAVE'] + slave,
            base=0x200)
        assert len(code) < 0x1e00
        rom[512:0x2000] = code.ljust(0x1e00, b'\0')
        (out / 'mixed-equal.bin').write_bytes(rom)

# Keep both CPUs live across the warm-up. Each DMA copies a new sequence
# number. Count only transfers confirmed by reading the uncached destination.
dma = """
load 0x26005000,r8
load 0x26006000,r9
transfer:
add #1,r10
mov.l r10,@r8
"""
for offset, value in [(0, 0x06005000), (4, 0x06006000), (8, 4),
                      (12, 0x102), (20, 7), (16, 0x101)]:
    dma += f'load {0x25fe0000 + offset:#x},r1\nload {value:#x},r2\nmov.l r2,@r1\n'
dma += """
confirm:
mov.l @r9,r0
cmp/eq r10,r0
bf confirm
add #1,r11
mov #48,r4
pace:
""" + 'add #1,r12\n' * 40 + 'dt r4\nbf pace\nbra transfer\nnop\n'

# Keep the backward branch outside the short poll cutoff. A CCR purge
# periodically makes the slave refill the instruction loop in timed mode.
purge = """
load 0xfffffe92,r8
mov #17,r9
repeat:
mov #96,r4
work:
""" + 'add #1,r12\n' * 40 + """
dt r4
bf work
mov.b r9,@r8
add #1,r10
bra repeat
nop
"""
old['write_guest']('purge', g['compute']('master_compute'), purge)
old['write_guest']('boundaries', dma, 'mov #0,r0\nldc r0,sr\n' + purge)
# Slave HBlank and VBlank autovectors share a handler. RTE restores
# the interrupted mask so subsequent blanking levels remain observable.
path = out / 'boundaries.bin'
rom = bytearray(path.read_bytes())
for vector in (65, 67):
    rom[vector*4:vector*4+4] = (0x1000).to_bytes(4, 'big')
handler = g['SCENE']['assembler'].assemble('add #1,r11\nrte\nnop\n', base=0x1000)
rom[0x1000:0x1000+len(handler)] = handler
path.write_bytes(rom)
