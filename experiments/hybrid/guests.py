#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Generate only original guest ROMs, including alternating dependency density."""
from pathlib import Path
import runpy
import sys

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
old = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'sh2-workers/make-guests.py'))
scene = old['SCENE']
for name in ('dual-sh2', 'dual-poll', 'slave-raster', 'cache', 'dmac-bus'):
    (out / f'{name}.bin').write_bytes(scene['read_hex'](scene['FIXTURES'] / (name + '.hex')))
for mixed in (True, False):
    for dual in (True, False):
        name = ('mixed' if mixed else 'cpu') + ('-dual' if dual else '-single')
        (out / f'{name}.bin').write_bytes(old['build'](dual, mixed))

# A stream of changing, cache-through longwords. Alternate several slices
# of independent ALU work with repeated dependent loads and back again.
producer = """
load 0x26002040,r4
publish:
add #1,r5
mov.l r5,@r4
bra publish
nop
"""
consumer = """
load 0x26002040,r4
mov #-7,r2
mov #13,r3
phase:
load 2048,r9
private:
""" + 'rotcl r3\ndiv1 r2,r3\n' * 16 + """
dt r9
bf private
load 8192,r9
shared:
mov.l @r4,r5
xor r5,r3
rotcl r3
div1 r2,r3
dt r9
bf shared
bra phase
nop
"""
for name, code in [('phases', consumer), ('conflict', consumer.split('phase:')[0] + """
shared:
mov.l @r4,r5
xor r5,r3
rotcl r3
div1 r2,r3
bra shared
nop
""")]:
    rom = old['build'](False, False)
    source = old['START'] + old['ENABLE_SLAVE'] + producer + old['SLAVE'] + code
    body = scene['assembler'].assemble(source, base=0x200)
    assert len(body) < 0x1e00
    rom[0x200:0x2000] = body.ljust(0x1e00, b'\0')
    (out / f'{name}.bin').write_bytes(rom)

# Like the linked-code regression in scripts/sh2-regions.test.mjs, exercise
# adjacent stores and a dependent load, then keep the loop cache resident.
resident = """
load 0x06020000,r1
mov #0,r0
resident:
add #1,r0
mov r0,r2
mov.l r0,@r1
mov.l r2,@r1
mov.l @r1,r3
add r3,r5
""" + 'add #1,r5\n' * 40 + 'bra resident\nadd #1,r4\n'
source = old['START'] + old['ENABLE_SLAVE'] + resident + old['SLAVE'] + old['compute']('slave_loop')
rom = old['build'](False, False)
body = scene['assembler'].assemble(source, base=0x200)
assert len(body) < 0x1e00
rom[0x200:0x2000] = body.ljust(0x1e00, b'\0')
(out / 'resident.bin').write_bytes(rom)
