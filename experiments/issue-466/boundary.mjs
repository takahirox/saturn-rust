// Appended inside the inherited probe generator. The independently
// scheduled second field may already be reused, or reset may cancel it.
if(test==="boundaries"){
  src=src.replace("p.stats.completed??0,p.stats.reuse??0",
    "p.stats.completed??0,p.stats.reuse??0,p.stats.cancelled??0")
    .replace("assert.deepEqual(r.retired.slice(0,2),[[0,1,0],[1,0,1]]);",`
      assert.deepEqual(r.retired[0],[0,1,0,0]);
      assert.deepEqual(r.retired[1],r.retired[1][3]?[1,0,0,1]:[1,0,1,0]);`);
  if(process.env.LARGE466){
    src=src.replace("const bytes=await readFile(root","let bytes=await readFile(root")
      .replace("      res.end(bytes);",`
        if(file==="video-render-client.js"){
          const {inject}=await import("../../experiments/issue-466/inject.mjs");
          const assets=new Map([["/"+file,bytes]]);
          inject(assets,Number(process.env.LARGE466));
          bytes=assets.get("/"+file);
        }
        res.end(bytes);`);
  }
}
