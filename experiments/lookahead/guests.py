"""MIT. Extend the original paired DMAC test with a continuous handshake."""
from pathlib import Path
import sys
import runpy

fixtures = Path("tests/fixtures").resolve()
sys.path.insert(0, str(fixtures))
import build_dmac_bus as dma

out = Path(sys.argv[1])
read = runpy.run_path("experiments/sh2-workers/make-guests.py")["SCENE"]["read_hex"]
rom = read(fixtures / "dmac-bus.hex")
(out / "dmac-bus.bin").write_bytes(rom)
for cpu in (0, 1):
    base = 0x800 + cpu * 0x1000
    data = 0x2601A000 + cpu * 0x1000
    mailbox = 0x2601C000 + cpu * 0x100
    peer = 0x2601C100 - cpu * 0x100
    source = dma.program(data, mailbox).split("done:")[0]
    source += f"""
load {peer:#x},r9
mov #8,r10
again:
add #1,r10
"""
    # Issue an interrupting burst, wait for the IRQ counter, then the peer.
    for offset, value in [(0, data), (4, data + 0x200), (8, 64), (12, 0x5A15)]:
        source += dma.store(0xFFFFFF80 + offset, value)
    source += """
mine:
mov.l @r8,r0
cmp/eq r10,r0
bf mine
theirs:
mov.l @r9,r0
cmp/hs r10,r0
bf theirs
bra again
nop
"""
    code = dma.assembler.assemble(source, base=base)
    assert len(code) < 0x1000
    rom[base:base + len(code)] = code
(out / "handshake.bin").write_bytes(rom)
