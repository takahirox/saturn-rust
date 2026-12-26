"""MIT Prism Courier with 256-color NBG0, scrolling and live palette writes."""
import runpy

emit = runpy.run_path("experiments/issue-420/guest.py")["emit"]
emit("byte", """    load 0x05f80028,r1
    mov #18,r0
    mov.w r0,@r1
    load 0x05f80070,r1
    mov r14,r0
    mov #63,r2
    and r2,r0
    shll r0
    mov.w r0,@r1
    load 0x05f00110,r1
    mov.w r14,@r1
    load 0x05f00042,r1
    mov.w r14,@r1
    load 0x05e04000,r1
    mov.w r14,@r1
""")
