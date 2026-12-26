// SPDX-License-Identifier: MIT
// Reuse the frozen launch, assertions, Worklet and marker instruments verbatim.
import {readFileSync,writeFileSync} from "node:fs";
const file = "target/445/launch464-"+process.pid+".mjs";
const driver = readFileSync("experiments/issue-462/run.mjs","utf8")
  .replaceAll("exp/scripts","stage/scripts")
  .replace('mode.includes("exp")?', 'mode.includes("bank")?root+"/bank":mode.includes("stage")?root+"/stage":mode.includes("exp")?')
  .replace('["solo","cost"', '["intro","queues","solo","cost"')
  .replaceAll("runs462",process.env.BANK464?"runsBank":"runs464")
  .replace("issue-462/windows","issue-464/windows");
const engine=process.env.ENGINE464;
if (engine && !["firefox","webkit"].includes(engine)) throw Error("invalid engine");
const other=engine && `source=source.replace('import {chromium}', 'import {${engine} as chromium}')
  .replace('channel:shell?undefined:"chrome",args:["--enable-gpu"]','executablePath:process.env.${engine.toUpperCase()}')
  .replace('root+"/runs464"','root+"/${engine}"');`;
writeFileSync(file,engine ? driver.replace('writeFileSync("target/445/run462-',other+'\nwriteFileSync("target/445/run462-') : driver);
await import("../../"+file);
