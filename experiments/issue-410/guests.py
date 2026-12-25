# SPDX-License-Identifier: MIT
"""Build the performance guests and the existing hardware controls."""
from pathlib import Path
import runpy
import struct

root = Path(__file__).resolve().parents[2]
base = runpy.run_path(str(root / 'experiments/sh2-workers/make-guests.py'))
scene = base['SCENE']
out = root / 'target/guests'
out.mkdir(parents=True, exist_ok=True)
(out / 'local.bin').write_bytes(base['build'](False, False))
(out / 'mixed.bin').write_bytes(base['build'](True, True))


def loop(name, padding=0):
    align = "nop\n" * padding
    return f"""
load 0x26008000,r8
{align}{name}:
mov.l @r8,r2
add #1,r2
add #1,r3
add r2,r3
mov.l r2,@r8
bra {name}
nop
"""


def write(address, value):
    return f'load {address:#x},r1\nload {value:#x},r0\nmov.l r0,@r1\n'


for name in ('shared', 'dma'):
    rom = bytearray(524288)
    struct.pack_into('>IIII', rom, 0, 0x200, 0x060ff000, 0x200, 0x060fe000)
    source = base['START']
    if name == 'dma':
        # Fixed addresses, longword auto-request cycle steal. TCR=0 means 2^24.
        for offset, value in [(0, 0x06008000), (4, 0x06009000), (8, 0),
                              (12, 0xa01), (0x30, 1)]:
            source += write(0xffffff80 + offset, value)
    else:
        source += base['ENABLE_SLAVE']
    source += loop('master', 4 if name == 'dma' else 0) + base['SLAVE'] + loop('slave')
    code = scene['assembler'].assemble(source, base=0x200)
    rom[0x200:0x200 + len(code)] = code
    (out / f'{name}.bin').write_bytes(rom)

for name in ('dmac-bus', 'cache', 'sh7604', 'dual-sh2'):
    (out / f'{name}.bin').write_bytes(scene['read_hex'](root / f'tests/fixtures/{name}.hex'))

# A resident scalar loop the production compiler can link end to end.
rom = bytearray(524288)
struct.pack_into('>II', rom, 0, 0x200, 0x060ff000)
source = ('load 0xfffffe92,r1\nmov #1,r0\nmov.b r0,@r1\nlinked:\n'
          + 'add #1,r2\nadd r2,r3\n' * 24 + 'bra linked\nnop\n')
code = scene['assembler'].assemble(source, base=0x200)
rom[0x200:0x200 + len(code)] = code
(out / 'linked.bin').write_bytes(rom)
