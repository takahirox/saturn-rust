#!/bin/sh
# Run sequentially from the repository root with npm dependencies installed.
set -eu
baseline="$1"
candidate="$2"
out="$3"
mkdir -p "$out"
export BROWSER_CHANNEL="${BROWSER_CHANNEL:-chrome}"
python3 experiments/issue-279/build-guests.py "$out/guests"

node experiments/issue-279/verify-jit.mjs "$baseline" "$candidate" "$out/guests" >"$out/focused.json"

runtime() {
  workload="$1"
  shift
  node scripts/benchmark-runtime.mjs --fast --baseline "$baseline" --candidate "$candidate" \
    --skip 100 --frames 180 --runs 4 --draw "$@" >"$out/$workload-production.json"
  node scripts/benchmark-runtime.mjs --fast --baseline "$candidate" --baseline-jit-off --candidate "$candidate" \
    --skip 100 --frames 180 --runs 4 --draw "$@" >"$out/$workload-same-build.json"
}

runtime dense --bios "$out/guests/dense-alu.bin"
runtime prism --disc web/prism-courier.iso
runtime prism-cached --disc "$out/guests/prism-cached.iso"
runtime star --disc web/star-collector.iso
runtime lab --disc web/hardware-lab.cue --track web/hardware-lab.iso --track web/hardware-lab-audio.bin

node scripts/benchmark-runtime.mjs --fast --baseline "$candidate" --baseline-jit-off --candidate "$candidate" \
  --frames 100 --runs 4 --draw --disc "$out/guests/prism-cached.iso" >"$out/prism-cached-startup.json"

node scripts/benchmark-runtime.mjs --fast --baseline "$baseline" --candidate "$baseline" \
  --skip 100 --frames 180 --runs 4 --draw --disc web/prism-courier.iso >"$out/prism-aa.json"

for disc in web/prism-courier.iso "$out/guests/prism-cached.iso"; do
  name=$(basename "$disc" .iso)
  run=0
  for variant in baseline on off off on baseline; do
    run=$((run + 1))
    case "$variant" in
      baseline) pkg="$baseline"; set -- ;;
      on) pkg="$candidate"; set -- ;;
      off) pkg="$candidate"; set -- --jit-off ;;
    esac
    node scripts/benchmark-player.mjs --pkg "$pkg" --disc "$disc" --display-filter clean \
      --warmup 180 --fields 180 --runs 2 --rss --min-colors 4 --label "$variant" "$@" \
      >"$out/$name-player-$run-$variant.json"
  done
done
