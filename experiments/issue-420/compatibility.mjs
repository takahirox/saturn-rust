// Keep the pinned shell probes isolated. A page crash can leave evaluation
// promises unresolved, so the parent owns a deadline and records failures.
import {spawnSync} from "node:child_process";
import {chromium} from "playwright";

if (process.argv.length===2) {
  console.log("guest,filter,mode,attempt,result");
  for(const [guest,filter,mode] of [
    ["prism","s-video","off"], ["prism","s-video","on"],
    ["prism","clean","on"], ["prism","s-video","legacy"],
    ["sparse","s-video","on"], ["stress","s-video","on"],
    ["lab","s-video","on"], ["prism","s-video","missing"],
  ]) for(const attempt of [1,2]) {
    const run=spawnSync(process.execPath,[process.argv[1],guest,filter,mode],
      {encoding:"utf8",timeout:45000});
    const result=run.stdout.includes("PAGE_CRASH")?"crash":run.error?"timeout":
      run.status===0 && run.stdout.includes("PASS")?"pass":"error";
    console.log([guest,filter,mode,attempt,result].join(","));
    if(result==="error") console.error(run.stderr.slice(-450));
  }
} else {
  const [guest,filter,mode]=process.argv.slice(2);
  const tree=mode==="legacy"?"target/420/ref":"target/420/candidate";
  const browser=globalThis.batchBrowser=await chromium.launch({args:["--enable-gpu"]});
  const newPage=browser.newPage.bind(browser);
  browser.newPage=async (...args)=>{
    const page=await newPage(...args);
    page.on("crash",()=>{ console.log("PAGE_CRASH"); void browser.close(); });
    return page;
  };
  const disc=guest==="lab"?["web/hardware-lab.cue","--track","web/hardware-lab.iso",
    "--track","web/hardware-lab-audio.bin"]:[guest==="prism"?"web/prism-courier.iso":"target/409/"+guest+".iso"];
  process.env.CAPACITY409="1";
  process.argv=[process.execPath,"scripts/benchmark-player.mjs","--web",tree+"/web",
    "--pkg",mode==="off"?"target/409/pkg":tree+"/target/409/pkg","--warmup","340",
    "--fields","144","--runs","1","--display-filter",filter,"--gpu","--resident",mode,
    "--unpaced","--disc",...disc];
  const log=console.log;
  console.log=value=>{
    if(value==="PAGE_CRASH") return log(value);
    const [w]=JSON.parse(value).windows;
    if(w.active===((mode==="on"||mode==="legacy")&&guest!=="lab"?144:0)) log("PASS");
  };
  try {await import("../../target/420/candidate/scripts/benchmark-player.mjs")}
  finally {await browser.close()}
}
