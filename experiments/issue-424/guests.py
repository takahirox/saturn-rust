# SPDX-License-Identifier: MIT
"""Extend the original #412 guests with deterministic producer streams."""
import runpy
import sys
from pathlib import Path

out = Path(sys.argv[1])
g = runpy.run_path("experiments/issue-412/guests.py")
for name in ("cache", "interrupt-entry", "dmac-bus"):
    (out / (name + ".bin")).write_bytes(
        g["g"]["SCENE"]["read_hex"](Path("tests/fixtures", name + ".hex")))

setup = """load 0x06002040,r8
mov.l @r8,r4
mov #4,r6
mov #7,r12
load 1664525,r7
"""
# One branch every 64 issue clocks in the resident scalar loop.
random = "mul.l r7,r12\nsts macl,r12\nadd #1,r12\nmov r12,r0\n"
for name, update in {
    "stable": "mov #5,r0\n",
    "stride": "add #1,r12\nmov r12,r0\n",
    "alternate": "add #1,r12\nmov r12,r0\nand r6,r0\n",
    "random": random,
    "dependent": random,
}.items():
    master = (setup + "produce:\n" + update + "mov.l r0,@r8\n"
              + "add #1,r10\n" * (60 - update.count("\n")) + "bra produce\nnop\n")
    consume = "mov.l @r8,r0\nadd r0,r11\n"
    if name == "dependent":
        # Use different high bits for branch and address selection.
        consume += """shlr16 r0
tst #1,r0
bt skip
add #3,r11
skip:
and r6,r0
add r8,r0
mov.l @r0,r5
add r5,r11
"""
    slave = (setup + "consume:\n" + "add #1,r10\n" * 38
             + consume + "bra consume\nnop\n")
    g["write_guest"](name, master, slave)

# Sustained DMA and VBlank probes from #421 (6a1097a, MIT). Use the
# original #412 generator directly, with no dependency on the #421 patch.
write_guest = g["write_guest"]
compute = g["g"]["compute"]

# SCU level 0, direct software start, 64 bytes with both addresses
# incrementing. Change the first word each time. Count only transfers
# whose destination matches the new value through the uncached alias.
dma = """
load 0x25fe0000,r1
load 0x06003000,r0
mov.l r0,@r1
add #4,r1
load 0x06002040,r0
mov.l r0,@r1
add #4,r1
mov #64,r0
mov.l r0,@r1
add #4,r1
load 0x102,r0
mov.l r0,@r1
add #8,r1
mov #7,r0
mov.l r0,@r1
add #-4,r1
load 0x101,r2
load 0x26003000,r3
load 0x26002040,r4
mov #0,r11
transfer:
mov #96,r5
work:
""" + "add #1,r12\n" * 32 + """
dt r5
bf work
mov r11,r6
add #1,r6
mov.l r6,@r3
mov.l r2,@r1
check:
mov.l @r4,r0
cmp/eq r6,r0
bf check
add #1,r11
bra transfer
nop
"""
dma_reader = ("load 0x06002040,r8\nload 0x06002000,r9\n"
              "mov.b @r8,r4\nmov.l @r9,r5\nconsume:\n"
              + "mov.l @r8,r4\nadd #1,r12\n" * 18 + "bra consume\nnop\n")
write_guest("dma", dma, dma_reader)

# Slave autovector 67 (level 6). Mask HBlank and wait for VBlank to
# deassert before RTE so each field produces one entry. Enable display
# on the master so TVSTAT reports the actual VBlank level.
display = """
load 0x25f80000,r1
load 0x8000,r0
mov.w r0,@r1
"""
interrupt = """
load 0x2600410c,r1
load vblank,r0
mov.l r0,@r1
load 0x26004000,r0
ldc r0,vbr
load 0x25f80004,r8
mov #0,r11
mov #32,r0
ldc r0,sr
nop
""" + compute("slave_work") + """
vblank:
add #1,r11
blank:
mov.w @r8,r0
tst #8,r0
bf blank
rte
nop
"""
write_guest("irq", display + compute("master_work"), interrupt)

# Replace MOV #0/1,R0 followed by RTS and NOP through P1. Calls through
# P0 must see the old opcode before purge and the new one after it.
# Either mismatch stops R11. Leave enough resident work
# between purges to commit complete slices in the cache-model tier.
refill = """
load 0x26003004,r1
mov #9,r0
mov.w r0,@r1
add #-4,r1
load 0x06003000,r2
load 0xe000000b,r3
load 0x10000,r4
load 0xfffffe92,r5
mov #17,r6
mov #1,r7
mov #0,r8
mov #0,r11
mov.l r3,@r1
jsr @r2
nop
replace:
xor r4,r3
mov.l r3,@r1
jsr @r2
mov #-1,r0
cmp/eq r8,r0
bf stale
xor r7,r8
mov.b r6,@r5
jsr @r2
mov #-1,r0
cmp/eq r8,r0
bf stale
add #1,r11
mov #96,r9
resident:
""" + "add #1,r12\n" * 32 + """
dt r9
bf resident
bra replace
nop
stale:
bra stale
nop
"""
write_guest("icache", compute("master_work"), refill)
