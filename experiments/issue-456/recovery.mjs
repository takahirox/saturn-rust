// Post-callback observer only. No image is copied to or retained by recovery.
import assert from "node:assert/strict";
import {readFileSync,writeFileSync} from "node:fs";
import {spawnSync} from "node:child_process";

const root="target/445";
const test=readFileSync(root+"/next/scripts/benchmark-player.mjs","utf8")
  .replace("state.inputs=[];", "state.inputs=[];state.samples=[];")
  .replace("        present(packet);", `        present(packet);
        if (packet.sequence>=26 && packet.stats?.epoch!==undefined) {
          const {sampled,created,resolved,gpuRows,fallback,recovered}=packet.stats;
          if (packet.direct || recovered || sampled!==0 || created!==0 ||
              resolved!==0 || gpuRows!==0 || fallback!==224)
            throw Error("unexpected renderer after recovery at "+packet.sequence);
        }
        if (packet.sequence>=24 && packet.sequence<=27) {
          if(packet.direct) throw Error("expected software recovery");
          const bytes=ctx.getImageData(0,0,packet.width,packet.height).data;
          state.samples.push(crypto.subtle.digest("SHA-256",bytes).then(hash=>
            [packet.sequence,packet.fields,Array.from(new Uint8Array(hash),
              v=>v.toString(16).padStart(2,"0")).join("")]));
        }`)
  .replace("return {failures:s.frames", "return {samples:await Promise.all(s.samples),failures:s.frames");
assert(test.includes("state.samples.push") && test.includes("await Promise.all(s.samples)"));
writeFileSync(root+"/next/scripts/proof.mjs",test);
for(const guest of ["stress","mixed","parity"]){
  let baseline;
  for(const mode of ["off",...["loss","invalid","context"].map(f=>"rowsrotdeltaringrecover"+f)]){
    const r=spawnSync(process.execPath,["experiments/issue-456/run.mjs","one","recover",guest,mode,0,"clean"],
      {encoding:"utf8",timeout:60000,env:{...process.env,PROOF456:"1",FIELDS:"64"}});
    if(r.status!==0) throw Error(r.stderr.slice(-700));
    const {final,windows:[w],hashes}=JSON.parse(readFileSync(root+"/proof/recover-"+guest+"-clean-"+mode+"-0.json"));
    const {failures,samples}=final;
    assert.deepEqual(samples.map(s=>s[0]),[24,25,26,27]);
    baseline??=samples;
    const match=samples.map((s,i)=>s[1]===baseline[i][1] && s[2]===baseline[i][2]);
    const {fields,draws,direct,totals}=w;
    const {sampled,created,resolved,gpuRows,fallback}=totals;
    const software={fields,draws,direct,sampled,created,resolved,gpuRows,fallback};
    console.log(JSON.stringify({guest,mode,samples,failures,match,peak:final.display.peakPendingFrames,
      software,wasm:hashes["saturn_rust_bg.wasm"],worker:hashes["worker.js"]}));
    assert(match.every(Boolean));
    if(mode!=="off"){
      assert.deepEqual(failures.map(([seq,,depth])=>[seq,depth]),[[24,2],[25,1]]);
      assert.deepEqual(software,{fields:64,draws:64,direct:0,sampled:0,created:0,resolved:0,
        gpuRows:0,fallback:64*224});
    }
  }
}
