import { AudioOutput } from "./audio.js";
import { BIOS_SIZE, clearSelectedBios, identifyBios, listBios, readBios, rememberBios, removeBios, selectedBios, validBios } from "./bios-library.js";
import { BATTERY_RECOVERY_SIZE } from "./console-saves.js";
import { CrtDisplay } from "./crt-display.js";
import { GpuDisplay } from "./gpu-display.js";
import { listDiscs, readDiscCopy, rememberDisc, removeDiscCopy, selectDiscCopy, selectedDisc } from "./disc-library.js";
import { stickMask } from "./joystick.js";
import { readPreferences, requestPersistence, savePreferences } from "./player-settings.js";
import { screenWakeLock } from "./screen-wake-lock.js";
import { WorkerEmulator } from "./worker-emulator.js";
const $ = (id) => document.getElementById(id);

// Shared memory between the player's threads needs a cross-origin isolated
// page. The service worker adds the headers for it unless this browser
// turned that off: ?isolate=0 turns it off, ?isolate=1 on again. A first
// visit is answered before the service worker exists, a page that asked for
// a change was loaded before it, and a forced reload bypasses the service
// worker, so a page that is not in the state the setting asks for reloads
// once. It does so only while nobody has used it: after an event of a
// pointer, a key, a control or a drag, with a dialog open, or once play has
// begun, it stays as it is, which works either way, and the next visit is in
// that state. Without isolation the threads exchange messages.
let pageUsed = false;
for (const type of ["pointerdown", "mousedown", "touchstart", "click", "keydown", "input", "change", "dragenter", "dragover", "drop"]) {
  window.addEventListener(type, () => { pageUsed = true; }, { capture: true, once: true, passive: true });
}
// Records this browser's choice, if one is given, and asks the active
// worker what it now answers with. The page writes the choice itself as
// well: the active worker may still be a release from before this setting.
// `failed` is the note of a player that could not start isolated; it turns
// isolation off until the next release or until ?isolate=1.
async function isolationSetting({ active, scope }, enabled, failed) {
  const off = `saturn-rust:isolation-off:${scope}`, note = `saturn-rust:isolation-failed:${scope}`;
  if (enabled !== undefined) await (enabled ? caches.delete(off) : caches.open(off));
  if (enabled || failed === false) await caches.delete(note);
  else if (failed) await caches.open(note);
  return new Promise((resolve, reject) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = ({ data }) => resolve(data.isolated);
    setTimeout(() => reject(new Error("No isolation reply")), 10000);
    active.postMessage({ type: "isolation", enabled }, [port2]);
  });
}
// Whether the page is reloading itself for it.
export let isolationReload;
async function isolatePage() {
  // The first marks a tab that has reloaded, the second a browser whose
  // reloaded page was still not isolated: its later tabs do not try.
  const key = "saturn-rust:isolation-reload", unavailable = "saturn-rust:isolation-unavailable";
  try {
    const wanted = { 1: true, 0: false }[new URLSearchParams(location.search).get("isolate")];
    const isolated = await isolationSetting(await navigator.serviceWorker.ready, wanted);
    if (isolated === globalThis.crossOriginIsolated) {
      sessionStorage.removeItem(key);
      if (isolated) localStorage.removeItem(unavailable);
    } else if (sessionStorage.getItem(key)) {
      if (isolated) { localStorage.setItem(unavailable, "1"); sessionStorage.removeItem(key); }
    } else if (typeof globalThis.crossOriginIsolated === "boolean" && top === window
        && !(isolated && localStorage.getItem(unavailable))
        && !pageUsed && !sessionStarted && !document.querySelector("dialog[open]") && (isolated || wanted === false)) {
      sessionStorage.setItem(key, "1");
      location.reload();
      return true;
    }
  } catch { /* The player works without isolation. */ }
  return false;
}
// A player that cannot start reloads its page once where that can help:
// - A page its service worker does not control (a forced reload) can mix
//   two releases, its own scripts from the network and its Workers' from
//   the worker's cache. A plain reload is answered by one release.
// - An isolated page turns isolation off for this browser first. If the
//   player then starts, isolation was the reason and stays off until the
//   next release or ?isolate=1; if it fails again it was not, and the note
//   is taken back.
const startRecovery = "saturn-rust:start-recovery";
async function recoverStart() {
  try {
    const registration = await navigator.serviceWorker?.getRegistration();
    if (!registration?.active) return false;
    // The page may be about to reload for its setting anyway.
    const pause = new Promise(resolve => setTimeout(resolve, 12000, false));
    if (await Promise.race([offlinePlayer.then(() => isolationReload), pause])) return true;
    const tried = sessionStorage.getItem(startRecovery);
    if (tried) {
      if (tried === "isolation") await isolationSetting(registration, undefined, false);
      return false;
    }
    const reason = !navigator.serviceWorker.controller ? "release" : globalThis.crossOriginIsolated ? "isolation" : null;
    if (!reason) return false;
    sessionStorage.setItem(startRecovery, reason);
    if (reason === "isolation") await isolationSetting(registration, undefined, true);
    location.reload();
    return true;
  } catch { /* The failure is reported as it is. */ }
  return false;
}
async function prepareOfflinePlayer() {
  const status = $("offline-status");
  try {
    if (!navigator.serviceWorker) return;
    status.textContent = "Preparing the offline player…";
    const registration = await navigator.serviceWorker.register("./service-worker.js", { scope: "./" });
    isolationReload = isolatePage();
    const worker = registration.active ?? registration.waiting ?? registration.installing;
    const update = () => {
      if (worker.state === "activated") status.textContent = "Ready for offline use.";
      if (worker.state === "redundant") status.textContent = "Offline setup unavailable.";
    };
    worker.addEventListener("statechange", update);
    update();
  } catch {
    status.textContent = "Offline setup unavailable.";
  }
}
const offlinePlayer = prepareOfflinePlayer();

const hex = (value) => `0x${value.toString(16).toUpperCase().padStart(8, "0")}`;
export let emulator;
let pendingDisc = null;
let discMount = null;
let loadedDisc = false;
let discCandidate = "";
let discId = null;
let deferredDisc = null;
let discNotice = "";
let discClear = null;
const unreadableDiscCopies = new Set();
let coverOpen = false;
let changingLiveDisc = false;
let liveDiscError = "";
// Resource bounds mirror disc.rs, independent of Saturn's recording standards.
const MAX_ISO_BYTES = 450000 * 2048;
const MAX_MEDIA_BYTES = 450000 * 2352;
let playing = false;
let workerPlayback = "idle";
let visibilityPause = null;
let sessionStarted = false;
let attemptedBoot = false;
let bootValid = false;
let saveResetRequired = false;
let buttons = 0;
let touchMask = 0;
const touches = new Map();
let port2Buttons = 0;
const gamepadMasks = [0, 0];
const analogConnected = [false, false];
const pad3d = [false, false];
const gamepadSlots = [null, null];
export function pollGamepads() {
  if (!emulator || !acceptsInput() || document.hidden || !document.hasFocus() || document.activeElement !== $("screen")) return;
  // Assign the first two connected pads to free ports, retaining a surviving
  // pad's port when its neighbour disconnects (the API can contain sparse slots).
  const browserPads = Array.from(navigator.getGamepads?.() ?? []);
  const connected = browserPads.flatMap((pad, index) => pad?.connected ? [index] : []);
  for (let port = 0; port < 2; port++) if (!connected.includes(gamepadSlots[port])) gamepadSlots[port] = null;
  for (const index of connected) {
    const free = gamepadSlots.indexOf(null);
    if (free !== -1 && !gamepadSlots.includes(index)) gamepadSlots[free] = index;
  }
  const pads = gamepadSlots.map(index => browserPads[index]);
  // Standard Gamepad buttons -> Saturn A/B/C/X/Y/Z/L/R/Start and four directions.
  const mapping = [[0,64],[1,16],[2,32],[3,1024],[4,512],[5,256],[6,4096],[7,2048],[9,128],[12,1],[13,2],[14,4],[15,8]];
  const axis = (value) => Math.round((Math.max(-1, Math.min(1, Number.isFinite(value) ? value : 0)) + 1) * 127.5);
  for (let port = 0; port < 2; port++) {
    const pad = pads[port]?.connected ? pads[port] : null;
    let mask = 0;
    if (pad) for (const [index, bit] of mapping) if (pad.buttons[index]?.pressed || pad.buttons[index]?.value > 0.5) mask |= bit;
    gamepadMasks[port] = mask;
    analogConnected[port] = Boolean(pad && pad.axes.length >= 2);
    pad3d[port] = analogConnected[port] && pad.mapping === "standard";
    if (pad3d[port]) {
      const rawX = Number.isFinite(pad.axes[0]) ? pad.axes[0] : 0;
      const rawY = Number.isFinite(pad.axes[1]) ? pad.axes[1] : 0;
      const radius = Math.max(1, Math.hypot(rawX, rawY));
      const trigger = (i) => Math.round(Math.max(0, Math.min(1, Number.isFinite(pad.buttons[i]?.value) ? pad.buttons[i].value : 0)) * 255);
      // Keep physical trigger hysteresis independent of digital keyboard input.
      // The report overlay supplies full keyboard travel without changing its latch.
      emulator.set_3d_pad(port, true, axis(rawX / radius), axis(rawY / radius),
        trigger(7), trigger(6));
      if (port === 1) emulator.set_3d_pad_digital(port, port2Buttons);
    } else emulator.set_analog(port, analogConnected[port], pad ? axis(pad.axes[0]) : 128, pad ? axis(pad.axes[1]) : 128, pad ? axis(pad.axes[2] ?? -1) : 0);
  }
  sendPlayerOneInput();
  emulator.set_port2_buttons(port2Buttons | gamepadMasks[1]);
}
function sendPlayerOneInput() {
  const digital = buttons | touchMask;
  if (pad3d[0]) emulator.set_3d_pad_digital(0, digital);
  emulator.set_buttons(digital | gamepadMasks[0]);
}

let pendingActions = 0;
let pauseRevision = 0;
let bootGeneration = 0;
let resetting = false, resetPending = false, retiringMedia;
let queuedAudio = [];
const screen = $("screen");
const shell = $("player-shell");
const stage = shell.querySelector(".player-stage");
const options = $("player-options");
const direction = $("direction");
const slideInput = $("slide-input");
const filter = $("display-filter");
const preferences = readPreferences();
slideInput.checked = preferences.slideInput !== false;
const syncStartup = $("sync-startup");
syncStartup.checked = preferences.syncClock !== false;
let coldBootPending = false;
let tabOnlyClockChoice = false;
syncStartup.addEventListener("change", () => {
  const saved = savePreferences({ syncClock: syncStartup.checked });
  tabOnlyClockChoice = !saved;
  setText("clock-preference", saved ? "" : "Preference only applies in this tab. Allow site storage to keep it.");
});

const keepAwake = $("keep-awake");
keepAwake.checked = preferences.keepAwake !== false;
const updateWakeLock = screenWakeLock(message => setText("wake-lock-status", message));
function syncWakeLock(retry = false) {
  updateWakeLock(keepAwake.checked && workerPlayback === "running" && bootValid &&
    !document.hidden && document.visibilityState === "visible" && canExecute(), retry);
}
keepAwake.addEventListener("change", event => {
  syncWakeLock();
  rememberPlayer(event);
});
// Retry denied or revoked locks on a fresh gesture, never on held input.
document.addEventListener("click", event => {
  // Controller gestures retry on pointerup, whether or not a click follows.
  if (event.isTrusted && workerPlayback === "running" && !event.target.closest(".wake-lock, #touch-controls")) syncWakeLock(true);
});
screen.addEventListener("keydown", event => {
  if (event.isTrusted && !event.repeat) syncWakeLock(true);
});

async function syncClock(manual) {
  try {
    await emulator.saveState("sync-clock");
  } catch (error) {
    setText("clock-status", "Clock unchanged. Check device time and local storage, then retry. " + error.message);
    return;
  }
  if (saveStorage.state === "session-only") {
    setText("clock-status", "Clock synced for this session only. Export before reloading.");
    return;
  }
  checkpointGeneration = undefined;
  setText("clock-status", "Clock synced to device time.");
  resumeWarning("");
  if (manual) {
    stateStatus("Clock synced. Previous automatic resume point cleared.", 2500);
    await checkpoint();
  }
}

async function beginColdBoot() {
  if (!coldBootPending) return;
  coldBootPending = false;
  // Another tab may have saved a choice since this page prepared the machine.
  if (!tabOnlyClockChoice) {
    const saved = readPreferences().syncClock;
    if (typeof saved === "boolean") syncStartup.checked = saved;
  }
  if (syncStartup.checked) await syncClock(false);
}

$("sync-now").addEventListener("click", () => void act(() => syncClock(true), { clearError: false }));
for (const [selector, value] of [[direction, preferences.direction], [filter, preferences.filter]]) {
  if ([...selector.options].some(option => option.value === value)) selector.value = value;
}

