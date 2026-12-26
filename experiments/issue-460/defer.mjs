// Optional ablation. End each validation scope right away. One posted
// task takes a queue completion token covering all requests so far.
// Later submissions cannot reuse a token taken before their submit.
import {readFileSync,writeFileSync} from "node:fs";
import assert from "node:assert/strict";

const root="target/445/research/";
const original=readFileSync(root+"web/display.js","utf8");
const deferred=original.replace("  function fence(s)",`
  const channel=new MessageChannel();
  let ticket;
  channel.port1.onmessage=()=>{
    const batch=ticket;
    ticket=null;
    batch.resolve(queue.onSubmittedWorkDone());
  };
  function completion(s){
    if(!ticket){
      ticket=Promise.withResolvers();
      channel.port2.postMessage(0);
      s.token=1;
    }else s.token=0;
    return ticket.promise;
  }
  function fence(s)`).replace("const done=queue.onSubmittedWorkDone()", "const done=completion(s)");
assert(deferred.includes("const done=completion(s)"));
writeFileSync(root+"web/deferred.js",deferred);
const bench=readFileSync(root+"scripts/benchmark-player.mjs","utf8").replace(
  'for (const [name,data] of assets)',`
  if(values.resident.includes("defer"))
    assets.set("/display.js",await readFile(web+"/deferred.js"));
  for (const [name,data] of assets)`).replace('["byteRows","shared"', '["token","byteRows","shared"');
writeFileSync(root+"scripts/ablate.mjs",bench);
