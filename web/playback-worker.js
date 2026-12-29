// Original Rust Machine owner. The nested renderer consumes owned video data;
// this Worker sends every completed field and PCM packet to its owner.
import init, { Emulator } from "./pkg/saturn_rust.js";
import { VideoRenderClient } from "./video-render-client.js";
import { SoundClient, SOUND_TRANSPORT_METHODS } from "./sound-client.js";
import { ConsoleSaves, StateStore } from "./console-saves.js";
import { InputReceiver } from "./shared-ring.js";

const REFERENCE_HZ = 26874100;
const MAX_PACING_LAG_FIELDS = 16;
const RESET_PACING_GAP_FIELDS = 16;
// Half the Worklet ring leaves room for the stretcher's two-grain
// lookahead and for PCM already collected during startup.
const PCM_PACKET_FRAMES = 4096;
let machine, video, sound, epoch = 0, sequence = 0, playing = false, input = {};
let lastSize = [320, 224], peakPendingFrames = 0;
let inputs = new InputReceiver();
let run = Promise.resolve(), failed = false;
let resolvePresentation;
const presentation = new Promise(resolve => { resolvePresentation = resolve; });
let directPresentation = false;
let methods, saves, states;
const mediaChange = method => method?.startsWith("reset_") || method?.startsWith("mount_")
  || method === "clear_media" || method === "set_cartridge";
const liveDiscChange = method => method === "set_cd_cover_open" || method === "insert_open_disc"
  || method === "insert_open_cue" || method === "remove_open_disc";
const saveExport = method => method === "export_backup_ram" || method === "export_cartridge_backup_ram"
  || method === "export_smpc_battery" || method === "export_battery_recovery";
const backupReplacement = method => method === "import_backup_ram" || method === "import_cartridge_backup_ram";
const saveReplacement = method => backupReplacement(method) || method === "import_battery_recovery";
let playWanted = false, playOptions = { paced: true };
let reportedVideoError = false;
const pending = new Map();
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));

function fatal(error) {
  if (failed) return;
  failed = true;
  playing = false;
  self.postMessage({ type: "fatal", message: String(error?.message ?? error) });
  sound?.close();
  video?.close();
  self.close();
}
function playbackError(error) {
  playing = false;
  playWanted = false;
  if (error === video.error) {
    if (reportedVideoError) return;
    reportedVideoError = true;
  }
  self.postMessage({ type: "playback-error", epoch, message: String(error?.message ?? error) });
}
const ready = init().then(async () => {
  machine = new Emulator();
  if (!machine.enable_video_transport) throw new Error("Use the renderer-enabled Wasm build");
  const { port, canvas, persistSaves } = await presentation;
  directPresentation = Boolean(port);
  video = new VideoRenderClient({ presentationPort: port, displayCanvas: canvas });
  sound = new SoundClient(machine);
  await Promise.all([video.ready, sound.ready]);
  video.activate();
  if (!machine.enable_video_transport(true)) throw new Error("Renderer requires a pristine Machine");
  if (persistSaves) {
    saves = new ConsoleSaves(machine, status => self.postMessage({ type: "save-status", status }));
    await saves.restore();
    states = new StateStore(saves);
    setInterval(() => saves.poll(), 1000);
  }
  // Playback uses relaxed CPU/device interleaving for real-time speed.
  machine.set_fast_mode(true);
  methods = new Set(Object.getOwnPropertyNames(Emulator.prototype).filter(name =>
    !name.startsWith("_") && !SOUND_TRANSPORT_METHODS.has(name) && !["constructor", "free", "save_state", "prepare_state", "video_boundary", "state_identity", "enable_video_transport", "enable_video_journal", "stop_execution"].includes(name)
    && typeof machine[name] === "function"));
  if (saves) {
    methods.add("export_battery_recovery");
    methods.add("import_battery_recovery");
  }
  self.postMessage({ type: "ready", methods: [...methods], view: view() });
}).catch(fatal);
let control = ready;

