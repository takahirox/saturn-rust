#!/bin/sh
set -eu
sh experiments/issue-456/prepare.sh
# Keep the software control on the same frozen source as the overlays.
stock=target/445/stock
(cd "$stock" && sh scripts/build-web.sh && sh ../../../experiments/issue-409/build.sh)
cmp "$stock/web/pkg/saturn_rust_bg.wasm" "$stock/target/409/pkg/saturn_rust_bg.wasm"
mkdir -p target/409/pkg
cp "$stock"/target/409/pkg/* target/409/pkg/
cp "$stock"/web/prism-courier.iso "$stock"/web/hardware-lab.cue "$stock"/web/hardware-lab.iso "$stock"/web/hardware-lab-audio.bin web/
for tree in original candidate next; do
    (cd "target/445/$tree" && sh ../../../experiments/issue-409/build.sh)
done
