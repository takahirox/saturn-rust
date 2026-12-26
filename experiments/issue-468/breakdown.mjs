// SPDX-License-Identifier: MIT
// Separate diagnostic only. Each interval includes nested calls.
export function instrument(assets) {
  function edit(name, ...changes) {
    let js=assets.get(name).toString();
    for(const [before,after] of changes){
      if(!js.includes(before)) throw Error("profile hook drift "+name+" "+before);
      js=js.replace(before,after);
    }
    assets.set(name,Buffer.from(js));
  }
  edit("/video-render-client.js",
    ["const owned = bytes.slice();","const start468=performance.now(); $&"],
    ['type: "chunk",','type: "chunk", senderCopy:performance.now()-start468,']);
  edit("/video-worker.js",
    ["receivedBytes += data.bytes.byteLength;",`$&
      const cost=self.cost??={};
      cost.sender=(cost.sender??0)+data.senderCopy;`],
    ["renderer.replay(data.bytes);",`
      const live=performance.now();
      self.stage="live";
      $&
      cost.live=(cost.live??0)+performance.now()-live;
      self.stage=null;`],
    ["const stats = {replayMs,", "const stats = {cost:self.cost,replayMs,"],
    ["hop = 0;\n    const start", "self.cost=null; $&"]);
  edit("/pkg/saturn_rust.js",
    ["replay(bytes) {","$& const at=performance.now();"],
    ["const ret = wasm.videorenderer_replay",`
        if(self.cost){
          const key=(self.stage??"other")+"Copy";
          self.cost[key]=(self.cost[key]??0)+performance.now()-at;
          self.cost[key+"Bytes"]=(self.cost[key+"Bytes"]??0)+bytes.length;
        }
        $&`]);
  edit("/worker.js",
    ["const copy=segment.base.restore();",`
      self.stage="prefix";
      const at=performance.now();
      $&
      self.cost.restore=performance.now()-at;`],
    ["stats.prefixBytes=archive.bytes;",`$&
      self.cost.prefix=performance.now()-start;`],
    ["shadow.replay(bytes);",`
    self.stage="shadow";
    const at=performance.now();
    $&
    self.cost.shadow=(self.cost.shadow??0)+performance.now()-at;
    self.stage=null;`],
    ["frozenPixels=shadow.presentation();","$& s.cost.motion=performance.now()-start;"]);
}
