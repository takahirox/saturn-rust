
const base="rowsrotdelta", lab=base+"lab", combo=lab+"earlyindexbatcharenatile";
try{
  for(const test of args){
    if(test==="one"){await run(...args.slice(1));break}
    if(test==="individual"){
      for(const guest of ["mixed","sparse","index"].filter(selected))
        await pair(test,guest,["off",base,lab,lab+"early",lab+"index",lab+"batch",lab+"arena",lab+"tile",combo],"s-video");
    }else if(test==="profile"){
      for(const guest of ["mixed","sparse","index","rotate"].filter(selected))
        await pair(test,guest,[combo,combo+"timestamps"],"clean");
    }else if(test==="warm"){
      for(const guest of ["sparse","prism"])
        await pair("cached1x",guest,["off",combo],"clean");
    }else if(test==="verify" || test==="overlap"){
      for(const guest of [...all,"rotate","index","cycle"].filter(selected))
        for(const filter of (test==="verify"?["clean","s-video","composite","rgb"]:["clean"]))
          await run(test,guest,combo+"check"+(test==="overlap"?"Lag":""),0,filter);
    }else if(test==="ablate"){
      for(const guest of ["mixed","sparse","index","stress","rotate"].filter(selected))
        await pair(test,guest,["off","rows64",base,lab+"early",lab+"index",lab+"batch",lab+"arena",lab+"tile",combo],"clean");
    }else if(test==="gpu"){
      for(const guest of ["mixed","sparse","index","stress","rotate"].filter(selected))
        await pair(test,guest,[base+"timestamps",combo+"timestamps"],"s-video");
    }else if(["ui","states"].includes(test)){
      await run(test,"sparse",combo);
    }else if(["trace","held","delayed","pcm"].includes(test)){
      process.env.TRACE456="1";
      const held=test==="held";
      if(held) process.env.HELD456="1";
      await pair(test,held?"prism":"sparse",["off",combo+"observe"+(held?"Held":test==="delayed"?"Delay":"")],"clean");
      delete process.env.HELD456;
      delete process.env.TRACE456;
    }else{
      const list={control:["mixed","sparse"],sustain:["mixed","stress"],cached1x:["prism"],inputs:["sparse"],timed:["stress"],slow:["mixed"]};
      for(const guest of (list[test]??[...all,"rotate","index"]).filter(selected))
        await pair(test,guest,test==="control"?["off","rows64",base+"ring",base+"64",lab+"early",combo]:["off",combo],test==="clean"?"clean":"s-video");
    }
  }
}finally{await browser.close()}
