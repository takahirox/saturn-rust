#!/bin/sh
# One browser driver at a time. Each pair reverses the order on the return leg.
set -u
failed=0
for test in "$@"; do
    fields=32
    warm=24
    case "$test" in
      guardcheck|verify) warm=28; fields=16 ;;
      overlap) fields=24 ;;
      trace|held|delayed|pcm|light) fields=90; warm=40 ;;
      cached1x|warmed) warm=340; fields=96 ;;
      sustain) warm=48; fields=360 ;;
      inputs|states|ui) warm=80; fields=64 ;;
      audio) warm=80; fields=180 ;;
      timed) warm=40; fields=96 ;;
      capacity) fields=64 ;;
    esac
    echo "$test"
    WARM=$warm FIELDS=$fields node experiments/issue-460/run.mjs "$test" >"target/$test.log" 2>&1 ||
      { echo "failed $test"; failed=1; }
done
exit "$failed"
