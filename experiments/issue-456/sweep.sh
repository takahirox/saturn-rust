#!/bin/sh
# Keep independent phases runnable if the browser rejects one mode.
set -u
e=experiments/issue-456
node "$e/replay.mjs" >target/replay456.csv || exit 1
failed=0
for phase in control trace pal delayed held markers capacity paced clean cached1x timed inputs slow sustain; do
  n=64
  case "$phase" in
    control) n=144 ;;
    trace|pal|delayed|held|markers) n=120 ;;
    sustain) n=480 ;;
  esac
  echo "Starting $phase"
  FIELDS="$n" node "$e/run.mjs" "$phase" >"target/$phase-456.log" 2>&1 || {
    echo "Failed $phase"
    failed=1
  }
done
exit "$failed"
