#!/bin/sh
set -eu
shasum -a 256 target/409/pkg/saturn_rust_bg.wasm
for tree in candidate next lab research guard; do
  root=target/445/$tree
  shasum -a 256 "$root"/target/409/pkg/saturn_rust_bg.wasm \
    "$root"/web/display.js "$root"/web/worker.js "$root"/web/resident.js "$root"/web/page.js
done
node experiments/issue-460/defer.mjs
shasum -a 256 target/445/research/web/deferred.js target/445/research/scripts/ablate.mjs \
  target/445/research/scripts/benchmark-player.mjs target/409/*.iso \
  target/409/rotate/hardware-lab* web/prism-courier.iso web/hardware-lab.*
