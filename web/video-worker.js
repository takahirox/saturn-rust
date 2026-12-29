// Optional original-Rust renderer. This Worker never owns guest firmware,
// CPU execution or authoritative device state; it consumes owned video data.
//
// With a display canvas and a graphics adapter that composes the probe
// scenes exactly as the software renderer does, the renderer leaves whole
// lines to the adapter and the canvas shows them (`src/gpu.rs`). The
// software renderer stays the owner of all video state and takes the lines
// back when the adapter fails.
import init, * as wasm from "./pkg/saturn_rust.js";

// A build without the GPU feature has no display.
const { VideoRenderer, VideoDisplay } = wasm;

let renderer, presentationPort, staged;
let replayMs = 0;
let nextChunk = 0;
let nextFrame = 0;
let receivedBytes = 0;
// `display` composes for `renderer`; `verified` waits for a field boundary.
let display = null, verified = null;
let developedSlot = -1, shownSlot = -1;
// Fields in a row that found the adapter more than a few fields behind.
// A second of them is an adapter that cannot keep up: a failure like a
// lost device, not a load to adapt to.
let behind = 0;
const BEHIND_FIELDS = 4, BEHIND_LIMIT = 60;
let filter = { name: "clean", width: 0, height: 0 };
function discardStaged() {
  const unused = staged;
  staged = null;
  try { unused?.free(); } catch (error) { console.warn("Renderer cleanup failed", error); }
}

function reportError(error) {
  self.postMessage({ type: "error", message: String(error?.message ?? error) });
  self.close();
}

const loaded = init();
let chain = loaded.then(() => {
  renderer = new VideoRenderer();
  self.postMessage({ type: "ready" });
}).catch(reportError);

function displayStatus(state, reason, request) {
  presentationPort?.postMessage({ type: "display", state, reason: reason && String(reason?.message ?? reason),
    request, pace: display?.pace() });
}
// A lost device can come back: a driver reset, a restarted graphics
// process. A new one is verified like the first, twice at most.
let displayCanvas = null, restarts = 0;
const RESTARTS = 2, RESTART_AFTER = 1000;
async function startDisplay(canvas) {
  displayCanvas = canvas;
  try {
    if (!VideoDisplay) throw new Error("This build has no GPU display");
    const adapter = await navigator.gpu?.requestAdapter();
    if (!adapter) throw new Error("No graphics adapter");
    if (adapter.info?.isFallbackAdapter ?? adapter.isFallbackAdapter) {
      throw new Error("Only a software graphics adapter is available");
    }
    await loaded;
    verified = await VideoDisplay.create(canvas);
  } catch (error) { displayStatus("unavailable", error); }
}
// The software renderer composes again from its next line. The field in
// flight has no picture.
function loseDisplay(error, again = true) {
  if (!display) return;
  const reason = display.error() ?? error;
  renderer.capture_fields(false);
  try { display.free(); } catch { /* The device is gone. */ }
  display = null;
  developedSlot = shownSlot = -1;
  behind = 0;
  displayStatus("lost", reason);
  if (again && restarts < RESTARTS) {
    restarts++;
    setTimeout(() => void startDisplay(displayCanvas), RESTART_AFTER);
  }
}
// The display's frame becomes the renderer's own: a saved state and a
// renderer set aside hold the picture on the screen.
async function adoptFrame() {
  if (!display) return;
  try {
    // A field completed since the last frame is still the display's to
    // compose. Nobody sees it, so it is not developed.
    display.field(renderer, false);
    // Until its first field the display holds no frame of this renderer,
    // which still has the last one it composed itself: after the display
    // took over, after a reset and in a restored state.
    if (display.composed(renderer)) renderer.adopt_frame(await display.read());
  }
  catch (error) { loseDisplay(error); }
}
function fromPage({ data }) {
  if (data.type === "filter") {
    filter = { name: String(data.name), width: data.width >>> 0, height: data.height >>> 0 };
    if (!display) return;
    display.set_filter(filter.name, filter.width, filter.height);
    if (shownSlot >= 0) display.show(shownSlot);
  } else if (data.type === "show" && display && Number.isInteger(data.slot) && data.slot >= 0) {
    // A slot developed before the picture changed size holds nothing:
    // the picture on the canvas stays until the next one.
    const shown = display.show(data.slot);
    if (shown) shownSlot = data.slot;
    if (display.failed()) loseDisplay();
    else if (shown && data.confirm !== undefined) displayStatus("shown", undefined, data.confirm);
  } else if (data.type === "fault" && display) {
    // A diagnostic: destroy the device as a lost adapter would, or report
    // one that never finishes a field.
    if (data.how === "behind") display.stall();
    else display.fault();
  }
}

