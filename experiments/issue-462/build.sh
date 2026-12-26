#!/bin/sh
set -eu
# Rebuild through #460, including its defensive worker changes.
base=cd0d15355569d564a99fd55f64b77646511bdc5c
mkdir -p target
sed "s/545460d8bdee0409f2954a98a57ccc390a4cea99/$base/" experiments/issue-460/build.sh >target/base462.sh
sh target/base462.sh
e=experiments/issue-462
python3 "$e/guest.py"
d=target/445/exp
mkdir "$d"
for f in src scripts tests examples homebrew Cargo.toml Cargo.lock; do
    cp -R "target/445/research/$f" "$d/"
done
cp -R target/445/guard/web "$d/"
git apply --directory="$d" "$e/player.patch"
(cd "$d" && sh ../../../experiments/issue-409/build.sh)
