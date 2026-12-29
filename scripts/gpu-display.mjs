// SPDX-License-Identifier: MIT
// The display the renderer composes on a graphics adapter (src/gpu.rs,
// web/gpu-display.js) against the software renderer, with original guests.
// A browser without an adapter the renderer accepts runs the same session
// in software: the comparison then only shows that nothing else changed.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

// Firefox does not let a Worker transfer an element's OffscreenCanvas
// onward, and the refused message has by then detached the transferables
// listed before the canvas. The same refusal, of every canvas and with every
// port detached, for the Workers created by a script this is put in front of.
const refuseCanvas = `{
  const post = Worker.prototype.postMessage;
  Worker.prototype.postMessage = function (message, transfer) {
    const list = Array.isArray(transfer) ? transfer : transfer?.transfer ?? [];
    if (list.some(item => item instanceof OffscreenCanvas)) {
      for (const item of list) if (item instanceof MessagePort) structuredClone(item, { transfer: [item] });
      throw new DOMException("Cannot transfer this OffscreenCanvas", "NotSupportedError");
    }
    return post.call(this, message, transfer);
  };
}
`;

const ready = page => page.waitForFunction(() => {
  return !document.getElementById("controls").disabled && document.getElementById("main").getAttribute("aria-busy") !== "true";
});