// One timer per fixed message slot. Replacing feedback also cancels its expiry.
function timedMessage(id) {
  let timer;
  return (message, duration) => {
    clearTimeout(timer);
    setText(id, message);
    if (message && duration) timer = setTimeout(() => setText(id, ""), duration);
  };
}

// Keep the existing live regions (including the CRT renderer's status) independent
// of the brief visual summary. More always has the full, selectable current text.
const problemToast = timedMessage("problem-toast");
const saveRecovery = timedMessage("save-recovery");
let latestProblem;
for (const [source, details] of [
  ["error", "error-details"], ["save-warning", "save-details"],
  ["fullscreen-status", "fullscreen-details"], ["display-filter-status", "filter-details"],
]) {
  const region = $(source);
  new MutationObserver(() => {
    const message = region.textContent;
    if (message === $(details).textContent) return;
    setText(details, message);
    if (message) {
      latestProblem = source;
      // Keep the recovery destination on the first line in narrow players.
      const summary = source === "save-warning"
        ? message.replace(/\. .*/, ".") + " More → Save management."
        : message + " See More.";
      problemToast(summary, 5000);
    } else if (latestProblem === source) problemToast("");
  }).observe(region, { childList: true });
}

const context = screen.getContext("2d");
const crtDisplay = new CrtDisplay(screen, $("crt-screen"), $("display-filter"), $("display-filter-status"));
export const gpuDisplay = new GpuDisplay(screen, $("gpu-screen"), $("display-filter"));
let biosBytes = null;
let biosId = null;
let biosNotice = "";
let debugFixture = false;
// BIOS and disc reads may overlap; only a replacement of the same image cancels it.
let biosGeneration = 0;
let discGeneration = 0;
let loadingBios = false;
let loadingDisc = false;
const loadingFile = () => loadingBios || loadingDisc;
const selectionErrors = { bios: "", disc: "" };
const selectionNames = { bios: "", disc: "" };
const selectionError = () => selectionErrors.bios || selectionErrors.disc;
// A pending or rejected BIOS selection always blocks Play.
function effectiveBootMode() {
  if (debugFixture) return "fixture";
  if (loadingBios || selectionErrors.bios) return "blocked";
  return biosBytes ? "bios" : "disc";
}
function playerInputReady(mode = effectiveBootMode()) {
  return mode === "bios" || (mode === "disc" && loadedDisc);
}
const liveDiscSession = () => sessionStarted && bootValid && effectiveBootMode() === "bios";
function acceptsInput() {
  return !restoringSession && !picker.open && !$("help").open && !$("bios-picker").open && !$("disc-picker").open && !deferredDisc &&
    bootValid && playerInputReady() && !loadingFile() && !loadingBackup() && pendingActions === 0 && !selectionError();
}
const backupDevices = [
  { id: "backup", name: "internal memory", size: 32768, method: "backup_ram", file: "saturn-backup.bin" },
  { id: "cartridge-backup", name: "backup cartridge", size: 524288, method: "cartridge_backup_ram", file: "saturn-power-memory.bin" },
];
const saveFiles = [...backupDevices,
  { id: "smpc-battery", size: BATTERY_RECOVERY_SIZE, method: "battery_recovery", file: "saturn-clock-settings.bin" },
];
let backupGeneration = 0;
let cartridge = 0;
let pendingCartridge;
let saveStorage = { state: "loading" };
const cartridgePreference = "saturn-rust-cartridge";
let backupReadStatus = null;
let importingBackup = false;
const loadingBackup = () => Boolean(backupReadStatus) || importingBackup;
let view = "play";

const speaker = $("mute");
const volumeSlider = $("volume");
let audioFailed = false;
let audioActivation = null;
export const audio = new AudioOutput(stats => {
  updateSoundControls();
  setText("audio-diagnostics", `${stats.rendered} audio frames · ${stats.underflow} underflow · ${stats.dropped} dropped`);
});

function audioReady() {
  return audio.node && audio.context.state === "running";
}
function needsSound() {
  return !audio.muted && audio.volume > 0 && !audioReady();
}
function updateSoundControls() {
  if (audioReady()) audioFailed = false;
  const waiting = sessionStarted && needsSound();
  const label = waiting ? "Start sound" : "Mute";
  if (speaker.title !== label) {
    speaker.title = label;
    speaker.setAttribute("aria-label", label);
  }
  // While waiting the speaker is a retry action, not a mute toggle.
  if (waiting) speaker.removeAttribute("aria-pressed");
  else if (speaker.getAttribute("aria-pressed") !== String(audio.muted)) {
    speaker.setAttribute("aria-pressed", String(audio.muted));
  }
  const warning = audioFailed && waiting ? "Sound couldn’t start. Select the speaker to retry." : "";
  setText("audio-warning", warning);
  setText("audio-details", warning);
  const state = waiting ? "waiting for interaction" : audio.stats.state;
  setText("audio-status", warning || `Audio: ${state}${state === "underflow" ? " · buffer empty" : ""}`);
}

async function enableAudio(event) {
  if (!event.isTrusted || document.hidden || !needsSound()) return;
  // A suspended context can leave resume pending until a later gesture.
  // Only the latest attempt may report a failure or clear the pending flag.
  if (audioActivation && audio.context?.state !== "suspended") return;
  const attempt = audio.enable();
  audioActivation = attempt;
  try {
    await attempt;
  } catch {
    if (audioActivation !== attempt) return;
    audioFailed = true;
    updateSoundControls();
  } finally {
    if (audioActivation === attempt) audioActivation = null;
  }
}
function unlockGameAudio(event) {
  // After a failure wait for an intentional retry, not every game input.
  if (playing && !audioFailed) void enableAudio(event);
}

function rememberPlayer(event) {
  savePreferences({
    // Preserve an explicit choice from another tab on unrelated changes.
    ...(event?.target === keepAwake && { keepAwake: keepAwake.checked }),
    muted: audio.muted, volume: volumeSlider.valueAsNumber, filter: filter.value,
    direction: direction.value, slideInput: slideInput.checked, padsVisible,
  });
}
filter.addEventListener("change", rememberPlayer);
if (preferences.muted === true) audio.setMuted(true);
speaker.addEventListener("keydown", event => {
  // A held Enter can click again after Start sound changes to Mute.
  if (event.repeat && (event.key === "Enter" || event.key === " ")) event.preventDefault();
});
speaker.addEventListener("click", async event => {
  if (sessionStarted && needsSound()) {
    await enableAudio(event);
    if (playing && audioReady() && document.activeElement === speaker) {
      screen.focus({ preventScroll: true });
    }
    return;
  }
  audio.setMuted(!audio.muted);
  if (sessionStarted) void enableAudio(event);
  rememberPlayer();
});
function applyVolume() {
  const volume = volumeSlider.valueAsNumber;
  audio.setVolume(volume / 100);
  updateSoundControls();
  volumeSlider.setAttribute("aria-valuetext", `${volume}%`);
  setText("volume-value", `${volume}%`);
}
if (Number.isInteger(preferences.volume) && preferences.volume >= 0 && preferences.volume <= 100) {
  volumeSlider.valueAsNumber = preferences.volume;
  applyVolume();
}
// Try once per adjustment, even if a held key or drag produces many inputs.
// Use the first audible value for mouse/keyboard and wait for touch/pen release.
let volumeDrag = null;
let repeatedVolumeKey = false;
volumeSlider.addEventListener("keydown", event => { repeatedVolumeKey = event.repeat; });
volumeSlider.addEventListener("keyup", () => { repeatedVolumeKey = false; });
volumeSlider.addEventListener("pointerdown", event => {
  volumeDrag = { id: event.pointerId, mouse: event.pointerType === "mouse", attempted: false };
});
volumeSlider.addEventListener("input", event => {
  applyVolume();
  const firstInput = volumeDrag ? volumeDrag.mouse && !volumeDrag.attempted : !repeatedVolumeKey;
  if (firstInput && sessionStarted && needsSound()) {
    if (volumeDrag) volumeDrag.attempted = true;
    void enableAudio(event);
  }
  rememberPlayer();
});
volumeSlider.addEventListener("pointerup", event => {
  if (volumeDrag?.id !== event.pointerId) return;
  if (!volumeDrag.attempted && sessionStarted) void enableAudio(event);
  volumeDrag = null;
});
volumeSlider.addEventListener("pointercancel", () => { volumeDrag = null; });
volumeSlider.addEventListener("blur", () => {
  repeatedVolumeKey = false;
  volumeDrag = null;
});
export async function pumpAudio() { audio.deliver(await emulator.audio_samples(8192)); }

function rows(target, names, values) {
  target.replaceChildren(...names.map((name, i) => {
    const row = document.createElement("tr");
    const label = document.createElement("th");
    label.scope = "row";
    label.textContent = name;
    const value = document.createElement("td");
    value.id = name.toLowerCase();
    value.textContent = hex(values[i]);
    row.append(label, value);
    return row;
  }));
}

const touchControls = $("touch-controls");
const touchButtons = [...touchControls.querySelectorAll("[data-mask]")];
const faceButtons = touchControls.querySelector(".face-buttons");
const dpad = $("dpad");
const dpadLeft = dpad.querySelector(".left");

const stick = $("stick");
const coarse = matchMedia("(any-pointer: coarse)");
let padsVisible = typeof preferences.padsVisible === "boolean" ? preferences.padsVisible : undefined;
function updatePads() {
  releaseTouchInput();
  touchControls.hidden = !(padsVisible ?? coarse.matches);
  shell.classList.toggle("with-pads", !touchControls.hidden);
  setText("toggle-pads", touchControls.hidden ? "Show touch pads" : "Hide touch pads");
  dpad.dataset.style = direction.value;
  dpad.setAttribute("aria-label", direction.selectedOptions[0].textContent);
}
updatePads();
coarse.addEventListener("change", updatePads);
direction.addEventListener("change", () => {
  updatePads();
  rememberPlayer();
});
slideInput.addEventListener("change", () => {
  releaseTouchInput();
  rememberPlayer();
});
$("toggle-pads").addEventListener("click", () => {
  padsVisible = touchControls.hidden;
  updatePads();
  arrangeStage();
  rememberPlayer();
  options.close();
});

function acceptsTouchInput() {
  return playing && !document.hidden && acceptsInput();
}

// Mouse activation is available on press. Touch and pen activate on release,
// including captured joystick and button pointers that suppress clicks.
for (const type of ["pointerdown", "pointerup"]) {
  screen.addEventListener(type, event => {
    const activation = event.pointerType === "mouse" ? "pointerdown" : "pointerup";
    if (event.button === 0 && type === activation) {
      unlockGameAudio(event);
    }
  });
}

function dpadMask(event) {
  const bounds = dpad.getBoundingClientRect();
  const x = event.clientX - bounds.left;
  const y = (event.clientY - bounds.top) / bounds.height;
  if (!(x >= 0 && x < bounds.width && y >= 0 && y < 1)) return 0;
  const vertical = y < 1 / 3 ? 1 : y >= 2 / 3 ? 2 : 0;
  const buttonWidth = dpadLeft.offsetWidth;
  // Keep the whole centered Up and Down buttons clear of the diagonals.
  const edge = vertical ? (bounds.width - buttonWidth) / 2 : buttonWidth;
  return vertical | (x < edge ? 4 : x >= bounds.width - edge ? 8 : 0);
}

function updateTouchMask() {
  let mask = 0;
  for (const touch of touches.values()) mask |= touch.mask;
  if (touchMask === mask) return;
  touchMask = mask;
  for (const button of touchButtons) button.classList.toggle("pressed", Boolean(mask & Number(button.dataset.mask)));
  sendPlayerOneInput();
}

function moveDirection(touch, event) {
  if (direction.value === "dpad") return dpadMask(event);
  if (!touch.origin) {
    // A fixed stick waits for entry, then keeps steering beyond the pad.
    const fixed = direction.value === "fixed";
    if (fixed && !dpad.contains(elementAt(event))) return 0;
    const box = dpad.getBoundingClientRect();
    touch.origin = fixed
      ? { x: box.left + box.width / 2, y: box.top + box.height / 2 }
      : { x: event.clientX, y: event.clientY };
    // Clamp only the indicator, never the floating stick's input coordinates.
    const radius = stick.offsetWidth / 2;
    touch.knob = {
      x: Math.max(radius, Math.min(box.width - radius, touch.origin.x - box.left)),
      y: Math.max(radius, Math.min(box.height - radius, touch.origin.y - box.top)),
      radius,
    };
  }
  const dx = event.clientX - touch.origin.x;
  const dy = event.clientY - touch.origin.y;
  const scale = Math.min(1, 36 / Math.hypot(dx, dy));
  const { x, y, radius } = touch.knob;
  stick.style.left = `clamp(${radius}px, ${x + dx * scale}px, 100% - ${radius}px)`;
  stick.style.top = `clamp(${radius}px, ${y + dy * scale}px, 100% - ${radius}px)`;
  return stickMask(dx, dy, touch.mask);
}

