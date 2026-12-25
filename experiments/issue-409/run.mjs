// Run from the repository root after applying the source patch.
import assert from "node:assert/strict";
import { writeFileSync, mkdirSync } from "node:fs";
import { chromium } from "playwright";

const args = process.argv.slice(2);
const guests = {
  prism:["--disc","web/prism-courier.iso"],
  stress:["--disc","target/409/stress.iso"],
  lab:["--disc","web/hardware-lab.cue","--track","web/hardware-lab.iso","--track","web/hardware-lab-audio.bin"],
  loop:[],
};
const out="target/409/runs";
mkdirSync(out,{recursive:true});
const browser=globalThis.batchBrowser=await chromium.launch({channel:"chrome",args:["--enable-gpu"]});
let serial=0;
async function run(test,guest,mode,index,warmup,fields,paced,extra=[]) {
  const label=[test,guest,index,mode].join("-");
  process.env.CAPACITY409="1";
  process.argv=[process.execPath,"scripts/benchmark-player.mjs",
    "--web",process.env.WEB409 ?? "web","--label",label,"--pkg",test==="stock" ? "web/pkg":"target/409/pkg",
    "--warmup",String(warmup),"--fields",String(fields),"--runs","1",
    "--display-filter",test==="clean" ? "clean":"s-video","--gpu",
    "--resident",mode,...(paced?[]:["--unpaced"]),...(guest==="mixed"?["--disc","target/409/mixed.iso"]:guests[guest]),...extra];
  const log=console.log;
  let data;
  try {
    console.log=s=>{data=JSON.parse(s)};
    await import("../../scripts/benchmark-player.mjs?run="+serial++);
  } finally {
    console.log=log;
    await globalThis.batchPage?.close();
  }
  writeFileSync(out+"/"+label+".json",JSON.stringify(data,null,2));
  const [w]=data.windows;
  log(label,w.range,w.fps.toFixed(1),w.active,w.reasons,w.metrics.replayMs.map(x=>x.toFixed(2)));
  assert.equal(w.range[0],warmup);
  assert.equal(w.fields,fields);
  assert(data.final.display.peakPendingFrames<=2);
  const active=["prism","stress"].includes(guest) && ["on","time","oracle"].includes(mode);
  if(guest==="mixed") assert(w.active>0 && w.active<fields);
  else assert.equal(w.active,active?fields:0);
  if (active) assert.equal(w.adapter[2],false);
  if (["loss","transport","missing"].includes(mode))
    assert.match(w.reasons.join(" "),new RegExp({loss:"lost",missing:"unavailable",transport:"transfer failed"}[mode]));
}
try {
  for(const test of args) {
    if(test==="verify"){
      for(const scene of ["stress","prism","lab","loop","mixed"])
        await run(test,scene,"oracle",0,64,50,false);
      for(const mode of ["loss","transport","missing","time"])
        await run(test,"stress",mode,0,64,64,false);
    } else if(test==="steady"){
      for (const guest of ["prism","stress"])
        for (const [i,mode] of ["off","on","on","off"].entries())
          await run(test,guest,mode,i,340,180,true);
    } else if(test==="stock"){
      for (const guest of Object.keys(guests)) await run(test,guest,"off",0,80,144,false);
    } else {
      assert(["capacity","paced","clean","cached","timed"].includes(test));
      for(const guest of test==="cached"?["prism"]:["clean","timed"].includes(test)?["stress"]:Object.keys(guests)) {
        for(const [i,mode] of ["off","on","on","off"].entries())
          await run(test,guest,mode,i,test==="cached"?340:80,144,
            ["paced","clean"].includes(test),test==="timed"?["--cpu","timed"]:[]);
      }
    }
  }
} finally {await browser.close()}
