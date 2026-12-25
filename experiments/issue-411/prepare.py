"""Generate isolated copies of the production player and benchmark."""
from pathlib import Path
import shutil

out = Path("target/411")
here = Path(__file__).parent
graph = (here / "graph.mjs").read_text()


def edit(path, old, new):
    text = path.read_text()
    assert text.count(old) == 1, (path, old)
    path.write_text(text.replace(old, new))


for variant in "AB":
    root = out / variant
    root.mkdir(exist_ok=True)
    for file in Path("web").iterdir():
        if file.suffix in [".js", ".css", ".html"]:
            shutil.copy(file, root)
    sound = root / "sound-client.js"
    video = root / "video-render-client.js"
    board = root / "playback-worker.js"
    if variant == "B":
        sound.write_text(graph + sound.read_text())
        edit(sound, "async advanceRelaxedField(onYield) {", """async advanceRelaxedField(onYield) {
    const schedule = fieldGraph(this.machine, records =>
      this.worker.postMessage({type:"remote-records", records}, [records.buffer]));""")
        edit(sound, "this.postRemoteRecords();\n        if (progress === 0) return;\n        onYield?.();",
             "const released = schedule(progress);\n        if (progress === 0) return;")
    # Uninstrumented copy for correctness tests.
    shutil.copy(sound, out / (variant + ".js"))
    # Both arms use the same telemetry. Worker intervals share a time origin.
    edit(board, "let reportedVideoError", """self.trace411 = { board:[], sound:[], video:[], fields:[] };
let reportedVideoError""")
    edit(board, "const beforeField =", """const started411 = performance.timeOrigin + performance.now();
  self.field411 = Number(machine.frames()) + 1;
  const beforeField =""")
    edit(board, "const pcm = machine.audio_samples(PCM_PACKET_FRAMES);\n  const id",
         """self.trace411.fields.push([self.field411, started411, performance.timeOrigin + performance.now()]);
  const pcm = machine.audio_samples(PCM_PACKET_FRAMES);
  const id""")
    edit(board, "coreHashes:", """jit411: [...machine.region_stats()].slice(0,3), lean411: machine.lean_cpu(),
    remote411: [...machine.remote_sound_stats()], bytes411: video.postedBytes,
    coreHashes:""")
    edit(sound, "const progress = m.advance_remote_sound_field();",
         """self.node411 = self.trace411.board.length;
        const start411 = performance.now();
        const progress = m.advance_remote_sound_field();
        const end411 = performance.now();""")
    marker = "if (progress === 0) return;"
    edit(sound, marker,
         """self.trace411.board.push([self.field411, performance.timeOrigin + start411,
          performance.timeOrigin + end411, progress, performance.now() - end411, """
         + ("false" if variant == "A" else "released") + "]);\n        " + marker)
    if variant == "A":
        edit(sound, "onYield?.();", """const at411 = performance.now();
        onYield?.();
        self.trace411.board.at(-1)[4] += performance.now() - at411;""")
    edit(sound, 'type: "remote-records", records' if variant == "A" else 'type:"remote-records", records',
         'type:"remote-records", records, field411:self.field411, node411:self.node411, sent411:performance.timeOrigin+performance.now()')
    edit(sound, 'if (data.type === "remote-pcm") {',
         'if (data.spans411) self.trace411.sound.push(...data.spans411);\n    if (data.type === "remote-pcm") {')
    owner = root / "sound-worker.js"
    edit(owner, "let remote =", "const spans411 = [];\nlet remote =")
    edit(owner, "remote.receive(data.records);", """const start = performance.timeOrigin + performance.now();
      remote.receive(data.records);
      spans411.push([data.field411, start, performance.timeOrigin + performance.now(), data.sent411, data.records.length, data.node411]);""")
    for kind in ["remote-pcm", "remote-state"]:
        edit(owner, f'type:"{kind}",', f'type:"{kind}",spans411:spans411.splice(0),')
    edit(video, 'type: "chunk",', 'type: "chunk", field411:self.field411, node411:self.node411, sent411:performance.timeOrigin+performance.now(),')
    edit(video, "this.replayMs = data.replayMs;", """self.trace411.video.push(...data.spans411);
        this.replayMs = data.replayMs;""")
    renderer = root / "video-worker.js"
    edit(renderer, "let replayMs =", "const spans411 = [];\nlet replayMs =")
    edit(renderer, "replayMs += performance.now() - start;", """replayMs += performance.now() - start;
      spans411.push([data.field411, performance.timeOrigin+start, performance.timeOrigin+performance.now(),
        data.sent411, data.bytes.length, data.node411]);""")
    edit(renderer, "replayMs, chunks:", "spans411:spans411.splice(0), replayMs, chunks:")