function resetStick() {
  stick.removeAttribute("style");
}

// Touch targeting can snap a press in a gap to a nearby button. Capture
// then keeps reporting the original target even over a different circle.
function elementAt(point) {
  return document.elementFromPoint(point.clientX, point.clientY);
}

function faceMask(hit) {
  return Number(hit?.closest(".face-buttons button")?.dataset.mask ?? 0);
}

// Chromium can snap a neutral start to a toolbar button and synthesize
// a click even after pointerdown was cancelled. Remember those contacts
// through lift-off in case touchstart isn't cancelable or a menu opens.
const snappedTouches = new Set();
for (const type of ["touchstart", "touchend", "touchcancel"]) {
  stage.addEventListener(type, event => {
    const onControls = touchControls.contains(event.target);
    let suppress = onControls;
    for (const point of event.changedTouches) {
      const snapped = snappedTouches.delete(point.identifier);
      if (type !== "touchstart") suppress ||= snapped;
      else if (!onControls && touchControls.contains(elementAt(point))) {
        snappedTouches.add(point.identifier);
        suppress = true;
      }
    }
    if (suppress && event.cancelable) event.preventDefault();
  }, { passive: false });
}
window.addEventListener("pagehide", () => snappedTouches.clear());
stage.addEventListener("pointerdown", event => {
  if (event.button !== 0 || !acceptsTouchInput()) return;
  // Decide ownership once from the physical point, even for a retargeted tap.
  const hit = elementAt(event);
  if (!touchControls.contains(hit)) return;
  event.preventDefault();
  const target = hit.closest(".shoulder, .touch-start") ||
    (hit.closest(".touch-left") ? dpad : faceButtons);
  const touch = { target, mask: 0 };
  if (target === faceButtons) {
    touch.mask = faceMask(hit);
    if (!touch.mask && !slideInput.checked) return;
  } else if (target === dpad) {
    // Even a pending fixed stick belongs to one thumb.
    if (direction.value !== "dpad" && [...touches.values()].some(held => held.target === dpad)) return;
    touch.mask = moveDirection(touch, event);
  } else touch.mask = Number(target.dataset.mask);
  if (document.activeElement !== screen) screen.focus({ preventScroll: true });
  if (event.pointerType === "mouse") unlockGameAudio(event);
  target.setPointerCapture(event.pointerId);
  touches.set(event.pointerId, touch);
  updateTouchMask();
});
touchControls.addEventListener("pointermove", event => {
  const touch = touches.get(event.pointerId);
  if (!touch) return;
  if (touch.target === dpad) touch.mask = moveDirection(touch, event);
  else if (touch.target === faceButtons && slideInput.checked) touch.mask = faceMask(elementAt(event));
  else return;
  updateTouchMask();
});
for (const type of ["pointerup", "pointercancel", "lostpointercapture"]) {
  touchControls.addEventListener(type, event => {
    if (type === "pointerup" && touches.has(event.pointerId)) {
      if (event.pointerType !== "mouse") unlockGameAudio(event);
      if (event.isTrusted) syncWakeLock(true);
    }
    if (touches.get(event.pointerId)?.origin) resetStick();
    if (touches.delete(event.pointerId)) updateTouchMask();
  });
}
for (const type of ["contextmenu", "dragstart", "selectstart"]) {
  shell.addEventListener(type, event => {
    // selectstart may target a text node.
    const target = event.target instanceof Element ? event.target : event.target.parentElement;
    if (!target.closest("input, select, textarea, [contenteditable], dialog")) {
      event.preventDefault();
    }
  });
}

function releaseTouchInput() {
  if (!touches.size) return;
  const held = [...touches];
  touches.clear();
  resetStick();
  for (const [id, { target }] of held) if (target.hasPointerCapture(id)) target.releasePointerCapture(id);
  updateTouchMask();
}

function releaseButtons() {
  releaseTouchInput();
  buttons = 0;
  emulator?.set_buttons(0);
  port2Buttons = 0;
  emulator?.set_port2_buttons(0);
  gamepadMasks.fill(0);
  for (let port = 0; port < 2; port++) {
    if (pad3d[port]) {
      emulator?.set_3d_pad(port, analogConnected[port], 128, 128, 0, 0);
      emulator?.set_3d_pad_digital(port, 0);
    }
    else emulator?.set_analog(port, analogConnected[port], 128, 128, 0);
  }
}

// Keep Save state with the responsive Reset group.
$("restart").after($("states"));
const picker = $("state-picker");
let restoringSession = true, stateTarget = "", pickerPlaying = false;

// Only one automatic write may be outstanding. A transition during that write
// replaces the pending intent, never the manual target's contents.
let checkpointWrite, checkpointIntent, checkpointTimer;
let timeline, checkpointGeneration, writingGeneration;
const discardedTimeline = "saturn-rust-discarded-session";
const stateStatus = timedMessage("state-status");
let resumeBlockedByStorage = false;
function resumeWarning(message, guidance = "", error) {
  // Only the same failure reported by console storage is resolved by its retry.
  resumeBlockedByStorage = error !== undefined && saveStorage.state.endsWith("-error") &&
    saveStorage.message === error.message;
  // Repeated checkpoint failures must not restart an expired notification.
  if ($("resume-details").textContent === message + guidance) return;
  setText("resume-details", message + guidance);
  stateStatus(message, 5000);
}
const stateError = error => resumeWarning("Resume unavailable. " + error.message,
  " Check local storage and media before retrying.", error);
const timing = () => {
  const query = new URLSearchParams(location.search);
  return [query.get("timing") === "exact", query.get("cpu") !== "timed"].join("/");
};

function checkpoint(intent = playing) {
  clearTimeout(checkpointTimer);
  if (resetPending || retiringMedia || saveStorage.state === "session-only") return;
  if (restoringSession || !sessionStarted || !bootValid || resetting || changingLiveDisc || loadingFile() || deferredDisc) return;
  if ((loadedDisc && !discId) || (biosBytes && !biosId) || debugFixture) {
    resumeWarning("Resume unavailable. Retain the media locally to resume.");
    return;
  }
  if (!crypto.randomUUID || !crypto.subtle) {
    resumeWarning("Resume unavailable. Open the player in a secure browser context.");
    return;
  }
  timeline ??= crypto.randomUUID();
  checkpointIntent = { timeline, playing: intent, target: stateTarget, biosId, discId, cartridge, timing: timing() };
  if (!checkpointWrite) {
    checkpointWrite = (async () => {
      while (checkpointIntent) {
        const session = checkpointIntent;
        checkpointIntent = null;
        // Reserve the generation before the Worker can commit it. Navigation
        // may interrupt Reset before we receive the write acknowledgement.
        writingGeneration = session.generation = crypto.randomUUID();
        try {
          await emulator.saveState("checkpoint", { session });
          if (timeline === session.timeline) {
            checkpointGeneration = session.generation;
            resumeWarning("");
          }
        } catch (error) { stateError(error); }
        finally { writingGeneration = undefined; }
      }
    })().finally(() => { checkpointWrite = null; });
  }
  return checkpointWrite;
}

async function forgetSession({ keepTarget = false, action } = {}) {
  if (restoringSession) return;
  clearTimeout(checkpointTimer);
  checkpointIntent = null;
  // A session-only import deliberately leaves the stored console and its
  // checkpoint untouched, even if storage becomes accessible later.
  if (saveStorage.state === "session-only") {
    if (!keepTarget) stateTarget = "";
    resumeWarning("Session only. Automatic resume is disabled.");
    return true;
  }
  const cancel = error => {
    resumeWarning(action + " cancelled. Retry when local storage is available. " + error.message, "", error);
    return false;
  };
  if (action && sessionReadPending && !checkpointGeneration) {
    try { await readSession(); }
    catch (error) { return cancel(error); }
  }
  // Tabs share a timeline after resume. Only invalidate the generations
  // observed or being written here if the IndexedDB tombstone is interrupted.
  const discarded = [checkpointGeneration, writingGeneration].filter(Boolean).join(",");
  let marked = false;
  if (discarded) {
    try {
      localStorage.setItem(discardedTimeline, discarded);
      marked = true;
    } catch { /* IndexedDB still primary. */ }
  }
  try {
    await checkpointWrite;
    await emulator.saveState("forget");
    resumeWarning("");
    try {
      if (discarded && localStorage.getItem(discardedTimeline) === discarded) localStorage.removeItem(discardedTimeline);
    } catch { /* Already invalidated in IndexedDB. */ }
  } catch (error) {
    if (discarded && !marked) {
      // Keep the generation pinned so a retry can retire the same record.
      if (action) return cancel(error);
      stateError(error);
      return false;
    }
    stateError(error);
  }
  timeline = checkpointGeneration = undefined;
  if (!keepTarget) stateTarget = "";
  return true;
}

// A successful empty read is different from never seeing the session store.
// StateStore pins the observed generation and compares it again at commit.
let sessionReadPending = true;
async function readSession() {
  const session = await emulator.saveState("session");
  checkpointGeneration = session?.generation;
  sessionReadPending = false;
  return session;
}

async function resumeSession() {
  try {
    let session;
    try {
      session = await readSession();
    } catch (error) {
      // Fall back to normal boot, but pin the generation for Reset before
      // enabling controls. A later write from another tab must still win.
      await readSession();
      throw error;
    }
    if (!session) return;
    const discarded = localStorage.getItem(discardedTimeline);
    if (!session.timeline || !session.generation || discarded === session.timeline ||
        discarded?.split(",").includes(session.generation)) {
      throw new Error("Session discarded. Use Play to boot.");
    }
    if (selectionError() || session.biosId !== biosId || session.discId !== discId ||
        session.cartridge !== cartridge || session.timing !== timing()) {
      throw new Error("Media, cartridge or timing changed. Use Play to boot.");
    }
    if (deferredDisc && !await selectDisc({ entry: deferredDisc })) throw new Error("Reopen the original disc.");
    if (!bootValid) throw new Error("Reopen the original media.");
    const result = await emulator.saveState("resume");
    coldBootPending = false;
    timeline = session.timeline;
    sessionStarted = true;
    coverOpen = result.coverOpen;
    presentFrame(result);
    stateTarget = session.target ?? "";
    resumeWarning("");
    stateStatus("Session restored.", 2500);
    if (session.playing) {
      if (document.hidden) visibilityPause = Promise.resolve(true);
      else await startPlaying();
    }
  } catch (error) { stateError(error); }
  finally { restoringSession = false; }
}

function statePreview(item) {
  const canvas = document.createElement("canvas");
  canvas.width = 160;
  canvas.height = 120;
  canvas.getContext("2d").putImageData(new ImageData(item.preview, 160, 120), 0, 0);
  return canvas;
}

function otherStateRow(item) {
  const row = document.createElement("div");
  const info = document.createElement("div");
  const actions = document.createElement("div");
  actions.className = "backup-actions";
  const date = new Date(item.date).toLocaleString();
  const download = document.createElement("button");
  download.textContent = "Export";
  download.onclick = () => exportState(item.id);
  const remove = document.createElement("button");
  remove.textContent = "Delete";
  remove.onclick = () => deleteState(item.id, `Delete the state from ${date} permanently?`);
  actions.append(download, remove);
  info.append(date, actions);
  row.append(statePreview(item), info);
  return row;
}

async function refreshStates({ opening = false } = {}) {
  $("state-list").replaceChildren();
  $("state-other-list").replaceChildren();
  $("state-other").hidden = true;
  $("state-save").disabled = $("state-existing").disabled = true;
  $("state-recovery").hidden = true;
  if (opening) {
    await pause({ checkpoint: false });
    await checkpointWrite;
  }
  const manageOnly = $("state-current").hidden;
  const { current, other } = await emulator.saveState("list", { manageOnly });
  const recovery = await emulator.saveState("recovery");
  if (!manageOnly && !current.some(item => item.id === stateTarget)) stateTarget = "";
  const list = document.createDocumentFragment();
  for (const item of manageOnly ? [] : [{ id: "" }, ...current]) {
    const label = document.createElement("label");
    const radio = document.createElement("input");
    radio.type = "radio";
    radio.name = "state";
    radio.value = item.id;
    radio.checked = item.id === stateTarget;
    radio.onchange = () => {
      stateTarget = item.id;
      $("state-existing").disabled = !stateTarget;
      setText("state-message", "");
    };
    label.append(radio);
    if (item.id) {
      label.append(statePreview(item), new Date(item.date).toLocaleString());
    } else label.append("New state");
    list.append(label);
  }
  $("state-other-list").append(...other.map(otherStateRow));
  setText("state-other-count", String(other.length));
  if (opening) $("state-other").open = manageOnly;
  $("state-other").hidden = !other.length;
  $("state-list").append(list);
  $("state-save").disabled = !$("state-list").querySelector("input:checked");
  $("state-existing").disabled = manageOnly || !stateTarget;
  $("state-retry").hidden = true;
  $("state-recovery").hidden = !recovery;
}

