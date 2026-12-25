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
const policy = Number(process.env.POLICY);
const path = "/playback-worker.js";
let playback = assets.get(path).toString();
if (policy) {
  const helper = await readFile("experiments/hybrid/helper.js");
  assets.set("/helper.js", helper);
  hashes.helper = createHash("sha256").update(helper).digest("hex");
  playback = playback.replace("machine = new Emulator();",
    `machine = new Emulator();
    self.link = await (await import("./helper.js")).attach(machine, ${policy});`);
}
// Timestamp the same board-to-Canvas interval on both sides.
playback = playback.replace("const beforeField =", "const stamp = performance.timeOrigin + performance.now(); const beforeField =")
  .replace("const identity = { sequence:", "const identity = { stamp, hybrid:self.link && { ...link.stats, counts:Array.from(machine.hybrid_stats()) }, sequence:");
playback = playback.replace("soundTransport: { ...sound.stats", "soundTransport: { remote:Array.from(machine.remote_sound_stats()), regions:Array.from(machine.region_stats()), ...sound.stats");
assets.set(path,Buffer.from(playback));
const server = createServer''')
hook('res.end(assets.get(file));', '''res.setHeader("Cross-Origin-Opener-Policy","same-origin");
  res.setHeader("Cross-Origin-Embedder-Policy","require-corp");
  res.end(assets.get(file));''')
hook('draws:0, events:', 'latencies:[], draws:0, events:')
hook('present(packet);', '''present(packet);
        state.first ??= performance.now();
        state.hybrid = packet.hybrid;
        state.latencies.push(performance.timeOrigin + performance.now() - packet.stamp);''')
hook('busy:structuredClone(s.busy)', 'hybrid:s.hybrid, busy:structuredClone(s.busy)')
hook('return { elapsed,fields:', '''const latency = s.latencies.slice(before.submissions).sort((a,b)=>a-b);
    const quantiles = samples => [.50,.95,.99].map(q=>samples[Math.ceil(q*samples.length)-1]);
    return { first:s.first, before:before.hybrid, after:s.hybrid, gap:quantiles(gaps), latency:quantiles(latency),
      memory:Object.fromEntries(Object.entries(s.busy).map(([worker,x])=>[worker,x.wasmBytes])),
      elapsed,fields:''')
hook('final.soundTransport?.jobs > 0', 'final.soundTransport?.remote[0] > 0 && final.soundTransport.remote[2] === 0')
hook('console.log(JSON.stringify(result,null,2));', '''
  for (const w of windows) {
    assert(w.audioAfter.rendered > w.audioBefore.rendered && w.latency.every(Number.isFinite));
    if (policy) assert(w.after && !w.after.disabled && w.after.timeouts === 0);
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
    for i, policy in enumerate([0, 1, 2, 3, 3, 2, 1, 0]):
        print(name, i, policy, flush=True)
        args = ['node', str(script), '--label', name, '--web', 'target/lab/web' if policy else 'target/base',
                '--bios', f'target/guests/{guest}.bin', '--warmup', str(warm), '--fields', str(fields),
                '--runs', '1', '--display-filter', display, '--throttle', str(throttle)]
        if guest.startswith('mixed'):
            args.append('--expect-sound-worker')
        data = subprocess.check_output(args, env=dict(os.environ, POLICY=str(policy), UNITY=str(unity)))
        (results / f'{name}-{i}-{policy}.json').write_bytes(data)
