#!/bin/sh
set -u
e=experiments/issue-458
failed=0
for phase in "$@"; do
  echo "Starting $phase"
  n=48
  case "$phase" in
    verify) n=16 ;;
    overlap) n=24 ;;
    trace|held|delayed|pcm) n=96 ;;
    sustain) n=480 ;;
  esac
  FIELDS=$n node "$e/run.mjs" "$phase" >"target/$phase.log" 2>&1 || {
    echo "Failed $phase"
    failed=1
  }
done
exit "$failed"
