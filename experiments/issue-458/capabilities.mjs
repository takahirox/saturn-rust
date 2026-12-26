// SPDX-License-Identifier: MIT
// Check the APIs needed by the nested Video Worker over loopback.
import {webkit,firefox} from "playwright";
import {existsSync} from "node:fs";
import {createServer} from "node:http";
import {once} from "node:events";
const inner=`onmessage=async()=>{
  try{
    const adapter=await navigator.gpu?.requestAdapter();
    postMessage({gpu:!!navigator.gpu,adapter:!!adapter,
      canvas:!!new OffscreenCanvas(1,1).getContext("webgpu")});
  }catch(e){postMessage(String(e))}
}`;
const outer=`try{
  const child=new Worker("/inner.js");
  child.onerror=e=>postMessage(e.message);
  child.onmessage=e=>postMessage(e.data);
  child.postMessage(1);
}catch(e){postMessage(String(e))}`;
const server=createServer((req,res)=>{
  const html=req.url==="/";
  res.setHeader("Content-Type",html?"text/html":"text/javascript");
  res.end(html?"<canvas></canvas>":req.url==="/inner.js"?inner:outer);
});
server.listen(0,"127.0.0.1");
await once(server,"listening");
try{
  for(const engine of [firefox,webkit]){
    const path=engine===webkit && process.env.WEBKIT458 || engine.executablePath();
    if(!existsSync(path)){
      console.log(engine.name(),"not installed for this Playwright version");
      continue;
    }
    const browser=await engine.launch({executablePath:path,timeout:15000});
    try{
      const page=await browser.newPage();
      await page.goto("http://127.0.0.1:"+server.address().port,{timeout:10000});
      console.log(engine.name(),browser.version(),await page.evaluate(()=>({
        secure:isSecureContext,page:!!navigator.gpu,transfer:!!HTMLCanvasElement.prototype.transferControlToOffscreen
      })));
      const info=await Promise.race([page.evaluate(async()=>{
        const parent=new Worker("/outer.js");
        const worker=await new Promise(resolve=>{
          parent.onmessage=e=>resolve(e.data);
          parent.onerror=e=>resolve(e.message);
          setTimeout(()=>resolve("timeout"),5000);
        });
        parent.terminate();
        return worker;
      }),new Promise(resolve=>setTimeout(()=>resolve("no nested Worker response in 10 s"),10000).unref())]);
      console.log(engine.name(),browser.version(),info);
    }finally{await browser.close()}
  }
}finally{server.close()}
