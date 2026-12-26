// SPDX-License-Identifier: MIT
// Log actual lifecycle events separately from accepted automation commands.
import {readFileSync,writeFileSync} from "node:fs";
const source=readFileSync("experiments/issue-445/controls.mjs","utf8");
const variant=process.argv[2]??"tabs";
if (!["tabs","firefox","foreground","minimized"].includes(variant)) throw Error(variant);
const firefox=variant==="firefox";
for (const tree of ["stock","stage","bank"]) {
  const mode="rowsrotdeltanewindexbatcharenabyteearlyfusenativerecoverstagepagesleancolorsolophase"+
    (tree==="bank"?"bank":"");
  const file="target/445/lifecycle-"+tree+".mjs";
  const server=source.slice(0,source.indexOf('  await probe.locator("#play").click();'))
    .replace(/const browser=await chromium.launch.*/m,line=>firefox?
      'const browser=await (await import("playwright")).firefox.launch({executablePath:process.env.FIREFOX});':line)
    .replace("await browser.newPage()", "await (await browser.newContext()).newPage()")
    .replace('const mode=process.argv[2];','const mode="async";')
    .replace('mode==="on"?"base":"new"',JSON.stringify(tree))
    .replace('mode==="on"?"base":"refined"',JSON.stringify(tree))
    .replace('} else if(["playback-client.js"', '} else if('+String(tree!=="stock")+' && ["playback-client.js"')
    .replace('JSON.stringify(mode)',JSON.stringify(JSON.stringify(mode)));
  writeFileSync(file,server+`
  const events=[];
  probe.on("pageerror",error=>events.push(error.message));
  await probe.waitForFunction(()=>!document.querySelector("#play").disabled);
  await probe.evaluate(async()=>{
    const {emulator:m}=await import("./app.js");
    self.lifecycle={visibility:[],packets:[]};
    for (const type of ["visibilitychange","freeze","resume"])
      document.addEventListener(type,()=>lifecycle.visibility.push([type,document.visibilityState,lifecycle.packets.length]));
    const draw=m.client.onFrame;
    m.client.onFrame=packet=>{
      draw(packet);
      lifecycle.packets.push([packet.sequence,packet.fields,packet.epoch,!!packet.direct]);
    };
  });
  await probe.locator("#play").click();
  await probe.waitForFunction(()=>lifecycle.packets.length>=40);
  const session=${firefox}?null:await probe.context().newCDPSession(probe);
  const variant=${JSON.stringify(variant)};
  let cover, windowId;
  if (variant!=="foreground") {
    await session?.send("Emulation.setFocusEmulationEnabled",{enabled:false});
    if (variant==="minimized") {
      ({windowId}=await session.send("Browser.getWindowForTarget"));
      await session.send("Browser.setWindowBounds",{windowId,bounds:{windowState:"minimized"}});
    } else {
      cover=await probe.context().newPage();
      await cover.bringToFront();
    }
    await new Promise(resolve=>setTimeout(resolve,150));
  }
  await session?.send("Page.setWebLifecycleState",{state:"frozen"});
  await new Promise(resolve=>setTimeout(resolve,250));
  await session?.send("Page.setWebLifecycleState",{state:"active"});
  if (variant==="minimized")
    await session.send("Browser.setWindowBounds",{windowId,bounds:{windowState:"normal"}});
  await cover?.close();
  await probe.bringToFront();
  await probe.waitForFunction(()=>lifecycle.packets.length>=75,undefined,{timeout:10000});
  await probe.locator("#play").click();
  await probe.waitForFunction(()=>document.getElementById("main").getAttribute("aria-busy")!=="true");
  const data=await probe.evaluate(()=>lifecycle);
  console.log(JSON.stringify({tree:"${tree}",browser:browser.version(),events,...data}));
  assert(!events.length);
  assert(data.packets.every(([seq,field,,direct],i)=>direct===${tree!=="stock"} &&
    (!i || (seq===data.packets[i-1][0]+1 && field===data.packets[i-1][1]+1))));
} finally { await browser.close(); server.close(); }
`);
  await import("../../"+file);
}
