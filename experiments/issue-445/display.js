// SPDX-License-Identifier: MIT
import { code, stride, size } from "./resident.js";
import { presets } from "./crt-display.js";

// Pixel coordinates start at the top left in both our source and WebGPU.
const shader = `
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var linearClamp: sampler;
struct Config { preset: vec4f, outputSize: vec2f, clean: f32, marker: f32 }
@group(0) @binding(2) var<uniform> c: Config;

@vertex fn vertex(@builtin(vertex_index) i:u32) -> @builtin(position) vec4f {
  return vec4f(vec2f(f32((i<<1)&2),f32(i&2))*2.-1.,0.,1.);
}
@fragment fn fragment(@builtin(position) p:vec4f) -> @location(0) vec4f {
  if c.marker >= 0. && p.y < 16. && p.x < 128. {
    let bit = (u32(c.marker) >> (u32(p.x)/16)) & 1;
    return vec4f(vec3f(f32(bit)),1.);
  }
  let uv = p.xy / c.outputSize;
  let size = vec2f(textureDimensions(src));
  if c.clean > 0. {
    return textureLoad(src,vec2i(uv*size),0);
  }
  let scale = c.outputSize / size;
  let line = uv.y * size.y;
  let point = vec2f(uv.x,(floor(line)+0.5)/size.y);
  let tap = vec2f(select(1.,1.5,size.x>=640.)/size.x,0.);
  let center = textureSampleLevel(src,linearClamp,point,0.).rgb;
  let adjacent = 0.5*(textureSampleLevel(src,linearClamp,point-tap,0.).rgb+
                      textureSampleLevel(src,linearClamp,point+tap,0.).rgb);
  let delta = adjacent-center;
  let luma = dot(delta,vec3f(0.299,0.587,0.114));
  let preset = c.preset;
  var signal = clamp(center+preset.y*delta+(preset.x-preset.y)*luma,vec3f(0.),vec3f(1.));
  let beam = select(0.,preset.z*smoothstep(1.75,3.5,scale.y),size.y<448.);
  signal *= 1.-beam*abs(2.*fract(line)-1.);
  let strength = preset.w*smoothstep(3.,5.,scale.x);
  let other = min(abs(vec3f(0.,1.,2.)-f32(u32(p.x)%3)),vec3f(1.));
  return vec4f(signal*(1.-strength*other),1.);
}`;

