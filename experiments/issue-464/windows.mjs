const old="rowsrotdeltanewindexbatcharenabyteearlyencodefusenativerecover";
const fixed=old+"exppagesleancolor";
const single=old+"stagepagesleancolorsolo";
const split=single.replace("encode","");
const combo=split+"phase";
const guests=[...all,"rotate","index","byte","wide","deep"].filter(selected);
try {
  for (const test of args) {
    if (test==="one") { await run(...args.slice(1)); break; }
    if (test==="intro") {
      for (const filter of ["clean","s-video"])
        await pair(test,"prism",["off",combo],filter);
    } else if (test==="banks") {
      for(const guest of ["mixed","sparse","deep","prism","parity","size","cycle"])
        for(const filter of ["clean","s-video"])
          await run(test,guest,combo+"bankcheck",0,filter);
    } else if (test==="queues") {
      for(const guest of ["mixed","sparse","deep","prism"])
        await pair(test,guest,["off",combo,combo+"bank"],"clean");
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
      const arms=process.env.BANK464?[combo,combo+"bank"]:test==="isolated"?[fixed,fixed+"local",split,split+"raf",combo]:[split,combo];
      await pair(test,test==="held"?"prism":"sparse",["off",...arms.map(m=>m+suffix)],"clean");
    } else if (["states","ui"].includes(test)) {
      await run(test,"sparse",combo);
    } else {
      const workloads={
        prior:["sparse","mixed"],warm:["sparse","prism"],timed:["stress"],inputs:["sparse"],
        ablate:["sparse","mixed"],profile:["sparse","mixed","deep"],audio:["stress","mixed"],
        sustain:["mixed","stress","sparse"],capacity:["mixed","sparse","wide","deep"],
        split:["sparse","mixed","deep"],throughput:["sparse","mixed"],
      };
      const arms={
        prior:["off","rows64","rowsrotdelta","rowsrotdeltalabearlyindexbatcharenatile",old+"guard",fixed,fixed+"local",combo],
        ablate:["off",fixed,single.replace("solo",""),single,single+"clone",single+"pair",split,split+"raf",combo],
        split:["off",fixed,single,combo],
        profile:[combo,combo+"probe",combo+"timestamps"],
        throughput:[single,single+"pair",split,combo],
        capacity:["off",fixed,fixed+"local",combo],
      };
      for(const guest of (workloads[test]??guests).filter(selected))
        for(const filter of test==="warm"?["clean","s-video"]:[["prior","ablate","clean","throughput"].includes(test)?"clean":"s-video"])
          await pair(test,guest,arms[test]??["off",combo],filter);
    }
  }
} finally {await browser.close()}
