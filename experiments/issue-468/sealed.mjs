// SPDX-License-Identifier: MIT
// After probe.mjs differential. Hold each actual field across the next
// replay (including state replacements) before realizing it on the CPU.
import {readFileSync,writeFileSync} from "node:fs";
const source=readFileSync("target/445/differential.mjs","utf8");
const js=source.replace("let fields=0,active=0;",`
  let pending,checked=0,rows=0,replaced=0;
  function verify(){
    if(!pending) return;
    equal(pending.image.pixels(),pending.screen,pending.label+" pinned image");
    pending.image.free();
    checked++;
  }
  $&`).replace("if(i%11===2) {",`
    // Both the checkpoint check and owner replacement call save_state(),
    // which resolves completed rows just like framebuffer().
    o.v.exact_rows(true);
    o.v.resident_field(false);
    const count=o.v.row_counts()[4];
    o.imageSlot=o.v.freeze_output(i>0);
    assert.equal(o.imageSlot.resident_rows(),count,label+" retained rows");
    rows+=count;
    if(count) {
      active++;
      if(i%9===4) replaced++;
    }
    $&`).replace(`o.v.exact_rows(true);
          o.v.resident_field(false);
          if(o.v.row_counts()[4]) active++;`, "")
  // On a replacement field compare the image to software *before* both
  // presenters lose their history. Keep the live post-restore comparison.
  .replace("o.state=o.cpu.save_state();",`
          if(o===owners[0]) o.before=o.v.presentation();
          $&`)
  .replace('equal(a.v.presentation(),b.v.presentation(),label+" screen");',`
      const screen=a.v.presentation();
      equal(screen,b.v.presentation(),label+" screen");
      verify();
      pending={image:b.imageSlot,screen:i%9===4?a.before:screen,label};`)
  .replace("console.log({name,fields,active});",`
    verify();
    assert.equal(checked,fields);
    if(fast) assert(rows>0 && replaced>0,name);
    console.log(JSON.stringify({name,fields,active,checked,rows,replaced}));`);
if(!js.includes("flow468/target") || !js.includes("freeze_output") || js.includes("if(o.v.row_counts()[4])")
    || !js.includes("o.before=") || !js.includes("pending={image:")) throw Error("differential drift");
writeFileSync("target/445/pinned.mjs",js);
await import("../../target/445/pinned.mjs");
