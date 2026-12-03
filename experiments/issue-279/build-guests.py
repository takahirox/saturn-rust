#!/usr/bin/env python3
"""Build original MIT-licensed issue #279 ROMs and a cache-enabled Prism Courier."""
import argparse
import importlib.util
from pathlib import Path
import struct

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]

def load(path):
    spec = importlib.util.spec_from_file_location(path.stem, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

prism = load(ROOT / "homebrew/prism-courier/build.py")
assemble = prism.assembler.assemble

def dense():
    rom = bytearray(524288)
    for line in (HERE / "dense-alu.hex").read_text().splitlines():
        if line and not line.startswith("#"):
            start, *words = line.split()
            offset = int(start, 16)
            encoded = bytes.fromhex("".join(words))
            rom[offset:offset + len(encoded)] = encoded
    return rom

def cache_guest():
    rom = bytearray(524288)
    struct.pack_into(">II", rom, 0, 0x20000200, 0x060FF000)
    struct.pack_into(">I", rom, 0x30, 0x20001900)  # UBC vector 12
    struct.pack_into(">I", rom, 0x80, 0x20001800)  # TRAPA #32
    for section in (HERE / "cache-visibility.s").read_text().split(".section ")[1:]:
        offset, source = section.split("\n", 1)
        offset = int(offset, 16)
        code = assemble(source, 0x20000000 | offset)
        rom[offset:offset + len(code)] = code
    return rom

def cached_prism():
    iso = bytearray(prism.build())
    base = 0x06004000
    source = (ROOT / "homebrew/prism-courier/game.s").read_text()
    # First 16 bytes set CCR.CE and preserve the original alignment.
    prefix = "load 0xfffffe92,r1\nmov #1,r0\nmov.b r0,@r1\n"
    code = assemble(prefix + source, base)
    assert len(assemble(prefix, base)) == 16
    assert len(code) < 0x2000
    # Replace only the executable entry in the existing original CD image.
    offset = 21 * 2048
    assert iso[offset:offset+16] == assemble(source, base)[:16]
    iso[offset:offset+len(code)] = code
    return iso

if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path)
    path = parser.parse_args().output
    path.mkdir(parents=True, exist_ok=True)
    for name, guest in [("dense-alu.bin", dense()), ("cache-visibility.bin", cache_guest()),
                        ("prism-cached.iso", cached_prism())]:
        (path / name).write_bytes(guest)
