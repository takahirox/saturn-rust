#!/bin/sh
set -eu
probe=experiments/issue-468/probe.mjs
for at in 29 30 31 32 33; do
  LARGE466=30 AT=$at CASES=parity,deep node "$probe" recovery
done >target/overflow.jsonl
for at in 30 31 32; do
  AT=$at CASES=parity,deep node "$probe" recovery
done >target/recovery.jsonl
HELD462=1 AT=31 CASES=prism FAILURES=loss node "$probe" recovery >target/held-loss.jsonl
node "$probe" boundaries >target/boundaries.jsonl
node experiments/issue-468/transitions.mjs >target/transitions.jsonl
for mode in loss invalid context; do
  FAULT460=$mode node "$probe" boundaries observe
done >target/fault-saves.jsonl
SHELL145=1 node "$probe" controls >target/controls.txt
node "$probe" regressions >target/regressions.jsonl
VIEW462=1 AT=30 CASES=parity FAILURES=loss node "$probe" recovery >target/view-loss.jsonl
for mode in loss invalid context; do
  LARGE466=23 FAULT460=$mode node "$probe" boundaries observe
done >target/large-saves.jsonl
for at in 72 73 74; do
  LARGE466=72 AT=$at CASES=parity node "$probe" recovery
done >target/woven.jsonl
node "$probe" ports >target/ports.jsonl
DELAY468=1 LARGE466=72 AT=72 CASES=parity node "$probe" recovery >target/delayed-loss.jsonl
node experiments/issue-468/tabs.mjs >target/tabs.jsonl
EARLIER464=1 VIEW462=1 AT=30 CASES=parity FAILURES=loss node "$probe" recovery >target/earlier.jsonl
