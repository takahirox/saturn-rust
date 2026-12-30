// The page PlayerActivity draws over the native player's window.
//
// `host` is the activity (PlayerActivity.Bridge): `command` passes a line to
// the player's library (native/src/android.rs, `session`), `choose` and
// `clear` change the BIOS and the disc, `media` and `insets` are read,
// `settings` and `keep` hold what a person set. The activity calls
// `hostEvent` with the library's events and its own.
import { stickMask } from "./joystick.js";

const $ = id => document.getElementById(id);
const host = window.host;
const shell = $("player-shell");
const stage = shell.querySelector(".player-stage");
const surround = shell.querySelector(".display-surround");
const sheet = $("sheet");
const play = $("play");

// "off", "loading" while the BIOS and the disc are read, or "running".
let machine = "off";
let paused = false;
let coverOpen = false;
// Choices of a disc that the library has not answered yet: a running
// machine's disc is being read.
let discWaits = 0;
// A disc chosen from the empty picture starts the console.
let startWithDisc = false;
// The BIOS was changed under a running machine.
let biosWaits = false;
let media = { bios: null, disc: null };
// The disc in the running console's drive, which is not the chosen one
// where the drive did not take a change.
let drive = null;
// Each start has a number, which comes back with what becomes of it: an
// answer to a start before the last one is not about this console.
let run = 0;
// When Back was last answered with a warning.
let leaveAsked = -Infinity;

function setText(id, text) {
  const element = $(id);
  if (element.textContent !== text) element.textContent = text;
}

let problemTimer = 0;
function problem(text) {
  setText("problem-toast", text);
  clearTimeout(problemTimer);
  if (text) problemTimer = setTimeout(() => setText("problem-toast", ""), 8000);
}

let statusTimer = 0;
function status(text) {
  setText("state-status", text);
  clearTimeout(statusTimer);
  if (text) statusTimer = setTimeout(() => setText("state-status", ""), 3000);
}

function togglePause() {
  if (machine !== "running") return;
  paused = !paused;
  if (paused) releaseTouchInput();
  host.command(`pause ${paused ? "on" : "off"}`);
}

function render() {
  const live = machine !== "off";
  const running = machine === "running";
  const discBusy = discWaits > 0;
  shell.classList.toggle("running", running);
  $("empty-state").hidden = running;
  $("empty-actions").hidden = machine === "loading";
  $("loading").hidden = machine !== "loading";
  $("insert-bios").hidden = Boolean(media.bios);
  play.disabled = !media.bios || machine === "loading";
  setText("play", running && !paused ? "Pause" : "Play");
  for (const button of touchButtons) button.disabled = !running;

  setText("disc-selection", media.disc ?? "No disc selected.");
  setText("disc-state", running
    ? `Cover ${coverOpen ? "open" : "closed"} · ${drive ? "Disc inserted" : "Empty"}`
      + (discBusy ? " · Reading locally…" : media.disc !== drive ? " · The change waits for the next reset" : "")
    : "");
  const blocked = machine === "loading" || (running && (!coverOpen || discBusy));
  const cover = $("disc-cover");
  cover.hidden = !running;
  cover.disabled = discBusy;
  setText("disc-cover", coverOpen ? "Close cover" : "Open cover");
  $("disc-choose").disabled = blocked;
  $("disc-clear").disabled = blocked || !media.disc;

  setText("bios-selection", media.bios ?? "No BIOS selected.");
  // The change starts the console again, as Reset does.
  cartridge.disabled = machine === "loading" || (running && discBusy);
  $("bios-choose").disabled = machine === "loading";
  $("bios-clear").disabled = machine === "loading" || !media.bios;
  setText("bios-notice", live && biosWaits ? "Used from the next reset." : "");

  $("restart").disabled = !running || !media.bios || discBusy;
  place();
}

function start() {
  if (!media.bios || machine === "loading") return;
  releaseTouchInput();
  machine = "loading";
  paused = coverOpen = biosWaits = false;
  drive = media.disc;
  run++;
  problem("");
  host.command("pause off");
  // The console's clock is set to the device's, as the browser player sets
  // it: the BIOS does not ask for the date.
  const now = new Date();
  host.command(`start ${[run, now.getFullYear(), now.getMonth() + 1, now.getDate(), now.getDay(),
    now.getHours(), now.getMinutes(), now.getSeconds(), now.getMilliseconds()].join(" ")}`);
  render();
}

function readMedia() {
  const read = JSON.parse(host.media());
  media = { bios: read.bios, disc: read.disc };
  if (read.problem) problem(read.problem);
}

