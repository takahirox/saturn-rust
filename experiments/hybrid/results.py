"""Reduce raw benchmark windows without pooling quantiles or hiding tails."""
import csv
import json
import sys
from pathlib import Path

counts = ('serial conservative optimistic switches issued applied conflicts unused empty '
          'matched policyMs collectMs slow rolledBack failures').split()
costs = 'jobs early bytes compute wait publish earlyCompute roundTrip'.split()
header = ('scenario policy warm fields elapsed fps gap50 gap95 gap99 stalls '
          'lat50 lat95 lat99 firstMs wasmBytes helperMs pcm rendered underflow dropped '
          'mainBusy videoBusy soundBusy handoffs replays jit').split() + counts + costs
writer = csv.DictWriter(sys.stdout, header, lineterminator='\n')
writer.writeheader()


def output(row, before, after, counters):
    if after:
        row.update(zip(counts, counters, strict=True))
        row.update({key: after[key] - before[key] for key in costs})
        row['helperMs'] = after['startup']
        assert row['jobs'] == row['conservative'] + row['optimistic']
        assert row['unused'] + row['matched'] == row['issued']
        assert not row['failures'] and not after['disabled']
    writer.writerow({key: round(x, 3) if isinstance(x, float) else x for key, x in row.items()})


bench = [json.loads(line) for line in Path('target/bench.jsonl').read_text().splitlines()]
assert len(bench) == 78
for r in bench:
    row = {key: r[key] for key in ('policy', 'warm', 'fields', 'elapsed', 'stalls', 'pcm')}
    row.update(scenario=r['guest'], fps=r['fields'] * 1000 / r['elapsed'], jit=r['regions'][2])
    row.update(zip(('gap50', 'gap95', 'gap99'), r['gap'], strict=True))
    output(row, r.get('prior'), r.get('worker'), r.get('counts'))

files = sorted(Path('target/player').glob('*.json'))
assert len(files) == 40
for path in files:
    r = json.loads(path.read_bytes())
    w, = r['windows']
    a, b = w.get('before'), w.get('after')
    sound = r['final']['soundTransport']
    row = dict(scenario=r['label'], policy=int(path.stem[-1]), warm=r['warmup'],
               fields=w['fields'], elapsed=w['elapsed'], fps=w['fps'], stalls=w['over33'],
               firstMs=w['first'], wasmBytes=sum(w['memory'].values()) + (b['workerBytes'] if b else 0),
               handoffs=sound['remote'][0], replays=sound['remote'][2], jit=sound['regions'][2])
    row.update(zip(('gap50', 'gap95', 'gap99'), w['gap'], strict=True))
    row.update(zip(('lat50', 'lat95', 'lat99'), w['latency'], strict=True))
    for key in ('received', 'rendered', 'underflow', 'dropped'):
        row['pcm' if key == 'received' else key] = w['audioAfter'][key] - w['audioBefore'][key]
    for worker, key in zip(('playback', 'video', 'sound'), ('mainBusy', 'videoBusy', 'soundBusy')):
        row[key] = w['busy'].get('/' + worker + '-worker.js')
    output(row, a, b, b and [x-y for x, y in zip(b['counts'], a['counts'], strict=True)])
