// Post-callback observer only. No image is copied to or retained by recovery.
import assert from "node:assert/strict";
import {readFileSync,writeFileSync} from "node:fs";
import {spawnSync} from "node:child_process";

const root="target/445";
const test=readFileSync(root+"/next/scripts/benchmark-player.mjs","utf8")
  .replace("state.inputs=[];", "state.inputs=[];state.samples=[];")
  .replace("        present(packet);", `        present(packet);
        if (packet.sequence>=24 && packet.sequence<=27) {
          if(packet.direct) throw Error("expected software recovery");
          const bytes=ctx.getImageData(0,0,packet.width,packet.height).data;
          state.samples.push(crypto.subtle.digest("SHA-256",bytes).then(hash=>
            [packet.sequence,packet.fields,Array.from(new Uint8Array(hash),
              v=>v.toString(16).padStart(2,"0")).join("")]));
        }`)
  .replace("return {failures:s.frames", "return {samples:await Promise.all(s.samples),failures:s.frames");
assert(test.includes("state.samples.push") && test.includes("await Promise.all(s.samples)"));
const proof=process.env.SEED456 ? test.replace('for (const [name,data] of assets)',
  'if(direct) assets.set("/worker.js",await readFile("target/445/reseed/web/worker.js"));\nfor (const [name,data] of assets)') : test;
writeFileSync(root+"/next/scripts/proof.mjs",proof);
for(const guest of ["stress","mixed","parity"]){
  let baseline;
  for(const mode of ["off",...["loss","invalid","context"].map(f=>"rowsrotdeltaringrecover"+f)]){
    const r=spawnSync(process.execPath,["experiments/issue-456/run.mjs","one","recover",guest,mode,0,"clean"],
      {encoding:"utf8",timeout:60000,env:{...process.env,PROOF456:"1"}});
    if(r.status!==0) throw Error(r.stderr.slice(-700));
    const {final}=JSON.parse(readFileSync(root+"/proof/recover-"+guest+"-clean-"+mode+"-0.json"));
    const {failures,samples}=final;
    assert.deepEqual(samples.map(s=>s[0]),[24,25,26,27]);
    baseline??=samples;
    const match=samples.map((s,i)=>s[1]===baseline[i][1] && s[2]===baseline[i][2]);
    console.log(JSON.stringify({guest,mode,samples,failures,match,peak:final.display.peakPendingFrames}));
    if(!match.every(Boolean) || mode!=="off" && failures[0]?.[2]!==2) process.exitCode=1;
  }
}
