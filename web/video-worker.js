// Optional original-Rust renderer. This Worker never owns guest firmware,
// CPU execution or authoritative device state; it consumes owned video data.
import init, { VideoRenderer } from "./pkg/saturn_rust.js";

let renderer, presentationPort, staged;
let replayMs = 0;
let nextChunk = 0;
let nextFrame = 0;
let receivedBytes = 0;
function discardStaged() {
  const unused = staged;
  staged = null;
  try { unused?.free(); } catch (error) { console.warn("Renderer cleanup failed", error); }
}

function reportError(error) {
  self.postMessage({ type: "error", message: String(error?.message ?? error) });
  self.close();
}

let chain = init().then(() => {
  renderer = new VideoRenderer();
  self.postMessage({ type: "ready" });
}).catch(reportError);

self.onmessage = ({ data }) => {
  chain = chain.then(() => {
    if (data.type === "presentation-port") {
      if (presentationPort || nextFrame !== 0 || !data.port) throw new Error("Unexpected presentation port");
      presentationPort = data.port;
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
          // Keep the old owner until the console transaction commits.
          [renderer, staged] = [staged, renderer];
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
    // A playback field goes to the screen; an explicit capture reads the
    // renderer's own pixels.
    const pixels = !data.capture ? undefined : data.presentation ? renderer.presentation() : renderer.framebuffer();
    const direct = Boolean(presentationPort && data.presentation);
    if (direct && data.capture) {
      if (!data.presentation || data.presentation.fields !== frames) throw new Error("Missing presentation identity");
      presentationPort.postMessage({ ...data.presentation, type: "frame", width, height, pixels }, [pixels.buffer]);
    }
    self.postMessage({ type: "frame", sequence: data.sequence, frames, width, height,
      replayMs, chunks: nextChunk, bytes: receivedBytes, pixels: direct ? undefined : pixels }, pixels && !direct ? [pixels.buffer] : []);
    replayMs = 0;
  }).catch(reportError);
};
