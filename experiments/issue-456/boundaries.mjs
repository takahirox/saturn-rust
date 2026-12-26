// SPDX-License-Identifier: MIT
// Exercise real player Workers and the manual save store outside timing runs.
import assert from "node:assert/strict";
import {createHash} from "node:crypto";
import {once} from "node:events";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import {chromium} from "playwright";

const browser=await chromium.launch({channel:"chrome",args:["--enable-gpu"]});
const digest=bytes=>createHash("sha256").update(bytes).digest("hex");

async function player(tree,guest,probe) {
  const ring=tree==="next";
  const mode=probe===cancel?"rowsrotdeltaringcheck":"rowsrotdeltaring";
  const root="target/445/"+tree;
  const server=createServer(async(req,res)=>{
    const file=new URL(req.url,"http://localhost").pathname.slice(1)||"index.html";
    if(!/^(pkg\/)?[\w.-]+$/.test(file)||file==="service-worker.js") return res.writeHead(404).end();
    try {
      const bytes=await readFile(root+(file.startsWith("pkg/")?"/target/409/":"/web/")+file);
      res.setHeader("Content-Type",file.endsWith(".wasm")?"application/wasm":
        file.endsWith(".js")?"text/javascript":file.endsWith(".css")?"text/css":"text/html");
      if(ring && ["playback-client.js","playback-worker.js","video-worker.js"].includes(file))
        res.write("self.directTest="+JSON.stringify(mode)+";\n");
      if(probe===cancel && file==="video-worker.js") res.write(`
        const channel=new BroadcastChannel("ring");
        const release=Promise.withResolvers();
        channel.onmessage=()=>release.resolve();
        const fence=GPUQueue.prototype.onSubmittedWorkDone;
        GPUQueue.prototype.onSubmittedWorkDone=function(){
          const done=fence.call(this);
          channel.postMessage("submitted");
          return Promise.all([done,release.promise]);
        };\n`);
      if(probe===cancel && file==="worker.js"){
        const code=bytes.toString();
        assert(code.includes("s.cancelled=1;"));
        return res.end(code.replace("s.cancelled=1;", `
          s.cancelled=1;
          new BroadcastChannel("ring").postMessage({occupied:slots.filter(Boolean).length});
        `));
      }
      res.end(bytes);
    } catch {res.writeHead(404).end()}
  });
  server.listen(0,"127.0.0.1");
  await once(server,"listening");
  const page=await browser.newPage();
  const errors=[];
  page.on("pageerror",e=>errors.push(e.message));
  try {
    await page.goto("http://127.0.0.1:"+server.address().port);
    await page.waitForFunction(()=>document.querySelector("#status").textContent==="Ready");
    await page.locator("#disc").setInputFiles("target/409/"+guest+".iso");
    await page.waitForFunction(()=>!document.querySelector("#play").disabled);
    await page.locator("#display-filter").selectOption("clean");
    // Align Clean pixels exactly and keep the stage unobscured in Debug.
    await page.evaluate(()=>document.querySelector(".display-surround").style.cssText=
      "position:fixed;left:0;top:0;width:320px;height:448px;z-index:100");
    await page.evaluate(async()=>{
      const {emulator:m}=await import("./app.js");
      self.m=m;
      // The first debugger step otherwise samples a different host RTC per arm.
      document.querySelector("#sync-startup").checked=false;
      self.hash=async bytes=>Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",bytes)),
        b=>b.toString(16).padStart(2,"0")).join("");
      const draw=m.client.onFrame;
      self.received=[];
      m.client.onFrame=p=>{
        draw(p);
        self.received.push([p.sequence,p.epoch,p.fields,!!p.direct,p.stats?.updated,p.stats?.reuse??0]);
      };
    });
    const result=await probe(page,ring);
    assert.deepEqual(errors,[]);
    return result;
  } finally {await page.close(); server.close()}
}