window.hostEvent = line => {
  const [word, rest = ""] = line.split(/ (.*)/s);
  switch (word) {
    case "running":
      if (rest === String(run) && machine === "loading") machine = "running";
      break;
    case "stopped": {
      const [name, error = ""] = rest.split(/ (.*)/s);
      if (name !== String(run)) break;
      machine = "off";
      paused = coverOpen = biosWaits = false;
      releaseTouchInput();
      if (error) problem(`The console stopped: ${error}`);
      break;
    }
    case "disc":
      // Every choice is answered once. One made before this script ran
      // was not counted.
      discWaits = Math.max(0, discWaits - 1);
      if (rest === "ready" || rest === "kept") {
        // `kept`: no console was on when the choice reached the library,
        // so a start asked for since then has it in its drive.
        if (!discWaits) drive = media.disc;
      } else if (rest.startsWith("failed")) {
        // The next start gets no bad file, and the drive what the slot says.
        problem(`The disc could not be read: ${rest.slice(7)}`);
        host.clear("disc");
      } else if (media.disc) problem("The cover was closed before the disc was read. The disc is used from the next reset.");
      break;
    case "chosen":
      readMedia();
      if (rest === "disc") {
        // The library answers: a console that is on reads the disc first.
        // Whether it was on when the choice reached it is its to say, not
        // this page's, which may have asked for a start in between.
        discWaits++;
        if (machine === "off" && startWithDisc && media.disc) start();
      } else if (machine !== "off") biosWaits = true;
      startWithDisc = false;
      break;
    case "space":
      togglePause();
      break;
    case "media":
      readMedia();
      // A kept disc found again at the program's start is answered too.
      if (rest === "disc") discWaits++;
      break;
    case "problem":
      problem(rest);
      break;
    case "insets":
      inset();
      break;
    case "back":
      if (sheet.classList.contains("open")) sheet.classList.remove("open");
      else if (machine !== "off" && performance.now() - leaveAsked > 3000) {
        // A swipe from the screen's edge, where the pads are, is Back too.
        leaveAsked = performance.now();
        status("Back again leaves. What the game has not saved is lost.");
      } else host.leave();
      break;
  }
  render();
};

// The picture's place, in the window's pixels, and the hole in the page's
// colour that shows it.
let placed = "";
function place() {
  const box = surround.getBoundingClientRect();
  const ratio = devicePixelRatio;
  const view = [box.left, box.top, box.width, box.height].map(value => Math.max(0, Math.round(value * ratio)));
  const edges = [box.left, box.top, box.right, box.bottom].map(value => `${value}px`);
  const [left, top, right, bottom] = edges;
  $("backdrop").style.clipPath = `polygon(evenodd, 0 0, 100% 0, 100% 100%, 0 100%, 0 0, `
    + `${left} ${top}, ${right} ${top}, ${right} ${bottom}, ${left} ${bottom}, ${left} ${top})`;
  const text = view.join(" ");
  if (text === placed || !view[2] || !view[3]) return;
  placed = text;
  host.command(`view ${text}`);
}
new ResizeObserver(place).observe(surround);
new ResizeObserver(place).observe(document.documentElement);
addEventListener("resize", place);
addEventListener("scroll", place, { passive: true });

function inset() {
  const [top, right, bottom, left] = host.insets().split(" ");
  const style = document.documentElement.style;
  style.setProperty("--top", `${top}px`);
  style.setProperty("--right", `${right}px`);
  style.setProperty("--bottom", `${bottom}px`);
  style.setProperty("--left", `${left}px`);
}

// The touch pads, as in the browser player (web/app.js).
const direction = $("direction");
const slideInput = $("slide-input");
const touchControls = $("touch-controls");
const dpad = $("dpad");
const stick = $("stick");
const faceButtons = shell.querySelector(".face-buttons");
const touchButtons = [...touchControls.querySelectorAll("button")];
const touches = new Map();
let pressed = 0;

function updateTouchMask() {
  let mask = 0;
  for (const touch of touches.values()) mask |= touch.mask;
  for (const button of touchButtons) button.classList.toggle("pressed", Boolean(mask & Number(button.dataset.mask)));
  if (mask === pressed) return;
  pressed = mask;
  host.command(`buttons ${mask.toString(16)}`);
}

function dpadMask(event) {
  const bounds = dpad.getBoundingClientRect();
  const x = event.clientX - bounds.left;
  const y = (event.clientY - bounds.top) / bounds.height;
  if (!(x >= 0 && x < bounds.width && y >= 0 && y < 1)) return 0;
  const vertical = y < 1 / 3 ? 1 : y >= 2 / 3 ? 2 : 0;
  const buttonWidth = dpad.querySelector(".left").offsetWidth;
  // Keep the whole centered Up and Down buttons clear of the diagonals.
  const edge = vertical ? (bounds.width - buttonWidth) / 2 : buttonWidth;
  return vertical | (x < edge ? 4 : x >= bounds.width - edge ? 8 : 0);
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

// Chromium can snap a neutral start to a toolbar button and synthesize a
// click even after pointerdown was cancelled.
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
stage.addEventListener("pointerdown", event => {
  if (event.button !== 0 || machine !== "running") return;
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
    if (touches.get(event.pointerId)?.origin) resetStick();
    if (touches.delete(event.pointerId)) updateTouchMask();
  });
}
for (const type of ["contextmenu", "dragstart", "selectstart"]) {
  addEventListener(type, event => event.preventDefault());
}

