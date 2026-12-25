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
                 'tested correct changedPred forwarded changedFwd offers offerNs awaitNs prefix validationNs '
                 'discardedInstructions wrongClocks verifiedPred stale presented draws over20 peakPending early').split())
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
    counts = [v-a['counters'][i] if i != 23 else v for i,v in enumerate(b['counters'])] if b else []
    counts.extend([0]*(40-len(counts)))
    writer.writerow([path.stem, *[round(w[k],3) for k in ('fps','p50','p95','p99','max','over33','submissionP50','submissionP95','submissionP99')],
                     *map(round,d['startup']), *map(audio,('rendered','underflow','dropped')),
                     round((sum(x[1] or 0 for x in d['memory']) + (b['peak']+65536 if b else 0))/1048576,2),
                     *map(busy,('playback','sound','video')),d['final']['soundTransport']['jobs'],*[d['jit'][i]-d['initial'][i] for i in (12,13,14,-2,-1,2)],
                     *map(delta,('ready','waits','execution')),*counts,
                     w['fields'],w['draws'],w['over20'],d['final']['display']['peakPendingFrames'],(b.get('early',0)-a.get('early',0)) if b else 0])
