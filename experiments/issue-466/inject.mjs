// SPDX-License-Identifier: MIT
// Add legal extra transport commands *before* the normal guest chunk.
// All writes address the last VRAM page. The guest and software oracle
// receive exactly the same commands, including their beam flush effects.
export function writes(length) {
  const bytes=new Uint8Array(length);
  bytes.set(new TextEncoder().encode("SRV2"));
  const view=new DataView(bytes.buffer);
  for(let offset=4; offset<length;) {
    if(length-offset<9){bytes.fill(9,offset);break} // Flush
    bytes[offset++]=1;
    view.setUint32(offset,0x7f000,true);
    offset+=4;
    const n=Math.min(4096,length-offset-4);
    view.setUint32(offset,n,true);
    offset+=4;
    bytes.fill(offset&255,offset,offset+n);
    offset+=n;
  }
  return bytes;
}

export function inject(assets,first) {
  const name="/video-render-client.js";
  const code=assets.get(name).toString();
  const changed=code.replace("const sequence = this.frameSequence++;",
    "$& if(presentation) this.displaySequence=presentation.sequence+1;").replace("globalThis.__saturnVideoChunk = bytes => {",`$&
      if (this.displaySequence>=${first} && this.displaySequence<${first+3} &&
          this.extra!==this.displaySequence) {
        this.extra=this.displaySequence;
        const length=[8388608,8388609,16777216][this.displaySequence-${first}];
        globalThis.__saturnVideoChunk((${writes})(length));
      }`);
  if(code===changed) throw Error("missing chunk hook");
  assets.set(name,Buffer.from(changed));
}
