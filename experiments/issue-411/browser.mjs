// Use the real client, owner FIFOs and presentation credits. Compare the
// continuous PCM stream including any backlog at settlement, not packets
// whose lengths can depend on when the remote owner replied.
import { chromium } from "playwright";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { once } from "node:events";
import assert from "node:assert/strict";

const assets = new Map();
for (const name of ["playback-client", "playback-worker", "sound-worker", "sound-client",
  "video-render-client", "video-worker", "console-saves"]) {
  assets.set(name+".js",readFileSync("web/"+name+".js","utf8"));
}
for (const file of ["saturn_rust.js","saturn_rust_bg.wasm"]) {
  assets.set("pkg/"+file,readFileSync("web/pkg/"+file));
}
const guests = ["cpu","av","poll","scsp-dma","slave-raster","sh7604","dual-sh2","video-writes"];
for (const name of guests) assets.set(name+".bin", readFileSync("target/411/"+name+".bin"));
const candidate = readFileSync("target/411/B.js","utf8");
const server = createServer((req,res) => {
  const [,arm,key] = req.url.match(/^\/(fixed|graph|late|lost|fault)\/(.*)$/) ?? [];
  if (key === "") return res.end("<!doctype html><title>411</title>");
  let bytes = assets.get(key);
  if (!bytes) return res.writeHead(404).end();
  if (key === "sound-client.js" && !["fixed","lost"].includes(arm)) bytes = candidate;
  if (key === "video-worker.js" && arm === "late") {
    bytes = bytes.replace("chain.then(() => {",
      "chain.then(async () => { await new Promise(r => setTimeout(r, 2));");
  }
  if (key === "sound-worker.js" && ["lost","fault"].includes(arm)) {
    bytes = bytes.replace("remote.receive(data.records);",
      `if (data.records.length === ${arm === "lost" ? 9 : 27}) throw Error("lost batch"); remote.receive(data.records);`);
  }
  if (key === "playback-worker.js") {
    bytes = bytes.replace('case "inspect": await stop(); return snapshot();', `
      case "inspect": {
        await stop();
        const remaining = machine.audio_samples(8192);
        const board = machine.save_state();
        const image = await video.state("capture", {boundary: machine.video_boundary()});
        return {state:snapshot(), remaining, board, image:image.bytes, failed:!!sound.remoteFailure};
      }`);
  }
  res.setHeader("Content-Type",key.endsWith("wasm") ? "application/wasm"
    : key.endsWith("js") ? "text/javascript" : "application/octet-stream");
  res.end(bytes);
});
server.listen(0,"127.0.0.1");
await once(server,"listening");
const browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL});
try {
  const reference = new Map();
  for (const arm of ["fixed","graph","late","lost","fault"]) {
    const page = await browser.newPage();
    await page.goto("http://127.0.0.1:"+server.address().port+"/"+arm+"/");
    for (const name of ["lost","fault"].includes(arm) ? ["av"] : guests) {
      const {failed,...result} = await page.evaluate(async name => {
        const { PlaybackClient } = await import("./playback-client.js");
        const rom = new Uint8Array(await (await fetch(name+".bin")).arrayBuffer());
        const audio = [], frames = [], clocks = [];
        const digest = async data => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",data))).join("-");
        const client = new PlaybackClient({directPresentation:true,
          onAudio: ({pcm}) => audio.push(...pcm),
          onFrame: ({pixels,fields,clocks:clock}) => {
            frames.push(digest(pixels));
            clocks.push([fields,clock]);
          }});
        try {
          await client.reset({mode:"bios",rom});
          await client.advance(6,{inspect:false});
          const {state,remaining,board,image,failed} = await client.inspect();
          audio.push(...remaining);
          if (frames.length !== 6 || state.pendingFrames || state.audioDropped !== "0") throw Error(name);
          return {failed,clocks,pixels:await Promise.all(frames),pcm:await digest(Int16Array.from(audio)),
            samples:audio.length/2,board:await digest(board),image:await digest(image)};
        } finally { client.close(); }
      },name);
      assert.equal(failed,["lost","fault"].includes(arm));
      if (arm === "fixed") reference.set(name,result);
      else if (arm === "lost") {
        const {board,...visible} = result;
        const {board:healthy,...expected} = reference.get(name);
        assert.deepEqual(visible,expected);
        console.log("fixed fallback matches healthy board bytes",board === healthy);
        reference.set("lost",result);
      } else assert.deepEqual(result,reference.get(arm==="fault" ? "lost" : name),arm+" "+name);
      console.log(arm,name,result.samples,failed);
    }
    await page.close();
  }
} finally {
  await browser.close();
  server.close();
}
