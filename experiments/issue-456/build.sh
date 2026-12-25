#!/bin/sh
set -eu
git diff --exit-code faa3f0ee4fc6050d8d301f43e67823901c4249e5 -- src scripts tests examples homebrew web Cargo.toml Cargo.lock
sh experiments/issue-456/prepare.sh
sh scripts/build-web.sh
sh experiments/issue-409/build.sh
cmp web/pkg/saturn_rust_bg.wasm target/409/pkg/saturn_rust_bg.wasm
for tree in original candidate next; do
    (cd "target/445/$tree" && sh ../../../experiments/issue-409/build.sh)
done
