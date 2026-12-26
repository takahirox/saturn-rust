#!/bin/sh
set -eu
e=experiments/issue-468
node "$e/geometry.mjs"
for series in geometry shift tallcheck; do
  GEOMETRY468=1 WARM=80 FIELDS=64 node "$e/run.mjs" "$series" >"target/$series.log" 2>&1
done
