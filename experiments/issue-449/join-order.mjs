// Run the #445 cancellation probe with the local join and reversed arrival.
// The packet must remain private until the delayed audio is accepted.
import {readFileSync,writeFileSync} from "node:fs";
let test=readFileSync("experiments/issue-445/order.mjs","utf8");
test=test.slice(0,test.indexOf("import { PlaybackClient"))+test.slice(test.indexOf("const browser="));
test=test.replaceAll("445/refined","445/owner")
  .replace('self.directTest="page"', 'self.directTest="pagejoin"')
  .replace('const client=new PlaybackClient({directPresentation:true,',`
    const audioGate=Promise.withResolvers(), arrived=Promise.withResolvers();
    const client=new PlaybackClient({directPresentation:true,
      onAudio:p=>p.sequence===1?audioGate.promise:undefined,`)
  .replaceAll(/    await admissions\[\d\].promise;\n/g,"")
  .replace('      deliver(event);','      deliver(event); if(delivering===1) arrived.resolve();')
  .replace('    await held.promise;',`
    await arrived.promise;
    if(submissions.length!==1 || credits.length!==1) throw Error("submitted before admission");
    audioGate.resolve();
    await held.promise;`)
  .replace('admitted:[[0,0],[1,0],[2,0],[3,1]]','admitted:[]');
if(!test.includes("admitted:[]")||!test.includes("audioGate.promise")) throw Error("Unexpected order source");
writeFileSync("target/445/join-order.mjs",test);
await import("../../target/445/join-order.mjs");
