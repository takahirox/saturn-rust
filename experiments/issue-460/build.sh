#!/bin/sh
# Run at the repository root. Controls and candidate share stock guest media.
set -eu
e=experiments/issue-460
mkdir -p target
# #459 merge, same application tree as the Run.
sed 's/^base=.*/base=545460d8bdee0409f2954a98a57ccc390a4cea99/' experiments/issue-458/build.sh >target/controls460.sh
sh target/controls460.sh
python3 "$e/guest.py"
mkdir target/445/research
for item in src scripts tests examples homebrew web Cargo.toml Cargo.lock; do
  cp -R "target/445/lab/$item" target/445/research/
done
git apply --directory=target/445/research "$e/player.patch"
(cd target/445/research && sh ../../../experiments/issue-409/build.sh)
# Keep the subsequent defensive changes separately identifiable.
mkdir -p target/445/guard/target/409
cp -R target/445/research/web target/445/guard/
cp -R target/445/research/target/409/pkg target/445/guard/target/409/
git apply --directory=target/445/guard "$e/guard.patch"
