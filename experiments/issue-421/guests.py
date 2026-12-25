# SPDX-License-Identifier: MIT
"""Generate the #412 controls and original byte dependency probes."""
import runpy

controls = runpy.run_path("experiments/issue-412/guests.py")
write_guest = controls["write_guest"]
compute = controls["g"]["compute"]
base = 0x06002000


def loop(label, address, ops):
    # Warm the line before entering the long loop. Both CPUs increment a
    # changing store source even when the other side is completely independent.
    return (f"load 0x{address:08x},r8\nload 0x06002000,r9\n"
            f"mov.b @r8,r4\nmov.l @r9,r5\n{label}:\n" +
            (ops + "\nadd #1,r12\n") * 18 + f"bra {label}\nnop\n")


for name, address, store, slave in [
    ("line", base + 4, "mov.l", "mov.l @r9,r4"),
    ("apart", base + 256, "mov.l", "mov.l @r9,r4"),
    ("byte-raw", base + 3, "mov.b", "mov.l @r9,r4"),
    ("mirror", 0x27f02002, "mov.w", "mov.l @r9,r4"),
    ("partial", base + 2, "mov.w", "mov.w r12,@r9\nmov.l @r9,r4"),
    ("own", base, "mov.l", "mov.l r12,@r9\nmov.l @r9,r4"),
    ("split", base + 2, "mov.w", "mov.b r12,@r9\nmov.w @r9,r4"),
]:
    write_guest(name, loop("send", address, store + " r12,@r8"),
                loop("receive", base, slave))

# SCU level 0, direct software start, 64 bytes with both addresses
# incrementing. Change the first word each time. Count only transfers
# whose destination matches the new value through the uncached alias.
dma = """
load 0x25fe0000,r1
load 0x06003000,r0
mov.l r0,@r1
add #4,r1
load 0x06002040,r0
mov.l r0,@r1
add #4,r1
mov #64,r0
mov.l r0,@r1
add #4,r1
load 0x102,r0
mov.l r0,@r1
add #8,r1
mov #7,r0
mov.l r0,@r1
add #-4,r1
load 0x101,r2
load 0x26003000,r3
load 0x26002040,r4
mov #0,r11
transfer:
mov #96,r5
work:
""" + "add #1,r12\n" * 32 + """
dt r5
bf work
mov r11,r6
add #1,r6
mov.l r6,@r3
mov.l r2,@r1
check:
mov.l @r4,r0
cmp/eq r6,r0
bf check
add #1,r11
bra transfer
nop
"""
write_guest("dma", dma, loop("consume", base + 64, "mov.l @r8,r4"))

# Slave autovector 67 (level 6). Mask HBlank and wait for VBlank to
# deassert before RTE so each field produces one entry. Enable display
# on the master so TVSTAT reports the actual VBlank level.
display = """
load 0x25f80000,r1
load 0x8000,r0
mov.w r0,@r1
"""
interrupt = """
load 0x2600410c,r1
load vblank,r0
mov.l r0,@r1
load 0x26004000,r0
ldc r0,vbr
load 0x25f80004,r8
mov #0,r11
mov #32,r0
ldc r0,sr
nop
""" + compute("slave_work") + """
vblank:
add #1,r11
blank:
mov.w @r8,r0
tst #8,r0
bf blank
rte
nop
"""
write_guest("irq", display + compute("master_work"), interrupt)
