"""Additional MIT Prism Courier variants using the #409 guest builder."""
import runpy

env = runpy.run_path("experiments/issue-409/guest.py")
out = env["out"]
source = (env["root"] / "game.s").read_text()
marker = "    load 0x20100075,r1\n    mov #64,r0"


def emit(name, body):
    assert source.count(marker) == 1
    (out / "game.s").write_text(source.replace(marker, body + marker))
    (out / (name + ".iso")).write_bytes(env["build"]["build"]())


# Horizontal sprite movement every field. Maintain the same guest audio,
# draw commands, polling loop and video timings, without host input races.
emit("sparse", """    mov r14,r0
    mov #31,r1
    and r1,r0
    add #24,r0
    mov r0,r8
""")

# A sequence of held frames, source changes, a blend/window change, then
# scrolling (software only) and a return to the original progressive mode.
emit("cycle", """    mov r14,r0
    mov #15,r1
    and r1,r0
    mov r0,r2
    tst #2,r0
    bt hold
    load 0x05e10800,r1
    mov.w r14,@r1
    load 0x05f00002,r1
    mov.w r14,@r1
    add #24,r0
    mov r0,r8
hold:
    mov r2,r0
    mov #4,r1
    and r1,r0
    load 0x05f80070,r1
    mov.w r0,@r1
    mov r2,r0
    mov #8,r1
    and r1,r0
    shll r0
    load 0x05f80108,r1
    mov.w r0,@r1
    load 0x05f800ec,r1
    mov #1,r0
    mov.w r0,@r1
    load 0x05f800c0,r1
    load 0x00300020,r0
    mov.l r0,@r1
    add #4,r1
    load 0x012000b0,r0
    mov.l r0,@r1
    load 0x05f800d0,r1
    mov r2,r0
    mov #2,r1
    and r1,r0
    load 0x05f800d0,r1
    mov.w r0,@r1
""")
