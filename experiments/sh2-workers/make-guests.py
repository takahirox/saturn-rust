#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Build original MIT single/dual SH-2 performance guests with optional audio/video."""
import argparse
import runpy
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCENE = runpy.run_path(str(ROOT / 'examples/build-runtime-scene.py'))

START = """
load 0x06002000,r8
mov.l @r8,r0
tst #255,r0
bf.l slave_start
mov #1,r0
mov.l r0,@r8
load 0xfffffe92,r1
mov.b r0,@r1
"""
ENABLE_SLAVE = """
load 0x20100063,r1
mov #1,r0
mov.b r0,@r1
load 0x2010001f,r1
mov #2,r0
mov.b r0,@r1
"""
SLAVE = """
slave_start:
load 0x060fe000,r15
load 0xfffffe92,r1
mov #1,r0
mov.b r0,@r1
"""

def compute(name):
    return f"""
mov #-7,r2
mov #13,r3
div0s r2,r3
{name}:
""" + 'rotcl r3\ndiv1 r2,r3\n' * 16 + f"""
add #1,r12
bra {name}
nop
"""

def build(dual, mixed):
    if mixed:
        source, _, rom = SCENE['build'](normal=True, sound_busy=True)
        setup = source.split('normal_park:', 1)[0]
    else:
        rom = bytearray(524288)
        struct.pack_into('>II', rom, 0, 0x200, 0x060ff000)
        setup = ''
    source = START + setup + (ENABLE_SLAVE if dual else '') + compute('master_compute')
    source += SLAVE + compute('slave_compute')
    code = SCENE['assembler'].assemble(source, base=0x200)
    assert len(code) + 0x200 < 0x2000
    rom[0x200:0x2000] = bytes(0x1e00)
    rom[0x200:0x200 + len(code)] = code
    return rom

if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    for mixed in (False, True):
        for dual in (False, True):
            name = ('mixed' if mixed else 'cpu') + ('-dual' if dual else '-single')
            (args.directory / f'{name}.bin').write_bytes(build(dual, mixed))
    for fixture in ('dual-sh2', 'dual-poll', 'slave-raster', 'sh7604'):
        (args.directory / f'{fixture}.bin').write_bytes(
            SCENE['read_hex'](ROOT / f'tests/fixtures/{fixture}.hex'))
