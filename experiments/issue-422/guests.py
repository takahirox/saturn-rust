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

# SCU level 0 copies a fresh longword between two lanes of the tracked
# page. Master R11 advances only after the uncached destination matches.
dma = '''
load 0x25f80000,r1
load 0x8000,r0
mov.w r0,@r1
load 0x25fe0000,r1
load 0x06002080,r0
mov.l r0,@r1
add #4,r1
add #4,r0
mov.l r0,@r1
add #4,r1
mov #4,r0
mov.l r0,@r1
add #4,r1
load 0x102,r0
mov.l r0,@r1
add #8,r1
mov #7,r0
mov.l r0,@r1
load 0x25fe0010,r1
load 0x101,r2
load 0x26002080,r8
load 0x26002084,r9
mov #0,r10
mov #0,r11
mov #0,r12
transfer:
add #1,r10
mov.l r10,@r8
mov.l r2,@r1
verify:
mov.l @r9,r0
cmp/eq r10,r0
bf verify
add #1,r11
mov #96,r3
work:
''' + 'add #1,r12\n' * 40 + '''
dt r3
bf work
bra transfer
nop
'''

# Mask HBlank, leave VBlank enabled. Count vector 0x43 entries in R11
# and wait out the live level before returning to the versioned RMW loop.
# Keep both back edges beyond the 64-byte short-loop detector. A tight
# TVSTAT poll prevented further speculative commits after the first IRQ.
irq = '''
load 0xfffffee0,r1
mov #0,r0
mov.w r0,@r1
ldc r0,vbr
load 0x25f80004,r6
load 0x06002040,r8
mov #0,r11
mov #0,r12
mov #32,r0
ldc r0,sr
nop
update:
''' + 'mov.l @r8,r4\nadd #1,r4\nmov.l r4,@r8\nadd #1,r12\n' * 10 + '''
bra update
nop
'''
handler = '''
add #1,r11
blank:
''' + 'add #1,r5\n' * 40 + '''
mov.w @r6,r0
tst #8,r0
bf blank
rte
nop
'''
write('dma-irq', dma, irq)
path = fixture['out'] / 'dma-irq.bin'
rom = bytearray(path.read_bytes())
assert not any(rom[0x1000:])
rom[0x10c:0x110] = (0x1000).to_bytes(4, 'big')
code = g['SCENE']['assembler'].assemble(handler, base=0x1000)
rom[0x1000:0x1000 + len(code)] = code
path.write_bytes(rom)