function releaseTouchInput() {
  if (!touches.size) return;
  const held = [...touches];
  touches.clear();
  resetStick();
  for (const [id, { target }] of held) if (target.hasPointerCapture(id)) target.releasePointerCapture(id);
  updateTouchMask();
}
// Fingers that were down when the program left the front are not seen coming up.
document.addEventListener("visibilitychange", releaseTouchInput);
addEventListener("blur", releaseTouchInput);

play.addEventListener("click", () => {
  if (machine === "off") return start();
  togglePause();
  render();
});
$("insert-disc").addEventListener("click", () => {
  startWithDisc = true;
  host.choose("disc");
});
$("insert-bios").addEventListener("click", () => host.choose("bios"));
$("disc-choose").addEventListener("click", () => {
  startWithDisc = false;
  host.choose("disc");
});
$("disc-clear").addEventListener("click", () => host.clear("disc"));
$("disc-cover").addEventListener("click", () => {
  coverOpen = !coverOpen;
  host.command(`cover ${coverOpen ? "open" : "closed"}`);
  render();
});
$("bios-choose").addEventListener("click", () => host.choose("bios"));
$("bios-clear").addEventListener("click", () => {
  host.clear("bios");
  // A console without its BIOS is off.
  if (machine !== "off") host.command("stop");
});
$("restart").addEventListener("click", () => {
  sheet.classList.remove("open");
  start();
});
$("more").addEventListener("click", () => sheet.classList.add("open"));
$("sheet-close").addEventListener("click", () => sheet.classList.remove("open"));
sheet.addEventListener("click", event => {
  if (event.target === sheet) sheet.classList.remove("open");
});

// What a person set stays from one start of the program to the next: the
// activity keeps it.
let settings = {};
try {
  const kept = JSON.parse(host.settings());
  if (kept && typeof kept === "object" && !Array.isArray(kept)) settings = kept;
} catch {
  // Nothing kept, or not this page's.
}
function keep(changes) {
  Object.assign(settings, changes);
  host.keep(JSON.stringify(settings));
}

const mute = $("mute");
const volume = $("volume");
function sound() {
  const muted = mute.getAttribute("aria-pressed") === "true";
  volume.setAttribute("aria-valuetext", `${volume.value}%`);
  host.command(`volume ${muted ? 0 : volume.value / 100}`);
  keep({ muted, volume: Number(volume.value) });
}
if (Number.isFinite(settings.volume)) volume.value = settings.volume;
mute.setAttribute("aria-pressed", String(settings.muted === true));
// The pads: which direction control, whether a finger slides from button to
// button, whether they are there at all (a pad or a keyboard needs none).
if ([...direction.options].some(option => option.value === settings.direction)) direction.value = settings.direction;
slideInput.checked = settings.slideInput !== false;
function arrangePads() {
  dpad.dataset.style = direction.value;
  touchControls.hidden = settings.padsHidden === true;
  shell.classList.toggle("with-pads", !touchControls.hidden);
  setText("toggle-pads", touchControls.hidden ? "Show touch pads" : "Hide touch pads");
  place();
}
direction.addEventListener("change", () => {
  releaseTouchInput();
  keep({ direction: direction.value });
  arrangePads();
});
slideInput.addEventListener("change", () => keep({ slideInput: slideInput.checked }));
$("toggle-pads").addEventListener("click", () => {
  releaseTouchInput();
  keep({ padsHidden: !touchControls.hidden });
  arrangePads();
});

// The cartridge slot. A console that is on starts again with the change,
// as one would be switched off to change it.
const cartridge = $("cartridge");
if ([...cartridge.options].some(option => option.value === settings.cartridge)) cartridge.value = settings.cartridge;
host.command(`cartridge ${cartridge.value}`);
cartridge.addEventListener("change", () => {
  keep({ cartridge: cartridge.value });
  host.command(`cartridge ${cartridge.value}`);
  if (machine === "running") start();
});

// Held sideways the media have no room beside the picture: they go into
// the sheet that More opens.
const sideways = matchMedia("(orientation: landscape)");
function arrangeMedia() {
  if (sideways.matches) $("sheet-media").append($("setup"));
  else shell.closest(".workspace").append($("setup"));
  place();
}
sideways.addEventListener("change", arrangeMedia);

mute.addEventListener("click", () => {
  mute.setAttribute("aria-pressed", String(mute.getAttribute("aria-pressed") !== "true"));
  sound();
});
volume.addEventListener("input", sound);

inset();
readMedia();
sound();
arrangeMedia();
arrangePads();
render();
