// SPDX-License-Identifier: MIT
// Keep the full-window software hash oracle and the guarded redraw checks.
import {readFileSync,writeFileSync} from "node:fs";
const read=name=>readFileSync("experiments/issue-462/"+name+".mjs","utf8");
const root="target/445/";
const combo="rowsrotdeltanewindexbatcharenabyteearlyfusenativerecoverstagepagesleancolorsolophase"+(process.env.BANK464?"bank":"");
const probe=read("probe")
  .replace(/const combo=.*;/,"const combo="+JSON.stringify(combo)+";")
  .replace("issue-462/run","issue-464/run")
  .replace('["wide",true]','["deep",true],["wide",true]')
  .replace('["wide","parity"]','["deep","parity"]')
  .replace("experiments/issue-462/instrument.mjs",root+"instrument464.mjs");
writeFileSync(root+"instrument464.mjs",read("instrument")
  .replaceAll('"exp"','"stage"')
  .replace("../../experiments/issue-462/recovery.mjs","./recovery464.mjs"));
writeFileSync(root+"recovery464.mjs",read("recovery")
  .replaceAll("issue-462/run","issue-464/run")
  .replace("/exp/scripts","/stage/scripts")
  .replace("s.restoreMs,s.rebuildMs","s.restoreMs,s.rebuildMs,s.restoreLinear"));
writeFileSync(root+"probes464.mjs",probe);
await import("../../target/445/probes464.mjs");
