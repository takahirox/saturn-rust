#!/bin/sh
# Run at repository root with a fresh target/445, as in #464.
set -eu
git diff --exit-code a7747508 HEAD -- src scripts tests examples homebrew web Cargo.toml Cargo.lock
sh experiments/issue-464/build.sh
e=experiments/issue-466
sh experiments/issue-464/manifest.sh >target/build464.sha256
diff experiments/issue-464/SHA256SUMS target/build464.sha256
d=target/445/flow
mkdir -p "$d/target/409"
cp -R target/445/bank/web target/445/stage/scripts "$d/"
cp -R target/445/stage/target/409/pkg "$d/target/409/"
git apply --directory="$d" "$e/flow.patch"
node "$e/prepare.mjs"
