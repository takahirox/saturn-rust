#!/bin/sh
set -eu
sh experiments/issue-449/prepare.sh
sh scripts/build-web.sh
sh experiments/issue-409/build.sh
for tree in history new candidate; do
    (cd "target/445/$tree" && sh ../../../experiments/issue-409/build.sh)
done
