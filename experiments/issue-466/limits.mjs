// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import {readFileSync,writeFileSync} from "node:fs";
import {resolve} from "node:path";
import {createHash} from "node:crypto";
const root=resolve("target/445/flow");
const api=await import(root+"/target/409/pkg/saturn_rust.js");
const {memory}=api.initSync({module:readFileSync(root+"/target/409/pkg/saturn_rust_bg.wasm")});
// Use the exact legacy input generator. Expose an independent copy to
// inspect the complete recovery state, without changing the player.
const legacy=readFileSync("experiments/issue-464/limits.mjs","utf8");
const source=readFileSync(root+"/web/worker.js","utf8")
  .replace("    ready,",`    ready,
    inspect(){
      return shadow??reconstruct(archive,0,archive.chunks.length,false);
    },`);
writeFileSync(root+"/web/inspect.mjs",source+"\nexport "+legacy.slice(legacy.indexOf("function writes"),legacy.indexOf("for(const tree")));
const {connect,writes}=await import(root+"/web/inspect.mjs");
const magic=new TextEncoder().encode("SRV2");
function packet(...args){return Uint8Array.of(...magic,...args)}
function flush(count){
  const bytes=new Uint8Array(count+4).fill(9);
  bytes.set(magic);
  return bytes;
}
function advance(n){return packet(0,n,n>>>8,n>>>16,n>>>24,0,0,0,0,0)}
function check(name,chunks,reject,small=false){
  class Base extends api.VideoCheckpoint {
    seal(r){
      const result=super.seal(r);
      if(small) result[1]+=8388608; // force the over-budget allocation path
      return result;
    }
  }
  const live=new api.VideoRenderer();
  const archive=connect({},"recoverpages",e=>{throw e},Base);
  const start=performance.now();
  let digest,error;
  try {
    for(const chunk of chunks){
      archive.remember(live,chunk);
      live.replay(chunk);
    }
    const copy=archive.inspect();
    assert.deepEqual(copy.video_boundary(),live.video_boundary());
    const saved=copy.save_state();
    assert.deepEqual(saved,live.save_state());
    digest=createHash("sha256").update(saved).digest("hex");
    copy.free();
  } catch(e) {
    if(!reject) throw e;
    error=String(e);
    assert.match(error,reject);
  } finally {live.free()}
  assert.equal(!!error,!!reject);
  console.log(JSON.stringify({name,chunks:chunks.length,bytes:chunks.reduce((a,b)=>a+b.length,0),
    linear:memory.buffer.byteLength,elapsed:performance.now()-start,digest,error}));
}
for(const n of [8388608,8388609,16777216,16777217])
  check("legacy-"+n,[writes(n)],n>16777216?/invalid video command envelope/:null);
check("fragment",[advance(97),writes(8388608),packet(1,1,0,0,0,1,0,0,0,19),advance(87)]);
check("reset",[advance(310),writes(8388609),packet(8,1),advance(412)]);
check("subview",[writes(45).subarray(0,4),advance(18)]);
check("entries",Array.from({length:4097},()=>packet(9)));
check("over-budget-base",[advance(107),writes(820)],null,true);
check("commands",[flush(262144)]);
check("too-many",[flush(262145)],/too many video commands/);
check("clock-limit",[advance(2000000)]);
check("clock-over",[advance(2000001)],/video clock span out of range/);
check("truncated",[writes(8388609),packet(1,0)],/truncated video command/);
