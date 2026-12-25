// A single producer and a dedicated consumer. Never reuse a timed-out page.
export async function connect(fault) {
  globalThis.lookNow = () => performance.timeOrigin + performance.now();
  globalThis.lookSend = () => false;
  if (!crossOriginIsolated) return;
  const sab = new SharedArrayBuffer(16384);
  const state = new Int32Array(sab, 0, 4), payload = new Uint8Array(sab, 16);
  let peer;
  try {
    peer = new Worker("./peer.js", {type:"module"});
    await new Promise((ok, fail) => {
      const timer = setTimeout(fail, 5000);
      peer.onerror = fail;
      peer.onmessage = () => { clearTimeout(timer); ok(); };
      peer.postMessage({sab,fault});
    });
  } catch {
    peer?.terminate();
    return;
  }
  let serial = 0;
  globalThis.lookSend = bytes => {
    if (bytes.length > payload.length || Atomics.load(state,0) !== 0) return false;
    payload.set(bytes);
    state[1] = bytes.length;
    state[2] = ++serial;
    Atomics.store(state,0,1);
    Atomics.notify(state,0);
    return true;
  };
  globalThis.lookTake = () => {
    const until = performance.now() + 50;
    while (Atomics.load(state,0) === 1 && performance.now() < until)
      Atomics.wait(state,0,1,until-performance.now());
    if (Atomics.load(state,0) !== 2 || state[2] !== serial ||
        state[1] <= 0 || state[1] > payload.length) {
      peer.terminate();
      globalThis.lookSend = () => false;
      return new Uint8Array();
    }
    const result = payload.slice(0,state[1]);
    globalThis.lookPeerBytes = state[3];
    Atomics.store(state,0,0);
    return result;
  };
}
