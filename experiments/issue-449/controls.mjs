// Reuse the archived server and UI probes with the ported modules.
import {readFileSync,writeFileSync} from "node:fs";
const src=readFileSync("experiments/issue-445/controls.mjs","utf8");
const order=readFileSync("experiments/issue-445/order.mjs","utf8");
writeFileSync("target/445/order.mjs",order.replaceAll("445/refined","445/candidate"));
await import("../../target/445/order.mjs");
// This side channel exists only in the disconnect probe. Hold delivery of
// the actual queue fence until the page has closed its presentation port.
function disconnectProbe(path,bytes) {
  if (path==="display.js") return bytes.toString().replace("await done;",`
    if (sequence===24) {
      self.probe.postMessage("held");
      await Promise.all([done,self.release.promise]);
    } else await done;`);
  if (path==="worker.js") return bytes.toString()
    .replace("const local=",`
      self.probe=new BroadcastChannel("disconnect");
      self.release=Promise.withResolvers();
      self.probe.onmessage=()=>self.release.resolve();
      const local=`)
    .replace("if (!epochs.has(id.sequence))",`
      if (id.sequence===25 && !epochs.has(25)) self.probe.postMessage("waiting");
      if (!epochs.has(id.sequence))`)
    .replace("port.postMessage(packet,transfer);",`
      port.postMessage(packet,transfer);
      if (id.sequence===24) self.probe.postMessage("sent");`);
  return bytes;
}
const modes=["disconnect","stopport","stoploss","stopinvalid","stopcontext","rows64"];
for (const mode of process.argv[2]==="disconnect"?["disconnect"]:modes) {
  process.argv[2]=mode;
  const code=src.replace('["async","page","on"]','[mode]')
    .replace("res.end(bytes);",'res.end(mode==="disconnect"?('+disconnectProbe+')(path,bytes):bytes);')
    .replace('"base":"new"','"base":"candidate"').replace('"base":"refined"','"base":"candidate"');
  const start=code.indexOf('  await probe.locator("#play").click();');
  const end=code.indexOf("} finally {\n  await browser.close()");
  if(start<0||end<start) throw Error("Unexpected UI source");
  writeFileSync("target/445/controls.mjs",mode==="rows64"?code:code.slice(0,start)+`
  await probe.waitForFunction(()=>!document.querySelector("#play").disabled);
  const evidence=await probe.evaluate(async mode=>{
    const {emulator:m}=await import("./app.js");
    const before=await m.export_backup_ram();
    const failure=Promise.withResolvers();
    const frames=[],credits=[],events=[];
    const post=m.client.worker.postMessage.bind(m.client.worker);
    m.client.worker.postMessage=(p,...args)=>{
      if(p.type==="presented") credits.push(p.sequence);
      return post(p,...args);
    };
    const prior=Promise.withResolvers();
    if(mode==="disconnect"){
      const channel=new BroadcastChannel("disconnect");
      const closed=Promise.withResolvers();
      channel.onmessage=async({data})=>{
        events.push(data);
        if(data!=="held") return;
        await prior.promise;
        m.client.presentationPort.close();
        events.push("closed");
        channel.postMessage("release");
        closed.resolve();
      };
      const audio=m.client.onAudio.bind(m.client);
      m.client.onAudio=async p=>{
        await audio(p);
        if(p.sequence===25) await closed.promise;
      };
    }
    const draw=m.client.onFrame;
    m.client.onFrame=p=>{frames.push(p.sequence);draw(p);if(p.sequence===23) prior.resolve()};
    m.client.onError=e=>failure.resolve(e.message);
    await m.client.play({paced:false});
    const error=await failure.promise;
    const after=await m.export_backup_ram();
    const info=await m.client.inspect();
    return {error:error.slice(0,120),frames,credits,events,peak:info.peakPendingFrames,
      pending:info.pendingFrames,video:info.pendingRenderFrames,
      bytes:after.length,equal:after.length===before.length && before.every((v,i)=>v===after[i])};
  },mode);
  console.log(browser.version(),mode,evidence);
  assert.deepEqual(evidence.credits,evidence.frames);
  if(mode==="disconnect"){
    assert.equal(evidence.frames.length,24);
    assert.equal(evidence.peak,2);
    assert.match(evidence.error,/Presentation timeout at field 24/);
    assert.deepEqual(evidence.events.toSorted(),["closed","held","sent","waiting"]);
    assert(evidence.events.indexOf("closed")<evidence.events.indexOf("sent"));
  }
  assert(evidence.frames.length>=22 && evidence.frames.length<=24);
  assert(evidence.frames.every((v,i)=>v===i));
  assert(evidence.error && evidence.equal && evidence.bytes===32768);
  assert(evidence.peak<=2 && !evidence.pending && !evidence.video);
`+code.slice(end));
  const timer=setTimeout(()=>{throw Error("terminal probe timeout")},mode==="rows64"?600000:90000);
  try {await import("../../target/445/controls.mjs?"+mode)}
  finally {clearTimeout(timer)}
}