async function observe(page,ring){
  const samples=[];
  const shot=()=>page.locator(ring?"#direct":"#screen").screenshot();
  await page.evaluate(async()=>{
    self.samples=[];
    const audio=m.client.onAudio;
    m.client.onAudio=p=>{
      self.samples.push(p.pcm.slice());
      return audio(p);
    };
    for(let i=0;i<10;i++) await m.client.advance(8);
    document.querySelector("#view-debug").click();
  });
  await page.waitForFunction(()=>document.querySelector("#main").getAttribute("aria-busy")==="false");
  for(const phase of ["save","step","restore","resume"]){
    const result=await page.evaluate(async phase=>{
      let restored,step;
      if(phase==="step"){
        const before=m.state.instructions;
        document.querySelector("#step").click();
        while(document.querySelector("#main").getAttribute("aria-busy")==="true")
          await new Promise(requestAnimationFrame);
        if(!(m.state.instructions>before)) throw Error("debugger did not advance");
        step={view:(await m.client.call("view")).view,framebuffer:await hash(await m.framebuffer()),
          registers:document.querySelector("#registers").textContent,
          special:document.querySelector("#special").textContent};
        await m.client.advance(3);
      }
      if(phase==="restore"){
        const loaded=await m.saveState("load",{id:self.saved});
        restored=await hash(loaded.pixels);
        await m.client.advance(1);
      }
      if(phase==="resume") await m.client.advance(6);
      const pixels=await m.framebuffer();
      // The Sound Worker can deliver PCM after the last field packet.
      // Join that tail before comparing both the stream and the save.
      self.samples.push(await m.audio_samples(8192));
      const pcm=await new Blob(self.samples).arrayBuffer();
      self.samples=[];
      const {id}=await m.saveState("save",{id:""});
      if(phase==="save") self.saved=id;
      const entry=(await m.saveState("list")).current.find(item=>item.id===id);
      const blob=await m.saveState("export",{id});
      const bytes=await blob.arrayBuffer();
      const end=new DataView(bytes).getUint32(8)+12;
      const {view}=await m.client.call("view");
      const [sequence,epoch,fields,direct,updated,reuse]=self.received.at(-1);
      // Compare the actual stored thumbnail to the paused debugger pixels too.
      for(let i=0;i<160*120;i++){
        const x=Math.floor((i%160)*view.width/160), y=Math.floor(Math.floor(i/160)*view.height/120);
        for(let k=0;k<4;k++)
          if(entry.preview[4*i+k]!==pixels[4*(y*view.width+x)+k]) throw Error("wrong preview");
      }
      return {phase,sequence,epoch,fields,direct,updated,reuse,restored,step,
        pcm:await hash(pcm),pcmBytes:pcm.byteLength,framebuffer:await hash(pixels),preview:await hash(entry.preview),
        board:await hash(bytes.slice(12,end)),renderer:await hash(bytes.slice(end,-32)),view,
        registers:document.querySelector("#registers").textContent,
        special:document.querySelector("#special").textContent,
        memory:await m.read_long(0x06002000)};
    },phase);
    assert.equal(result.direct,ring);
    assert(result.registers.length && result.special.length);
    assert.equal(result.fields,result.view.frames);
    if(phase==="restore"){
      assert.equal(result.restored,samples[0].framebuffer);
      assert.equal(result.epoch,samples[0].epoch+1);
      if(ring) assert(result.updated>0 && !result.reuse);
    }
    const full=await shot();
    samples.push({...result,png:digest(full)});
    if(phase==="resume" && result.view.height===448){
      // Also retain the exact 2:1 downscale as a separate negative control.
      await page.evaluate(async()=>{
        document.querySelector(".display-surround").style.height="224px";
        for(let i=0;i<6;i++) await new Promise(requestAnimationFrame);
      });
      const half=await shot();
      const rows=await page.evaluate(async ([full,half])=>{
        async function decode(bytes,height){
          const bitmap=await createImageBitmap(new Blob([bytes],{type:"image/png"}));
          if(bitmap.width!==320 || bitmap.height!==height) throw Error("wrong screenshot geometry");
          const ctx=new OffscreenCanvas(320,height).getContext("2d");
          ctx.drawImage(bitmap,0,0);
          return ctx.getImageData(0,0,320,height).data;
        }
        const source=await decode(full,448),scaled=await decode(half,224);
        return [0,1].map(parity=>scaled.reduce((n,v,i)=>
          n+Number(v!==source[i+(Math.floor(i/1280)+parity)*1280]),0));
      },[new Uint8Array(full),new Uint8Array(half)]);
      samples.at(-1).half={png:digest(half),differentBytesByParity:rows};
    }
  }
  assert(new Set(samples.map(s=>s.png)).size>1);
  return samples;
}

