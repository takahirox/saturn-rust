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
