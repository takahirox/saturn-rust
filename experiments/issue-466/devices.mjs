// SPDX-License-Identifier: MIT
// Additional device diagnostics. Keep failed activation and short samples
// separate from the matched desktop and Android pairs.
import {spawnSync} from "node:child_process";
import {existsSync,readFileSync,statSync} from "node:fs";
const flow="rowsrotdeltanewindexbatcharenabyteearlyfusenativerecoverflowpagesleancolorsolo";
const phone=!!process.env.PHONE;
const engine=phone?"android":"firefox";
const crt=phone && process.env.CRT466;
const phase=flow.replace("flow","stage")+"phasecheck";
const cases=crt?[
  ["clean","mixed",process.env.MATCH466?"composite":"clean",flow+"deadlinedefercheck"],
  ["clean","mixed","s-video",phase],
  ["clean","mixed","s-video",flow+"deadlinedefercheck"],
  ["clean","mixed","rgb",flow+"deadlinedefercheck"],
]:phone?[
  ["clean","parity","clean",flow+"deadlinedefercheck"],
  ["clean","deep","clean",flow+"deadlinedefercheck"],
  ["clean","mixed","s-video",flow+"deadlinedefercheck"],
  ["clean","sparse","clean","off"],
]:["off",flow,flow+"defer",flow+"deadlinedefer",flow+"deadlinedefer",flow+"defer",flow,"off"]
  .map(mode=>["clean","sparse","clean",mode]);
for (const [i,[test,guest,filter,mode]] of cases.entries()){
  const index=(process.env.MATCH466?400:crt?300:process.env.TIMER466?200:100)+i;
  const label=[test,guest,filter,mode,index].join("-");
  const start=Date.now();
  const result=spawnSync(process.execPath,["experiments/issue-466/run.mjs","one",test,guest,mode,index,filter],
    {encoding:"utf8",timeout:phone?undefined:90000,env:{...process.env,...(phone?{}:{ENGINE464:engine}),
      WARM:crt?"28":phone?"48":"60",FIELDS:crt?"16":phone?"24":"64"}});
  const file="target/445/"+engine+"/"+label+".json";
  const window=(result.status===0 || crt) && existsSync(file) && statSync(file).mtimeMs>=start && result.status!==null?JSON.parse(readFileSync(file)):null;
  const snapshot="target/device-"+result.pid+".json";
  const diagnostic=process.env.DIAG466 && existsSync(snapshot)?JSON.parse(readFileSync(snapshot)):null;
  const diagnostics=result.status===0?[]:result.stderr.split("\n")
    .filter(line=>line && !line.includes("file:///") && !line.includes(" at ") && !line.includes("404"))
    .map(line=>line.replaceAll(process.cwd(),".").replaceAll(process.env.HOME,"~").slice(0,200)).slice(0,8);
  console.log(JSON.stringify({engine,label,status:result.status,error:result.error?.code,window,diagnostic,diagnostics}));
  if(result.error) break;
}