async function cancel(page){
  return page.evaluate(async()=>{
    const c=m.client, port=c.presentationPort, channel=new BroadcastChannel("ring");
    const held=Promise.withResolvers(), waiting=Promise.withResolvers();
    const blocked=Promise.withResolvers(), second=Promise.withResolvers();
    const credits=[],audio=[],requests=[],retired=[],admissions=[],checked=[];
    const draw=c.onFrame;
    c.onFrame=p=>{
      const {width,height,output,filter}=p.output;
      if(filter!=="clean" || !output.length) throw Error("missing retained output");
      for(let i=0;i<output.length;i++){
        const x=(i>>2)%width,y=Math.floor((i>>2)/width);
        const u=Math.floor((x+.5)*p.width/width),v=Math.floor((y+.5)*p.height/height);
        if(output[i]!==p.oracle[4*(v*p.width+u)+(i%4)]) throw Error("post-reset pixel mismatch");
      }
      checked.push(p.sequence);
      draw(p);
    };
    let submissions=0;
    const cancelled=Promise.withResolvers();
    channel.onmessage=({data})=>{
      if(data==="submitted"){submissions++;held.resolve()}
      else cancelled.resolve(data.occupied);
    };
    const post=c.worker.postMessage.bind(c.worker);
    c.worker.postMessage=(p,...args)=>{
      if(p.type==="presented") credits.push(p.sequence);
      return post(p,...args);
    };
    const send=port.postMessage.bind(port);
    port.postMessage=p=>{
      if(p.type==="admit") admissions.push(p.sequence);
      send(p);
    };
    const receive=port.onmessage;
    port.onmessage=event=>{
      const p=event.data;
      if(p.type==="request"){
        requests.push(p.sequence);
        if(p.sequence===1) return second.resolve(p);
        // Race the old reply against an actual request in the new epoch.
        if(p.sequence===2) send({...pending,type:"tick",tick:performance.now()});
      }
      if(p.type==="frame") retired.push([p.sequence,p.stats.completed??0,p.stats.cancelled??0]);
      receive(event);
    };
    const accept=c.onAudio;
    c.onAudio=async p=>{
      audio.push(p.sequence);
      if(p.sequence===1){waiting.resolve();await blocked.promise}
      await accept(p);
    };
    const first=c.advance(2);
    await Promise.all([held.promise,waiting.promise]);
    if(credits.length || admissions.length!==1 || self.received.length) throw Error("early release");
    blocked.resolve();
    const pending=await second.promise;
    // Both slots are occupied. Reset must wake the unscheduled second
    // slot and wait for the first field's real completion notification.
    const reset=c.reset({mode:"disc"});
    if(!document.querySelector("#direct").hidden || credits.length) throw Error("stale visibility");
    const occupied=await cancelled.promise;
    if(credits.length || retired.length) throw Error("cancel overtook submitted work");
    channel.postMessage("release");
    const [drained]=await Promise.all([first,reset]);
    if(self.received.length || credits.length!==2 || submissions!==1) throw Error("cancel failed");
    const next=await c.advance(2);
    const info=await c.inspect();
    const visible=!document.querySelector("#direct").hidden;
    return {occupied,checked,admissions,audio,requests,retired,credits,callbacks:self.received,visible,
      peak:drained.peakPendingFrames,pending:[drained.pendingFrames,next.pendingFrames,info.pendingRenderFrames]};
  });
}

const timeout=setTimeout(()=>void browser.close(),120000);
try {
  if(process.argv[2]!=="observe"){
    const r=await player("next","sparse",cancel);
    for(const key of ["admissions","audio","requests","credits"]) assert.deepEqual(r[key],[0,1,2,3]);
    assert.deepEqual(r.retired.slice(0,2),[[0,1,0],[1,0,1]]);
    assert.deepEqual(r.callbacks.map(p=>p[0]),[2,3]);
    assert.deepEqual(r.checked,[2,3]);
    assert(r.callbacks.every(p=>p[3]) && r.callbacks[0][4]>0 && r.visible);
    assert.equal(r.callbacks[1][5],1);
    assert.equal(r.occupied,2);
    assert.equal(r.peak,2);
    assert.deepEqual(r.pending,[0,0,0]);
    console.log(JSON.stringify({browser:browser.version(),cancel:r}));
  }
  if(process.argv[2]!=="cancel") for(const guest of ["sparse","parity"]){
    const stock=await player("stock",guest,observe);
    const next=await player("next",guest,observe);
    const common=({direct,updated,reuse,half,...sample})=>sample;
    assert.deepEqual(next.map(common),stock.map(common));
    const a=stock.at(-1).half,b=next.at(-1).half;
    if(guest==="parity") assert(a && b);
    const downscale=a && {stock:a,ring:b,equal:a.png===b.png};
    const writes=next.map(({updated,reuse})=>[updated,reuse]);
    console.log(JSON.stringify({guest,matched:next.map(common),writes,downscale}));
  }
} finally {clearTimeout(timeout);await browser.close()}
