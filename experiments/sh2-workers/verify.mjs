// Exact-field differential using real playback, video, audio packets and SH-2 Worker.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { chromium } from "playwright";

const [baselineWeb, baselinePkg, candidatePkg, guests, benchmark] = process.argv.slice(2);
assert(guests && [undefined, "--bench", "--ablate"].includes(benchmark),
  "Usage: verify.mjs BASELINE_WEB BASELINE_PKG CANDIDATE_PKG GUESTS [--bench|--ablate]");
const assets = new Map();
for (const [variant, web, pkg] of [["base", baselineWeb, baselinePkg], ["candidate", "web", candidatePkg]]) {
  const names = ["playback-client.js", "playback-worker.js", "console-saves.js", "video-render-client.js",
    "video-worker.js", "sound-client.js", "sound-worker.js"];
  if (variant === "candidate") names.push("sh2-projection-client.js", "sh2-projection-worker.js");
  for (const name of names) assets.set(`/${variant}/${name}`, await readFile(`${web}/${name}`));
  for (const name of ["saturn_rust.js", "saturn_rust_bg.wasm", "saturn_rust_compatible_bg.wasm"])
    assets.set(`/${variant}/pkg/${name}`, await readFile(`${pkg}/${name}`));
}
const workerPath = "/candidate/sh2-projection-worker.js";
const clientPath = "/candidate/sh2-projection-client.js";
const clientSource = assets.get(clientPath).toString();
const createMemory = "new WebAssembly.Memory({ initial: 1, maximum: 1, shared: true })";
assert(clientSource.includes(createMemory));
const workerSource = assets.get(workerPath).toString();
assert(workerSource.includes("output.set(words);"));
for (const [name, bytes] of assets) if (name.startsWith("/candidate/")) {
  assets.set(name.replace("/candidate/", "/mismatch/"), name === workerPath
    ? Buffer.from(workerSource.replace("output.set(words);", "if (words.length) { words[1] ^= 1; words[2] ^= 0x40000000; } output.set(words);"))
    : bytes);
  assets.set(name.replace("/candidate/", "/no-memory/"), name === clientPath
    ? Buffer.from(clientSource.replace(createMemory, '(() => { throw new Error("shared memory unavailable"); })()'))
    : bytes);
}
const server = createServer((req, res) => {
  const {pathname} = new URL(req.url, "http://localhost/");
  const isolated = !pathname.startsWith("/plain/");
  const path = isolated ? pathname : pathname.replace(/^\/plain/, "");
  if (isolated) {
    res.setHeader("Cross-Origin-Opener-Policy", "same-origin");
    res.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
  }
  if (/^\/(base|candidate|mismatch|no-memory)\/$/.test(path)) {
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
      const output = await page.evaluate(async ({encoded, exact, fields, reset, timed}) => {
        const { PlaybackClient } = await import("./playback-client.js");
        const hash = values => values.reduce((h, x) => Math.imul(h ^ x, 16777619) >>> 0, 2166136261);
        const trace = [], failures = [], now = [];
        let pcmFrames = 0;
        const rom = Uint8Array.from(atob(encoded), c => c.charCodeAt(0));
        const client = new PlaybackClient({
          directPresentation: true,
          onAudio: ({pcm, sequence}) => {
            if (timed) pcmFrames += pcm.length / 2;
            else trace.push(["pcm", sequence, pcm.length, hash(pcm)]);
          },
          onFrame: f => {
            if (timed) now.push(performance.now());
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
              stalls50:gaps.filter(x=>x>=50).length, sh2Transport, state, failures, isolated:crossOriginIsolated};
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
      }, {encoded, exact, fields, reset, timed});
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
  if (benchmark === "--bench" || benchmark === "--ablate") {
    const ablate = benchmark === "--ablate";
    for (const guest of ablate ? ["cpu-single", "mixed-single"] : ["cpu-single", "cpu-dual", "mixed-single", "mixed-dual"]) {
      let reference;
      for (const trial of ["A1", "B1", "B2", "A2"]) {
        const candidate = trial.startsWith("B");
        const result = await run(candidate || ablate ? "candidate" : "base", guest,
          {mode:candidate ? "on" : "", timed:true, fields:120});
        const {soundTransport, ...state} = result.state;
        if (!reference) reference = state;
        else assert.deepEqual(state, reference);
        if (candidate && guest.endsWith("-dual")) assert(result.sh2Transport.applied > 0);
        console.log(JSON.stringify({guest, trial, ...result}));
      }
    }
  } else {
    await check("cpu-dual", [
      ["candidate", "on", "ready", true],
      ["candidate", "on", "unsupported", false, true],
      ["no-memory", "on", "startup-failed", false],
      ["candidate", "timeout", "timeout", false],
      ["candidate", "length", "invalid-result", false],
      ["mismatch", "on", "ready", false],
    ], {reset:true});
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
