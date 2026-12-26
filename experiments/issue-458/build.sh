#!/bin/sh
# Run from the repository root, with a fresh target/445.
set -eu
e=experiments/issue-458
# Public commit with the identical tree to the detached Run.
base=83f1dda8caf0cc79d3ad33ffc13b851d40ae898a
mkdir -p target
sed "s/^base=.*/base=$base/;s/stock original candidate/stock candidate/" \
  experiments/issue-456/prepare.sh >target/prepare458.sh
sh target/prepare458.sh
python3 "$e/guest.py"
mkdir target/445/lab
for item in src web scripts examples tests homebrew Cargo.toml Cargo.lock; do
  cp -R "target/445/next/$item" target/445/lab/
done
git apply --directory=target/445/lab "$e/lab.patch"
(cd target/445/stock && sh scripts/build-web.sh)
for tree in stock candidate next lab; do
  (cd "target/445/$tree" && sh ../../../experiments/issue-409/build.sh)
done
stock=target/445/stock
cmp "$stock/web/pkg/saturn_rust_bg.wasm" "$stock/target/409/pkg/saturn_rust_bg.wasm"
mkdir -p target/409/pkg
cp "$stock"/target/409/pkg/* target/409/pkg/
cp "$stock"/web/prism-courier.iso "$stock"/web/hardware-lab.cue "$stock"/web/hardware-lab.iso "$stock"/web/hardware-lab-audio.bin web/
