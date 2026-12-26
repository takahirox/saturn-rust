// SPDX-License-Identifier: MIT
// Probe existing Safari automation availability. Never enable it.
import {spawn} from "node:child_process";
import {createServer} from "node:http";
import {readFileSync} from "node:fs";
import {setTimeout as wait} from "node:timers/promises";
import {changes} from "./lab.mjs";
const script=changes(readFileSync("experiments/issue-464/lab.js","utf8"));
const server=createServer((req,res)=>{
  const js=req.url==="/lab.js";
  res.setHeader("Content-Type",js?"text/javascript":"text/html");
  res.end(js?script:'<canvas width="96" height="64"></canvas><script src="/lab.js"></script>');
});
await new Promise(resolve=>server.listen(0,"127.0.0.1",resolve));
const port=server.address().port;
let session;
const driver=spawn("safaridriver",["-p",String(port+1)],{stdio:"ignore"});
async function command(method,path,data){
  const response=await fetch("http://127.0.0.1:"+(port+1)+path,{
    method,headers:{"Content-Type":"application/json"},body:JSON.stringify(data),signal:AbortSignal.timeout(12000)});
  const {value}=await response.json();
  if(value?.error) throw Error(value.message);
  return value;
}
try {
  await wait(1200);
  if(driver.exitCode!==null) throw Error("driver exited");
  const {sessionId,capabilities}=await command("POST","/session",{capabilities:{alwaysMatch:{browserName:"safari"}}});
  session="/session/"+sessionId;
  const opts={engine:"Safari",version:capabilities.browserVersion,topology:"direct",policy:"deadline",hz:60,burst:false};
  await command("POST",session+"/url",{url:"http://127.0.0.1:"+port});
  const result=await command("POST",session+"/execute/async",{
    script:"window.trial(arguments[0]).then(arguments[1])",args:[opts]});
  console.log(JSON.stringify({...opts,...result}));
} catch(error){
  console.log(JSON.stringify({engine:"Safari",error:error.message.split("\n")[0].replaceAll(process.env.HOME,"~").slice(0,220)}));
} finally {
  if(session) await command("DELETE",session).catch(()=>{});
  driver.kill();
  server.close();
}
