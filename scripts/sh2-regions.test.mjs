// Original SH-2 fixture for the asynchronous compiler. No firmware or disc.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { initSync, Emulator } from "../web/pkg/saturn_rust.js";

const ram = 0x06020000;
function program(increment) {
  const image = new Uint8Array(512 * 1024);
  const view = new DataView(image.buffer);
  view.setUint32(0, 0x200);
  view.setUint32(4, 0x060ff000);
  view.setUint32(0x280, 0xfffffe92);
  view.setUint32(0x284, ram);
  // Enable the cache, point R1 at high Work RAM and clear R0.
  const reset = [0xd11f, 0xe001, 0x2100, 0xd11f, 0xe000, 9, 9, 9];
  // The loop crosses six instruction lines. Its two adjacent stores
  // exercise the posted drain, and a dependent load consumes the result.
  const body = [0x7000 | increment, 0x6203, 0x2102, 0x1121, 0x5311, 0x353c];
  while (body.length < 46) body.push(0x7501);
  body.push(0xafd0, 0x7401); // BRA 0x210 with ADD #1,R4 in the delay slot.
  [...reset, ...body].forEach((op, j) => view.setUint16(0x200 + j * 2, op));
  return image;
}

// Install an original loop in writable RAM. Its first line collides in
// the dispatch map with 0x210, the leader in program(). The instruction
// alternates between ADD #1 and ADD #3 after every wrap of R0's low byte.
const leader = 0x06000e10;
function writableProgram() {
  const image = program(1);
  const view = new DataView(image.buffer);
  view.setUint32(0x288, leader);
  view.setUint32(0x28c, 0x300);
  view.setUint32(0x290, 0x7001);
  view.setUint32(0x294, 0x25fe00a0);
  view.setUint32(0x298, 0x25fe00a4);
  view.setUint32(0x11c, 0x240); // Level 15 autovector for V-blank-in
  const put = (pc, words) => words.forEach((word, j) => view.setUint16(pc + j * 2, word));
  // The autovector leaves SCU status pending. Clear its bit before RTE.
  put(0x240, [0xde15, 0xedfe, 0x2ed2, 0x7c01, 0x002b, 9]);
  put(0x208, [
    0xd21f,
    0xd320,
    0x6423,
    0xe518, // RAM target, source, destination, 24 longwords
    0x6636,
    0x2462,
    0x7404,
    0x4510,
    0x8bfa, // copy the loop
    0xd61d,
    0x6a13,
    0xdb1d,
    0xe7fe,
    0x2b72, // initial opcode, read pointer, unmask V-blank-in
    0xe700,
    0x470e,
    0x422b,
    0xe000, // LDC R7,SR / JMP @R2 / MOV #0,R0
  ]);
  const loop = [
    0x7001,
    0xc8ff,
    0x8f06,
    0x7401, // TST #255,R0 / BF/S with ADD in its slot
    0xe702,
    0x267a,
    0x2261,
    0x7901, // toggle and write the opcode, count changes
    0x6ba2,
    0x7a10, // read a different cache line each time
    0x240e,
    0x081a,
    0x358c, // MULU.W / STS MACL immediately / dependent ADD
    0x2102,
    0x1181,
    0x5311,
    0x353c, // write through, reload and consume
  ];
  while (loop.length < 46) loop.push(0x7501);
  loop.push(0xafd0, 0x7401);
  put(0x300, loop);
  return image;
}

function compareField(control, candidate) {
  for (const machine of [control, candidate]) machine.advance_frame();
  for (const name of [
    "peripheral_clocks",
    "instruction_count",
    "registers",
    "special_registers",
    "delay_target",
  ]) {
    assert.deepEqual(candidate[name](), control[name](), name);
  }
  for (const address of [ram, ram + 4]) {
    assert.equal(candidate.read_long(address), control.read_long(address));
  }
  assert.deepEqual(candidate.audio_samples(8192), control.audio_samples(8192));
}

