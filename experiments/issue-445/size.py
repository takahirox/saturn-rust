"""Extra Prism Courier transitions. Alternate dot clock, density and line count."""
import runpy

emit = runpy.run_path("experiments/issue-420/guest.py")["emit"]
emit("size", """    mov r14,r0
    mov #7,r1
    and r1,r0
    mov r0,r2
    load 0x05f80000,r1
    tst #4,r0
    bt progressive445
    load 0x80c0,r0
    bra mode445
    nop
progressive445:
    tst #2,r0
    bt plain445
    load 0x8011,r0
    bra mode445
    nop
plain445:
    load 0x8000,r0
mode445:
    mov.w r0,@r1
    load 0x05f00002,r1
    mov.w r14,@r1
""")
