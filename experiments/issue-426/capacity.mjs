// SPDX-License-Identifier: MIT
import { chromium } from "playwright";
import { createServer } from "node:http";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import assert from "node:assert/strict";

const { ARMS = "abbacddc", PLAIN, COMPAT, RESUME } = process.env;
const guests = process.argv.slice(2);
const assets = new Map([["/", "<!doctype html>"]]);
for (const arm of new Set(ARMS)) {
  for (const file of ["saturn_rust.js", "saturn_rust_bg.wasm", "saturn_rust_compatible_bg.wasm"]) {
    const source = COMPAT && file.endsWith(".wasm") ? "saturn_rust_compatible_bg.wasm" : file;
    assets.set("/" + arm + "/pkg/" + file, await readFile((process.env.ROOT || "target") + "/" + arm + "/pkg/" + source));
  }
  for (const file of ["owner.js", "slave.js", "run.js"]) {
    const dir = file === "run.js" ? 426 : 412;
    assets.set("/" + arm + "/" + file, await readFile("experiments/issue-" + dir + "/" + file));
  }
}
for (const spec of guests) {
  const name = spec.split("/")[0];
  assets.set("/" + name, await readFile("target/guests/" + name + ".bin"));
}
const server = createServer((req, res) => {
  if (!assets.has(req.url)) return res.writeHead(404).end();
  if (!PLAIN) {
    res.setHeader("Cross-Origin-Opener-Policy", "same-origin");
    res.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
  }
  res.setHeader("Content-Type", req.url.endsWith(".wasm") ? "application/wasm" :
    req.url === "/" ? "text/html" : "text/javascript");
  res.end(assets.get(req.url));
});
server.listen(0, "127.0.0.1");
await once(server, "listening");
let browser;
try {
  browser = await chromium.launch({channel: process.env.BROWSER_CHANNEL});
  const page = await browser.newPage();
  await page.goto("http://127.0.0.1:" + server.address().port);
  for (const spec of guests) {
    const [name, timed] = spec.split("/");
    let reference;
    for (const arm of ARMS) {
      const row = await page.evaluate(input => new Promise((resolve, reject) => {
        const w = new Worker("/" + input.arm + "/run.js", {type: "module"});
        w.onerror = e => reject(Error(e.message));
        w.onmessage = ({data}) => {
          w.terminate();
          if (data.error) reject(Error(data.error));
          else resolve(data);
        };
        w.postMessage(input);
      }), {arm, name, resume: !!RESUME, lean: !timed, warm: name === "jit-dual" ? 80 : 12});
      console.log(JSON.stringify(row));
      reference ??= row;
      if (RESUME) {
        for (const [i, step] of row.trace.entries()) {
          const expected = reference.trace[i];
          for (const key of ["outputs", "retirement", "sr"]) assert.deepEqual(step[key], expected[key]);
          // A negative experiment. Record every difference, including private state.
          if (step.state !== expected.state) console.error(name, arm, "save mismatch at field", i + 1);
        }
        continue;
      }
      for (const key of ["state", "outputs", "retirement"]) assert.deepEqual(row[key], reference[key], key);
      assert.equal(row.isolated, !PLAIN);
      if (PLAIN) assert(row.worker.every(v => v === 0));
      if (row.worker.length && !PLAIN) {
        assert.equal(row.worker[16], 0);
        if (name === "cpu-dual") assert(row.worker[3] > 0);
        if (name === "shared-poll") assert(row.worker[4] > 0 && row.worker[3] === 0);
      }
      if (row.poll.length && !timed && name === "shared-poll") assert(row.poll[2] > 0);
    }
  }
} finally {
  await browser?.close();
  server.close();
}
