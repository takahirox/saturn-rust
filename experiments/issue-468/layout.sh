#!/bin/sh
# Compile assertions in an independent copy. Never instrument timed Wasm.
set -eu
out=target/layout468
mkdir "$out"
for f in src examples tests Cargo.toml Cargo.lock; do cp -R "target/work468/$f" "$out/"; done
cd "$out"
cat >>src/vdp2/resident.rs <<'RS'
const _: () = {
    assert!(size_of::<Slot>() <= 4);
    assert!(size_of::<Row>() + 2*size_of::<usize>() <= 768);
    assert!(size_of::<Image>() + 2*size_of::<usize>() <= 64);
};
RS
python3 - <<'PY'
from pathlib import Path
p = Path('src/bus/video_queue/wire.rs')
s = p.read_text()
marker = '    let mut commands = Vec::new();'
assert s.count(marker) == 1
p.write_text(s.replace(marker, '''
    const _: () = {
        assert!(size_of::<Decoded>() <= 80);
        assert!(size_of::<FrontPatch>() <= 16);
    };
''' + marker))
PY
cargo check --locked --target wasm32-unknown-unknown --features sound-worker
