import * as A from "./a/pkg/saturn_rust.js";
import * as B from "./pkg/saturn_rust.js";
import {connect} from "./owner.js";

self.onmessage=async({data:fault})=>{
  try{
    await Promise.all([A.default(),B.default()]);
    const word=["delayWord","oldWord","wrong"].includes(fault);
    await connect(fault, fault==="wrong"?5:word?2:3);
    const rows=[];
    for(const name of word?["dependent"]:fault?["cpu-dual"]:["stable","stride","alternate","random","dependent","cache","interrupt-entry","dmac-bus","cpu-dual","jit-dual","mixed-dual","cpu-single","reads","producer","consumer","writers","dual-poll","shared-poll","slave-raster","sh7604","dual-sh2"]){
      const rom=new Uint8Array(await (await fetch("/"+name)).arrayBuffer());
      for (const lean of fault?[true]:[true,false]){
        const before=report412().counters;
        let machines=[new A.Emulator(),new B.Emulator()];
        const reset=m=>{m.reset_bios(rom);m.set_fast_mode(true);m.set_lean_cpu(lean)};
        machines.forEach(reset);
        for(let i=0;i<4;i++){
          if(i===2)for(const m of machines){m.set_fast_mode(false);m.step();m.set_fast_mode(true)}
          if(i===3)machines.forEach(reset);
          machines.forEach(m=>m.advance_frame());
          for (const [method,args] of [["audio_samples",[8192]],["framebuffer",[]],["save_state",[]]]){
            const [x,y]=machines.map(m=>m[method](...args));
            if (x.length!==y.length) throw Error(method+" length");
            for(let j=0;j<x.length;j++)if(x[j]!==y[j])throw Error([name,lean,i,method,j,x[j],y[j]].join(" "));
            if(i===0 && method==="save_state")machines=machines.map((m,k)=>{const n=m.prepare_state(k?y:x);m.free();return n});
          }
        }
        const {errors,counters:c}=report412();
        rows.push({name,lean,errors,commits:c[3]-before[3],rollbacks:c[4]-before[4],instructions:c[22]-before[22],stats:c.map((v,i)=>v-before[i])});
        machines.forEach(m=>m.free());
      }
    }
    postMessage(rows);
  } catch(e){postMessage({error:String(e)+" "+e.stack})}
};
