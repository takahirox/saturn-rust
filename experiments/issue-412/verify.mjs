import { chromium } from "playwright";
import { createServer } from "node:http";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import assert from "node:assert/strict";

const [base,candidate,guests]=process.argv.slice(2);
const assets=new Map();
for (const [prefix,path] of [["/a",base],["",candidate]]) {
  for (const f of ["saturn_rust.js","saturn_rust_bg.wasm","saturn_rust_compatible_bg.wasm"])
    assets.set(prefix+"/pkg/"+f,await readFile(path+"/pkg/"+f));
}
for (const f of ["slave.js","owner.js","oracle.js","capacity.js"]) assets.set("/"+f,await readFile(new URL(f,import.meta.url)));
for (const f of ["cpu-dual","jit-dual","cpu-single","mixed-dual","reads","producer","consumer","writers","dual-poll","shared-poll","slave-raster","sh7604","dual-sh2"])
  assets.set("/"+f,await readFile(guests+"/"+f+".bin"));
assets.set("/","<!doctype html>");
const server=createServer((req,res)=>{
  if (!assets.has(req.url)) return res.writeHead(404).end();
  res.writeHead(200,{"Cross-Origin-Opener-Policy":"same-origin","Cross-Origin-Embedder-Policy":"require-corp",
    "Content-Type":req.url.endsWith(".wasm")?"application/wasm":req.url==="/"?"text/html":"text/javascript"});
  res.end(assets.get(req.url));
});
server.listen(0,"127.0.0.1");await once(server,"listening");
let browser;
try {
  browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  const p=await browser.newPage();
  await p.goto("http://127.0.0.1:"+server.address().port);
  if (process.argv.includes("--capacity")) {
    const workloads=["cpu-dual","mixed-dual","producer","consumer","dual-poll","shared-poll","cpu-single","jit-dual"];
    for (const name of process.argv.includes("--shared-poll") ? ["shared-poll"] : workloads) {
      const warm=name==="jit-dual"?80:12;
      let reference;
      for(const arm of ["A","B","B","A"]){
        const row=await p.evaluate(data=>new Promise((resolve,reject)=>{
          const w=new Worker("/capacity.js",{type:"module"});
          w.onerror=e=>reject(Error(e.message));
          w.onmessage=({data})=>{w.terminate();data.error?reject(Error(data.error)):resolve(data)};
          w.postMessage(data);
        }),{arm,name,lean:true,warm});
        reference??=row;
        for(const key of ["state","outputs","slave"]) assert.equal(row[key],reference[key],name+" "+key);
        if (arm==="B" && name.endsWith("-dual")) assert(row.commits>0);
        if (name==="shared-poll") {
          assert.deepEqual(row.turns, reference.turns);
          assert.deepEqual(row.polls, reference.polls);
          assert(row.turns.every((n,i)=>n>0 && row.polls[i]>n));
          if (arm==="B") {
            assert(row.jobs>0 && row.rollbacks>0 && row.cooldown>0 && !row.failed);
            assert(row.predicted>0 && row.writes>0 && row.discardedClocks>0);
          }
        }
        console.log(JSON.stringify(row));
      }
    }
  } else for(const fault of ["","late","stale","failed"]){
    const rows=await p.evaluate(fault=>new Promise((resolve,reject)=>{
      const w=new Worker("/oracle.js",{type:"module"});
      w.onerror=e=>reject(Error(e.message));
      w.onmessage=({data})=>{w.terminate();data.error?reject(Error(data.error)):resolve(data)};
      w.postMessage(fault);
    }),fault);
    console.log(JSON.stringify({fault,rows}));
    for(const row of rows) {
      if(["failed","stale"].includes(fault))assert(row.errors===1 && row.commits===0);
      else if (row.name==="shared-poll") assert(!row.errors && row.rollbacks>0);
      else if (row.name.endsWith("-dual"))assert(row.commits>0);
    }
  }
} finally {await browser?.close();server.close()}
