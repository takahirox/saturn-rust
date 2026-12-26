// Included by run.mjs in the inherited driver.
const old="rowsrotdeltanewindexbatcharenabyteearlyencodefusenativerecover";
const fixed=old+"exppagesleancolor";
const single=old+"stagepagesleancolorsolo";
const phase=single.replace("encode","")+"phase";
const flow=phase.replace("stage","flow").replace("phase","");
const control=flow+"deadlinedefer";
const next=flow.replace("flow","flow468");
const sealed=next+"seal";
const combo=sealed+"singlereserve";
const guests=[...all,"rotate","index","byte","wide","deep"].filter(selected);
try {
  for(const test of args){
    if(test==="one"){await run(...args.slice(1));break}
    if(test==="verify" || test==="overlap"){
      for(const guest of [...guests,"cycle"])
        for(const filter of test==="verify"?["clean","s-video","composite","rgb"]:["clean"])
          await run(test,guest,combo+"check"+(test==="overlap"?"Lag":""),0,filter);
    } else if(test==="geometry" || test==="shift"){
      process.env.LOAD466="1";
      process.env.TRACE456="1";
      await pair(test,"mixed",["off",combo+"observe",combo+"tallobserve"],"clean");
    } else if(test==="tallcheck"){
      for(const guest of ["mixed","parity","size","sparse"])
        await run(test,guest,combo+"tallcheck",0,"clean");
    } else if(test==="largecheck"){
      for(const filter of ["clean","s-video","composite","rgb"])
        await run(test,"parity",combo+"check",0,filter);
    } else if(test==="unpaced"){
      for(const guest of ["mixed","sparse","deep","rotate"])
        await pair(test,guest,["off",sealed,sealed+"single",combo],"s-video");
    } else if(test==="breakdown"){
      await pair(test,"parity",[control,next+"deadlinedefer",combo],"s-video");
    } else if(test==="large"){
      await pair(test,"parity",["off",control,control+"allstream",next+"deadlinedefer",sealed,combo],"s-video");
    } else if(test==="states" || test==="ui"){
      await run(test,"sparse",combo);
    } else if(test==="loaded"){
      process.env.LOAD466="1";
      for(const probe of ["inputs","stream","screens","bare"]){
        process.env.TRACE456=["inputs","screens"].includes(probe)?"1":"";
        process.env.TRACE_ONLY460=["screens","bare"].includes(probe)?"1":"";
        for(const guest of ["sparse","mixed","stress"].filter(selected))
          await pair(probe,guest,["off",combo+"observe"],"clean");
      }
    } else if(["isolated","held","pal","delayed","pcm","gpudelay"].includes(test)){
      process.env.TRACE456=test==="pcm"?"":"1";
      process.env.HELD456=test==="held"?"1":"";
      process.env.PAL456=test==="pal"?"1":"";
      const suffix="observe"+(test==="held"?"Held":["gpudelay","delayed"].includes(test)?"Delay":"");
      const modes=test==="delayed"?[phase,phase+"bank",control,sealed+"single",combo]:[control,combo];
      await pair(test,test==="held"?"prism":"sparse",["off",...modes.map(m=>m+suffix)],"clean");
    } else {
      const sets={warm:["sparse","prism"],repeatA:["sparse"],repeatB:["sparse"],intro:["prism"],
        ablate:["sparse","mixed"],profile:["sparse","mixed"],sustain:["mixed","stress","sparse"],
        timed:["stress"],capacity:["mixed","sparse","wide","deep"],audio:["mixed","stress"]};
      const modes={
        ablate:["off",fixed,single,phase,phase+"bank",flow,flow+"defer",control,sealed,
          sealed+"reserve",sealed+"single",combo],
        profile:[sealed+"reserveprobe",combo,combo+"timestamps"],
        capacity:["off",fixed,control,combo]};
      for(const guest of (sets[test]??guests).filter(selected))
        for(const filter of ["warm","intro"].includes(test)?["clean","s-video"]:
          [["ablate","clean","profile","repeatA","repeatB"].includes(test)?"clean":"s-video"])
          await pair(test,guest,modes[test]??["off",combo],filter);
    }
  }
} finally {await browser.close()}
