// SPDX-License-Identifier: MIT
// Reuse the same observers and assertions as the rejected #456 ring.
import {interlock} from "./fault.mjs";
import {readFileSync,writeFileSync} from "node:fs";
const combo="rowsrotdeltalabearlyindexbatcharenatile";
const test=process.argv[2];
const root="target/445/";
let src=readFileSync("experiments/issue-456/"+test+".mjs","utf8")
  .replaceAll("rowsrotdeltaring",combo)
  .replaceAll("issue-456/run","issue-458/run");
if(test==="differential") src=src.replaceAll("next/target","lab/target")
  .replace("experiment?.(true,true)","experiment?.(true,true,true)")
  .replace('["sparse",true]', '["index",true],["sparse",true]');
if(test==="replay"){
  src=src.replace('next/target/409/pkg"', 'next/target/409/pkg","target/445/lab/target/409/pkg"')
    .replace('"mixed","size"', '"mixed","index","size"')
    .replace('"rotation","delta"', '"rotation","delta","index","arena"')
    .replace('Math.min(i,2)', 'i<4?Math.min(i,2):3')
    .replace('o.label==="delta",true', 'o.label!=="rotation",true,["index","arena"].includes(o.label)')
    .replace('const raw=v.resident_field?.(false);', `const raw=o.label==="arena"?
        {length:v.arena_field(false)}:v.resident_field?.(false);`);
}
if(test==="boundaries"){
  // Startup can reuse black. Wait for the second slot, even when it
  // depends on the first verification and issues no additional command.
  src=src.replaceAll('"next"','"lab"')
    .replaceAll("s.cancelled=1;", "s.queued=slots.filter(Boolean).length;")
    .replace('new BroadcastChannel("ring").postMessage', 'if(sequence===1) new BroadcastChannel("ring").postMessage')
    .replace('else cancelled.resolve(data.occupied);','else second.resolve(data.occupied);')
    .replace('const occupied=await cancelled.promise;', 'const occupied=pending;')
    .replace('["admissions","audio","requests","credits"]','["admissions","audio","credits"]')
    .replace('p.stats.cancelled??0','p.stats.reuse??0')
    .replace('assert.equal(r.occupied,2);','assert.equal(r.occupied,2);assert.deepEqual(r.requests,[]);');
}
if(test==="controls"){
  // Keep the UI and disconnect probes on the candidate too. The injection
  // below only changes the name used for the deliberate postMessage fault.
  const server=readFileSync("experiments/issue-445/controls.mjs","utf8")
    .replace("JSON.stringify(mode)",`JSON.stringify(mode.startsWith("rows")?mode:"${combo}"+mode)`)
    .replace("const bytes=await readFile(file);",`
      let bytes=await readFile(file);
      if(path==="worker.js" && mode==="stopport"){
        bytes=Buffer.from(bytes.toString().replace('mode==="stopport"', 'mode.endsWith("stopport")'));
      }`);
  writeFileSync(root+"server458.mjs",server);
  src=readFileSync("experiments/issue-449/controls.mjs","utf8")
    .replace("experiments/issue-445/controls.mjs",root+"server458.mjs")
    .replaceAll("candidate","lab").replaceAll("rows64",combo)
    .replaceAll("../../target/445/","./");
}
if(test==="recovery"){
  globalThis.interlock=interlock;
  src=src.replaceAll("/next/scripts/","/lab/scripts/")
    .replace('proof.mjs",test)', 'proof.mjs",globalThis.interlock(test))')
    .replace('[seq,depth]),[[24,2],[25,1]]','[seq,seq===24?[1,2].includes(depth):depth===2]),[[24,true],[25,true]]');
}
writeFileSync(root+"probe458.mjs",src);
process.argv.splice(2,1);
await import("../../target/445/probe458.mjs");
