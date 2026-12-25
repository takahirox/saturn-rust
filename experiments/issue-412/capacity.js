// Isolate Machine capacity from display and AudioWorklet backpressure.
// Retain every pixel and sample and compare them after stopping the timer.
self.onmessage=async ({data:{arm,name,lean,warm}})=>{
  try {
    const api=await import(arm==="A"?"./a/pkg/saturn_rust.js":"./pkg/saturn_rust.js");
    await api.default();
    if (arm==="B") await (await import("./owner.js")).connect();
    const m=new api.Emulator();
    m.reset_bios(new Uint8Array(await (await fetch("/"+name)).arrayBuffer()));
    m.set_fast_mode(true);
    m.set_lean_cpu(lean);
    const step=()=>{
      m.advance_frame();
      return [m.framebuffer(),m.audio_samples(8192)];
    };
    for (let i=0;i<warm;i++) step();
    const before=self.report412?.().counters, jit=m.region_stats()[2];
    const retired=Number(m.slave_instruction_count());
    const fields=[], durations=[];
    let last=performance.now();
    for(let i=0;i<32;i++){
      fields.push(...step());
      const now=performance.now();
      durations.push(now-last);
      last=now;
    }
    const after=self.report412?.().counters;
    const digest=async data=>Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",data)),
      b=>b.toString(16).padStart(2,"0")).join("");
    const result={arm,name,lean,warm,fps:32000/durations.reduce((a,b)=>a+b),
      p50:durations.sort((a,b)=>a-b)[15],p95:durations[30],p99:durations[31],
      slave:Number(m.slave_instruction_count())-retired,jit:m.region_stats()[2]-jit,
      commits:after?after[3]-before[3]:0,instructions:after?after[22]-before[22]:0,
      outputs:await digest(await new Blob(fields).arrayBuffer()),state:await digest(m.save_state())};
    postMessage(result);
  } catch(e){postMessage({error:String(e)+" "+e.stack})}
};
