// Isolate Machine capacity from display and AudioWorklet backpressure.
// Retain every pixel and sample and compare them after stopping the timer.
self.onmessage=async ({data:{arm,name,lean,warm,eventCPU}})=>{
  try {
    const api=await import(arm==="A"?"./a/pkg/saturn_rust.js":arm==="C"?"./c/pkg/saturn_rust.js":"./pkg/saturn_rust.js");
    const wasm=await api.default();
    if (arm==="C") await (await import("./c/owner.js")).connect();
    else if (arm!=="A") await (await import("./owner.js")).connect("",{N:4,P:1,F:2,B:3}[arm]);
    const m=new api.Emulator();
    m.reset_bios(new Uint8Array(await (await fetch("/"+name)).arrayBuffer()));
    m.set_fast_mode(true);
    m.set_lean_cpu(lean);
    const step=()=>{
      m.advance_frame();
      return [m.framebuffer(),m.audio_samples(8192)];
    };
    for (let i=0;i<warm;i++) step();
    const previous=self.report412?.(), before=previous?.counters, jit=m.region_stats()[2];
    const retired=Number(m.slave_instruction_count());
    const progress=()=>[m.registers(),m.slave_registers()];
    const start=name==="shared-poll" && progress();
    const events=()=>eventCPU==="master"?m.registers()[11]:m.slave_registers()[11];
    const initialEvents=eventCPU && events();
    const master=eventCPU && Number(m.instruction_count());
    const fields=[], durations=[];
    let last=performance.now();
    for(let i=0;i<16;i++){
      fields.push(...step());
      const now=performance.now();
      durations.push(now-last);
      last=now;
    }
    const report=self.report412?.(), after=report?.counters;
    const digest=async data=>Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",data)),
      b=>b.toString(16).padStart(2,"0")).join("");
    const result={arm,name,lean,warm,fps:16000/durations.reduce((a,b)=>a+b),
      p50:durations.sort((a,b)=>a-b)[7],p95:durations[15],p99:durations[15],
      slave:Number(m.slave_instruction_count())-retired,jit:m.region_stats()[2]-jit,
      commits:after?after[3]-before[3]:0,instructions:after?after[22]-before[22]:0,
      outputs:await digest(await new Blob(fields).arrayBuffer()),state:await digest(m.save_state())};
    result.heap=wasm.memory.buffer.byteLength;
    if (eventCPU) {
      result.master=Number(m.instruction_count())-master;
      result.events=events()-initialEvents;
    }
    if (report) {
      result.transport=["ready","waits","execution"].map(k=>report[k]-previous[k]);
      result.stats=after.map((v,i)=>i===23?v:v-before[i]);
      result.early=(report.early-previous.early)||0;
      result.peer=report.peak;
      if (report.errors) throw Error("channel failure");
    }
    if (start) {
      const end=progress();
      const delta=i=>after ? after[i]-before[i] : 0;
      result.turns=end.map((r,i)=>r[12]-start[i][12]);
      result.polls=end.map((r,i)=>r[11]-start[i][11]);
      Object.assign(result,{slices:delta(0),cooldown:delta(2),rollbacks:delta(4),
        discardedClocks:delta(5),jobs:delta(6),predicted:delta(11),writes:delta(15),failed:delta(16)});
    }
    postMessage(result);
  } catch(e){postMessage({error:String(e)+" "+e.stack})}
};
