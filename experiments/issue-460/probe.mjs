// SPDX-License-Identifier: MIT
// Reuse the same observers and assertions as the rejected #456 ring.

import {readFileSync,writeFileSync} from "node:fs";
const combo="rowsrotdeltanewindexbatcharenabyteearlyencodefusenativerecover";
const test=process.argv[2];
const root="target/445/";
let src=readFileSync("experiments/issue-456/"+test+".mjs","utf8")
  .replaceAll("rowsrotdeltaring",combo)
  .replaceAll("issue-456/run","issue-460/run");
if(test==="shell") src=src.replaceAll(combo,combo+"guard");
if(test==="differential") src=src.replaceAll("next/target","research/target")
  .replace("experiment?.(true,true)","experiment?.(true,true,true);o.v.byte_index?.()")
  .replace('["sparse",true]', '["byte",true],["index",true],["sparse",true]');
if(test==="replay"){
  // Match chunks and check serialized terminal video after both decoders.
  src=src.replace('next/target/409/pkg"', 'lab/target/409/pkg","target/445/research/target/409/pkg"')
    .replace('"mixed","size"', '"mixed","byte","index","size"')
    .replace('"software","449","rotation","delta"', '"software","449","458","460"')
    .replace('Math.min(i,2)', 'i')
    .replace('o.label==="delta",true);', 'true,true,true);v.byte_index?.();')
    .replace('const raw=v.resident_field?.(false);', `const raw=v.arena_field?
        {length:v.arena_field(false)}:v.resident_field?.(false);`);
}
if(test==="boundaries"){
  // Startup can reuse black. Wait for the second slot, even when it
  // depends on the first verification and issues no additional command.
  src=src.replace('assert(a && b);','assert(a && b && a.png===b.png);')
    .replaceAll('"next"','"research"')
    .replaceAll("s.cancelled=1;", "s.queued=slots.filter(Boolean).length;")
    .replace('new BroadcastChannel("ring").postMessage', 'if(sequence===1) new BroadcastChannel("ring").postMessage')
    .replace('else cancelled.resolve(data.occupied);','else second.resolve(data.occupied);')
    .replace('const occupied=await cancelled.promise;', 'const occupied=pending;')
    .replace('["admissions","audio","requests","credits"]','["admissions","audio","credits"]')
    .replace('p.stats.cancelled??0','p.stats.reuse??0')
    .replace('assert.equal(r.occupied,2);','assert.equal(r.occupied,2);assert.deepEqual(r.requests,[]);');
}
if(test==="boundaries" && process.env.FAULT460){
  // Repeat manual save, stepping and restore on the actual software
  // handoff. No diagnostic renderer or pre-fault wait.
  const fault=process.env.FAULT460;
  if(!["loss","invalid","context"].includes(fault)) throw Error("fault");
  src=src.replaceAll("research","guard").replaceAll(combo,combo+fault)
    .replace('ring?"#direct":"#screen"', '"#screen"')
    .replace("assert.equal(result.direct,ring);",`
      assert.equal(result.direct,false);
      if(ring && phase==="save")
        assert(await page.evaluate(()=>received.some(p=>p[3]) && received.some(p=>p[6])));
    `)
    .replace("p.stats?.reuse??0]", "p.stats?.reuse??0,p.stats?.recovered??0]")
    .replace("if(ring) assert(result.updated>0 && !result.reuse);","")
    .replace("self.samples.push(p.pcm.slice());",`
      self.samples.push(p.pcm.slice());
      if(p.sequence===25)
        return new Promise(resolve=>setTimeout(resolve,24)).then(()=>audio(p));
    `)
    .replace("pcm:await hash(pcm)", "backup:await hash(await m.export_backup_ram()),pcm:await hash(pcm)")
    .replace('["sparse","parity"]','["byte","parity"]')
    .replace('JSON.stringify({guest,matched:', 'JSON.stringify({fault:process.env.FAULT460,guest,matched:');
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
  writeFileSync(root+"server460.mjs",server);
  src=readFileSync("experiments/issue-449/controls.mjs","utf8")
    .replace("experiments/issue-445/controls.mjs",root+"server460.mjs")
    .replace('"stoploss","stopinvalid","stopcontext",','')
    .replaceAll("candidate","research").replaceAll("rows64",combo)
    .replaceAll("../../target/445/","./");
}
if(test==="recovery"){

  // Device destruction can also invalidate 23 if that fence is still
  // outstanding. Observe every recovered callback and require 24.
  src=src.replaceAll("/next/scripts/","/research/scripts/")
    .replace("recoverrecover","recover")
    .replace("packet.sequence>=24 &&", "!packet.direct && packet.sequence>=23 &&")
    .replace("samples.map(s=>s[0])","samples.filter(s=>s[0]>=24).map(s=>s[0])")
    .replaceAll("baseline[i]", "baseline[s[0]-23]")
    .replace("assert(match.every(Boolean));",`
      assert(match.every(Boolean));
      assert(failures.length<=2);
      for(const [seq] of failures) assert(samples.some(s=>s[0]===seq));
    `)
    .replace('["stress","mixed","parity"]','["stress","mixed","parity","byte"]')
    .replace('[seq,depth]),[[24,2],[25,1]]','seq).filter(seq=>seq===24),[24]');
}
writeFileSync(root+"probe460.mjs",src);
process.argv.splice(2,1);
await import("../../target/445/probe460.mjs");