// One deterministic session. Every stepped field and every picture a
// resting player shows is digested; fields in continuous playback are
// counted by how they reached the screen.
async function session(page, guests, { lose } = {}) {
  return page.evaluate(async ({ iso, modes, lose }) => {
    const { emulator: machine, gpuDisplay } = await import("./app.js");
    const { client } = machine;
    await machine.set_fast_mode(false);
    const digest = async bytes => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)))
      .map(byte => byte.toString(16).padStart(2, "0")).join("");
    const screen = document.getElementById("screen"), canvas = document.getElementById("gpu-screen");
    const context = screen.getContext("2d");
    const shown = () => digest(context.getImageData(0, 0, screen.width, screen.height).data);
    let frames = [], played = { display: 0, pixels: 0 };
    const present = client.onFrame;
    client.onFrame = frame => {
      present(frame);
      if (frame.type === "still") return;
      if (frame.slot !== undefined) {
        played.display++;
        played.owed = Math.max(played.owed ?? 0, frame.owed ?? Infinity);
        return;
      }
      played.pixels++;
      frames.push(Promise.all([frame.width, frame.height, digest(frame.pixels), shown()]));
    };
    // A command advances at most eight fields.
    const step = async count => { for (; count > 0; count -= 8) await client.advance(Math.min(count, 8)); };
    const selector = document.getElementById("display-filter");
    const select = value => { selector.value = value; selector.dispatchEvent(new Event("change")); };
    const take = async () => { const taken = await Promise.all(frames); frames = []; return taken; };
    const settled = () => !gpuDisplay.taken || ["ready", "unavailable", "lost"].includes(gpuDisplay.state);
    const result = { errors: [] };
    try {
      // The renderer verifies its adapter while the guest already runs.
      await machine.reset_disc(Uint8Array.from(iso));
      const began = performance.now();
      while (!settled() && performance.now() - began < 60000) await client.advance(1);
      if (!settled()) throw new Error("The display neither started nor gave up");
      result.display = { taken: Boolean(gpuDisplay.taken), state: gpuDisplay.state, reason: gpuDisplay.reason };
      result.pace = gpuDisplay.pace;
      // The display has composed nothing of this session yet: a capture
      // is still the software renderer's frame.
      result.firstCapture = [(await machine.framebuffer()).length, screen.width * screen.height * 4];
      const active = () => gpuDisplay.active;

      // Stepped fields of the lab disc, through a saved state and back.
      await machine.reset_disc(Uint8Array.from(iso));
      await step(24);
      await take();
      const saved = await machine.saveState("save");
      await step(6);
      const after = await take();
      const loaded = await machine.saveState("load", { id: saved.id });
      result.restored = [loaded.width, loaded.height, await digest(loaded.pixels)];
      // Before a field has run, the restored renderer's frame is the
      // picture: a capture reads it, and a state saved now holds it.
      const resaved = await machine.saveState("save");
      const reloaded = await machine.saveState("load", { id: resaved.id });
      result.resaved = [await digest(await machine.framebuffer()), reloaded.width, reloaded.height, await digest(reloaded.pixels)];
      await machine.saveState("delete", { id: resaved.id });
      await step(6);
      const again = await take();
      await machine.saveState("delete", { id: saved.id });
      result.lab = after;
      result.reloaded = again;

      // The three TV modes, the last one interlaced at double density.
      result.modes = [];
      for (const tvmd of [0x8000, 0x8081, 0x80d3]) {
        const bytes = new Uint8Array(524288);
        bytes.set(modes);
        bytes[0x100] = tvmd >> 8; bytes[0x101] = tvmd & 255;
        await machine.reset_bios(bytes);
        // After a reset too, and after fields that nobody saw.
        (result.afterReset ??= []).push(await digest(await machine.framebuffer()));
        for (let i = 0; i < 60 && await machine.read_long(0x0600e088) !== 0x600d; i++) await machine.run_steps(10000);
        if (await machine.read_long(0x0600e088) !== 0x600d) throw new Error(`TV mode guest did not finish for ${tvmd.toString(16)}`);
        result.afterReset.push(await digest(await machine.framebuffer()));
        await take();
        await step(6);
        result.modes.push(await take());
      }
      result.activeWhileStepping = active();

      // Continuous playback, then rest: the picture of the last field
      // must be on the page's own canvas, whoever composed it.
      const bytes = new Uint8Array(524288);
      bytes.set(modes);
      bytes[0x100] = 0x80; bytes[0x101] = 0x00;
      await machine.reset_bios(bytes);
      for (let i = 0; i < 60 && await machine.read_long(0x0600e088) !== 0x600d; i++) await machine.run_steps(10000);
      await step(2);
      await take();
      select("clean");
      played = { display: 0, pixels: 0 };
      const playing = async count => {
        const from = played.display + played.pixels;
        await client.play();
        for (let i = 0; i < 600 && played.display + played.pixels < from + count; i++) await new Promise(resolve => setTimeout(resolve, 10));
        const visible = !canvas.hidden;
        if (visible) {
          // The renderer's canvas covers the picture exactly; a television
          // filter draws at the screen's own pixels.
          const picture = screen.getBoundingClientRect(), drawn = canvas.getBoundingClientRect();
          // The clean picture is drawn dot for dot and scaled by the page.
          const [width, height] = selector.value === "clean" ? [screen.width, screen.height]
            : [picture.width * devicePixelRatio, picture.height * devicePixelRatio];
          const covers = ["x", "y", "width", "height"].every(side => picture[side] === drawn[side])
            && Math.abs(canvas.width - width) <= 1 && Math.abs(canvas.height - height) <= 1;
          if (!covers) (result.uncovered ??= []).push([picture.toJSON(), drawn.toJSON(), canvas.width, canvas.height, devicePixelRatio]);
        }
        await client.pause();
        return visible;
      };
      result.visibleWhilePlaying = await playing(20);
      result.played = { ...played };
      await take();
      result.hiddenAtRest = canvas.hidden;
      result.rest = [screen.width, screen.height, await shown(), await digest(await machine.framebuffer())];
      // The canvas the renderer drew still holds its last field. Sample
      // it at the centre of every dot of the picture.
      const compare = () => {
        const copy = new OffscreenCanvas(canvas.width, canvas.height).getContext("2d", { willReadFrequently: true });
        copy.drawImage(canvas, 0, 0);
        const drawn = copy.getImageData(0, 0, canvas.width, canvas.height).data;
        const picture = context.getImageData(0, 0, screen.width, screen.height).data;
        let different = 0;
        for (let y = 0; y < screen.height; y++) for (let x = 0; x < screen.width; x++) {
          const at = (Math.floor((y + 0.5) * canvas.height / screen.height) * canvas.width
            + Math.floor((x + 0.5) * canvas.width / screen.width)) * 4;
          for (let c = 0; c < 3; c++) if (drawn[at + c] !== picture[(y * screen.width + x) * 4 + c]) { different++; break; }
        }
        return { size: [canvas.width, canvas.height], dots: screen.width * screen.height, different };
      };
      if (active()) {
        result.canvas = compare();
        // A television filter is the renderer's too.
        select("composite");
        await playing(10);
        result.filtered = compare();
        select("clean");
      }
      if (lose && active()) {
        // The device goes away. The software renderer must take over.
        client.display({ type: "fault", how: lose });
        for (let i = 0; i < 200 && gpuDisplay.state !== "lost"; i++) await client.advance(1);
        result.lost = { state: gpuDisplay.state, reason: gpuDisplay.reason, hidden: canvas.hidden };
        // A lost device is replaced by a new one, verified like the first.
        // An adapter that fell behind is not tried again.
        const from = performance.now();
        if (lose === "device") {
          while (gpuDisplay.state !== "ready" && performance.now() - from < 20000) await client.advance(1);
        } else {
          // Well past the time a lost device takes to come back.
          while (performance.now() - from < 4000) await client.advance(1);
        }
        result.afterLoss = gpuDisplay.state;
      }
      // The same session again, past any loss.
      await machine.reset_disc(Uint8Array.from(iso));
      await step(24);
      await take();
      await step(6);
      result.end = await take();
      played = { display: 0, pixels: 0 };
      await playing(10);
      result.playedAtEnd = { ...played };
    } catch (error) { result.errors.push(String(error?.stack ?? error)); }
    client.onFrame = present;
    return result;
  }, { ...guests, lose });
}

