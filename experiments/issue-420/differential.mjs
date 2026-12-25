// Run the archived paired machine, audio, save/restore and readback checks
// against the frozen packages, including all new disc sequences.
import { readFileSync, writeFileSync } from "node:fs";
const source=readFileSync("experiments/issue-409/differential.mjs","utf8")
  .replace('["web/pkg","target/409/pkg"]','["target/409/pkg","target/420/candidate/target/409/pkg"]')
  .replace('["stress",true]', '["stress",true],["sparse",true],["cycle",true],["mixed",true]')
  .replace('name==="stress"?"target/409/stress.iso":"web/prism-courier.iso"',
    'name==="prism"?"web/prism-courier.iso":"target/409/"+name+".iso"');
if(!source.includes("candidate/target") || !source.includes('["mixed",true]') ||
   !source.includes('"+name+".iso"')) throw Error("Unexpected differential source");
writeFileSync("target/420/differential.mjs",source);
await import("../../target/420/differential.mjs");
