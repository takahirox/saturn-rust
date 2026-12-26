#!/bin/sh
# After an unmodified #466 build at the repository root.
set -eu
e=experiments/issue-468
sh experiments/issue-466/manifest.sh >target/build466.sha256
diff experiments/issue-466/SHA256SUMS target/build466.sha256
d=target/work468
mkdir "$d"
for item in src tests examples scripts homebrew Cargo.toml Cargo.lock; do
    cp -R "target/445/stage/$item" "$d/"
done
cp -R target/445/flow/web "$d/"
git apply --directory="$d" "$e/output.patch"
(cd "$d" && sh ../../experiments/issue-409/build.sh)
out=target/445/flow468
mkdir -p "$out/target/409"
cp -R "$d/web" target/445/flow/scripts "$out/"
cp -R "$d/target/409/pkg" "$out/target/409/"
node "$e/prepare.mjs"
node "$e/geometry.mjs"
