// SPDX-License-Identifier: MIT
// Extend #460's paired command/scanout oracle with a mid-command CPU bus
// observation, RMW and resume. Preserve its three original negative controls.
import {readFileSync,writeFileSync} from "node:fs";
let code=readFileSync("experiments/issue-460/mirror.mjs","utf8");
function edit(from,to){
  if(!code.includes(from)) throw Error("mirror drift: "+from);
  code=code.replace(from,to);
}
edit("let d=p-c.xy;",`
    let scale=select(1u,2u,i<4u);
    let d=(p-c.xy)/vec2u(scale);
    let after=i==15u && d.y*8+d.x>=25u;
    if (latch.w==1 && after) || (latch.w==2 && !after) {continue;}`);
edit("i?b>=3:b<3","i?b>=3:b<3||b===6");
edit("const split=112",`
        // A distinct negative control omits the interrupting write.
        const omit=mutation==="interrupt";
        const split=112`);
edit("for(let edge=0;edge<2;edge++){",`
        // Stop after dot 24 of the last sprite. At (65,111) the
        // half-blue blend has committed. (66,111) is still opaque red.
        const prefix=device.createCommandEncoder();
        q.writeBuffer(latch,0,Uint32Array.of(0,0,0,1));
        const draw=prefix.beginComputePass();
        draw.setPipeline(raster);
        draw.setBindGroup(0,groups[bank][0]);
        draw.dispatchWorkgroups(20,28);
        draw.end();
        prefix.copyBufferToBuffer(buffer,2*at,read,0,8);
        q.submit([prefix.finish()]);
        const wait=performance.now();
        await read.mapAsync(GPUMapMode.READ,0,8);
        const during=new Uint16Array(read.getMappedRange(0,8).slice(0));
        read.unmap();
        const interrupted=performance.now()-wait;
        if(!mutation && (during[0]!==patch[0] || during[1]!==0xbc0f ||
                         during[2]!==0x801f || during[3]!==0x801f))
          throw Error("wrong in-flight pair "+during);
        // Replace just x=66. Preserve the neighbour of this CPU word.
        during[2]=0x83e0;
        if(!omit) q.writeBuffer(buffer,2*at+4,during.subarray(2));
        for(let edge=0;edge<2;edge++){`);
edit("edge?2:0,0","edge?2:0,2");
edit("for(let i=0;i<64;i+=4) for(let j=0;j<64;j++){",`
        for(let i=0;i<64;i+=4) {
          const scale=i<16?2:1;
          for(let k=0;k<64*scale*scale;k++){
            const dx=k%(8*scale),dy=Math.floor(k/(8*scale));
            const j=Math.floor(dx/scale)+8*Math.floor(dy/scale);
            if(i===60 && j===25) ram[at+2]=0x83e0;`);
edit("list[i]+j%8,y=list[i+1]+(j>>3)","list[i]+dx,y=list[i+1]+dy");
edit("const offset=111",`
        }
        const offset=111`);
edit("if(mutation){",`
        if(full && (actual[offset+2]!==ram[at+2])!==omit && (!mutation || omit))
          throw Error("interrupt failed");
        if(omit && !full) continue;
        if(mutation){`);
edit("field,full,erase,pair,encode:submitted-t","field,full,erase,pair,interrupted,encode:submitted-t-interrupted");
edit("writeBytes:300,submits:2","writeBytes:320,interruptRead:8,submits:3");
edit('"reverse","omitWrite","opaque"', '"reverse","omitWrite","opaque","interrupt"');
writeFileSync("target/mirror462.mjs",code);
await import("../../target/mirror462.mjs");
