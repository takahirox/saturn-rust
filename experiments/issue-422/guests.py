# SPDX-License-Identifier: MIT
"""Additional original dual SH-2 loops for the #412 guest generator."""
import runpy

fixture = runpy.run_path('experiments/issue-412/guests.py')
write = fixture['write_guest']


def loop(label, setup, body):
    return setup + label + ':\n' + body + 'bra ' + label + '\nnop\n'


master = loop('master', 'load 0x06002044,r8\n',
              'add #1,r12\nmov.l r12,@r8\n' * 20)
# Read the previous version before overwriting. Address r9 selects byte
# one via P1, r10 the low half via a high WRAM mirror. Read back through P0.
slave = loop('slave', 'load 0x06002040,r8\nload 0x26002041,r9\nload 0x06102042,r10\n',
             '''mov.l @r8,r4
add #1,r12
mov.l r12,@r8
mov.b r12,@r9
mov.w r4,@r10
mov.l @r8,r5
add r5,r12
''' * 6)
write('overlap', master, slave)
write('disjoint', master, loop('read', 'load 0x06002040,r8\n',
                               'mov.l @r8,r4\nadd #1,r12\n' * 20))
# Occasionally change the same bytes between predictions.
write('sparse', loop('send', 'load 0x26002040,r8\n',
                     'mov.l r12,@r8\n' + 'add #1,r12\n' * 350), slave)

# Put the same overlapping WRAM loop under actual video and sound load.
g = fixture['g']
rom = g['build'](True, True)
scene, _, _ = g['SCENE']['build'](normal=True, sound_busy=True)
code = g['SCENE']['assembler'].assemble(
    g['START'] + scene.split('normal_park:', 1)[0] + g['ENABLE_SLAVE']
    + master + g['SLAVE'] + slave, base=0x200)
assert len(code) < 0x1e00
rom[512:0x2000] = code.ljust(0x1e00, b'\0')
(fixture['out'] / 'mixed-overlap.bin').write_bytes(rom)
