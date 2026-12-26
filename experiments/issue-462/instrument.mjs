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
  // Use a dedicated full-window oracle in place of #456's four callbacks.
  const {runRecovery}=await import("../../experiments/issue-462/recovery.mjs");
  await runRecovery(combo);
} else {
  writeFileSync(root+"probe462.mjs",src);
  process.argv.splice(2,1);
  await import("./probe462.mjs");
}
