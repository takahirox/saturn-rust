"""Build an original Prism Courier stress variant under target, MIT as upstream."""
from pathlib import Path
import runpy

root = Path("homebrew/prism-courier")
build = runpy.run_path(str(root / "build.py"))
out = Path("target/409")
out.mkdir(parents=True, exist_ok=True)
game = (root / "game.s").read_text()
# Transparent stripe every sixteen dots. A moving VRAM word invalidates
# retained lines. Blend both screens, clipping NBG0 inside window zero.
game = game.replace("    load 0x101,r0", "    load 1,r0").replace(
    "    load 0x8821,r5", "    load 0x7ff8,r5"
).replace("    mov #32,r0\n    mov.w r0,@r1\n    load 0x05f800f0", """    load 0x220,r0
    mov.w r0,@r1
    load 0x05f800c0,r1
    load 0x00a00020,r0
    mov.l r0,@r1
    add #4,r1
    load 0x017000b0,r0
    mov.l r0,@r1
    load 0x05f800d0,r1
    mov #2,r0
    mov.w r0,@r1
    load 0x05f800ec,r1
    mov #65,r0
    mov.w r0,@r1
    load 0x05f80100,r1
    mov #11,r0
    mov.w r0,@r1
    add #8,r1
    mov #14,r0
    mov.w r0,@r1
    load 0x05f800f0""").replace("    load 0x20100075,r1\n    mov #64,r0", """    load 0x05e00000,r1
    mov.w @r1,r0
    add #1,r0
    mov.w r0,@r1
    load 0x20100075,r1
    mov #64,r0""")
assert "0x05f800c0" in game and "mov.w @r1,r0\n    add #1,r0" in game
(out / "game.s").write_text(game)
for name in ["LICENSE", "draw-end.s"]:
    (out / name).write_bytes((root / name).read_bytes())
build["build"].__globals__["HERE"] = out
(out / "stress.iso").write_bytes(build["build"]())

# Alternate double density and progressive output every two fields.
# On progressive fields NBG0 ties and then beats the sprite priority.
mixed = game.replace("    load 0x20100075,r1\n    mov #64,r0", """    mov #3,r1
    and r1,r0
    load 0x05f800f8,r1
    mov.w r0,@r1
    tst #2,r0
    bt doubled
    load 0x8000,r0
    bra set_mode
    nop
doubled:
    load 0x80c0,r0
set_mode:
    load 0x05f80000,r1
    mov.w r0,@r1
    load 0x20100075,r1
    mov #64,r0""").replace("    mov #65,r0", "    load 0x141,r0")
(out / "game.s").write_text(mixed)
(out / "mixed.iso").write_bytes(build["build"]())
