// SPDX-License-Identifier: MIT
// Isolated dependency and readback test. The player never calls this kernel.
// Normal sprites, RGB555, end codes disabled. One invocation owns both
// pixels of a packed word and executes all commands at those pixels in order.
import {chromium} from "playwright";
const browser=await chromium.launch({channel:"chrome",args:["--enable-gpu"]});
try {
  const page=await browser.newPage();
  await page.route("http://localhost/**",route=>route.fulfill({body:"<!doctype html>"}));
  await page.goto("http://localhost/");
  const result=await page.evaluate(async()=>{
    const adapter=await navigator.gpu.requestAdapter();
    if(!adapter || adapter.info.isFallbackAdapter) throw Error("hardware required");
    const device=await adapter.requestDevice();
    const q=device.queue;
    device.pushErrorScope("validation");
    const make=size=>device.createBuffer({size,usage:GPUBufferUsage.STORAGE|
      GPUBufferUsage.COPY_DST|GPUBufferUsage.COPY_SRC});
    const planes=[make(262144),make(262144)];
    const texture=make(256), vram=make(524288), cram=make(4096);
    const commands=make(16*16), screen=make(320*224*4), latch=make(16);
    const read=device.createBuffer({size:screen.size,usage:GPUBufferUsage.COPY_DST|GPUBufferUsage.MAP_READ});
    const wgsl=`
@group(0) @binding(0) var<storage,read_write> fb:array<u32>;
@group(0) @binding(1) var<storage,read> texture:array<u32>;
@group(0) @binding(2) var<storage,read> cmd:array<vec4u>;
@group(0) @binding(3) var<storage,read> vram:array<u32>;
@group(0) @binding(4) var<storage,read> cram:array<u32>;
@group(0) @binding(5) var<storage,read_write> output:array<u32>;
@group(0) @binding(6) var<storage,read> latch:vec4u;

fn sprite(p:vec2u,initial:u32)->u32 {
  var color=initial;
  for(var i=0u;i<16;i++){
    let c=cmd[i];
    let d=p-c.xy;
    if any(d>=vec2u(8)) || ((c.z & 256)!=0 && ((p.x^p.y)&1)!=0) { continue; }
    let index=c.w+d.x+d.y*8;
    let dot=(texture[index/2]>>(16*(index&1)))&65535;
    if dot<32768 {continue;}
    if (c.z&7)==3 && color>=32768 {
      let shifts=vec3u(0,5,10);
      let sum=((vec3u(color)>>shifts)&vec3u(31))+((vec3u(dot)>>shifts)&vec3u(31));
      let rgb=sum>>vec3u(1);
      color=32768|(rgb.z<<10)|(rgb.y<<5)|rgb.x;
    } else {color=dot;}
  }
  return color;
}
@compute @workgroup_size(8,8)
fn raster(@builtin(global_invocation_id) p:vec3u){
  let a=p.y*256+p.x;
  let old=fb[a];
  let xy=vec2u(2*p.x,p.y);
  fb[a]=sprite(xy,old&65535)|(sprite(xy+vec2u(1,0),old>>16)<<16);
}
@compute @workgroup_size(8,8)
fn scan(@builtin(global_invocation_id) p:vec3u){
  let offset=p.y*320+p.x;
  if offset<latch.x || offset>=latch.y {return;}
  let src=p.y*512+((p.x+latch.z)&511);
  let i=(vram[src/4]>>(8*(src&3)))&255;
  let bg=(cram[i/2]>>(16*(i&1)))&65535;
  let sp=(fb[p.y*256+p.x/2]>>(16*(p.x&1)))&65535;
  output[offset]=select(bg,sp,sp>=32768);
}`;
    const module=device.createShaderModule({code:wgsl});
    const pipeline=entryPoint=>device.createComputePipelineAsync({layout:"auto",compute:{module,entryPoint}});
    const raster=await pipeline("raster"),scan=await pipeline("scan");
    const groups=planes.map(buffer=>[raster,scan].map((pass,i)=>device.createBindGroup({
      layout:pass.getBindGroupLayout(0),
      entries:[buffer,texture,commands,vram,cram,screen,latch].map((buffer,binding)=>
        ({binding,resource:{buffer}})).filter(({binding:b})=>!b || (i?b>=3:b<3))
    })));
    const tex=Uint16Array.from({length:128},(_,i)=>
      Math.abs(i%8-3)+Math.abs((i>>3)%8-3)<5 ? (i<64?0x801f:0xfc00) : 0);
    q.writeBuffer(texture,0,tex);
    const runs=[];
    async function replay(mutation){
      const rejected={full:0,scoped:0};
      const memory=Uint8Array.from({length:vram.size},(_,i)=>(i^(i>>9))&255);
      const palette=Uint16Array.from({length:2048},(_,i)=>0x8000|i);
      q.writeBuffer(vram,0,memory);
      q.writeBuffer(cram,0,palette);
      const cpu=planes.map(()=>new Uint16Array(512*256));
      // Compare a scoped CPU observation with an entire visible-frame read.
      // Swap the physical buffers each field. Preserve the old buffer until
      // the next erase and include an explicit CPU write before drawing.
      for(let field=0;field<68;field++){
        const bank=field&1, buffer=planes[bank], ram=cpu[bank];
        const erase=field%4<2;
        const list=new Uint32Array(64);
        for(let i=0;i<14;i++)
          list.set([i===0?317:20+(field+i)%13,108+i%4,(i&1?3:0)|(i%3?0:256),64*(i&1)],4*i);
        // At y=111, x=64 keeps the CPU write. At x=65 draw opaque red
        // followed by half-transparent blue over it (RGB555 0xbc0f).
        list.set([65,108,0,0, 65,108,3,64],56);
        const patch=new Uint16Array([0x8400+field,0x83e0]);
        const at=512*111+64;
        // Mutate only the GPU inputs. Keep the reference stream intact.
        const gpuList=mutation?list.slice():list;
        if(mutation==="reverse")
          for(let i=0;i<64;i+=4) gpuList.set(list.subarray(i,i+4),60-i);
        if(mutation==="opaque")
          for(let i=2;i<64;i+=4) gpuList[i]&=~7;
        const split=112*320+157;
        const full=[true,false,false,true][field%4];
        const t=performance.now();
        const first=device.createCommandEncoder();
        if(erase) first.clearBuffer(buffer);
        // Explicit CPU framebuffer write follows erase, in queue order.
        if(erase) q.submit([first.finish()]);
        if(mutation!=="omitWrite") q.writeBuffer(buffer,2*at,patch);
        q.writeBuffer(commands,0,gpuList);
        const src=112*512+160;
        const update=Uint8Array.of(0,0,0,field);
        const next=Uint16Array.of(0x8400+field,0xfc00);
        for(let edge=0;edge<2;edge++){
          if(edge){
            q.writeBuffer(cram,0,next);
            q.writeBuffer(vram,src,update);
          }
          q.writeBuffer(latch,0,Uint32Array.of(edge?split:0,edge?320*224:split,edge?2:0,0));
          const encoder=device.createCommandEncoder();
          const pass=encoder.beginComputePass();
          if(!edge){
            pass.setPipeline(raster);
            pass.setBindGroup(0,groups[bank][0]);
            pass.dispatchWorkgroups(20,28);
          }
          pass.setPipeline(scan);
          pass.setBindGroup(0,groups[bank][1]);
          pass.dispatchWorkgroups(40,28);
          pass.end();
          if(edge) encoder.copyBufferToBuffer(full?screen:buffer,full?0:2*at,read,0,full?screen.size:4);
          q.submit([encoder.finish()]);
        }
        const submitted=performance.now();
        await read.mapAsync(GPUMapMode.READ,0,full?screen.size:4);
        const mapped=performance.now();
        const actual=new Uint32Array(read.getMappedRange(0,full?screen.size:4).slice(0));
        read.unmap();
        const end=performance.now();
        // Independent forward traversal, with clipping and per-command feedback.
        if(erase) ram.fill(0);
        ram.set(patch,at);
        for(let i=0;i<64;i+=4) for(let j=0;j<64;j++){
          const x=list[i]+j%8,y=list[i+1]+(j>>3),mode=list[i+2];
          const dot=tex[list[i+3]+j];
          if(!dot || x>319 || y>223 || ((mode&256) && (x+y)%2)) continue;
          const p=y*512+x;
          const old=ram[p];
          ram[p]=dot;
          if((mode&7)===3 && old>=32768){
            ram[p]=32768;
            for(const shift of [0,5,10])
              ram[p]+=Math.floor(((old>>shift&31)+(dot>>shift&31))/2)<<shift;
          }
        }
        const offset=111*320+64;
        const pair=full?[actual[offset],actual[offset+1]]:[actual[0]&65535,actual[0]>>>16];
        if(ram[at]!==patch[0] || ram[at+1]!==0xbc0f) throw Error("fixture drift");
        const writeMismatch=pair[0]!==ram[at], blendMismatch=pair[1]!==ram[at+1];
        if(writeMismatch!==(mutation==="omitWrite") ||
           blendMismatch!==(mutation==="reverse" || mutation==="opaque"))
          throw Error("unexpected pair "+[mutation,field,...pair]);
        if(mutation){
          const kind=full?"full":"scoped";
          rejected[kind]++;
          rejected[kind+"Example"]??={field,pair};
        }
        for(let i=0;i<320*224;i++){
          if(i===split){palette.set(next);memory.set(update,src);}
          if(!full || mutation) continue;
          const p=(i/320|0)*512+i%320;
          const expected=ram[p]||palette[memory[p+Number(i>=split)*2]];
          if(actual[i]!==expected) throw Error("mirror mismatch "+[field,i,actual[i],expected]);
        }
        if(!mutation && field>=4) runs.push({field,full,erase,pair,encode:submitted-t,map:mapped-submitted,
          copy:end-mapped,readBytes:actual.byteLength,writeBytes:300,submits:2+Number(erase)});
      }
      return rejected;
    }
    await replay();
    const negativeControls={};
    for(const mutation of ["reverse","omitWrite","opaque"])
      negativeControls[mutation]=await replay(mutation);
    const error=await device.popErrorScope();
    if(error) throw Error(error.message);
    return {vendor:adapter.info.vendor,architecture:adapter.info.architecture,negativeControls,
      buffers:[...planes,texture,commands,vram,cram,screen,latch,read].reduce((n,b)=>n+b.size,0),runs};
  });
  console.log(JSON.stringify({browser:browser.version(),...result}));
} finally {await browser.close();}
