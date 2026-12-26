#!/bin/sh
set -eu
sh experiments/issue-466/manifest.sh
d=target/445/flow468
shasum -a 256 "$d"/web/*.js "$d"/target/409/pkg/* "$d"/scripts/benchmark-player.mjs
