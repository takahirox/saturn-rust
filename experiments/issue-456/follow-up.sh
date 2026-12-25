#!/bin/sh
set -u
e=experiments/issue-456
# Keep performance windows separate from deliberate faults and oracle reads.
FIELDS=120 node "$e/run.mjs" bare journal >target/bare.log 2>&1 || echo "Bare comparison failed"
node "$e/run.mjs" prefix gpu ui states >target/extra.log 2>&1 || echo "Readback or UI failed"
node "$e/recovery.mjs" >target/recovery.jsonl 2>target/recovery.log || echo "Recovery discrepancy"
SHELL145=1 node "$e/controls.mjs" >target/tick145.log 2>&1 || echo "Paced controls failed"
SHELL145=1 NO_TICK=1 node "$e/controls.mjs" >target/immediate145.log 2>&1 || echo "Immediate controls failed"
