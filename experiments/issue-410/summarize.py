# SPDX-License-Identifier: MIT
"""Keep per-run numbers and commitments, without full player JSON or ROMs."""
import csv
import hashlib
import json
from pathlib import Path

out = Path(__file__).parent
with (out / 'component.txt').open('w') as f:
    for line in Path('target/cost.log').read_text().splitlines():
        if line.startswith('component '):
            print(line, file=f)

for pattern in ('native.txt', 'browser.jsonl'):
    (out / pattern).write_bytes((Path('target') / pattern).read_bytes())

with (out / 'player.tsv').open('w') as f:
    table = csv.writer(f, delimiter='\t', lineterminator='\n')
    table.writerow('run fps p50 p95 p99 over33ms submit95 startMs rendered underflow dropped '
                   'playBusy videoBusy soundBusy playBytes videoBytes soundBytes '
                   'frameBytes peakPending handoffs returns replays'.split())
    for scenario in ('local', 'shared', 'dma', 'mixed', 'lean', 'pcm'):
        for trial in ('A1', 'B1', 'B2', 'A2'):
            data = json.loads(Path(f'target/results/{scenario}-{trial}.json').read_text())
            final, (w,) = data['final'], data['windows']
            assert w['draws'] == w['fields'] == 60
            assert not data['errors'] and data['paced'] and data['AudioWorklet']
            workers = ['/playback-worker.js', '/video-worker.js', '/sound-worker.js']
            table.writerow([data['label'], round(w['fps'], 2),
                            *(round(w[k], 2) for k in ('p50', 'p95', 'p99', 'strictOver33', 'submissionP95')),
                            round(final['startup'], 2),
                            *(w['audioAfter'][k] - w['audioBefore'][k] for k in ('rendered','underflow','dropped')),
                            *(round(w['busy'][k], 3) if w['busy'].get(k) is not None else 'NA' for k in workers),
                            *(final['wasm'].get(k, 'NA') for k in workers),
                            w['workerFrameBytes'], final['display']['peakPendingFrames'], *final['remote']])

with (out / 'sha256.txt').open('w') as f:
    paths = [out / 'prototype.patch', Path('target/release/examples/phase410')]
    for folder in ('target/main/web/pkg', 'web/pkg', 'target/guests'):
        paths.extend(sorted(Path(folder).glob('*')))
    for path in paths:
        print(hashlib.sha256(path.read_bytes()).hexdigest(), path.resolve().relative_to(Path.cwd()), sep="  ", file=f)
