# SPDX-License-Identifier: MIT
"""Generate the #412 controls and original byte dependency probes."""
import runpy

write_guest = runpy.run_path("experiments/issue-412/guests.py")["write_guest"]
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
