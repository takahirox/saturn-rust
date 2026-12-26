// SPDX-License-Identifier: MIT
// Run after limits.mjs. No CPU clock advances, fields or page credits are
// invented here. Exercise synchronous posting and actual transferred bytes.
import assert from "node:assert/strict";
import {createHash} from "node:crypto";
import {readFileSync} from "node:fs";
import {MessageChannel} from "node:worker_threads";
import {VideoRenderClient} from "../../target/445/flow/web/video-render-client.js";
import {connect,writes} from "../../target/445/flow/web/inspect.mjs";
import {initSync,VideoRenderer,VideoCheckpoint} from "../../target/445/flow/target/409/pkg/saturn_rust.js";

globalThis.self=globalThis; // Worker global in the browser
const {memory}=initSync({module:readFileSync("target/445/flow/target/409/pkg/saturn_rust_bg.wasm")});
const {port1,port2}=new MessageChannel();
const client=new VideoRenderClient({link:port1});
const renderer=new VideoRenderer();
const journal=connect({},"recoverpages",e=>{throw e},VideoCheckpoint);
const received=Promise.withResolvers();
let count=0;
port2.onmessage=({data})=>{
  try {
    assert.equal(data.sequence,count++);
    assert.equal(data.type,"chunk");
    assert.equal(data.bytes.length,16777216);
    assert.equal(data.bytes[13],data.sequence);
    journal.remember(renderer,data.bytes);
    renderer.replay(data.bytes);
    if(count===4) received.resolve();
  } catch(error){received.reject(error)}
};
try {
  port2.postMessage({type:"ready"});
  await client.waitForCapacity();
  client.activate();
  const start=performance.now();
  const source=writes(16777216);
  for(let i=0;i<4;i++){
    source[13]=i;
    globalThis.__saturnVideoChunk(source);
    assert.equal(source.byteLength,16777216);
  }
  source[13]=42;
  assert.throws(()=>globalThis.__saturnVideoChunk(source.subarray(0,4)),/queue capacity exceeded/);
  assert.equal(client.postedBytes,67108864);
  await received.promise;
  assert.equal(count,4);
  const live=renderer.save_state();
  const shadow=journal.inspect();
  assert.deepEqual(shadow.save_state(),live);
  assert.deepEqual(shadow.video_boundary(),renderer.video_boundary());
  console.log(JSON.stringify({count,posted:client.postedBytes,extraRejected:4,
    linear:memory.buffer.byteLength,elapsed:performance.now()-start,
    digest:createHash("sha256").update(live).digest("hex")}));
} finally {
  journal.invalidate();
  renderer.free();
  client.close();
  port2.close();
}
