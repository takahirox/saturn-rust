#!/bin/sh
set -eu
e=experiments/issue-464
WARM=80 FIELDS=96 node "$e/run.mjs" queues >target/queues.log 2>&1
BANK464=1 sh "$e/sweep.sh" delayed
BANK464=1 AT=30 CASES=parity,deep node "$e/probe.mjs" recovery >target/bank-loss.jsonl
SILENT464=1 node "$e/lab.mjs" chromium firefox >target/silent.jsonl
for variant in foreground minimized; do
    node "$e/lifecycle.mjs" "$variant" >"target/$variant.jsonl"
done
node "$e/lifecycle.mjs" >target/lifecycle.jsonl
node "$e/lifecycle.mjs" firefox >target/ff-tabs.jsonl
WARM=12 FIELDS=36 node "$e/run.mjs" intro >target/intro.log 2>&1
