// Isolate each crash test and include the exact #420 warmup and length.
import {spawnSync} from "node:child_process";
console.log("guest,filter,mode,attempt,outcome");
for (const guest of ["prism","sparse","stress","lab"]) {
  for (const mode of ["off","on","async","page","sync","batch32","batch64","upload","missing420"]) {
    for (const filter of guest==="prism"?["clean","s-video"]:["s-video"]) {
      for(let i=0;i<2;i++) {
        const r=spawnSync(process.execPath,["experiments/issue-445/run.mjs","one",guest,filter,mode,i],
          {encoding:"utf8",env:{...process.env,SHELL145:"1"},timeout:45000});
        const outcome=r.stderr.includes("PAGE_CRASH")?"crash":r.error?"timeout":r.status===0?"pass":"error";
        if(outcome==="error") console.error(r.stderr.slice(-420));
        console.log([guest,filter,mode,i,outcome].join(","));
      }
    }
  }
}
