// Exact-field differential using real playback, video, audio packets and SH-2 Worker.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { chromium } from "playwright";
import { checkProjectionWindow } from "./measurement.mjs";

const [baselineWeb, baselinePkg, candidatePkg, guests, benchmark] = process.argv.slice(2);
const videoTiming = benchmark === "--video";
assert(guests && [undefined, "--bench", "--ablate", "--video"].includes(benchmark),
  "Usage: verify.mjs BASELINE_WEB BASELINE_PKG CANDIDATE_PKG GUESTS [--bench|--ablate|--video]");
const assets = new Map();
for (const [variant, web, pkg] of [["base", baselineWeb, baselinePkg], ["candidate", "web", candidatePkg]]) {
  const names = ["playback-client.js", "playback-worker.js", "console-saves.js", "video-render-client.js",
    "video-worker.js", "sound-client.js", "sound-worker.js"];
  if (variant === "candidate") names.push("sh2-projection-client.js", "sh2-projection-worker.js");
  for (const name of names) assets.set(`/${variant}/${name}`, await readFile(`${web}/${name}`));
  for (const name of ["saturn_rust.js", "saturn_rust_bg.wasm", "saturn_rust_compatible_bg.wasm"])
    assets.set(`/${variant}/pkg/${name}`, await readFile(`${pkg}/${name}`));
}
if (videoTiming) {
  // Instrument only the copies this benchmark serves. Worker time origins
  // differ, so put the sender and receiver timestamps on the same timeline.
  function instrument(name, replacements) {
    const path = `/candidate/${name}`;
    let source = assets.get(path).toString();
    for (const [original, replacement] of replacements) {
      assert(source.includes(original), `Video timing hook missing in ${name}: ${original}`);
      source = source.replace(original, replacement);
    }
    assets.set(path, Buffer.from(source));
  }
  instrument("video-render-client.js", [
    ["bytes: owned },", "bytes: owned, postedAt: performance.timeOrigin + performance.now() },"],
    ["fields, capture, presentation });", "fields, capture, presentation, postedAt: performance.timeOrigin + performance.now() });"],
  ]);
  instrument("video-worker.js", [
    ["let receivedBytes = 0;", `let receivedBytes = 0;
let serviceMs = 0, maxQueueMs = 0, lastChunks = 0, lastBytes = 0;`],
    ['    if (data.type === "chunk") {', `    const start = performance.now();
    maxQueueMs = Math.max(maxQueueMs, performance.timeOrigin + start - data.postedAt);
    if (data.type === "chunk") {`],
    ["      renderer.replay(data.bytes);", `      renderer.replay(data.bytes);
      serviceMs += performance.now() - start;`],
    ["    const direct = Boolean(presentationPort && data.presentation);", `    const direct = Boolean(presentationPort && data.presentation);
    const videoTiming = { serviceMs: serviceMs + (performance.now() - start),
      maxQueueMs, chunks: nextChunk - lastChunks, bytes: receivedBytes - lastBytes };
    serviceMs = maxQueueMs = 0;
    lastChunks = nextChunk;
    lastBytes = receivedBytes;`],
    ['{ ...data.presentation, type: "frame"', '{ ...data.presentation, videoTiming, type: "frame"'],
  ]);
}
const workerPath = "/candidate/sh2-projection-worker.js";
const clientPath = "/candidate/sh2-projection-client.js";
const clientSource = assets.get(clientPath).toString();
const createMemory = "new WebAssembly.Memory({ initial: 1, maximum: 1, shared: true })";
assert(clientSource.includes(createMemory));
const workerSource = assets.get(workerPath).toString();
assert(workerSource.includes("output.set(words);"));
const firstCollect = "globalThis.__saturnSh2Finish = () => {";
const resultNotify = "Atomics.notify(control, 0);";
const timeoutFault = 'if (fault === "timeout") return;';
assert(clientSource.includes(firstCollect) && workerSource.includes(resultNotify) && workerSource.includes(timeoutFault));
// Handshake on unused mailbox words. The first reply is published before the
// first collection. Its notification wakes the second collection while it is
// still in REQUEST. The Worker holds the second reply until the client retries.
const delayedClient = clientSource.replace(firstCollect, `
      const sync = new Int32Array(memory.buffer, 65528, 2);
      let first = true, waits = 0;
      const wait = Atomics.wait;
      Atomics.wait = (array, index, value, timeout) => {
        if (array === control && value === REQUEST && ++waits === 2) {
          Atomics.store(sync, 1, 1);
          Atomics.notify(sync, 1);
        }
        return wait(array, index, value, timeout);
      };
      ${firstCollect}
        if (first) {
          first = false;
          if (wait(sync, 0, 0, 1000) === "timed-out") throw new Error("First result never published");
        }`);
