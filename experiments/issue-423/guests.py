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
