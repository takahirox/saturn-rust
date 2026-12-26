const combined="rowsrotdeltaring";
try{
  if(args[0]==="one") await run(...args.slice(1));
  else for(const test of args){
    if(test==="overlap"){
      for(const guest of ["mixed","parity","sparse","prism"].filter(selected))
        for(const filter of ["clean","s-video","composite","rgb"])
          await run(test,guest,combined+"checkLag",0,filter);
    } else if(test==="verify"){
      for(const guest of [...all,"cycle","rotate"].filter(selected))
        for(const filter of ["clean","s-video","composite","rgb"])
          await run(test,guest,combined+"check",0,filter);
    } else if(test==="prefix"){
      for(const guest of ["mixed","size","parity","rotate","stress","sparse"])
        await run("verify",guest,"rowsrotdeltacheck64",0,"clean");
    } else if(test==="journal"){
      await pair(test,"mixed",[combined,combined+"recover"],"s-video");
    } else if(test==="bare"){
      await pair(test,"sparse",["off","rows64",combined],"clean");
    } else if(test==="gpu"){
      for(const guest of ["mixed","sparse","lab","parity","stress","rotate"])
        await run(test,guest,"timestampsrotdelta");
    } else if(test==="ui"||test==="states"){
      await run(test,"sparse",combined);
    } else if(test==="fault"){
      for(const mode of ["missing","nocanvas","loss","invalid"]) await run(test,"stress",mode);
    } else if(test==="recover"){
      for(const reason of ["loss","invalid","context"]) await run(test,"stress",combined+"recover"+reason);
    } else if(["markers","delayed","pal","held","trace"].includes(test)){
      if(test!=="markers") process.env.TRACE456="1";
      if(test==="held") process.env.HELD456="1";
      if(test==="pal") process.env.PAL456="1";
      const guest=test==="held"?"prism":"sparse";
      await pair(test,guest,["off",...(test==="held"?[]:["observe64"]),combined+"observe"+(test==="delayed"?"Delay":test==="held"?"Held":"")],"clean");
      delete process.env.PAL456;
      delete process.env.TRACE456; delete process.env.HELD456;
    } else {
      const guests={inputs:["sparse"],timed:["stress"],slow:["mixed","sparse"],cached1x:["prism"],
        sustain:["stress","mixed"],control:["sparse","mixed","stress","lab"],}[test]??[...all,"rotate"];
      for(const guest of guests.filter(selected)){
        const arms=test==="control"?["off","rows64","rowsring","rowsdelta64","rowsrot64",combined,"rowsrotdelta64"]:
          test==="capacity"?["off","rows64","rowsrotdelta64",combined]:
          ["off","rows64",combined];
        await pair(test,guest,arms,test==="clean"?"clean":"s-video");
      }
    }
  }
} finally {await browser.close()}
