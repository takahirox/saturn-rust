"""Check the archived balanced trials and report the two observations per arm."""
import csv
import json
import sys
from statistics import median
from collections import defaultdict
from pathlib import Path

root = Path(sys.argv[1])
arms = "AFDVVDFA"
capacity = defaultdict(list)
for line in (root / 'capacity.jsonl').read_text().splitlines():
    row = json.loads(line)
    name = row['name']
    capacity['timed' if name == 'cpu-dual' and not row['lean'] else name].append(row)


def pairs(rows, key):
    return ' | '.join(f"{float(rows[i][key]):.2f}, {float(rows[7-i][key]):.2f}" for i in range(4))


assert set(capacity) == set((
    'equal restore disjoint partial mixed-equal cpu-dual mixed-dual producer consumer writers '
    'reads dual-poll shared-poll cpu-single slave-raster sh7604 dual-sh2 timed purge boundaries'
).split())
print("guest | main | #412 | address | value | V commits / equal / changed | D rejects")
for name, rows in capacity.items():
    assert ''.join(r['arm'] for r in rows) == arms
    for key in ['state', 'outputs', 'slave', 'warm', 'lean']:
        assert len({r[key] for r in rows}) == 1, (name, key)
    if name in ('purge', 'boundaries'):
        assert rows[0]['warm'] == 12 and rows[0]['lean'] == (name == 'boundaries')
        for key in ('purges', 'dmaCopies', 'interrupts'):
            assert len({r[key] for r in rows}) == 1
            if name == 'boundaries' or key == 'purges':
                assert rows[0][key] > 0
            else:
                assert rows[0][key] == 0
        for r in rows[1:-1]:
            c = r['counts']
            assert c[6] > 0 and c[3] > 0 and c[4] > 0 and 0 < c[22] < r['slave']
            if name == 'boundaries':
                assert c[12] > 0 and c[18] > 0 and c[25] == c[3]
            else:
                assert c[20] > 0 and c[25] == 0
    for r in rows:
        c = r.get('counts')
        if c:
            assert c[16] == 0 and c[3] == r['commits'] <= c[11]
            assert c[22] == r['instructions'] <= r['slave']
            if r['arm'] == 'D':
                assert c[27] == c[28] == 0
            if r['arm'] == 'V':
                assert c[26] == 0 and c[27] <= c[3]
    for d, v in [(rows[2]['counts'], rows[3]['counts']), (rows[5]['counts'], rows[4]['counts'])]:
        if name in ('equal', 'partial', 'mixed-equal'):
            assert d[26] > 0 and d[3] == 0 and v[27] == v[3] > 0
        if name == 'restore':
            assert v[27] > 0 and v[28] > 0
        if name in ('producer', 'shared-poll'):
            assert v[28] > 0 and v[3] == 0
        if name == 'disjoint':
            assert d[3] == v[3] > 0 and v[27] == 0
    v, d = rows[3]['counts'], rows[2]['counts']
    print(name, pairs(rows, 'fps'), f'{v[3]} / {v[27]} / {v[28]}', d[26], sep=' | ')

player = defaultdict(dict)
with (root / 'player.csv').open() as f:
    for row in csv.DictReader(f):
        group, label = row['trial'].rsplit('-',1)
        assert label not in player[group]
        assert int(row['failed']) == 0
        if not group.endswith('-free'):
            assert int(row['rendered']) > 0
        if group.startswith('boundaries-') and label.startswith('B'):
            for key in ('dma', 'irq', 'commits', 'rollback', 'committedInstructions'):
                assert int(row[key]) > 0, (group, label, key)
        player[group][label] = row
assert set(player) == set((
    'mixed-equal-clean mixed-equal-crt mixed-dual-clean mixed-dual-crt cpu-dual-free equal-free '
    'boundaries-clean boundaries-crt'
).split())
for group, trials in player.items():
    assert len(trials) == 8
    rows = [trials[k] for k in 'A1 BF1 BD1 BV1 BV2 BD2 BF2 A2'.split()]
    print(group, pairs(rows, 'fps'), pairs(rows, 'p95'), sep=' | ')


cache = (root / 'cache.txt').read_text().splitlines()
assert ''.join(line[0] for line in cache) == 'SVVS'
for line in cache:
    arm, samples = line.split(' ns ')
    durations, counters = map(json.loads, samples.split(' counters '))
    assert len(durations) == 32 and min(durations) > 0
    if arm == 'V':
        assert counters[3] == counters[4] == counters[14] == 32
        assert counters[5] > 0 and counters[22] > 0 and counters[16] == 0
    else:
        assert not any(counters)
    print('cache', arm, 'median ns', median(durations))
