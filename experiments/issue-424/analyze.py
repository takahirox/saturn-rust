"""Summarize first external observations, grouping by producer word and site."""
from collections import defaultdict
import csv
import subprocess
import sys

out = csv.writer(sys.stdout, lineterminator="\n")
out.writerow("guest pc address width firstEnd lastEnd minLead maxLead loads own repeated first changed comparable last stride period2".split())
for guest in "stable stride alternate random dependent producer shared-poll reads consumer writers".split():
    trace = subprocess.check_output([sys.argv[1], f"{sys.argv[2]}/{guest}.bin"], text=True)
    history = defaultdict(list)
    rows = {}
    end = None
    for line in trace.splitlines():
        t, issue, pc, a, w, write, old, value = line.split()
        t, issue, old, value = map(int, (t, issue, old, value))
        if t != end:
            end, own, seen = t, set(), set()
        word = (a, w)
        if int(write):
            own.add(word)
            continue
        key = (pc, a, w)
        lead = t - issue
        row = rows.setdefault(key, [t, t, lead, lead] + [0]*9)
        row[1:4] = [t, min(lead,row[2]), max(lead,row[3])]
        row[4] += 1
        if word in own:
            row[5] += 1
        elif word in seen:
            row[6] += 1
        else:
            seen.add(word)
            row[7] += 1
            row[8] += value != old
            h = history[word]
            if len(h) >= 2:
                row[9] += 1
                row[10] += h[-1] == value
                row[11] += (2*h[-1]-h[-2]) % (1 << (8*int(w))) == value
                row[12] += h[-2] == value
            h.append(value)
    for key, row in sorted(rows.items()):
        out.writerow([guest, *key, *row])
