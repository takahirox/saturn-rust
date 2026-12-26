const old="rowsrotdeltanewindexbatcharenabyteearlyencodefusenativerecover";
const fixed=old+"exppagesleancolor";
const single=old+"stagepagesleancolorsolo";
const split=single.replace("encode","");
const phase=split+"phase";
const privateOnly=split.replace("stage","flow");
const combo=privateOnly+"deadlinedefer";
const guests=[...all,"rotate","index","byte","wide","deep"].filter(selected);
try {
  for (const test of args) {
    if (test==="one") { await run(...args.slice(1)); break; }
    if (test==="loaded") {
      process.env.LOAD466="1";
      for (const probe of ["inputs","stream","screens","bare"]) {
        process.env.TRACE456=["inputs","screens"].includes(probe)?"1":"";
        process.env.TRACE_ONLY460=["screens","bare"].includes(probe)?"1":"";
        for (const guest of ["mixed","stress"].filter(selected))
          await pair(probe,guest,["off",combo+"observe"],"clean");
      }
      delete process.env.LOAD466;
      delete process.env.TRACE456;
      delete process.env.TRACE_ONLY460;
    } else if (test==="largecheck") {
      for (const filter of ["clean","s-video","composite","rgb"])
        for (const mode of [combo,combo+"allstream"])
          await run(test,"parity",mode+"check",mode===combo?0:1,filter);
    } else if(test==="inputs"){
      process.env.TRACE456="1";
      await pair(test,"sparse",["off",combo+"observe"],"clean");
    } else if (test==="intro") {
      for (const filter of ["clean","s-video"])
        await pair(test,"prism",["off",combo],filter);
    } else if (test==="readback") {
      for(const guest of ["mixed","sparse","deep","prism","parity","size","cycle"])
        for(const filter of ["clean","s-video"])
          await run(test,guest,combo+"check",0,filter);
    } else if (test==="queues") {
      for(const guest of ["mixed","sparse","deep","prism"])
        await pair(test,guest,["off",phase,phase+"bank",privateOnly,privateOnly+"defer",combo],"clean");
    } else if (["verify","overlap"].includes(test)) {
      for (const guest of [...guests,"cycle"])
        for (const filter of test==="verify"?["clean","s-video","composite","rgb"]:["clean"])
          await run(test,guest,combo+"check"+(test==="overlap"?"Lag":""),0,filter);
    } else if (["isolated","pal","delayed","held","stream","screens","bare","pcm","light"].includes(test)) {
      if (["screens","light","bare"].includes(test)) process.env.TRACE_ONLY460="1";
      if (!["stream","pcm","bare"].includes(test)) process.env.TRACE456="1";
      if (test==="pal") process.env.PAL456="1";
      if (test==="held") process.env.HELD456="1";
      const suffix="observe"+(test==="held"?"Held":test==="delayed"?"Delay":"");
      const arms=test==="delayed"?[phase,phase+"bank",combo]:[phase,combo];
      await pair(test,test==="held"?"prism":"sparse",["off",...arms.map(m=>m+suffix)],"clean");
    } else if (["states","ui"].includes(test)) {
      await run(test,"sparse",combo);
    } else {
      const workloads={
        phone:["sparse","mixed"],large:["parity"],prior:["sparse","mixed"],warm:["sparse","prism"],timed:["stress"],inputs:["sparse"],
        ablate:["sparse","mixed"],profile:["sparse","mixed","deep"],audio:["stress","mixed"],
        sustain:["mixed","stress","sparse"],capacity:["mixed","sparse","wide","deep"],
        split:["sparse","mixed","deep"],throughput:["sparse","mixed"],
      };
      const arms={
        prior:["off","rows64","rowsrotdelta","rowsrotdeltalabearlyindexbatcharenatile",old+"guard",fixed,fixed+"local",combo],
        ablate:["off",fixed,single,single+"pair",phase,privateOnly,privateOnly+"defer",combo],
        split:["off",fixed,single,combo],
        profile:[combo,combo+"probe",combo+"timestamps"],
        large:["off",combo,combo+"allstream"],throughput:[single,single+"pair",phase,combo],
        capacity:["off",fixed,fixed+"local",combo],
      };
      for(const guest of (workloads[test]??guests).filter(selected))
        for(const filter of ["warm","phone"].includes(test)?["clean","s-video"]:[["repeatA","repeatB","prior","ablate","clean","throughput"].includes(test)?"clean":"s-video"])
          await pair(test,guest,arms[test]??["off",combo],filter);
    }
  }
} finally {await browser.close()}