function applyInput() {
  machine.set_buttons(input.buttons ?? 0);
  machine.set_port2_buttons(input.port2Buttons ?? 0);
  for (const [port, state] of (input.ports ?? []).entries()) {
    if (port > 1) break;
    if (!state) continue;
    if (state.pad3d) {
      const p = state.pad3d;
      machine.set_3d_pad(port, Boolean(p.connected), p.x ?? 128, p.y ?? 128, p.right ?? 0, p.left ?? 0);
      machine.set_3d_pad_digital(port, state.digital ?? 0);
    } else if (state.analog) {
      const p = state.analog;
      machine.set_analog(port, Boolean(p.connected), p.x ?? 128, p.y ?? 128, p.throttle ?? 0);
    }
  }
}
// Physical trigger hysteresis observes every host report, even when
// several reports arrive before the next guest execution command.
const takeInput = report => { input = report; if (machine) applyInput(); };
async function drain() {
  await Promise.all([...pending.values()].map(item => item.done));
}
// Settlement can replay more than one ring of delayed Sound output. Send
// it before advancing Sound again, or fresh samples can evict the oldest
// ones. stop() has drained all fields, so only one packet needs credit.
async function drainSettledAudio() {
  while (playing) {
    const pcm = machine.audio_samples(PCM_PACKET_FRAMES);
    if (!pcm.length) break;
    const { port1, port2 } = new MessageChannel();
    const accepted = new Promise(resolve => { port1.onmessage = resolve; });
    self.postMessage({ type: "audio-backlog", epoch, pcm, port: port2 }, [pcm.buffer, port2]);
    await accepted;
    port1.close();
  }
}
// Start replay while the board finishes an expensive field. The previous
// receipt estimates the cost of replay. Allow one millisecond for the next
// Sound yield and transport. At most one extra chunk leaves the producer.
// The field marker, input sample and presentation stay on their usual paths.
function replayAtYield(deadline) {
  if (!Number.isFinite(deadline) || !video.replayMs) return;
  const start = deadline - video.replayMs - 1;
  // An outstanding presentation already overlaps this field. Keep the
  // usual deadline in that case, including when audio holds the receipt.
  const available = pending.size === 0 && video.lastReceiptAt !== undefined;
  const idle = available && performance.now() - video.lastReceiptAt >= 1.5;
  let sent = false, yields = 0;
  return () => {
    if (sent) return;
    const now = performance.now();
    // Eleven regular Sound yields cover about three quarters of an NTSC
    // field at the default interval. Holds can also yield, so this is only
    // a hint that enough lines are ready to make a transfer worthwhile.
    // Restart an idle renderer after 14 ms, or give replays longer than
    // 5 ms up to 3 ms of extra overlap with the end of the field.
    const overlap = available && ++yields >= 11 && (
      (idle && now - video.lastReceiptAt >= 14) || (video.replayMs > 5 && now >= start - 3)
    );
    if (now >= start || overlap) {
      machine.flush_video_output();
      sent = true;
    }
  };
}
async function produce(automatic = false, deadline = Infinity) {
  while (pending.size >= 2) await pending.values().next().value.done;
  await video.waitForCapacity();
  if (automatic && !playing) return null;
  video.activate();
  inputs.take(epoch, takeInput);
  applyInput();
  const beforeField = Number(machine.frames());
  const beforeClock = Number(machine.peripheral_clocks());
  const replay = replayAtYield(deadline);
  await sound.advanceField(inputs.ring ? () => { inputs.take(epoch, takeInput, true); replay?.(); } : replay);
  const fields = Number(machine.frames());
  if (fields !== beforeField + 1) throw new Error("Producer did not complete exactly one field");
  const clocks = Number(machine.peripheral_clocks());
  const pcm = machine.audio_samples(PCM_PACKET_FRAMES);
  const id = sequence++, fieldEpoch = epoch;
  let acknowledge;
  const presented = new Promise(resolve => { acknowledge = resolve; });
  const identity = { sequence: id, epoch: fieldEpoch, fields, clocks, view: liveView() };
  // A stepped field is observed: its picture goes to the page as pixels.
  const done = video.submit(fields, { presentation: identity, observe: !automatic }).then(receipt => {
    lastSize = [receipt.width, receipt.height];
    if (!directPresentation) self.postMessage({ type: "frame", sequence: id, epoch: fieldEpoch, fields, clocks,
      width: receipt.width, height: receipt.height, pixels: receipt.pixels, view: identity.view }, [receipt.pixels.buffer]);
    return presented;
  }).then(() => { pending.delete(id); });
  done.catch(error => {
    // The renderer can fail with fields in flight. Keep the Machine and its
    // battery-backed data available for recovery.
    if (error === video.error) {
      pending.delete(id);
      playbackError(error);
    } else fatal(error);
  });
  pending.set(id, { epoch: fieldEpoch, acknowledge, done, presented: false });
  peakPendingFrames = Math.max(peakPendingFrames, pending.size);
  // Both arrays are owned, not borrowed Wasm views. Main-thread presentation
  // acknowledges the frame; the two-field bound also bounds pending PCM.
  self.postMessage({ type: "audio", sequence: id, epoch: fieldEpoch, pcm }, [pcm.buffer]);
  return (clocks - beforeClock) * 1000 / REFERENCE_HZ;
}
// Only scalar player status travels during continuous playback. Register
// arrays and diagnostic hashes remain paused-query work.
function liveView() {
  return { status: machine.status(), mode: machine.mode(),
    addressErrorPending: machine.address_error_pending(), hardwareWakePossible: machine.hardware_wake_possible() };
}
function view() {
  return { ...liveView(), clocks: Number(machine.peripheral_clocks()), frames: Number(machine.frames()), width: lastSize[0], height: lastSize[1],
    registers: [...machine.registers()], special: [...machine.special_registers()],
    instructions: machine.instruction_count(), exceptions: machine.exception_count(),
    lastException: machine.last_exception(), delayTarget: machine.delay_target() };
}
// A display that drew the last field itself leaves the page's own canvas
// behind. Once playback rests, bring the presented picture there, ahead of
// the command's result: paused, the page holds what the screen shows.
async function still() {
  if (playing || failed || !video?.shownByDisplay) return;
  try {
    machine.flush_video_output();
    const receipt = await video.submit(Number(machine.frames()), { observe: true });
    if (receipt.pixels) self.postMessage({ type: "still", epoch, width: receipt.width, height: receipt.height,
      pixels: receipt.pixels }, [receipt.pixels.buffer]);
  } catch (error) {
    if (error !== video.error) throw error;
  }
}
async function capture(capturePixels) {
  video.activate();
  machine.flush_video_output();
  const receipt = await video.submit(Number(machine.frames()), { capture: capturePixels });
  lastSize = [receipt.width, receipt.height];
  return receipt;
}
async function invoke(data) {
  // Stopping here finishes the current field with canonical Sound state and
  // drains presentation receipts before a live CD mutation. Only cold boot
  // operations reset either transport or invalidate the playback epoch.
  await stop();
  if (!Array.isArray(data.operations) || data.operations.length < 1 || data.operations.length > 65536)
    throw new Error("Invalid debugger operation batch");
  if (data.epoch !== undefined) epoch = data.epoch;
  const values = [];
  let resetSound = false;
  for (const { method, args } of data.operations) {
    const result = { ok: true, value: undefined };
    try {
      if (!methods.has(method) || !Array.isArray(args)) throw new Error("Unknown emulator method");
      if (saveExport(method)) {
        result.value = method === "export_battery_recovery" ? saves.exportBatteryRecovery() : machine[method](...args);
        values.push(result);
        continue;
      }
      if (saves && mediaChange(method)) await saves.flush({ checkpoint: true });
      if (method.startsWith("reset_") || method === "clear_media" || method === "set_cartridge") resetSound = true;
      video.activate();
      if (method === "set_cartridge") input = {};
      applyInput();
      if (method === "framebuffer" || method === "video_width" || method === "video_height") {
        const receipt = await capture(method === "framebuffer");
        result.value = method === "framebuffer" ? receipt.pixels : method === "video_width" ? receipt.width : receipt.height;
      } else if (saves && saveReplacement(method)) {
        const options = { sessionOnly: args[1] === true };
        if (method === "import_battery_recovery") await saves.importBatteryRecovery(args[0], options);
        else await saves.replace(method === "import_backup_ram" ? 0 : 1, args[0], options);
        result.reportsTransportError = true;
        result.value = { transportError: null };
        // Paused guest code and queued SMPC commands can overwrite replaced data.
        input = {};
        resetSound = true;
        machine.stop_execution();
      } else if (method === "set_cartridge") {
        let cartridgeError = null;
        try { machine.set_cartridge(...args); }
        catch (error) { cartridgeError = String(error?.message ?? error); }
        // Installation precedes the cold boot and transport reset, either of which can fail.
        result.value = { slot: machine.cartridge(), cartridgeError, transportError: null };
        result.reportsTransportError = true;
      } else {
        result.value = machine[method](...args);
        // Pay the one full-content hash while loading the disc. The immutable
        // medium caches it across resets and all later running checkpoints.
        if (states && (method.startsWith("mount_") || method.startsWith("insert_open_") ||
            method === "reset_cue" || method === "reset_disc")) machine.state_identity();
      }
    } catch (error) {
      const message = String(error?.message ?? error);
      if (result.reportsTransportError) result.value.transportError = message;
      else {
        values.push({ ok: false, error: message });
        continue;
      }
    }
    values.push(result);
  }
  let pausedView;
  try {
    if (resetSound) await sound.reset();
    // Also acknowledge chunks generated by long paused debugger runs.
    if (data.operations.some(({ method }) => !saveExport(method) && !liveDiscChange(method))) await capture(false);
    pausedView = view();
    if (playWanted) await start(playOptions);
  } catch (error) {
    // Save data and the installed slot remain available after transport errors.
    const hasRecoveryResult = values.some((result, index) =>
      result.ok && (result.reportsTransportError || saveExport(data.operations[index].method)));
    if (!hasRecoveryResult) throw error;
    const message = String(error?.message ?? error);
    for (const [index, result] of values.entries()) {
      if (result.reportsTransportError) result.value.transportError ??= message;
      else if (result.ok && !saveExport(data.operations[index].method)) values[index] = { ok: false, error: message };
    }
  }
  return { values, epoch, view: pausedView ?? view() };
}
function snapshot() {
  return {
    frames: Number(machine.frames()), clocks: Number(machine.peripheral_clocks()),
    registers: [...machine.registers()], special: [...machine.special_registers()],
    instructions: machine.instruction_count(), exceptions: machine.exception_count(),
    status: machine.status(), addressErrorPending: machine.address_error_pending(),
    slaveRegisters: [...machine.slave_registers()], slaveInstructions: machine.slave_instruction_count(),
    slavePc: machine.slave_pc(), slaveExceptions: machine.slave_exception_count(),
    soundPc: machine.sound_pc(), soundInstructions: machine.sound_instruction_count(),
    soundRegisters: [...machine.sound_registers()], soundHalted: machine.sound_halted(),
    audioGenerated: machine.audio_generated(), audioDropped: machine.audio_dropped(),
    width: lastSize[0], height: lastSize[1], pendingFrames: pending.size, pendingRenderFrames: video.pending.size, peakPendingFrames,
    coreHashes: machine.loop_state_hashes ? [...machine.loop_state_hashes()] : null,
    soundTransport: { ...sound.stats, disabled: sound.disabled, shared: Boolean(sound.link && !sound.remoteFailure),
      remote: machine.remote_sound_stats ? [...machine.remote_sound_stats()] : null },
    inputTransport: { ...inputs.stats },
  };
}
async function stop() {
  playing = false;
  await run;
  // Paused operations observe canonical Sound on this Machine.
  await sound?.settleAtBoundary();
  try { await drain(); }
  catch (error) {
    if (error !== video.error) throw error;
  }
}
async function reset(data) {
  await stop();
  await saves?.flush({ checkpoint: true });
  epoch = data.epoch;
  input = {};
  video.activate();
  if (data.mode === "bios") machine.reset_bios(data.rom);
  else if (data.mode === "fixture") machine.reset_hle();
  else if (data.mode === "disc" && data.cue) machine.reset_cue(data.cue, data.names, data.lengths, data.bytes);
  else if (data.mode === "disc" && data.bytes) machine.reset_disc(data.bytes);
  else if (data.mode === "disc") machine.reset_loaded_disc();
  else throw new Error("Unknown boot mode");
  if (data.mode === "bios" && data.cue) machine.mount_cue(data.cue, data.names, data.lengths, data.bytes);
  else if (data.mode === "bios" && data.bytes) machine.mount_disc(data.bytes);
  await sound.reset();
  lastSize = [320, 224];
  return snapshot();
}
const MAX_STATE = 32 * 1024 * 1024 + 44;
const magic = new TextEncoder().encode("SRPLAY01");
const identity = () => Array.from(machine.state_identity(), b => b.toString(16).padStart(2, "0")).join("");