const delayedWorker = workerSource
  .replace("  try {", `
  const sync = new Int32Array(memory.buffer, 65528, 2);
  let first = true;
  try {`)
  .replace(resultNotify, `
        if (first) {
          first = false;
          Atomics.store(sync, 0, 1);
          Atomics.notify(sync, 0);
          const deadline = performance.now() + 1000;
          while (Atomics.load(control, 0) !== REQUEST && performance.now() < deadline) {}
          while (Atomics.notify(control, 0) === 0) {
            if (performance.now() >= deadline) throw new Error("Second collection never waited");
          }
          if (Atomics.wait(sync, 1, 0, 1000) === "timed-out") throw new Error("Client did not retry");
        } else {
          ${resultNotify}
        }`);
// Force serial recovery after warmup, once the cumulative counter is positive.
const lateTimeoutWorker = workerSource
  .replace("  try {", "  let jobs = 0;\n  try {")
  .replace(timeoutFault, "if (++jobs === 150000) return;");
for (const [name, bytes] of assets) if (name.startsWith("/candidate/")) {
  assets.set(name.replace("/candidate/", "/mismatch/"), name === workerPath
    ? Buffer.from(workerSource.replace("output.set(words);", "if (words.length) { words[1] ^= 1; words[2] ^= 0x40000000; } output.set(words);"))
    : bytes);
  assets.set(name.replace("/candidate/", "/no-memory/"), name === clientPath
    ? Buffer.from(clientSource.replace(createMemory, '(() => { throw new Error("shared memory unavailable"); })()'))
    : bytes);
  assets.set(name.replace("/candidate/", "/delayed-notify/"), name === clientPath
    ? Buffer.from(delayedClient) : name === workerPath ? Buffer.from(delayedWorker) : bytes);
  assets.set(name.replace("/candidate/", "/late-timeout/"), name === workerPath
    ? Buffer.from(lateTimeoutWorker) : bytes);
}
const server = createServer((req, res) => {
  const {pathname} = new URL(req.url, "http://localhost/");
  const isolated = !pathname.startsWith("/plain/");
  const path = isolated ? pathname : pathname.replace(/^\/plain/, "");
  if (isolated) {
    res.setHeader("Cross-Origin-Opener-Policy", "same-origin");
    res.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
  }
  if (/^\/(base|candidate|mismatch|no-memory|delayed-notify|late-timeout)\/$/.test(path)) {
    res.setHeader("Content-Type", "text/html");
    res.end("<!doctype html><title>Local SH-2 differential</title>");
  } else if (assets.has(path)) {
    res.setHeader("Content-Type", path.endsWith(".wasm") ? "application/wasm" : "text/javascript");
    res.end(assets.get(path));
  } else res.writeHead(404).end();
});

