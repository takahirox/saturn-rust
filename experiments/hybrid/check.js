// Independent Wasm instances, with the live board always on a dedicated Worker.
import init, { Emulator } from "./pkg/saturn_rust.js";

self.onmessage = async ({ data: { rom, policy, fault, mode, guest } }) => {
  try {
    await init();
    let m = new Emulator();
    m.set_fast_mode(mode !== "exact");
    m.set_lean_cpu(mode === "lean");
    const attach = policy && (await import("./helper.js")).attach;
    let link = attach && (await attach(m, policy, fault));
    const samples = [];
    async function digest(bytes) {
      return Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)))
        .map((x) => x.toString(16).padStart(2, "0"))
        .join("");
    }
    m.reset_bios(rom);
    for (let i = 0; i < 4; i++) {
      if (i === 2) {
        const state = m.save_state();
        const replacement = m.prepare_state(state);
        if (link) link.stop();
        m.free();
        m = replacement;
        link = attach && (await attach(m, policy, fault));
      }
      if (i === 3) m.reset_bios(rom);
      m.set_buttons(i === 1 ? 128 : 0);
      m.advance_frame();
      const audio = m.audio_samples(4096);
      samples.push({
        digest: [await digest(m.save_state()), await digest(m.framebuffer()), await digest(audio)],
        clocks: m.peripheral_clocks(),
        pcm: audio.length,
        registers: [...m.registers(), ...m.slave_registers()],
        instructions: [m.instruction_count(), m.slave_instruction_count()],
        dma:
          guest === "dmac-bus" && mode === "exact"
            ? [0x0601c000, 0x0601c100].map((base) =>
                Array.from({ length: 15 }, (_, j) => m.read_long(base + 4 * j)),
              )
            : null,
        irq: [m.exception_count(), m.slave_exception_count()],
        counters: policy ? Array.from(m.hybrid_stats()) : [],
        worker: link ? { ...link.stats } : null,
      });
    }
    self.postMessage({ samples });
  } catch (error) {
    self.postMessage({ error: String(error), stack: error.stack });
  }
};