const now = () => performance.now();
const add = (stats, key, n=1) => stats[key] = (stats[key] ?? 0) + n;
export async function createDisplay(canvas, mode) {
  const timed = mode === "timestamps";
  const adapter = mode !== "missing" && await navigator.gpu?.requestAdapter();
  if (!adapter) throw Error("adapter unavailable");
  const context = canvas?.getContext("webgpu");
  if (!context) throw Error("canvas unavailable");
  const format = navigator.gpu.getPreferredCanvasFormat();
  const device = await adapter.requestDevice({requiredFeatures:timed ? ["timestamp-query"] : []});
  let failure;
  device.lost.then(info => failure = Error("lost " + info.reason));
  device.onuncapturederror = event => failure = event.error;
  const {queue} = device;
  context.configure({device, format, alphaMode:"opaque",
    usage:GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC});
  const compute = await device.createComputePipelineAsync({layout:"auto",
    compute:{module:device.createShaderModule({code}), entryPoint:"main"}});
  const module = device.createShaderModule({code:shader});
  const draw = await device.createRenderPipelineAsync({layout:"auto",
    vertex:{module,entryPoint:"vertex"}, fragment:{module,entryPoint:"fragment",targets:[{format}]}});
  const input = device.createBuffer({size,usage:GPUBufferUsage.STORAGE|GPUBufferUsage.COPY_DST});
  const uniform = device.createBuffer({size:32,usage:GPUBufferUsage.UNIFORM|GPUBufferUsage.COPY_DST});
  const sampler = device.createSampler({minFilter:"linear",magFilter:"linear"});
  function source(w,h) {
    const texture = device.createTexture({size:[w,h],format:"rgba8unorm",
      usage:GPUTextureUsage.STORAGE_BINDING|GPUTextureUsage.TEXTURE_BINDING|GPUTextureUsage.COPY_DST|GPUTextureUsage.COPY_SRC});
    const view = texture.createView();
    const group = device.createBindGroup({layout:draw.getBindGroupLayout(0),entries:[
      {binding:0,resource:view},{binding:1,resource:sampler},{binding:2,resource:{buffer:uniform}}]});
    return {w,h,texture,view,group};
  }
  const rgb = source(320,224);
  const rows = device.createBindGroup({layout:compute.getBindGroupLayout(0),entries:[
    {binding:0,resource:{buffer:input}},{binding:1,resource:rgb.view}]});
  const querySet = timed && device.createQuerySet({type:"timestamp",count:4});
  const resolve = timed && device.createBuffer({size:32,usage:GPUBufferUsage.QUERY_RESOLVE|GPUBufferUsage.COPY_SRC});
  const result = timed && device.createBuffer({size:32,usage:GPUBufferUsage.MAP_READ|GPUBufferUsage.COPY_DST});
  const stamp = i => timed ? {timestampWrites:{querySet,beginningOfPassWriteIndex:i,endOfPassWriteIndex:i+1}} : {};
  let software, last, config, depth=0;
  function compose(encoder, bytes, s) {
    const count = bytes.length/stride;
    if (!Number.isInteger(count) || count>224 || !count) throw Error("bad row count");
    const start=now();
    queue.writeBuffer(input,0,bytes);
    add(s,"uploadMs",now()-start);
    add(s,"upload",bytes.length);
    add(s,"writes");
    add(s,"dirty",count);
    const pass=encoder.beginComputePass(stamp(0));
    pass.setPipeline(compute);
    pass.setBindGroup(0,rows);
    pass.dispatchWorkgroups(20,count);
    pass.end();
    add(s,"dispatch");
  }

  // All writes and submissions share one queue. A later write can only
  // affect a later draw. Never call getCurrentTexture for a partial field.
  function submit(encoder,s) {
    const start=now();
    queue.submit([encoder.finish()]);
    add(s,"submit",now()-start);
    add(s,"commands");
    const at=now();
    const scope=device.popErrorScope().then(error=>{
      add(s,"validation",now()-at);
      if (error) failure=error;
    });
    const done=queue.onSubmittedWorkDone().then(()=>add(s,"completion",now()-at));
    return Promise.all([scope,done]).then(()=>{
      add(s,"wait",now()-at);
      if (failure) throw failure;
    });
  }
  function prefix(bytes,s) {
    device.pushErrorScope("validation");
    const encoder=device.createCommandEncoder();
    compose(encoder,bytes,s);
    s.firstBatch ??= performance.timeOrigin+now();
    return submit(encoder,s).then(()=>s.firstDone ??= performance.timeOrigin+now())
      .catch(error=>{failure=error});
  }
  function observe(encoder, texture) {
    const {width:w,height:h}=texture;
    const pitch=Math.ceil(w/64)*256;
    const buffer=device.createBuffer({size:pitch*h,usage:GPUBufferUsage.MAP_READ|GPUBufferUsage.COPY_DST});
    encoder.copyTextureToBuffer({texture},{buffer,bytesPerRow:pitch},[w,h]);
    return async () => {
      await buffer.mapAsync(GPUMapMode.READ);
      const bytes=new Uint8Array(buffer.getMappedRange());
      const pixels=new Uint8Array(w*h*4);
      for(let y=0;y<h;y++) pixels.set(bytes.subarray(y*pitch,y*pitch+w*4),y*w*4);
      buffer.unmap();
      buffer.destroy();
      if(texture.format==="bgra8unorm") for(let i=0;i<pixels.length;i+=4) {
        const r=pixels[i]; pixels[i]=pixels[i+2]; pixels[i+2]=r;
      }
      return pixels;
    };
  }
  // Diagnostics retain both readbacks from the last verified draw.
  // Reuse must match a fresh software presentation on every field.
  let verified;
  function compareSource(rgba, packet) {
    if (rgba.length!==packet.oracle.length || rgba.some((v,i)=>v!==packet.oracle[i]))
      throw Error("source mismatch "+packet.sequence);
  }
  async function frame(packet, view, redraw=false) {
    const {stats:s, width:w, height:h, raw, pixels, sequence}=packet;
    const a=adapter.info;
    s.adapter=[a.vendor,a.architecture,a.isFallbackAdapter,format];
    if (failure) throw failure;
    const marker = mode==="observe" ? sequence%256 : -1;
    const key=JSON.stringify(view);
    const residentReuse=raw && !raw.length && !s.dirty && last===rgb;
    if (!redraw && config===key && residentReuse &&
        (!packet.oracle || verified)) {
      s.reuse=1;
      if (residentReuse) s.retained=224;
      if (packet.oracle) {
        compareSource(verified.rgba,packet);
        packet.output=verified.presentation;
      }
      return;
    }
    verified=null;
    device.pushErrorScope("validation");
    const encoder=device.createCommandEncoder();
    if (!redraw) {
      if (raw) {
        if (raw.length) compose(encoder,raw,s);
        s.retained=224-(s.dirty??0);
        last=rgb;
      } else {
        if (software?.w!==w || software.h!==h) {
          software?.texture.destroy();
          software=source(w,h);
          s.alloc=1;
        }
        const start=now();
        queue.writeTexture({texture:software.texture},pixels,{bytesPerRow:w*4},[w,h]);
        add(s,"uploadMs",now()-start);
        add(s,"upload",pixels.length);
        add(s,"writes");
        last=software;
      }
    }
    if(!last) throw Error("no retained source");
    const {width,height,filter}=view;
    if (canvas.width!==width) canvas.width=width;
    if (canvas.height!==height) canvas.height=height;
    if (config!==key || marker>=0) {
      queue.writeBuffer(uniform,0,new Float32Array([...(presets[filter]??[0,0,0,0]),
        width,height,Number(filter==="clean"),marker]));
      config=key;
      s.uniform=32;
    }
    const texture=context.getCurrentTexture();
    const pass=encoder.beginRenderPass({...stamp(2),colorAttachments:[
      {view:texture.createView(),loadOp:"clear",storeOp:"store"}]});
    pass.setPipeline(draw);
    pass.setBindGroup(0,last.group);
    pass.draw(3);
    pass.end();
    s.render=1;
    const reads=packet.oracle ? [observe(encoder,last.texture),observe(encoder,texture)] : [];
    if (timed) {
      encoder.resolveQuerySet(querySet,0,4,resolve,0);
      encoder.copyBufferToBuffer(resolve,0,result,0,32);
    }
    if (mode==="invalid" && sequence===24) encoder.clearBuffer(input,size+4,4);
    s.depth=++depth;
    const done=submit(encoder,s);
    if (mode==="loss" && sequence===24) device.destroy();
    try {
      await done;
      if (mode==="loss" && sequence===24) throw Error("device lost");
      if (timed) {
        await result.mapAsync(GPUMapMode.READ);
        const [a,b,c,d]=new BigUint64Array(result.getMappedRange());
        if(raw?.length) s.pass=Number(b-a)/1e6;
        s.drawMs=Number(d-c)/1e6;
        result.unmap();
      }
      if (packet.oracle) {
        const [rgba,output]=await Promise.all(reads.map(read=>read()));
        compareSource(rgba,packet);
        packet.output={output,width,height,filter};
        verified={rgba,presentation:packet.output};
      }
      s.completed=1;
    } finally {depth--}
  }
  return {prefix,frame,redraw:view=>last && frame({stats:{}},view,true)};
}
