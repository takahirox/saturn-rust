#!/usr/bin/env python3
"""Instrument the served copies of the production benchmark. Run at repo root."""
from pathlib import Path
import os
import subprocess
import sys

source = Path('scripts/benchmark-player.mjs').read_text()


def hook(old, new):
    global source
    assert source.count(old) == 1, old
    source = source.replace(old, new)


hook('const server = createServer', '''
import { helpers, instrument, packageName } from "../experiments/hybrid/policies.mjs";
const policy = Number(process.env.POLICY);
const path = "/playback-worker.js";
await helpers(assets, packageName(policy));
let playback = instrument(assets.get(path).toString(), policy);
// The identity travels with the pixels even when video and Sound run ahead.
playback = playback.replace("const beforeField =", "const stamp = performance.timeOrigin + performance.now(); const beforeField =")
  .replace("const identity = { sequence:", `
    const edge = fields === ${warmup} || fields === ${warmup + fixedFields} ? {
      work:[fields, clocks, machine.instruction_count(), machine.slave_instruction_count()],
      policy:self.samplePolicy()
    } : null;
    const identity = { stamp, edge, sequence:`)
  .replace("if (period == null) break;", `if (period == null || Number(machine.frames()) >= ${warmup + fixedFields}) break;`)
  .replace("soundTransport: { ...sound.stats", "soundTransport: { remote:Array.from(machine.remote_sound_stats()), regions:Array.from(machine.region_stats()), ...sound.stats");
assets.set(path,Buffer.from(playback));
const server = createServer''')
hook('res.end(assets.get(file));', '''res.setHeader("Cross-Origin-Opener-Policy","same-origin");
  res.setHeader("Cross-Origin-Embedder-Policy","require-corp");
  res.end(assets.get(file));''')
hook('draws:0, events:', 'latencies:[], edges:[], draws:0, events:')
hook('present(packet);', '''present(packet);
        state.first ??= performance.now();
        state.latencies.push(performance.timeOrigin + performance.now() - packet.stamp);''')
hook('        presented();', '''        presented();
        if (packet.edge) state.edges.push({
          ...packet.edge, time:state.lastDraw, audio:{...app.audio.stats},
          gaps:state.gaps.length, submissions:state.submissions.length,
          busy:structuredClone(state.busy), draws:state.draws,
          gpuDraws:state.gpuDraws, uploads:state.uploads
        });''')
# Poll only for completion. Both samples are taken synchronously inside onFrame.
source = source[:source.index('  progress = setInterval')] + '''
  await page.waitForFunction(() => playbackMeasurement.edges.length === 2 ||
    document.getElementById("error").textContent, null, {timeout:120000});
  assert.equal(await page.locator("#error").textContent(), "");
  const windows = [await page.evaluate(() => {
    const s = playbackMeasurement, [a,b] = s.edges;
    const fields = b.work[0] - a.work[0], elapsed = b.time - a.time;
    const gaps = s.gaps.slice(a.gaps,b.gaps).sort((x,y)=>x-y);
    const latency = s.latencies.slice(a.submissions,b.submissions).sort((x,y)=>x-y);
    if (gaps.length !== fields || latency.length !== fields) throw Error("Missing presentation");
    const quantiles = samples => [.50,.95,.99].map(q=>samples[Math.ceil(q*samples.length)-1]);
    return { first:s.first, before:a.policy, after:b.policy, start:a.work, end:b.work,
      gap:quantiles(gaps), latency:quantiles(latency), over33:gaps.filter(x=>x>33.4).length,
      memory:Object.fromEntries(Object.entries(b.busy).map(([worker,x])=>[worker,x.wasmBytes])),
      busy:Object.fromEntries(Object.entries(b.busy).map(([worker,x])=>{
        const y = a.busy[worker];
        return [worker, y && x.at > y.at ? (x.busy-y.busy)/(x.at-y.at) : null];
      })),
      elapsed, fields, fps:1000*fields/elapsed, draws:b.draws-a.draws,
      gpuDraws:b.gpuDraws-a.gpuDraws, uploads:b.uploads-a.uploads,
      audioBefore:a.audio, audioAfter:b.audio };
  })];
''' + source[source.index('  await playback.click();', source.index('  const windows = [];')):]
hook('soundTransport:producer?.soundTransport', 'settled:producer, soundTransport:producer?.soundTransport')
hook('final.soundTransport?.jobs > 0', 'final.soundTransport?.remote[0] > 0 && final.soundTransport.remote[2] === 0')
hook('console.log(JSON.stringify(result,null,2));', '''
  for (const w of windows) {
    assert(w.audioAfter.rendered > w.audioBefore.rendered && w.latency.every(Number.isFinite));
    assert.equal(w.start[0],warmup);
    assert.equal(w.end[0],warmup+fixedFields);
    const m = final.settled;
    assert.deepEqual(w.end,[m.frames,m.clocks,m.instructions,m.slaveInstructions]);
    if (policy) assert(w.after && !w.after.disabled && !w.after.timeouts && !w.after.errors);
  }
  console.log(JSON.stringify(result));''')
# BIOS normally enables the player's time stretcher. Also measure unity
# with exactly the Worklet's ordinary no-stretch start option.
hook('await playback.click();\n  await page.waitForFunction(() => playbackMeasurement.app.audio', '''
  if (process.env.UNITY === "1") await page.evaluate(() => {
    const audio = playbackMeasurement.app.audio;
    const start = audio.start.bind(audio);
    audio.start = samples => start(samples, false);
  });
  await playback.click();
  await page.waitForFunction(() => playbackMeasurement.app.audio''')

script = Path('target/player.mjs')
script.write_text(source)
results = Path('target/player')
results.mkdir(exist_ok=True)
scenarios = {
    # guest, filter, throttle, unity, warmup, fields
    'canvas': ('mixed-dual', 'clean', 1, 1, 12, 48),
    'crt': ('mixed-dual', 'rgb', 1, 1, 72, 96),
    'normal': ('mixed-dual', 'rgb', 1, 0, 12, 48),
    'single': ('mixed-single', 'clean', 1, 1, 12, 48),
    'overload': ('phases', 'rgb', 3, 1, 12, 48),
}
for name in sys.argv[1:] or scenarios:
    guest, display, throttle, unity, warm, fields = scenarios[name]
    order = [0, 1, 2, 3, 5]
    if name == 'crt':
        order.extend([6, 7])
    for i, policy in enumerate(order + order[::-1]):
        print(name, i, policy, flush=True)
        web = {0: 'base', 5: 'opt/web', 6: 'look/web', 7: 'look/web'}.get(policy, 'lab/web')
        args = ['node', str(script), '--label', name, '--web', f'target/{web}',
                '--bios', f'target/guests/{guest}.bin', '--warmup', str(warm), '--fields', str(fields),
                '--runs', '1', '--display-filter', display, '--throttle', str(throttle)]
        if guest.startswith('mixed'):
            args.append('--expect-sound-worker')
        data = subprocess.check_output(args, env=dict(os.environ, POLICY=str(policy), UNITY=str(unity)))
        (results / f'{name}-{i:02}-{policy}.json').write_bytes(data)