function checkLinked(lean) {
  const module = readFileSync(new URL("../web/pkg/saturn_rust_bg.wasm", import.meta.url));
  initSync({ module });
  const control = new Emulator(),
    candidate = new Emulator();
  try {
    const writable = writableProgram();
    for (const bytes of [program(1), writable, program(3)]) {
      for (const machine of [control, candidate]) {
        machine.reset_bios(bytes);
        machine.set_fast_mode(true);
        machine.set_lean_cpu(lean);
        machine.region_interpret(machine === control);
      }
      const before = candidate.region_stats();
      let completed = 0;
      for (; completed < 180; completed++) {
        compareField(control, candidate);
        const stats = candidate.region_stats();
        if (completed < 64) assert.equal(stats[2], before[2]);
        if (bytes === writable && stats[4] === before[4]) continue;
        if (stats[2] - before[2] > 300000 && stats[9] > before[9]) break;
      }
      assert.ok(completed < 180, "no linked execution or no generated store");
      assert.equal(control.region_stats()[2], 0);
      if (bytes === writable) {
        assert.ok(control.registers()[9] > 0, "no guest code writes");
        assert.ok(control.registers()[12] > 0, "no V-blank interrupts");
        assert.equal(candidate.read_word(leader), control.read_word(leader));
      } else assert.notEqual(control.read_long(ram), 0);
    }
  } finally {
    control.free();
    candidate.free();
  }
}
test("linked SH-2 code matches the interpreter across deadlines and a new program at the same address", () =>
  checkLinked(false));
// Lean playback hands the resident loop to generated code. The forced
// interpreter must leave and rejoin the lean tier at the same fields.
test("lean playback hands a resident loop to linked code as the interpreter does", () => checkLinked(true));

async function compatibleBuild(name) {
  // Isolate the compiler's sticky failure flag for each fixture.
  const fallback = await import(`../web/pkg/saturn_rust.js?fallback=${name}`);
  const binary = new URL("../web/pkg/saturn_rust_compatible_bg.wasm", import.meta.url);
  fallback.initSync({ module: readFileSync(binary) });
  return fallback;
}

async function checkFallback(name, bytes, lean) {
  const fallback = await compatibleBuild(name);
  const control = new fallback.Emulator(),
    fresh = new fallback.Emulator();
  const validate = WebAssembly.validate;
  let restored;
  let attempts = 0;
  try {
    WebAssembly.validate = () => {
      attempts++;
      return false;
    };
    for (const machine of [control, fresh]) {
      machine.reset_bios(bytes);
      machine.set_fast_mode(true);
      machine.set_lean_cpu(lean);
    }
    // In lean mode let the workload become resident again after the failed handover.
    for (let field = 0; field < (lean ? 135 : 80); field++) control.advance_frame();
    assert.equal(attempts, 1);
    assert.equal(control.region_stats()[2], 0);
    assert.notEqual(control.read_long(ram), 0);
    restored = fresh.prepare_state(control.save_state());
    compareField(control, restored);
  } finally {
    WebAssembly.validate = validate;
    restored?.free();
    fresh.free();
    control.free();
  }
}
test("a browser without Wasm tail calls stays on the interpreter", () => checkFallback("timed", program(1), false));
test("lean restore without Wasm tail calls preserves ROM loop timing", () => checkFallback("rom", program(1), true));
test("lean restore without Wasm tail calls preserves writable loop timing", () =>
  checkFallback("writable", writableProgram(), true));

test("the compatible Wasm build rejects a resident lean state from the tail-call build", async () => {
  initSync({ module: readFileSync(new URL("../web/pkg/saturn_rust_bg.wasm", import.meta.url)) });
  const fallback = await compatibleBuild("cross-build");
  const source = new Emulator(),
    destination = new fallback.Emulator();
  let restored;
  try {
    const bytes = program(1);
    for (const machine of [source, destination]) {
      machine.reset_bios(bytes);
      machine.set_fast_mode(true);
    }
    // Timed playback uses the cache model with or without generated code.
    destination.prepare_state(source.save_state()).free();
    source.set_lean_cpu(true);
    destination.set_lean_cpu(true);
    for (let field = 0; field < 135; field++) source.advance_frame();
    assert.ok(source.region_stats()[2] > 0);
    const state = source.save_state();
    // With a delayed compiler failure the first restored field still
    // matched. Check through the next tier choice on the original build.
    restored = source.prepare_state(state);
    compareField(source, restored);
    compareField(source, restored);
    const before = destination.save_state();
    assert.throws(() => destination.prepare_state(state), /timing mode/);
    assert.equal(Buffer.compare(destination.save_state(), before), 0);
  } finally {
    restored?.free();
    destination.free();
    source.free();
  }
});

