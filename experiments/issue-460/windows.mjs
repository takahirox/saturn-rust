const base="rowsrotdelta", prior=base+"labearlyindexbatcharenatile";
const testBase=base+"newindexbatcharena";
const combo=testBase+"byteearlyencodefusenativerecover";
const controls=["off","rows64",base,base+"labearly",prior,testBase];
const guests=[...all,"rotate","index","byte"];
try {
  for(const test of args){
    if(test==="one"){ await run(...args.slice(1)); break; }
    if(test==="guardcheck"){
      for(const guest of ["byte","mixed","parity","sparse"])
        for(const filter of ["clean","s-video"])
          await run(test,guest,combo+"guardcheck",0,filter);
    }else if(test==="verify" || test==="overlap"){
      for(const guest of [...guests,"cycle"].filter(selected))
        for(const filter of test==="verify"?["clean","s-video","composite","rgb"]:["clean"])
          await run(test,guest,combo+"check"+(test==="overlap"?"Lag":""),0,filter);
    }else if(test==="audio"){
      for(const guest of ["stress","sparse"])
        await pair(test,guest,["off",combo+"guard"],"s-video");
    }else if(test==="guard"){
      for(const guest of ["mixed","byte","sparse"])
        await pair(test,guest,["off",combo+"guard"],"clean");
    }else if(test==="individual"){
      for(const guest of ["sparse","mixed","byte"].filter(selected))
        await pair(test,guest,[...controls,
          testBase+"byte",testBase+"earlyencode",testBase+"fuse",combo.replace("recover",""),
          combo.replace("batch",""),combo+"defer",combo],"clean");
    }else if(test==="warmed"){
      for(const filter of ["clean","s-video"])
        await pair(test,"sparse",[...controls,testBase+"earlyencode",testBase+"fuse",
          testBase+"defer",combo.replace("recover",""),combo+"defer",combo],filter);
    }else if(["trace","held","delayed","pcm","light"].includes(test)){
      if(test==="light") process.env.TRACE_ONLY460="1";
      if(test!=="pcm") process.env.TRACE456="1";
      if(test==="held") process.env.HELD456="1";
      await pair(test,test==="held"?"prism":"sparse",["off",combo+"observe"+(test==="held"?"Held":test==="delayed"?"Delay":"")],"clean");
      delete process.env.TRACE_ONLY460;
      delete process.env.HELD456;
      delete process.env.TRACE456;
    }else if(["ui","states"].includes(test)){
      await run(test,"sparse",combo);
    }else {
      const sets={sustain:["mixed","stress","sparse"],timed:["stress"],inputs:["sparse"],
        cached1x:["sparse","prism"],profile:["sparse","mixed","byte"]};
      for(const guest of (sets[test]??guests).filter(selected))
        for(const filter of test==="cached1x"?["clean","s-video"]:[test==="clean"?"clean":"s-video"])
          await pair(test,guest,test==="profile"?[combo,combo+"timestamps"]:["off",combo],filter);
    }
  }
} finally { await browser.close(); }
