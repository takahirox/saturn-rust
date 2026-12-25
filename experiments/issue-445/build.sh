#!/bin/sh
# Run once at repository root, with the pinned toolchain on PATH.
set -eu
rev=5f31bbfa9a07bc2a50e93d390c9d826e901a6325
root=target/445
exp=experiments/issue-445
git diff --exit-code "$rev" -- src scripts homebrew examples tests Cargo.lock Cargo.toml web
mkdir -p "$root"
mkdir "$root/base"
git archive "$rev" src scripts tests examples homebrew web Cargo.toml Cargo.lock |
  tar -xf - -C "$root/base"
git apply --unidiff-zero --directory="$root/base" experiments/issue-409/source.patch
git apply --unidiff-zero --directory="$root/base" experiments/issue-420/retention.patch
cp -R "$root/base" "$root/new"
git apply --directory="$root/new" "$exp/direct.patch"
cp "$exp/"*.js "$root/new/web/"
cp -R "$root/new" "$root/refined"
git apply --directory="$root/refined" "$exp/refine.patch"
python3 "$exp/size.py"
sh scripts/build-web.sh
sh experiments/issue-409/build.sh
for tree in base new; do
  (cd "$root/$tree" && sh ../../../experiments/issue-409/build.sh)
done
