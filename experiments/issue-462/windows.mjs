const old="rowsrotdeltanewindexbatcharenabyteearlyencodefusenativerecover";
const full=old+"exp", pages=full+"pages", lean=pages+"lean", color=lean+"color";
const combo=color+"local";
const guests=[...all,"rotate","index","byte","wide"].filter(selected);
try {
  for(const test of args){
    if(test==="one"){await run(...args.slice(1)); break}
    if(test==="verify" || test==="overlap"){
      for(const guest of [...guests,"cycle"])
        for(const filter of test==="verify"?["clean","s-video","composite","rgb"]:["clean"])
          await run(test,guest,combo+"check"+(test==="overlap"?"Lag":""),0,filter);
    }else if(["isolated","trace","pcm","light","held","delayed","pal","stream","screens","bare"].includes(test)){
      if(["screens","light","bare"].includes(test)) process.env.TRACE_ONLY460="1";
      if(!["stream","pcm","bare"].includes(test)) process.env.TRACE456="1";
      if(test==="pal") process.env.PAL456="1";
      if(test==="held") process.env.HELD456="1";
      const suffix="observe"+(test==="held"?"Held":test==="delayed"?"Delay":"");
      await pair(test,test==="held"?"prism":"sparse",["off",color+suffix,combo+suffix],"clean");
    }else if(["states","ui"].includes(test)){
      await run(test,"sparse",combo);
    }else{
      const workloads={solo:["sparse"],cost:["sparse"],timed:["stress"],inputs:["sparse"],warm:["sparse","prism"],
        prior:["sparse","mixed"],ablate:["sparse","mixed","wide"],sustain:["mixed","stress","sparse"],
        profile:["sparse","mixed","wide"],split:["mixed","sparse"],slow:["sparse","mixed"],
        audio:["stress","sparse"],throughput:["mixed","wide","sparse"],capacity:["sparse","mixed","stress","wide","byte"]};
      for(const guest of (workloads[test]??guests).filter(selected)){
        const arms={
          solo:["off",old+"guard",color,combo],
          cost:["off",pages,lean],
          prior:["off","rows64","rowsrotdelta","rowsrotdeltalabearlyindexbatcharenatile",old+"guard",combo],
          ablate:["off",full.replace("recover",""),full,pages,lean,color,combo],
          split:[combo,combo.replace("encode","")],
          throughput:["off",color,combo],
          profile:[combo,combo+"timestamps"],
          warm:["off",old+"guard",pages,combo],
        };
        for(const filter of ["cost","warm"].includes(test)?["clean","s-video"]:
              [["solo","prior","ablate","clean"].includes(test)?"clean":"s-video"])
          await pair(test,guest,arms[test]??["off",combo],filter);
      }
    }
  }
} finally {await browser.close()}
