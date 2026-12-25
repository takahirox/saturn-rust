// SPDX-License-Identifier: MIT
// Direct browser Wasm, fixed guest work. Run from the repository root.
import { chromium } from "playwright";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { once } from "node:events";
import assert from "node:assert/strict";

const assets = new Map();
for (const [variant, dir] of [["A","target/main/web/pkg"], ["B","web/pkg"]]) {
  for (const name of ["saturn_rust.js","saturn_rust_bg.wasm","saturn_rust_compatible_bg.wasm"])
    assets.set('/'+variant+'/'+name, await readFile(dir+'/'+name));
}
const guests = ["local","shared","dma","mixed","dmac-bus","cache","dual-sh2","sh7604"];
for (const guest of [...guests,"linked"]) assets.set('/'+guest, await readFile('target/guests/'+guest+'.bin'));
const golden = (await readFile("tests/fixtures/dmac-bus.tsv","utf8")).trim().split(/\s+/).map(w=>parseInt(w,16));
const server = createServer((req,res) => {
  if (req.url === "/") return res.end("<!doctype html><title>410</title>");
  if (!assets.has(req.url)) return res.writeHead(404).end();
  res.setHeader('Content-Type',req.url.endsWith('.js')?'text/javascript':'application/wasm');
  res.end(assets.get(req.url));
});
server.listen(0,'127.0.0.1');
await once(server,'listening');
const browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL});
try {
  const list = process.argv.slice(2);
  for (const scenario of list.length ? list : [...guests,"lean","jit","lean-jit"]) {
    const verify = guests.indexOf(scenario)>=4;
    const guest = guests.includes(scenario) ? scenario : scenario==="lean"?"shared":"linked";
    const order = verify ? "ABB" : scenario==="jit" ? "ACBBCAL" : "ACBBCA";
    let expected;
    for (const [index, variant] of [...order].entries()) {
      const page = await browser.newPage();
      await page.goto('http://127.0.0.1:'+server.address().port+'/');
      const result = await page.evaluate(async ({variant,scenario,guest,verify,golden}) => {
        const api = await import('/'+(variant==="A"?"A":"B")+'/saturn_rust.js');
        const exports = await api.default();
        const bios = new Uint8Array(await (await fetch('/'+guest)).arrayBuffer());
        let m = new api.Emulator();
        if (guest==="dmac-bus") {
          m.reset_bios(bios);
          m.run_steps(10000);
          for(const base of [0x0601c000,0x0601c100]) {
            golden.forEach((v,i)=>{ if(m.read_long(base+i*4)!==v) throw Error("DMAC result "+i); });
          }
          if(m.exception_count()!=="8" || m.slave_exception_count()!=="8") throw Error("IRQ count");
          m.free(); m=new api.Emulator();
        }
        const setup = () => {
          m.set_fast_mode(true);
          m.set_lean_cpu(scenario.startsWith("lean"));
          m.region_interpret(!scenario.includes("jit"));
          m.phase_mode?.(variant==="C"?1:2, false);
        };
        m.reset_bios(bios);
        setup();
        const warm = verify?0:scenario.includes("jit")?80:8;
        const step = () => {
          m.advance_frame();
          return [m.audio_samples(8192),m.framebuffer()];
        };
        const digest = async data => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",data)),
          x=>x.toString(16).padStart(2,"0")).join("");
        for (let i=0;i<warm;i++) {
          step();
          if (scenario.includes("jit") && variant!=="L" && i>=63) await new Promise(resolve=>setTimeout(resolve,0));
        }
        const count = () => Number(m.instruction_count())+Number(m.slave_instruction_count());
        const before=count(), jit=m.region_stats()[2];
        let frames=[], gaps=[];
        for (let i=0;i<(verify?5:24);i++) {
          if (verify && i===1) {
            const next=m.prepare_state(m.save_state());
            m.free(); m=next; setup();
          }
          if (verify && i===2) m.set_fast_mode(false);
          if (verify && i===3) { m.reset_bios(bios); setup(); }
          const start=performance.now();
          frames.push(step());
          gaps.push(performance.now()-start);
        }
        gaps.sort((a,b)=>a-b);
        const work = [count()-before,m.peripheral_clocks(),m.audio_generated(),m.audio_dropped()];
        const hashes = [await digest(m.save_state())];
        for(const frame of frames) for(const data of frame) hashes.push(await digest(data));
        const output=await digest(new TextEncoder().encode(hashes.join("")));
        const compiled=m.region_stats()[2]-jit;
        m.phase_mode?.(variant==="C"?1:2,true);
        const total=count();
        step();
        return {work,output,compiled,bytes:exports.memory.buffer.byteLength,
          fps:1000*gaps.length/gaps.reduce((a,b)=>a+b),ms:[.5,.95,.99].map(q=>gaps[Math.ceil(q*gaps.length)-1]),
          stalls:gaps.filter(n=>n>33).length,probeWork:count()-total,stats:Array.from(m.phase_stats?.()??[],Number)};
      }, {variant,scenario,guest,verify,golden});
      await page.close();
      console.log(JSON.stringify({scenario,variant,index,...result}));
      const comparable = [result.work,result.output];
      expected ??= comparable;
      assert.deepEqual(comparable,expected,scenario+' '+variant);
    }
  }
} finally {
  await browser.close();
  server.close();
}
