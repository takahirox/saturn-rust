#!/bin/sh
set -eu
e=experiments/issue-468
mode=rowsrotdeltanewindexbatcharenabyteearlyfusenativerecoverflow468pagesleancolorsolosealsinglereserve
node "$e/lab.mjs" firefox webkit >target/other-lab.jsonl
ENGINE464=firefox WARM=48 FIELDS=24 node "$e/run.mjs" one verify parity "${mode}check" 0 clean
ENGINE464=firefox WARM=60 FIELDS=64 GUESTS449=sparse node "$e/run.mjs" clean
node "$e/lab.mjs" chromium >target/desktop-lab.jsonl
SILENT464=1 node "$e/lab.mjs" chromium >target/silent.jsonl
