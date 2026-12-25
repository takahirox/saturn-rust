// One process per trial so a renderer crash cannot contaminate the next.
import {spawnSync} from "node:child_process";
console.log("guest,filter,mode,attempt,outcome");
for(const guest of ["prism","sparse","stress","lab"]) {
  const modes=guest==="prism"?["off","on","rows64"]:["rows64"];
  for(const mode of modes) for(const filter of guest==="prism"?["clean","s-video"]:["s-video"]) {
    for(let i=0;i<2;i++){
      const result=spawnSync(process.execPath,["experiments/issue-449/run.mjs","one","shell",guest,mode,i,filter],
        {encoding:"utf8",env:{...process.env,SHELL145:"1"},timeout:60000});
      const outcome=result.stderr.includes("PAGE_CRASH")?"crash":result.error?"timeout":result.status===0?"pass":"error";
      if(outcome==="error")console.error(result.stderr.slice(-500));
      console.log([guest,filter,mode,i,outcome].join(","));
    }
  }
}
