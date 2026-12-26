// SPDX-License-Identifier: MIT
// Extend the #464 fault points to transitions across real large packets.
// Count only packets that passed both retention and live renderer replay.
import {readFileSync,writeFileSync} from "node:fs";
const original=readFileSync("experiments/issue-464/regressions.mjs","utf8");
const code=original.replaceAll("stage","flow").replace("solophase","solodeadlinedefer")
  .replace('[["flow","view"],["bank","view"],','[["flow","view"],')
  .replace('events.push(data);','events.push(data); if(typeof data==="number") return;')
  .replace('body=instrument(file,body.toString(),test);',`
          body=instrument(file,body.toString(),test);
          if(file==="video-render-client.js"){
            const {inject}=await import("../../experiments/issue-466/inject.mjs");
            const assets=new Map([["/"+file,body]]);
            inject(assets,first);
            body=assets.get("/"+file).toString();
          }
          if(file==="video-worker.js") body=body.replace("renderer.replay(data.bytes);",
            "renderer.replay(data.bytes); if(data.bytes.length>=8388608) self.postMessage(data.bytes.length);");`)
  .replace("for(const [tree,test]", "for(const first of [21,22,23,24]) for(const [tree,test]")
  .replace('console.log(JSON.stringify({browser:',`
      const lengths=r.events.filter(x=>typeof x==="number");
      const expected=[8388608,8388609,16777216].slice(0,(test==="play"?26:24)-first);
      assert.deepEqual(lengths,expected);
      r.events=r.events.filter(x=>typeof x!=="number");
      console.log(JSON.stringify({first,lengths,browser:`);
writeFileSync("target/445/ports466.mjs",code);
await import("../../target/445/ports466.mjs");
