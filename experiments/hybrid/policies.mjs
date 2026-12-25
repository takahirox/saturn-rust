// SPDX-License-Identifier: MIT
// Instrument only the loopback server's copy of the playback Worker.
import { readFile } from "node:fs/promises";

export function packageName(policy) {
  return policy === 0 ? "base" : policy === 5 ? "opt" : policy >= 6 ? "look" : "test";
}

export async function helpers(assets, key, prefix = "") {
  const sources = {
    test: ["experiments/hybrid", "helper.js"],
    opt: ["target/experiments/issue-412", "owner.js", "slave.js"],
    look: ["target/experiments/lookahead", "link.js", "peer.js"],
  };
  if (key === "base") return;
  const [dir, ...files] = sources[key];
  for (const file of files) assets.set(prefix + "/" + file, await readFile(dir + "/" + file));
}

export function instrument(js, policy) {
  let setup = "";
  if (policy === 5) setup = 'await (await import("./owner.js")).connect();';
  else if (policy >= 6)
    setup = `await (await import("./link.js")).connect(); machine.look_mode(${policy - 5});`;
  else if (policy)
    setup = `self.link = await (await import("./helper.js")).attach(machine, ${policy});`;

  // #408 drains counters on read. Only sample at the two window boundaries.
  return js.replace("machine = new Emulator();", `
    machine = new Emulator();
    const started = performance.now();
    ${setup}
    const startup = performance.now() - started;
    self.samplePolicy = () => {
      if (self.link) return { ...link.stats, counts:Array.from(machine.hybrid_stats()) };
      if (self.report412) {
        const { counters, errors, peak } = report412();
        return { counts:counters, errors, workerBytes:peak, startup };
      }
      if (machine.look_counts) return {
        counts:Array.from(machine.look_counts(), Number), workerBytes:self.lookPeerBytes, startup
      };
    };`);
}
