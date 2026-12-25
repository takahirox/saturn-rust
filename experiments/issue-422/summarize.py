"""Extract measured windows and transport deltas. No local paths or guest bytes."""
import csv
import json
import sys
from pathlib import Path

source = Path(sys.argv[1])
writer = csv.writer(sys.stdout, lineterminator='\n')
writer.writerow(('trial fps p50 p95 p99 max over33ms submit50 submit95 submit99 '
                 'readyMs firstMs rendered underflow drops wasmMiB masterBusy soundBusy videoBusy '
                 'soundJobs handoffs returns replays slaveRetired produced jitRetired workerReady workerWait workerUs '
                 'slices inactive cooldown commits rollback discardedClocks jobs inputBytes '
                 'publishNs receiveNs logBytes predicted dma bus cache writes failed checkpointNs '
                 'irq state unsupported replayNs committedInstructions peakReplyBytes committedClocks lean '
                 'validationNs inputLanes outputLanes own forwarded applyNs').split())
for path in sorted(source.glob('*.json')):
    d = json.loads(path.read_text())
    w, = d['windows']
    a, b = d['before'], d['after']
    def delta(k):
        return b[k]-a[k] if b else 0
    def audio(k):
        return w['audioAfter'][k]-w['audioBefore'][k]
    def busy(name):
        return round(w['busy'].get('/'+name+'-worker.js') or 0, 3)
    counts = [v-a['counters'][i] if i != 23 else v for i,v in enumerate(b['counters'])] if b else [0]*26
    counts += [0] * (32-len(counts))
    assert audio('rendered') > 0 and d['AudioWorklet']
    assert not b or not b['errors']
    if path.name.startswith('mixed-') and d['paced']:
        # The current player can keep remote Sound ownership for the
        # entire window with zero legacy forecast jobs.
        assert busy('sound') > 0 and busy('video') > 0, path
        assert not d['final']['soundTransport']['disabled'], path
        assert d['jit'][13] > d['initial'][13], path
    if 'mixed-overlap' in path.name and '-B' in path.name:
        assert counts[29] and counts[30], path
    if path.name.startswith('dma-irq-') and '-A' not in path.name:
        # Committed work, DMA and IRQ rejections inside the playback window.
        assert b and all(counts[i] > 0 for i in (3, 12, 18)) and not counts[16], path
    writer.writerow([path.stem, *[round(w[k],3) for k in ('fps','p50','p95','p99','max','over33','submissionP50','submissionP95','submissionP99')],
                     *map(round,d['startup']), *map(audio,('rendered','underflow','dropped')),
                     round((sum(x[1] or 0 for x in d['memory']) + (b['peak']+65536 if b else 0))/1048576,2),
                     *map(busy,('playback','sound','video')),d['final']['soundTransport']['jobs'],*[d['jit'][i]-d['initial'][i] for i in (12,13,14,-2,-1,2)],
                     *map(delta,('ready','waits','execution')),*counts])
