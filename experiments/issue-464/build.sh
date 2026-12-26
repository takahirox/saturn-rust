#!/bin/sh
# From repository root with a fresh target/445 and the pinned #462 tools.
set -eu
base=a7747508cfbde31baff0e126b2aa7d8d12abf776
git diff --exit-code cd0d15355569d564a99fd55f64b77646511bdc5c "$base" -- \
    src scripts tests examples homebrew web Cargo.toml Cargo.lock
sh experiments/issue-462/build.sh
e=experiments/issue-464
python3 "$e/guest.py"
cd target/445
mkdir stage
for item in src scripts tests examples homebrew web Cargo.toml Cargo.lock; do
    cp -R "exp/$item" stage/
done
cd ../..
git apply --directory=target/445/stage "$e/player.patch"
(cd target/445/stage && sh ../../../experiments/issue-409/build.sh)
mkdir -p target/445/bank/target/409
cp -R target/445/stage/web target/445/bank/
cp -R target/445/stage/target/409/pkg target/445/bank/target/409/
git apply --directory=target/445/bank "$e/bank.patch"
