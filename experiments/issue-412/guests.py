# SPDX-License-Identifier: MIT
"""Pairs of original long loops. Both processors access the same warm data page."""
import runpy
import sys
from pathlib import Path

g = runpy.run_path('experiments/sh2-workers/make-guests.py')
out = Path(sys.argv[1])
for name, master, slave in [
    ('producer', 'mov.l r12,@r8', 'mov.l @r8,r4'),
    ('consumer', 'mov.l @r8,r4', 'mov.l r12,@r8'),
    ('writers', 'mov.l r12,@r8', 'mov.l r12,@r8'),
    ('reads', 'mov.l @r8,r4', 'mov.l @r8,r4'),
]:
    def loop(label, op):
        return ('load 0x06002000,r8\nmov.l @r8,r4\n' + label + ':\n' +
                (op + '\nadd #1,r12\n') * 18 + 'bra ' + label + '\nnop\n')
    code = g['SCENE']['assembler'].assemble(
        g['START'] + g['ENABLE_SLAVE'] + loop('send', master)
        + g['SLAVE'] + loop('receive', slave), base=0x200)
    rom = bytearray(524288)
    rom[:8] = bytes.fromhex('00000200 060ff000')
    rom[512:512+len(code)] = code
    (out / (name + '.bin')).write_bytes(rom)

# Keep the master's resident region compilable past the lean handover.
rom = g['build'](True, True)
source, _, _ = g['SCENE']['build'](normal=True, sound_busy=True)
code = g['SCENE']['assembler'].assemble(
    g['START'] + source.split('normal_park:', 1)[0] + g['ENABLE_SLAVE']
    + 'resident:\n' + 'add #1,r12\n' * 40 + 'bra resident\nnop\n'
    + g['SLAVE'] + g['compute']('slave_compute'), base=0x200)
assert len(code) < 0x1e00
rom[512:0x2000] = code.ljust(0x1e00,b'\0')
(out / 'jit-dual.bin').write_bytes(rom)
