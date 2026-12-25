import init, { speculate } from "./pkg/saturn_rust.js";
self.onmessage=async ({data:{memory,fault}})=>{
  const wasm=await init();
  const header=new Int32Array(memory,0,8), payload=new Uint8Array(memory,32);
  let early=false;
  globalThis.awaitWord = tag => {
    early=Atomics.load(header,6) === 0;
    if (early) Atomics.wait(header,6,0,50);
    return Atomics.load(header,6) >>> 0 === tag ? header[7] >>> 0 : -1;
  };
  self.postMessage(true);
  for (;;) {
    const phase=Atomics.load(header,0);
    if (phase!==1) {Atomics.wait(header,0,phase);continue}
    if (fault==="failed") return;
    const start=performance.now();
    if (fault==="late") Atomics.wait(header,7,0,0.1);
    early=false;
    const reply=speculate(payload.slice(0,header[1]));
    header[4]=Math.round((performance.now()-start)*1000);
    header[5]=(early?-1:1)*wasm.memory.buffer.byteLength;
    header[3]=header[2]+Number(fault==="stale")-Number(fault==="reordered");
    header[1]=reply.length;
    if (reply.length<=payload.length) payload.set(reply);
    Atomics.store(header,0,2);
    Atomics.notify(header,0);
  }
};
