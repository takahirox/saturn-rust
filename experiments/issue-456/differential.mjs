// Run the archived paired machine, audio, save/restore and readback checks
// against the frozen packages, including all new disc sequences.
import { readFileSync, writeFileSync } from "node:fs";
const source=readFileSync("experiments/issue-409/differential.mjs","utf8")
  .replace('["web/pkg","target/409/pkg"]','["target/409/pkg","target/445/next/target/409/pkg"]')
  .replace("o.v.resident_mode?.(true);","o.v.resident_mode?.(true);o.v.experiment?.(true,true);")
  .replace("if(fast) o.cpu.reset_disc",`if(["lab","rotate"].includes(name)) {
        const dir=name==="lab"?"web/":"target/409/rotate/";
        const names=["hardware-lab.iso","hardware-lab-audio.bin"];
        const files=names.map(n=>readFileSync(dir+n));
        o.cpu.reset_cue(readFileSync(dir+"hardware-lab.cue","utf8"),names.join("\\0"),
          Uint32Array.from(files,b=>b.length),Buffer.concat(files));
      } else if(fast) o.cpu.reset_disc`)
  .replace('["stress",true]', '["stress",true],["sparse",true],["cycle",true],["mixed",true],["size",true],["parity",true],["lab",true],["rotate",true]')
  // Interlaced software rows also travel in a packet. Count only rows
  // whose source is an actual captured bitmap and sprite pair.
  .replace("if(o.v.resident_field?.().length) active++;",`if(o.v.row_counts) {
          o.v.exact_rows(true);
          o.v.resident_field(false);
          if(o.v.row_counts()[4]) active++;
        }`)
  .replace('name==="stress"?"target/409/stress.iso":"web/prism-courier.iso"',
    'name==="prism"?"web/prism-courier.iso":"target/409/"+name+".iso"');
if(!source.includes("row_counts()[4]") || !source.includes("next/target") || !source.includes('["mixed",true],["size",true],["parity",true],["lab",true],["rotate",true]') ||
   !source.includes('"+name+".iso"')) throw Error("Unexpected differential source");
writeFileSync("target/445/differential.mjs",source);
await import("../../target/445/differential.mjs");
