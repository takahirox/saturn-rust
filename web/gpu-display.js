// SPDX-License-Identifier: MIT
// The page's side of the display the renderer draws itself. The video
// Worker owns the canvas through its OffscreenCanvas and composes each
// field on the graphics adapter; this side tells it which developed frame
// to show, the display filter and the canvas's size on the screen.
export class GpuDisplay {
  constructor(screen, canvas, selector) {
    this.screen = screen;
    this.canvas = canvas;
    this.selector = selector;
    this.send = () => {};
    this.active = false;
    // Frames asked for while the canvas was hidden, and their number
    // when it was hidden last.
    this.request = this.concealedAt = 0;
    selector.addEventListener("change", () => this.configure());
  }

  // The canvas for the renderer, once; null where the browser cannot give
  // one or the page was opened with `?video=software`.
  take() {
    if (this.taken || !navigator.gpu || !this.canvas.transferControlToOffscreen
        || new URLSearchParams(location.search).get("video") === "software") return null;
    this.taken = true;
    try { return this.canvas.transferControlToOffscreen(); }
    catch { return null; }
  }

  // From the renderer: "ready" once its adapter is verified, "shown" when
  // a requested frame is on the canvas, "lost" or "unavailable" otherwise.
  status({ state, reason, pace, backlog, request }) {
    this.state = state;
    if (pace !== undefined) this.pace = pace;
    if (backlog !== undefined) this.backlog = backlog;
    if (state === "ready") {
      this.active = true;
      if (!this.observer) {
        this.observer = new ResizeObserver(() => this.configure());
        this.observer.observe(this.screen);
        this.watchPixelRatio();
      }
      this.configure();
    } else if (state === "shown") {
      // Any frame asked for since the canvas was hidden last: an older
      // answer may arrive after the page showed a picture of its own in
      // between, and a newer request may be on its way when this arrives.
      if (this.wanted && request > this.concealedAt) this.canvas.hidden = false;
    } else {
      this.active = false;
      this.reason = reason;
      this.conceal();
    }
  }

  watchPixelRatio() {
    matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener("change", () => {
      this.watchPixelRatio();
      this.configure();
    }, { once: true });
  }

  // Physical pixels within a 4K budget, as the WebGL filter uses.
  configure() {
    if (!this.active) return;
    const { width, height } = this.screen.getBoundingClientRect();
    const ratio = width > 0 && height > 0
      ? Math.min(devicePixelRatio, 8192 / width, 8192 / height, Math.sqrt(3840 * 2160 / (width * height))) : 0;
    this.send({ type: "filter", name: this.selector.value,
      width: Math.max(0, Math.floor(width * ratio)), height: Math.max(0, Math.floor(height * ratio)) });
  }

  // Show the developed frame in `slot`. A hidden canvas appears once the
  // renderer confirms the frame is on it.
  present(slot) {
    this.wanted = true;
    if (slot < 0) return;
    if (this.canvas.hidden) this.request++;
    this.send({ type: "show", slot, confirm: this.canvas.hidden ? this.request : undefined });
  }

  // The page's own canvases show the picture instead.
  conceal() {
    this.wanted = false;
    this.canvas.hidden = true;
    this.concealedAt = this.request;
  }
}
