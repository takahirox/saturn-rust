// SPDX-License-Identifier: MIT
// Route the corrected #464 probes and all their assertions to the new tree.
import {readFileSync,writeFileSync} from "node:fs";
const task=process.argv[2];
const file=["regressions","other","lifecycle"].includes(task)?process.argv.splice(2,1)[0]:"probe";
const path="target/445/"+file+"466.mjs";
let src=readFileSync("experiments/issue-464/"+file+".mjs","utf8")
  .replaceAll("issue-464/run","issue-466/run")
  .replaceAll("stage","flow")
  .replaceAll("solophase","solodeadlinedefer")
  .replace('["bank","view"],',"")
  .replace('["stock","flow","bank"]','["stock","flow"]')
  .replace('await import("../../target/445/probes464.mjs")','await import("./probes464.mjs")')
  .replace("s.restoreLinear\");",'s.restoreLinear,s.streamBytes,s.streamMs,s.streamImage");');
if(file==="probe" && task==="boundaries"){
  const hook=readFileSync("experiments/issue-466/boundary.mjs","utf8");
  src=src.replace('read("instrument")',`read("instrument").replace('if(test==="recovery")',`+
    JSON.stringify(hook+'\nif(test==="recovery")')+')');
}
if(file==="lifecycle" && process.env.HEADED)
  src=src.replace("  writeFileSync(file,server+",'  writeFileSync(file,server.replace("chromium.launch({","chromium.launch({headless:false,")+');
writeFileSync(path,src);
await import("../../"+path);
