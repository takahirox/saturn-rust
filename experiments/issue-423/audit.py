"""Check the archived balanced trials and report the two observations per arm."""
import csv
import json
import sys
from collections import defaultdict
from pathlib import Path

root = Path(sys.argv[1])
arms = "AFDVVDFA"
capacity = defaultdict(list)
for line in (root / 'capacity.jsonl').read_text().splitlines():
    row = json.loads(line)
    capacity[row['name'] if row['lean'] else 'timed'].append(row)


def pairs(rows, key):
    return ' | '.join(f"{float(rows[i][key]):.2f}, {float(rows[7-i][key]):.2f}" for i in range(4))


assert set(capacity) == set((
    'equal restore disjoint partial mixed-equal cpu-dual mixed-dual producer consumer writers '
    'reads dual-poll shared-poll cpu-single slave-raster sh7604 dual-sh2 timed'
).split())
print("guest | main | #412 | address | value | V commits / equal / changed | D rejects")
for name, rows in capacity.items():
    assert ''.join(r['arm'] for r in rows) == arms
    for key in ['state', 'outputs', 'slave', 'warm', 'lean']:
        assert len({r[key] for r in rows}) == 1, (name, key)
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
        player[group][label] = row
assert set(player) == set((
    'mixed-equal-clean mixed-equal-crt mixed-dual-clean mixed-dual-crt cpu-dual-free equal-free'
).split())
for group, trials in player.items():
    assert len(trials) == 8
    rows = [trials[k] for k in 'A1 BF1 BD1 BV1 BV2 BD2 BF2 A2'.split()]
    print(group, pairs(rows, 'fps'), pairs(rows, 'p95'), sep=' | ')
