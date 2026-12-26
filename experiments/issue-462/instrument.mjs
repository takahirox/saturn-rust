// Appended to #460 probe generator.
src=src.replaceAll("research","exp").replaceAll('"guard"','"exp"');
if(test==="differential"){
  src=src.replace("o.v.exact_rows(true);",`
    if(i%11===2) {
      o.frozen??=new o.m.VideoCheckpoint();
      o.frozen.seal(o.v);
      o.frozen.update(o.v);
      const copy=o.frozen.restore();
      equal(copy.video_boundary(),o.v.video_boundary(),label+" header");
      equal(copy.save_state(),o.v.save_state(),label+" snapshot");
      copy.free();
    }
    o.v.exact_rows(true);`);
}
if(test==="recovery"){
  src=src.replace('["stress","mixed","parity","byte"]',JSON.stringify((process.env.CASES??"stress,mixed,parity,wide").split(",")))
    .replace("state.samples=[];","state.samples=[];state.cost=[];")
    .replace("if (packet.sequence>=26",`
        if(packet.stats?.recovered) {
          const s=packet.stats;
          state.cost.push([packet.sequence,s.rotated??0,s.journalCount,s.pooled,s.restoreMs,s.rebuildMs]);
        }
        if (packet.sequence>=26`)
    .replace("return {samples:","return {cost:s.cost,samples:")
    .replace("guest,mode,samples","guest,mode,cost:final.cost,samples")

    .replace('["loss","invalid","context"]',JSON.stringify((process.env.FAILURES??"loss,invalid,context").split(",")));
}
if(test==="recovery"){
  const at=Number(process.env.AT??24);
  // Move both injection and oracle ranges. Read pixels only after the
  // callback. The following 64 fields still have to stay on software.
  src=src.replace("localrecover","local")
    .replace(/\b(23|24|25|26|27)\b/g,m=>Number(m)+at-24)
    .replace("const test=readFileSync", "let test=readFileSync")
    .replace("assert(test.includes", `test=test.replace('for (const [name,data] of assets)',\`
      if(direct){
        let js=assets.get("/display.js").toString().replaceAll("sequence===24","sequence===${at}");
        if(${!!process.env.HELD462}){
          js=js.replace("s.reuse=1;", "if(sequence===${at}) {device.destroy();await device.lost;throw failure;} s.reuse=1;");
        }
        if(${!!process.env.NEAR462}){
          const worker=assets.get("/worker.js").toString().replace("archive.bytes>=limit/2","archive.bytes>=limit*0.9");
          assets.set("/worker.js",Buffer.from(worker));
        }
        assets.set("/display.js",Buffer.from(js));
      }
      for (const [name,data] of assets)\`);
    assert(test.includes`);
}
writeFileSync(root+"probe462.mjs",src);
process.argv.splice(2,1);
await import("./probe462.mjs");
