"""Measure frozen packages. Run one suite at a time from repository root."""
import json
import os
from pathlib import Path
import subprocess
import sys

out = Path('target/results')
out.mkdir(exist_ok=True)
env = dict(os.environ, BROWSER_CHANNEL='chrome')
order = [0, 2, 1, 1, 2, 0]
guests = ['cpu-dual', 'cpu-single', 'handshake', 'mixed-dual', 'dual-poll']
suite = sys.argv[1]
with (out / (suite+'.jsonl')).open('w') as log:
    def record(result):
        log.write(json.dumps(result, separators=(',', ':'))+'\n')
        log.flush()

    if suite == 'native':
        for guest in guests:
            checks = None
            for mode in order:
                binary = 'target/B/target/release/examples/lookahead' if mode else 'target/native-A'
                lines = subprocess.check_output(
                    [binary, '6', '30', f'target/guests/{guest}.bin'],
                    text=True, env=dict(env, MODE=str(mode))).splitlines()
                stats = json.loads(lines[0]) if mode else []
                _, fps, *data = lines[-1].split()
                checks = checks or data[3:]
                assert checks == data[3:], (guest, mode, checks, data)
                if mode:
                    assert not stats[10] and bool(stats[2]) == (guest == 'cpu-dual'), stats
                record(dict(guest=guest, mode=mode, fps=float(fps), ms=list(map(float,data[:3])),
                            stats=stats, checks=checks))
    elif suite == 'player':
        for guest, display, unity in [
            ('cpu-dual','clean',1), ('mixed-dual','rgb',1), ('cpu-single','clean',1),
            ('handshake','clean',1), ('mixed-dual','clean',0)
        ]:
            checks = None
            for mode in order if guest.endswith('-dual') and unity else [0,2,2,0]:
                web = 'target/B/web' if mode else 'target/A'
                r = json.loads(subprocess.check_output([
                    'node','target/player.mjs','--web',web,'--bios',f'target/guests/{guest}.bin',
                    '--warmup','72','--fields','60','--runs','1','--display-filter',display,
                ], env=dict(env, MODE=str(mode), UNITY=str(unity))))
                signature = [r['look'][k] for k in ['master','slave','clocks','generated','dropped','settled']]
                checks = checks or signature
                assert signature == checks, (guest, mode, signature, checks)
                w = r['windows'][0]
                record(dict(guest=guest, mode=mode, display=display, unity=unity,
                            ready=r['readyMs'],startup=r['startup'],look=r['look'],
                            sound=r['final']['soundTransport'], fps=w['fps'],
                            ms=[w['p50'],w['p95'],w['p99']], stalls=w['over33'],
                            submit=[w[k] for k in ['submissionP50','submissionP95','submissionP99']],
                            busy=w['busy'], gpu=w['gpuDraws'],
                            audio={k:w['audioAfter'][k]-w['audioBefore'][k] for k in
                                   ['received','rendered','underflow','dropped']}))
    else:
        assert suite in ['verify','wasm']
        subprocess.run(['node','experiments/lookahead/compare.mjs','--'+suite],
                       stdout=log, env=env, check=True)
