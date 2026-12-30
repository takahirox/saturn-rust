// The page PlayerActivity draws over the native player's window.
//
// `host` is the activity (PlayerActivity.Bridge): `command` passes a line to
// the player's library (native/src/android.rs, `session`), `choose` and
// `clear` change the BIOS and the disc, `media` and `insets` are read. The
// activity calls `hostEvent` with the library's events and its own.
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
// The running machine's disc is being read.
let discBusy = false;
// A disc chosen from the empty picture starts the console.
let startWithDisc = false;
// The BIOS was changed under a running machine.
let biosWaits = false;
let media = { bios: null, disc: null };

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

function render() {
  const live = machine !== "off";
  const running = machine === "running";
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
    ? `Cover ${coverOpen ? "open" : "closed"} · ${media.disc ? "Disc inserted" : "Empty"}${discBusy ? " · Reading locally…" : ""}`
    : "");
  const blocked = machine === "loading" || (running && (!coverOpen || discBusy));
  const cover = $("disc-cover");
  cover.hidden = !running;
  cover.disabled = discBusy;
  setText("disc-cover", coverOpen ? "Close cover" : "Open cover");
  $("disc-choose").disabled = blocked;
  $("disc-clear").disabled = blocked || !media.disc;

  setText("bios-selection", media.bios ?? "No BIOS selected.");
  $("bios-choose").disabled = machine === "loading";
  $("bios-clear").disabled = machine === "loading" || !media.bios;
  setText("bios-notice", live && biosWaits ? "Used from the next reset." : "");

  $("restart").disabled = !running || !media.bios;
  place();
}

function start() {
  if (!media.bios || machine === "loading") return;
  releaseTouchInput();
  machine = "loading";
  paused = coverOpen = discBusy = biosWaits = false;
  problem("");
  host.command("pause off");
  // The console's clock is set to the device's, as the browser player sets
  // it: the BIOS does not ask for the date.
  const now = new Date();
  host.command(`start ${[now.getFullYear(), now.getMonth() + 1, now.getDate(), now.getDay(),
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
      if (machine === "loading") machine = "running";
      break;
    case "stopped":
      machine = "off";
      paused = coverOpen = discBusy = biosWaits = false;
      releaseTouchInput();
      if (rest) problem(`The console stopped: ${rest}`);
      break;
    case "disc":
      discBusy = false;
      if (rest.startsWith("failed")) {
        // The drive keeps no half-read disc, and the next start no bad file.
        problem(`The disc could not be read: ${rest.slice(7)}`);
        host.clear("disc");
      }
      break;
    case "chosen":
      readMedia();
      if (rest === "disc") {
        if (machine === "running") discBusy = true;
        else if (machine === "off" && startWithDisc && media.disc) start();
      } else if (machine !== "off") biosWaits = true;
      startWithDisc = false;
      break;
    case "media":
      readMedia();
      break;
    case "problem":
      problem(rest);
      break;
    case "insets":
      inset();
      break;
    case "back":
      if (sheet.classList.contains("open")) sheet.classList.remove("open");
      else host.leave();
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

// The touch pads, as in the browser player (web/app.js) with its fixed
// joystick and slide input.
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

function moveDirection(touch, event) {
  if (!touch.origin) {
    // The stick waits for entry, then keeps steering beyond the pad.
    if (!dpad.contains(elementAt(event))) return 0;
    const box = dpad.getBoundingClientRect();
    touch.origin = { x: box.left + box.width / 2, y: box.top + box.height / 2 };
    const radius = stick.offsetWidth / 2;
    touch.knob = { x: box.width / 2, y: box.height / 2, radius };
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
  if (target === faceButtons) touch.mask = faceMask(hit);
  else if (target === dpad) {
    // Even a pending stick belongs to one thumb.
    if ([...touches.values()].some(held => held.target === dpad)) return;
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
  else if (touch.target === faceButtons) touch.mask = faceMask(elementAt(event));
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
  if (machine !== "running") return;
  paused = !paused;
  if (paused) releaseTouchInput();
  host.command(`pause ${paused ? "on" : "off"}`);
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

// The sound's level stays from one start of the program to the next.
const mute = $("mute");
const volume = $("volume");
function sound() {
  const muted = mute.getAttribute("aria-pressed") === "true";
  volume.setAttribute("aria-valuetext", `${volume.value}%`);
  host.command(`volume ${muted ? 0 : volume.value / 100}`);
  try {
    localStorage.setItem("sound", JSON.stringify({ muted, volume: Number(volume.value) }));
  } catch {
    // Without storage the level is that of this start only.
  }
}
try {
  const saved = JSON.parse(localStorage.getItem("sound") ?? "{}");
  if (Number.isFinite(saved.volume)) volume.value = saved.volume;
  mute.setAttribute("aria-pressed", String(saved.muted === true));
} catch {
  // As above.
}
mute.addEventListener("click", () => {
  mute.setAttribute("aria-pressed", String(mute.getAttribute("aria-pressed") !== "true"));
  sound();
});
volume.addEventListener("input", sound);

inset();
readMedia();
sound();
render();
