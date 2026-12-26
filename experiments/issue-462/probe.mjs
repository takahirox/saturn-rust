// SPDX-License-Identifier: MIT
// Reuse the paired software, lifecycle, fault and shell assertions from #460.
import {readFileSync,writeFileSync} from "node:fs";
const root="target/445/";
const combo="rowsrotdeltanewindexbatcharenabyteearlyencodefusenativerecoverexppagesleancolorlocal";
const script=readFileSync("experiments/issue-460/probe.mjs","utf8");
const body=script.slice(0,script.indexOf('writeFileSync(root+"probe460.mjs"'))
  .replace(/const combo=.*;/,"const combo="+JSON.stringify(combo)+";")
  .replaceAll("issue-460/run","issue-462/run")
  .replace('if(test==="shell") src=src.replaceAll(combo,combo+"guard");',"")
  .replace('["byte",true]', '["wide",true],["byte",true]')
  .replace('o.v.byte_index?.()', 'o.v.byte_index?.();o.v.options462?.(true,true)')
  .replace('["byte","parity"]','["wide","parity"]');
const finalize=readFileSync("experiments/issue-462/instrument.mjs","utf8");
writeFileSync(root+"driver462.mjs",body+finalize);
await import("../../target/445/driver462.mjs");
