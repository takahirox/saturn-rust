"""MIT Hardware Lab derivative. Change RBG0 and its priority in blanking."""
import runpy
from pathlib import Path

lab = runpy.run_path("homebrew/hardware-lab/build.py")
original = lab["main_source"]()
start = original.index("restart_wait:")
loop = """mov #0,r6
load 0x25f80004,r1
active:
mov.w @r1,r0
tst #8,r0
bf active
blank:
mov.w @r1,r0
tst #8,r0
bt blank
add #1,r6
load 0x25e40000,r2
load 0x8000,r0
or r6,r0
mov.w r0,@r2
load 0x25f800fc,r2
mov r6,r0
mov #3,r3
and r3,r0
add #3,r0
mov.w r0,@r2
bra active
nop
"""
source = original[:start] + loop + original[original.index("command:\n", start):]
lab["build"].__globals__["main_source"] = lambda: source
media, _, _ = lab["build"]()
folder = Path("target/409/rotate")
folder.mkdir(exist_ok=True)
for name, data in media.items():
    (folder / name).write_bytes(data)
