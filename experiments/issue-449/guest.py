"""MIT Prism Courier variant. Alternate single/double density and scroll."""
import runpy

emit = runpy.run_path("experiments/issue-445/size.py")["emit"]
emit("parity", """    mov r14,r0
    mov #15,r1
    and r1,r0
    mov r0,r2
    load 0x05f80000,r1
    tst #8,r0
    bt weave449
    load 0x8080,r0
    bra mode449
    nop
weave449:
    load 0x80c0,r0
mode449:
    mov.w r0,@r1
    load 0x05f80070,r1
    mov r2,r0
    shll r0
    mov.w r0,@r1
    add #4,r1
    mov.w r2,@r1
    load 0x05e10800,r1
    mov.w r14,@r1
""")
