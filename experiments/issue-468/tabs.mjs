// SPDX-License-Identifier: MIT
// Playwright 1.58 enables focus emulation on its own session. An unrelated
// CDP session cannot turn it off. Disable it on the originating session,
// for this standalone probe only. No synthetic DOM events.
import {createRequire} from "node:module";
const require=createRequire(import.meta.url);
require("playwright");
const {CRSession}=require("../../node_modules/playwright-core/lib/server/chromium/crConnection.js");
const send=CRSession.prototype.send;
CRSession.prototype.send=function(method,params){
  if(method==="Emulation.setFocusEmulationEnabled") params={enabled:false};
  return send.call(this,method,params);
};
process.argv[2]="lifecycle";
await import("./probe.mjs");
