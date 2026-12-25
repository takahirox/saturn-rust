// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { once } from "node:events";
import { createServer } from "node:http";
import { chromium } from "playwright";

const read = (file) => readFile("experiments/hybrid/" + file);
const assets = new Map();
for (const [key, dir] of [
  ["base", "target/base"],
  ["test", "target/lab/web"],
]) {
  const names = [
    "playback-client",
    "playback-worker",
    "video-worker",
    "video-render-client",
    "console-saves",
    "sound-client",
    "sound-worker",
  ].map((n) => n + ".js");
  for (const name of [
    ...names,
    "pkg/saturn_rust.js",
    "pkg/saturn_rust_bg.wasm",
    "pkg/saturn_rust_compatible_bg.wasm",
  ])
    assets.set("/" + key + "/" + name, await readFile(dir + "/" + name));
  assets.set("/" + key + "/check.js", await read("check.js"));
  assets.set("/" + key + "/", Buffer.from("<!doctype html><title>SH-2 comparison</title>"));
}
assets.set("/test/helper.js", await read("helper.js"));
const server = createServer((req, res) => {
  const { pathname, searchParams } = new URL(req.url, "http://localhost");
  let asset = assets.get(pathname);
  if (!asset || req.method !== "GET") return res.writeHead(404).end();
  if (pathname.endsWith("playback-worker.js")) {
    const policy = Number(searchParams.get("policy"));
    let js = asset.toString();
    if (policy)
      js = js.replace(
        "machine = new Emulator();",
        `machine = new Emulator(); self.link = await (await import("./helper.js")).attach(machine,${policy});`,
      );
    asset = Buffer.from(
      js.replace(
        "coreHashes: machine.",
        "worker:self.link?.stats, counts:machine.hybrid_stats?.(), regions:machine.region_stats(), coreHashes: machine.",
      ),
    );
  }
  res.setHeader("Cross-Origin-Opener-Policy", "same-origin");
  res.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
  res.setHeader(
    "Content-Type",
    pathname.endsWith(".wasm")
      ? "application/wasm"
      : pathname.endsWith("/")
        ? "text/html"
        : "text/javascript",
  );
  res.end(asset);
});

server.listen(0, "127.0.0.1");
await once(server, "listening");
const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
const origin = "http://127.0.0.1:" + server.address().port;
async function trial(guest, policy, { mode = "lean", fault = "", warm = 0, fields = 0 } = {}) {
  const page = await browser.newPage();
  try {
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    await page.goto(origin + (policy ? "/test/" : "/base/"));
    const encoded = (await readFile("target/guests/" + guest + ".bin")).toString("base64");
    const result = await page.evaluate(
      async (options) => {
        const { encoded, policy, warm, fields, mode } = options;
        const rom = Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0));
        if (!fields)
          return new Promise((resolve, reject) => {
            const w = new Worker("./check.js", { type: "module" });
            w.onerror = (e) => reject(Error(e.message));
            w.onmessage = (e) =>
              e.data.error ? reject(Error(e.data.error + " " + e.data.stack)) : resolve(e.data.samples);
            w.postMessage({ ...options, rom });
            setTimeout(() => reject(Error("check timeout")), 60000);
          });
        const { PlaybackClient } = await import("./playback-client.js");
        const Host = Worker;
        self.Worker = class extends Host {
          constructor(url, opts) {
            super(url + "?policy=" + policy, opts);
          }
        };
        const times = [],
          hashes = [];
        let audio = 0,
          packets = 0;
        const stream = [];
        const accept = (pcm) => {
          audio += pcm.length / 2;
          if (!warm) stream.push(...pcm);
        };
        const client = new PlaybackClient({
          directPresentation: true,
          onFrame: (f) => {
            times.push(performance.now());
            if (!warm) hashes.push([f.fields, f.clocks, hash(f.pixels)]);
          },
          onAudio: (f) => {
            packets++;
            accept(f.pcm);
          },
        });
        function hash(a) {
          return a.reduce((h, v) => Math.imul(h ^ v, 16777619) >>> 0, 2166136261);
        }
        try {
          const { values } = await client.invoke([{ method: "set_lean_cpu", args: [mode === "lean"] }]);
          if (!values[0].ok) throw Error(values[0].error);
          await client.reset({ mode: "bios", rom });
          async function advance(n) {
            for (let i = 0; i < n; i += 8) await client.advance(Math.min(8, n - i), { inspect: false });
          }
          // Remote Sound can deliver the same stream in different field
          // packets. Settle at both ends and include the pending tail.
          async function settle() {
            const {
              values: [v],
            } = await client.invoke([{ method: "audio_samples", args: [4096] }]);
            if (!v.ok) throw Error(v.error);
            accept(v.value);
          }
          await advance(warm);
          await settle();
          const before = await client.inspect(),
            initial = audio,
            start = performance.now();
          await advance(fields);
          const after = await client.inspect();
          await settle();
          const elapsed = performance.now() - start;
          if (!warm) hashes.push([packets, hash(stream)]);
          const gaps = times
            .slice(warm)
            .map((t, i) => t - (i ? times[warm + i - 1] : start))
            .sort((a, b) => a - b);
          const { worker, counts, regions, soundTransport, peakPendingFrames, ...state } = after;
          return {
            state,
            hashes,
            elapsed,
            frames: gaps.length,
            pcm: audio - initial,
            gap: [0.5, 0.95, 0.99].map((q) => gaps[Math.ceil(fields * q) - 1]),
            stalls: gaps.filter((t) => t > 33.4).length,
            worker,
            prior: before.worker,
            regions: Array.from(regions),
            soundJobs: soundTransport.jobs,
            counts: counts && Array.from(counts, (x, i) => x - before.counts[i]),
          };
        } finally {
          client.close();
        }
      },
      { encoded, guest, policy, mode, fault, warm, fields },
    );
    assert.deepEqual(errors, []);
    return result;
  } finally {
    await page.close();
  }
}
const print = (row) =>
  console.log(JSON.stringify(row, (_, x) => (typeof x === "number" ? +x.toFixed(4) : x)));
