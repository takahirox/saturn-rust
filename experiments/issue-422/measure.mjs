// Run from the repository root. Use the same mailbox and serial oracle as #412.
import { chromium } from "playwright";
import { createServer } from "node:http";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import assert from "node:assert/strict";

const [mode, base, snapshot, fine, multi, guests] = process.argv.slice(2);
const fallback = mode === "fallback";
const extra = ["disjoint", "overlap", "sparse", "mixed-overlap"];
const names = mode === "boundaries" ? ["dma-irq"] : [
  "cpu-dual", "mixed-dual", "cpu-single", "reads", "producer", "consumer",
  "writers", "dual-poll", "shared-poll", "jit-dual", "slave-raster", "sh7604", "dual-sh2", ...extra];
const assets = new Map([["/", "<!doctype html>"]]);
const original = file => readFile("experiments/issue-412/" + file, "utf8");
for (const name of names) assets.set("/" + name, await readFile(guests + "/" + name + ".bin"));
for (const [arm, path] of Object.entries({ A:base, S:snapshot, F:fine, B:multi })) {
  for (const f of ["saturn_rust.js", "saturn_rust_bg.wasm", "saturn_rust_compatible_bg.wasm"]) {
    const file = process.env.COMPAT && f.endsWith(".wasm") ? "saturn_rust_compatible_bg.wasm" : f;
    assets.set("/" + arm + "/pkg/" + f, await readFile(path + "/pkg/" + file));
  }
  for (const f of ["owner.js", "slave.js"]) assets.set("/" + arm + "/" + f, await original(f));
  const capacity = (await original("capacity.js"))
    .replace("./a/pkg/", "/A/pkg/")
    .replace('arm==="B"', 'arm!=="A"')
    .replace("const fields=[]", `const sample = () => {
      const [master, slave] = progress();
      return {
        fields:Number(m.frames()), master:Number(m.instruction_count()),
        starts:master[10], copies:master[11], work:master[12],
        exceptions:Number(m.slave_exception_count()), vblanks:slave[11], updates:slave[12]
      };
    };
    const initial = name==="dma-irq" && sample();
    const fields=[]`)
    .replace("if (start)", `if (initial) {
      const end = sample();
      result.events = Object.fromEntries(Object.keys(end).map(k => [k,end[k]-initial[k]]));
      result.destination = m.read_long(0x06002084);
      result.verified = end.copies;
    }
    if (start)`)
    .replace("postMessage(result)", `if (after) {
      result.stats = after.map((v,i)=>i===23?v:v-before[i]);
      result.peak = report412().peak;
      result.errors = report412().errors;
    }
    postMessage(result)`);
  assets.set("/" + arm + "/capacity.js", capacity);
}
const oracle = (await original("oracle.js")).replace("./a/pkg/", "/A/pkg/")
  .replace('["cpu-dual","jit-dual"', '[...'+JSON.stringify(extra)+',"cpu-dual","jit-dual"');
assets.set("/B/oracle.js", oracle);

const server = createServer((req,res) => {
  if (!assets.has(req.url)) return res.writeHead(404).end();
  if (!fallback) {
    res.setHeader("Cross-Origin-Opener-Policy","same-origin");
    res.setHeader("Cross-Origin-Embedder-Policy","require-corp");
  }
  res.setHeader("Content-Type",req.url.endsWith(".wasm")?"application/wasm":req.url==="/"?"text/html":"text/javascript");
  res.end(assets.get(req.url));
});
server.listen(0,"127.0.0.1");
await once(server,"listening");
let browser;
try {
  browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  const p = await browser.newPage();
  await p.goto("http://127.0.0.1:" + server.address().port);
  assert.equal(await p.evaluate(()=>crossOriginIsolated), !fallback);
  const run = (path, data) => p.evaluate(({path,data})=>new Promise((resolve,reject)=>{
    const w = new Worker(path,{type:"module"});
    w.onerror = e => reject(Error(e.message));
    w.onmessage = ({data}) => {
      w.terminate();
      data.error ? reject(Error(data.error)) : resolve(data);
    };
    w.postMessage(data);
  }), {path,data});
  if (mode==="capacity" || mode==="boundaries") {
    for (const name of names) {
      let reference;
      for (const arm of "ASFBBFSA") {
        const row = await run("/"+arm+"/capacity.js", {arm,name,lean:true,warm:name==="jit-dual"?80:12});
        reference ??= row;
        for (const key of ["state","outputs","slave","turns","polls","events","destination","verified"]) {
          assert.deepEqual(row[key],reference[key],name+" "+arm+" "+key);
        }
        if (row.stats) assert(!row.errors && !row.stats[16]);
        if (name==="dma-irq") {
          const e = row.events;
          assert.equal(e.fields,32);
          assert.equal(e.vblanks,e.fields);
          assert.equal(e.exceptions,e.vblanks);
          assert(e.copies >= e.fields);
          assert.equal(e.starts,e.copies);
          assert.equal(row.destination,row.verified);
          assert(e.master>0 && e.work>0 && row.slave>0 && e.updates>0);
          if (arm!=="A") {
            assert(row.commits>0 && row.instructions>0 && row.stats[6]>0);
            const dma = row.stats[12], irq = row.stats[18];
            assert(dma>0 && irq>0, "missing DMA or IRQ rejection");
            assert(row.stats[4]>=dma+irq && row.stats[5]>0);
          }
          if (arm==="B") assert(row.stats[30]>0, "no forwarded WRAM inputs");
        }
        if (arm!=="A" && name.endsWith("-dual")) assert(row.commits>0);
        if (arm==="B" && name==="overlap") assert(row.stats[29]>0 && row.stats[30]>0);
        if (name==="shared-poll") assert(row.turns.every((n,i)=>n>0 && row.polls[i]>n));
        console.log(JSON.stringify(row));
      }
    }
  } else {
    assert(["oracle","fallback"].includes(mode));
    for (const fault of fallback ? [""] : ["","late","stale","failed"]) {
      const rows = await run("/B/oracle.js",fault);
      for (const row of rows) {
        if (fallback) assert(!row.errors && !row.commits && !row.rollbacks);
        else if (["failed","stale"].includes(fault)) assert(row.errors===1 && !row.commits);
        else if (row.name.endsWith("-dual")) assert(row.commits>0);
      }
      console.log(JSON.stringify({fault,rows}));
    }
  }
} finally {
  await browser?.close();
  server.close();
}