let browser;
try {
  server.listen(0, "127.0.0.1"); await once(server, "listening");
  browser = await chromium.launch({ headless:true, channel:process.env.BROWSER_CHANNEL });
  const origin = `http://127.0.0.1:${server.address().port}`;
  async function run(variant, guest, { mode = "", exact = false, plain = false, fields = 3, reset = false, timed = false } = {}) {
    const page = await browser.newPage(), errors = [];
    page.on("pageerror", error => errors.push(String(error)));
    await page.route("**/*", route => route.request().url().startsWith(origin + "/")
      && route.request().method() === "GET" ? route.continue() : route.abort());
    try {
      const url = new URL(`${plain ? "/plain" : ""}/${variant}/`, origin);
      if (mode) url.searchParams.set("sh2-worker", mode);
      await page.goto(url.href);
      const encoded = (await readFile(`${guests}/${guest}.bin`)).toString("base64");
      const output = await page.evaluate(async ({encoded, exact, fields, reset, timed, videoTiming}) => {
        const { PlaybackClient } = await import("./playback-client.js");
        const hash = values => values.reduce((h, x) => Math.imul(h ^ x, 16777619) >>> 0, 2166136261);
        const trace = [], failures = [], now = [], projection = [], video = [];
        let pcmFrames = 0;
        const rom = Uint8Array.from(atob(encoded), c => c.charCodeAt(0));
        const client = new PlaybackClient({
          directPresentation: true,
          onAudio: ({pcm, sequence}) => {
            if (timed) pcmFrames += pcm.length / 2;
            else trace.push(["pcm", sequence, pcm.length, hash(pcm)]);
          },
          onFrame: f => {
            if (timed) {
              now.push(performance.now());
              if (f.sh2Transport) projection[f.fields] = f.sh2Transport;
              if (videoTiming && f.fields > 24) {
                const {serviceMs, maxQueueMs, chunks, bytes} = f.videoTiming;
                video.push({serviceMs, maxQueueMs, chunks, bytes, width:f.width, height:f.height, clocks:f.clocks});
              }
            }
            else trace.push(["frame", f.sequence, f.fields, f.clocks, f.width, f.height, hash(f.pixels)]);
          },
          onError: error => failures.push(String(error)),
        });
        async function invoke(method, args) {
          const { values } = await client.invoke([{method,args}]);
          if (!values[0].ok) throw new Error(values[0].error);
          return values[0].value;
        }
        try {
          if (exact) await invoke("set_fast_mode", [false]);
          if (timed) {
            await client.reset({mode:"bios", rom});
            for (let i = 0; i < 24; i += 8) await client.advance(8, {inspect:false});
            const start = performance.now(), warmupPcm = pcmFrames;
            for (let i = 0; i < fields; i += 8) await client.advance(8, {inspect:false});
            const ms = performance.now() - start;
            const {sh2Transport, ...state} = await client.inspect();
            const gaps = now.slice(24).map((at, i) => at - now[23+i]).sort((a,b) => a-b);
            return {ms, fps:fields*1000/ms, fields:now.length-24, pcmFrames:pcmFrames-warmupPcm,
              p50:gaps[Math.ceil(fields*.50)-1], p95:gaps[Math.ceil(fields*.95)-1], p99:gaps[Math.ceil(fields*.99)-1],
              stalls50:gaps.filter(x=>x>=50).length, sh2Transport, projection, video, state, failures, isolated:crossOriginIsolated};
          }
          const checkpoints = [];
          for (let boot = 0; boot < (reset ? 2 : 1); boot++) {
            await client.reset({mode:"bios", rom});
            for (let field = 0; field < fields; field++) {
              client.setInput({buttons:field % 2 ? 128 : 0});
              const { sh2Transport, soundTransport, ...state } = await client.advance();
              const ram = [];
              for (let address = 0x06002000; address < 0x06002040; address += 4)
                ram.push(await invoke("read_long", [address]));
              checkpoints.push({state, ram, sh2Transport, soundTransport});
            }
          }
          return {trace, checkpoints, failures, isolated:crossOriginIsolated};
        } finally { client.close(); }
      }, {encoded, exact, fields, reset, timed, videoTiming});
      assert.deepEqual(errors, []);
      assert.deepEqual(output.failures, []);
      assert.equal(output.isolated, !plain);
      if (timed) {
        assert.equal(output.fields, fields);
        assert(output.pcmFrames > fields * 700);
        return output;
      }
      for (const step of output.checkpoints) assert.equal(step.state.pendingFrames, 0);
      assert.equal(output.trace.length, fields * 2 * (reset ? 2 : 1));
      return output;
    } finally { await page.close(); }
  }
  const canonical = ({trace, checkpoints}) => ({
    trace, checkpoints: checkpoints.map(({state, ram}) => ({state, ram})),
  });
  async function check(guest, cases, options = {}) {
    const baseline = await run("base", guest, options);
    for (const [variant, mode, status, expectApplied, plain] of cases) {
      const candidate = await run(variant, guest, {...options, mode, plain});
      assert.deepEqual(canonical(candidate), canonical(baseline), `${guest} ${variant} ${mode} differs`);
      const { sh2Transport, soundTransport } = candidate.checkpoints.at(-1);
      assert.equal(sh2Transport?.status, status);
      assert.equal(sh2Transport?.applied > 0, expectApplied);
      if (status === "timeout") assert.equal(sh2Transport.timeouts, 1);
      if (options.exact && guest === "mixed-single") assert(soundTransport.jobs > 0);
      console.log(JSON.stringify({guest, exact:!!options.exact, variant, mode,
        digest:createHash("sha256").update(JSON.stringify(canonical(candidate))).digest("hex"),
        sh2Transport, soundTransport}));
    }
  }
  function checkIdleHelper({sh2Transport, projection}, enabled) {
    if (enabled) {
      assert.equal(sh2Transport?.status, "ready", "Inactive-slave trial requires a ready SH-2 helper");
      assert.equal(sh2Transport.jobs, 0);
      assert.equal(sh2Transport.timeouts, 0);
    } else {
      assert.equal(sh2Transport, undefined, "Disabled trial must have no SH-2 transport");
      assert.equal(projection.length, 0);
    }
  }
  function videoPercentiles(video, metric) {
    const values = video.map(sample => sample[metric]).sort((a, b) => a - b);
    assert(values.every(value => Number.isFinite(value) && value >= 0));
    return [0.50, 0.95, 0.99].map(p => values[Math.ceil(values.length * p) - 1]);
  }
  if (benchmark) {
    const workloads = {
      "--bench": ["cpu-single", "cpu-dual", "mixed-single", "mixed-dual"],
      "--ablate": ["cpu-single", "mixed-single"],
      "--video": ["mixed-single", "mixed-dual"],
    };
    for (const guest of workloads[benchmark]) {
      let reference, referenceVideo;
      for (const trial of ["A1", "B1", "B2", "A2"]) {
        const enabled = trial.startsWith("B");
        const variant = enabled || benchmark !== "--bench" ? "candidate" : "base";
        const { projection, video, ...result } = await run(variant, guest,
          {mode:enabled ? "on" : "", timed:true, fields:120});
        const {soundTransport, ...state} = result.state;
        if (!reference) reference = state;
        else assert.deepEqual(state, reference);
        if (enabled && guest.endsWith("-dual")) {
          result.sh2Projection = checkProjectionWindow(projection, 24, 144);
          assert.equal(result.sh2Transport.status, "ready");
          assert.equal(result.sh2Transport.timeouts, 0);
        } else checkIdleHelper({sh2Transport:result.sh2Transport, projection}, enabled);
        if (videoTiming) {
          assert.equal(video.length, result.fields);
          const work = video.map(({chunks, bytes, width, height, clocks}) => ({chunks, bytes, width, height, clocks}));
          const endpoint = { work, pcmFrames: result.pcmFrames, soundJobs: soundTransport.jobs };
          if (!referenceVideo) referenceVideo = endpoint;
          else assert.deepEqual(endpoint, referenceVideo, `${guest} video or Sound workload changed`);
          result.videoTiming = {
            chunks: work.reduce((sum, field) => sum + field.chunks, 0),
            bytes: work.reduce((sum, field) => sum + field.bytes, 0),
            serviceMs: videoPercentiles(video, "serviceMs"),
            maxQueueMs: videoPercentiles(video, "maxQueueMs"),
          };
        }
        console.log(JSON.stringify({guest, trial, ...result}));
      }
    }
  } else {
    await check("cpu-dual", [
      ["candidate", "on", "ready", true],
      ["delayed-notify", "on", "ready", true],
      ["candidate", "on", "unsupported", false, true],
      ["no-memory", "on", "startup-failed", false],
      ["candidate", "timeout", "timeout", false],
      ["candidate", "length", "invalid-result", false],
      ["mismatch", "on", "ready", false],
    ], {reset:true});
    const { projection, sh2Transport } = await run("late-timeout", "cpu-dual", {mode:"on", timed:true, fields:48});
    assert(projection[24].applied > 0);
    assert.equal(projection[24].status, "ready");
    assert.equal(sh2Transport.status, "timeout");
    assert.equal(sh2Transport.timeouts, 1);
    assert.throws(() => checkProjectionWindow(projection, 24, 72), /SH-2 transport at field \d+:.*timeout/);
    console.log(JSON.stringify({case:"mid-window timeout rejected", sh2Transport}));
    const failedStartup = await run("no-memory", "cpu-single", {mode:"on", timed:true, fields:48});
    assert.equal(failedStartup.sh2Transport.status, "startup-failed");
    assert.throws(() => checkIdleHelper(failedStartup, true), /Inactive-slave trial requires a ready SH-2 helper/);
    console.log(JSON.stringify({case:"inactive-slave ablation rejects failed startup", sh2Transport:failedStartup.sh2Transport}));
    await check("cpu-single", [["candidate", "on", "ready", false]]);
    await check("mixed-dual", [["candidate", "on", "ready", true]], {reset:true});
    for (const guest of ["dual-sh2", "dual-poll", "slave-raster", "sh7604"])
      await check(guest, [["candidate", "on", "ready", guest !== "sh7604"]]);
    for (const guest of ["dual-sh2", "slave-raster", "sh7604", "mixed-single"])
      await check(guest, [["candidate", "on", "ready", false]], {exact:true,fields:2});
  }
} finally {
  await browser?.close();
  await new Promise(resolve => { server.close(resolve); server.closeAllConnections(); });
}
