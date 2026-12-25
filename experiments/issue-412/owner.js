import { optimistic, counters } from "./pkg/saturn_rust.js";

// One outstanding job. Never reuse a mailbox after an ambiguous completion.
export async function connect(fault = "") {
  const metrics = { ready:0, waits:0, errors:0, execution:0, peak:0 };
  globalThis.report412 = () => ({...metrics, counters:Array.from(counters())});
  if (!crossOriginIsolated) return;
  let worker;
  try {
    const memory = new SharedArrayBuffer(65536);
    const header = new Int32Array(memory,0,8), payload = new Uint8Array(memory,32);
    worker = new Worker(new URL("./slave.js",import.meta.url),{type:"module"});
    await new Promise((resolve,reject)=>{
      const timeout = setTimeout(reject,10000);
      worker.onerror = reject;
      worker.onmessage = () => {clearTimeout(timeout);resolve()};
      worker.postMessage({memory,fault});
    });
    let serial=0, open=true;
    function retire(){
      open=false;
      worker.terminate();
      metrics.errors++;
      return new Uint8Array();
    }
    globalThis.sendBatch = bytes => {
      if (!open || bytes.length>payload.length) return false;
      payload.set(bytes);
      header[1]=bytes.length;
      header[2]=serial=serial+1|0;
      Atomics.store(header,0,1);
      Atomics.notify(header,0);
      return true;
    };
    globalThis.receiveBatch = () => {
      const deadline=performance.now()+100;
      if (Atomics.load(header,0)===2) metrics.ready++;
      else metrics.waits++;
      while (Atomics.load(header,0)===1) {
        const left=deadline-performance.now();
        if (left<=0) return retire();
        Atomics.wait(header,0,1,left);
      }
      if (Atomics.load(header,0)!==2 || header[3]!==serial ||
          header[1]<8 || header[1]>payload.length) return retire();
      metrics.execution+=header[4];
      metrics.peak=Math.max(metrics.peak,header[5]);
      const reply=payload.slice(0,header[1]);
      Atomics.store(header,0,0);
      return reply;
    };
    optimistic(true);
  } catch {
    worker?.terminate();
    metrics.errors++;
  }
}
