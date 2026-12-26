// SPDX-License-Identifier: MIT
// Preserve #462's launch configuration, credit and Worklet assertions.
import {readFileSync,writeFileSync} from "node:fs";
import {phone} from "./phone.mjs";
const engine=process.env.PHONE?"android":process.env.ENGINE464;
const directory=engine??"runs466";
if(!["android","firefox","webkit","runs466"].includes(directory)) throw Error("engine");
globalThis.connectPhone=phone;
globalThis.configure466=source=>{
  if(engine==="android")
    source=source.replace(/await chromium.launch.*?;/s,"await globalThis.connectPhone();");
  else if(engine)
    source=source.replace("import {chromium}", "import {"+engine+" as chromium}")
      .replace('channel:shell?undefined:"chrome",args:["--enable-gpu"]','executablePath:process.env.'+engine.toUpperCase());
  if(engine==="android" && process.env.TIMER466) {
    // Isolate a post-window diagnostic when a locked display supplies no rAF.
    const path="target/445/flow/scripts/";
    const js=readFileSync(path+"benchmark-player.mjs","utf8");
    let timed=js.replace("await new Promise(ok=>requestAnimationFrame(()=>requestAnimationFrame(ok)));",
      "await new Promise(ok=>setTimeout(ok,100));");
    if(timed===js) throw Error("pause probe missing");
    if(process.env.MATCH466) {
      // Measure the independent WebGL oracle at the actual submitted size.
      // Leave the player, resize observer and device resolution unchanged.
      timed=timed.replace("if(reference.resources) reference.measure();",`
        reference.measure=()=>{reference.outputWidth=w;reference.outputHeight=h};
        reference.measure();`).replace("ref=read(reference.canvas);",`
        if(reference.failed || reference.lost) throw Error("WebGL reference unavailable");
        ref=read(reference.canvas);`);
    }
    writeFileSync(path+"device-timer.mjs",timed);
    source=source.replace("flow/scripts/benchmark-player","flow/scripts/device-timer");
  }
  return source.replace('const marker=[','const marker=["inputs",')
    .replace('INPUT445:test==="inputs"', 'INPUT445:test==="inputs" || !!process.env.LOAD466');
};
const driver=readFileSync("experiments/issue-462/run.mjs","utf8")
  .replaceAll("exp/scripts","flow/scripts")
  .replace('mode.includes("exp")?', 'mode.includes("flow")?root+"/flow":mode.includes("bank")?root+"/bank":mode.includes("stage")?root+"/stage":mode.includes("exp")?')
  .replace('["solo","cost"', '["largecheck","repeatA","repeatB","large","phone","intro","queues","solo","cost"')
  .replaceAll("runs462",directory)
  .replace("issue-462/windows","issue-466/windows")
  .replace('writeFileSync("target/445/run462-', 'source=globalThis.configure466(source);\nwriteFileSync("target/445/run462-');
const file="target/445/play-"+process.pid+".mjs";
writeFileSync(file,driver);
await import("../../"+file);
