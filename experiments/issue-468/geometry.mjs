// SPDX-License-Identifier: MIT
// Test the first frame after canvas resizing separately from the first
// frame after an input. Duplicate 224 lines at integer nearest-neighbour
// scale only in the additional Clean surface experiment.
import {readFileSync,writeFileSync} from "node:fs";
const root="target/445/flow468/";
const display=readFileSync(root+"web/display.js","utf8");
const doubled=display.replace("height=native?last.h:view.height;",
  "height=native?(last.h===224?448:last.h):view.height;");
if(display===doubled) throw Error("display drift");
writeFileSync(root+"web/tall.js",doubled);
const bench=readFileSync(root+"scripts/benchmark-player.mjs","utf8");
const js=bench.replace("// Unpaced still renders",`
  if(values.resident.includes("tall"))
    assets.set("/display.js",await readFile(web+"/tall.js"));
  // Unpaced still renders`)
  .replace("const offset=fields-inputWindow.begin;", "const offset=fields-inputWindow.begin-inputWindow.shift;")
  .replace("inputWindow:process.env.INPUT445?{begin:", "inputWindow:process.env.INPUT445?{shift:Number(label.startsWith('shift-')),begin:");
if(!js.includes("inputWindow.shift") || !js.includes("tall.js")) throw Error("benchmark drift");
writeFileSync(root+"scripts/geometry.mjs",js);
