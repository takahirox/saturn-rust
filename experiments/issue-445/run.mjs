// Run from repository root after build.sh. Mode selection exists only on
// the benchmark server. Each package gets a fresh origin and player.
import assert from "node:assert/strict";
import {writeFileSync, mkdirSync} from "node:fs";
import {chromium} from "playwright";

const root="target/445", out=root+"/runs";
mkdirSync(out,{recursive:true});
const args=process.argv.slice(2);
const browser=globalThis.batchBrowser=await chromium.launch({
  channel:process.env.SHELL145 ? undefined : "chrome", args:["--enable-gpu"]});
const newPage=browser.newPage.bind(browser);
browser.newPage=async options=>{
  const page=await newPage(options);
  page.on("crash",()=>{process.stderr.write("PAGE_CRASH\n"); void browser.close()});
  return page;
};
const log=console.log;
let serial=0;
async function run(test,guest,filter,mode,index,warmup,fields,paced,extra=[]) {
  const label=[test,guest,filter,mode,index].join("-");
  const base=["off","on","missing420"].includes(mode);
  const revision=["queued","rows","rowcheck","inputs","ui","markers","checkpoint","steady"].includes(test)?"refined":"new";
  const tree=root+(base?"/base":"/"+revision);
  const pkg=base?tree:root+"/new";
  const media={
    prism:["--disc","web/prism-courier.iso"],
    lab:["--disc","web/hardware-lab.cue","--track","web/hardware-lab.iso","--track","web/hardware-lab-audio.bin"],
    loop:[],
  }[guest]??["--disc","target/409/"+guest+".iso"];
  process.env.CAPACITY409="1";
  process.argv=[process.execPath,"benchmark-player.mjs","--label",label,"--web",tree+"/web",
    "--pkg",mode==="off"?"target/409/pkg":pkg+"/target/409/pkg",
    "--warmup",String(warmup),"--fields",String(fields),"--runs","1",
    "--display-filter",filter,"--gpu","--resident",mode,...(paced?[]:["--unpaced"]),...media,...extra];
  let data;
  try {
    console.log=value=>data=JSON.parse(value);
    await import("../../target/445/"+revision+"/scripts/benchmark-player.mjs?run="+serial++);
  } finally {
    console.log=log;
    await globalThis.batchPage?.close();
  }
  writeFileSync(out+"/"+label+".json",JSON.stringify(data));
  const [w]=data.windows;
  log(label,w.range,w.fps.toFixed(1),w.metrics.latency.map(x=>x.toFixed(2)),w.active,w.direct,w.totals.early,w.maxError,w.reasons);
  assert.deepEqual(w.range,[warmup,warmup+fields]);
  assert(data.final.display.peakPendingFrames<=2);
  if(test==="inputs") {
    const events=data.final.inputs;
    assert.equal(events.length,fields/8);
    for (const [i,event] of events.entries()) {
      assert.equal(event.id,i+1);
      assert.equal(event.scheduled,warmup+i*8);
      assert.equal(event.mask,i%2?0:8);
      assert(["presented","superseded","missing"].includes(event.status));
      if(event.status==="presented") {
        assert(event.field>event.scheduled && event.field<=warmup+fields);
        assert(Number.isFinite(event.forwarded) && Number.isFinite(event.applied) && event.delay>=0);
      }
    }
  }
  if(mode.includes("check")) {
    assert.equal(w.checked,fields);
    assert.equal(w.checkedReuse,w.totals.reuse);
    assert(Number.isFinite(w.maxError) && w.maxError<=(filter==="clean"?0:1));
  }
  if(mode==="transport" || mode==="queuedport") {
    const {callbacks,credits}=data.final.fault;
    assert.deepEqual(credits,[22,23,24,25,26,27]);
    assert.deepEqual(callbacks.map(f=>f.sequence),credits);
    assert.equal(callbacks[2].sendError,"DataCloneError");
    assert.equal(callbacks[2].completed,1);
    if(mode==="queuedport") {
      assert.equal(callbacks[2].queuedBehind,25);
      assert.equal(callbacks[3].completed,1);
      assert.equal(data.final.display.peakPendingFrames,2);
    }
    for(const f of callbacks) {
      assert.equal(f.direct,f.sequence<24);
      assert.equal(f.draws,Number(!f.direct));
      assert.equal(f.transport,f.direct?0:320*224*4);
    }
    assert.equal(w.draws,fields);
  }
  if(!base && test!=="queued" && !["loss","transport","invalid","missing","nocanvas"].includes(mode)) {
    assert.equal(w.direct,fields);
    assert.equal(w.adapter[2],false);
    assert.equal(w.totals.completed+w.totals.reuse,fields);
    if(["prism","sparse","stress"].includes(guest) && mode!=="upload") assert.equal(w.active,fields);
  }
}
try {
  if (args[0]==="one") {
    const [,guest,filter,mode,trial="0"]=args;
    await run(process.env.SHELL145?"shell":"probe",guest,filter,mode,trial,process.env.SHELL145?340:64,process.env.SHELL145?144:48,false);
  } else for (const test of args) {
    if(test==="queued") {
      for(const mode of ["queuedloss","queuedinvalid","queuedport"])
        await run(test,"stress","s-video",mode,0,64,64,false);
      continue;
    }
    if(test==="ui" || test==="checkpoint") {
      for(const mode of ["async","page"]) {
        await run(test,"sparse","s-video",mode,0,64,64,true,test==="checkpoint"?["--states"]:[]);
      }
      continue;
    }
    if(test==="markers") {
      for(const [i,mode] of ["observe","pageobserve","pageobserve","observe"].entries())
        await run(test,"sparse","s-video",mode,i,64,120,true);
      continue;
    }
    if(test==="rowcheck") {
      for (const guest of ["cycle","mixed","lab","loop","size"])
        for(const mode of ["rowscheck","pagerowscheck"])
          await run(test,guest,"s-video",mode,0,64,32,false);
      continue;
    }
    if(test==="rows" || test==="inputs" || test==="steady") {
      const modes=test==="rows"?["off","async","rows","pagerows"]:["off","on","async","page"];
      const guests=test==="rows"?["mixed","lab","loop"]:test==="inputs"?["sparse"]:["prism"];
      for(const guest of guests) for(const [i,mode] of [...modes,...modes.toReversed()].entries())
        await run(test,guest,"s-video",mode,i,test==="steady"?340:80,144,test!=="rows");
      continue;
    }
    if(test==="verify" || test==="recheck") {
      for(const filter of ["clean","s-video","composite","rgb"])
        for(const mode of ["check","pagecheck"])
          await run(test,"sparse",filter,mode,0,64,24,false);
      for(const guest of ["prism","stress","mixed","cycle","lab","loop"])
        for(const mode of ["check32","check64","pagecheck"])
          await run(test,guest,"s-video",mode,0,64,32,false);
      if(test==="recheck") {
        await run("verify","stress","s-video","transport",0,64,48,false);
        await run("queued","stress","s-video","queuedport",0,64,64,false);
        continue;
      }
      for(const mode of ["loss","transport","invalid","missing","nocanvas"])
        await run(test,"stress","s-video",mode,0,64,48,false);
      for(const guest of ["sparse","stress"])
        await run(test,guest,"s-video","timestamps",0,64,128,false);
      for(let i=0;i<2;i++) await run(test,"sparse","s-video","observe",i,64,120,true);
      continue;
    }
    const extended=test==="capacity"||test==="paced"||test==="clean";
    const guests=extended?["prism","sparse","stress","mixed","lab","loop"]:
      test==="cached"?["prism","sparse"]:test==="timed"?["stress"]:["sparse","stress"];
    for(const guest of guests) {
      const modes=extended ? ["off","on","sync","async","batch32","batch64","upload","page"] :
        ["off","on","async","page"];
      for(const [i,mode] of [...modes,...modes.toReversed()].entries())
        await run(test,guest,test==="clean"?"clean":"s-video",mode,i,
          test==="cached"||guest==="sparse"?340:80,144,!["capacity","cached"].includes(test),
          test==="slow"?["--throttle","4"]:test==="timed"?["--cpu","timed"]:[]);
    }
  }
} finally {await browser.close()}
