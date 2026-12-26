// SPDX-License-Identifier: MIT
// After probe.mjs differential. Hold each actual field across the next
// replay (including state replacements) before realizing it on the CPU.
import {readFileSync,writeFileSync} from "node:fs";
const path="target/445/differential.mjs";
const source=readFileSync(path,"utf8");
const js=source.replace("let fields=0,active=0;",`
  let pending,checked=0;
  function verify(){
    if(!pending) return;
    equal(pending.image.pixels(),pending.screen,pending.label+" pinned image");
    pending.image.free();
    checked++;
  }
  $&`).replace('equal(a.v.presentation(),b.v.presentation(),label+" screen");',`
      const image=b.v.freeze_output(i>0);
      const screen=a.v.presentation();
      equal(screen,b.v.presentation(),label+" screen");
      verify();
      pending={image,screen,label};`)
  .replace("console.log({name,fields,active});",`
    verify();
    assert.equal(checked,fields);
    console.log({name,fields,active,checked});`);
if(!js.includes("flow468/target") || !js.includes("freeze_output")) throw Error("differential drift");
writeFileSync("target/445/pinned.mjs",js);
await import("../../target/445/pinned.mjs");