async function packState(board, renderer) {
  const length = new DataView(new ArrayBuffer(4));
  length.setUint32(0, board.length);
  const body = new Blob([magic, length, board, renderer]);
  const hash = await crypto.subtle.digest("SHA-256", await body.arrayBuffer());
  return new Blob([body, hash], { type: "application/octet-stream" });
}

async function unpackState(blob) {
  if (!(blob instanceof Blob) || blob.size < 132 || blob.size > MAX_STATE) throw new Error("Missing or invalid Saturn state");
  const bytes = new Uint8Array(await blob.arrayBuffer());
  const end = new DataView(bytes.buffer).getUint32(8) + 12;
  if (!magic.every((byte, i) => bytes[i] === byte) || end < 56 || end > bytes.length - 76 ||
      end - 12 > 16 * 1024 * 1024 || bytes.length - end - 32 > 16 * 1024 * 1024) {
    throw new Error("Unsupported Saturn state format");
  }
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes.subarray(0, -32)));
  if (!hash.every((byte, i) => bytes[bytes.length - 32 + i] === byte)) throw new Error("Damaged Saturn state");
  return [bytes.subarray(12, end), bytes.slice(end, -32)];
}

function thumbnail({ pixels, width, height }) {
  const preview = new Uint8ClampedArray(160 * 120 * 4);
  for (let y = 0; y < 120; y++) {
    for (let x = 0; x < 160; x++) {
      const i = (Math.floor(y * height / 120) * width + Math.floor(x * width / 160)) * 4;
      preview.set(pixels.subarray(i, i + 4), (y * 160 + x) * 4);
    }
  }
  return preview;
}

