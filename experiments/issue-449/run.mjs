// SPDX-License-Identifier: MIT
// Production play loop and original guest media. Each window owns a new page.
import assert from "node:assert/strict";
import {mkdirSync,writeFileSync} from "node:fs";
import {chromium} from "playwright";

const root="target/445", out=root+"/runs";
mkdirSync(out,{recursive:true});
const shell=process.env.SHELL145;
const browser=globalThis.batchBrowser=await chromium.launch({
  channel:shell?undefined:"chrome",args:["--enable-gpu"]});
const open=browser.newPage.bind(browser);
browser.newPage=async options=>{
  const page=await open(options);
  page.on("crash",()=>{console.error("PAGE_CRASH");void browser.close()});
  return page;
};
const log=console.log;
let serial=0;
const args=process.argv.slice(2);
async function run(test,guest,mode,i=0,filter="s-video"){
  const label=[test,guest,filter,mode,i].join("-");
  const reference=["off","on","batch64","rows","pagerows","async","oldrows"].includes(mode);
  const tree=root+"/"+(["oldrows","on"].includes(mode)?"history":reference?"new":"candidate");
  const owner=mode.startsWith("page") && !reference;
  const media={
    prism:["--disc","web/prism-courier.iso"],
    lab:["--disc","web/hardware-lab.cue","--track","web/hardware-lab.iso","--track","web/hardware-lab-audio.bin"],
    loop:[],
  }[guest]??["--disc","target/409/"+guest+".iso"];
  const marker=["markers","delayed"].includes(test);
  const warm=marker?80:shell||guest==="sparse"||test==="cached"||test==="cached1x"?340:80;
  const n=shell||test==="repeat"?144:test==="verify"?24:marker?120:test==="probe"?32:64;
  const paced=test==="repeat"||marker||["paced","clean","cached1x","inputs","slow","timed","ui","states"].includes(test);
  for (const [name,value] of Object.entries({CAPACITY409:true,INPUT445:test==="inputs",
      MARK449:marker && mode==="off",DELAY449:test==="delayed",UI445:test==="ui",DPR:test==="ui"?2:0})){
    if(value) process.env[name]=String(Number(value)); else delete process.env[name];
  }
  process.argv=[process.execPath,"benchmark-player.mjs","--label",label,"--web",owner?root+"/owner/web":tree+(["off","on"].includes(mode)?"/bitmap/web":"/web"),
    "--pkg",mode==="off"?"target/409/pkg":tree+"/target/409/pkg",
    "--warmup",String(warm),"--fields",String(n),"--runs","1","--gpu",
    "--display-filter",filter,"--resident",mode==="oldrows"?"rows":mode,...media,
    ...(paced?[]:["--unpaced"]),...(test==="states"?["--states"]:[]),
    ...(test==="timed"?["--cpu","timed"]:[]),...(test==="slow"?["--throttle","4"]:[])];
  let data;
  try {
    console.log=value=>data=JSON.parse(value);
    await import("../../target/445/candidate/scripts/benchmark-player.mjs?run="+serial++);
  } finally {
    console.log=log;
    await globalThis.batchPage?.close();
  }
  data.tree=tree;
  const [w]=data.windows,t=w.totals;
  log(label,w.fps.toFixed(1),w.metrics.latency.map(x=>x.toFixed(2)),w.active,w.direct,
    t.composed,t.rgbaRows,t.fences,w.maxError,w.reasons);
  assert.deepEqual(w.range,[warm,warm+n]);
  if(test==="cached1x") assert(data.AudioWorklet && data.paced && warm===340);
  writeFileSync(out+"/"+label+".json",JSON.stringify(data));
  assert(data.final.display.peakPendingFrames<=2);
  if(mode.includes("check")){
    assert.equal(w.checked,n);
    assert.equal(w.checkedReuse,t.reuse);
    assert(Number.isFinite(w.maxError)&&w.maxError<=(filter==="clean"?0:1));
  }
  if(test==="fault") {
    assert.equal(w.draws,n);
    assert.equal(w.direct,0);
  } else if(mode==="on"){
    assert.equal(w.active,n);
  } else if(mode!=="off"){
    assert.equal(w.direct,n);
    assert.equal(w.adapter[2],false);
    assert.equal(t.completed+t.reuse,n);
    if(!reference){
      assert.equal(w.unchanged+w.full+w.partial,n);
      assert(t.retained>=0 && t.updated>=0);
      assert.equal(t.fences,t.validated);
      assert.equal(t.fences,t.notified);
      assert.equal(t.fences,mode.includes("each")?t.commands:t.completed);
      if(["mixed","size","parity"].includes(guest)) assert(t.composed>0 && t.motion>0);
    }
  }
}
const all=["mixed","size","parity","sparse","prism","stress","lab","loop"];
const selected=guest=>!process.env.GUESTS449 || process.env.GUESTS449.split(",").includes(guest);
const pair=async(test,guest,modes,filter)=>{
  for(const [i,mode] of [...modes,...modes.toReversed()].entries()) await run(test,guest,mode,i,filter);
};
try{
  if(args[0]==="one") await run(...args.slice(1));
  else for (const test of args) {
    if(test==="repeat"){
      for(const guest of ["sparse","mixed","stress"].filter(selected))
        await pair(test,guest,["off",guest==="mixed"?"pagerows":"batch64","field","rows64"]);
    } else if(test==="cached1x") {
      for(const filter of ["clean","s-video"]) await pair(test,"prism",["off","rows64"],filter);
    } else if(test==="join") {
      for(const guest of ["sparse","stress","mixed","prism"]){
        await run("verify",guest,"pagejoincheck");
        await pair(test,guest,["pageround","pagejoin"]);
      }
    } else if(test==="verify") {
      for(const guest of [...all,"cycle"].filter(selected))
        for(const filter of ["clean","s-video","composite","rgb"])
          await run(test,guest,"rowscheck64",0,filter);
    } else if(test==="fault"){
      for(const mode of ["missing","nocanvas","loss","invalid"]) await run(test,"stress",mode);
    } else if(test==="ui"||test==="states"){
      await run(test,"sparse","rows64");
    } else if(test==="markers"||test==="delayed"){
      for(const guest of ["sparse","prism"]) await pair(test,guest,["off","observe64"],"clean");
    } else if(test==="ablate"){
      for(const guest of ["sparse","stress","mixed","prism"])
        await pair(test,guest,["async","fieldscan","field","rowseach64","rows64"]);
    } else if(test==="gpu"){
      for(const guest of ["sparse","stress","mixed"]) await run(test,guest,"timestamps");
    } else {
      const guests={cached:["prism"],inputs:["sparse"],timed:["stress"],slow:["sparse","mixed"]}[test]??all;
      for(const guest of guests.filter(selected)) {
        const variants=test==="capacity"?["off","oldrows","rows","pagerows","batch64","field","rows64"]:
          ["off","rows64"];
        await pair(test,guest,variants,test==="clean"?"clean":"s-video");
      }
    }
  }
}finally{await browser.close()}
