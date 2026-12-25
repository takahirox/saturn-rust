// Reuse the existing end-to-end UI assertions with the candidate modules.
import assert from "node:assert/strict";
import {createServer} from "node:http";
import {once} from "node:events";
import {readFile} from "node:fs/promises";
import {chromium} from "playwright";
import {instrumentBrowser} from "../../scripts/browser-transport.mjs";
import {digitalInput} from "../../scripts/digital-input.mjs";
import {wakeLockPlayback} from "../../scripts/wake-lock.mjs";
import {mobilePlayer} from "../../scripts/mobile-player.mjs";

const mode=process.argv[2];
if(!["async","page","on"].includes(mode)) throw Error("choose async, page or on");
const server=createServer(async(req,res)=>{
  const path=new URL(req.url,"http://localhost").pathname.slice(1)||"index.html";
  if(req.method!=="GET" || !/^(pkg\/)?[a-z0-9._-]+$/i.test(path) ||
     path==="service-worker.js") return res.writeHead(404).end();
  try {
    const pkg=mode==="on"?"base":"new", web=mode==="on"?"base":"refined";
    const file=path.startsWith("pkg/")?"target/445/"+pkg+"/target/409/"+path:"target/445/"+web+"/web/"+path;
    const bytes=await readFile(file);
    res.setHeader("Content-Type",path.endsWith(".wasm")?"application/wasm":
      path.endsWith(".js")?"text/javascript":path.endsWith(".css")?"text/css":"text/html");
    if(mode==="on") {
      if(path==="video-worker.js") res.write('self.residentTest="on";\n');
    } else if(["playback-client.js","playback-worker.js","video-worker.js"].includes(path))
      res.write("self.directTest="+JSON.stringify(mode)+";\n");
    res.end(bytes);
  } catch {res.writeHead(404).end()}
});
server.listen(0,"127.0.0.1");
await once(server,"listening");
const url="http://127.0.0.1:"+server.address().port+"/";
const browser=await chromium.launch({channel:process.env.SHELL145?undefined:"chrome",args:["--enable-gpu","--autoplay-policy=document-user-activation-required"]});
try {
  const probe=await browser.newPage();
  await probe.addInitScript(()=>{
    const totals=window.handoffs={raw:0,gl:0,close:0};
    function wrap(proto,key,counter) {
      const method=proto[key];
      proto[key]=function(...args) {
        if(this instanceof ImageBitmap || args.some(a=>a instanceof ImageBitmap))
          totals[counter]++;
        return method.apply(this,args);
      };
    }
    wrap(ImageBitmap.prototype,"close","close");
    wrap(CanvasRenderingContext2D.prototype,"drawImage","raw");
    for(const key of ["texImage2D","texSubImage2D"]) wrap(WebGL2RenderingContext.prototype,key,"gl");
  });
  await probe.goto(url);
  await probe.waitForFunction(()=>document.querySelector("#status").textContent==="Ready");
  await probe.locator("#disc").setInputFiles("target/409/sparse.iso");
  await probe.locator("#display-filter").selectOption("s-video");
  await probe.locator("#play").click();

  const result=await probe.evaluate(async()=>{
    const {emulator:m}=await import("./app.js");
    let initial,first,last,frames=0,bitmaps=0;
    await new Promise(ok=>{
      const old=m.client.onFrame;
      m.client.onFrame=packet=>{
        if(packet.fields<=90) return old(packet);
        if(!initial) {
          initial={...window.handoffs};
          first=packet.fields;
        }
        last=packet.fields;
        if (packet.pixels instanceof ImageBitmap) bitmaps++;
        old(packet);
        if(++frames===64) {m.client.onFrame=old; ok()}
      };
    });
    const counts=Object.fromEntries(Object.entries(window.handoffs).map(([k,v])=>[k,v-initial[k]]));
    return {first,last,bitmaps,counts,direct:document.querySelector("#direct")?.hidden===false};
  });
  console.log(mode,result);
  assert.equal(result.direct,mode!=="on");
  assert.equal(result.last-result.first,63);
  assert.equal(result.counts.raw,result.bitmaps);
  assert(result.counts.close<=result.bitmaps && result.counts.close>=result.bitmaps-1);
  assert.equal(result.bitmaps,mode==="on"?64:0);
  assert.equal(result.counts.gl,result.bitmaps);
  await probe.locator("#play").click();
  await probe.close();
  instrumentBrowser(browser,{operation(){}});
  for (const test of mode==="on"?[]:[digitalInput,wakeLockPlayback,mobilePlayer]) {
    try {
      let timer;
      try {
        await Promise.race([test(browser,url),new Promise((_,reject)=>{
          timer=setTimeout(()=>reject(Error("UI probe timeout")),180000);
        })]);
      } finally { clearTimeout(timer) }
      console.log(mode,test.name,"passed");
    } catch(error) {
      console.error(mode,test.name,error.stack.slice(0,600));
      process.exitCode=1;
    }
  }
} finally {
  await browser.close();
  server.close();
}