async function savePoint({ action, session, target: id }) {
  const started = performance.now();
  await stop();
  const automatic = action === "checkpoint";
  await Promise.all([saves.flush(), sound.waitForSettlement()]);
  if (saves.error) throw saves.error;
  video.activate();
  machine.flush_video_output();
  const native = automatic && states.capture();
  const rendering = video.state("capture", { boundary: machine.video_boundary(), preview: !automatic });
  let picture, board;
  try { board = machine.save_state(); }
  finally { picture = await rendering; }
  const captureMs = performance.now() - started;
  // All bytes are now owned. Playback can overlap hashing and strict storage.
  if (playWanted) await start(playOptions);
  const blob = await packState(board, picture.bytes);
  if (automatic) await states.writeCheckpoint({ ...session, blob }, native);
  else id = await states.update(identity(), id, { blob, preview: thumbnail(picture) });
  return { id, size: blob.size, captureMs };
}

async function restorePoint({ action, target: id, file }) {
  const automatic = action === "resume";
  const session = automatic ? await states.read("session") : null;
  const blob = automatic ? session?.blob : file ?? await states.read("manual/" + id);
  const [board, bytes] = await unpackState(blob);
  const next = machine.prepare_state(board);
  let unused = next;
  try {
    const picture = await video.state("prepare", { boundary: next.video_boundary(), bytes });
    if (action === "import") {
      return { id: await states.update(identity(), "", { blob, preview: thumbnail(picture) }) };
    }
    saves.stateTransaction = true;
    while (saves.saving) await saves.saving;
    if (saves.error) throw saves.error;
    const resume = automatic ? await states.validateResume(session, next) : undefined;
    // Drain both Sound streams before switching the Machine they write to.
    await sound.reset();
    await video.state("swap");
    try {
      if (!automatic) await states.writeSession({}, next);
    } catch (error) {
      await video.state("swap");
      throw error;
    }
    // Commit. The renderer swap and any durable writes have succeeded.
    // From here the page must receive the new epoch and picture.
    unused = machine;
    machine = next;
    sound.remoteOn = false;
    sound.machine = machine;
    states.installed(machine, resume);
    input = {};
    epoch++;
    lastSize = [picture.width, picture.height];
    return { ...picture, epoch, view: view(), coverOpen: machine.state_cover_open() };
  } finally {
    saves.stateTransaction = false;
    // Cleanup cannot veto a commit or mask an earlier transaction error.
    try { unused.free(); } catch (error) { console.warn("Machine cleanup failed", error); }
    try { video.discard(); } catch (error) { console.warn("Renderer cleanup failed", error); }
  }
}

