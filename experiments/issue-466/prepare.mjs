// SPDX-License-Identifier: MIT
import {readFileSync,writeFileSync} from "node:fs";
const path="target/445/flow/scripts/benchmark-player.mjs";
const js=readFileSync(path,"utf8")
  .replace('startsWith(origin + "/"', 'startsWith((page.testOrigin??origin) + "/"')
  .replace("const direct=!",`if(process.env.LARGE466){
    const {inject}=await import("../../../../experiments/issue-466/inject.mjs");
    inject(assets,Number(process.env.LARGE466));
  }
  const direct=!`)
  .replace("event.field=fields;", "event.field=fields; event.seq=packet.sequence; event.local=event.start-performance.timeOrigin;")
  .replace('f.deepRows,f.hop','f.deepRows,f.hop,f.streamBytes,f.streamMs,f.streamImage,f.bankCopy')
  .replace('await page.locator("#disc").setInputFiles([values.disc,...(values.track ?? [])].map(file=>resolve(file)));',`
    const media=[values.disc,...(values.track ?? [])];
    await page.locator("#disc").setInputFiles(process.env.PHONE?
      await Promise.all(media.map(async file=>({name:file.split("/").pop(),mimeType:"application/octet-stream",buffer:await readFile(file)}))):
      media.map(file=>resolve(file)));`)
  .replace('.selectOption(values["display-filter"])','.selectOption(values["display-filter"],{force:!!process.env.PHONE})')
  .replaceAll('await playback.click();','if(process.env.PHONE) await playback.evaluate(button=>{const audio=playbackMeasurement.app.audio; if(!audio.context) void audio.enable(); button.click()}); else await playback.click();');
writeFileSync(path,js);
