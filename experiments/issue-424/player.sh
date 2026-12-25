#!/bin/sh
# From the candidate tree, with generated inputs in target/guests.
set -eu
base=$1 frozen=$2 results=$3
shift 3
mkdir -p "$results"
if [ "$#" -eq 0 ]; then
  set -- mixed-dual/clean mixed-dual/rgb shared-poll/clean shared-poll/rgb \
    stride/clean random/clean cpu-dual/clean cpu-dual/timed
fi
for spec do
  guest=${spec%/*}
  filter=${spec#*/}
  for label in A1 C1 B1 B2 C2 A2; do
    out=$results/$guest-$filter-$label.json
    case $label in A*) web=$base;; B*) web=web;; C*) web=$frozen;; esac
    echo "$out" >&2
    warm=12
    case $filter in
      jit) warm=80; set -- --unpaced;;
      timed) set -- --display-filter clean --cpu timed;;
      *) set -- --display-filter "$filter";;
    esac
    node scripts/benchmark-player.mjs --web "$web" --bios "target/guests/$guest.bin" \
      --warmup "$warm" --fields "${FIELDS:-64}" --runs 1 --label "$label" "$@" > "$out"
  done
done
