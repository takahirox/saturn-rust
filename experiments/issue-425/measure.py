"""Run from the repository root with the three frozen packages in target/."""
import csv
import hashlib
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path('target').resolve()
TRIALS = ROOT / 'trials'
TRIALS.mkdir(exist_ok=True)
SPECS = """cpu-dual/free mixed-dual/free cpu-single/free reads/free producer/free
consumer/free writers/free dual-poll/free shared-poll/free cpu-dual/timed
sh7604/timed slave-raster/timed jit-dual/jit mixed-dual/clean mixed-dual/crt
shared-poll/clean shared-poll/crt""".split()
HEAD = """trial warm fields fps p50 p95 p99 max over33ms submit50 submit95 submit99
readyMs firstMs rendered underflow drops wasmMiB masterBusy soundBusy videoBusy
soundJobs handoffs returns replays slaveRetired produced jitRetired workerReady workerWait workerUs
slices inactive cooldown commits rollback discardedClocks jobs inputBytes
publishNs receiveNs logBytes predicted dma bus cache writes failed checkpointNs
irq state unsupported replayNs committedInstructions peakReplyBytes committedClocks lean
held yielded fieldsParked reused reusedClocks cancelled discardNs decodeNs requestDecodeNs
encodeNs quarantine obsoleteClocks validationNs applyNs copyMs waitMs obsolete bytesPerInstruction""".split()


def run(spec):
    guest, mode = spec.split('/')
    paced = mode in ('clean', 'crt')
    for label in ('A1', 'B1', 'C1', 'C2', 'B2', 'A2'):
        path = TRIALS / f'{guest}-{mode}-{label}.json'
        if path.exists():
            continue
        print(path.name, file=sys.stderr, flush=True)
        cwd = ROOT / ('lab' if label.startswith('C') else 'frozen')
        web = ROOT / 'base' if label.startswith('A') else cwd / 'web'
        flags = ['--display-filter', 'rgb' if mode == 'crt' else 'clean'] if paced else ['--unpaced']
        if mode == 'timed':
            flags.extend(['--cpu', 'timed'])
        result = subprocess.check_output([
            'node', 'scripts/benchmark-player.mjs', '--web', web,
            '--bios', ROOT / 'guests' / (guest + '.bin'), '--runs', '1',
            '--label', label.replace('C', 'B'), '--fields', '128' if paced else '32',
            '--warmup', '80' if mode == 'jit' else '12', *flags], cwd=cwd, timeout=300)
        d = json.loads(result)
        if guest in ('mixed-dual', 'jit-dual'):
            # The legacy soundTransport.jobs counter excludes interval ownership.
            assert not d['final']['soundTransport']['disabled']
            assert d['jit'][13] > 0 and d['windows'][0]['audioAfter']['rendered'] > 0
        path.write_bytes(result)


def summarize():
    writer = csv.writer(sys.stdout, lineterminator='\n')
    writer.writerow(HEAD)
    hashes = {}
    for path in sorted(TRIALS.glob('*.json')):
        d = json.loads(path.read_text())
        arm = path.stem.split('-')[-1][0]
        meta = dict(browser=d['browser'], hashes=d['hashes'])
        assert hashes.setdefault(arm, meta) == meta
        w, = d['windows']
        a, b = d['before'], d['after']
        assert w['fields'] == w['draws'] == d['fixedFields'] and d['AudioWorklet']
        assert bool(b) == (arm != 'A')

        def delta(k):
            return round(b[k] - a[k], 4) if b and k in b else ''

        def audio(k):
            return w['audioAfter'][k] - w['audioBefore'][k]

        def busy(name):
            return round(w['busy'].get('/' + name + '-worker.js') or 0, 3)

        counts = [v - a['counters'][i] if i != 23 else v
                  for i, v in enumerate(b['counters'])] if b else [''] * 26
        cost = round((counts[7] + counts[10]) / counts[22], 4) if counts[22] else ''
        row = [path.stem, d['warmup'], w['fields'],
               *[round(w[k], 3) for k in ('fps', 'p50', 'p95', 'p99', 'max', 'over33',
                                          'submissionP50', 'submissionP95', 'submissionP99')],
               *map(round, d['startup']), *map(audio, ('rendered', 'underflow', 'dropped')),
               round((sum(x[1] or 0 for x in d['memory']) + (b['peak']+65536 if b else 0))/1048576, 2),
               *map(busy, ('playback', 'sound', 'video')), d['final']['soundTransport']['jobs'],
               *[d['jit'][i]-d['initial'][i] for i in (12, 13, 14, -2, -1, 2)],
               *map(delta, ('ready', 'waits', 'execution')), *counts, *(['']*(40-len(counts))),
               *map(delta, ('copyMs', 'waitMs', 'obsolete')), cost]
        assert len(row) == len(HEAD)
        writer.writerow(row)
    hashes['guests'] = {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                        for p in sorted((ROOT / 'guests').glob('*.bin'))}
    (TRIALS.parent / 'hashes.json').write_text(json.dumps(hashes, indent=2) + '\n')


if __name__ == '__main__':
    if sys.argv[1:] == ['--csv']:
        summarize()
    else:
        failed = []
        for item in sys.argv[1:] or SPECS:
            try:
                run(item)
            except (subprocess.SubprocessError, AssertionError) as error:
                print(item, type(error).__name__, file=sys.stderr)
                failed.append(item)
        if failed:
            sys.exit(f'Incomplete comparisons: {failed}')