test("a full link table keeps warm code after a colliding address is declined", async () => {
  // A tiny table exercises exhaustion without compiling thousands of lines.
  // Keep the capacity override out of the production module's interface.
  const glue = readFileSync(new URL("../web/pkg/saturn_rust.js", import.meta.url), "utf8");
  const small = glue.replace("const linkLimit = 4096;", "const linkLimit = 7;");
  assert.notEqual(small, glue);
  const source = small + "\nexport const slots = () => links.length;";
  const api = await import("data:text/javascript;base64," + Buffer.from(source).toString("base64"));
  api.initSync({ module: readFileSync(new URL("../web/pkg/saturn_rust_bg.wasm", import.meta.url)) });
  const machine = new api.Emulator();
  try {
    function run(image) {
      machine.reset_bios(image);
      machine.set_fast_mode(true);
      for (let j = 0; j < 96; j++) machine.advance_frame();
      assert.equal(api.slots(), 7);
      return machine.region_stats()[2];
    }
    const warm = run(program(1));
    assert.ok(warm > 0);
    assert.equal(run(writableProgram()), warm);
    assert.ok(run(program(1)) > warm);
  } finally {
    machine.free();
  }
});

function callProgram(redirect) {
  const image = new Uint8Array(512 * 1024);
  const view = new DataView(image.buffer);
  const put = (pc, words) => words.forEach((word, j) => view.setUint16(pc + j * 2, word));
  view.setUint32(0, 0x200);
  view.setUint32(4, 0x060ff000);
  view.setUint32(0x280, 0xfffffe92);
  view.setUint32(0x284, 0x304);
  // Enable the cache and load a callee in the middle of a line into R2.
  put(0x200, [0xd11f, 0xe001, 0x2100, 0xd21f, 0xe340, 0xe000, 0xe700, 0xe600]);
  // Four JSR sites. TST and BF/S select an alternate callee every 256 calls.
  for (let j = 0; j < 4; j++) {
    put(0x210 + 16 * j, [0x7701, 0x420b, 0x7501, 0x7001, 0xc8ff, 0x8f01, 0x7401, 0x223a]);
  }
  put(0x250, [0xafde, 0x7901]);
  // Both RTS instructions increment R8 in their slots. The second callee
  // restores the usual target and counts its own executions in R10.
  if (redirect) {
    // MOV.L / LDS.L overwrite PR before RTS, even at a predicted call.
    view.setUint32(0x3c8, 0x380);
    view.setUint32(0x380, 0x216);
    put(0x304, [0xdb30, 0x4b26, 0x7601, 0x000b, 0x7801]);
  } else {
    put(0x304, [0x7601, 0x7601, 0x7601, 0x000b, 0x7801]);
  }
  put(0x344, [0x223a, 0x7a01, 0x000b, 0x7801]);
  return image;
}

async function checkCalls(redirect) {
  const glue = readFileSync(new URL("../web/pkg/saturn_rust.js", import.meta.url), "utf8");
  // Observe the actual installation of the predicted group without
  // exposing its state or any target through the production API.
  const source = glue + `
    // Distinct module for each fixture, including its private worker.
    // Redirect: ${redirect}
    export function installed() {
      return profile && !profile.awaiting && profile.last?.prediction === 0x304;
    }
  `;
  const api = await import("data:text/javascript;base64," + Buffer.from(source).toString("base64"));
  api.initSync({ module: readFileSync(new URL("../web/pkg/saturn_rust_bg.wasm", import.meta.url)) });
  const control = new api.Emulator(),
    candidate = new api.Emulator();
  try {
    for (const machine of [control, candidate]) {
      machine.reset_bios(callProgram(redirect));
      machine.set_fast_mode(true);
      machine.region_interpret(machine === control);
    }
    let installed = null;
    for (let field = 0; field < 230; field++) {
      for (const machine of [control, candidate]) machine.advance_frame();
      for (const key of ["registers", "special_registers", "instruction_count", "peripheral_clocks", "delay_target"]) {
        assert.deepEqual(candidate[key](), control[key](), key);
      }
      assert.deepEqual(candidate.audio_samples(8192), control.audio_samples(8192));
      if (installed === null && api.installed()) installed = candidate.registers()[10];
      if (installed !== null && candidate.registers()[10] > installed + 1000) break;
    }
    assert.ok(installed !== null, "no second-tier installation");
    assert.ok(candidate.registers()[10] > installed + 1000);
    assert.ok(candidate.region_stats()[2] > 0);
    assert.equal(control.region_stats()[2], 0);
  } finally {
    candidate.free();
    control.free();
  }
}

test("regrouped SH-2 calls check changing targets and delayed conditional exits", () => checkCalls(false));
test("regrouped SH-2 returns check PR after the callee overwrites it", () => checkCalls(true));
