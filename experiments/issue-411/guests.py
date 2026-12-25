# SPDX-License-Identifier: MIT
"""Build original ROMs only under target."""
from pathlib import Path
import runpy

out = Path("target/411")
out.mkdir(parents=True, exist_ok=True)
guests = runpy.run_path("experiments/sh2-workers/make-guests.py")
scene = guests["SCENE"]
(out / "cpu.bin").write_bytes(guests["build"](True, True))
(out / "av.bin").write_bytes(scene["build"](sound_busy=True)[2])
source, _, rom = scene["build"](normal=True, sound_busy=True)
# Recurring main-side Sound RAM reads. Each can create a same-slice hold.
source = source.split("normal_park:")[0] + """
load 0x25a00808,r4
load 0x26003000,r5
again:
load 6000,r6
wait:
dt r6
bf wait
mov.l @r4,r0
mov.l r0,@r5
bra again
nop
"""
code = scene["assembler"].assemble(source, base=0x200)
assert len(code) < 0x1e00
rom[0x200:0x200+len(code)] = code
(out / "poll.bin").write_bytes(rom)
for name in ["sh7604", "slave-raster", "dual-sh2", "scsp-dma", "video-writes"]:
    (out / (name + ".bin")).write_bytes(scene["read_hex"](Path("tests/fixtures", name + ".hex")))
