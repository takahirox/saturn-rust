#!/bin/sh
# Keep diagnostic observers and fault interlocks outside timing windows.
set -u
e=experiments/issue-458
failed=0
phase() {
  name=$1
  shift
  echo "Starting $name"
  "$@" >"target/$name.log" 2>&1 || { echo "Failed $name"; failed=1; }
}
phase more env WARM=40 sh "$e/sweep.sh" pcm profile
phase warmup sh "$e/sweep.sh" warm
phase replay node "$e/probe.mjs" replay
phase overlapProbe env GUESTS449=mixed,sparse,parity,prism,index WARM=40 sh "$e/sweep.sh" overlap
phase boundaries node "$e/probe.mjs" boundaries
phase handoff node "$e/probe.mjs" recovery
phase shell env WARM=80 FIELDS=48 node "$e/probe.mjs" shell
phase controls env SHELL145=1 node "$e/probe.mjs" controls
exit "$failed"