export async function gpuDisplay(browser, url, rom) {
  const guests = { iso: [...await readFile("web/hardware-lab.iso")], modes: [...await rom("display-modes")] };
  const run = async (query, options, prepare) => {
    const context = await browser.newContext({ deviceScaleFactor: 2 });
    try {
      const page = await context.newPage(), errors = [];
      page.on("pageerror", error => errors.push(error.message));
      await prepare?.(context);
      await page.goto(url + query);
      await ready(page);
      const result = await session(page, guests, options);
      assert.deepEqual([...errors, ...result.errors], []);
      return result;
    } finally {
      await context.close();
    }
  };
  const software = await run("?video=software");
  const display = await run("", { lose: "device" });
  assert.deepEqual(software.display, { taken: false, state: undefined, reason: undefined });
  assert.equal(software.played.display + software.playedAtEnd.display, 0);
  assert(software.played.pixels >= 20 && !software.visibleWhilePlaying && software.hiddenAtRest);

  // What the software renderer shows, field for field.
  const pictures = result => ({ lab: result.lab, reloaded: result.reloaded, restored: result.restored,
    modes: result.modes, rest: result.rest, end: result.end, resaved: result.resaved, afterReset: result.afterReset });
  for (const result of [software, display]) {
    assert.equal(result.firstCapture[0], result.firstCapture[1], "A capture before the display's first field");
    assert.equal(result.lab.length, 6);
    assert.deepEqual(result.reloaded, result.lab, "A loaded state continues as the session it was saved from");
    assert.deepEqual(result.resaved.slice(1), result.restored, "A state saved right after a load holds the restored picture");
    assert.equal(result.resaved[0], result.restored[2], "A capture right after a load is the restored picture");
    assert.deepEqual(result.modes.map(mode => [mode.length, mode[0][0], mode[0][1]]), [[6, 320, 224], [6, 352, 224], [6, 704, 480]]);
    assert.deepEqual(result.end, result.lab, "A reset session repeats");
    for (const [, , pixels, canvas] of [...result.lab, ...result.modes.flat(), ...result.end]) {
      assert.equal(canvas, pixels, "A stepped field is on the page's canvas");
    }
    assert.equal(result.rest[2], result.rest[3], "A resting player shows its last field");
    assert(result.hiddenAtRest);
  }
  assert.deepEqual(pictures(display), pictures(software));

  // A browser that cannot pass the canvas on to the renderer plays in
  // software, with the page's canvas already taken.
  let refusals = 0;
  const refused = await run("", undefined, context => context.route("**/playback-worker.js", async route => {
    const response = await route.fetch();
    refusals++;
    await route.fulfill({ response, body: refuseCanvas + await response.text() });
  }));
  assert.equal(refusals, 1, "The Playback Worker ran with the refusal");
  assert.deepEqual([refused.display.taken, refused.display.state], [true, "unavailable"]);
  assert.match(refused.display.reason, /Cannot transfer this OffscreenCanvas/);
  assert.equal(refused.played.display + refused.playedAtEnd.display, 0);
  assert(refused.played.pixels >= 20 && !refused.visibleWhilePlaying && refused.hiddenAtRest);
  assert.deepEqual(pictures(refused), pictures(software));

  // Refused already between the page and the Playback Worker, the player
  // starts the same way.
  const context = await browser.newContext();
  try {
    const page = await context.newPage(), errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.addInitScript(refuseCanvas);
    await page.goto(url);
    await ready(page);
    assert.deepEqual(await page.evaluate(async () => {
      const { gpuDisplay } = await import("./app.js");
      return [gpuDisplay.taken, gpuDisplay.state, gpuDisplay.reason];
    }), [true, "unavailable", "Cannot transfer this OffscreenCanvas"]);
    assert.deepEqual(errors, []);
  } finally { await context.close(); }

  if (display.display.state === "ready") {
    assert(display.activeWhileStepping, "The adapter composed the stepped fields");
    assert(display.visibleWhilePlaying && display.played.display >= 20 && display.played.pixels === 0,
      `Playback is drawn by the renderer: ${JSON.stringify(display.played)}`);
    assert.deepEqual(display.uncovered, undefined, "The renderer's canvas covers the picture");
    assert(display.played.owed <= 4, `The adapter keeps up: ${display.played.owed} fields owed at most`);
    assert.equal(display.canvas.different, 0, `The renderer's canvas shows the picture: ${JSON.stringify(display.canvas)}`);
    assert(display.filtered.different > display.filtered.dots / 10, `A television filter changes the canvas: ${JSON.stringify(display.filtered)}`);
    assert.deepEqual([display.lost.state, display.lost.hidden], ["lost", true], JSON.stringify(display.lost));
    assert.equal(display.afterLoss, "ready", "A new device is verified after the loss");
    assert(display.playedAtEnd.display >= 10 && display.playedAtEnd.pixels === 0,
      `The new device draws playback: ${JSON.stringify(display.playedAtEnd)}`);
    // An adapter that cannot keep up ends the same way.
    const slow = await run("", { lose: "behind" });
    assert.deepEqual(pictures(slow), pictures(software));
    assert.deepEqual([slow.lost.state, slow.lost.hidden], ["lost", true], JSON.stringify(slow.lost));
    assert.match(slow.lost.reason, /fell behind/);
    assert.equal(slow.afterLoss, "lost");
    assert(slow.playedAtEnd.display === 0 && slow.playedAtEnd.pixels >= 10, "The software renderer plays from then on");
    console.log(`GPU display passed: stepped, saved, restored, interlaced, played and resting pictures equal the software renderer's; after a lost device (${display.lost.reason}) the software renderer continued until a new device was verified, and after an adapter that fell behind it continued for good. The adapter took ${display.pace.toFixed(2)} ms for a full probe picture.`);
  } else {
    assert.equal(display.display.state, "unavailable");
    assert(display.display.reason, "A display that did not start says why");
    assert.equal(display.played.display + display.playedAtEnd.display, 0);
    console.log(`GPU display unavailable in this browser (${display.display.reason}): verified that the software renderer plays unchanged.`);
  }
}
