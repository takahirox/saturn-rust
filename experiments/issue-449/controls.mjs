// Reuse the archived server and UI probes with the ported modules.
import {readFileSync,writeFileSync} from "node:fs";
const src=readFileSync("experiments/issue-445/controls.mjs","utf8");
const order=readFileSync("experiments/issue-445/order.mjs","utf8");
writeFileSync("target/445/order.mjs",order.replaceAll("445/refined","445/candidate"));
await import("../../target/445/order.mjs");
for (const mode of ["stopport","stoploss","stopinvalid","stopcontext","rows64"]) {
  process.argv[2]=mode;
  const code=src.replace('["async","page","on"]','[mode]')
    .replace('"base":"new"','"base":"candidate"').replace('"base":"refined"','"base":"candidate"');
  const start=code.indexOf('  await probe.locator("#play").click();');
  const end=code.indexOf("} finally {\n  await browser.close()");
  if(start<0||end<start) throw Error("Unexpected UI source");
  writeFileSync("target/445/controls.mjs",mode==="rows64"?code:code.slice(0,start)+`
  await probe.waitForFunction(()=>!document.querySelector("#play").disabled);
  const evidence=await probe.evaluate(async()=>{
    const {emulator:m}=await import("./app.js");
    const before=await m.export_backup_ram();
    const failure=Promise.withResolvers();
    const frames=[];
    const draw=m.client.onFrame;
    m.client.onFrame=p=>{frames.push(p.sequence);draw(p)};
    m.client.onError=e=>failure.resolve(e.message);
    await m.client.play({paced:false});
    const error=await failure.promise;
    const after=await m.export_backup_ram();
    const info=await m.client.inspect();
    return {error:error.slice(0,120),frames,peak:info.peakPendingFrames,
      pending:info.pendingFrames,video:info.pendingRenderFrames,
      bytes:after.length,equal:after.length===before.length && before.every((v,i)=>v===after[i])};
  });
  console.log(mode,evidence);
  assert(evidence.frames.length>=22 && evidence.frames.length<=24);
  assert(evidence.frames.every((v,i)=>v===i));
  assert(evidence.error && evidence.equal && evidence.bytes===32768);
  assert(evidence.peak<=2 && !evidence.pending && !evidence.video);
`+code.slice(end));
  const timer=setTimeout(()=>{throw Error("terminal probe timeout")},mode==="rows64"?600000:90000);
  try {await import("../../target/445/controls.mjs?"+mode)}
  finally {clearTimeout(timer)}
}
