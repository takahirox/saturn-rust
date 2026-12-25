import { createDisplay } from "./display.js";

// Independent audio admission on the presentation port. Renderer receipts
// can release replay capacity but only the page releases a Machine field.
export function connect(port, mode, fail) {
  const local=mode.startsWith("page");
  const group=Number(mode.match(/32|64/)?.[0]);
  let display, view, previous, reason, stats={}, prefix=[], admitted=0, wake;
  let retirement=Promise.resolve(), partial=false, enabled=false;
  let initialize;
  const ready=new Promise(resolve=>initialize=resolve);
  const epochs=new Map();
  port.onmessage=async ({data})=>{
    if (data.type==="init") {
      try {
        if (data.error) throw Error(data.error);
        if (!local) display=await createDisplay(data.surface,mode);
        enabled=true;
      } catch(error) { reason=String(error) }
      initialize();
    } else if (data.type==="view") {
      view=data.view;
      if (!partial) display?.redraw(view)?.catch(fail);
    } else if (data.type==="admit") {
      if (data.sequence!==admitted++) return fail(Error("admission order"));
      epochs.set(data.sequence,data.epoch);
      wake?.();
    }
  };
  return {
    ready,
    get capture() {return enabled && mode!=="upload"},
    replay(renderer) {
      if (!group || !display || !enabled) return;
      const start=performance.now();
      const bytes=renderer.resident_prefix(group);
      stats.prefixPack=(stats.prefixPack??0)+performance.now()-start;
      for(let i=0;i<bytes.length;i+=1576*group) {
        partial=true;
        prefix.push(display.prefix(bytes.subarray(i,i+1576*group),stats));
      }
    },
    async drain() {
      await Promise.all(prefix);
      await retirement;
      previous=null;
    },
    async present(renderer, id, width, height, meta, reference) {
      if (!epochs.has(id.sequence)) await new Promise(resolve=>wake=resolve);
      wake=null;
      const stale=epochs.get(id.sequence)!==id.epoch;
      epochs.delete(id.sequence);
      const s=Object.assign(stats,meta);
      const jobs=prefix;
      prefix=[]; stats={};
      const start=performance.now();
      const consecutive=previous && previous.sequence+1===id.sequence && previous.epoch===id.epoch &&
        previous.fields+1===id.fields;
      const raw=this.capture && renderer.resident_field(!consecutive && !partial);
      const packet={...id,type:"frame",width,height,stats:s,direct:enabled && !stale};
      if (raw?.length) {
        packet.raw=raw.subarray(1);
        s.capture=packet.raw.length+(s.upload??0);
        s.reason="resident";
      } else {
        packet.pixels=renderer.presentation();
        s.reason=reason??"software";
      }
      s.pack=performance.now()-start;
      previous=packet.direct ? id : null;
      partial=false;
      if (reference) packet.oracle=reference.presentation();
      const send=()=>{
        if (s.firstBatch) {
          s.lead=id.started+id.fieldMs-s.firstBatch;
          s.overlap=Number(s.firstDone<id.started+id.fieldMs);
          s.early=jobs.length;
        }
        if (packet.direct && !local) {
          delete packet.raw;
          delete packet.pixels;
        }
        const bytes=packet.raw??packet.pixels;
        s.transport=bytes?.buffer.byteLength??0;
        packet.sent=performance.timeOrigin+performance.now();
        port.postMessage(packet,bytes?[bytes.buffer]:[]);
      };
      const run=async ()=>{
        if (!packet.direct || local) return;
        try {
          if (mode==="transport" && id.sequence===24) throw Error("injected transfer failure");
          await Promise.all([...jobs,display.frame(packet,view)]);
        } catch (error) {
          // Fault trials serialize replay at the boundary, preserving the
          // exact field for the original software presenter.
          if (!["loss","invalid","transport"].includes(mode)) throw error;
          enabled=false;
          renderer.resident_mode(false);
          s.reason=reason=String(error);
          packet.direct=false;
          delete packet.raw;
          packet.pixels=renderer.presentation();
        }
      };
      const done=run();
      done.catch(fail);
      s.output=performance.now()-start;
      retirement=retirement.then(()=>done).then(send).catch(fail);
      if (["sync","loss","invalid","transport","timestamps"].includes(mode) || reference) await retirement;
    }
  };
}
