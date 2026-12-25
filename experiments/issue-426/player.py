"""Add per-window path counters to the archived player summary."""
import json
import subprocess
import sys
from pathlib import Path

source = Path(sys.argv[1])
rows = subprocess.check_output([sys.executable, 'experiments/issue-412/summarize.py',
                                str(source)], text=True).splitlines()
print(rows[0] + ',isolated,fields,draws,elapsed,other,batches,loops,instructions,clocks,loads,knownMiss,learning,queuedBefore,queuedAfter')
for row in rows[1:]:
    data = json.loads((source / (row.split(',')[0] + '.json')).read_text())
    window, = data['windows']
    print(row, int(data['isolated']), window['fields'], window['draws'],
          round(window['elapsed'], 3), *(data['poll'] or [0] * 8),
          window['audioBefore']['queued'], window['audioAfter']['queued'], sep=',')
