// Exclusive original-Rust Sound owner. Each MessageChannel task computes a bounded prefix.
import init, { SoundDeltaOwner, RemoteSoundOwner } from "./pkg/saturn_rust.js";
import { LINK, openLink, join } from "./shared-ring.js";
const clock = words => BigInt(words[0]) | BigInt(words[1]) << 32n;
const pumpChannel = new MessageChannel();
let actor = null, owned = false, job = 0, end = 0n, first = true, finished = false;
// Relaxed playback: follows Main's ordered records (sound/remote.rs).
let remote = null, pcmReplies = 0;
// Between records the owner runs ahead to the read it expects. Each task
// computes a bounded part, so a record or a read waits for one at most.
const AHEAD_SLICES = 128;
const aheadChannel = new MessageChannel();
let aheadQueued = false;
function runAhead() {
  if (aheadQueued) return;
  aheadQueued = true;
  aheadChannel.port2.postMessage(0);
}
aheadChannel.port1.onmessage = () => {
  aheadQueued = false;
  try { if (remote.run_ahead(AHEAD_SLICES)) runAhead(); }
  catch(error) { self.postMessage({type:"remote-error",message:String(error?.message??error).slice(0,1024)}); }
};
const ready = init().then(() => {
  actor=new SoundDeltaOwner(); remote=new RemoteSoundOwner(); self.postMessage({type:"ready"});
})
  .catch(error => self.postMessage({type:"error",job:0,message:String(error?.message??error).slice(0,1024)}));
pumpChannel.port1.onmessage = ({data}) => {
  if (!owned || data !== job || finished) return;
  try {
    const before=actor.prefix(), now=clock(before.slice(2,4));
    const next=now+8192n < end ? now+8192n : end;
    let fault=null;
    try { actor.extend(next); } catch(error) { fault=String(error?.message??error).slice(0,1024); }
    const prefix=actor.prefix(), through=clock(prefix.slice(2,4)), stable=clock(prefix.slice(4,6));
    finished=Boolean(fault) || through>=end || stable<through;
    if (first || finished || (through-clock(prefix.slice(0,2)))%32768n===0n) {
      self.postMessage({type:"prefix",job,prefix,done:finished,fault}); first=false;
    }
    if (!finished) pumpChannel.port2.postMessage(job);
  } catch(error) { self.postMessage({type:"error",job,message:String(error?.message??error).slice(0,1024)}); }
};
// With shared memory Main's records arrive in a queue. The owner serves it
// without returning to its event loop until Main marks the end, so a record
// or a read is met as soon as this thread runs.
let link = null, broken = false;
const AHEAD_CHUNK = 16;
const text = new TextEncoder();
function refuse(error) {
  broken = true; parts = [];
  link.toMain.push(LINK.ERROR, 0, 0, text.encode(String(error?.message ?? error).slice(0, 1024)));
}
// Main empties its queue at every yield of its field and while it waits.
function reply(kind, a, b, ...data) {
  for (let waits = 0; !link.toMain.push(kind, a, b, ...data);) {
    if (waits === 50) throw new Error("Remote Sound output queue is full");
    if (link.toMain.waitForRoom(100) === "timed-out") waits++;
  }
}
// The beginning of a batch that came in several entries.
let parts = [];
function serve() {
  let ahead = false;
  for (;;) {
    const seen = link.toOwner.bell();
    let entry, worked = false;
    while ((entry = link.toOwner.pop())) {
      worked = true;
      if (entry.kind === LINK.END) { link.toOwner.release(); if (!broken) runAhead(); return; }
      if (broken) { if (entry.kind === LINK.FINISH) refuse("Remote Sound owner failed"); continue; }
      try {
        if (entry.kind === LINK.PART) {
          // Free it at once: the rest of the batch needs the room.
          parts.push(new Uint8Array(link.sab, entry.offset, entry.length).slice());
          link.toOwner.release();
        } else if (entry.kind === LINK.RECORDS) {
          const records = new Uint8Array(link.sab, entry.offset, entry.length);
          remote.receive(parts.length ? join([...parts.splice(0), records]) : records);
          const pcm = remote.take_pcm();
          if (pcm.length) {
            const interval = remote.interval();
            reply(LINK.PCM, Number(interval & 0xFFFFFFFFn), Number(interval >> 32n), pcm);
          }
          ahead = true;
        } else {
          const at = BigInt(entry.a) | BigInt(entry.b) << 32n;
          const job = new Uint32Array(link.sab, entry.offset, 1)[0];
          const packet = remote.finish(at), pcm = remote.take_pcm();
          reply(LINK.STATE, job, pcm.byteLength, pcm, packet);
        }
      } catch (error) { refuse(error); }
    }
    link.toOwner.release();
    if (worked) continue;
    if (ahead && !broken) {
      try { ahead = remote.run_ahead(AHEAD_CHUNK); } catch (error) { refuse(error); }
      continue;
    }
    link.toOwner.wait(seen, 1000);
  }
}
function relaxed(data) {
  try {
    if (data.type==="remote-shared") { link = openLink(data.sab); broken = false; parts = []; return; }
    if (data.type==="remote-serve") { serve(); return; }
    if (data.type==="remote-records") {
      remote.receive(data.records);
      const pcm=remote.take_pcm();
      if (pcm.length) {
        self.postMessage({type:"remote-pcm",interval:remote.interval(),pcm},[pcm.buffer]);
        pcmReplies++;
      }
      runAhead();
    } else if (data.type==="remote-finish") {
      const packet=remote.finish(data.at), pcm=remote.take_pcm();
      self.postMessage({type:"remote-state",job:data.job,pcmReplies,pcm,packet},[pcm.buffer,packet.buffer]);
    } else {
      remote.free(); remote=new RemoteSoundOwner(); pcmReplies=0;
      if (data.sab) { link = openLink(data.sab); broken = false; parts = []; }
    }
  } catch(error) { self.postMessage({type:"remote-error",message:String(error?.message??error).slice(0,1024)}); }
}
self.onmessage = async ({data}) => {
  try {
    await ready;
    if (data.type?.startsWith("remote-")) { relaxed(data); return; }
    if (data.type==="settle" && !owned) {
      self.postMessage({type:"settled",job:data.job});
      return;
    }
    if (data.type==="reset") {
      if (owned || !Number.isSafeInteger(data.job)) throw new Error("sound reset requires canonical ownership");
      actor.free(); actor=new SoundDeltaOwner(); job=data.job; finished=false;
      self.postMessage({type:"reset",job});
    } else if (data.type==="load") {
      if (owned || !(data.state instanceof Uint8Array) || !Number.isSafeInteger(data.job)) throw new Error("sound ownership violation");
      actor.begin(data.state); owned=true; job=data.job; end=data.end; first=true; finished=false;
      pumpChannel.port2.postMessage(job);
    } else if (data.type==="finish") {
      if (!owned || data.job!==job) throw new Error("stale sound finish");
      finished=true;
      const state=actor.snapshot_at(data.at); owned=false;
      self.postMessage({type:"state",job,state},[state.buffer]);
    } else throw new Error("unknown sound owner command");
  } catch(error) { self.postMessage({type:"error",job:data.job,message:String(error?.message??error).slice(0,1024)}); }
};
