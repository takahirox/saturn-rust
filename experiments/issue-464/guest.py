"""MIT Prism Courier with 256 RGB888 colors and live CRAM and bitmap writes."""
import runpy

emit = runpy.run_path("experiments/issue-420/guest.py")["emit"]
emit("deep", """    load 0x05f8000e,r1
    load 0x00002000,r0
    mov.w r0,@r1
    load 0x05f80028,r1
    mov #18,r0
    mov.w r0,@r1
    load 0x05f80070,r1
    mov r14,r0
    mov #63,r2
    and r2,r0
    shll r0
    mov.w r0,@r1
    load 0x05f00004,r1
    load 0x0037ab65,r0
    mov.l r0,@r1
    load 0x05f003fc,r1
    mov.w r14,@r1
    load 0x05e04000,r1
    load 0x0000ffff,r0
    mov.w r0,@r1
    mov r14,r0
    mov #31,r1
    and r1,r0
    add #24,r0
    mov r0,r8
""")
