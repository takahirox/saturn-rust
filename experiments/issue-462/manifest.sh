#!/bin/sh
set -eu
shasum -a 256 target/409/pkg/saturn_rust_bg.wasm
for tree in candidate next lab guard exp; do
  root=target/445/$tree
  shasum -a 256 "$root"/target/409/pkg/saturn_rust_bg.wasm \
    "$root"/web/display.js "$root"/web/worker.js "$root"/web/resident.js "$root"/web/page.js
done
shasum -a 256 target/445/exp/scripts/benchmark-player.mjs target/445/exp/web/video-worker.js \
  target/409/*.iso target/409/rotate/hardware-lab* web/prism-courier.iso web/hardware-lab.*
