// SPDX-License-Identifier: MIT
// Keep the same Wasm, guests, launch options and assertions. Separate output
// by engine even if a browser cannot complete startup or readback.
import {spawnSync} from "node:child_process";
import {existsSync,readFileSync} from "node:fs";
const mode="rowsrotdeltanewindexbatcharenabyteearlyfusenativerecoverstagepagesleancolorsolophase";
for (const engine of ["firefox","webkit"]) {
  for (const [test,guest,arm] of [["clean","sparse","off"],["clean","sparse",mode],
    ["verify","deep",mode+"check"],["verify","parity",mode+"check"]]) {
    const label=[test,guest,"clean",arm,0].join("-");
    const r=spawnSync(process.execPath,["experiments/issue-464/run.mjs","one",test,guest,arm,0,"clean"],
      {encoding:"utf8",timeout:45000,env:{...process.env,ENGINE464:engine,FIELDS:"24",WARM:"40"}});
    const summary={engine,label,status:r.status,signal:r.signal,error:r.error?.code};
    if(r.status!==0) summary.diagnostics=r.stderr.split("\n")
      .filter(line=>line && !line.includes("file:///") && !line.includes(" at ") && !line.includes("404"))
      .map(line=>line.replaceAll(process.cwd(),".").replaceAll(process.env.HOME,"~").slice(0,240)).slice(0,8);
    const file="target/445/"+engine+"/"+label+".json";
    if (existsSync(file)) summary.window=JSON.parse(readFileSync(file));
    console.log(JSON.stringify(summary));
    if(arm!=="off" && r.status!==0) break;
  }
}
