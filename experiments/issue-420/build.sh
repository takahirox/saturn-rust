#!/bin/sh
# Run in a fresh checkout. Keep each package in its own target directory.
set -eu
base=4306fc338a8ac1a0f6f7decf3b982677d777b813
root=target/420
for tree in ref candidate; do
  dest=$root/$tree
  mkdir -p "$dest"
  git archive "$base" src scripts tests examples homebrew web Cargo.toml Cargo.lock | tar -xf - -C "$dest"
  git apply --unidiff-zero --directory="$dest" experiments/issue-409/source.patch
done
git apply --unidiff-zero --directory="$root/candidate" experiments/issue-420/retention.patch
git diff --exit-code "$base" -- src Cargo.toml Cargo.lock scripts web
python3 experiments/issue-420/guest.py
sh experiments/issue-409/build.sh
for tree in ref candidate; do
  (cd "$root/$tree" && sh ../../../experiments/issue-409/build.sh)
done
