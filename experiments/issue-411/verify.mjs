// Real Wasm owner differential. Drain in opposite orders, including at holds.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fieldGraph } from "./graph.mjs";

const pkg = process.argv[2] ?? "web/pkg";
const { initSync, Emulator, VideoRenderer, RemoteSoundOwner } =
  await import("../../" + pkg + "/saturn_rust.js");
initSync({module:readFileSync(pkg + "/saturn_rust_bg.wasm")});

function frontier(time) {
  const b = new Uint8Array(9);
  b[0] = 4;
  new DataView(b.buffer).setBigUint64(1,time,true);
  return b;
}

// Equal-time records, an enable, overlapping writes, unknown input and
// a newly discovered read all fence a partially filled group.
for (const fence of [frontier(1n), frontier(3n), [3,1,0,0,0,0,0,0,0,1],
  [2,1,0,0,0,0,0,0,0,0,0,160,5,1,7], [99], []]) {
  const input = [frontier(1n), Uint8Array.from(fence)];
  const sent = [];
  const next = fieldGraph({
    take_remote_sound_messages: () => input.shift(),
    remote_sound_time: () => 1n,
    flush_video_output: () => assert.fail("crossed fence"),
  }, bytes => sent.push(...bytes));
  next(1);
  next(fence.length ? 1 : 2);
  assert.deepEqual(sent, [...frontier(1n), ...fence]);
}

function run(name, policy, lean, fast, mutant = false) {
  const rom = new Uint8Array(readFileSync("target/411/" + name + ".bin"));
  let board = new Emulator(), video = new VideoRenderer(), owner = new RemoteSoundOwner();
  const raster = [], sound = [], results = [];
  globalThis.__saturnVideoChunk = bytes => raster.push(bytes.slice());
  assert(board.enable_video_transport(true));
  board.set_fast_mode(fast);
  board.set_lean_cpu(lean);
  board.reset_bios(rom);
  let releases = 0, holds = 0;
  const output = [];
  function drain() {
    const render = () => { while (raster.length) video.replay(raster.shift()); };
    if (policy === "video") render();
    while (sound.length) {
      owner.receive(sound.shift());
      board.push_remote_sound_pcm(owner.interval(), owner.take_pcm());
    }
    render();
  }
  function finish(held = false) {
    drain();
    const at = board.remote_sound_time();
    if (at == null) return;
    if (mutant && held) owner.receive(frontier(at + 256n));
    const delta = owner.finish(at);
    board.restore_remote_sound(owner.take_pcm(), delta);
  }
  try {
    for (let field = 0; field < 8; field++) {
      if (field === 6) {
        board.reset_bios(rom);
        board.reset_remote_sound();
        owner.free();
        owner = new RemoteSoundOwner();
      }
      board.set_remote_sound(true);
      const schedule = fieldGraph(board, bytes => sound.push(bytes));
      for (;;) {
        const progress = board.advance_remote_sound_field();
        if (policy === "fixed") {
          const bytes = board.take_remote_sound_messages();
          if (bytes.length) sound.push(bytes);
          drain();
        } else if (schedule(progress)) releases++;
        if (progress === 2) {
          holds++;
          finish(true);
        }
        if (!progress) break;
      }
      finish();
      board.flush_video_output();
      drain();
      assert.deepEqual(board.video_boundary(), video.video_boundary());
      const pcm = board.audio_samples(8192);
      results.push([board.frames(), board.peripheral_clocks(), board.registers(),
        board.slave_registers(), board.sound_registers(), video.framebuffer(), pcm]);
      if (field < 6) {
        output.push(new BigUint64Array([BigInt(board.peripheral_clocks())]), board.registers(),
          Uint32Array.of(board.special_registers()[0]), board.slave_registers(),
          Uint32Array.of(board.slave_pc()), video.framebuffer(), pcm);
      }
      if ([2,5,7].includes(field)) {
        const state = board.save_state();
        drain();
        const image = video.save_state();
        results.push([state, image]);
        if (field === 2) {
          const restored = board.prepare_state(state);
          board.free();
          board = restored;
          video.free();
          video = VideoRenderer.prepare_state(image);
          owner.free();
          owner = new RemoteSoundOwner();
        }
      }
    }
    if (process.env.NATIVE === "1") {
      const native = readFileSync("target/411/"+name+"-"+lean+"-"+fast+".ref");
      const actual = Buffer.concat(output.map(a => Buffer.from(a.buffer,a.byteOffset,a.byteLength)));
      assert(actual.equals(native), [name,policy,lean,fast,actual.findIndex((b,i) => b!==native[i])].join(" "));
    }
    return {results, releases, holds};
  } finally {
    board.free();
    owner.free();
    video.free();
  }
}

for (const name of ["cpu","av","poll","sh7604","slave-raster","dual-sh2","scsp-dma","video-writes"]) {
  for (const [lean,fast] of [[true,true],[false,true],[false,false]]) {
    const fixed = run(name,"fixed",lean,fast);
    for (const order of ["video","sound"]) {
      const candidate = run(name,order,lean,fast);
      assert.equal(candidate.holds, fixed.holds);
      for (const [i, row] of fixed.results.entries()) {
        for (const [j, expected] of row.entries()) {
          const actual = candidate.results[i][j];
          if (ArrayBuffer.isView(actual)) {
            assert(Buffer.from(actual.buffer,actual.byteOffset,actual.byteLength)
              .equals(Buffer.from(expected.buffer,expected.byteOffset,expected.byteLength)),
              name + " record " + i + " column " + j);
          } else assert.equal(actual,expected);
        }
      }
      if (!fast) assert.equal(candidate.releases,0);
      if (fast && name === "poll") assert(candidate.holds);
      if (fast && name === "av") assert(candidate.releases);
      console.log(name,lean,fast,order,candidate.holds,candidate.releases);
    }
  }
}
assert.throws(() => run("poll","sound",true,true,true), /not a slice after/);
console.log("detected premature confirmation");

// Feed a real owner two controlled writes at the same clock, behind a
// queued frontier. Reversing the WAW edge changes the CPU's observed word.
function tiedWrites(reverse) {
  const m = new Emulator(), owner = new RemoteSoundOwner();
  try {
    m.set_fast_mode(true);
    m.reset_bios(new Uint8Array(readFileSync("target/411/av.bin")));
    m.advance_video_field();
    m.advance_video_field();
    m.set_remote_sound(true);
    assert.equal(m.advance_remote_sound_field(),1);
    owner.receive(m.take_remote_sound_messages());
    assert.equal(m.advance_remote_sound_field(),1);
    const time = m.remote_sound_time();
    const packets = [m.take_remote_sound_messages()];
    const step = fieldGraph({
      remote_sound_time: () => time,
      take_remote_sound_messages: () => packets.shift(),
      flush_video_output: () => assert.fail("write joined a pure advance"),
    }, bytes => owner.receive(bytes));
    const address = 0x05a04000;
    for (const value of [0x1234,0xabcd]) {
      const record = new Uint8Array(16), view = new DataView(record.buffer);
      record[0] = 2;
      view.setBigUint64(1,time,true);
      view.setUint32(9,address,true);
      record[13] = 2;
      view.setUint16(14,value);
      packets.push(record);
    }
    step(1);
    if (reverse) packets.reverse();
    step(1);
    step(1);
    const delta = owner.finish(time);
    m.restore_remote_sound(owner.take_pcm(), delta);
    return m.read_word(address);
  } finally {
    m.free();
    owner.free();
  }
}
assert.equal(tiedWrites(false),0xabcd);
assert.equal(tiedWrites(true),0x1234);
console.log("observed last writer in each tie order");
