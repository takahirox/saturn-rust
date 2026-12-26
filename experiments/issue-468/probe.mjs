// SPDX-License-Identifier: MIT
import {readFileSync,writeFileSync} from "node:fs";
const ports=process.argv[2]==="ports";
let src=readFileSync("experiments/issue-466/"+(ports?"ports":"probe")+".mjs","utf8")
  .replaceAll("flow","flow468")
  .replaceAll("solodeadlinedefer", "solosealsinglereserve"+(process.env.DELAY468?"Delay":""))
  .replaceAll("issue-466/run","issue-468/run");
// Either adjacent pair can be outstanding at loss. Require the actual
// failing pair and keep every hash starting at its first sequence.
if(process.env.VIEW462) src=src.replace('writeFileSync(path,src);', `
  src=src.replace('writeFileSync(root+"recovery464.mjs",recovery);',
    'writeFileSync(root+"recovery464.mjs",recovery.replace("[at,at+1]", "[first,first+1]"));');
  writeFileSync(path,src);`);
const file="target/445/probe468.mjs";
writeFileSync(file,src);
await import("../../"+file);
