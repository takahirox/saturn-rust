// SPDX-License-Identifier: MIT
// Use the real page, Machine and Video Workers. Only the Video Worker
// controls the fault point or holds the last queue notification.
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {chromium} from "playwright";

const mode="rowsrotdeltanewindexbatcharenabyteearlyfusenativerecoverstagepagesleancolorsolophase";
function instrument(file, code, test) {
  if (test==="view") {
    if (file==="display.js") return code.replace("await done;", `
      if(redraw && self.release && !self.retired) throw Error("premature redraw");
      if(sequence===23){
        self.release=Promise.withResolvers();
        self.postMessage("held");
        await Promise.all([done,self.release.promise]);
      } else await done;`)
      .replace("s.completed=1;", `$&
        if(redraw && self.release) self.postMessage("redrawn "+view.filter);`);
    if (file==="worker.js") return code.replace("view=data.view;", `$&
      if(view.filter==="s-video") self.release?.resolve();`)
      .replace("port.postMessage(packet,transfer);", `$&
        if(packet.sequence===23) self.retired=true;`);
  } else if (file==="video-worker.js") {
    // Leave the presentation port alive. Drop both frame receipts and
    // close on the second marker, or close during an actual save capture.
    return code.replace("machine.onmessage = ({ data }) => {", `$&
      if(${test==="play"} && data.presentation?.sequence===24) return;
      if(${test==="play" ? 'data.presentation?.sequence===25' :
          'data.type==="state" && data.action==="capture"'}){
        machine.close();
        self.postMessage("closed");
        return;
      }`);
  } else if (test==="silent" && file==="video-render-client.js") {
    // Also exercise hosts that do not notify the peer of disconnection.
    return code.replace(/link\.addEventListener\("close".*;/, "");
  }
  return code;
}

async function exercise(test) {
  const {emulator:m}=await import("./app.js");
  const client=m.client, events=[], frames=[], credits=[], errors=[];
  const before=await m.export_backup_ram();
  const post=client.worker.postMessage.bind(client.worker), draw=client.onFrame;
  client.worker.postMessage=(message,...args)=>{
    if(message.type==="presented") credits.push(message.sequence);
    return post(message,...args);
  };
  client.onFrame=p=>{frames.push(p.sequence); draw(p)};
  const failed=Promise.withResolvers(), observed=Promise.withResolvers();
  client.onError=e=>{errors.push(e.message);failed.resolve()};
  client.video.onmessage=({data})=>{
    events.push(data);
    if(data==="held"){
      const selector=document.querySelector("#display-filter");
      for(const filter of ["rgb","s-video"]){
        selector.value=filter;
        selector.dispatchEvent(new Event("change",{bubbles:true}));
      }
    } else observed.resolve();
  };
  for(let i=0;i<2;i++) await client.advance(8);
  const start=performance.now();
  await client.advance(8);
  let rejected;
  if(test==="play") await client.play({paced:false});
  else if(test!=="view"){
    try { await m.saveState("save",{id:""}); }
    catch(error) { rejected=error.message; }
  }
  await observed.promise;
  if(test!=="view") await failed.promise;
  const ms=performance.now()-start;
  const after=await m.export_backup_ram();
  const info=await client.inspect();
  return {test,events,frames,credits,errors,rejected,ms,peak:info.peakPendingFrames,
    pending:[info.pendingFrames,info.pendingRenderFrames],bytes:after.length,
    equal:before.length===after.length && before.every((v,i)=>v===after[i])};
}

const browser=await chromium.launch({channel:"chrome",args:["--enable-gpu"]});
try {
  for(const [tree,test] of [["stage","view"],["bank","view"],["stage","save"],
                            ["stage","play"],["stage","silent"]]){
    const page=await browser.newPage();
    const timer=setTimeout(()=>void page.close(),20000);
    try {
      await page.route("http://localhost/**",async route=>{
        const file=new URL(route.request().url()).pathname.slice(1)||"index.html";
        if(!/^(pkg\/)?[\w.-]+$/.test(file)||file==="service-worker.js")
          return route.fulfill({status:404});
        const path="target/445/"+tree+(file.startsWith("pkg/")?"/target/409/":"/web/")+file;
        let body;
        try {body=await readFile(path)}
        catch {return route.fulfill({status:404})}
        if(file.endsWith(".js")){
          body=instrument(file,body.toString(),test);
          if(["playback-client.js","playback-worker.js","video-worker.js"].includes(file))
            body="self.directTest="+JSON.stringify(mode+(tree==="bank"?"bank":""))+";\n"+body;
        }
        await route.fulfill({body,contentType:file.endsWith(".wasm")?"application/wasm":
          file.endsWith(".js")?"text/javascript":file.endsWith(".css")?"text/css":"text/html"});
      });
      await page.goto("http://localhost/");
      await page.waitForFunction(()=>document.querySelector("#status").textContent==="Ready");
      await page.locator("#disc").setInputFiles("target/409/sparse.iso");
      await page.waitForFunction(()=>!document.querySelector("#play").disabled);
      await page.locator("#display-filter").selectOption("clean");
      const r=await page.evaluate(exercise,test);
      console.log(JSON.stringify({browser:browser.version(),tree,...r}));
      assert.deepEqual(r.frames,Array.from({length:24},(_,i)=>i));
      assert.deepEqual(r.credits,r.frames);
      assert.deepEqual(r.pending,[0,0]);
      assert(r.equal && r.bytes===32768 && r.peak===2);
      if(test==="view"){
        assert.deepEqual(r.events,["held","redrawn s-video"]);
        assert.deepEqual(r.errors,[]);
      } else {
        assert.deepEqual(r.events,["closed"]);
        assert.equal(r.errors.length,1);
        assert.match(r.errors[0],/Machine-to-Video port closed|Video timeout during capture|Presentation timeout at field 24/);
        if(test!=="play") assert.equal(r.rejected,r.errors[0]);
        if(test==="silent") assert.match(r.rejected,/Video timeout during capture/);
        assert(r.ms<7500);
      }
    } finally {
      clearTimeout(timer);
      await page.close();
    }
  }
} finally {await browser.close()}
