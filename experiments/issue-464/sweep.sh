#!/bin/sh
set -eu
for test do
    warm=32
    fields=48
    case "$test" in
      verify) warm=28; fields=16 ;;
      overlap) fields=24 ;;
      isolated|pal|held|delayed|pcm|light|stream|screens|bare) fields=90; warm=40 ;;
      warm) warm=340; fields=120 ;;
      sustain) warm=80; fields=480 ;;
      inputs|states|ui) warm=80; fields=64 ;;
      audio) warm=80; fields=180 ;;
      timed) warm=40; fields=96 ;;
      ablate|throughput|capacity) warm=96; fields=120 ;;
    esac
    echo "$test"
    WARM=$warm FIELDS=$fields node experiments/issue-464/run.mjs "$test" >"target/$test.log" 2>&1
done
