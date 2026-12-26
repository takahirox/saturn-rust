// SPDX-License-Identifier: MIT
// Diagnostic windows only. Queue order allows reuse of the resolve buffer,
// but a host-mapped result must stay with its generation until unmap.
import {readFileSync,writeFileSync} from "node:fs";
const root="target/445/lab/scripts/";
const hooks=`
  function modify(file, apply) {
    assets.set(file,Buffer.from(apply(assets.get(file).toString())));
  }
  modify("/worker.js",s=>s.replace(' || mode.includes("timestamps")',''));
  modify("/display.js",s=>s
    .replace('const result = timed && device.createBuffer({size:64,usage:GPUBufferUsage.MAP_READ|GPUBufferUsage.COPY_DST});',
      'const pool=Array.from({length:2},()=>device.createBuffer({size:64,usage:GPUBufferUsage.MAP_READ|GPUBufferUsage.COPY_DST}));')
    .replace('const a=adapter.info;', 'const result=pool[sequence%2]; const a=adapter.info;')
    .replace('const done=submit(encoder,s);','s.drawBegin=performance.timeOrigin+now(); const done=submit(encoder,s);')
    .replace('s.drawMs=Number(d-c)/1e6;', 's.drawMs=Number(d-c)/1e6; s.gpuDraw=[Number(c)/1e6,Number(d)/1e6]; if(s.dirty) s.gpuPrivate=[Number(a)/1e6,Number(b)/1e6];'));
`;
const bench=readFileSync(root+"benchmark-player.mjs","utf8")
  .replace('} else if (values.resident !== "off") {',hooks+'} else if (values.resident !== "off") {')
  .replace('f.preparing])','f.preparing,f.fieldMs,f.drawBegin-performance.timeOrigin,f.gpuPrivate,f.gpuDraw])');
writeFileSync(root+"profile.mjs",bench);
