#!/bin/sh
set -eu
sh experiments/issue-462/manifest.sh
for tree in stage bank; do
  root=target/445/$tree
  shasum -a 256 "$root"/target/409/pkg/saturn_rust_bg.wasm \
    "$root"/web/display.js "$root"/web/worker.js "$root"/web/resident.js "$root"/web/page.js \
    "$root"/web/playback-client.js "$root"/web/playback-worker.js "$root"/web/video-render-client.js \
    "$root"/web/video-worker.js
done
shasum -a 256 target/445/stage/scripts/benchmark-player.mjs
