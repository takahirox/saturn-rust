// SPDX-License-Identifier: MIT
// Only use a new test tab on an authorized, already debugging device.
import {execFileSync} from "node:child_process";
import {writeFileSync} from "node:fs";
import {chromium} from "playwright";
const adb=(...args)=>execFileSync("adb",args,{encoding:"utf8"}).trim();
export async function phone(){
  const port=adb("forward","tcp:0","localabstract:chrome_devtools_remote");
  let connection, page, reverse;
  function cleanup(){
    if(reverse) adb("reverse","--remove",reverse);
    reverse=null;
  }
  async function close(){
    await page?.close().catch(()=>{});
    cleanup();
    await connection?.close();
    adb("forward","--remove","tcp:"+port);
  }
  try {
    connection=await chromium.connectOverCDP("http://127.0.0.1:"+port,{timeout:10000});
    return {version:()=>connection.version(),close,
      async newPage(){
        cleanup();
        page=await connection.contexts()[0].newPage();
        const owned=page;
        // A suspended tab can stop delivering even a page-side timeout.
        const evaluate=page.evaluate.bind(page);
        let pending=null;
        if(process.env.DIAG466){
          page.evaluate=async(fn,...args)=>{
            pending=String(fn).slice(0,92);
            const result=await evaluate(fn,...args);
            pending=null;
            return result;
          };
        }
        const guard=setTimeout(async()=>{
          try {
            if(process.env.DIAG466){
              const read=await Promise.race([
                evaluate(()=>{
                  const s=globalThis.playbackMeasurement;
                  return {state:document.visibilityState,audio:s?.app.audio.context?.state,
                    fields:s?.fields(),next:s?.app.emulator.client?.nextFrame,
                    rows:s?.frames.map(f=>[f.sequence,f.maxError,f.reason,f.rawCheck,f.completed,f.reuse])};
                }),new Promise(ok=>setTimeout(ok,2000))]);
              writeFileSync("target/device-"+process.pid+".json",JSON.stringify({pending,read}));
            }
          } finally {await owned.close().catch(()=>{})}
        },60000);
        page.once("close",()=>clearTimeout(guard));
        const wait=page.waitForFunction.bind(page);
        page.waitForFunction=(fn,arg,opts)=>wait(fn,arg,{...opts,polling:25});
        const navigate=page.goto.bind(page);
        page.goto=async url=>{
          const addr=new URL(url);
          if(addr.hostname!=="127.0.0.1") throw Error("expected local server");
          const remote=adb("reverse","tcp:0","tcp:"+addr.port);
          reverse="tcp:"+remote;
          addr.port=remote;
          page.testOrigin=addr.origin;
          return navigate(addr.href);
        };
        return page;
      }};
  } catch(error){ await close(); throw error; }
}
