"""MIT Prism Courier variant, 16-color NBG0 with 24-bit RGB entries."""
import runpy

emit = runpy.run_path("experiments/issue-420/guest.py")["emit"]
emit("wide", """    load 0x05f8000e,r1
    load 0x00002000,r0
    mov.w r0,@r1
    load 0x05f80028,r1
    mov #2,r0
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
    load 0x05f0003e,r1
    mov.w r14,@r1
    load 0x05e04000,r1
    mov.w r14,@r1
""")
