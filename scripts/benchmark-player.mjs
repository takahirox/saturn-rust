import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { parseArgs } from "node:util";
import { createServer } from "node:http";
import { once } from "node:events";
import { createHash } from "node:crypto";
import { resolve } from "node:path";
import { chromium } from "playwright";

// Measures the actual static player, including Canvas and a real AudioWorklet.
// Original firmware by default; optional authorized local inputs are never served.
const {values} = parseArgs({options:{
  web:{type:"string",default:"web"},pkg:{type:"string"},bios:{type:"string"},disc:{type:"string"},
  track:{type:"string",multiple:true},buttons:{type:"string"},warmup:{type:"string",default:"120"},
  seconds:{type:"string",default:"5"},runs:{type:"string",default:"6"},capture:{type:"string"},
  fields:{type:"string"},"display-filter":{type:"string"},
  "min-colors":{type:"string",default:"1"},label:{type:"string",default:"player"},
  unpaced:{type:"boolean",default:false},throttle:{type:"string",default:"1"},gpu:{type:"boolean",default:false},"expect-sound-worker":{type:"boolean",default:false},
  // "timed" keeps the SH-2 cache and bus models the player drops by default.
  cpu:{type:"string"}, states:{type:"boolean",default:false}, "scsp-checkpoints":{type:"boolean"},
  // The page is cross-origin isolated as the deployed player is by default;
  // this measures the message paths of a page that is not.
  "not-isolated":{type:"boolean",default:false},
}});
const scspCheckpoints = values["scsp-checkpoints"];
if (scspCheckpoints) {
  assert(!values.bios && !values.disc, "The checkpoint regression uses the original scsp-clock guest");
  values.states = true;
  // Include startup, two periodic saves a full interval apart and Pause.
  values.seconds = "31";
  values.runs = "2";
}
const web = resolve(values.web), pkg = resolve(values.pkg ?? web + "/pkg"), label = values.label;
const warmup = Number(values.warmup), seconds = Number(values.seconds), runs = Number(values.runs), minColors = Number(values["min-colors"]);
const throttle = Number(values.throttle);
assert(Number.isFinite(throttle) && throttle >= 1, "throttle must be a CPU slowdown factor of at least 1");
const fixedFields = values.fields === undefined ? null : Number(values.fields);
assert(fixedFields === null || (Number.isSafeInteger(fixedFields) && fixedFields > 0), "fields must be a positive integer");
assert(values["display-filter"] === undefined || ["clean", "composite", "s-video", "rgb"].includes(values["display-filter"]));
assert(Number.isSafeInteger(warmup) && warmup >= 0, "warmup must be a nonnegative field count");
assert(Number.isFinite(seconds) && seconds > 0 && seconds <= 60, "seconds must be in (0,60]");
assert(Number.isSafeInteger(runs) && runs > 0 && runs <= 100, "runs must be in [1,100]");
assert(Number.isSafeInteger(minColors) && minColors > 0, "min-colors must be positive");
assert(!values.track?.length || values.disc?.toLowerCase().endsWith(".cue"), "tracks require a CUE disc");
let bios = values.bios ? resolve(values.bios) : null;
if (!bios && !values.disc) {
  const buffer = Buffer.alloc(524288);
  const fixture = scspCheckpoints ? "tests/fixtures/scsp-clock.hex" : "examples/runtime-loop.hex";
  for (const line of (await readFile(fixture, "utf8")).split(/\r?\n/)) {
    if (!line.trim() || line.startsWith("#")) continue;
    const [at,...words] = line.trim().split(/\s+/).map(value=>parseInt(value,16));
    words.forEach((word,i)=>buffer.writeUInt16BE(word,at+i*2));
  }
  bios = {name:scspCheckpoints ? "scsp-clock.bin" : "original-runtime-loop.bin",mimeType:"application/octet-stream",buffer};
}
const events = values.buttons ? (await readFile(values.buttons,"utf8")).split(/\r?\n/).filter(line=>line.trim()&&!line.startsWith("#")).map(line=>{
  const [field,mask,extra] = line.trim().split(/\s+/), event = [Number(field),parseInt(mask,16)];
  assert(extra===undefined && Number.isSafeInteger(event[0]) && event[0]>=0 && Number.isInteger(event[1]) && event[1]>=0 && event[1]<=0x1fff,"invalid controller event");
  return event;
}) : [];
assert(events.every((event,i)=>!i||event[0]>events[i-1][0]),"controller fields must increase");
const assets = new Map(), hashes = {};
for (const file of ["index.html", "style.css", "app.js", "bios-library.js", "disc-library.js", "joystick.js", "player-settings.js", "screen-wake-lock.js", "crt-display.js", "gpu-display.js", "audio.js", "audio-worklet.js", "video-render-client.js", "video-worker.js", "worker-emulator.js", "playback-client.js", "playback-worker.js", "console-saves.js", "sound-client.js", "sound-worker.js", "shared-ring.js"]) {
  try { const bytes = await readFile(web + "/" + file); assets.set("/" + file, bytes); hashes[file] = createHash("sha256").update(bytes).digest("hex"); }
  catch (error) { if (error.code !== "ENOENT" || !["bios-library.js", "disc-library.js", "joystick.js", "player-settings.js", "screen-wake-lock.js", "crt-display.js", "gpu-display.js", "worker-emulator.js", "playback-client.js", "playback-worker.js", "console-saves.js", "sound-client.js", "sound-worker.js", "shared-ring.js"].includes(file)) throw error; }
}
for (const file of ["saturn_rust.js", "saturn_rust_bg.wasm", "saturn_rust_compatible_bg.wasm"]) {
  try {
    const bytes = await readFile(pkg + "/" + file); assets.set("/pkg/" + file, bytes); hashes[file] = createHash("sha256").update(bytes).digest("hex");
  } catch (error) {
    if (file !== "saturn_rust_compatible_bg.wasm" || error.code !== "ENOENT") throw error;
  }
}
{
  // Approximate a slower phone CPU inside the Workers: time every outermost
  // Wasm export call and busy-wait for (throttle - 1) times its duration.
  // Debt accumulates so coarse Worker timers stay unbiased on average.
  // Each Worker also reports its busy time (Wasm calls plus the wait) so a
  // window shows which thread limits playback.
  const prelude = `{
    const factor = ${throttle - 1}; let depth = 0, debt = 0, busy = 0;
    let memory;
    const channel = new BroadcastChannel("benchmark-busy");
    setInterval(() => channel.postMessage({ worker: location.pathname, busy, wasmBytes:memory?.buffer.byteLength, at: performance.timeOrigin + performance.now() }), 200);
    const wrap = exports => { memory = exports.memory; return Object.fromEntries(Object.entries(exports).map(([name, value]) =>
      [name, typeof value !== "function" ? value : function (...args) {
        if (depth++) try { return value.apply(this, args); } finally { depth--; }
        const started = performance.now();
        try { return value.apply(this, args); } finally {
          depth--; debt += (performance.now() - started) * factor;
          if (debt >= 1) { const spin = performance.now(), until = spin + debt; while (performance.now() < until); debt -= performance.now() - spin; }
          busy += performance.now() - started;
        }
      }])); };
    const result = value => value instanceof WebAssembly.Instance ? { exports: wrap(value.exports) }
      : { ...value, instance: { exports: wrap(value.instance.exports) } };
    const streaming = WebAssembly.instantiateStreaming, instantiate = WebAssembly.instantiate;
    WebAssembly.instantiateStreaming = async (...args) => result(await streaming(...args));
    WebAssembly.instantiate = async (...args) => {
      const value = await instantiate(...args);
      return value instanceof WebAssembly.Instance ? value : result(value);
    };
  }\n`;
  for (const file of ["/playback-worker.js", "/video-worker.js", "/sound-worker.js"])
    if (assets.has(file)) assets.set(file, Buffer.concat([Buffer.from(prelude), assets.get(file)]));
  // The nested compiler runs JavaScript and constructs modules synchronously.
  // Charge the complete job once. Calls into generated code already occur
  // inside an outer playback export. Only the benchmark server adds this.
  const glue = "/pkg/saturn_rust.js";
  const compiler = `
if (typeof WorkerGlobalScope !== "undefined" && self instanceof WorkerGlobalScope &&
    self.name === "saturn-sh2-compiler" && typeof self.onmessage === "function") {
    const receive = self.onmessage;
    self.onmessage = function (event) {
      const start = performance.now();
      try { return receive.call(this, event); } finally {
        const until = performance.now() + (performance.now() - start) * ${throttle - 1};
        while (performance.now() < until) {}
      }
    };
  }
`;
  if (throttle > 1) assets.set(glue, Buffer.concat([assets.get(glue), Buffer.from(compiler)]));
}
const server = createServer((req, res) => {
  const name = new URL(req.url, "http://localhost").pathname;
  const file = name === "/" ? "/index.html" : name;
  if (!values["not-isolated"]) {
    res.setHeader("Cross-Origin-Opener-Policy", "same-origin");
    res.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
    res.setHeader("Cross-Origin-Resource-Policy", "same-origin");
  }
  if (req.method !== "GET" || !assets.has(file)) { res.writeHead(404).end(); return; }
  res.setHeader("Content-Type", file.endsWith(".wasm") ? "application/wasm" : file.endsWith(".css") ? "text/css" : file.endsWith(".html") ? "text/html" : "text/javascript");
  res.end(assets.get(file));
});
let browser, progress;
try {
  server.listen(0, "127.0.0.1"); await once(server, "listening");
  browser = await chromium.launch({ headless:true, channel:process.env.BROWSER_CHANNEL, args:values.gpu ? ["--enable-gpu"] : [] });
  const throttled = new Set();
  if (throttle > 1) {
    // Chrome's CPU throttling slows pages only; Worker targets reject it.
    const cdp = await browser.newBrowserCDPSession();
    const slow = async ({targetInfo:{targetId,type}}) => {
      if (type !== "page" || throttled.has(targetId)) return;
      throttled.add(targetId);
      const {sessionId} = await cdp.send("Target.attachToTarget", {targetId, flatten:false});
      await cdp.send("Target.sendMessageToTarget", {sessionId,
        message:JSON.stringify({id:1, method:"Emulation.setCPUThrottlingRate", params:{rate:throttle}})});
    };
    cdp.on("Target.targetCreated", event => slow(event).catch(() => {}));
    await cdp.send("Target.setDiscoverTargets", {discover:true});
  }
  const page = await browser.newPage(), errors = [], requests = [];
  page.on("pageerror", error => errors.push(error.message));
  const origin = `http://127.0.0.1:${server.address().port}`;
  await page.route("**/*", route => {
    const req = route.request();
    if (req.url().startsWith(origin + "/") && req.method() === "GET" && !req.postData()) return route.continue();
    requests.push({ externalOrWrite:true }); return route.abort();
  });
  assert(values.cpu === undefined || values.cpu === "timed", "cpu must be timed");
  await page.goto(origin + (values.cpu ? "/?cpu=timed" : ""));
  const playback = page.locator("#play, #start:not([hidden]), #pause:not([hidden])");
  await page.waitForFunction(() => document.getElementById("status").textContent === "Ready");
  if (bios) {
    await page.locator("#bios").setInputFiles(bios);
    await page.waitForFunction(() => !(document.getElementById("play") ?? document.getElementById("start")).disabled);
  }
  if (values.disc) {
    await page.locator("#disc").setInputFiles([values.disc,...(values.track ?? [])].map(file=>resolve(file)));
    await page.waitForFunction(() => !(document.getElementById("play") ?? document.getElementById("start")).disabled, undefined, {timeout:120000});
  }
  assert.equal(await page.locator("#error").textContent(), "");
  await page.evaluate(async events => {
    const app = await import("./app.js"), m = app.emulator;
    const ctx = document.getElementById("screen").getContext("2d"), draw = ctx.putImageData.bind(ctx);
    const state = window.playbackMeasurement = { app, fields:() => m.state?.frames ?? Number(m.frames()),
      draws:0, events:[], ticks:0, gaps:[], submissions:[], lastDraw:null,
      gpuDraws:0, uploads:0, uploadBytes:0, allocations:0, frameBytes:0, busy:{} };
    new BroadcastChannel("benchmark-busy").onmessage = ({ data }) => { state.busy[data.worker] = data; };
    const count = (prototype, name, callback) => {
      const original = prototype[name];
      prototype[name] = function (...args) {
        callback(args);
        return original.apply(this, args);
      };
    };
    const gl = WebGL2RenderingContext.prototype;
    count(gl, "drawArrays", () => state.gpuDraws++);
    count(gl, "texImage2D", args => { state.allocations++; state.uploads++; state.uploadBytes += args.at(-1).byteLength; });
    count(gl, "texSubImage2D", args => { state.uploads++; state.uploadBytes += args.at(-1).byteLength; });
    const keys = [[1,"ArrowUp"],[2,"ArrowDown"],[4,"ArrowLeft"],[8,"ArrowRight"],[16,"KeyX"],[32,"KeyC"],[64,"KeyZ"],[128,"Enter"],[256,"KeyD"],[512,"KeyS"],[1024,"KeyA"],[2048,"KeyQ"],[4096,"KeyW"]];
    let next = 0, mask = 0;
    const presented = () => {
      const now = performance.now();
      if (state.lastDraw !== null) state.gaps.push(now - state.lastDraw);
      state.lastDraw = now;
      state.onPresentation?.(now);
    };
    ctx.putImageData = (...args) => {
      draw(...args); state.draws++;
      if (!m.client) presented();
      const field = state.fields();
      while (next < events.length && events[next][0] <= field) {
        const value = events[next++][1];
        for (const [bit, code] of keys) if (Boolean(mask & bit) !== Boolean(value & bit)) {
          document.getElementById("screen").dispatchEvent(new KeyboardEvent(value & bit ? "keydown" : "keyup", {code,bubbles:true,cancelable:true}));
        }
        mask = value; state.events.push({requested:events[next-1][0],presented:field,mask});
      }
    };
    if (m.client) {
      const present = m.client.onFrame;
      m.client.onFrame = packet => {
        const started = performance.now();
        present(packet);
        state.submissions.push(performance.now() - started);
        state.frameBytes += packet.pixels.byteLength;
        presented();
      };
    }
    state.timer = setInterval(() => state.ticks++, 1);
  }, events);
  if (values["display-filter"]) await page.getByLabel("Display filter", { exact: true }).selectOption(values["display-filter"]);
  const producer = page.workers().find(worker => worker.url().endsWith("/playback-worker.js"));
  if (scspCheckpoints) await producer.evaluate(async () => {
    const { Emulator } = await import(new URL("./pkg/saturn_rust.js", location.href));
    const save = Emulator.prototype.save_state;
    self.soundCaptures = [];
    Emulator.prototype.save_state = function () {
      const [handoffs, returns, replays] = this.remote_sound_stats();
      self.soundCaptures.push({ at: performance.now(), fields: Number(this.frames()), handoffs, returns, replays });
      return save.call(this);
    };
  });
  if (values.states) await page.evaluate(() => {
    const s = playbackMeasurement, emulator = s.app.emulator;
    const command = emulator.saveState.bind(emulator);
    s.checkpoints = [];
    emulator.saveState = async (action, options) => {
      const start = performance.now(), firstGap = s.gaps.length;
      const result = await command(action, options);
      if (action === "checkpoint") s.checkpoints.push({ ...result, totalMs: performance.now() - start,
        playing: options.session.playing, firstGap, lastGap: s.gaps.length });
      return result;
    };
  });
  await playback.click();
  await page.waitForFunction(() => playbackMeasurement.app.audio.context?.state === "running");
  if (values.unpaced) await page.evaluate(async () => {
    const client = playbackMeasurement.app.emulator.client;
    if (!client) throw new Error("Unpaced capacity requires Worker playback");
    await client.play({paced:false});
  });
  progress = setInterval(() => page.evaluate(() => playbackMeasurement.fields()).then(fields => console.error(JSON.stringify({warmupFields:fields,target:warmup}))).catch(()=>{}), 10000);
  await page.waitForFunction(warmup => playbackMeasurement.fields() >= warmup || document.getElementById("error").textContent, warmup, {timeout:Math.max(240000,warmup*1000/15)});
  clearInterval(progress); progress = null;
  assert.equal(await page.locator("#error").textContent(), "");
  const windows = [];
  for (let i = 0; i < runs; i++) windows.push(await page.evaluate(async ({ seconds, fixedFields }) => {
    const s = playbackMeasurement, audio = {...s.app.audio.stats};
    const before = {time:fixedFields === null ? performance.now() : s.lastDraw ?? performance.now(),
      fields:s.fields(),draws:s.draws,ticks:s.ticks,gaps:s.gaps.length,submissions:s.submissions.length,
      gpuDraws:s.gpuDraws, uploads:s.uploads, uploadBytes:s.uploadBytes, allocations:s.allocations, frameBytes:s.frameBytes,
      busy:structuredClone(s.busy)};
    const end = await new Promise((resolve, reject) => {
      if (fixedFields === null) setTimeout(() => resolve(performance.now()), seconds * 1000);
      else {
        const timeout = setTimeout(() => reject(new Error("Timed out waiting for presented fields")), 120000);
        s.onPresentation = now => {
          if (s.fields() - before.fields < fixedFields) return;
          s.onPresentation = null;
          clearTimeout(timeout);
          resolve(now);
        };
      }
    });
    const elapsed = end - before.time;
    const gaps = s.gaps.slice(before.gaps).sort((a,b)=>a-b);
    const submissions = s.submissions.slice(before.submissions).sort((a,b)=>a-b);
    const p95 = samples => samples[Math.ceil(samples.length * .95) - 1];
    return { elapsed,fields:s.fields()-before.fields,draws:s.draws-before.draws,ticks:s.ticks-before.ticks,
      p95:p95(gaps),p99:gaps[Math.ceil(gaps.length*.99)-1],max:gaps.at(-1),
      // Presentation gaps a player sees as hitches: one or more missed vsyncs.
      strictOver33:gaps.filter(gap=>gap>33).length,over20:gaps.filter(gap=>gap>20).length,over33:gaps.filter(gap=>gap>33.4).length,
      submissionP95:p95(submissions),
      gpuDraws:s.gpuDraws-before.gpuDraws, uploads:s.uploads-before.uploads, uploadBytes:s.uploadBytes-before.uploadBytes,
      allocations:s.allocations-before.allocations, workerFrameBytes:s.frameBytes-before.frameBytes,
      audioBefore:audio,audioAfter:{...s.app.audio.stats},fps:(s.fields()-before.fields)*1000/elapsed,
      // Fraction of the window each Worker spent in (throttled) Wasm calls.
      busy:Object.fromEntries(Object.entries(s.busy).map(([worker, after]) => {
        const start = before.busy[worker];
        return [worker, start ? (after.busy - start.busy) / (after.at - start.at) : null];
      })) };
  }, { seconds, fixedFields }));
  await playback.click();
  await page.waitForFunction(() => document.getElementById("main").getAttribute("aria-busy") !== "true");
  const final = await page.evaluate(async () => {
    const s = playbackMeasurement; clearInterval(s.timer);
    const canvas = document.getElementById("screen"), data = canvas.getContext("2d").getImageData(0,0,canvas.width,canvas.height).data;
    const colors = new Set(); for(let i=0;i<data.length;i+=4)colors.add(`${data[i]},${data[i+1]},${data[i+2]}`);
    const producer = s.app.emulator.client ? await s.app.emulator.client.inspect() : null;
    const crt = document.getElementById("crt-screen");
    const gl = crt && !crt.hidden ? crt.getContext("webgl2") : null;
    const info = gl?.getExtension("WEBGL_debug_renderer_info");
    return {fields:s.fields(),draws:s.draws,inputEvents:s.events,colors:colors.size,audio:{...s.app.audio.stats},
      display: { status: document.getElementById("display-filter-status")?.textContent,
        renderer: info ? gl.getParameter(info.UNMASKED_RENDERER_WEBGL) : null,
        size: gl ? [gl.drawingBufferWidth, gl.drawingBufferHeight] : [canvas.width, canvas.height],
        dpr: devicePixelRatio, peakPendingFrames: producer?.peakPendingFrames },
      soundTransport:producer?.soundTransport ?? null};
  });
  if (values.states) final.states = await page.evaluate(async () => {
    const s = playbackMeasurement;
    const start = performance.now();
    await s.app.emulator.saveState("resume");
    const restoreMs = performance.now() - start;
    // Linear memories only grow. Wait for the next benchmark report.
    await new Promise(resolve => setTimeout(resolve, 300));
    const checkpoints = s.checkpoints.map(({ firstGap, lastGap, ...receipt }) => ({
      ...receipt, maxGapMs: Math.max(0, ...s.gaps.slice(firstGap, lastGap + 1)),
    }));
    return { checkpoints, restoreMs,
      wasmBytes:Object.fromEntries(Object.entries(s.busy).map(([name, data]) => [name, data.wasmBytes])) };
  });
  if (scspCheckpoints) {
    const captures = final.states.soundCaptures = await producer.evaluate(() => self.soundCaptures);
    const running = final.states.checkpoints.filter(c => c.playing);
    assert(running.length >= 3 && captures.length === final.states.checkpoints.length);
    const [before, after] = captures.slice(running.length - 2, running.length);
    assert(after.at - before.at >= 29000 && after.fields > before.fields, "Full periodic interval required");
    assert(after.returns > before.returns && after.replays === before.replays,
      "Periodic capture must return live Sound without replaying the interval");
    assert(windows.every(w => w.audioAfter.rendered > w.audioBefore.rendered));
  }
  if (values.capture) await page.locator("#screen").screenshot({path:resolve(values.capture)});
  assert.equal(errors.length, 0, JSON.stringify(errors)); assert.equal(requests.length, 0);
  assert.equal(final.inputEvents.length, events.filter(event=>event[0]<=final.fields).length);
  assert(final.colors >= minColors, "image has fewer colors than requested");
  if (values["expect-sound-worker"]) assert(final.soundTransport?.jobs > 0 && !final.soundTransport.disabled, "actual Sound Worker must remain active");
  assert(windows.every(window=>window.fields>0&&window.fields===window.draws), "every measured field must be presented");
  if (fixedFields !== null) assert(windows.every(window => window.fields === fixedFields));
  if (values["display-filter"] && values["display-filter"] !== "clean") {
    assert.equal(final.display.status, "", "CRT must render instead of falling back");
    assert(windows.every(window => window.gpuDraws >= window.fields && window.uploads === window.fields), "every field must be uploaded and drawn");
  }
  const result = { label,crossOriginIsolated:await page.evaluate(() => crossOriginIsolated),normalProductionUi:true,paced:!values.unpaced,cpuThrottle:throttle,throttledPages:throttled.size,localBiosProvided:Boolean(values.bios),localMediaProvided:Boolean(values.disc),AudioWorklet:true,notStrictPrivateStateDifferential:true,
    browser:browser.version(),displayFilter:values["display-filter"] ?? "default",hashes,warmup,fixedFields,inputEvents:events.length,windows,final,errors,
    combinedFps:windows.reduce((sum,w)=>sum+w.fields,0)*1000/windows.reduce((sum,w)=>sum+w.elapsed,0) };
  console.log(JSON.stringify(result,null,2));
} finally { clearInterval(progress); await browser?.close(); await new Promise(resolve => { server.close(resolve); server.closeAllConnections(); }); }
