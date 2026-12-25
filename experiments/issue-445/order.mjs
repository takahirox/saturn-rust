// Deterministic ordering checks outside GPU measurements.
import assert from "node:assert/strict";
import { PlaybackClient } from "../../target/445/refined/web/playback-client.js";
import { connect } from "../../target/445/refined/web/worker.js";
globalThis.self=globalThis;
globalThis.ImageBitmap=class {};
globalThis.Worker=class {
  receipts=[];
  postMessage(p) { if (p.type==="presented") this.receipts.push(p.sequence) }
  terminate() {}
};
for(const order of ["ffaa","fafa","faaf","aaff","afaf","affa"]) {
  let release;
  const calls=[];
  const client=new PlaybackClient({
    onFrame:p=>calls.push(p.sequence),
    onAudio:p=>p.sequence===0?new Promise(ok=>release=ok):null,
  });
  let frames=0,audio=0;
  const frame=sequence=>({type:"frame",direct:true,epoch:0,sequence,stats:{completed:1}});
  const pcm=sequence=>({type:"audio",pcm:new Int16Array(10),epoch:0,sequence});
  const send=data=>client.worker.onmessage({data});
  for(const event of order) send(event==="f"?frame(frames++):pcm(audio++));
  assert.deepEqual(calls,[]);
  assert.deepEqual(client.worker.receipts,[]);
  release();
  await Promise.resolve();
  assert.deepEqual(calls,[0,1]);
  client.epoch++;
  send(frame(2));
  send(pcm(2));
  assert.deepEqual(calls,[0,1]);
  assert.deepEqual(client.worker.receipts,[0,1,2]);
  send(frame(4));
  assert.match(client.error.message,/order/);
}
const sent=[];
let failure;
const port={postMessage:p=>sent.push(p)};
const worker=connect(port,"page",e=>failure=e);
await port.onmessage({data:{type:"init",local:true}});
const renderer={presentation:()=>new Uint8Array(320*224*4),resident_field:()=>new Uint8Array(1)};
const field=worker.present(renderer,{sequence:0,epoch:1},320,224,{});
await Promise.resolve();
assert.equal(sent.length,0);
await port.onmessage({data:{type:"admit",sequence:0,epoch:2}});
await field;
await worker.drain();
assert.equal(sent.length,1);
assert.equal(sent[0].direct,false);
assert.equal(sent[0].pixels.length,320*224*4);
await port.onmessage({data:{type:"admit",sequence:2,epoch:2}});
assert.match(failure.message,/order/);
console.log("Six delivery orders, delayed PCM, stale epochs, drain and reordering passed.");
