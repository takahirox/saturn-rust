"""Instrument the loopback player benchmark, leaving both package trees untouched."""
from pathlib import Path
s=Path('scripts/benchmark-player.mjs').read_text()
def edit(old,new):
    global s
    assert s.count(old)==1, old
    s=s.replace(old,new)

edit('const server = createServer((req, res) => {','''
const mode = Number(process.env.MODE);
let playbackSource = assets.get("/playback-worker.js").toString();
if(mode) {
  for(const file of ["link.js","peer.js"]) assets.set("/"+file,await readFile("experiments/lookahead/"+file));
  playbackSource = playbackSource.replace("machine = new Emulator();",
    `machine = new Emulator(); await (await import("./link.js")).connect(); machine.look_mode(${mode});`);
}
playbackSource = playbackSource.replace("const fields = Number(machine.frames());", `
  const fields = Number(machine.frames());
  if(fields === ${warmup} || fields === ${warmup+fixedFields}) {
    self.lookStats = {counts:Array.from(machine.look_counts?.() ?? [],Number),
      remote:[...machine.remote_sound_stats()],replies:sound.pcmReplies,jit:[...machine.region_stats()],peer:self.lookPeerBytes,clocks:machine.peripheral_clocks(),
      master:machine.instruction_count(),slave:machine.slave_instruction_count(),
      generated:machine.audio_generated(),dropped:machine.audio_dropped()};
  }`);
// Stop issuing after the last complete field. Pause still drains both owners.
playbackSource = playbackSource.replace("if (period == null) break;",
  `if (period == null || Number(machine.frames()) >= ${warmup+fixedFields}) break;`);
assets.set("/playback-worker.js",Buffer.from(playbackSource));
const server = createServer((req, res) => {
  res.setHeader("Cross-Origin-Opener-Policy","same-origin");
  res.setHeader("Cross-Origin-Embedder-Policy","require-corp");''')
edit('await page.goto(origin','const launch = performance.now(); await page.goto(origin')
edit('const now = performance.now();\n      if (state.lastDraw','''const now = performance.now();
      state.first ??= now;
      if (state.lastDraw''')
edit('  await playback.click();\n  await page.waitForFunction(() => playbackMeasurement.app.audio','''  const readyMs = performance.now()-launch;
  await page.evaluate(unity=>{
    const s=playbackMeasurement, audio=s.app.audio;
    if(unity) {
      const start=audio.start.bind(audio);
      audio.start=pcm=>start(pcm,false);
    }
    s.click=performance.now();
  },process.env.UNITY==="1");
  await playback.click();
  await page.waitForFunction(() => playbackMeasurement.app.audio''')
# Enter the measurement inside the same presentation callback as the
# warm-up edge, before control crosses back to Playwright.
s=s[:s.index('  progress = setInterval')] + s[s.index('  const windows = [];'):]
edit('async ({ seconds, fixedFields }) => {','''async ({ seconds, fixedFields, warmup }) => {
    const state=playbackMeasurement;
    if(state.fields()<warmup) await new Promise((resolve,reject)=>{
      const timeout=setTimeout(()=>reject(Error("warmup")),60000);
      state.onPresentation=()=>{
        if(state.fields()>=warmup){clearTimeout(timeout);state.onPresentation=null;resolve();}
      };
    });''')
edit('}, { seconds, fixedFields }));','}, { seconds, fixedFields, warmup }));')
edit('p95:p95(gaps)', 'start:before.fields,p50:gaps[Math.ceil(gaps.length*.5)-1],p95:p95(gaps)')
edit('submissionP95:p95(submissions)', 'submissionP50:submissions[Math.ceil(submissions.length*.5)-1],submissionP99:submissions[Math.ceil(submissions.length*.99)-1],submissionP95:p95(submissions)')
edit('soundTransport:producer?.soundTransport', 'canonical:producer, soundTransport:producer?.soundTransport')
edit('  const result = { label,','''  const look = await producer.evaluate(()=>self.lookStats);
  const startup = await page.evaluate(()=>({clickMs:playbackMeasurement.first-playbackMeasurement.click,
    memory:Object.fromEntries(Object.entries(playbackMeasurement.busy).map(([k,v])=>[k,v.wasmBytes]))}));
  assert.equal(windows[0].start,warmup);
  assert(windows[0].audioAfter.rendered> windows[0].audioBefore.rendered);
  assert(look);
  assert.equal(final.canonical.frames,warmup+fixedFields);
  assert.equal(String(final.canonical.clocks),look.clocks);
  look.generated=final.canonical.audioGenerated;
  look.dropped=final.canonical.audioDropped;
  look.settled=createHash("sha256").update(JSON.stringify(
    ["registers","special","instructions","slaveRegisters","slavePc","slaveInstructions",
     "soundPc","soundInstructions","soundRegisters","audioGenerated","audioDropped"]
    .map(k=>final.canonical[k]))).digest("hex");
  if(mode) {
    assert.equal(look.counts[10],0);
    assert.equal(look.counts[2]>0,values.bios.includes("mixed-dual") || (mode===1 && values.bios.includes("cpu-dual")));
  }
  const result = { mode,look,readyMs,startup,unity:process.env.UNITY==="1",label,''')
Path('target/player.mjs').write_text(s)
