// SPDX-License-Identifier: MIT
// Keep #466's real PCM admission, server, launch and assertions.
import {readFileSync,writeFileSync} from "node:fs";
let js=readFileSync("experiments/issue-466/run.mjs","utf8")
  .replace("./phone.mjs","../../experiments/issue-466/phone.mjs")
  .replaceAll("runs466","runs468")
  .replaceAll("flow/scripts","flow468/scripts")
  .replace('mode.includes("flow")?', 'mode.includes("flow468")?root+"/flow468":mode.includes("flow")?')
  .replace("issue-466/windows","issue-468/windows")
  .replace('["largecheck",','["gpudelay","largecheck",')
  .replace('const marker=["inputs",','const marker=["gpudelay","inputs",');
if(process.argv[2]==="breakdown") js=js
  .replace('globalThis.configure466=source=>{', '$& source=source.replace("flow468/scripts/benchmark-player","flow468/scripts/breakdown");')
  .replace('["gpudelay","largecheck",','["breakdown","gpudelay","largecheck",');
if(process.env.DELAY468) js=js.replace("globalThis.configure466=source=>{",`
  $& source=source.replace('const paced=', 'const paced=test==="recover"||')
    .replace('DELAY449:[','DELAY449:test==="recover"||[');`);
if(process.env.GEOMETRY468) js=js.replace("globalThis.configure466=source=>{",`
  $& source=source.replace("flow468/scripts/benchmark-player","flow468/scripts/geometry")
    .replace("const paced=", 'const paced=["geometry","shift","tallcheck"].includes(test)||')
    .replace("const marker=", 'const marker=["geometry","shift"].includes(test)||');`);
const file="target/445/driver468-"+process.pid+".mjs";
writeFileSync(file,js);
await import("../../"+file);
