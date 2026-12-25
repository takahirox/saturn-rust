// SPDX-License-Identifier: MIT
// One request in flight. Only the phase word synchronizes ownership. After
// a timeout retire the entire mailbox, including any late notification.
import init, { hybrid_forecast } from "./pkg/saturn_rust.js";

const IDLE = 0,
  REQUEST = 1,
  DONE = 2;
const now = () => performance.timeOrigin + performance.now();
function views(buffer) {
  return [
    new Int32Array(buffer, 0, 2),
    new Float64Array(buffer, 8, 3),
    new Uint32Array(buffer, 32, 150),
    new Uint32Array(buffer, 632, 256 * 7),
  ];
}
if (self.name === "hybrid-slave")
  self.onmessage = async ({ data: { buffer, fault } }) => {
    const wasm = await init();
    const [phase, times, input, output] = views(buffer);
    self.postMessage(wasm.memory.buffer.byteLength);
    let jobs = 0;
    for (;;) {
      let observed;
      while ((observed = Atomics.load(phase, 0)) !== REQUEST) Atomics.wait(phase, 0, observed);
      times[0] = now();
      const result = hybrid_forecast(input);
      times[1] = now();
      jobs++;
      if (jobs === 128 && fault === "late") Atomics.wait(phase, 0, REQUEST, 150);
      if (fault === "stale" && result.length) result[0] ^= 2;
      output.set(result);
      phase[1] = fault === "length" && jobs === 128 ? -1 : result.length;
      Atomics.store(phase, 0, DONE);
      Atomics.notify(phase, 0);
    }
  };

export async function attach(machine, policy, fault = "") {
  const stats = {
    jobs: 0,
    early: 0,
    bytes: 0,
    compute: 0,
    wait: 0,
    publish: 0,
    earlyCompute: 0,
    roundTrip: 0,
    timeouts: 0,
    disabled: 0,
    workerBytes: 0,
    startup: 0,
  };
  const start = now();
  let worker;
  const stop = () => {
    worker?.terminate();
    stats.disabled = 1;
    machine.hybrid_policy(0);
  };
  try {
    if (!self.crossOriginIsolated || fault === "absent") throw Error("unavailable");
    const buffer = new SharedArrayBuffer(8192);
    const [phase, times, input, output] = views(buffer);
    worker = new Worker(new URL("./helper.js", import.meta.url), { type: "module", name: "hybrid-slave" });
    await new Promise((resolve, reject) => {
      const timer = setTimeout(reject, 5000);
      worker.onerror = reject;
      worker.onmessage = (e) => {
        clearTimeout(timer);
        stats.workerBytes = e.data;
        resolve();
      };
      worker.postMessage({ buffer, fault });
    });
    worker.onerror = stop;
    let sent;
    self.hybridBegin = (words) => {
      const t = now();
      input.set(words);
      sent = now();
      Atomics.store(phase, 0, REQUEST);
      Atomics.notify(phase, 0);
      // Negative control: force completion before Master runs.
      if (fault === "early") Atomics.wait(phase, 0, REQUEST, 1000);
      stats.publish += now() - t;
      stats.jobs++;
    };
    self.hybridEnd = () => {
      const collect = now();
      const early = Atomics.load(phase, 0) === DONE;
      if (early) stats.early++;
      while (Atomics.load(phase, 0) === REQUEST) {
        const left = 50 - (now() - collect);
        if (left <= 0) {
          stats.timeouts++;
          worker.terminate();
          stats.disabled = 1;
          return new Uint32Array(1); // invalid shape disables Rust admission
        }
        Atomics.wait(phase, 0, REQUEST, left);
      }
      stats.wait += now() - collect;
      const length = phase[1];
      if (length < 0 || length > output.length || length % 7) {
        stats.disabled = 1;
        worker.terminate();
        return new Uint32Array(1);
      }
      stats.compute += times[1] - times[0];
      if (early) stats.earlyCompute += times[1] - times[0];
      stats.roundTrip += now() - sent;
      stats.bytes += (length + input.length) * 4;
      const result = output.slice(0, length);
      Atomics.store(phase, 0, IDLE);
      return result;
    };
    machine.hybrid_policy(policy);
  } catch {
    stop();
  }
  stats.startup = now() - start;
  return { stats, stop };
}
