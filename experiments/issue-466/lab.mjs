// SPDX-License-Identifier: MIT
import {readFileSync} from "node:fs";
import {phone} from "./phone.mjs";
import {writeFileSync} from "node:fs";
// Keep #464's producer, actual worker topology and observer constant.
export function changes(js){
  return js.replace('const surfaces =', `
    info.features=[...adapter.features];
    const markers=[0,1].map(()=>device.createBuffer({
      size:256,usage:GPUBufferUsage.COPY_DST|GPUBufferUsage.MAP_READ}));
    let period=info.ticks.at(-1)-info.ticks.at(-2), tick=now(), last=-Infinity;
    if(["timer","timerOnly"].includes(policy)) setInterval(()=>info.tasks=(info.tasks??0)+1,8);
    if(["deadline","tick","tickOnly"].includes(policy)) requestAnimationFrame(function pulse(){
      const t=now();
      if(t>tick && t-tick<40) period=t-tick;
      tick=t;
      requestAnimationFrame(pulse);
    });
    const surfaces =`)
    .replace("const ready = device", `const ready = ["immediate","timer","tick"].includes(policy) && device`)
    .replace('if (policy === "raf")',`if(policy==="deadline" && last>=tick && tick+period>now() && tick+period-now()<5)
          await Promise.race([raf(),sleep(tick+period-now())]);
        if (policy === "raf")`)
    .replace("device.queue.submit([draw.finish()]);", `
        const marker=markers[f.seq%2];
        if(policy==="map" || policy==="both")
          draw.copyTextureToBuffer({texture},{buffer:marker,bytesPerRow:256},[1,1]);
        device.queue.submit([draw.finish()]);
        last=now();`)
    .replace("Promise.all([ready, device.queue.onSubmittedWorkDone()])",`
        // Mapping witnesses the sampled pixel only. Keep it isolated from
        // production receipts. A final real fence drains the map-only arm.
        const mapped=(policy==="map" || policy==="both") && marker.mapAsync(GPUMapMode.READ).then(()=>{
          f.mapped=now();
          f.red=new Uint8Array(marker.getMappedRange())[0];
          marker.unmap();
        });
        const fence=(policy!=="map" || f.seq===35) &&
          device.queue.onSubmittedWorkDone().then(()=>f.fence=now());
        Promise.all([ready,mapped,fence])`)
    .replace("return {...data,samples}", "return {...data,samples,visibility:document.visibilityState}");
}
const read=name=>readFileSync(new URL("../issue-464/lab."+name,import.meta.url),"utf8");
if(process.argv[1].endsWith("/lab.mjs")){
const program=read("mjs").replace('readFileSync(new URL("lab.js",import.meta.url))',JSON.stringify(changes(read("js"))))
  .replace("entries({chromium,firefox,webkit}","entries({chromium,firefox,webkit,android:null}")
  .replace("await api.launch","engine==='android'?await globalThis.connectPhone():await api.launch")
  .replace('["nested","direct","page"]','["direct"]')
  .replace('["immediate","raf"]','process.env.COMBINE466?["tickOnly","timerOnly","deadline","single"]:process.env.PULSE466?["single","tick","timer"]:["immediate","deadline","both","map"]')
  .replace('if (data.error) break;', 'if (data.error && engine==="android") throw Error(data.error); if (data.error) break;');
globalThis.connectPhone=phone;
writeFileSync("target/lab466.mjs",program);
await import("../../target/lab466.mjs");
}
