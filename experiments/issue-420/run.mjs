// Run at the repository root with the three frozen packages.
import assert from "node:assert/strict";
import {writeFileSync, mkdirSync} from "node:fs";
import {chromium} from "playwright";

const root="target/420";
const guests={
  prism:["--disc","web/prism-courier.iso"],
  lab:["--disc","web/hardware-lab.cue","--track","web/hardware-lab.iso","--track","web/hardware-lab-audio.bin"],
  loop:[],
};
const out=root+"/runs";
mkdirSync(out,{recursive:true});
const browser=globalThis.batchBrowser=await chromium.launch({channel:"chrome",args:["--enable-gpu"]});
let serial=0;
async function run(test,guest,mode,index,warmup,fields,paced,extra=[]) {
  const label=[test,guest,index,mode].join("-");
  const tree=root+(mode==="legacy"?"/ref":"/candidate");
  process.env.CAPACITY409="1";
  process.argv=[process.execPath,"scripts/benchmark-player.mjs",
    "--web",tree+"/web","--label",label,"--pkg",mode==="off"?"target/409/pkg":tree+"/target/409/pkg",
    "--warmup",String(warmup),"--fields",String(fields),"--runs","1",
    "--display-filter",test==="clean"?"clean":"s-video","--gpu",
    "--resident",mode,...(paced?[]:["--unpaced"]),...(guests[guest]??["--disc","target/409/"+guest+".iso"]),...extra];
  const log=console.log;
  let data;
  try {
    console.log=s=>{data=JSON.parse(s)};
    await import("../../target/420/candidate/scripts/benchmark-player.mjs?run="+serial++);
  } finally {
    console.log=log;
    await globalThis.batchPage?.close();
  }
  writeFileSync(out+"/"+label+".json",JSON.stringify(data,null,2));
  const [w]=data.windows;
  log(label,w.range,w.fps.toFixed(1),w.active,w.full,w.partial,w.totals.reuse,w.reasons,w.adapter);
  assert.equal(w.range[0],warmup);
  assert.equal(w.fields,fields);
  assert(data.final.display.peakPendingFrames<=2);
  const active=["prism","stress","sparse"].includes(guest) && ["on","time","oracle","legacy"].includes(mode);
  if(["mixed","cycle"].includes(guest) && mode!=="off") assert(w.active>0 && w.active<fields);
  else assert.equal(w.active,active?fields:0);
  if(active) assert.equal(w.adapter[2],false);
  if(mode==="on" && active) {
    assert.equal(w.full+w.partial+w.totals.reuse,fields);
    assert.equal(w.totals.dirty+w.totals.retained,224*fields);
  }
  if (["loss","transport","missing"].includes(mode))
    assert.match(w.reasons.join(" "),new RegExp({loss:"lost",missing:"unavailable",transport:"transfer failed"}[mode]));
}

try {
  for(const test of process.argv.slice(2)) {
    if(test==="verify"){
      for(const scene of ["prism","sparse","stress","mixed","cycle","lab","loop"])
        await run(test,scene,"oracle",0,64,64,false);
      for(const mode of ["loss","transport","missing","time"])
        await run(test,"stress",mode,0,64,64,false);
      await run(test,"sparse","time",0,64,64,false);
      continue;
    }
    const matrix={
      checkpoint:["prism"], long:["lab"], repeat:["prism","sparse","stress","mixed","lab","loop"],
      capacity:["prism","sparse","stress","mixed","lab","loop"],
      cached:["prism","sparse"], paced:["prism","stress","lab","loop","mixed"],
      steady:["prism","sparse","stress"], clean:["prism","sparse","stress"],
      slow:["prism","sparse","stress"], timed:["stress"], legacy:["prism","sparse","stress"],
    };
    for(const guest of matrix[test]){
      const paced=["paced","steady","clean","slow","checkpoint","long"].includes(test);
      const warm=(test==="repeat" && ["prism","sparse"].includes(guest)) || ["cached","steady","legacy"].includes(test) || (["clean","slow"].includes(test)&&guest!=="stress");
      const modes=test==="legacy"?["legacy","legacy"]:["off","on","on","off"];
      for(const [i,mode] of modes.entries())
        await run(test,guest,mode,i,warm?340:80,test==="long"?720:test==="steady"?300:144,paced,
          test==="checkpoint"?["--states"]:test==="slow"?["--throttle","4"]:test==="timed"?["--cpu","timed"]:[]);
    }
  }
} finally {await browser.close()}
