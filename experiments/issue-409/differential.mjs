// Compare independently built Wasm images at the guest boundary, outside
// timing runs. Alternate the producer order and retain video across resets.
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {resolve} from "node:path";
const modules=[];
for(const dir of ["web/pkg","target/409/pkg"]) {
  const m=await import(resolve(dir,"saturn_rust.js"));
  m.initSync({module:readFileSync(dir+"/saturn_rust_bg.wasm")});
  modules.push(m);
}
function equal(a,b,label) {
  if (!Buffer.from(a.buffer,a.byteOffset,a.byteLength).equals(Buffer.from(b.buffer,b.byteOffset,b.byteLength)))
    throw Error(label+" at "+a.findIndex((x,i)=>x!==b[i]));
}
for (const [name,fast,marker] of [
  ["prism",true],["stress",true],["rotation-fetch-tile",false,0x0600dc0c],
  ["rotation-fetch-rbg1",false,0x0600dc0c],["sprite-interlace",false,0x0600df34],
  ["sprite-rotation16",false,0x0600de18],["tiles",false]
]) {
  const owners=modules.map(m=>({m,cpu:new m.Emulator(),v:new m.VideoRenderer()}));
  function activate(o) {
    globalThis.__saturnVideoChunk=bytes=>{
      o.v.resident_mode?.(true);
      o.v.replay(bytes.slice());
    };
  }
  for(const o of owners) {
    activate(o);
    assert(o.cpu.enable_video_transport(true));
    o.cpu.set_fast_mode(fast);
    o.cpu.set_lean_cpu(fast);
  }
  let fields=0,active=0;
  for(let boot=0;boot<2;boot++) {
    for(const o of owners) {
      activate(o);
      if(fast) o.cpu.reset_disc(readFileSync(name==="stress"?"target/409/stress.iso":"web/prism-courier.iso"));
      else {
        const rom=Buffer.alloc(524288);
        for(const s of readFileSync("tests/fixtures/"+name+".hex","utf8").split(/\r?\n/)) {
          if(!s.trim() || s.startsWith("#")) continue;
          const [at,...words]=s.trim().split(/\s+/).map(v=>parseInt(v,16));
          words.forEach((v,i)=>rom.writeUInt16BE(v,at+2*i));
        }
        o.cpu.reset_bios(rom);
      }
    }
    let done;
    for(let i=0;i<(fast?64:marker?34:5);i++) {
      const label=name+" "+boot+"/"+i;
      for(const o of (i+boot)%2?[...owners].reverse():owners) {
        activate(o);
        o.cpu.advance_video_field();
        o.cpu.flush_video_output();
        assert.equal(Number(o.cpu.frames()),Number(o.v.frames()));
        if(o.v.resident_field?.().length) active++;
        if(i%9===4) {
          o.state=o.cpu.save_state();
          o.image=o.v.save_state();
          const old=o.cpu,video=o.v;
          o.cpu=old.prepare_state(o.state);
          o.v=o.m.VideoRenderer.prepare_state(o.image);
          old.free(); video.free();
          equal(o.cpu.video_boundary(),o.v.video_boundary(),label+" restore");
        }
      }
      const [a,b]=owners;
      for(const k of ["registers","slave_registers","special_registers","sound_registers","video_boundary"])
        equal(a.cpu[k](),b.cpu[k](),label+" "+k);
      assert.equal(a.cpu.peripheral_clocks(),b.cpu.peripheral_clocks());
      equal(a.cpu.audio_samples(8192),b.cpu.audio_samples(8192),label+" PCM");
      equal(a.v.framebuffer(),b.v.framebuffer(),label+" RGBA");
      equal(a.v.presentation(),b.v.presentation(),label+" screen");
      if(i%9===4) for(const k of ["state","image"]) equal(a[k],b[k],label+" "+k);
      fields++;
      if(marker && a.cpu.read_long(marker)===0x600d) done??=i;
      if(i>=done+2) break;
    }
    if(marker) assert.notEqual(done,undefined,name);
  }
  assert(fast?active>0:active===0,name);
  for(const {cpu,v} of owners) {cpu.free();v.free()}
  console.log({name,fields,active});
}
