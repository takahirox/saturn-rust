import { chromium } from "playwright";
import { createServer } from "node:http";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import assert from "node:assert/strict";

const jit = process.argv.includes("--jit");
const verify = jit || process.argv.includes("--verify");
const trial = process.argv.includes("--trial");
const server = createServer(async (req,res)=>{
  if(req.url!=="/plain") res.setHeader("Cross-Origin-Opener-Policy","same-origin");
  res.setHeader("Cross-Origin-Embedder-Policy","require-corp");
  const match = /^\/(A|B)\/(pkg\/saturn_rust(?:_bg.wasm|_compatible_bg.wasm|.js)|peer.js|probe.js|link.js)$/.exec(req.url);
  if (!match) { res.setHeader("Content-Type","text/html"); res.end("ready"); return; }
  const [,side,file] = match;
  const dir = file.startsWith("pkg/") ? (side==="A"?"target/A":"target/B/web") : "experiments/lookahead";
  res.setHeader("Content-Type",file.endsWith(".wasm")?"application/wasm":"text/javascript");
  const bytes = await readFile(dir+"/"+file);
  // Let the asynchronous region compiler install links between fields.
  // Keep the synchronous capacity driver identical in all timed runs.
  if (jit && file==="probe.js") {
    res.end(bytes.toString().replace("i<warm;i++) frame(false);",
      "i<warm;i++) { frame(false); await new Promise(resolve=>setTimeout(resolve,0)); }"));
  } else res.end(bytes);
});
server.listen(0,"127.0.0.1");
await once(server,"listening");
const browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL ?? "chrome"});
try {
  const page = await browser.newPage();
  const origin = "http://127.0.0.1:"+server.address().port;
  await page.goto(origin);
  const guests = trial ? ["cpu-dual"] : ["cpu-dual","cpu-single","handshake","mixed-dual","dual-poll"];
  if (verify) guests.push("dual-sh2","dmac-bus","slave-raster");
  for (const guest of guests) {
    const rom = await readFile("target/guests/"+guest+".bin");
    const dual = ["cpu-dual","mixed-dual"].includes(guest);
    if(jit && !dual) continue;
    for (const lean of jit ? [true] : dual && !trial ? [false,true] : [false]) {
      const warm = jit ? 90 : lean ? 70 : verify ? 0 : 6;
      const count = verify ? 4 : trial ? 3 : 30;
      const modes = verify ? [0,1,2,...(guest==="cpu-dual" && !lean ? ["missing","late","stale"]:[])] :
        trial ? [0,2,1] : [0,2,1,1,2,0];
      let expected;
      for(const item of modes) {
        const fault = typeof item==="string" ? item : "";
        const mode = fault ? 2 : item;
        if (fault==="missing") {
          await page.goto(origin+"/plain");
          assert.equal(await page.evaluate(()=>crossOriginIsolated),false);
        }
        const result = await page.evaluate(args=>new Promise((resolve,reject)=>{
          const w = new Worker((args.mode?"/B":"/A")+"/probe.js",{type:"module"});
          const timer = setTimeout(()=>reject(Error("timeout")),60000);
          w.onerror = e=>reject(Error(e.message));
          w.onmessage = ({data})=>{clearTimeout(timer);w.terminate();resolve(data);};
          w.postMessage(args);
        }),{rom:new Uint8Array(rom),mode,warm,count,lean,fault,verify,guest});
        if (fault==="missing") await page.goto(origin);
        console.log(JSON.stringify(result));
        assert(!result.error);
        if (jit && !mode) assert(result.jit[0]>0,"compiled baseline required");
        expected ??= result.checks;
        assert.deepEqual(result.checks,expected,guest);
        if (mode && (guest==="cpu-dual" || (dual && lean)) && !fault) {
          assert(result.stats[2]>0 && result.stats[10]===0,"active worker required");
        } else if (mode) {
          assert.equal(result.stats[2],0);
          if (fault) assert.equal(result.stats[10],1);
        }
      }
    }
  }
} finally {
  server.close();
  server.closeAllConnections();
  await browser.close();
}
