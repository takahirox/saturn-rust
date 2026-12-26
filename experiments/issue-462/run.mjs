// SPDX-License-Identifier: MIT
// Keep the #456 player harness and its field/credit/readback assertions.
import {readFileSync,writeFileSync} from "node:fs";
const prior=readFileSync("experiments/issue-456/run.mjs","utf8");
if(process.argv[2]==="audio"){
  const probe=readFileSync("experiments/issue-460/audio.mjs","utf8");
  writeFileSync("target/445/audio462.mjs",probe.replace("research/scripts","exp/scripts"));
  await import("../../target/445/audio462.mjs");
}
const at=Number(process.env.AT??24);
const entry=prior.slice(0,prior.indexOf("if(process.env.PROOF456)"))+`
source=source.replace('const tree=', 'const tree=mode.includes("exp")?root+"/exp":mode.includes("guard")?root+"/guard":mode.includes("lab")?root+"/lab":')
 .replace('next/scripts/benchmark-player', 'exp/scripts/benchmark-player')
 .replace('root+"/runs456"', 'root+"/runs462"')
 .replace('const paced=[', 'const paced=["solo","cost","ablate","bare","stream","screens","split","warm","prior","profile","audio"].includes(test)||[')
 .replace('const marker=[','const marker=["light","pcm","stream", "screens","bare","isolated"].includes(test)||[')
 .replace('DELAY449:test==="delayed"', 'DELAY449:["delayed","light","pcm"].includes(test)')
 .replace('const warm=test', 'const warm=Number(process.env.WARM)|| (test')
 .replace('?340:80;', '?340:80);');
if(process.argv[2]==="audio") source=source.replace("exp/scripts/benchmark-player","exp/scripts/audio-probe")
  .replace('test==="timed"?["--cpu"', '(test==="timed" || test==="audio" && guest==="stress")?["--cpu"');
if(process.env.PROOF456) source=source.replace("exp/scripts/benchmark-player","exp/scripts/proof").replace("/runs462","/proof")
  .replace("[seq,depth]),[[24,2],[25,1]]", "seq).filter(seq=>seq===${at}),[${at}]");
writeFileSync("target/445/run462-${process.pid}.mjs",source+readFileSync("experiments/issue-462/windows.mjs","utf8"));
await import("./run462-${process.pid}.mjs");`;
writeFileSync(`target/445/entry462-${process.pid}.mjs`,entry);
await import(`../../target/445/entry462-${process.pid}.mjs`);
