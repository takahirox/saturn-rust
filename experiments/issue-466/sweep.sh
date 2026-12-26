#!/bin/sh
set -eu
for test do
  warm=48 fields=64
  case "$test" in
    verify) warm=28 fields=16 ;;
    overlap) fields=24 ;;
    isolated|pal|held|delayed|pcm|light|stream|screens|bare) fields=90 warm=40 ;;
    warm|repeatA|repeatB) warm=340 fields=120 ;;
    sustain) warm=80 fields=480 ;;
    inputs|loaded|states|ui) warm=80 fields=64 ;;
    audio) warm=80 fields=180 ;;
    timed) warm=40 fields=96 ;;
    ablate|throughput|capacity|queues) warm=96 fields=120 ;;
    large|largecheck) warm=64 fields=36 ;;
    intro) warm=12 fields=36 ;;
  esac
  echo "$test"
  WARM=$warm FIELDS=$fields node experiments/issue-466/run.mjs "$test" >"target/$test.log" 2>&1
done
