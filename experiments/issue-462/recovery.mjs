// SPDX-License-Identifier: MIT
// Instrument the real player without giving recovery access to the oracle.
import assert from "node:assert/strict";
import {readFileSync,writeFileSync} from "node:fs";
import {spawnSync} from "node:child_process";

const root="target/445", warm=80, fields=64, end=warm+fields;
const at=Number(process.env.AT??24);
const viewLoss=!!process.env.VIEW462;
assert(Number.isInteger(at) && at>0 && at+2<=warm);

// Run inside the benchmark server, before computing served asset hashes.
function inject(assets, at, held, near, viewLoss){
  const edit=(file,change)=>{
    const before=assets.get(file).toString(), after=change(before);
    if(after===before) throw Error("missing injection in "+file);
    assets.set(file,Buffer.from(after));
  };
  if(at!==24) edit("/display.js",js=>js.replaceAll("sequence===24","sequence==="+at));
  if(held) edit("/display.js",js=>js.replace("s.reuse=1;",
    `if(sequence===${at}) {device.destroy();await device.lost;throw failure;} s.reuse=1;`));
  if(near) edit("/worker.js",js=>js.replace("archive.bytes>=limit/2","archive.bytes>=limit*0.9"));
  if(viewLoss){
    edit("/video-worker.js",js=>js.replace("presentationPort = data.port;",`$&
      presentationPort.addEventListener("message",({data})=>{
        if(data.type==="view" && data.view.filter==="s-video") self.changed=true;
      });`));
    // Keep the submitted field outstanding even if the queue rejects.
    edit("/display.js",js=>js.replace("await done;",`
      try { await done; } finally {
        if(sequence===${at}){
          await device.lost;
          self.changed=false;
          // Let the 24 ms canvas gate expire while retirement is still pending.
          setTimeout(()=>new BroadcastChannel("view-loss").postMessage(sequence),32);
          await new Promise(resolve=>setTimeout(resolve,65));
          s.viewDuringLoss=self.changed===true;
        }
      }`));
  }
}

export async function runRecovery(combo){
  const options=[at,!!process.env.HELD462,!!process.env.NEAR462,viewLoss];
  const script=root+"/exp/scripts/";
  const test=readFileSync(script+"benchmark-player.mjs","utf8")
    .replace("for (const [name,data] of assets)",match=>`
      if(direct) (${inject})(assets,...${JSON.stringify(options)});
      ${match}`)
    .replace("state.inputs=[];",`$&
      state.samples=[]; state.cost=[]; state.credits=0; state.callbacks=0;
      const post=m.client.worker.postMessage.bind(m.client.worker);
      m.client.worker.postMessage=(message,...args)=>{
        if(message.type==="presented"){
          if(message.sequence!==state.credits || state.callbacks!==state.credits+1)
            throw Error("out-of-order or premature credit");
          state.credits++;
        }
        post(message,...args);
      };
      if(${viewLoss} && self.directTest){
        new BroadcastChannel("view-loss").onmessage=()=>{
          const selector=document.getElementById("display-filter");
          selector.value="s-video";
          selector.dispatchEvent(new Event("change",{bubbles:true}));
        };
      }`)
    .replace("        present(packet);",`$&
        if(packet.sequence!==state.callbacks++) throw Error("callback order");
        const s=packet.stats;
        if(s?.recovered){
          state.cost.push([packet.sequence,s.rotated??0,s.journalCount,s.pooled,s.restoreMs,s.rebuildMs]);
          if(s.viewDuringLoss) state.viewDuringLoss=packet.sequence;
        }
        if(packet.sequence>=${at+2} && self.directTest &&
            (packet.direct || s.recovered || s.sampled!==0 || s.created!==0 ||
             s.resolved!==0 || s.gpuRows!==0 || s.fallback!==224))
          throw Error("unexpected renderer after recovery at "+packet.sequence);
        if(!packet.direct && packet.sequence>=${at-1} && packet.sequence<${end}){
          const bytes=ctx.getImageData(0,0,packet.width,packet.height).data;
          state.samples.push(crypto.subtle.digest("SHA-256",bytes).then(hash=>
            [packet.sequence,packet.fields,Array.from(new Uint8Array(hash),
              v=>v.toString(16).padStart(2,"0")).join("")]));
        }`)
    .replace("return {failures:s.frames",`return {
      samples:await Promise.all(s.samples),cost:s.cost,viewDuringLoss:s.viewDuringLoss,
      callbacks:s.callbacks,credits:s.credits,pending:[producer.pendingFrames,producer.pendingRenderFrames],
      failures:s.frames`);
  writeFileSync(script+"proof.mjs",test);
  const faults=(process.env.FAILURES??"loss,invalid,context").split(",");
  for(const guest of (process.env.CASES??"stress,mixed,parity,wide").split(",")){
    let baseline;
    for(const mode of ["off",...faults.map(f=>combo+f)]){
      const r=spawnSync(process.execPath,["experiments/issue-462/run.mjs","one","recover",guest,mode,0,"clean"],
        {encoding:"utf8",timeout:60000,env:{...process.env,PROOF456:"1",WARM:String(warm),FIELDS:String(fields)}});
      if(r.status!==0) throw r.error??Error(r.stderr.slice(-1400));
      const {final,windows:[w],hashes,browser}=JSON.parse(readFileSync(root+"/proof/recover-"+guest+"-clean-"+mode+"-0.json"));
      const {failures,samples,cost,viewDuringLoss,callbacks,credits,pending}=final;
      assert.equal(callbacks,credits);
      assert(callbacks>=end);
      assert.deepEqual(pending,[0,0]);
      const first=mode==="off"?at-1:failures[0][0];
      assert(first===at-1 || first===at);
      assert.deepEqual(samples.map(s=>s[0]),Array.from({length:end-first},(_,i)=>first+i));
      baseline??=samples;
      assert.deepEqual(samples,baseline.slice(first-at+1));
      const {draws,direct,totals}=w;
      const {sampled,created,resolved,gpuRows,fallback}=totals;
      const software={fields:w.fields,draws,direct,sampled,created,resolved,gpuRows,fallback};
      assert.deepEqual(w.range,[warm,end]);
      assert.deepEqual(w.timeline.map(row=>row[0]),Array.from({length:fields},(_,i)=>warm+i));
      assert.equal(final.display.peakPendingFrames,2);
      if(mode!=="off"){
        assert(failures.length<=2 && failures.some(([seq])=>seq===at));
        assert.deepEqual(software,{fields,draws:fields,direct:0,sampled:0,created:0,resolved:0,gpuRows:0,fallback:fields*224});
        if(viewLoss){
          assert.equal(viewDuringLoss,at);
          assert.deepEqual(failures.map(f=>f[0]),[at,at+1]);
          assert.equal(final.display.status,"");
          assert(final.display.renderer && w.gpuDraws>=fields);
        }
      }
      console.log(JSON.stringify({guest,mode,at,browser,cost,samples,failures,viewDuringLoss,callbacks,
        credits,pending,peak:final.display.peakPendingFrames,range:w.range,software,
        wasm:hashes["saturn_rust_bg.wasm"],worker:hashes["worker.js"]}));
    }
  }
}