async function stateCommand(data) {
  if (!states) throw new Error("Local saves disabled");
  try {
    switch (data.action) {
      case "session": {
        const session = await states.session();
        if (!session?.blob) return null;
        const { blob, ...metadata } = session;
        return metadata;
      }
      case "sync-clock":
        await stop();
        return await states.syncClock();
      case "forget": return await states.writeSession({});
      case "list": return await states.list(data.manageOnly ? null : identity());
      case "delete": return await states.update(null, data.target, null);
      case "export": return await states.read("manual/" + data.target);
      case "recovery": return await states.read("recovery");
      case "checkpoint": case "save":
        return await savePoint(data);
      case "resume": case "load": case "import":
        await stop();
        return await restorePoint(data);
      default: throw new Error("Unknown save state command");
    }
  } finally {
    if (playWanted && !playing) await start(playOptions);
  }
}

async function start({ paced = true } = {}) {
  await stop();
  playing = playWanted;
  run = (async () => {
    await drainSettledAudio();
    let due = performance.now();
    let previousCompletion = due, previousPeriod = 0;
    while (playing) {
      if (paced && due > performance.now()) await delay(due - performance.now());
      const period = await produce(true, paced && previousPeriod ? due + previousPeriod : Infinity);
      if (period == null) break;
      previousPeriod = period;
      due += period;
      const now = performance.now();
      const budget = period * MAX_PACING_LAG_FIELDS;
      // Keep bounded catch-up time after a sequence of expensive fields.
      // A single long gap starts a new pacing phase on return.
      if (now > due && now - previousCompletion >= period * RESET_PACING_GAP_FIELDS) {
        due = now;
      } else if (now - due >= budget) {
        due = now - budget;
      }
      previousCompletion = now;
    }
  })().catch(error => playbackError(error));
  return { playing: true, epoch };
}
async function dispatch(data) {
  switch (data.command) {
    case "state": return stateCommand(data);
    case "reset": return reset(data);
    case "play": return start(data);
    case "pause": await stop(); await saves?.flush({ checkpoint: true }); return snapshot();
    case "view": await stop(); await saves?.flush({ checkpoint: data.checkpoint === true }); applyInput(); return { epoch, view: view() };
    case "retry-saves": {
      await stop();
      epoch = data.epoch;
      const resetRequired = Boolean(await saves?.flush({ retry: true }));
      let transportError = null;
      if (resetRequired) {
        // A guest that ran before the restore may still act on the old data.
        machine.stop_execution();
        input = {};
        lastSize = [320, 224];
        try { await sound.reset(); }
        catch (error) { transportError = String(error?.message ?? error); }
      }
      return { epoch, view: view(), resetRequired, transportError };
    }
    case "advance": {
      await stop();
      if (!Number.isInteger(data.fields) || data.fields < 1 || data.fields > 8) throw new Error("Advance one to eight fields");
      for (let i = 0; i < data.fields; i++) await produce();
      await drain();
      return data.inspect === false ? { frames: Number(machine.frames()), clocks: Number(machine.peripheral_clocks()),
        pendingFrames: pending.size, peakPendingFrames } : snapshot();
    }
    case "inspect": await stop(); return snapshot();
    case "invoke": return invoke(data);
    default: throw new Error("Unknown playback command");
  }
}
// The display's canvas arrives ahead of the presentation.
let offeredCanvas = null;
self.onmessage = ({ data }) => {
  if (data.type === "display-canvas") { offeredCanvas = data.canvas; return; }
  if (data.type === "presentation") {
    inputs = new InputReceiver(data.inputs, data.inputSerial);
    resolvePresentation({ port: data.port, canvas: offeredCanvas, persistSaves: data.persistSaves });
    offeredCanvas = null;
    return;
  }
  if (data.type === "presented") {
    const item = pending.get(data.sequence);
    if (!item && video?.error) return;
    if (!item || item.epoch !== data.epoch || item.presented) { fatal(new Error("Unexpected presentation receipt")); return; }
    item.presented = true;
    item.acknowledge();
    return;
  }
  if (data.type === "input") {
    inputs.message(data, epoch, takeInput);
    return;
  }
  if (data.type !== "command") { fatal(new Error("Unknown playback message")); return; }
  if (data.command === "play") {
    reportedVideoError = false;
    playWanted = true;
    playOptions = { paced: data.paced !== false };
  } else if (data.command === "state") {
    if (["resume", "load"].includes(data.action)) playWanted = false;
  } else {
    playing = false;
    if (data.command !== "invoke" || data.operations?.some(op => mediaChange(op.method) || saveReplacement(op.method))) playWanted = false;
  }
  control = control.then(async () => {
    try {
      const result = await dispatch(data);
      await still();
      self.postMessage({ type: "result", id: data.id, result });
    }
    catch (error) { self.postMessage({ type: "error", id: data.id, message: String(error?.message ?? error) }); }
  }).catch(fatal);
};
