#!/bin/sh
# The archived benchmark hooks are enabled by a B-prefixed label.
set -eu
driver=$1 base=$2 snapshot=$3 multi=$4 out=$5
shift 5
mkdir -p "$out"
if [ "$#" = 0 ]; then
  set -- cpu-dual/free cpu-dual/timed cpu-single/free disjoint/free overlap/free \
    sparse/free producer/free shared-poll/free mixed-dual/free mixed-dual/clean mixed-dual/crt mixed-overlap/clean mixed-overlap/crt
fi
for spec do
  guest=${spec%/*}
  mode=${spec#*/}
  warm=12
  if [ "$guest" = jit-dual ]; then warm=80; fi
  for label in ${ORDER:-A1 S1 B1 B2 S2 A2}; do
    case $label in
      A*) web=$base; tag=$label;;
      S*) web=$snapshot; tag=B$label;;
      F*) web=${FINE:?}; tag=B$label;;
      B*) web=$multi; tag=$label;;
      *) exit 2;;
    esac
    file=$out/$guest-$mode-$label.json
    echo "$file" >&2
    case $mode in
      clean) set -- --display-filter clean;;
      crt) set -- --display-filter rgb;;
      free) set -- --unpaced;;
      timed) set -- --unpaced --cpu timed;;
      *) exit 2;;
    esac
    node "$driver" --web "$web" --bios "target/guests/$guest.bin" --warmup "$warm" \
      --fields "${FIELDS:-32}" --runs 1 --label "$tag" "$@" >"$file"
  done
done
