#!/bin/sh
# Run from the candidate checkout after building both frozen packages.
set -eu
: "${BROWSER_CHANNEL:=chrome}"
export BROWSER_CHANNEL
if [ "$#" -lt 4 ]; then
  echo "Usage: $0 BASELINE_WEB BASELINE_PKG CANDIDATE_PKG RESULTS [GUEST MODE ...]" >&2
  exit 2
fi
baseline_web=$1 baseline_pkg=$2 candidate_pkg=$3 results=$4
shift 4
mkdir -p "$results/guests"
python3 experiments/sh2-workers/make-guests.py "$results/guests"
if [ "$#" -eq 0 ]; then
  set -- cpu-single unpaced cpu-dual unpaced mixed-single unpaced mixed-dual unpaced \
    cpu-single paced cpu-dual paced mixed-single paced mixed-dual paced \
    mixed-single peer mixed-dual peer mixed-dual normal-audio
fi
run_trial() {
  trial=$1 guest=$2 mode=$3
  set -- --isolated --bios "$results/guests/$guest.bin" --warmup 24 --fields 60 --runs 2 --label "$trial"
  case "$mode" in
    unpaced) set -- "$@" --unpaced ;;
    peer) set -- "$@" --unpaced --sound-peer "$results/guests/mixed-single.bin" ;;
    normal-audio) set -- "$@" --normal-audio ;;
    paced) ;;
    *) echo "Unknown mode $mode" >&2; return 2 ;;
  esac
  case "$trial" in
    A*) set -- "$@" --web "$baseline_web" --pkg "$baseline_pkg" ;;
    B*) set -- "$@" --pkg "$candidate_pkg" --sh2-worker on
        case "$guest" in
          *-dual) set -- "$@" --expect-projection applied ;;
          *) set -- "$@" --expect-projection ready ;;
        esac ;;
  esac
  node scripts/benchmark-player.mjs "$@" > "$results/$guest-$mode-$trial.json"
}
while [ "$#" -gt 0 ]; do
  guest=$1 mode=$2
  shift 2
  for trial in A1 B1 B2 A2; do
    run_trial "$trial" "$guest" "$mode"
  done
done
