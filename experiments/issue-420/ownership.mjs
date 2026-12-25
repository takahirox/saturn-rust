// Deterministic delivery orders, including asynchronous audio credit.
import assert from "node:assert/strict";
import {PlaybackClient} from "../../target/420/candidate/web/playback-client.js";

globalThis.Worker=class {
  receipts=[];
  postMessage(data) { if(data.type==="presented") this.receipts.push(data.sequence); }
  terminate() {}
};
globalThis.ImageBitmap=class {
  width=320; height=224;
  close() { assert(this.width); this.width=this.height=0; }
};
for(let mask=0;mask<16;mask++) {
  const seen=[];
  let admit;
  const client=new PlaybackClient({
    onFrame:({pixels})=>{assert.equal(pixels.width,320); seen.push(pixels)},
    onAudio:({sequence})=>sequence===0?new Promise(ok=>{admit=ok}):null,
  });
  const send=data=>client.worker.onmessage({data});
  const a=new ImageBitmap(), b=new ImageBitmap();
  for(let sequence=0;sequence<4;sequence++){
    const audio={sequence,epoch:0,type:"audio",pcm:new Int16Array(2)};
    const frame={sequence,epoch:0,type:"frame",fields:sequence+1,width:320,height:224,
      reuse:sequence%2,pixels:[a,null,b,null][sequence]};
    (mask&(1<<sequence)?[frame,audio]:[audio,frame]).forEach(send);
    if(sequence===1) {
      assert.deepEqual(seen,[]);
      admit();
      await Promise.resolve();
    }
  }
  assert.deepEqual(client.worker.receipts,[0,1,2,3]);
  assert.deepEqual(seen,[a,a,b,b]);
  assert.equal(a.width,0);
  assert.equal(b.width,320);
  client.epoch++;
  const stale=new ImageBitmap();
  for(const sequence of [4,5]){
    send({type:"audio",sequence,epoch:sequence-4,pcm:new Int16Array(0)});
    send({type:"frame",sequence,epoch:sequence-4,width:320,height:224,
      fields:sequence+1,reuse:sequence===5,pixels:sequence===4?stale:null});
  }
  assert.match(client.error.message,/Invalid retained frame/);
  assert.equal(stale.width,0);
  assert.equal(b.width,0);
  assert.equal(seen.length,4);
}
console.log("16 delivery orders and stale epochs passed");
