#!/bin/sh
# Isolate the earlier non-retained ImageBitmap + WebGL crash control.
set -eu
dest=target/445/legacy
mkdir "$dest"
git archive 5f31bbfa9a07bc2a50e93d390c9d826e901a6325 src scripts tests examples homebrew web Cargo.toml Cargo.lock |
  tar -xf - -C "$dest"
git apply --unidiff-zero --directory="$dest" experiments/issue-409/source.patch
(cd "$dest" && sh ../../../experiments/issue-409/build.sh)
sed -e 's@target/420/ref@target/445/legacy@g' \
    -e 's@target/420/candidate@target/445/base@g' \
    -e 's@../../target/445/base/scripts@./base/scripts@g' \
    -e '/for(const \[guest,filter,mode\] of \[/,/\]) for(const attempt/c\
  for(const [guest,filter,mode] of [["prism","s-video","legacy"]]) for(const attempt of [1,2]) {' \
    experiments/issue-420/compatibility.mjs >target/445/legacy.mjs
node target/445/legacy.mjs
