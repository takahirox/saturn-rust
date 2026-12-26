// SPDX-License-Identifier: MIT
import {readFileSync,writeFileSync} from "node:fs";
import {measurePCM} from "./pcm.mjs";
const path="target/445/flow/scripts/benchmark-player.mjs";
const js=readFileSync(path,"utf8")
  .replace('startsWith(origin + "/"', 'startsWith((page.testOrigin??origin) + "/"')
  .replace("const direct=!",`if(process.env.LARGE466){
    const {inject}=await import("../../../../experiments/issue-466/inject.mjs");
    inject(assets,Number(process.env.LARGE466));
  }
  const direct=!`)
  .replace(/if \(location.search.includes\("delay"\)\) \{[\s\S]*?\n    \}/,
    `if (location.search.includes("delay") || inputWindow)
      (${measurePCM})(state, m.client, location.search.includes("delay"));`)
  .replace("if (packet.stats) packet.stats.sequence=packet.sequence;", `
        if (state.pcm) state.pcm[packet.sequence].clocks=packet.clocks;
        $&`)
  .replace("inputs:s.inputs,", "pcm:s.pcm,inputs:s.inputs,")
  // Trace geometry is sampled once. Mixed alternates 224 and 448 lines,
  // so row 8 at the final scale could land outside a 16-line marker.
  .replace("events,inputWindow,held,traceOnly", "events,inputWindow,held,traceOnly,mixed")
  .replace("{events,traceOnly:", '{events,mixed:label.includes("-mixed-"),traceOnly:')
  .replace("r.height/canvas.height", "r.height/(mixed?448:canvas.height)")
  .replace("event.field=fields;", "event.field=fields; event.seq=packet.sequence; event.local=event.start-performance.timeOrigin;")
  .replace('f.deepRows,f.hop','f.deepRows,f.hop,f.streamBytes,f.streamMs,f.streamImage,f.bankCopy')
  .replace('await page.locator("#disc").setInputFiles([values.disc,...(values.track ?? [])].map(file=>resolve(file)));',`
    const media=[values.disc,...(values.track ?? [])];
    await page.locator("#disc").setInputFiles(process.env.PHONE?
      await Promise.all(media.map(async file=>({name:file.split("/").pop(),mimeType:"application/octet-stream",buffer:await readFile(file)}))):
      media.map(file=>resolve(file)));`)
  .replace('.selectOption(values["display-filter"])','.selectOption(values["display-filter"],{force:!!process.env.PHONE})')
  .replaceAll('await playback.click();','if(process.env.PHONE) await playback.evaluate(button=>{const audio=playbackMeasurement.app.audio; if(!audio.context) void audio.enable(); button.click()}); else await playback.click();');
if (!js.includes("mixed:label") || !js.includes("mixed?448") ||
    !js.includes("state.pcm[packet.sequence].clocks") || !js.includes("observePort") ||
    !js.includes("pcm:s.pcm") || js.includes("await audio(packet)"))
  throw Error("measurement hook drift");
writeFileSync(path,js);
