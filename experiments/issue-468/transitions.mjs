// SPDX-License-Identifier: MIT
// Reuse the manual player and its real Machine, Video and save store.
import assert from "node:assert/strict";
import {createHash} from "node:crypto";
import {readFileSync,writeFileSync} from "node:fs";
import {inject} from "../issue-466/inject.mjs";

const source=readFileSync("experiments/issue-456/boundaries.mjs","utf8");
const harness=source.slice(0,source.indexOf("async function observe"))
  .replace('tree==="next"', 'tree==="flow468"')
  .replace("player(tree,guest,probe)", "player(tree,guest,probe,mode,serve)")
  .replace(/  const mode=probe.*\n/,"")
  .replace(/      if\(probe===cancel[\s\S]*?      res.end\(bytes\);/,"      res.end(serve(file,bytes));");
assert(harness.includes("serve(file,bytes)") && !harness.includes("probe===cancel"));
writeFileSync("target/445/transitions.mjs",harness+"\nexport {browser,player};\n");
const {browser,player}=await import("../../target/445/transitions.mjs");
const combo="rowsrotdeltanewindexbatcharenabyteearlyfusenativerecoverflow468pagesleancolorsolosealsinglereserve";
const digest=file=>createHash("sha256").update(readFileSync("target/445/flow468/"+file)).digest("hex");
const assets={worker:digest("web/worker.js"),wasm:digest("target/409/pkg/saturn_rust_bg.wasm")};
const at=73;
const timeout=setTimeout(()=>void browser.close(),120000);

async function save(page,ring){
  return page.evaluate(async ({at,ring})=>{
    const c=m.client, draw=c.onFrame, samples=[], recovered=[];
    c.onFrame=p=>{
      draw(p);
      if(p.sequence<at) return;
      if(p.direct) throw Error("missed handoff");
      if(p.stats?.recovered) recovered.push(p.sequence);
      const bytes=document.querySelector("#screen").getContext("2d")
        .getImageData(0,0,p.width,p.height).data;
      samples.push(hash(bytes).then(h=>[p.sequence,p.fields,p.height,h]));
    };
    for(let i=0;i<at;i+=8) await c.advance(Math.min(8,at-i));
    const prior=received.at(-1);
    if(prior[0]!==at-1 || prior[3]!==ring) throw Error("wrong pre-save field");
    const {id}=await m.saveState("save",{id:""});
    if(!id) throw Error("missing save");
    await c.advance(8);
    if(received.at(-1)[1]!==prior[1]) throw Error("save changed epoch");
    return {samples:await Promise.all(samples),recovered};
  },{at,ring});
}

async function reset(first){
  // Hold the first draw through its actual GPU completion. Withhold the
  // second audio admission until the epoch changes with both slots pinned.
  function serve(file,bytes){
    if(file==="video-render-client.js"){
      const assets=new Map([["/"+file,bytes]]);
      inject(assets,72);
      return assets.get("/"+file).toString().replace("this.displaySequence<75",
        "this.displaySequence<"+Math.min(75,first+2));
    }
    if(file==="worker.js") return `
      self.sync=new BroadcastChannel("reset468");
      self.release=Promise.withResolvers();
      self.sync.onmessage=()=>self.release.resolve();
    `+bytes.toString()
      .replace("s.queued=slots.filter(Boolean).length;",`$&
        if(sequence===${first+1}) self.sync.postMessage({occupied:s.queued});`)
      .replace("if(seal) {",`$&
        if(bytes.length>=8388608) stats.envelope=bytes.length;`)
      .replace("image=renderer.freeze_output(continuous);","$& s.continuous=continuous;");
    if(file==="display.js") return bytes.toString().replace("await done;",`$&
      if(sequence===${first}) await self.release.promise;`);
    return bytes;
  }
  return player("flow468","parity",page=>page.evaluate(async first=>{
    const c=m.client, port=c.presentationPort, channel=new BroadcastChannel("reset468");
    for(let i=0;i<first;i+=8) await c.advance(Math.min(8,first-i));
    const epoch=c.epoch, retired=[], credits=[], checked=[];
    const waiting=Promise.withResolvers(), blocked=Promise.withResolvers(), both=Promise.withResolvers();
    channel.onmessage=({data})=>both.resolve(data.occupied);
    const post=c.worker.postMessage.bind(c.worker);
    c.worker.postMessage=(p,...args)=>{
      if(p.type==="presented") credits.push([p.sequence,p.epoch]);
      return post(p,...args);
    };
    const receive=port.onmessage;
    port.onmessage=event=>{
      const p=event.data;
      if(p.type==="frame"){
        const s=p.stats;
        retired.push([p.sequence,p.epoch,s.envelope??0,s.completed??0,s.cancelled??0,s.continuous]);
      }
      receive(event);
    };
    const audio=c.onAudio;
    c.onAudio=async p=>{
      if(p.sequence===first+1){waiting.resolve();await blocked.promise}
      await audio(p);
    };
    const draw=c.onFrame;
    c.onFrame=p=>{
      if(p.epoch!==epoch+1 || !p.direct) throw Error("stale or failed presentation");
      const {width,height,output,filter}=p.output;
      if(filter!=="clean" || width!==p.width || height!==p.height ||
          output.length!==width*height*4 || output.some((v,i)=>v!==p.oracle[i]))
        throw Error("post-reset Clean pixel mismatch");
      checked.push(Promise.all([p.sequence,p.fields,hash(output),hash(p.oracle)]));
      draw(p);
    };
    const pair=c.advance(2);
    const [occupied]=await Promise.all([both.promise,waiting.promise]);
    const reset=c.reset({mode:"disc"});
    if(!document.querySelector("#direct").hidden || credits.length || retired.length)
      throw Error("premature release");
    blocked.resolve();
    channel.postMessage("release");
    const [drained]=await Promise.all([pair,reset]);
    if(checked.length || credits.length!==2) throw Error("stale callback or missing credit");
    await c.advance(8);
    const next=await c.advance(8);
    const info=await c.inspect();
    return {first,epoch,occupied,retired,credits,checked:await Promise.all(checked),
      peak:drained.peakPendingFrames,pending:[drained.pendingFrames,next.pendingFrames,info.pendingRenderFrames]};
  },first),combo+"check",serve);
}

try {
  const stock=await player("stock","parity",save,"off",(_,bytes)=>bytes);
  assert.deepEqual(stock.samples.map(s=>s[0]),Array.from({length:8},(_,i)=>at+i));
  assert.equal(stock.samples[0][2],448);
  // Reintroduce the old drain behavior to prove this field needs history.
  const display=(file,bytes)=>file==="display.js"?
    bytes.toString().replaceAll("sequence===24","sequence==="+at):bytes;
  const unprimed=await player("flow468","parity",save,combo+"loss",(file,bytes)=>
    file==="worker.js"?bytes.toString().replace("freeze_output(continuous)","freeze_output(!!prime)"):display(file,bytes));
  assert.equal(unprimed.recovered[0],at);
  assert.notEqual(unprimed.samples[0][3],stock.samples[0][3]);
  assert.deepEqual(unprimed.samples.slice(1),stock.samples.slice(1));
  console.log(JSON.stringify({browser:browser.version(),at,assets,stock:stock.samples,unprimed:unprimed.samples}));
  for(const fault of ["loss","invalid","context"]){
    const result=await player("flow468","parity",save,combo+fault,display);
    assert.equal(result.recovered[0],at);
    assert.deepEqual(result.samples,stock.samples);
    console.log(JSON.stringify({browser:browser.version(),fault,at,...result}));
  }
  for(let first=70;first<=75;first++){
    const r=await reset(first);
    const ids=Array.from({length:18},(_,i)=>[first+i,r.epoch+Number(i>=2)]);
    assert.equal(r.occupied,2);
    assert.equal(r.peak,2);
    assert.deepEqual(r.pending,[0,0,0]);
    assert.deepEqual(r.credits,ids);
    assert.deepEqual(r.retired.map(s=>s.slice(0,2)),ids);
    assert.deepEqual(r.retired.map(s=>s[2]),ids.map(([n],i)=>i<2?([8388608,8388609,16777216][n-72]??0):0));
    assert.deepEqual(r.retired.slice(0,2).map(s=>s.slice(3)),[[1,0,true],[0,1,true]]);
    assert.deepEqual(r.retired.slice(2).map(s=>s[5]),ids.slice(2).map((_,i)=>i>0));
    assert.deepEqual(r.checked.map(s=>s.slice(0,2)),ids.slice(2).map(([n],i)=>[n,i+1]));
    assert(new Set(r.checked.map(s=>s[2])).size>1);
    assert(r.checked.every(s=>s[2]===s[3]));
    console.log(JSON.stringify({browser:browser.version(),...r}));
  }
} finally {clearTimeout(timeout);await browser.close()}
