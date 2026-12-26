// SPDX-License-Identifier: MIT
// Compare entire renderer bytes after each sub-field sequence. Failure must
// leave even the writes preceding the bad command uncommitted.
import assert from "node:assert/strict";
import {createHash} from "node:crypto";
import {readFileSync} from "node:fs";
import {resolve} from "node:path";
import {writes} from "../issue-466/inject.mjs";
import {MessageChannel} from "node:worker_threads";
import {VideoRenderClient} from "../../target/445/flow468/web/video-render-client.js";
const hash=b=>createHash("sha256").update(b).digest("hex");
async function moduleAt(dir){
  const api=await import(resolve(dir,"saturn_rust.js"));
  const bytes=readFileSync(dir+"/saturn_rust_bg.wasm");
  const {memory}=api.initSync({module:bytes});
  return {api,memory,wasm:hash(bytes)};
}
const control=await moduleAt("target/409/pkg");
const current=await moduleAt("target/445/flow468/target/409/pkg");
const packet=(...a)=>Uint8Array.of(83,82,86,50,...a);
const advance=n=>packet(0,n,n>>>8,n>>>16,n>>>24,0,0,0,0,0);
function flush(n){
  const b=new Uint8Array(n+4).fill(9);
  b.set(packet());
  return b;
}
function check(name,chunks,error){
  const results=[];
  for(const {api,memory,wasm} of [control,current]){
    const v=new api.VideoRenderer();
    let replay=0;
    for(const [i,bytes] of chunks.entries()){
      if(error && i===chunks.length-1){
        const before=v.save_state();
        assert.throws(()=>v.replay(bytes),error);
        assert.deepEqual(v.save_state(),before);
      }else{
        const start=performance.now();
        v.replay(bytes);
        replay+=performance.now()-start;
      }
    }
    const linear=memory.buffer.byteLength;
    const state=hash(v.save_state()), boundary=hash(v.video_boundary());
    results.push({wasm,replay,linear,state,boundary});
    v.free();
  }
  assert.equal(results[0].state,results[1].state);
  assert.equal(results[0].boundary,results[1].boundary);
  console.log(JSON.stringify({name,chunks:chunks.length,bytes:chunks.reduce((s,c)=>s+c.length,0),error:error?.source,results}));
}
for(const n of [8388608,8388609,16777216,16777217]){
  check("writes-"+n,[writes(n)],n>16777216?/invalid video command envelope/:null);
}
check("partial",[advance(97),writes(8388608),packet(1,1,0,0,0,1,0,0,0,19),advance(87)]);
check("reset",[advance(310),writes(8388609),packet(8,1),advance(412)]);
const borrowed=new Uint8Array(16777216);
borrowed.set(writes(77),101);
check("subview",[borrowed.subarray(101,178),advance(18)]);
check("entries",Array.from({length:65537},()=>packet(9)));
check("commands",[flush(262144)]);
check("too-many",[flush(262145)],/too many video commands/);
check("clock-limit",[advance(2000000)]);
check("clock-over",[advance(2000001)],/video clock span out of range/);
const invalid=writes(8388609);
invalid[invalid.length-1]=255;
check("truncated",[writes(8388608),Uint8Array.from([...writes(100),1,0])],/truncated video command/);
const late=new Uint8Array(invalid.length+1);
late.set(invalid);
late[invalid.length]=255;
check("late",[late],/unknown video command/);
check("endpoint",[Uint8Array.from([...writes(4096),0,1,0,0,0,0,0,0,0,1,0,0,0,0])],/endpoint does not match/);
// Real sender postings before any frame marker or receipt.
globalThis.self=globalThis;
const {port1,port2}=new MessageChannel();
const client=new VideoRenderClient({link:port1});
const v=new current.api.VideoRenderer(), ref=new control.api.VideoRenderer();
const received=Promise.withResolvers();
let count=0;
port2.onmessage=({data})=>{
  try {
    assert.equal(data.sequence,count++);
    assert.equal(data.type,"chunk");
    assert.equal(data.bytes.length,16777216);
    assert.equal(data.bytes[13],data.sequence);
    v.replay(data.bytes);
    if(count===4) received.resolve();
  }catch(e){received.reject(e)}
};
try{
  port2.postMessage({type:"ready"});
  await client.waitForCapacity();
  client.activate();
  const source=writes(16777216);
  for(let i=0;i<4;i++){
    source[13]=i;
    globalThis.__saturnVideoChunk(source);
    ref.replay(source);
  }
  source.fill(0);
  assert.throws(()=>globalThis.__saturnVideoChunk(packet()),/queue capacity exceeded/);
  assert.equal(client.postedBytes,67108864);
  await received.promise;
  assert.deepEqual(v.save_state(),ref.save_state());
  assert.deepEqual(v.video_boundary(),ref.video_boundary());
  console.log(JSON.stringify({name:"transport",count,posted:client.postedBytes,extraRejected:4,
    digest:hash(v.save_state()),linear:current.memory.buffer.byteLength}));
}finally{
  client.close();port2.close();v.free();ref.free();
}
