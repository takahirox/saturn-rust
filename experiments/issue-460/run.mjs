// SPDX-License-Identifier: MIT
// Retain #456's assertions and its instrumented software player.
import {readFileSync,writeFileSync} from "node:fs";

const ablate=["individual","warmed"].includes(process.argv[2]);
if(ablate) await import("./defer.mjs");
if(process.argv[2]==="audio") await import("./audio.mjs");
const prior=readFileSync("experiments/issue-456/run.mjs","utf8");
const build=prior.slice(0,prior.indexOf("if(process.env.PROOF456)"));
const entry=build+`
source=source.replace('const tree=', 'const tree=mode.includes("guard")?root+"/guard":mode.includes("new")?root+"/research":mode.includes("lab")?root+"/lab":')
 .replace('next/scripts/benchmark-player', 'research/scripts/benchmark-player')
 .replace('root+"/runs456"', 'root+"/runs460"')
 .replace('const paced=[', 'const paced=["individual","warmed","profile","audio","guard"].includes(test)||[')
 .replace('const marker=[','const marker=["light","pcm"].includes(test)||[')
 .replace('DELAY449:test==="delayed"', 'DELAY449:["delayed","light","pcm"].includes(test)')
 .replace('const warm=test', 'const warm=Number(process.env.WARM)|| (test')
 .replace('?340:80;', '?340:80);');

if(${ablate}) source=source.replace("research/scripts/benchmark-player","research/scripts/ablate");
if(process.argv[2]==="audio") source=source.replace("research/scripts/benchmark-player","research/scripts/audio-probe")
  .replace('test==="timed"?["--cpu"', '(test==="timed" || test==="audio" && guest==="stress")?["--cpu"');
if(process.env.PROOF456) source=source.replace("research/scripts/benchmark-player","research/scripts/proof").replace("/runs460","/proof")
  .replace("[seq,depth]),[[24,2],[25,1]]", "seq).filter(seq=>seq===24),[24]");
writeFileSync("target/445/run460.mjs",source+readFileSync("experiments/issue-460/windows.mjs","utf8"));
await import("./run460.mjs");`;
writeFileSync("target/445/entry460.mjs",entry);
await import("../../target/445/entry460.mjs");
