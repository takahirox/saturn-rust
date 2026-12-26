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
let recovery=read("recovery")
  .replaceAll("issue-462/run","issue-464/run")
  .replace("/exp/scripts","/stage/scripts")
  // Stop the producer in both arms before starting the next guest field.
  // The benchmark's eventual pause click can otherwise trail by many callbacks.
  .replace("if(direct) (${inject})", `
      const worker="/playback-worker.js";
      const code=assets.get(worker).toString();
      const capped=code.replace("if (automatic && !playing)",
        "if (automatic && (!playing || sequence >= \${end}))");
      if(capped===code) throw Error("missing producer stop");
      assets.set(worker,Buffer.from(capped));
      if(direct) (\${inject})`)
  .replace(" && packet.sequence<${end}", "")
  .replace("assert(callbacks>=end);", "assert.equal(callbacks,end);")
  .replace("s.restoreMs,s.rebuildMs","s.restoreMs,s.rebuildMs,s.restoreLinear");
if(process.env.EARLIER464){
  // Reproduce the other observed ordering. Hold the previous notification
  // until the loss and concurrent view change, then fail both pending draws.
  recovery=recovery.replace("try { await done; } finally {", `
      if(sequence===\${at-1}){
        self.earlier=Promise.withResolvers();
        try { await done; } finally { await self.earlier.promise; }
        throw Error("device lost before retirement");
      }
      try { await done; } finally {`)
    .replace("s.viewDuringLoss=self.changed===true;", "$& self.earlier.resolve();")
    .replace("[at,at+1]", "[at-1,at]");
}
writeFileSync(root+"recovery464.mjs",recovery);
writeFileSync(root+"probes464.mjs",probe);
await import("../../target/445/probes464.mjs");
