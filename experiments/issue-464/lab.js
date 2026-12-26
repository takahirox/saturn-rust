// SPDX-License-Identifier: MIT
// Same source in all three owners. Only the producer creates a nested worker.
const now = () => performance.timeOrigin + performance.now();
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const raf = () => Promise.race([
  new Promise(resolve => requestAnimationFrame(() => resolve(now()))),
  sleep(500).then(() => { throw Error("rAF timeout"); }),
]);
const reason = e => e.name + ": " + e.message;

async function owner({port, canvas, policy}) {
  const info = {ticks: [], gpu: !!navigator.gpu};
  try {
    try {
      for (let i = 0; i < 5; i++) info.ticks.push(await raf());
    } catch (e) { info.rafError = reason(e); }
    const adapter = await navigator.gpu?.requestAdapter();
    if (!adapter) throw Error("no adapter");
    info.adapter = [adapter.info?.vendor, adapter.info?.architecture, adapter.info?.isFallbackAdapter];
    const device = await adapter.requestDevice();
    const context = canvas.getContext("webgpu");
    const format = navigator.gpu.getPreferredCanvasFormat();
    context.configure({device, format, usage: GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT});
    const first = context.getCurrentTexture();
    info.sameTask = first === context.getCurrentTexture();
    if (!info.rafError) { await raf(); await raf(); }
    else await sleep(50);
    info.sameLater = first === context.getCurrentTexture();
    if (info.rafError && policy === "raf") throw Error("unsupported scheduling");
    const surfaces = [0, 1].map(() => device.createTexture({
      format, size: [96, 64], usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC,
    }));
    let fifo = Promise.resolve(), prior;
    port.onmessage = ({data: f}) => {
      f.arrival = now();
      const texture = surfaces[f.seq % 2];
      const encoder = device.createCommandEncoder();
      const c = f.id * 6 / 255;
      encoder.beginRenderPass({colorAttachments: [{view: texture.createView(),
        loadOp: "clear", clearValue: [c,c,c,1], storeOp: "store"}]}).end();
      device.queue.submit([encoder.finish()]);
      f.privateSubmit = now();
      const ready = device.queue.onSubmittedWorkDone().then(() => f.ready = now());
      const pcm = (f.delay ? sleep(f.delay) : Promise.resolve()).then(() => f.admit = now());
      fifo = fifo.then(async () => {
        await pcm;
        if (policy === "raf") f.opportunity = await raf();
        const draw = device.createCommandEncoder();
        const current = context.getCurrentTexture();
        f.sameSubmitted = prior === current;
        prior = current;
        draw.copyTextureToTexture({texture}, {texture: current}, [96,64]);
        device.queue.submit([draw.finish()]);
        f.submit = now();
        Promise.all([ready, device.queue.onSubmittedWorkDone()]).then(async () => {
          f.done = now();
          if (f.seq === 35) {
            device.destroy();
            f.lost = (await device.lost).reason;
          }
          port.postMessage(f);
        });
      });
    };
    port.postMessage({info});
  } catch (e) { port.postMessage({info, error: reason(e)}); }
}

function produce(options) {
  let {port, hz, burst} = options;
  if (!port) {
    const child = new Worker("/lab.js");
    child.onerror = event => postMessage({error:"child: "+event.message});
    const {port1, port2} = new MessageChannel();
    port = port1;
    child.postMessage({...options, port: port2}, [options.canvas, port2]);
  }
  let start, seq = 0, info;
  const fields = [];
  // Two timers with a shared deadline can fire in reverse order. Release
  // the producer FIFO only through the consecutive prefix of expired timers.
  const dueFields = new Map();
  let next = 0;
  function send() {
    const n = seq++;
    const due = start + (burst ? n - n % 2 : n) * 1000 / hz;
    setTimeout(() => {
      dueFields.set(n, due);
      while (dueFields.has(next)) {
        const id = next && next%6 === 0 ? next : next+1;
        port.postMessage({seq:next, id, delay:next%10 === 8 ? 24 : 0,
          due:dueFields.get(next), sent:now()});
        dueFields.delete(next++);
      }
    }, Math.max(0, due-now()));
  }
  port.onmessage = ({data}) => {
    if (data.error) return postMessage(data);
    if (data.info) {
      info = data.info;
      start = now();
      send(); send();
    } else {
      fields.push({...data, receipt:now()});
      if (seq < 36) send();
      if (fields.length === 36) postMessage({info,fields});
    }
  };
}

if (typeof window === "undefined") {
  onmessage = ({data}) => data.produce ? produce({...data, produce:false}) : owner(data);
} else {
  window.trial = async options => {
    const canvas = document.querySelector("canvas");
    const samples = [];
    // Sample the placeholder independently, including blanks and repeats.
    const ctx = document.createElement("canvas").getContext("2d", {willReadFrequently:true});
    function observe() {
      ctx.drawImage(canvas,0,0);
      samples.push([now(),...ctx.getImageData(3,3,1,1).data]);
      requestAnimationFrame(observe);
    }
    const surface = canvas.transferControlToOffscreen();
    const producer = new Worker("/lab.js");
    const result = new Promise(resolve => {
      producer.onerror = event => resolve({error:"producer: "+event.message});
      producer.onmessage = e => resolve(e.data);
    });
    if (options.topology === "nested") {
      producer.postMessage({...options, produce:true, canvas:surface},[surface]);
    } else {
      const {port1,port2} = new MessageChannel();
      producer.postMessage({...options,produce:true,port:port1},[port1]);
      const config = {...options,port:port2,canvas:surface};
      if (options.topology === "direct") {
        window.video = new Worker("/lab.js");
        video.postMessage(config,[port2,surface]);
      } else void owner(config);
    }
    if (!options.silent) requestAnimationFrame(observe);
    const data = await Promise.race([result, sleep(4500).then(() => ({error:"timeout"}))]);
    await sleep(80);
    return {...data,samples};
  };
}
