// Original guest correctness and isolated module cost checks for issue #279.
import assert from "node:assert/strict";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { resolve } from "node:path";
import { chromium } from "playwright";

const [baseline, candidate, guests, mode] = process.argv.slice(2);
assert(baseline && candidate && guests, "Provide baseline package, candidate package and guest directory");
assert(mode === undefined || mode === "--compatible");
const compatible = mode === "--compatible";
const assets = new Map();
for (const [name, directory] of [["baseline", baseline], ["candidate", candidate]]) {
  for (const file of ["saturn_rust.js", "saturn_rust_bg.wasm", "saturn_rust_compatible_bg.wasm"]) {
    assets.set(`/${name}/${file}`, await readFile(resolve(directory, file)));
  }
}
for (const name of ["cache-visibility", "dense-alu"]) {
  assets.set(`/${name}.bin`, await readFile(resolve(guests, `${name}.bin`)));
}
const server = createServer((request, response) => {
  if (request.method !== "GET") return response.writeHead(405).end();
  if (request.url === "/") return response.writeHead(200, {"Content-Type": "text/html"}).end("<title>Issue 279</title>");
  const bytes = assets.get(request.url);
  if (!bytes) return response.writeHead(404).end();
  const mime = request.url.endsWith(".js") ? "text/javascript" : request.url.endsWith(".wasm") ? "application/wasm" : "application/octet-stream";
  response.writeHead(200, {"Content-Type": mime}).end(bytes);
});
let browser;
try {
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  browser = await chromium.launch({channel: process.env.BROWSER_CHANNEL});
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const result = await page.evaluate(async compatible => {
    const load = async name => {
      const { default: init, Emulator } = await import(`/${name}/saturn_rust.js`);
      const runtime = compatible
        ? await init({module_or_path:`/${name}/saturn_rust_compatible_bg.wasm`})
        : await init();
      return { runtime, create: () => new Emulator() };
    };
    const bios = async name => new Uint8Array(await (await fetch(`/${name}.bin`)).arrayBuffer());
    const cache = await bios("cache-visibility");
    const dense = await bios("dense-alu");
    const baseline = await load("baseline");
    const candidate = await load("candidate");
    const snapshot = m => {
      const read = (start, length) => Array.from({length}, (_, i) => m.read_long(start + i * 4));
      return { master:read(0x06003008, 9), slave:read(0x06003030, 3),
        beforeBreak:m.read_long(0x0600303c), exceptions:Number(m.exception_count()) };
    };
    const runs = [];
    for (const [name, factory, fast, jit] of [
      ["exact", baseline, false, false],
      ["relaxed", baseline, true, false],
      ["same-build-off", candidate, true, false],
      ["jit", candidate, true, true],
    ]) {
      const m = factory.create();
      const fields = [];
      const states = [];
      m.set_fast_mode(fast);
      m.set_jit_experiment?.(jit);
      for (let cold = 0; cold < 2; cold++) {
        m.reset_bios(cache);
        for (let field = 0; field < 12 && m.read_long(0x06003028) !== 0x600d; field++) {
          m.advance_frame();
          m.audio_samples(8192);
        }
        fields.push(Number(m.frames()));
        states.push(snapshot(m));
      }
      runs.push({name, fields, states, stats:m.jit_experiment_stats ? [...m.jit_experiment_stats()] : null});
      m.free();
    }
    const m = candidate.create();
    m.set_fast_mode(true);
    m.reset_bios(dense);
    for (let field = 0; field < 5; field++) {
      m.advance_frame();
      m.audio_samples(8192);
    }
    const denseStats = [...m.jit_experiment_stats()];
    const denseState = machine => [machine.frames(), machine.instruction_count(), ...machine.registers(), ...machine.special_registers()];
    const expectedDense = denseState(m);
    const fallback = candidate.create();
    fallback.set_fast_mode(true);
    fallback.reset_bios(dense);
    const WasmModule = WebAssembly.Module;
    WebAssembly.Module = class extends WasmModule {
      constructor() { throw new WebAssembly.CompileError("controlled compilation failure"); }
    };
    let fallbackStats, fallbackState;
    try {
      for (let field = 0; field < 5; field++) {
        fallback.advance_frame();
        fallback.audio_samples(8192);
      }
      fallbackStats = [...fallback.jit_experiment_stats()];
      fallbackState = denseState(fallback);
    } finally {
      WebAssembly.Module = WasmModule;
      fallback.free();
    }
    const first = [0x7001, 0x6203, 0x322c, 0x220a, 0x4210, 0x0129, 0x7203, 0x0018];
    const module = m.jit_experiment_module(Uint16Array.from(first));
    const memory = new WebAssembly.Memory({initial:1});
    const registers = new Uint32Array(memory.buffer, 0, 16);
    registers[0] = 0xffffffff;
    const fn = new WebAssembly.Instance(new WebAssembly.Module(module), {env:{memory}}).exports.run;
    const wrap = { sr:fn(0, 0xf0), registers:[...registers.slice(0, 3)] };
    const scalarCases = [
      0x0009, 0x0008, 0x0018, 0xe180, 0x717f, 0x0129, 0x6123, 0x3113,
      0x312c, 0x311c, 0x3128, 0x2129, 0x212a, 0x212b, 0x612b, 0x6127,
      0x612c, 0x612d, 0x612e, 0x612f, 0x6129, 0x3120, 0x3122, 0x3123,
      0x3126, 0x3127, 0x2128, 0x8880, 0x4111, 0x4115, 0x4110, 0xc880,
      0xc980, 0xca80, 0xcb80, 0x4108, 0x4118, 0x4128, 0x4109, 0x4119, 0x4129,
    ];
    const initial = [
      [0xf0, 0xffffff80, 0xffffffff, 1],
      [0x3f1, 0x80000000, 0x80000001, 0x7fff80ff],
      [0xf3, 0, 0, 0],
    ];
    const exact = baseline.create();
    const vectors = new Uint8Array(524288);
    const words = new DataView(vectors.buffer);
    words.setUint32(0, 0x20000200);
    words.setUint32(4, 0x060ff000);
    // Load SR, R1, R2 and R0 before each independent opcode and its NOP.
    [0xd00b, 0x400e, 0xd10b, 0xd20c, 0xd00c, 0, 0x0009].forEach((word, i) => words.setUint16(0x200+2*i, word));
    let vectorsChecked = 0;
    try {
      for (const opcode of scalarCases) {
        words.setUint16(0x20a, opcode);
        const bytes = m.jit_experiment_module(Uint16Array.of(opcode, 0x0009));
        const run = new WebAssembly.Instance(new WebAssembly.Module(bytes), {env:{memory}}).exports.run;
        for (const [sr, r0, r1, r2] of initial) {
          [sr, r1, r2, r0].forEach((value, index) => words.setUint32(0x230 + 4 * index, value));
          exact.reset_bios(vectors);
          exact.run_steps(5);
          registers.set(exact.registers());
          const actualSr = run(0, exact.special_registers()[1]);
          exact.run_steps(2);
          if (actualSr !== exact.special_registers()[1] || !exact.registers().every((value, index) => value === registers[index])) {
            throw new Error(`Scalar lowering differs for opcode ${opcode.toString(16)}`);
          }
          vectorsChecked++;
        }
      }
    } finally {
      exact.free();
    }
    const opcodes = Array.from({length:256}, (_, i) => Uint16Array.from([0x7000 | i, ...first.slice(1)]));
    const start = performance.now();
    const modules = opcodes.map(words => m.jit_experiment_module(words));
    const generated = performance.now();
    const compiled = modules.map(bytes => new WebAssembly.Module(bytes));
    const compiledAt = performance.now();
    const live = compiled.map(code => new WebAssembly.Instance(code, {env:{memory}}).exports.run);
    const instancedAt = performance.now();
    let sr = 0xf0;
    for (let i = 0; i < 200000; i++) sr = fn(0, sr);
    const warmNs = [];
    for (let run = 0; run < 5; run++) {
      const t = performance.now();
      for (let i = 0; i < 2000000; i++) sr = fn(0, sr);
      warmNs.push((performance.now() - t) * 1e6 / 2000000);
    }
    // Isolate validation/instantiation latency across unique byte streams;
    // this and the warm JS-to-Wasm call exclude the emulator's guard costs.
    const cost = { blocks:live.length, generatedBytes:modules.reduce((sum, bytes) => sum+bytes.length, 0),
      generationMs:generated-start, compileMs:compiledAt-generated, instantiateMs:instancedAt-compiledAt,
      warmNs, sr, linearByteLength:candidate.runtime.memory.buffer.byteLength };
    m.free();
    return {runs, denseStats, fallbackStats, fallbackState, expectedDense, wrap, vectorsChecked, cost};
  }, compatible);
  console.log(JSON.stringify({browser:browser.version(), compatible, ...result}, null, 2));
  const expected = {master:[7, 11, 0xe8097802, 11, 15, 7, 15, 6, 0x600d], slave:[7, 7, 15],
    beforeBreak:0xfffffffd, exceptions:2};
  for (const {name, states} of result.runs) assert.deepEqual(states, [expected, expected], name);
  const jit = result.runs.at(-1).stats;
  assert(jit[0] >= 4 && jit[1] === 0 && jit[2] >= 2 && jit[5] > 0 && jit[6] > 0, "must compile, invalidate and retire on both CPUs");
  assert(result.denseStats[5] > 1000 && result.denseStats[8] > 0, "hot block must run and take slice side exits");
  assert.deepEqual(result.fallbackState, result.expectedDense, "failed Wasm compilation must preserve guest state");
  assert.deepEqual(result.fallbackStats.slice(0, 8), [1, 1, 0, 0, 0, 0, 0, 0]);
  assert.deepEqual(result.wrap, {sr:0xf1,registers:[0,0,2]}, "generated code must wrap ALU arithmetic and update T");
} finally {
  await browser?.close();
  await new Promise(resolve => server.close(resolve));
}
