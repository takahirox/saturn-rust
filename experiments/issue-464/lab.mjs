// SPDX-License-Identifier: MIT
import {createServer} from "node:http";
import {readFileSync} from "node:fs";
import {chromium,firefox,webkit} from "playwright";
const script = readFileSync(new URL("lab.js",import.meta.url));
const server = createServer((req,res) => {
  const js = req.url === "/lab.js";
  res.setHeader("Content-Type",js?"text/javascript":"text/html");
  res.end(js ? script : '<canvas width="96" height="64"></canvas><script src="/lab.js"></script>');
});
await new Promise(resolve => server.listen(0,"127.0.0.1",resolve));
for (const [engine,api] of Object.entries({chromium,firefox,webkit})) {
  if (process.argv.length>2 && !process.argv.includes(engine)) continue;
  let browser;
  try {
    browser = await api.launch(engine==="chromium"?{channel:"chrome",args:["--enable-gpu"]}:{executablePath:process.env[engine.toUpperCase()]});
    for (const topology of ["nested","direct","page"]) {
      for (const policy of ["immediate","raf"]) {
        for (const hz of [50,60]) for (const burst of [false,true]) {
          const page = await browser.newPage();
          const opts = {engine,version:browser.version(),topology,policy,hz,burst};
          if (process.env.SILENT464) opts.silent=true;
          await page.goto("http://127.0.0.1:"+server.address().port);
          const data = await page.evaluate(o=>window.trial(o),opts).catch(e=>({error:e.message}));
          console.log(JSON.stringify({...opts,...data}));
          await page.close();
          if (data.error) break;
        }
      }
    }
  } catch (e) { console.log(JSON.stringify({engine,error:e.message.split("\n")[0].replace(process.env.HOME,"~")})); }
  finally { await browser?.close(); }
}
server.close();
