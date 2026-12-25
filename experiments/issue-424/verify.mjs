import { chromium } from "playwright";
import { createServer } from "node:http";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import assert from "node:assert/strict";

const [base,candidate,guests,frozen]=process.argv.slice(2);
// R11 counts completed guest events. Counter indices follow player.csv.
// The timed Worker only handles cache hits. Replacement and purge require
// serial execution, so check the unsupported-slice counter.
const boundaries={
  icache:{cpu:"slave",guard:20,lean:false},
  dma:{cpu:"master",guard:12,lean:true},
  irq:{cpu:"slave",guard:18,lean:true},
};
const boundaryRun=process.argv.includes("--boundaries");
const assets=new Map();
for (const [prefix,path] of [["/a",base],["/c",frozen],["",candidate]]) {
  for (const f of ["saturn_rust.js","saturn_rust_bg.wasm","saturn_rust_compatible_bg.wasm"])
    assets.set(prefix+"/pkg/"+f,await readFile(path+"/pkg/"+f));
}
for (const f of ["slave.js","owner.js","oracle.js","capacity.js"]) assets.set("/"+f,await readFile(new URL(f,import.meta.url)));
for(const file of ["owner.js","slave.js"]) assets.set("/c/"+file,await readFile(new URL("../issue-412/"+file,import.meta.url)));
const fixtures=["stable","stride","alternate","random","dependent","cache","interrupt-entry","dmac-bus","cpu-dual","jit-dual","cpu-single","mixed-dual","reads","producer","consumer","writers","dual-poll","shared-poll","slave-raster","sh7604","dual-sh2"];
for (const f of boundaryRun?Object.keys(boundaries):fixtures)
  assets.set("/"+f,await readFile(guests+"/"+f+".bin"));
assets.set("/","<!doctype html>");
const server=createServer((req,res)=>{
  if (!assets.has(req.url)) return res.writeHead(404).end();
  const headers=process.argv.includes("--plain")?{}:{"Cross-Origin-Opener-Policy":"same-origin","Cross-Origin-Embedder-Policy":"require-corp"};
  res.writeHead(200,{...headers,
    "Content-Type":req.url.endsWith(".wasm")?"application/wasm":req.url==="/"?"text/html":"text/javascript"});
  res.end(assets.get(req.url));
});
server.listen(0,"127.0.0.1");await once(server,"listening");
let browser;
try {
  browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  const p=await browser.newPage();
  await p.goto("http://127.0.0.1:"+server.address().port);
  if (boundaryRun || process.argv.includes("--capacity")) {
    const streams=["stable","stride","alternate","random","dependent","producer","shared-poll"];
    const workloads=[...streams,"cpu-dual","mixed-dual","consumer","writers","reads","dual-poll","cpu-single","jit-dual","slave-raster","cache","dmac-bus","interrupt-entry"];
    const selected=boundaryRun?Object.keys(boundaries)
      :workloads.filter(n=>!process.env.ONLY || process.env.ONLY.split(",").includes(n));
    for (const name of selected) {
      const boundary=boundaries[name];
      const warm=name==="jit-dual"?80:6;
      let reference;
      const arms=streams.includes(name)?"ACNPFB":"ACB";
      const order=arms+[...arms].reverse().join("");
      for(const arm of order.repeat(boundary?2:1)){
        const row=await p.evaluate(data=>new Promise((resolve,reject)=>{
          const w=new Worker("/capacity.js",{type:"module"});
          w.onerror=e=>reject(Error(e.message));
          w.onmessage=({data})=>{w.terminate();data.error?reject(Error(data.error)):resolve(data)};
          w.postMessage(data);
        }),{arm,name,lean:boundary?.lean??true,warm,eventCPU:boundary?.cpu});
        reference??=row;
        for(const key of ["state","outputs","slave"]) assert.equal(row[key],reference[key],name+" "+key);
        if (boundary) {
          assert(row.master>0 && row.slave>0 && row.events>0,name+" progress");
          for (const key of ["master","events","jit"]) assert.equal(row[key],reference[key],name+" "+key);
          if (name==="irq") assert.equal(row.events,16);
          if (arm!=="A") {
            assert(row.stats[6]>0 && row.commits>0 && row.instructions>0,name+" activation");
            assert(row.stats[4]>0 && row.stats[boundary.guard]>0,name+" fallback");
            assert.equal(row.stats[16],0);
            assert.equal(row.stats[25],boundary.lean?row.commits:0);
          }
        }
        if (arm==="B" && name.endsWith("-dual")) assert(row.commits>0);
        if (arm==="B" && ["stride","alternate","shared-poll"].includes(name)) assert(row.stats[28]>0);
        if (arm==="B" && ["random","dependent"].includes(name)) assert(row.stats[30]>0);
        if (name==="shared-poll") {
          assert.deepEqual(row.turns, reference.turns);
          assert.deepEqual(row.polls, reference.polls);
          assert(row.turns.every((n,i)=>n>0 && row.polls[i]>n));
          if (arm==="C") {
            assert(row.jobs>0 && row.rollbacks>0 && row.cooldown>0 && !row.failed);
            assert(row.predicted>0 && row.writes>0 && row.discardedClocks>0);
          }
        }
        console.log(JSON.stringify(row));
      }
    }
  } else for(const fault of process.argv.includes("--plain")?["plain"]:["","late","stale","reordered","failed","wrong","oldWord","delayWord"]){
    const rows=await p.evaluate(fault=>new Promise((resolve,reject)=>{
      const w=new Worker("/oracle.js",{type:"module"});
      w.onerror=e=>reject(Error(e.message));
      w.onmessage=({data})=>{w.terminate();data.error?reject(Error(data.error)):resolve(data)};
      w.postMessage(fault);
    }),fault);
    console.log(JSON.stringify({fault,rows}));
    for(const row of rows) {
      if(fault==="plain") assert(!row.errors && !row.stats[6] && !row.commits);
      else if(fault==="wrong") assert(row.stats[26]>row.stats[27] && row.stats[37]>0);
      else if(fault==="oldWord") assert(row.stats[31]>0 && !row.stats[29] && row.stats[4]>0);
      else if(fault==="delayWord") assert(row.stats[30]>0);
      else if(["failed","stale","reordered"].includes(fault))assert(row.errors===1 && row.commits===0);
      else if (row.name==="shared-poll") assert(!row.errors && row.rollbacks>0);
      else if (row.name.endsWith("-dual"))assert(row.commits>0);
    }
  }
} finally {
  server.close();
  server.closeAllConnections();
  await browser?.close();
}
