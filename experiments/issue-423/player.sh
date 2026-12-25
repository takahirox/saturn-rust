#!/bin/sh
# Use the benchmark script from the doubly patched checkout.
set -eu
base=$1 frozen=$2 candidate=$3 guests=$4 results=$5
shift 5
mkdir -p "$results"
if [ "$#" = 0 ]; then
  set -- mixed-equal/clean mixed-equal/crt mixed-dual/clean mixed-dual/crt cpu-dual/free equal/free
fi
for spec do
  guest=${spec%/*}
  mode=${spec#*/}
  for label in A1 BF1 BD1 BV1 BV2 BD2 BF2 A2; do
    out=$results/$guest-$mode-$label.json
    echo "$out" >&2
    case $label in A*) web=$base;; BF*) web=$frozen;; *) web=$candidate;; esac
    case "$mode" in
      clean) set -- --display-filter clean;;
      crt) set -- --display-filter rgb;;
      free) set -- --unpaced;;
      *) exit 2;;
    esac
    node scripts/benchmark-player.mjs --web "$web" --bios "$guests/$guest.bin" \
      --warmup 12 --fields "${FIELDS:-64}" --runs 1 --label "$label" "$@" >"$out"
  done
done
