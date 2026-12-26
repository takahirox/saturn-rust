// SPDX-License-Identifier: MIT
// Controlled opportunity test only. There is no Worklet in the lab.
// Give the burst policy a fixed 20 ms estimate of remaining audio.
import {readFileSync,writeFileSync} from "node:fs";
const read=ext=>readFileSync("experiments/issue-464/lab."+ext,"utf8");
const script=read("js").replace("const surfaces =",`
    let tick=now(),period=info.ticks.at(-1)-info.ticks.at(-2),last=-Infinity;
    if(policy==="reserve") requestAnimationFrame(function pulse(){
      const t=now();
      if(t>tick && t-tick<50) period=t-tick;
      tick=t;
      requestAnimationFrame(pulse);
    });
    const surfaces =`)
  .replace('if (policy === "raf")',`
        const start=now(), left=tick+period-start;
        if(policy==="reserve" && start-last<period/2 && last>=tick && left>0){
          await sleep(Math.min(left,period/2,20-128/44.1));
          f.wait=now()-start;
        }
        if (policy === "raf")`)
  .replace("const current = context.getCurrentTexture();",`
        let current=context.getCurrentTexture();
        for(let i=0;policy==="reserve" && current===prior && i<8;i++){
          await sleep(1);
          current=context.getCurrentTexture();
        }
        if(policy==="reserve" && current===prior) throw Error("expired texture");`)
  .replace("f.submit = now();","last=f.submit=now();");
const program=read("mjs").replace('readFileSync(new URL("lab.js",import.meta.url))',JSON.stringify(script))
  .replace('["nested","direct","page"]','["direct"]')
  .replace('["immediate","raf"]','["immediate","reserve"]');
writeFileSync("target/lab468.mjs",program);
await import("../../target/lab468.mjs");
