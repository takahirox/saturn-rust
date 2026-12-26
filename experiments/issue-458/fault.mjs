// Test-only delivery interlock. Hold the outcome of the real failure until
// another generation needs that device. No simulated success or extra credit.
export function interlock(script) {
  const hook=`
  const path="/worker.js";
  const worker=assets.get(path).toString()
    // Isolate this pair. Destruction while 23 is outstanding could
    // legitimately fail that earlier field as well.
    .replace("const s=Object.assign(stats,meta);","if(id.sequence===24) await retirement; const s=Object.assign(stats,meta);")
    .replace("const slots=", "const second=Promise.withResolvers(), fault=Promise.withResolvers(); const slots=")
    .replace("const draw=display.frame(packet,view);", ${JSON.stringify(`
      if(id.sequence===25){
        second.resolve();
        throw await fault.promise;
      }
      const draw=display.frame(packet,view);`)})
    .replace("if(checkpoint){\\n            // The live", ${JSON.stringify(`
          if(id.sequence===24){
            await second.promise;
            fault.resolve(error);
          }
          if(checkpoint){
            // The live`)});
  assert(worker.includes("fault.resolve(error)") && worker.includes("second.resolve()"));
  assets.set(path,Buffer.from(worker));
`;
  const probe=process.env.UNISOLATED458?
    hook.replace("if(id.sequence===24) await retirement; ",""):hook;
  return script.replace('} else if (values.resident !== "off") {',probe+'} else if (values.resident !== "off") {');
}
