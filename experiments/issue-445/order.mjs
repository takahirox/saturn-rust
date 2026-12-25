// Deterministic ordering checks outside GPU measurements.
import assert from "node:assert/strict";
import { chromium } from "playwright";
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

// Without a recovery copy a failed send must stop capture and report
// the error to the Video Worker. No packet or credit can be synthesized.
const broken={postMessage(){throw Error("port failed")}};
const errors=[];
const terminal=connect(broken,"page",error=>errors.push(error.message));
await broken.onmessage({data:{type:"init",local:true}});
await broken.onmessage({data:{type:"admit",sequence:0,epoch:0}});
let capture=true;
await terminal.present({...renderer,resident_mode:value=>capture=value},{sequence:0,epoch:0},320,224,{});
await terminal.drain();
assert.deepEqual(errors,["port failed"]);
assert.equal(terminal.capture,false);
assert.equal(capture,false);

// Use the real page-owned device, attached canvas and presentation channel.
// Control the Machine messages and hold one GPU completion notification
// so cancellation cannot race through the test on a fast device.
const browser=await chromium.launch({channel:"chrome",args:["--enable-gpu"]});
try {
  const page=await browser.newPage();
  const errors=[];
  page.on("pageerror",error=>errors.push(error.message));
  const timeout=setTimeout(()=>void browser.close(),15000).unref();
  await page.route("**/*",route=>{
    const path=new URL(route.request().url()).pathname;
    if (path==="/") return route.fulfill({contentType:"text/html",body:
      '<canvas id="screen"></canvas><select id="display-filter"><option>clean</option></select>'});
    if (!/^\/[a-z-]+\.js$/.test(path)) return route.abort();
    return route.fulfill({path:"target/445/refined/web"+path,contentType:"text/javascript"});
  });
  await page.goto("http://localhost/");
  const evidence=await page.evaluate(async()=>{
    const {PlaybackClient}=await import("./playback-client.js");
    self.directTest="page";
    const init=Promise.withResolvers(), held=Promise.withResolvers(), release=Promise.withResolvers();
    const admitted=[], credits=[], callbacks=[], submissions=[];
    const admissions=Array.from({length:4},()=>Promise.withResolvers());
    const receipts=Array.from({length:4},()=>Promise.withResolvers());
    let port;
    self.Worker=class {
      postMessage(p) {
        if (p.type==="presentation") {
          port=p.port;
          port.onmessage=({data})=>{
            if (data.type==="init") init.resolve(data);
            if (data.type==="admit") {
              admitted.push([data.sequence,data.epoch]);
              admissions[data.sequence].resolve();
            }
          };
        } else if (p.type==="presented") {
          credits.push(p.sequence);
          receipts[p.sequence].resolve();
        } else if (p.type==="command") {
          this.onmessage({data:{type:"result",id:p.id}});
        }
      }
      terminate() {port.close()}
    };
    const client=new PlaybackClient({directPresentation:true,
      onFrame:p=>callbacks.push(p.sequence),onError:e=>{throw e}});
    const ready=await init.promise;
    if (!ready.local) throw Error(ready.error);
    const canvas=document.querySelector("#direct");
    client.worker.onmessage({data:{type:"ready"}});
    const complete=GPUQueue.prototype.onSubmittedWorkDone;
    let delivering;
    const deliver=client.presentationPort.onmessage;
    client.presentationPort.onmessage=event=>{
      delivering=event.data.sequence;
      deliver(event);
    };
    const submit=GPUQueue.prototype.submit;
    GPUQueue.prototype.submit=function(commands) {
      submit.call(this,commands);
      submissions.push(delivering);
    };
    GPUQueue.prototype.onSubmittedWorkDone=function() {
      const done=complete.call(this);
      if (delivering!==1) return done;
      held.resolve();
      return Promise.all([done,release.promise]);
    };
    const audio=(sequence,epoch)=>client.worker.onmessage({data:{
      type:"audio",sequence,epoch,pcm:new Int16Array(10)}});
    const frame=(sequence,epoch)=>port.postMessage({type:"frame",direct:true,sequence,epoch,
      width:320,height:224,stats:{},pixels:new Uint8Array(320*224*4).fill(sequence)});
    audio(0,0);
    await admissions[0].promise;
    frame(0,0);
    await receipts[0].promise;
    if (canvas.hidden) throw Error("initial draw hidden");
    audio(1,0);
    await admissions[1].promise;
    frame(1,0);
    await held.promise;
    audio(2,0);
    await admissions[2].promise;
    await client.reset({});
    const delayed=Promise.withResolvers();
    client.presentationPort.addEventListener("message",()=>delayed.resolve(),{once:true});
    frame(2,0);
    await delayed.promise;
    if (credits.length!==1 || !canvas.hidden) throw Error("premature credit or visible stale canvas");
    release.resolve();
    await receipts[2].promise;
    if (!canvas.hidden) throw Error("cancelled completion made canvas visible");
    audio(3,1);
    await admissions[3].promise;
    frame(3,1);
    await receipts[3].promise;
    if (canvas.hidden) throw Error("new epoch hidden");
    client.close();
    return {admitted,credits,callbacks,submissions};
  });
  clearTimeout(timeout);
  assert.deepEqual(errors,[]);
  assert.deepEqual(evidence,{admitted:[[0,0],[1,0],[2,0],[3,1]],
    credits:[0,1,2,3],callbacks:[0,3],submissions:[0,1,3]});
  console.log(browser.version(),evidence);
} finally {await browser.close()}
