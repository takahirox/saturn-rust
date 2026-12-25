// Bound each previous crash case in its own browser process.
import {spawnSync} from "node:child_process";
console.log("guest,filter,mode,attempt,outcome");
for(const guest of ["prism","sparse"]){
  for(const filter of ["s-video","clean"]){
    const modes=["off","rows64","rowsrotdeltaring"];
    for(const [i,mode] of [...modes,...modes.toReversed()].entries()){
      const r=spawnSync(process.execPath,["experiments/issue-456/run.mjs","one","shell",guest,mode,i,filter],
        {encoding:"utf8",env:{...process.env,SHELL145:"1"},timeout:60000});
      const outcome=r.stderr.includes("PAGE_CRASH")?"crash":r.error?"timeout":r.status===0?"pass":"error";
      if(outcome==="error") console.error(r.stderr.slice(-480));
      console.log([guest,filter,mode,i,outcome].join(","));
    }
  }
}
