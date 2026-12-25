#!/bin/sh
set -eu
base=faa3f0ee4fc6050d8d301f43e67823901c4249e5
root=target/445
mkdir -p target
mkdir "$root"
for name in stock original candidate; do
    rev=$base
    if [ "$name" = original ]; then rev=a6f09513d7d11e8b14d4c9dd7a0a58aad650a513; fi
    tree="$root/$name"
    mkdir "$tree"
    git archive "$rev" src scripts tests examples homebrew web Cargo.toml Cargo.lock |
        tar -xf - -C "$tree"
    if [ "$name" = stock ]; then continue; fi
    git apply --unidiff-zero --directory="$tree" experiments/issue-409/source.patch
    git apply --unidiff-zero --directory="$tree" experiments/issue-420/retention.patch
    cp experiments/issue-445/*.js "$tree/web/"
    if [ "$name" = candidate ]; then
        mkdir -p "$root/new/bitmap"
        cp -R "$tree/web" "$root/new/bitmap/web"
    fi
    git apply --directory="$tree" experiments/issue-445/direct.patch
    git apply --directory="$tree" experiments/issue-445/refine.patch
    for patch in capture display measure; do
        git apply --unidiff-zero --directory="$tree" "experiments/issue-449/$patch.patch"
    done
done
python3 experiments/issue-449/guest.py
mkdir "$root/next"
for item in src scripts tests examples homebrew web Cargo.toml Cargo.lock; do
    cp -R "$root/candidate/$item" "$root/next/"
done
for name in capture gpu owner measure test; do
    git apply --unidiff-zero --directory="$root/next" "experiments/issue-456/$name.patch"
done
python3 experiments/issue-456/guest.py
mkdir -p "$root/reseed/web"
cp "$root/next/web/worker.js" "$root/reseed/web/"
git apply --unidiff-zero --directory="$root/reseed" experiments/issue-456/seed.patch
