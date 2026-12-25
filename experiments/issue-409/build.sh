#!/bin/sh
# Build just the production SIMD/tail-call module used by Chrome on this host.
set -eu
out=target/409/pkg
mkdir -p "$out"
gzip -dc scripts/saturn-wasm.profdata.gz >target/409/saturn-wasm.profdata
RUSTFLAGS="-C llvm-args=--inline-threshold=1000 -C target-feature=+simd128 -C target-feature=+tail-call" \
  cargo rustc --locked --release --target wasm32-unknown-unknown --lib --features sound-worker -- \
  -Cprofile-use=target/409/saturn-wasm.profdata -Cllvm-args=-disable-vp
wasm-bindgen --target web --out-dir "$out" --no-typescript target/wasm32-unknown-unknown/release/saturn_rust.wasm
wasm-opt "$out/saturn_rust_bg.wasm" -O4 --enable-sign-ext --enable-mutable-globals \
  --enable-nontrapping-float-to-int --enable-bulk-memory --enable-reference-types \
  --enable-multivalue --enable-simd --enable-tail-call -o "$out/optimized.wasm"
mv "$out/optimized.wasm" "$out/saturn_rust_bg.wasm"
cat scripts/sh2-regions.mjs >> "$out/saturn_rust.js"
