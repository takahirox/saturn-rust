import init,{Emulator} from "./pkg/saturn_rust.js";
import {connect} from "./link.js";

async function digest(bytes) {
  const hash = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(hash), x => x.toString(16).padStart(2,"0")).join("");
}

async function run({rom,mode,warm,count,lean,fault,verify,guest}) {
  const start = performance.now();
  const wasm = await init();
  if (mode) await connect(fault);
  let machine = new Emulator();
  function reset() {
    machine.reset_bios(rom);
    machine.set_fast_mode(true);
    machine.set_lean_cpu(lean);
    if (mode) machine.look_mode(mode);
  }
  const sample = () => Array.from(machine.look_counts?.() ?? [],Number);
  reset();
  const setup = performance.now() - start;
  const times = [], outputs = [];
  function frame(measure) {
    const begin = performance.now();
    machine.advance_frame();
    const pcm = machine.audio_samples(4096), pixels = machine.framebuffer();
    if (measure) times.push(performance.now() - begin);
    if (verify) outputs.push(pcm,pixels);
  }
  for(let i=0;i<warm;i++) frame(false);
  const startup = sample();
  for(let i=0;i<count;i++) frame(true);
  const stats = sample();
  const jit = [...machine.region_stats()];
  const state = machine.save_state();
  const checks = [await digest(state),machine.peripheral_clocks(),machine.instruction_count(),
    machine.slave_instruction_count(),machine.audio_generated(),machine.audio_dropped()];
  if (guest === "handshake" || guest === "dmac-bus") {
    checks.push(...[0x601c000,0x601c100].map(at=>machine.read_long(at)));
    if (checks.slice(-2).some(x=>x < (guest === "handshake" ? 10 : 8))) throw Error("IRQ progress");
  }
  if (verify) {
    const next = machine.prepare_state(state);
    machine.free();
    machine = next;
    if (mode) machine.look_mode(mode);
    frame(false);
    checks.push(await digest(machine.save_state()));
    reset();
    frame(false);
    checks.push(await digest(machine.save_state()),await digest(await new Blob(outputs).arrayBuffer()));
  }
  times.sort((a,b)=>a-b);
  return {guest,mode,lean,fault,warm,count,setup,checks,jit,stats,startup,
    memory:[wasm.memory.buffer.byteLength,self.lookPeerBytes ?? 0],
    fps:1000*count/times.reduce((x,y)=>x+y),stalls:times.filter(t=>t>33.4).length,
    ms:[.5,.95,.99].map(q=>times[Math.ceil(count*q)-1])};
}
onmessage = e => run(e.data).then(result=>postMessage(result)).catch(e=>postMessage({error:String(e),stack:e.stack}));