// The display's canvas arrives ahead of the presentation port.
let offeredCanvas = null;
self.onmessage = ({ data }) => {
  chain = chain.then(async () => {
    if (data.type === "display-canvas") {
      if (presentationPort || offeredCanvas) throw new Error("Unexpected display canvas");
      offeredCanvas = data.canvas;
      return;
    }
    if (data.type === "presentation-port") {
      if (presentationPort || nextFrame !== 0 || !data.port) throw new Error("Unexpected presentation port");
      presentationPort = data.port;
      presentationPort.onmessage = fromPage;
      const canvas = offeredCanvas;
      offeredCanvas = null;
      if (canvas) void startDisplay(canvas);
      else if (data.canvasError) displayStatus("unavailable", data.canvasError);
      return;
    }
    // The same FIFO orders all preceding video writes before the snapshot.
    if (data.type === "discard") {
      discardStaged();
      return;
    }
    if (data.type === "state") {
      const checkBoundary = owner => {
        const boundary = owner.video_boundary();
        if (boundary.length !== data.boundary?.length || !boundary.every((b, i) => b === data.boundary[i])) {
          throw new Error("Invalid or incompatible Saturn state (video boundary)");
        }
      };
      try {
        let bytes, pixels, width, height;
        if (data.action === "capture") {
          checkBoundary(renderer);
          await adoptFrame();
          bytes = renderer.save_state();
          if (data.preview) {
            pixels = renderer.framebuffer();
            width = renderer.width();
            height = renderer.height();
          }
        } else if (data.action === "prepare") {
          discardStaged(); // Also recover from an undelivered discard.
          staged = VideoRenderer.prepare_state(data.bytes);
          checkBoundary(staged);
          pixels = staged.framebuffer();
          width = staged.width();
          height = staged.height();
        } else if (data.action === "swap") {
          if (!staged) throw new Error("No prepared renderer");
          await adoptFrame();
          if (display) renderer.capture_fields(false);
          // Keep the old owner until the console transaction commits.
          [renderer, staged] = [staged, renderer];
          if (display) {
            // The display starts over from the new owner's memory and frame.
            renderer.capture_fields(true);
            display.forget();
            developedSlot = -1;
          }
        } else {
          throw new Error("Unknown renderer state command");
        }
        if (data.action === "prepare" || (data.action === "capture" && data.preview)) {
          if (![320, 352, 640, 704].includes(width) || ![224, 240, 256, 448, 480, 512].includes(height) ||
              !(pixels instanceof Uint8Array) || pixels.byteLength !== width * height * 4) {
            throw new Error("Invalid state image");
          }
        }
        self.postMessage({ type: "state", bytes, pixels, width, height },
          [bytes?.buffer, pixels?.buffer].filter(Boolean));
      } catch (error) {
        discardStaged();
        self.postMessage({ type: "state", error: String(error?.message ?? error) });
      }
      return;
    }
    if (data.type === "chunk") {
      if (data.sequence !== nextChunk++ || !(data.bytes instanceof Uint8Array)) {
        throw new Error("Video chunk order changed");
      }
      receivedBytes += data.bytes.byteLength;
      const start = performance.now();
      renderer.replay(data.bytes);
      replayMs += performance.now() - start;
      return;
    }
    if (data.type !== "frame" || data.sequence !== nextFrame++) {
      throw new Error("Video frame order changed");
    }
    const frames = Number(renderer.frames());
    if (frames !== data.fields) throw new Error("Video field boundary changed");
    const width = renderer.width(), height = renderer.height();
    const direct = Boolean(presentationPort && data.presentation);
    if (direct && data.capture && (!data.presentation || data.presentation.fields !== frames)) {
      throw new Error("Missing presentation identity");
    }
    let pixels, slot, owed;
    // A playback field, a stepped one and a resting player's picture are
    // presented; an explicit capture and a field nobody sees are not.
    const presented = Boolean(data.capture && (data.presentation || data.observe));
    if (display) {
      const start = performance.now();
      // What the adapter owed before this frame's fields.
      owed = display.backlog();
      const developed = display.field(renderer, presented);
      replayMs += performance.now() - start;
      if (developed >= 0) developedSlot = developed;
      behind = owed > BEHIND_FIELDS ? behind + 1 : 0;
      if (display.failed()) loseDisplay();
      else if (behind >= BEHIND_LIMIT) loseDisplay("The graphics adapter fell behind the fields", false);
    }
    if (display?.composed(renderer) && data.capture) {
      // The software path reports a field it could not compose where it
      // reads the frame.
      const invalid = renderer.frame_error();
      if (invalid) throw new Error(invalid);
      // A playback field goes to the canvas from its slot. A stepped field
      // and a resting player's picture are observed: read back as the
      // pixels the software path sends. An explicit capture reads the
      // composed frame.
      if (direct && !data.observe && developedSlot >= 0) slot = developedSlot;
      else {
        try {
          pixels = await (presented && developedSlot >= 0 ? display.read_developed(developedSlot) : display.read());
        } catch (error) { loseDisplay(error); }
      }
    }
    if (data.capture && slot === undefined && !pixels) {
      // A playback field goes to the screen; an explicit capture reads the
      // renderer's own pixels. So does a display that has yet to compose a
      // field of this renderer, or that was just lost.
      pixels = data.presentation ? renderer.presentation() : renderer.framebuffer();
    }
    if (direct && data.capture) {
      presentationPort.postMessage({ ...data.presentation, type: "frame", width, height, pixels, slot, owed },
        pixels ? [pixels.buffer] : []);
    }
    self.postMessage({ type: "frame", sequence: data.sequence, frames, width, height, display: slot !== undefined,
      replayMs, chunks: nextChunk, bytes: receivedBytes, pixels: direct ? undefined : pixels }, pixels && !direct ? [pixels.buffer] : []);
    replayMs = 0;
    // A verified display takes over at a field boundary.
    if (verified && !display) {
      display = verified;
      verified = null;
      display.set_filter(filter.name, filter.width, filter.height);
      renderer.capture_fields(true);
      displayStatus("ready");
    }
  }).catch(reportError);
};
