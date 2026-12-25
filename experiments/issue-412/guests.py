# SPDX-License-Identifier: MIT
"""Pairs of original long loops. Both processors access the same warm data page."""
import runpy
import sys
from pathlib import Path

g = runpy.run_path('experiments/sh2-workers/make-guests.py')
out = Path(sys.argv[1])


def write_guest(name, master, slave):
    code = g['SCENE']['assembler'].assemble(
        g['START'] + g['ENABLE_SLAVE'] + master + g['SLAVE'] + slave, base=0x200)
    rom = bytearray(524288)
    rom[:8] = bytes.fromhex('00000200 060ff000')
    rom[512:512+len(code)] = code
    (out / (name + '.bin')).write_bytes(rom)


def poll(label, branch, handoff):
    # Disable caching for peer visibility in timed mode. Unroll the spin so
    # the lean Worker can predict whole slices beyond the short-loop cutoff.
    probe = f'mov.l @r8,r0\nadd #1,r11\ntst #1,r0\n{branch} {label}_won\n'
    return (f'load 0xfffffe92,r1\nmov #0,r0\nmov.b r0,@r1\n'
            f'load 0x06002020,r8\nmov #0,r11\nmov #0,r12\n{label}:\n'
            + probe * 10 + f'bra {label}\nnop\n{label}_won:\n'
            f'add #1,r12\nmov #{handoff},r0\nmov.l r0,@r8\nbra {label}\nnop\n')


# Only the master can change 0 to 1, only the slave can change 1 to 0.
write_guest('shared-poll', poll('ping', 'bt', 1), poll('pong', 'bf', 0))

for name, master, slave in [
    ('producer', 'mov.l r12,@r8', 'mov.l @r8,r4'),
    ('consumer', 'mov.l @r8,r4', 'mov.l r12,@r8'),
    ('writers', 'mov.l r12,@r8', 'mov.l r12,@r8'),
    ('reads', 'mov.l @r8,r4', 'mov.l @r8,r4'),
]:
    def loop(label, op):
        return ('load 0x06002000,r8\nmov.l @r8,r4\n' + label + ':\n' +
                (op + '\nadd #1,r12\n') * 18 + 'bra ' + label + '\nnop\n')
    write_guest(name, loop('send', master), loop('receive', slave))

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
