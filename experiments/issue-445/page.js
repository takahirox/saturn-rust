import { createDisplay } from "./display.js";

// Keep focus, touch, and the 2D + GL recovery path on the original elements.
// The attached overlay has never had a context when ownership is transferred.
export function attach(port, receive, fail, mode, current) {
  const raw = document.querySelector("#screen");
  const canvas = document.createElement("canvas");
  canvas.id = "direct";
  canvas.hidden = true;
  raw.parentElement.append(canvas);
  const selector = document.querySelector("#display-filter");
  const local = mode.startsWith("page");
  let display, view, visible = false;
  let retirement = Promise.resolve();
  const measure = () => {
    const {width:w,height:h}=raw.getBoundingClientRect();
    const ratio=Math.min(devicePixelRatio,8192/w,8192/h,Math.sqrt(3840*2160/(w*h)));
    view={width:Math.max(1,Math.floor(w*ratio)),height:Math.max(1,Math.floor(h*ratio)),filter:selector.value};
    if (local) {
      if (visible) display?.redraw(view)?.catch(fail);
    } else port.postMessage({type:"view",view});
  };
  const watch=()=>matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener("change",()=>{
    watch(); measure();
  },{once:true});
  watch();
  new ResizeObserver(measure).observe(raw);
  selector.addEventListener("change",measure);
  measure();
  if (local) {
    createDisplay(canvas,mode).then(value=>{
      display=value;
      port.postMessage({type:"init",local:true});
    }).catch(error=>port.postMessage({type:"init",error:String(error)}));
  } else {
    try {
      const surface=mode==="nocanvas" ? null : canvas.transferControlToOffscreen();
      port.postMessage({type:"init",surface},surface?[surface]:[]);
    } catch(error) {port.postMessage({type:"init",error:String(error)})}
  }
  port.onmessage=event=>{
    const packet=event.data;
    if (!local) return receive(event);
    // Admission can precede reset. Even discarded packets and software
    // fallbacks must retire behind all previously submitted GPU work.
    if (!packet.direct || !current(packet.epoch)) {
      retirement=retirement.then(()=>receive(event)).catch(fail);
      return;
    }
    packet.stats.transportMs=performance.timeOrigin+performance.now()-packet.sent;
    const done=display.frame(packet,view);
    done.catch(fail);
    retirement=retirement.then(()=>done).then(()=>receive(event)).catch(fail);
  };
  return direct=>{
    visible=Boolean(direct);
    canvas.hidden=!visible;
  };
}
