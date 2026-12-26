// SPDX-License-Identifier: MIT
// Reuse #449's real player launch, fixtures, admission and field assertions.
import {readFileSync,writeFileSync} from "node:fs";
let source=readFileSync("experiments/issue-449/run.mjs","utf8");
source=source.slice(0,source.indexOf("try{\n  if(args[0]"));
source=source.replace('root+"/runs"','root+"/runs456"')
  .replace('const tree=root+', 'const tree=mode==="original"?root+"/original":["rows64","observe64"].includes(mode)?root+"/candidate":!reference?root+"/next":root+')
  .replace('mode==="oldrows"?"rows":mode','mode==="original"?"rows64":mode')
  .replace('445/candidate/scripts','445/next/scripts')
  .replace('loop:[],', 'loop:[],rotate:["--disc","target/409/rotate/hardware-lab.cue","--track","target/409/rotate/hardware-lab.iso","--track","target/409/rotate/hardware-lab-audio.bin"],')
  .replace('const n=shell','const n=Number(process.env.FIELDS)|| (shell')
  .replace('?32:64;', '?32:64);')
  .replace('const warm=marker?', 'const warm=test==="bare"?80:marker?')
  .replace('const paced=test', 'const paced=["overlap","journal","bare","sustain","control","pal","held","trace"].includes(test)||test')
  .replace('["markers","delayed"]','["markers","delayed","pal","held","trace"]')
  .replace('if(test==="fault")', `if(test==="recover"){
    assert.equal(w.draws,n);
    assert.equal(w.direct,0);
    if(mode!=="off"){
      assert.deepEqual(data.final.failures.map(([seq,,depth])=>[seq,depth]),[[24,2],[25,1]]);
      assert.deepEqual([t.sampled,t.created,t.resolved,t.gpuRows,t.fallback],[0,0,0,0,n*224]);
    }
    return;
  } if(test==="fault")`)
  .replace('if(["mixed","size","parity"]', 'if(!mode.includes("delta")&&["mixed","size","parity"]');
if(!source.includes("next/scripts") || source.includes("if(args[0]")) throw Error("driver drift");
if(process.env.PROOF456) {
  source=source.replace("next/scripts/benchmark-player","next/scripts/proof")
    .replace("/runs456","/proof");
}
writeFileSync("target/445/run456.mjs",source+"\n"+readFileSync("experiments/issue-456/windows.mjs","utf8"));
await import("../../target/445/run456.mjs");
