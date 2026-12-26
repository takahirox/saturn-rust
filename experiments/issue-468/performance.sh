#!/bin/sh
# Run one arm at a time, after builds and correctness checks finish.
set -eu
s=experiments/issue-468/sweep.sh
sh "$s" large breakdown warm delayed isolated gpudelay pcm pal held loaded
sh "$s" ablate profile capacity sustain intro timed audio
sh "$s" clean paced repeatA repeatB
sh experiments/issue-468/geometry.sh
WARM=96 FIELDS=120 node experiments/issue-468/run.mjs unpaced >target/unpaced.log 2>&1
