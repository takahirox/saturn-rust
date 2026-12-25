import init,{look_execute} from "./pkg/saturn_rust.js";
globalThis.lookNow = () => performance.timeOrigin + performance.now();
onmessage = async ({data:{sab,fault}}) => {
  const wasm = await init();
  const state = new Int32Array(sab,0,4), payload = new Uint8Array(sab,16);
  postMessage("ready");
  for (;;) {
    const phase = Atomics.load(state,0);
    if (phase !== 1) { Atomics.wait(state,0,phase); continue; }
    if (fault === "late") Atomics.wait(state,0,1,150);
    const result = look_execute(payload.slice(0,state[1]));
    payload.set(result);
    state[1] = result.length;
    if (fault === "stale") state[2]--;
    state[3] = wasm.memory.buffer.byteLength;
    Atomics.store(state,0,2);
    Atomics.notify(state,0);
  }
};
