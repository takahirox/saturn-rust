#!/bin/sh
set -eu
s=experiments/issue-466/sweep.sh
sh "$s" warm sustain
sh "$s" isolated held pal delayed stream screens bare inputs loaded
LARGE466=72 sh "$s" large largecheck
sh "$s" timed intro audio profile
GUESTS449=mixed,sparse,deep sh "$s" queues
sh "$s" ablate throughput capacity prior
sh "$s" clean paced
GUESTS449=sparse sh "$s" repeatA repeatB
