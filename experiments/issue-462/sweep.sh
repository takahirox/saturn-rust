#!/bin/sh
set -eu
for test do
    warm=24
    fields=32
    case "$test" in
      verify) warm=28; fields=16 ;;
      overlap) fields=24 ;;
      isolated|trace|pal|held|delayed|pcm|light|stream|screens|bare) fields=90; warm=40 ;;
      solo|warm|cost) warm=340; fields=96 ;;
      sustain) warm=48; fields=360 ;;
      inputs|states|ui) warm=80; fields=64 ;;
      audio) warm=80; fields=180 ;;
      timed) warm=40; fields=96 ;;
      throughput|capacity) fields=64 ;;
    esac
    echo "$test"
    WARM=$warm FIELDS=$fields node experiments/issue-462/run.mjs "$test" >"target/$test.log" 2>&1
done