bench = out / "bench.mjs"
shutil.copy("scripts/benchmark-player.mjs", bench)
edit(bench, "state.lastDraw = now;", """state.first ??= now;
      (state.drawTime ??= [null])[state.fields()] = performance.timeOrigin + now;
      if (state.fields() === state.warmup) state.atWarmup = {
        audio:{...state.app.audio.stats}, busy:structuredClone(state.busy), ticks:state.ticks,
        allocations:state.allocations, uploadBytes:state.uploadBytes, frameBytes:state.frameBytes,
        gpuDraws:state.gpuDraws, uploads:state.uploads
      };
      state.lastDraw = now;""")
# Capacity run only. Queue full PCM packets outside the Worklet credit
# loop and wait for delivery after stopping the producer.
edit(bench, "  await playback.click();\n  await page.waitForFunction(() => playbackMeasurement.app.audio", """  await page.evaluate(({unpaced,warmup}) => {
    const s = playbackMeasurement, client = s.app.emulator.client;
    s.warmup = warmup;
    if (unpaced) {
      const play = client.play.bind(client), deliver = client.onAudio;
      client.play = () => play({paced:false});
      s.delivery = Promise.resolve();
      client.onAudio = packet => { s.delivery = s.delivery.then(() => deliver(packet)); };
    }
    s.start = performance.now();
  }, {unpaced:values.unpaced,warmup});
  await playback.click();
  await page.waitForFunction(() => playbackMeasurement.app.audio""")
a = bench.read_text()
bench.write_text(a[:a.index("  if (values.unpaced)")] + a[a.index("  progress = setInterval"):])
# Use the exact warm-up draw even if several more arrived during Playwright's wait.

edit(bench, "    const end = await new Promise", """    if (s.fields() >= warmup + fixedFields) throw Error("measurement started too late");
    before.time = s.first + s.gaps.slice(0,warmup-1).reduce((a,b)=>a+b,0);
    const excess = before.fields - warmup;
    for (const key of ["fields","gaps","submissions","draws"]) before[key] -= excess;
    Object.assign(audio,s.atWarmup.audio);
    Object.assign(before,s.atWarmup);
    const end = await new Promise""")
edit(bench, "async ({ seconds, fixedFields })", "async ({ seconds, fixedFields, warmup })")
edit(bench, "}, { seconds, fixedFields }));", """}, { seconds, fixedFields, warmup }));
  if (values.unpaced) await page.evaluate(async () => {
    const s = playbackMeasurement;
    await s.app.emulator.client.pause();
    await s.delivery;
  });""")
edit(bench, "p95:p95(gaps)", "p50:gaps[Math.ceil(gaps.length*.5)-1],p95:p95(gaps)")
edit(bench, "return {fields:s.fields(),draws:s.draws,inputEvents:", """return {startup:s.first-s.start, jit:producer.jit411, lean:producer.lean411,
      remote:producer.remote411, videoBytes:producer.bytes411, drawTime:s.drawTime,
      memory:Object.fromEntries(Object.entries(s.busy).map(([name,d])=>[name,d.wasmBytes])),
      fields:s.fields(),draws:s.draws,inputEvents:""")
edit(bench, "const result = { label,", """const trace = await producer.evaluate(() => self.trace411);
  const result = { trace, label,""")

edit(bench, "console.log(JSON.stringify(result,null,2));", """await page.close();
  console.log(JSON.stringify(result));""")
# Supplemental unity-rate check, without the custom BIOS reserve adjustment.
edit(bench, "s.warmup = warmup;", """s.warmup = warmup;
    if (unity) {
      const audio = s.app.audio, start = audio.start.bind(audio);
      audio.start = samples => start(samples, false);
    }""")
edit(bench, "page.evaluate(({unpaced,warmup})", "page.evaluate(({unpaced,warmup,unity})")
edit(bench, "{unpaced:values.unpaced,warmup}", "{unpaced:values.unpaced,warmup,unity:process.env.UNITY === '1'}")
