// SPDX-License-Identifier: MIT
// Retain #456's assertions and its instrumented software player.
import {readFileSync,writeFileSync} from "node:fs";
if(process.argv[2]==="profile") await import("./profile.mjs");
const prior=readFileSync("experiments/issue-456/run.mjs","utf8");
const build=prior.slice(0,prior.indexOf("if(process.env.PROOF456)"));
const entry=build+`
source=source.replace('const tree=', 'const tree=mode.includes("lab")?root+"/lab":')
 .replace('next/scripts/benchmark-player', 'lab/scripts/benchmark-player')
 .replace('root+"/runs456"', 'root+"/runs458"')
 .replace('const paced=[', 'const paced=test==="individual"||[')
 .replace('const marker=[','const marker=test==="pcm"||[')
 .replace('DELAY449:test==="delayed"', 'DELAY449:["delayed","pcm"].includes(test)')
 .replace('const warm=test', 'const warm=Number(process.env.WARM)|| (test')
 .replace('?340:80;', '?340:80);');
if(process.argv[2]==="profile") source=source.replace("lab/scripts/benchmark-player","lab/scripts/profile");
if(process.env.PROOF456) source=source.replace("lab/scripts/benchmark-player","lab/scripts/proof").replace("/runs458","/proof")
  .replace("[seq,depth]),[[24,2],[25,1]]", "[seq,seq===24?[1,2].includes(depth):depth===2]),[[24,true],[25,true]]");
writeFileSync("target/445/run458.mjs",source+readFileSync("experiments/issue-458/windows.mjs","utf8"));
await import("./run458.mjs");`;
writeFileSync("target/445/entry458.mjs",entry);
await import("../../target/445/entry458.mjs");
