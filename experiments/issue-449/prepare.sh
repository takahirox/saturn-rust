#!/bin/sh
# Run from repository root in a fresh target tree.
set -eu
old=5f31bbfa9a07bc2a50e93d390c9d826e901a6325
current=a6f09513d7d11e8b14d4c9dd7a0a58aad650a513
git diff --exit-code "$current" -- src scripts tests examples homebrew web Cargo.toml Cargo.lock
root=target/445
mkdir -p "$root"
for name in history new; do
    rev=$current
    if [ "$name" = history ]; then rev=$old; fi
    tree="$root/$name"
    mkdir "$tree"
    git archive "$rev" src scripts tests examples homebrew web Cargo.toml Cargo.lock |
        tar -xf - -C "$tree"
    git apply --unidiff-zero --directory="$tree" experiments/issue-409/source.patch
    git apply --unidiff-zero --directory="$tree" experiments/issue-420/retention.patch
    cp experiments/issue-445/*.js "$tree/web/"
    mkdir "$tree/bitmap"
    cp -R "$tree/web" "$tree/bitmap/web"
    git apply --directory="$tree" experiments/issue-445/direct.patch
    git apply --directory="$tree" experiments/issue-445/refine.patch
done
mkdir "$root/candidate"
for item in src scripts tests examples homebrew web Cargo.toml Cargo.lock; do
    cp -R "$root/new/$item" "$root/candidate/"
done
python3 experiments/issue-449/guest.py
for patch in capture display measure; do
    git apply --unidiff-zero --directory="$root/candidate" "experiments/issue-449/$patch.patch"
done
mkdir "$root/owner"
cp -R "$root/candidate/web" "$root/owner/web"
git apply --unidiff-zero --directory="$root/owner" experiments/issue-449/owner.patch
