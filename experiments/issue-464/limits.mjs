// SPDX-License-Identifier: MIT
// Exercise the real SRV2 validator and the archive limit separately. No
// injection into a player's save or synthetic bypass of the capacity guard.
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {resolve} from "node:path";

function writes(length) {
  const bytes=new Uint8Array(length);
  bytes.set(new TextEncoder().encode("SRV2"));
  const view=new DataView(bytes.buffer);
  for(let offset=4; offset<length; ) {
    bytes[offset++]=1; // VDP2 VRAM write at offset zero
    offset+=4;
    const n=Math.min(0x80000,length-offset-4);
    view.setUint32(offset,n,true);
    offset+=4;
    bytes.fill(offset&255,offset,offset+n);
    offset+=n;
  }
  return bytes;
}

for(const tree of ["exp","stage"]) {
  const dir=resolve("target/445",tree);
  const api=await import(dir+"/target/409/pkg/saturn_rust.js");
  const {connect}=await import(dir+"/web/worker.js");
  const {memory}=api.initSync({module:readFileSync(dir+"/target/409/pkg/saturn_rust_bg.wasm")});
  for(const bytes of [8388608,8388609,16777216,16777217]) {
    const renderer=new api.VideoRenderer();
    const archive=connect({},"recoverpages",e=>{throw e},api.VideoCheckpoint);
    const chunk=writes(bytes);
    const before=memory.buffer.byteLength;
    let guard="accepted",wire="accepted";
    try {archive.remember(renderer,chunk);} catch(e) {guard=String(e);}
    try {renderer.replay(chunk);} catch(e) {wire=String(e);}
    assert.equal(guard==="accepted",bytes<=8388608);
    if(bytes>8388608) assert.match(guard,/journal capacity exceeded/);
    assert.equal(wire==="accepted",bytes<=16777216);
    if(bytes>16777216) assert.match(wire,/invalid video command envelope/);
    console.log(JSON.stringify({tree,bytes,guard,wire,before,after:memory.buffer.byteLength}));
    renderer.free();
  }
}