function downloadState(blob, name) {
  if (!blob) throw new Error("State missing. Reopen the picker.");
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

const pickerMessage = timedMessage("state-message");
async function pickerAction(operation, confirmationDuration) {
  picker.querySelector("fieldset").disabled = $("state-close").disabled = true;
  pickerMessage("Working…");
  try {
    const message = await operation();
    pickerMessage(message ?? "", confirmationDuration);
  } catch (error) {
    if ($("state-save").disabled) $("state-retry").hidden = false;
    setText("state-message", "Could not finish. " + error.message + " Check local storage and retry.");
  } finally {
    picker.querySelector("fieldset").disabled = $("state-close").disabled = false;
    // Reveal feedback once so even an error taller than the dialog scrolls away with the content.
    const status = $("state-message");
    if (status.textContent) status.scrollIntoView({ block: "nearest" });
  }
}

function openStateList() {
  return pickerAction(() => refreshStates({ opening: true }));
}
$("state-retry").onclick = openStateList;
$("states").onclick = () => {
  if (options.open) options.close();
  pickerPlaying = playing;
  picker.showModal();
  void openStateList();
};
picker.oncancel = event => { if ($("state-close").disabled) event.preventDefault(); };
picker.onclose = () => {
  const resume = pickerPlaying && !document.hidden && bootValid;
  pickerPlaying = false;
  void checkpoint(resume);
  if (resume) void act(startPlaying);
};
$("state-save").onclick = () => pickerAction(async () => {
  const selected = $("state-list").querySelector("input:checked");
  if (!selected) throw new Error("Select a save destination.");
  void requestPersistence();
  const result = await emulator.saveState("save", { id: selected.value });
  stateTarget = result.id;
  await refreshStates();
  return "State saved locally.";
}, 2500);
$("state-load").onclick = () => {
  if (!confirm("Load this state and replace shared internal memory, Power Memory and clock settings for all games? The current data will be kept under Recovery until the next load.")) return;
  void pickerAction(async () => {
    queuedAudio = [];
    audio.setPaused(true);
    releaseButtons();
    const result = await emulator.saveState("load", { id: stateTarget });
    resumeWarning("");
    coldBootPending = false;
    timeline = checkpointGeneration = undefined;
    sessionStarted = true;
    coverOpen = result.coverOpen;
    presentFrame(result);
    render();
    picker.close();
  });
};
function deleteState(id, question) {
  if (!confirm(question)) return;
  void pickerAction(async () => {
    await emulator.saveState("delete", { id });
    if (stateTarget === id) stateTarget = "";
    await refreshStates();
    return "State deleted.";
  });
}
function exportState(id) {
  return pickerAction(async () => {
    downloadState(await emulator.saveState("export", { id }), "saturn.srs");
  });
}
$("state-delete").onclick = () => deleteState(stateTarget, "Delete the selected state permanently?");
$("state-export").onclick = () => exportState(stateTarget);
$("state-import").onchange = event => {
  const file = event.target.files[0];
  event.target.value = "";
  if (file) void pickerAction(async () => {
    void requestPersistence();
    stateTarget = (await emulator.saveState("import", { file })).id;
    await refreshStates();
    return "Imported as a separate state. Select Load to use it.";
  });
};
for (const [i, device] of saveFiles.entries()) {
  const button = document.createElement("button");
  button.textContent = device.name ?? "clock and settings";
  button.onclick = () => pickerAction(async () => {
    const recovery = await emulator.saveState("recovery");
    downloadState(new Blob([recovery[i]]), device.file);
  });
  $("recovery-files").append(button);
}

function setPlaying(active) {
  playing = active;
  screen.classList.toggle("playing", active);
}

async function pause({ checkpoint: persist = playing, intent = false } = {}) {
  visibilityPause = null;
  pauseRevision++;
  setPlaying(false);
  queuedAudio = [];
  audio.setPaused(true);
  releaseButtons();
  clearWorkerPlayback();
  render();
  if (emulator) await emulator.pause({ checkpoint: persist });
  if (persist) await checkpoint(intent);
}
function clearWorkerPlayback() {
  workerPlayback = "idle";
  syncWakeLock(true);
}
function deliverAudio({ pcm }) {
  if (!playing || (changingLiveDisc && !coverOpen) || !audio.node || audio.context.state !== "running") return;
  if (!audio.paused) return audio.deliverPaced(pcm);
  const stretch = effectiveBootMode() === "bios";
  queuedAudio.push(pcm);
  const samplesLength = queuedAudio.reduce((sum, part) => sum + part.length, 0);
  // The BIOS starts with silence. A few more samples give the audio
  // clock time to follow slow startup before the first sound.
  if (samplesLength / 2 < (stretch ? 2400 : 1024)) return;
  const samples = new Int16Array(samplesLength);
  let at = 0;
  for (const part of queuedAudio) { samples.set(part, at); at += part.length; }
  if (audio.start(samples, stretch)) queuedAudio = [];
}

// A Saturn drives a 4:3 television in every resolution: high-resolution and
// interlaced modes change the dot clock and line count, not the picture shape.
function setDisplayRatio() {
  $("player-shell").style.setProperty("--display-ratio", "4 / 3");
}

function presentFrame({ pixels, width, height, slot }) {
  if (resetting) return;
  $("empty-state").hidden = true;
  if (screen.width !== width || screen.height !== height) {
    screen.width = width;
    screen.height = height;
    setDisplayRatio();
  }
  if (slot !== undefined) {
    // The renderer composed this field on the graphics adapter and its
    // own canvas shows it. Every other picture arrives as pixels.
    gpuDisplay.present(slot);
  } else {
    gpuDisplay.conceal();
    // The transferred frame remains owned by this page. ImageData can use
    // the same storage for the raw display and the optional shader upload.
    const rgba = new Uint8ClampedArray(pixels.buffer, pixels.byteOffset, pixels.byteLength);
    context.putImageData(new ImageData(rgba, width, height), 0, 0);
    crtDisplay.present(pixels, width, height);
  }
  // Confirm continuous playback with a real field. A restored preview,
  // a debug step and a failed first field cannot start a wake lock.
  if (workerPlayback === "starting") {
    workerPlayback = "running";
    syncWakeLock();
  }
  if (view === "debug" || renderedStatus !== emulator.state.status || renderedCanExecute !== canExecute()) render();
}
export async function advanceFrame() {
  await beginColdBoot();
  pollGamepads();
  await emulator.advanceField();
}
function animate() {
  if (playing) pollGamepads();
  requestAnimationFrame(animate);
}
function revealPlayerStage() {
  if (document.fullscreenElement === shell || shell.classList.contains("full-window")) {
    // The expanded shell scrolls independently when the controls stack below the picture.
    shell.scrollTop = 0;
    return;
  }
  // Some browsers ignore the scroll margin with "nearest" if the stage itself is visible.
  const clipped = stage.getBoundingClientRect().top < parseFloat(getComputedStyle(stage).scrollMarginTop);
  stage.scrollIntoView({ block: clipped ? "start" : "nearest", inline: "nearest" });
}
async function startPlaying() {
  const revision = pauseRevision, generation = bootGeneration;
  visibilityPause = null;
  setPlaying(true);
  queuedAudio = [];
  audio.setPaused(true);
  screen.focus({ preventScroll: true });
  revealPlayerStage();
  await beginColdBoot();
  if (!playing) return;
  await emulator.play();
  if (playing && revision === pauseRevision && generation === bootGeneration) workerPlayback = "starting";
  clearTimeout(checkpointTimer);
  checkpointTimer = setTimeout(() => { if (playing) void checkpoint(); }, 3000);
}

function setText(id, text) {
  // Live regions should announce transitions, not every animation frame.
  if ($(id).textContent !== text) $(id).textContent = text;
}

function canExecute(status = emulator.state.status) {
  return status === "Ready" || (status.startsWith("Resetting") && emulator.state.hardwareWakePossible) || (status.startsWith("Sleeping") && (emulator.state.addressErrorPending || emulator.state.hardwareWakePossible));
}

let renderedStatus, renderedCanExecute;
function render() {
  if (!emulator?.state) return;
  renderedStatus = emulator.state.status;
  if (renderedCanExecute !== canExecute()) syncWakeLock();
  renderedCanExecute = canExecute();
  $("main").setAttribute("aria-busy", String(pendingActions > 0));
  const machineStatus = attemptedBoot ? emulator.state.status : "Ready";
  const mode = bootValid ? emulator.state.mode : "Not started";
  const bootMode = effectiveBootMode();
  const bootMethod = bootMode === "fixture" ? "Debug · HLE bootstrap fixture" :
    bootMode === "blocked" ? (loadingBios ? "Auto · BIOS loading" : "Auto · BIOS selection blocked") :
    bootMode === "bios" ? "Auto · User-provided BIOS" : "Auto · BIOS-less HLE";
  setText("boot-method", bootMethod);
  $("active-mode").textContent = mode;
  setText("status", machineStatus);
  // Keep register allocation and Wasm register reads out of the playback loop.
  if (view === "debug") {
    $("instructions").textContent = emulator.state.instructions;
    $("exceptions").textContent = emulator.state.exceptions;
    $("last-exception").textContent = emulator.state.lastException;
    const target = emulator.state.delayTarget;
    $("delay").textContent = target === undefined ? "none" : hex(target);
    rows($("registers"), Array.from({ length: 16 }, (_, i) => `R${i}`), emulator.state.registers);
    rows($("special"), ["PC", "SR", "PR", "GBR", "VBR", "MACH", "MACL"], emulator.state.special);
    $("frames").textContent = emulator.state.frames;
  }
  const liveDisc = liveDiscSession();
  const busy = restoringSession || loadingFile() || loadingBackup() || pendingActions > 0;
  for (const [id, loading] of [["disc", loadingDisc], ["bios", loadingBios]]) {
    const liveSlot = id === "disc" && liveDisc;
    const clearing = id === "disc" && discClear?.generation === discGeneration;
    const blockedByCover = liveSlot && (!coverOpen || busy);
    const candidate = id === "disc" && discCandidate;
    const name = clearing ? discClear.name : selectionNames[id] || candidate;
    const selected = Boolean(name);
    const status = clearing ? "Clearing disc…" : liveSlot ?
      `Cover ${coverOpen ? "open" : "closed"} · ${loadedDisc ? "Disc inserted" : "Empty"}${loadingDisc ? " · Reading locally…" : ""}` :
      selectionErrors[id] ? "Needs attention" : loading ? "Reading locally…" :
      candidate ? "Validating…" : id === "disc" && deferredDisc ? "Saved locally" : selected ? "Loaded locally" : "";
    setText(`${id}-selection`, name || (clearing ? "" : `No ${id === "bios" ? "BIOS" : "disc"} selected.`));
    setText(`${id}-state`, status);
    const choose = $(`${id}-choose`);
    const action = selected ? "Change" : "Insert";
    setText(`${id}-choose`, action);
    choose.setAttribute("aria-label", `${action} ${id === "bios" ? "BIOS" : "disc"}`);
    choose.disabled = blockedByCover;
    $(`${id}-clear`).disabled = clearing || blockedByCover || (!selected && !loading && !selectionErrors[id]);
  }
  setText("bios-notice", biosNotice);
  setText("disc-notice", discNotice);
  if (biosPicker.open) updateBiosPickerSelection();
  if (discPicker.open) updateDiscPickerSelection();
  const cover = $("disc-cover");
  cover.hidden = !liveDisc;
  cover.disabled = busy;
  setText("disc-cover", coverOpen ? "Close cover" : "Open cover");
  setText("disc-clear", liveDisc ? "Remove" : "Clear");
  $("disc-clear").setAttribute("aria-label", liveDisc ? "Remove disc" : "Clear disc");
  $("disc-error").hidden = !liveDisc || !liveDiscError;
  setText("disc-error", liveDisc ? liveDiscError : "");
  const ready = !deferredDisc && bootValid && !busy && !selectionError() && canExecute(machineStatus);
  $("step").disabled = !ready;
  $("run").disabled = !ready;
  const inputReady = playerInputReady(bootMode);
  const playerReady = ready && inputReady;
  const hasError = Boolean($("error").textContent);
  // A host-side Debug error can leave the paused machine runnable.
  const savedReady = deferredDisc && bootMode !== "blocked" && !selectionError() && !busy;
  const playbackReady = savedReady || (playerReady && (sessionStarted || !hasError));
  $("play").disabled = busy || (!playing && !playbackReady);
  updateSoundControls();
  setText("play", playing ? "Pause" : sessionStarted ? "Resume" : "Play");
  const touchDisabled = !acceptsTouchInput();
  if (touchDisabled) releaseTouchInput();
  for (const button of touchButtons) {
    if (button.disabled !== touchDisabled) button.disabled = touchDisabled;
  }
  $("restart").disabled = busy || Boolean(selectionError()) || (!savedReady && !inputReady);
  $("states").disabled = busy || resetting;
  $("date-time").disabled = busy || resetting || changingLiveDisc;
  $("state-current").hidden = !playerReady;
  $("state-no-game").hidden = playerReady;
  $("frame").disabled = !playerReady || playing;
  $("cartridge").disabled = busy;
  setText("cartridge-empty", cartridge === 0 ? "No cartridge inserted" : "None");
  if ($("cartridge").value !== String(cartridge)) $("cartridge").value = String(cartridge);
  const storageError = saveStorage.state.endsWith("-error");
  const sessionOnly = saveStorage.state === "session-only";
  for (const { id } of saveFiles) {
    $(`${id}-import`).disabled = importingBackup;
    $(`${id}-export`).disabled = busy;
  }
  for (const { id } of backupDevices) {
    $(`${id}-clear`).disabled = busy || storageError || sessionOnly;
  }
  $("retry-saves").disabled = busy;
  $("retry-saves").hidden = !storageError;
  $("session-only-option").hidden = !storageError;
  $("session-only-import").disabled = busy;
  if (!storageError) $("session-only-import").checked = false;
  const state = loadingFile() ? "Reading local media…" : backupReadStatus ? "Reading save file…" :
    importingBackup ? "Importing save file…" :
    busy ? "Working…" :
    playing ? `Running${machineStatus === "Ready" ? "" : ` · ${machineStatus}`}` :
    playbackReady ? (sessionStarted ? "Paused" : `${bootMode === "bios" ? "BIOS" : "Disc"} ready`) :
    saveResetRequired ? "Reset required" : hasError ? "Stopped" :
    bootMode === "fixture" && bootValid ? "Bootstrap fixture ready in Debug" : bootValid ? machineStatus : "";
  setText("player-status", state);
  const emptyTitle = playing ? "Starting…" : busy ? "Loading…" : playbackReady ? "Ready to play" :
    saveResetRequired ? "Reset to boot with the new console data" : hasError ? "Check More for details" :
    bootMode === "fixture" ? "Debug fixture" : "";
  const offerMedia = !emptyTitle && !$("controls").disabled;
  $("empty-actions").hidden = !offerMedia;
  $("empty-title").hidden = offerMedia;
  setText("empty-title", emptyTitle || "Loading…");
  $("recovery").hidden = !hasError || loadingFile() || (bootValid && !selectionError());
  if (!$("recovery").hidden) {
    setText("recovery", $("restart").disabled ? "Replace or clear a rejected image. See Debug for machine details." :
      "Try Reset again. If the error persists, replace the selected media or see Debug.");
  }
}

// Navigation is presentational: preserve the machine, file generations and errors.
for (const nextView of ["play", "debug"]) {
  $(`view-${nextView}`).addEventListener("click", () => {
    if (view === nextView) return;
    void act(pause, { clearError: false });
    view = nextView;
    $("main").className = `view-${view}`;
    $("view-play").hidden = view === "play";
    for (const name of ["play", "debug"]) $(`view-${name}`).setAttribute("aria-pressed", String(view === name));
    for (const id of ["debug-view", "register-panel"]) $(id).hidden = view !== "debug";
    render();
    $(view === "debug" ? "view-play" : "view-debug").focus({ preventScroll: true });
  });
}
function showHelp(event) {
  if (options.open) options.close();
  else event.currentTarget.focus({ preventScroll: true });
  void act(pause, { clearError: false });
  $("help").showModal();
}
$("show-help").addEventListener("click", showHelp);
// The native app is for Android alone; its link, under the buttons of the
// empty picture, stays hidden elsewhere.
if (/\bAndroid\b/.test(navigator.userAgent)) $("android-app").hidden = false;
$("open-help").addEventListener("click", showHelp);
$("settings").addEventListener("toggle", () => {
  if ($("settings").open) void act(pause, { clearError: false });
});
$("open-save-management").addEventListener("click", () => void act(async () => {
  options.close();
  await exitPlayer();
  $("settings").open = true;
  $("backup-controls").focus();
}, { clearError: false }));

// Keep a single set of native controls, inline where the toolbar has room.
const compact = matchMedia("(max-width: 1099px), (any-pointer: coarse)");
const volumeControl = $("volume-control");
const panelLinks = options.querySelector(".panel-links");
function arrangeToolbar() {
  shell.classList.toggle("compact", compact.matches);
  if (compact.matches) panelLinks.before($("secondary"));
  else shell.querySelector(".player-toolbar").append($("secondary"));
  arrangeStage();
}
function arrangeStage() {
  const { width, height } = stage.getBoundingClientRect();
  const side = getComputedStyle(stage).getPropertyValue("--side").trim() === "1";
  // The volume row, padding and right thumb group fit at 320px of usable height.
  const overflow = compact.matches && (side ? !touchControls.hidden && height < 320 : width < 340);
  if (overflow !== options.contains(volumeControl)) {
    if (overflow) $("toggle-pads").before(volumeControl);
    else $("fullscreen").before(volumeControl);
  }
}
compact.addEventListener("change", arrangeToolbar);
arrangeToolbar();
$("more").addEventListener("click", () => {
  releaseButtons();
  $("more").focus({ preventScroll: true });
  options.showModal();
  options.scrollTop = 0;
});
options.addEventListener("close", () => {
  if (!playing || ![document.body, $("more")].includes(document.activeElement)) return;
  screen.focus({ preventScroll: true });
  revealPlayerStage();
});

for (const panel of ["media", "advanced", "debug"]) {
  $(`open-${panel}`).addEventListener("click", async () => {
    options.close();
    await exitPlayer();
    const target = panel === "media" ? $("setup") : panel === "advanced" ? $("settings") : $("debug-view");
    if (panel === "advanced" && !$("settings").open) $("settings").open = true;
    else if (panel === "debug" && view !== "debug") $("view-debug").click();
    else if (panel !== "media") void act(pause, { clearError: false });
    target.focus({ preventScroll: true });
    target.scrollIntoView({ block: "start" });
  });
}

function fullscreenChanged() {
  releaseButtons();
  const expanded = document.fullscreenElement === shell || shell.classList.contains("full-window");
  if (!document.querySelector("dialog[open]") && (expanded || shell.contains(document.activeElement) || document.activeElement === document.body)) {
    (expanded ? screen : $("fullscreen")).focus({ preventScroll: true });
  }
  // Scroll anchoring can keep the media panel in view when the player returns to page flow.
  if (!expanded) setText("fullscreen-status", "");
  if (!expanded && document.activeElement === $("fullscreen")) revealPlayerStage();
}

function fullWindow(enabled) {
  shell.classList.toggle("full-window", enabled);
  for (const node of document.querySelectorAll(".site-header, .workspace > :not(.player-column)")) {
    node.inert = enabled;
  }
  fullscreenChanged();
}

async function exitPlayer() {
  if (shell.classList.contains("full-window")) fullWindow(false);
  else if (document.fullscreenElement === shell) await document.exitFullscreen();
}

$("fullscreen").addEventListener("click", async () => {
  setText("fullscreen-status", "");
  if (document.fullscreenEnabled && shell.requestFullscreen) {
    try {
      await shell.requestFullscreen();
      return;
    } catch {
      // A browser or embedding policy can refuse an otherwise available API.
    }
  }
  fullWindow(true);
});
$("exit-fullscreen").addEventListener("click", () => {
  void exitPlayer().catch(error => {
    setText("fullscreen-status", `Could not exit fullscreen: ${error}`);
  });
});
document.addEventListener("fullscreenchange", fullscreenChanged);
document.addEventListener("fullscreenchange", () => syncWakeLock(true));
window.screen.orientation?.addEventListener("change", () => syncWakeLock(true));
document.addEventListener("keydown", event => {
  if (event.key === "Escape" && shell.classList.contains("full-window") && !document.querySelector("dialog[open]")) fullWindow(false);
});
window.screen.orientation?.addEventListener("change", releaseTouchInput);
window.addEventListener("resize", releaseTouchInput);
matchMedia("(orientation: portrait)").addEventListener("change", releaseTouchInput);
// Follow rotation and delayed safe insets without snapping back when the
// browser chrome changes height while the user scrolls down to Media.
let lastWidth;
const playerLayout = new ResizeObserver(() => {
  // Safe-area changes can move the controls without a window resize.
  releaseTouchInput();
  arrangeStage();
  const width = stage.clientWidth;
  const focused = document.activeElement;
  if (width !== lastWidth && (focused === screen || focused === $("fullscreen")) &&
      screen.getBoundingClientRect().bottom > 0) revealPlayerStage();
  lastWidth = width;
});
playerLayout.observe(stage);
playerLayout.observe(shell);

async function act(operation, { current = () => true, clearError = true } = {}) {
  pendingActions++;
  if (current() && clearError) setText("error", selectionError());
  render();
  try { await operation(); }
  catch (error) {
    if (current()) {
      await pause().catch(() => {});
      if (current()) setText("error", selectionError() || String(error));
    }
  } finally { pendingActions--; render(); }
}

function clearDisplay() {
  gpuDisplay.conceal();
  crtDisplay.clear();
  context.clearRect(0, 0, screen.width, screen.height);
  $("empty-state").hidden = false;
}

function saveReplaced(generation) {
  if (generation !== bootGeneration || !bootValid) return;
  bootValid = false;
  void forgetSession();
  saveResetRequired = true;
  clearDisplay();
}

async function installCartridge(requestedSlot) {
  const { slot, cartridgeError, transportError } = await emulator.set_cartridge(requestedSlot);
  cartridge = slot;
  if (pendingCartridge === requestedSlot) pendingCartridge = undefined;
  try { localStorage.setItem(cartridgePreference, String(slot)); } catch { /* Optional preference. */ }
  if (transportError) throw new Error(`Playback error (${transportError}).`);
  if (cartridgeError) throw new Error(cartridgeError);
}

function cancelBackupReadForBoot() {
  if (!backupReadStatus) return;
  backupReadStatus.textContent = "Import cancelled by boot change; current console data was preserved.";
  backupGeneration++;
  backupReadStatus = null;
}

// Cold changes must retire the observed session before publishing a new
// selection, clearing the screen or touching the mounted media. Startup
// itself opens the retained media to validate that very session.
async function retireMedia(action) {
  if (restoringSession) return true;
  if (resetPending) return false;
  // Independent BIOS and disc reads can finish together. Both wait for the
  // same discard, then each checks its own selection generation.
  if (!retiringMedia) {
    let retired = false;
    retiringMedia = act(async () => {
      // Allow an initial boot when storage never opened and there is no
      // active session. An observed checkpoint always needs a discard.
      const initial = saveStorage.state === "restore-error" && !bootValid && !checkpointGeneration;
      retired = await forgetSession({ action: initial ? undefined : action });
    }, { clearError: false }).then(() => retired).finally(() => { retiringMedia = null; });
  }
  return retiringMedia;
}

// Both Reset controls must secure the previous checkpoint before clearing
// the running machine or mounting a deferred disc.
async function resetFromControl(restart, event) {
  if (restoringSession || resetPending || retiringMedia) return;
  if (restart && sessionStarted) void enableAudio(event);
  if (deferredDisc || playerInputReady()) void requestPersistence();
  if (restart && options.open) options.close();
  const revision = pauseRevision;
  const previous = bootGeneration;
  resetPending = true;
  try {
    await act(async () => {
      if (!await forgetSession({ action: "Reset" }) || previous !== bootGeneration) return;
      if (deferredDisc && !loadingDisc && !loadingBios && !selectionError()) {
        cancelBackupReadForBoot();
        await selectDisc({ entry: deferredDisc, sessionForgotten: true });
        return;
      }
      if (!restart) {
        biosGeneration++;
        if (loadingBios) selectionErrors.bios = "BIOS read cancelled by Reset. Replace or clear the BIOS selection.";
        if (loadingDisc) {
          discGeneration++;
          selectionErrors.disc = "Disc read cancelled by Reset. Replace or clear the disc selection.";
        }
        loadingBios = loadingDisc = false;
      }
      await reset();
      if (restart && pauseRevision === revision && previous + 1 === bootGeneration && !document.hidden && !$("help").open &&
          sessionStarted && bootValid && !selectionError() && playerInputReady() && canExecute() && !$("settings").open && view === "play") {
        await startPlaying();
      }
    }, { clearError: false });
  } finally { resetPending = false; }
}

async function reset({ clearMedia = false } = {}) {
  const generation = ++bootGeneration;
  visibilityPause = null;
  resetting = true;
  if (coverOpen && loadingDisc) {
    discGeneration++;
    loadingDisc = false;
  }
  coverOpen = false;
  liveDiscError = "";
  const current = () => generation === bootGeneration;
  cancelBackupReadForBoot();
  setPlaying(false);
  queuedAudio = [];
  audio.setPaused(true);
  releaseButtons();
  clearWorkerPlayback();
  clearDisplay();
  attemptedBoot = true;
  bootValid = false;
  saveResetRequired = false;
  const mode = effectiveBootMode(), rom = biosBytes;
  await act(async () => {
    if (clearMedia) await emulator.clear_media();
    if (!current()) return;
    // The rejected empty ROM clears execution while retaining mounted media.
    try { await emulator.reset_bios(new Uint8Array()); } catch { /* Expected size rejection. */ }
    if (!current()) return;
    // A media selection may supersede the reset that requested the slot.
    if (pendingCartridge !== undefined) await installCartridge(pendingCartridge);
    if (!current()) return;
    // Claim the bytes only when this reset is ready to transfer them. A newer
    // BIOS reset can otherwise supersede this operation while retaining the disc.
    if (pendingDisc) {
      const media = pendingDisc;
      const discToken = discGeneration;
      pendingDisc = null;
      const mount = mountDisc(media);
      const mounting = mount.then(async referenced => {
        if (discMount === mounting) {
          loadedDisc = true;
          await acceptDisc(media, referenced, () => discToken === discGeneration);
        }
      }, error => {
        if (discToken === discGeneration) selectionErrors.disc = media.entry ? rejectDiscCopy(media.entry, error.message) : String(error);
        throw error;
      }).finally(() => {
        if (discMount === mounting) discMount = null;
        if (discToken === discGeneration) discCandidate = "";
      });
      discMount = mounting;
    }
    // A newer machine reset can reuse an in-flight mount for the same disc.
    if (discMount) await discMount;
    if (!current() || loadingFile() || deferredDisc || selectionError() || mode === "blocked") return;
    if (mode === "fixture") await emulator.reset_hle();
    else if (mode === "bios") await emulator.reset_bios(rom);
    else if (loadedDisc) await emulator.reset_loaded_disc();
    else return;
    if (current()) {
      bootValid = true;
      // Library restoration and media selection prepare a machine for either
      // Load/Resume or Play. Only a committed reset starts a timeline here.
      coldBootPending = true;
      if (!restoringSession && (resetPending || sessionStarted)) await beginColdBoot();
    }
  }, { current });
  if (current()) {
    resetting = false;
    screen.width = emulator.state.width;
    screen.height = emulator.state.height;
    setDisplayRatio();
    render();
  }
}

const savedBiosError = "Could not restore the saved BIOS. Reopen the original file, choose another saved BIOS, or clear the selection.";
const biosPicker = $("bios-picker");
let biosPickerEntries = [];

function rejectBios(message, id) {
  biosId = id;
  biosBytes = null;
  sessionStarted = loadingBios = false;
  selectionErrors.bios = message;
  return reset();
}

async function selectBios({ file, id, name = "", restore = false }) {
  const generation = ++biosGeneration;
  const current = () => generation === biosGeneration;
  const previousBoot = bootGeneration;
  const previous = { name: selectionNames.bios, error: selectionErrors.bios, notice: biosNotice, debugFixture };
  const retire = async () => {
    const retired = await retireMedia("BIOS change");
    if (!current()) return false;
    if (!retired) {
      loadingBios = false;
      selectionNames.bios = previous.name;
      selectionErrors.bios = previous.error;
      biosNotice = previous.notice;
      debugFixture = previous.debugFixture;
      $("error").textContent = selectionError();
      render();
    }
    return retired;
  };
  if (playing && !biosBytes) void act(() => pause({ checkpoint: false }), { clearError: false });
  loadingBios = true;
  debugFixture = false;
  biosNotice = selectionErrors.bios = "";
  selectionNames.bios = file?.name ?? name;
  $("error").textContent = selectionError();
  render();

  if (file && file.size !== BIOS_SIZE) {
    // Publish the synchronous validation failure and cancel pending imports
    // immediately, even while storage is deciding whether boot can change.
    const message = `Select a raw 512 KiB BIOS (524288 bytes); received ${file.size} bytes.`;
    cancelBackupReadForBoot();
    selectionErrors.bios = $("error").textContent = message;
    render();
    if (await retire()) await rejectBios(message, null);
    return;
  }
  if (file) void requestPersistence();
  let entry;
  try {
    entry = file ? { name: file.name, bytes: new Uint8Array(await file.arrayBuffer()) } : await readBios(id);
    if (!validBios(entry.bytes)) throw new Error("BIOS read did not contain 524288 bytes");
  } catch (error) {
    if (current() && await retire()) await rejectBios(file
      ? `Could not read BIOS locally: ${error}. Select the file again.`
      : savedBiosError, id ?? null);
    return;
  }
  if (!current()) return;

  const sameBios = bootValid && biosBytes && entry.bytes.every((byte, offset) => byte === biosBytes[offset]);
  if ((!sameBios || previousBoot !== bootGeneration) && !await retire()) return;
  let notice = "";
  if (!restore) {
    try {
      if (file) entry.id = await identifyBios(entry.bytes);
      if (!current()) return;
      entry.name = await rememberBios({
        id: entry.id, name: entry.name, bytes: file ? entry.bytes : undefined,
      }, current);
    } catch {
      notice = file
        ? "BIOS available for this session only. Browser storage could not remember it."
        : "Browser storage could not remember this BIOS selection.";
    }
  }
  if (!current()) return;

  biosBytes = entry.bytes;
  biosId = entry.id ?? null;
  selectionNames.bios = entry.name;
  biosNotice = notice;
  loadingBios = false;
  if (sameBios && previousBoot === bootGeneration) render();
  else {
    sessionStarted = false;
    await reset();
  }
}

async function restoreBios() {
  let id;
  try {
    id = await selectedBios();
  } catch {
    await rejectBios("Could not check the saved BIOS selection. Open a local BIOS or clear the selection to continue.", null);
    return;
  }
  if (id !== undefined) await selectBios({ id, restore: true });
}

async function clearBios({ removed = false } = {}) {
  const generation = ++biosGeneration;
  const current = () => generation === biosGeneration;
  if (!removed && (!await retireMedia("BIOS change") || !current())) return;
  biosBytes = biosId = null;
  loadingBios = debugFixture = sessionStarted = false;
  selectionNames.bios = selectionErrors.bios = "";
  biosNotice = removed ? "Saved copy removed and BIOS selection cleared." : "";
  $("bios").value = "";
  if (removed) await reset();
  else await act(async () => {
    // Start the write before resetting so a later selection can supersede it.
    const saved = clearSelectedBios().catch(() => {
      if (current()) biosNotice = "BIOS cleared for this session. Browser storage could not remember the change.";
    });
    await reset();
    await saved;
  }, { current, clearError: false });
}

function updateBiosPickerSelection() {
  const name = selectionNames.bios;
  const current = biosPickerEntries.find(entry => entry.id === biosId)?.label ?? name;
  setText("bios-picker-selection", selectionErrors.bios ? "BIOS selection needs attention." :
    loadingBios ? "Reading BIOS locally…" : current ? `Selected: ${current}` : "No BIOS selected.");
  setText("bios-picker-notice", selectionErrors.bios || biosNotice);
}

async function refreshBiosPicker(message = "") {
  const list = $("bios-list");
  list.replaceChildren();
  biosPickerEntries = [];
  setText("bios-library-status", "Reading saved BIOS files…");
  let entries;
  try { entries = await listBios(); }
  catch {
    setText("bios-library-status", "Could not read the BIOS library. You can still open a local file.");
    return;
  }
  setText("bios-library-status", message || (entries.length ? "" : "No saved BIOS files."));
  const names = new Map();
  for (const { name } of entries) names.set(name, (names.get(name) ?? 0) + 1);
  biosPickerEntries = entries;
  const rows = entries.map(entry => {
    entry.label = names.get(entry.name) > 1 ? `${entry.name} · ${String(entry.id).slice(0, 12)}` : entry.name;
    const row = document.createElement("li");
    const select = document.createElement("button");
    select.type = "button";
    select.textContent = entry.label;
    select.setAttribute("aria-pressed", String(entry.id === biosId && !selectionErrors.bios));
    select.addEventListener("click", () => {
      biosPicker.close();
      void selectBios(entry);
    });
    const remove = document.createElement("button");
    remove.type = "button";
    remove.textContent = "Remove";
    remove.setAttribute("aria-label", `Remove saved copy of ${entry.label}`);
    remove.addEventListener("click", async () => {
      $("bios-picker-actions").disabled = true;
      try {
        if (entry.id === biosId && !await retireMedia("BIOS change")) return;
        await removeBios(entry.id, entry.id === biosId);
        const removedSelection = entry.id === biosId;
        if (removedSelection) await clearBios({ removed: true });
        await refreshBiosPicker(removedSelection ? "" : "Saved copy removed.");
      } catch {
        setText("bios-library-status", "Could not remove the saved BIOS. Try again.");
      } finally {
        $("bios-picker-actions").disabled = false;
        if (biosPicker.open) $("bios-open-local").focus();
      }
    });
    row.append(select, remove);
    return row;
  });
  list.replaceChildren(...rows);
  updateBiosPickerSelection();
}

const discPicker = $("disc-picker");
function rejectDiscCopy(entry, detail) {
  unreadableDiscCopies.add(entry.id);
  return `Could not open the saved disc. Retry in My discs, reopen the original files, choose another disc, or clear the selection.${detail ? ` (${detail})` : ""}`;
}

async function restoreDiscSelection() {
  try {
    deferredDisc = await selectedDisc();
    discId = deferredDisc?.id ?? null;
    selectionNames.disc = deferredDisc?.name ?? "";
  } catch {
    selectionErrors.disc = $("error").textContent =
      "Could not check the saved disc selection. Open a local disc or clear the selection to continue.";
  }
}

async function rememberDiscSelection(id, current) {
  try { await selectDiscCopy(id, current); }
  catch {
    if (current() && !discNotice) discNotice = "Browser storage could not remember the disc selection.";
  }
  if (current()) render();
}

function mountDisc(media) {
  const { bytes, cue, names, lengths, live } = media;
  // Only the loader needs this buffer. The library copies the original Files.
  media.bytes = null;
  if (cue === undefined) return live ? emulator.insert_open_disc(bytes) : emulator.mount_disc(bytes);
  return live ? emulator.insert_open_cue(cue, names, lengths, bytes) : emulator.mount_cue(cue, names, lengths, bytes);
}

async function acceptDisc(media, referenced, current) {
  if (!current()) return;
  selectionNames.disc = media.name;
  deferredDisc = null;
  discId = media.entry?.id ?? null;
  if (media.entry) {
    unreadableDiscCopies.delete(discId);
    if (media.live) {
      discNotice = "";
      await rememberDiscSelection(discId, current);
    }
    return;
  }
  discNotice = "";
  const files = referenced ? [media.files[0], ...Array.from(referenced, i => media.files[i + 1])] : media.files;
  try {
    const copy = await rememberDisc(media.format, files, current, id => unreadableDiscCopies.has(id));
    if (current() && copy) {
      discId = copy.id;
      unreadableDiscCopies.delete(copy.id);
    }
  } catch {
    if (!current()) return;
    discNotice = "Disc available for this session only. Browser storage could not remember it.";
    await rememberDiscSelection(null, current);
  }
}

// Finish the Worker's current field before a live CD mutation. Discard host
// PCM queued before opening the cover while its presentation is settled.
async function changeLiveDisc(operation, failure) {
  visibilityPause = null;
  changingLiveDisc = true;
  if (!coverOpen) {
    queuedAudio = [];
    audio.setPaused(true);
  }
  liveDiscError = "";
  const previousDisc = discId;
  let retired = false;
  try {
    // Retire the old drive state before the Worker can change it. A storage
    // failure must not mark a retained disc as unreadable.
    retired = await forgetSession({ keepTarget: true, action: "Disc change" });
    if (!retired) {
      liveDiscError = "Disc unchanged. Retry when local storage is available.";
      return;
    }
    await operation();
    if (previousDisc !== discId) stateTarget = "";
  } catch (error) {
    liveDiscError = failure ? failure(error.message) :
      `Could not change the disc: ${error.message}. Try again with a complete local image.`;
  } finally {
    changingLiveDisc = false;
    render();
    // A rejected image leaves the original disc mounted. Save that state too.
    if (retired) void checkpoint();
  }
}

async function selectDisc({ files, entry, sessionForgotten = false }) {
  if (!entry && ($("controls").disabled || !files.length)) return false;
  const live = liveDiscSession();
  if (live && (!coverOpen || loadingDisc || changingLiveDisc)) {
    if (!coverOpen) {
      liveDiscError = "Open the cover before inserting or changing the disc.";
      render();
    }
    return false;
  }
  visibilityPause = null;
  selectionErrors.disc = liveDiscError = "";
  const generation = ++discGeneration;
  const boot = bootGeneration;
  const selectionCurrent = () => generation === discGeneration;
  const current = () => selectionCurrent() && (!live || boot === bootGeneration);
  const name = entry?.name ?? files.map(file => file.name).join("\n");
  if (!live) {
    discCandidate = name;
    if (playing) void act(() => pause({ checkpoint: false }));
  }
  const reject = message => {
    loadingDisc = false;
    discCandidate = "";
    if (live) liveDiscError = message;
    else selectionErrors.disc = $("error").textContent = message;
    render();
  };
  const invalidFiles = "Select one self-contained CHD v5 CD-ROM, one complete 2048-byte-sector ISO (18 to 450000 sectors), or one CUE and all its referenced BINARY track files together (up to 1058400000 bytes). A lone raw BIN needs its CUE.";
  loadingDisc = true;
  $("error").textContent = selectionError();
  render();
  try {
    if (entry) files = await readDiscCopy(entry.id);
    if (!current()) return false;
    const cueFiles = files.filter(file => /\.cue$/i.test(file.name));
    const cue = cueFiles.length === 1 ? cueFiles[0] : null;
    const file = files[0];
    const chd = !cue && /\.chd$/i.test(file.name);
    if ((!cue && (files.length !== 1 || (chd ? file.size < 124 || file.size > MAX_MEDIA_BYTES : !/\.iso$/i.test(file.name) || file.size < 18 * 2048 || file.size > MAX_ISO_BYTES || file.size % 2048 !== 0))) ||
        cueFiles.length > 1 || files.filter(file => file !== cue).reduce((total, file) => total + file.size, 0) > MAX_MEDIA_BYTES ||
        (cue && (cue.size > 1048576 || files.length < 2 || files.length > 100))) {
      reject(entry ? rejectDiscCopy(entry, invalidFiles) : invalidFiles);
      return false;
    }
    if (!entry) void requestPersistence();
    const media = { name, entry, live };
    if (cue) {
      media.format = "cue";
      const tracks = files.filter(file => file !== cue);
      media.cue = new TextDecoder("utf-8", { fatal: true }).decode(await cue.arrayBuffer());
      if (!current()) return false;
      // Aggregate file handles before allocating the one transport buffer.
      media.bytes = new Uint8Array(await new Blob(tracks).arrayBuffer());
      media.names = tracks.map(file => file.name).join("\0");
      media.lengths = new Uint32Array(tracks.map(file => file.size));
      media.files = [cue, ...tracks];
    } else {
      media.bytes = new Uint8Array(await file.arrayBuffer());
      const chdHeader = new TextDecoder().decode(media.bytes.subarray(0, 8)) === "MComprHD";
      if (chd && !chdHeader) {
        throw new Error("Invalid CHD header; expected CHD v5 CD-ROM.");
      }
      media.format = chdHeader ? "chd" : "iso";
      media.files = files;
    }
    if (!current()) return false;
    if (!live && !sessionForgotten) {
      const retired = await retireMedia("Disc change");
      if (!current()) return false;
      if (!retired) {
        loadingDisc = false;
        discCandidate = "";
        render();
        return false;
      }
    }
    loadingDisc = false;
    if (live) {
      await act(() => changeLiveDisc(async () => {
        const referenced = await mountDisc(media);
        loadedDisc = true;
        await acceptDisc(media, referenced, selectionCurrent);
      }, entry ? detail => rejectDiscCopy(entry, detail) : undefined));
    } else {
      debugFixture = sessionStarted = false;
      pendingDisc = media;
      await reset();
    }
  } catch (error) {
    if (current()) reject(entry ? rejectDiscCopy(entry) : `Could not read disc locally: ${error}. Select the file again.`);
  }
  return current() && bootValid && !deferredDisc && !selectionError() && !liveDiscError;
}

async function chooseDiscCopy(entry) {
  if (liveDiscSession()) {
    void selectDisc({ entry });
    return;
  }
  const generation = ++discGeneration;
  if (!await retireMedia("Disc change") || generation !== discGeneration) return;
  if (playing) void act(() => pause({ checkpoint: false }), { clearError: false });
  else visibilityPause = null;
  loadingDisc = debugFixture = sessionStarted = false;
  pendingDisc = discMount = null;
  discCandidate = discNotice = selectionErrors.disc = "";
  // A cold selection can be displayed and remembered before touching OPFS.
  // Play or an explicit Reset will mount it using the normal loader.
  deferredDisc = entry;
  discId = entry.id;
  selectionNames.disc = entry.name;
  $("error").textContent = selectionError();
  clearDisplay();
  render();
  void act(() => rememberDiscSelection(entry.id, () => discId === entry.id), { clearError: false });
}

async function removeDisc({ deleted = false } = {}) {
  const live = liveDiscSession();
  if (live && (!coverOpen || !loadedDisc || loadingDisc || changingLiveDisc)) return;
  const generation = ++discGeneration;
  const current = () => generation === discGeneration;
  const clearSelection = () => {
    selectionErrors.disc = selectionNames.disc = discCandidate = discNotice = "";
    pendingDisc = discMount = deferredDisc = discId = null;
    loadedDisc = loadingDisc = false;
    $("disc").value = "";
    if (!deleted) return selectDiscCopy(null, current).catch(() => {
      if (current()) discNotice = "Disc cleared for this session. Browser storage could not remember the change. A previously selected disc may reappear after reload.";
    });
  };
  // Keep the last displayed selection until the preference transaction settles.
  if (!deleted) discClear = { generation, name: selectionNames.disc || discCandidate };
  await act(async () => {
    try {
      if (live) {
        await changeLiveDisc(async () => {
          await emulator.remove_open_disc();
          await clearSelection();
        });
      } else {
        if (!deleted && (!await retireMedia("Disc change") || !current())) return;
        debugFixture = sessionStarted = false;
        const preference = clearSelection();
        await reset({ clearMedia: true }).finally(() => preference);
      }
    } finally {
      if (discClear?.generation === generation) discClear = null;
    }
  }, { current, clearError: live });
}

function discSize(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  if (bytes < 1024 ** 3) return `${(bytes / 1024 ** 2).toFixed(1)} MiB`;
  return `${(bytes / 1024 ** 3).toFixed(1)} GiB`;
}

function updateDiscPickerSelection() {
  const name = selectionNames.disc;
  setText("disc-picker-selection", discClear?.generation === discGeneration ? "Clearing disc…" :
    name ? `Selected: ${name.replaceAll("\n", " · ")}` : "No disc selected.");
  setText("disc-picker-notice", selectionErrors.disc || liveDiscError || discNotice);
  for (const button of $("disc-list").querySelectorAll("[data-disc-id]")) {
    const pressed = String(button.dataset.discId === discId);
    if (button.getAttribute("aria-pressed") !== pressed) button.setAttribute("aria-pressed", pressed);
  }
}

async function refreshDiscPicker(message = "") {
  const list = $("disc-list");
  list.replaceChildren();
  setText("disc-library-usage", "");
  setText("disc-library-status", "Reading saved discs…");
  let entries;
  try { entries = await listDiscs(); }
  catch {
    setText("disc-library-status", "Could not read My discs. You can still open a local disc.");
    return;
  }
  setText("disc-library-status", message || (entries.length ? "" : "No saved discs."));
  const names = new Map();
  for (const { name } of entries) names.set(name, (names.get(name) ?? 0) + 1);
  const rows = entries.map(({ id, name, size, removalPending }) => {
    const label = names.get(name) > 1 ? `${name} · ${id.slice(0, 12)}` : name;
    const row = document.createElement("li");
    const select = document.createElement("button");
    select.type = "button";
    select.textContent = `${label} · ${removalPending ? "Removal pending" : discSize(size)}`;
    select.dataset.discId = id;
    select.disabled = Boolean(removalPending);
    select.addEventListener("click", () => {
      discPicker.close();
      void chooseDiscCopy({ id, name });
    });
    const remove = document.createElement("button");
    remove.type = "button";
    remove.textContent = "Remove";
    remove.setAttribute("aria-label", `Remove saved copy of ${label}`);
    remove.addEventListener("click", () => void act(async () => {
      $("disc-picker-actions").disabled = true;
      try {
        if (id === discId && !liveDiscSession() && !await retireMedia("Disc change")) return;
        const removed = await removeDiscCopy(id);
        unreadableDiscCopies.delete(id);
        if (id === discId) await removeDisc({ deleted: true });
        await refreshDiscPicker(removed ? "Saved copy removed." : "Could not finish removing the saved disc. Try again.");
      } catch {
        setText("disc-library-status", "Could not remove the saved disc. Try again.");
      } finally {
        $("disc-picker-actions").disabled = false;
        if (discPicker.open) $("disc-open-local").focus();
      }
    }, { clearError: false }));
    row.append(select, remove);
    return row;
  });
  list.replaceChildren(...rows);
  updateDiscPickerSelection();
  const used = discSize(entries.reduce((total, entry) => total + entry.size, 0));
  const usage = `${used} used by My discs`;
  setText("disc-library-usage", usage);
  try {
    const { quota, usage: originUsage } = await navigator.storage.estimate();
    if (Number.isFinite(quota) && Number.isFinite(originUsage)) {
      setText("disc-library-usage", `${usage} · about ${discSize(Math.max(0, quota - originUsage))} available for this site`);
    }
  } catch { /* Browser storage estimates are optional. */ }
}

function showSaveStorage(status) {
  saveStorage = status;
  if (resumeBlockedByStorage && (status.state === "empty" || status.state === "ready")) resumeWarning("");
  const message = {
    loading: "Restoring local saves…",
    empty: "Local storage is available. No console saves have been stored yet.",
    ready: "A saved copy is available locally.",
    pending: "New save changes are waiting to be stored…",
    saving: "Saving changes locally…",
    "session-only": "Console changes are kept in this session. Export copies before reloading.",
    "restore-error": "Could not restore local saves. Existing storage is protected.",
    "write-error": "Changes are unsaved. Export a copy or retry local storage.",
  }[status.state];
  const description = status.message ? `${message} ${status.message}` : message;
  setText("save-storage-status", description);
  const needsRecovery = status.state.endsWith("-error") || status.state === "session-only";
  // Keep progress available in Advanced. A retry can report "saving" before it succeeds or fails.
  if (needsRecovery) {
    saveRecovery("");
    setText("save-warning", description);
  } else if ($("save-warning").textContent && (status.state === "ready" || status.state === "empty")) {
    setText("save-warning", "");
    saveRecovery("Local storage is available again.", 3000);
  }
  $("open-save-management").hidden = !needsRecovery;
  for (const [index, { id }] of backupDevices.entries()) {
    const saved = status.devices?.[index];
    setText(`${id}-persistence`, status.state === "session-only" ? "Session only." :
      status.state.endsWith("-error") ? "Current session only until storage recovers." :
      saved ? "Local copy is available." : status.state === "loading" ? "Restoring…" : "No local copy yet.");
  }
  if (emulator?.state) render();
}

try {
  emulator = new WorkerEmulator({ onFrame: presentFrame, onAudio: deliverAudio, persistSaves: true, onSaveStatus: showSaveStorage,
    displayCanvas: gpuDisplay.take(), onDisplay: status => gpuDisplay.status(status),
    onError: error => {
      // The ready rejection below owns actionable startup diagnostics.
      if (emulator?.state) void act(async () => { throw error; });
    } });
  gpuDisplay.send = message => emulator.client.display(message);
  await emulator.ready;
  // Playback uses relaxed timing; `?timing=exact` keeps the cycle scheduler.
  if (new URLSearchParams(location.search).get("timing") === "exact") await emulator.set_fast_mode(false);
  // Relaxed playback drops SH-2 cache and bus timing: faster, less
  // compatible. `?cpu=timed` keeps them for a title that needs them.
  if (new URLSearchParams(location.search).get("cpu") !== "timed") await emulator.set_lean_cpu(true);
  let preferredSlot;
  try { preferredSlot = Number(localStorage.getItem(cartridgePreference)); } catch { /* Optional preference. */ }
  if ([1, 2, 3].includes(preferredSlot)) {
    try { await installCartridge(preferredSlot); }
    catch (error) { setText("error", String(error)); }
  }
  $("cartridge").addEventListener("change", async event => {
    const select = event.currentTarget;
    const slot = Number(select.value);
    if (slot === cartridge) return;
    const restoreFocus = document.activeElement === select;
    if (!await retireMedia("Cartridge change")) return;
    pendingCartridge = slot;
    await reset();
    if (restoreFocus && document.activeElement === document.body && !select.disabled) select.focus();
  });
  $("retry-saves").addEventListener("click", () => void act(async () => {
    await pause();
    const generation = bootGeneration;
    void requestPersistence();
    const { resetRequired, transportError } = await emulator.retrySaves();
    if (generation !== bootGeneration) return;
    if (resetRequired) saveReplaced(generation);
    if (transportError) setText("error", `Playback error (${transportError}).`);
  }, { clearError: false }));

  const dialog = $("clear-backup");
  let clearDevice;
  for (const { id, size, method, file: downloadName } of saveFiles) {
    const battery = method === "battery_recovery";
    const description = battery ? "clock and settings" : `${size} backup bytes`;
    const picker = $(`${id}-import`);
    const output = $(`${id}-status`);
    picker.addEventListener("change", async () => {
      if (importingBackup) return;
      const generation = ++backupGeneration;
      const file = picker.files[0];
      picker.value = ""; // Selecting the same file again must work.
      const sessionOnly = saveStorage.state === "session-only" ||
        (!$("session-only-option").hidden && $("session-only-import").checked);
      if (backupReadStatus) {
        backupReadStatus.textContent = "Import cancelled by a newer import. Current console data was preserved.";
      }
      backupReadStatus = file ? output : null;
      try {
        await pause();
        if (generation !== backupGeneration || !file) return;
        if (file.size !== size) {
          throw new Error(`select a ${size}-byte ${battery ? "clock and settings file" : "packed image"}; received ${file.size} bytes.`);
        }
        output.textContent = battery ? "Reading clock and settings locally…" : "Reading backup RAM locally…";
        const bytes = new Uint8Array(await file.arrayBuffer());
        if (generation !== backupGeneration) return;
        backupReadStatus = null;
        if (!sessionOnly) void requestPersistence();
        importingBackup = true;
        const importBoot = bootGeneration;
        output.textContent = `Importing ${description}…`;
        render();
        const { transportError } = await emulator[`import_${method}`](bytes, sessionOnly);
        saveReplaced(importBoot);
        const resetHint = saveResetRequired ? " Reset to boot with the new data." : "";
        const playbackError = transportError ? ` Playback error (${transportError}).` : "";
        output.textContent = `Imported ${description}${sessionOnly ? " for this session only" : ""}. Playback is paused.${resetHint}${playbackError}`;
      } catch (error) {
        if (generation === backupGeneration) output.textContent = `${battery ? "Clock and settings" : "Backup"} unchanged: ${error}`;
      } finally {
        if (generation === backupGeneration) {
          backupReadStatus = null;
          importingBackup = false;
          render();
        }
      }
    });
    $(`${id}-export`).addEventListener("click", async () => {
      let url;
      try {
        await pause();
        const bytes = await emulator[`export_${method}`]();
        url = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
        const link = document.createElement("a");
        link.href = url;
        link.download = downloadName;
        link.click();
        output.textContent = `Exported ${description}.`;
      } catch (error) {
        output.textContent = `Could not export ${battery ? "clock and settings" : "backup RAM"}: ${error}`;
      } finally {
        if (url) setTimeout(() => URL.revokeObjectURL(url), 1000);
        render();
      }
    });
  }
  for (const device of backupDevices) {
    $(`${device.id}-clear`).addEventListener("click", () => {
      clearDevice = device;
      dialog.returnValue = "cancel";
      setText("clear-backup-title", `Clear ${device.name}?`);
      dialog.showModal();
    });
  }
  dialog.addEventListener("close", async () => {
    if (dialog.returnValue !== "clear") return;
    const { id, name, size, method } = clearDevice;
    const button = $(id + "-clear");
    const restoreFocus = document.activeElement === button;
    await act(async () => {
      await pause();
      const clearBoot = bootGeneration;
      try {
        const { transportError } = await emulator[`import_${method}`](new Uint8Array(size));
        saveReplaced(clearBoot);
        const resetHint = saveResetRequired ? " Reset to boot with the cleared device." : "";
        const playbackError = transportError ? ` Playback error (${transportError}).` : "";
        setText(`${id}-status`, `Cleared ${name}. Playback is paused.${resetHint}${playbackError}`);
      } catch (error) {
        setText(`${id}-status`, `Backup unchanged: ${error}`);
      }
    }, { clearError: false });
    if (restoreFocus && document.activeElement === document.body && !button.disabled) button.focus();
  });
  $("reset").addEventListener("click", event => void resetFromControl(false, event));
  $("restart").addEventListener("click", event => void resetFromControl(true, event));
  $("play").addEventListener("click", async event => {
    const play = event.currentTarget;
    if (play.disabled || document.hidden) return;
    if (playing) {
      const wasFocused = document.activeElement === play;
      void act(pause).then(() => {
        if (wasFocused && document.activeElement === document.body && !play.disabled) play.focus({ preventScroll: true });
      });
      return;
    }
    void enableAudio(event); // Before persistence or disc loading.
    void requestPersistence();
    if (deferredDisc) {
      const revision = pauseRevision;
      if (!await selectDisc({ entry: deferredDisc }) || pauseRevision !== revision ||
          document.hidden || discPicker.open || $("bios-picker").open) return;
    }
    sessionStarted = true;
    void act(startPlaying);
  });
  $("fixture").addEventListener("click", async () => {
    if (!await retireMedia("Media change")) return;
    sessionStarted = false;
    biosGeneration++;
    discGeneration++;
    loadingBios = loadingDisc = false;
    selectionErrors.bios = selectionErrors.disc = "";
    biosBytes = pendingDisc = discMount = deferredDisc = discId = null;
    biosId = null;
    biosNotice = discNotice = "";
    loadedDisc = false;
    $("disc").value = $("bios").value = "";
    selectionNames.disc = selectionNames.bios = "";
    discCandidate = "";
    debugFixture = true;
    const generation = discGeneration;
    void rememberDiscSelection(null, () => generation === discGeneration);
    void reset({ clearMedia: true });
  });
  $("step").addEventListener("click", () => act(async () => { await beginColdBoot(); return emulator.step(); }));
  $("run").addEventListener("click", () => act(async () => {
    const count = Number($("count").value);
    if (!Number.isInteger(count) || count < 1 || count > 10000) {
      throw new Error("Enter a whole instruction count from 1 to 10000.");
    }
    await beginColdBoot();
    return emulator.run_steps(count);
  }));
  $("bios").addEventListener("change", () => {
    if (restoringSession) return;
    const file = $("bios").files[0];
    if (!file) return;
    if (biosPicker.open) biosPicker.close();
    void selectBios({ file });
  });
  function openBiosPicker(event) {
    event.currentTarget.focus({ preventScroll: true });
    updateBiosPickerSelection();
    biosPicker.showModal();
    render();
    void refreshBiosPicker();
  }
  $("bios-choose").addEventListener("click", openBiosPicker);
  $("insert-bios").addEventListener("click", openBiosPicker);
  biosPicker.addEventListener("close", render);
  $("bios-open-local").addEventListener("click", () => {
    $("bios").value = ""; // Retry the same file without treating cancellation as a selection.
    $("bios").click();
  });
  $("bios-clear").addEventListener("click", () => {
    void clearBios();
    $("bios-choose").focus({ preventScroll: true });
  });
  $("disc-cover").addEventListener("click", () => void act(() => changeLiveDisc(async () => {
    const open = !coverOpen;
    await emulator.set_cd_cover_open(open);
    coverOpen = open;
  })));
  $("disc").addEventListener("change", () => {
    const files = [...$("disc").files];
    if (!files.length) return;
    if (discPicker.open) discPicker.close();
    void selectDisc({ files });
  });
  $("disc").addEventListener("cancel", () => {
    if (liveDiscSession() && coverOpen) {
      liveDiscError = "Selection cancelled. Choose the disc files to try again.";
      render();
    }
  });
  function openDiscPicker(event) {
    event.currentTarget.focus({ preventScroll: true });
    updateDiscPickerSelection();
    discPicker.showModal();
    render();
    void refreshDiscPicker();
  }
  $("disc-choose").addEventListener("click", openDiscPicker);
  $("insert-disc").addEventListener("click", openDiscPicker);
  discPicker.addEventListener("close", render);
  $("disc-open-local").addEventListener("click", () => {
    $("disc").value = ""; // Allow retrying the same files while preserving the active disc on cancel.
    $("disc").click();
  });
  $("disc-clear").addEventListener("click", () => {
    void removeDisc();
    $("disc-choose").focus({ preventScroll: true });
  });
  const dropZone = $("disc-drop");
  for (const type of ["dragenter", "dragover"]) dropZone.addEventListener(type, event => {
    event.preventDefault();
    if (!$("controls").disabled && (!liveDiscSession() || coverOpen)) dropZone.classList.add("drag-over");
  });
  dropZone.addEventListener("dragleave", () => dropZone.classList.remove("drag-over"));
  dropZone.addEventListener("drop", event => {
    event.preventDefault();
    dropZone.classList.remove("drag-over");
    if ($("controls").disabled) return;
    $("disc").value = "";
    void selectDisc({ files: [...event.dataTransfer.files] });
  });
  // Prevent a dropped image outside the target from navigating away from the tab.
  for (const type of ["dragover", "drop"]) window.addEventListener(type, event => event.preventDefault());
  $("frame").addEventListener("click", () => act(advanceFrame));
  const keys = { ArrowUp: 1, ArrowDown: 2, ArrowLeft: 4, ArrowRight: 8,
    KeyZ: 64, KeyX: 16, KeyC: 32, KeyA: 1024, KeyS: 512, KeyD: 256,
    KeyQ: 2048, KeyW: 4096, Enter: 128 };
  const port2Keys = { KeyI: 1, KeyK: 2, KeyJ: 4, KeyL: 8, KeyO: 16, KeyP: 32, KeyU: 64, ShiftRight: 128 };
  for (const eventName of ["keydown", "keyup"]) {
    window.addEventListener(eventName, (event) => {
      const mask = keys[event.code];
      const port2Mask = port2Keys[event.code];
      if ((!mask && !port2Mask) || !acceptsInput() || document.hidden || !document.hasFocus() || document.activeElement !== $("screen")) return;
      // Leave host shortcuts alone. Always accept keyup, even if a modifier
      // changed while held; repeats cannot reacquire a key released by blur/pause.
      if (eventName === "keydown" && (event.ctrlKey || event.altKey || event.metaKey)) return;
      event.preventDefault();
      if (eventName === "keydown" && event.repeat) return;
      if (eventName === "keydown") {
        unlockGameAudio(event);
        buttons |= mask ?? 0;
        port2Buttons |= port2Mask ?? 0;
      } else {
        buttons &= ~(mask ?? 0);
        port2Buttons &= ~(port2Mask ?? 0);
      }
      pollGamepads();
    });
  }
  $("screen").addEventListener("blur", releaseButtons);
  window.addEventListener("blur", releaseButtons);
  // Either event can arrive first. Keep one pause and its original Play
  // intent until the page returns, even when playback was already paused.
  function pauseForDeparture() {
    if (visibilityPause) return;
    const wasPlaying = playing;
    const intent = wasPlaying || pickerPlaying;
    visibilityPause = act(() => pause({ checkpoint: true, intent }), { clearError: false })
      .then(() => wasPlaying);
  }
  window.addEventListener("pagehide", pauseForDeparture);
  async function resumeAfterDeparture() {
    if (document.hidden) return;
    const paused = visibilityPause;
    if (!paused) return syncWakeLock(true);
    // Let the Worker finish pausing and checkpointing before checking readiness.
    const wasPlaying = await paused;
    if (document.hidden || visibilityPause !== paused) return;
    visibilityPause = null;
    if (!wasPlaying || $("play").disabled) return;
    // A browser may defer or deny automatic resume. Keep the next gesture
    // available even if this promise never settles. AudioOutput reports the
    // suspended state and only a failed user activation warrants a warning.
    if (audio.node && needsSound() && !audioFailed && !audioActivation) {
      void audio.enable().catch(() => {});
    }
    void act(startPlaying, { clearError: false });
  }
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) pauseForDeparture();
    else void resumeAfterDeparture();
  });
  window.addEventListener("pageshow", event => {
    if (event.persisted) void resumeAfterDeparture();
  });
  await restoreDiscSelection();
  await restoreBios();
  requestAnimationFrame(animate);
  await resumeSession();
  $("controls").disabled = false;
  setInterval(() => { if (playing && !checkpointWrite) void checkpoint(); }, 30000);
  $("debug-controls").disabled = false;
  $("fixture").disabled = false;
  $("backup-controls").disabled = false;
  render();
  // The player started: a later failure in this tab is a new one.
  try { sessionStorage.removeItem(startRecovery); } catch { /* No storage, no recovery either. */ }
} catch (error) {
  // The error stays unsaid while the page reloads; it is shown if it does not.
  if (await recoverStart()) await new Promise(resolve => setTimeout(resolve, 5000));
  $("error").textContent = `Could not load the Wasm module: ${error}. Build web/pkg and serve web/ over HTTP as described in README.`;
  $("status").textContent = "Initialization failed";
  $("player-status").textContent = "Initialization failed — emulator unavailable";
  $("recovery").hidden = false;
}
