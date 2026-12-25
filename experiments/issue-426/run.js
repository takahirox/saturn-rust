// SPDX-License-Identifier: MIT
import * as api from "./pkg/saturn_rust.js";

self.onmessage = async ({data: {arm, name, lean, warm, resume}}) => {
  try {
    const wasm = await api.default();
    if (api.optimistic) await (await import("./owner.js")).connect();
    let m = new api.Emulator();
    m.reset_bios(new Uint8Array(await (await fetch("/" + name)).arrayBuffer()));
    m.set_fast_mode(true);
    m.set_lean_cpu(lean);
    const step = () => {
      m.advance_frame();
      return [m.framebuffer(), m.audio_samples(8192)];
    };
    const sample = () => {
      const r = [m.registers(), m.slave_registers()];
      return {
        retirement: [m.instruction_count(), m.slave_instruction_count(), m.peripheral_clocks(),
          ...r.map(cpu => cpu[11]), ...r.map(cpu => cpu[12]), m.region_stats()[2]].map(Number),
        poll: Array.from(api.shared_stats?.() ?? []),
        worker: self.report412?.().counters ?? [],
      };
    };
    const digest = async data => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", data)),
      b => b.toString(16).padStart(2, "0")).join("");
    if (resume) {
      const trace = [];
      for (let field = 0; field < 5; field++) {
        if (field === 1) {
          const restored = m.prepare_state(m.save_state());
          m.free();
          m = restored;
        }
        if (field === 2) {
          m.set_fast_mode(false);
          m.step();
          m.set_fast_mode(true);
        }
        const output = step();
        trace.push({state: await digest(m.save_state()), retirement: sample().retirement,
          sr: m.special_registers()[1], outputs: await digest(await new Blob(output).arrayBuffer())});
      }
      self.postMessage({arm, name, lean, trace, ...sample()});
      return;
    }
    for (let i = 0; i < warm; i++) step();
    const start = sample();
    const frames = [], times = [];
    let last = performance.now();
    for (let i = 0; i < 32; i++) {
      frames.push(...step());
      const now = performance.now();
      times.push(now - last);
      last = now;
    }
    const row = sample();
    for (const key in row) row[key] = row[key].map((v, i) =>
      key === "worker" && i === 23 ? v : v - start[key][i]);
    times.sort((a, b) => a - b);
    Object.assign(row, {arm, name, lean, warm, isolated: crossOriginIsolated,
      fps: 32000 / times.reduce((a, b) => a + b), ms: [times[15], times[30], times[31]],
      bytes: wasm.memory.buffer.byteLength, outputs: await digest(await new Blob(frames).arrayBuffer()),
      state: await digest(m.save_state())});
    self.postMessage(row);
  } catch (e) {
    self.postMessage({error: String(e) + " " + e.stack});
  }
};