const guests = [
  "cpu-single",
  "cpu-dual",
  "mixed-dual",
  "phases",
  "conflict",
  "dual-poll",
  "dual-sh2",
  "cache",
  "dmac-bus",
  "slave-raster",
];
try {
  if (process.argv[2] === "bench") {
    for (const guest of [
      "cpu-single",
      "cpu-dual",
      "dual-poll",
      "phases",
      "conflict",
      "mixed-dual",
      "dmac-bus",
      "timed",
      "resident",
    ]) {
      const mode = guest === "timed" ? "timed" : "lean";
      const warm = guest === "resident" ? 72 : 8,
        fields = 32;
      const input = guest === "timed" ? "cpu-dual" : guest;
      const order = [0, 1, 2, 3];
      if (["phases", "cpu-dual", "conflict"].includes(guest)) order.push(4);
      let baseline;
      for (const policy of [...order, ...order.reverse()]) {
        const { state, hashes, ...r } = await trial(input, policy, { mode, warm, fields });
        assert.equal(r.frames, fields);
        if (guest === "resident") assert(r.regions[2] > 300000, "expected linked execution");
        assert(r.pcm > fields * 700 && !r.worker?.disabled);
        if (policy === 2 && guest === "conflict") assert(r.counts[6] > 0 && r.counts[13] > 0);
        if (policy === 3 && guest === "phases") {
          assert(r.counts.slice(0, 3).every((n) => n > 0));
          assert(r.counts[3] > 3 && r.counts[6] > 0 && r.counts[13] > 0);
        }
        if (policy && guest === "cpu-dual") assert(r.counts[5] > 0 && r.worker.early > r.prior.early);
        baseline ??= [state, r.pcm];
        assert.deepEqual([state, r.pcm], baseline, guest);
        print({ guest, policy, warm, fields, ...r });
      }
    }
  } else {
    const golden = (await readFile("tests/fixtures/dmac-bus.tsv", "utf8"))
      .trim()
      .split(/\s+/)
      .map((x) => parseInt(x, 16));
    for (const guest of guests) {
      for (const mode of ["lean", "timed", "exact"]) {
        const reference = await trial(guest, 0, { mode });
        const clean = (rows) => rows.map(({ worker, counters, ...r }) => r);
        // Compare cold boot, continued execution, restore and second reset
        // against their corresponding baselines. Reset need not erase NVRAM.
        if (guest === "dmac-bus" && mode === "exact") {
          assert.deepEqual(reference[0].dma, [golden, golden]);
          assert.deepEqual(reference[0].irq, ["8", "8"]);
        }
        const faults =
          guest === "cpu-dual" && mode === "lean" ? ["", "early", "late", "stale", "length", "absent"] : [""];
        for (const fault of faults) {
          const samples = await trial(guest, 3, { mode, fault });
          assert.deepEqual(clean(samples), clean(reference), guest + " " + mode);
          const { worker, counters } = samples[0];
          if (mode === "exact" || fault === "absent") assert.equal(worker.jobs, 0);
          else if (fault === "early") assert(worker.early === worker.jobs && counters[5] > 0);
          else if (fault === "late") assert.equal(worker.timeouts, 1);
          else if (fault === "length") assert.equal(counters[14], 1);
          else if (fault === "stale") assert(counters[6] > 0 && counters[5] === 0);
          else if (["cpu-dual", "phases", "mixed-dual"].includes(guest)) {
            assert(counters[1] > 0 && counters[2] > 0 && counters[5] > 0 && worker.compute > 0);
          }
          print({ guest, mode, fault, counters, worker, sha: reference[0].digest });
        }
      }
      const baseline = await trial(guest, 0, { fields: 4 });
      for (const policy of [1, 2, 3]) {
        const x = await trial(guest, policy, { fields: 4 });
        assert.deepEqual(x.state, baseline.state);
        assert.deepEqual(x.hashes, baseline.hashes);
        assert.equal(x.pcm, baseline.pcm);
        assert(!x.worker.disabled && x.hashes.length === 5 && x.hashes[4][0] === 4);
      }
      print({ guest, playback: true, pcm: baseline.pcm });
    }
  }
} finally {
  await browser.close();
  server.close();
}
