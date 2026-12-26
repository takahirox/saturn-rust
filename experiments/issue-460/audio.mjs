// Diagnostic only. Piggyback the last empty render quantum on existing
// Worklet reports. No changes to messages that admit or acknowledge PCM.
import {readFileSync,writeFileSync} from "node:fs";
import assert from "node:assert/strict";
const root="target/445/research/scripts/";
const bench=readFileSync(root+"benchmark-player.mjs","utf8").replace(
  "for (const [name,data] of assets)",`
  function instrument(path,before,after){
    const src=assets.get(path).toString();
    assert(src.includes(before));
    assets.set(path,Buffer.from(src.replace(before,after)));
  }
  instrument("/audio-worklet.js","this.sinceReport += left.length;",\`
    if(this.stats.underflowing) this.stats.lastShortage=[
      currentFrame,sampleRate,this.stats.received,this.stats.rendered,
      this.stats.underflow,this.length,this.stretch];
    this.sinceReport += left.length;\`);
  instrument("/audio.js","if (data.stats) {",\`
    if (data.stats) {
      const shortage=data.stats.lastShortage;
      const events=globalThis.shortages??=[];
      if(shortage && shortage[0]!==events.at(-1)?.[0])
        events.push([...shortage,performance.now()]);
    \`);
  for (const [name,data] of assets)`).replace("return {failures:s.frames",
  "return {shortages:globalThis.shortages,failures:s.frames");
assert(bench.includes("return {shortages:") && bench.includes("lastShortage"));
writeFileSync(root+"audio-probe.mjs",bench);
