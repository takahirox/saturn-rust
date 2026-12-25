"""Reduce raw benchmark windows without pooling quantiles or hiding tails."""
import csv
import json
import sys
from pathlib import Path

counts = ('serial conservative optimistic switches issued applied conflicts unused empty '
          'matched policyMs collectMs slow rolledBack failures').split()
costs = 'jobs early bytes compute wait publish earlyCompute roundTrip'.split()
edges = 'startField startClock startMaster startSlave endField endClock endMaster endSlave'.split()
header = ('scenario policy warm fields elapsed fps gap50 gap95 gap99 stalls '
          'lat50 lat95 lat99 firstMs wasmBytes helperMs pcm rendered underflow dropped '
          'mainBusy videoBusy soundBusy handoffs replays jit').split() + counts + costs + edges + [
    'masterIRQ', 'slaveIRQ', 'commits', 'slaveWork', 'discardClocks', 'leanCommits', 'tooShort', 'planMs'
]
writer = csv.DictWriter(sys.stdout, header, lineterminator='\n')
writer.writeheader()


work = {}
orders = {}
visits = {}


def output(row, sample, before, after):
    scenario, policy = row['scenario'], row['policy']
    orders.setdefault(scenario, []).append(policy)
    boundaries = sample['start'] + sample['end']
    assert boundaries == work.setdefault(scenario, boundaries), (scenario, policy, boundaries)
    row.update(zip(edges, boundaries, strict=True))
    assert row['startField'] == row['warm'] and row['endField'] == row['warm'] + row['fields']
    if not policy:
        assert not after
    else:
        row['helperMs'] = after['startup']
        # look_counts() drains the counters. The other APIs return cumulative totals.
        c = after['counts'] if policy >= 6 else [
            x-y for x, y in zip(after['counts'], before['counts'], strict=True)]
    if policy == 5:
        assert not after['errors'] and not after['counts'][16]
        if scenario in ('cpu-dual', 'timed', 'mixed-dual', 'canvas', 'crt', 'normal'):
            assert c[3] > 0 and c[22] > 0
        row.update(jobs=c[6], commits=c[3], slaveWork=c[22], leanCommits=c[25],
                   conflicts=c[4], discardClocks=c[5], bytes=c[7]+c[10],
                   publish=c[8]/1e6, collectMs=c[9]/1e6)
    elif policy >= 6:
        assert not before['counts'][10] and not c[10]
        if scenario == 'crt' or (scenario == 'timed' and policy == 6):
            assert c[2] > 0 and c[3] > 0
        row.update(jobs=c[1], commits=c[2], slaveWork=c[3], bytes=c[9],
                   publish=c[5]/1e6, collectMs=c[7]/1e6, compute=c[19]/1e6,
                   tooShort=c[11], planMs=c[4]/1e6)
    elif policy:
        assert sum(c[:3]) == visits.setdefault(scenario, sum(c[:3])), (scenario, policy, c[:3])
        row.update(zip(counts, c, strict=True))
        row.update({key: after[key] - before[key] for key in costs})
        assert row['jobs'] == row['conservative'] + row['optimistic']
        assert row['unused'] + row['matched'] == row['issued']
        assert not after['counts'][14] and not after['disabled']
    writer.writerow({key: round(x, 3) if isinstance(x, float) else x for key, x in row.items()})


bench = [json.loads(line) for line in Path('target/bench.jsonl').read_text().splitlines()]
assert len(bench) == 118
for r in bench:
    row = {key: r[key] for key in ('policy', 'warm', 'fields', 'elapsed', 'stalls', 'pcm')}
    row.update(scenario=r['guest'], fps=r['fields'] * 1000 / r['elapsed'], jit=r['regions'][2])
    row.update(zip(('gap50', 'gap95', 'gap99'), r['gap'], strict=True))
    if r['guest'] == 'dma-active':
        if r['policy'] == 3:
            assert r['counts'][1] > 0
        row['masterIRQ'], row['slaveIRQ'] = r['irq']
        assert r['irq'] == [8, 8]
    output(row, r, r.get('prior'), r.get('worker'))

files = sorted(Path('target/player').glob('*.json'))
assert len(files) == 54
settled = {}
for path in files:
    r = json.loads(path.read_bytes())
    w, = r['windows']
    a, b = w.get('before'), w.get('after')
    state = r['final']['settled']
    sound = state['soundTransport']
    canonical = {k: v for k, v in state.items() if k not in ('soundTransport', 'peakPendingFrames')}
    assert canonical == settled.setdefault(r['label'], canonical), path
    row = dict(scenario=r['label'], policy=int(path.stem[-1]), warm=r['warmup'],
               fields=w['fields'], elapsed=w['elapsed'], fps=w['fps'], stalls=w['over33'],
               firstMs=w['first'], wasmBytes=sum(w['memory'].values()) + (b.get('workerBytes', 0) if b else 0),
               handoffs=sound['remote'][0], replays=sound['remote'][2], jit=sound['regions'][2])
    row.update(zip(('gap50', 'gap95', 'gap99'), w['gap'], strict=True))
    row.update(zip(('lat50', 'lat95', 'lat99'), w['latency'], strict=True))
    for key in ('received', 'rendered', 'underflow', 'dropped'):
        row['pcm' if key == 'received' else key] = w['audioAfter'][key] - w['audioBefore'][key]
    for worker, key in zip(('playback', 'video', 'sound'), ('mainBusy', 'videoBusy', 'soundBusy')):
        row[key] = w['busy'].get('/' + worker + '-worker.js')
    output(row, w, a, b)

for name, actual in orders.items():
    expected = [0, 1, 2, 3]
    if name in ('cpu-dual', 'phases', 'conflict'):
        expected.append(4)
    expected.append(5)
    if name in ('timed', 'resident', 'dma-active', 'crt'):
        expected.extend([6, 7])
    assert actual == expected + expected[::-1], name
