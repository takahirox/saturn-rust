// SPDX-License-Identifier: MIT
// Use identical probes in every arm. Retain per-field costs for the
// three injections, which aggregate quantiles can otherwise obscure.
import {readFileSync,writeFileSync} from "node:fs";
const path="target/445/flow468/scripts/benchmark-player.mjs";
const source=readFileSync(path,"utf8");
const js=source.replace("f.streamImage,f.bankCopy",`f.streamImage,f.bankCopy,
        f.replayMs,f.pack,f.reserve,f.waitOpportunity,f.stagingCopy,f.commands,
        f.validation,f.completion,f.submit,f.acquire,f.upload,f.fieldMs,f.retries`)
  .replace('if (location.search.includes("delay") || inputWindow)',
    'if (location.search.includes("delay") || inputWindow || location.search.includes("pcm"))')
  .replace('+(process.env.DELAY449?"delay":"")',
    '+(process.env.DELAY449?"delay":process.env.PCM468?"pcm":"")');
if(!js.includes("f.reserve") || !js.includes("process.env.PCM468")) throw Error("benchmark drift");
writeFileSync(path,js);
const diag=js.replace("// Unpaced still renders",`
  (await import("../../../../experiments/issue-468/breakdown.mjs")).instrument(assets);
  // Unpaced still renders`)
  .replace("f.fieldMs,f.retries]","f.fieldMs,f.retries,f.cost]");
writeFileSync(path.replace("benchmark-player","breakdown"),diag);
