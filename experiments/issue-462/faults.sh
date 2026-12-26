#!/bin/sh
set -eu
probe=experiments/issue-462/probe.mjs
node "$probe" boundaries >target/boundaries.jsonl
for mode in loss invalid context; do
  FAULT460=$mode node "$probe" boundaries observe
done >target/fault-saves.jsonl
for at in 30 31 32; do
  CASES=parity,wide AT=$at node "$probe" recovery
done >target/recovery.jsonl
SHELL145=1 node "$probe" controls >target/controls.txt
HELD462=1 AT=31 CASES=prism FAILURES=loss node "$probe" recovery >target/held-loss.jsonl
NEAR462=1 AT=35 CASES=parity FAILURES=invalid node "$probe" recovery >target/near.jsonl
VIEW462=1 AT=30 CASES=parity FAILURES=loss node "$probe" recovery >target/view-loss.jsonl
