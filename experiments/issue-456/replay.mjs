// Isolate Wasm costs. All renderers receive byte-identical, owned chunks.
// No adapter, DOM or timing evidence from this diagnostic.
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {resolve} from "node:path";

const modules=[];
for (const dir of ["target/409/pkg","target/445/candidate/target/409/pkg","target/445/next/target/409/pkg"]) {
  const m=await import(resolve(dir,"saturn_rust.js"));
  m.initSync({module:readFileSync(dir+"/saturn_rust_bg.wasm")});
  modules.push(m);
}
const now=()=>performance.now();
console.log("guest,begin,renderer,fields,replay50,replay95,pack50,pack95,bytes,created,identical,resolved");
for(const guest of ["prism","sparse","stress","mixed","size","parity","lab","rotate"]){
  const cpu=new modules[0].Emulator();
  const chunks=[];
  globalThis.__saturnVideoChunk=bytes=>chunks.push(bytes.slice());
  assert(cpu.enable_video_transport(true));
  cpu.set_fast_mode(true);
  cpu.set_lean_cpu(true);
  if(["lab","rotate"].includes(guest)){
    const dir=guest==="lab"?"web/":"target/409/rotate/";
    const names=["hardware-lab.iso","hardware-lab-audio.bin"];
    const files=names.map(n=>readFileSync(dir+n));
    cpu.reset_cue(readFileSync(dir+"hardware-lab.cue","utf8"),names.join("\0"),
      Uint32Array.from(files,b=>b.length),Buffer.concat(files));
  } else cpu.reset_disc(readFileSync(guest==="prism"?"web/prism-courier.iso":"target/409/"+guest+".iso"));
  const owners=["software","449","rotation","delta"].map((label,i)=>{
    const v=new modules[Math.min(i,2)].VideoRenderer();
    return {v,label,replay:[],pack:[],bytes:0,created:0,identical:0,resolved:0};
  });
  const windows=guest==="prism"||guest==="sparse"?[80,340]:[80];
  for(let field=0;field<windows.at(-1)+64;field++){
    cpu.advance_video_field();
    cpu.flush_video_output();
    cpu.audio_samples(8192);
    const begin=windows.find(n=>field>=n&&field<n+64);
    for(const o of field%2?owners:owners.toReversed()){
      const {v}=o;
      v.resident_mode?.(true);
      v.exact_rows?.(true);
      v.experiment?.(o.label==="delta",true);
      const start=now();
      for(const bytes of chunks)v.replay(bytes);
      const replay=now();
      const raw=v.resident_field?.(false);
      const length=raw?.length?raw.length-1:v.presentation().length;
      const end=now();
      const counts=v.row_counts?.();
      assert.equal(Number(v.frames()),field+1);
      if(begin===undefined) continue;
      o.replay.push(replay-start);
      o.pack.push(end-replay);
      o.bytes+=length;
      if(counts){
        o.identical+=counts[1];
        o.created+=counts[2];
        o.resolved+=counts[3];
      }
      if(field===begin+63){
        const times=[o.replay,o.pack].flatMap(a=>{
          a.sort((x,y)=>x-y);
          return [a[31],a[60]].map(x=>x.toFixed(5));
        });
        console.log([guest,begin,o.label,64,...times,o.bytes,...(counts?[o.created,o.identical,o.resolved]:["","",""])].join(","));
        o.replay=[];o.pack=[];o.bytes=o.created=o.identical=o.resolved=0;
      }
    }
    chunks.length=0;
  }
  const image=Buffer.from(owners[0].v.save_state());
  for(const {v} of owners){
    assert(image.equals(Buffer.from(v.save_state())),guest+" terminal state");
    v.free();
  }
  cpu.free();
}
