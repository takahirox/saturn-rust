# SPDX-License-Identifier: MIT
"""Run after make-guests.py. Includes the unmodified #412 pairs."""
import runpy

archive = runpy.run_path('experiments/issue-412/guests.py')
g = archive['g']


def pair(name, probes, address, cached, work=''):
    def side(label, branch, value, flag):
        code = archive['poll'](label, branch, value)
        prefix, loop = code.split(label + ':\n', 1)
        body, exit_path = loop.split('bra ' + label, 1)
        probe = body[:len(body) // 10]
        assert probe * 10 == body
        if cached:
            prefix = prefix.replace('mov #0,r0', 'mov #1,r0')
        return (prefix.replace('0x06002020', flag) + label + ':\n' + probe * probes
                + 'bra ' + label + exit_path.replace('add #1,r12', work + 'add #1,r12'))
    archive['write_guest'](name, side('ping', 'bt', 1, '0x06002020'),
                           side('pong', 'bf', 0, address))


pair('short', 2, '0x06002020', False)
pair('alias', 9, '0x26002020', False)
pair('cached', 11, '0x06002020', True)
pair('work', 10, '0x06002020', False, 'add r12,r10\n' * 8)

# A V-blank interrupt wakes a bounded single-CPU wait. R11 counts
# timeouts, R12 counts observed interrupts, R9 counts handler entries.
assembler = g['SCENE']['assembler']
source = """
load 0x26002020,r8
mov #0,r9
mov #0,r11
mov #0,r12
load 0x25fe00a0,r1
load 0xbffe,r0
mov.l r0,@r1
load 0xfffffee0,r1
mov #1,r0
mov.w r0,@r1
mov #0,r0
ldc r0,sr
again:
load 1001,r3
wait:
""" + "mov.l @r8,r0\ntst #1,r0\nbf observed\n" * 11 + """
dt r3
bf wait
add #1,r11
bra again
nop
observed:
add #1,r12
mov #0,r0
mov.l r0,@r8
bra again
nop
"""
rom = bytearray(524288)
rom[:8] = bytes.fromhex('00000200 060ff000')
rom[256:260] = bytes.fromhex('00000700')
for base, asm in [(0x200, source),
                  (0x700, 'add #1,r9\nmov #1,r7\nmov.l r7,@r8\nrte\nnop\n')]:
    code = assembler.assemble(asm, base=base)
    rom[base:base+len(code)] = code
(archive['out'] / 'timeout.bin').write_bytes(rom)
