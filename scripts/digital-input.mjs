// Original MIT polling guest: production UI -> Wasm -> timed SMPC INTBACK.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { stickMask } from "../web/joystick.js";

// Independent active-low packet literals, not computed from the adapter table.
const bindings = [
  ["ArrowUp", 12, 1, [0xef, 0xff]], ["ArrowDown", 13, 2, [0xdf, 0xff]],
  ["ArrowLeft", 14, 4, [0xbf, 0xff]], ["ArrowRight", 15, 8, [0x7f, 0xff]],
  ["KeyZ", 0, 64, [0xfb, 0xff]], ["KeyX", 1, 16, [0xfe, 0xff]],
  ["KeyC", 2, 32, [0xfd, 0xff]], ["KeyA", 3, 1024, [0xff, 0xbf]],
  ["KeyS", 4, 512, [0xff, 0xdf]], ["KeyD", 5, 256, [0xff, 0xef]],
  ["KeyQ", 7, 2048, [0xff, 0x7f]], ["KeyW", 6, 4096, [0xff, 0xf7]],
  ["Enter", 9, 128, [0xf7, 0xff]],
];
const neutral = [0xff, 0xff];

export async function digitalInput(browser, url) {
  // Sweep both sides of every boundary, including atan2's wrap at Left.
  const clockwise = [8, 10, 2, 6, 4, 5, 1, 9];
  for (const [index, held] of clockwise.entries()) {
    for (const sign of [-1, 1]) {
      const move = degrees => {
        const angle = (index * 45 + sign * degrees) * Math.PI / 180;
        return stickMask(32 * Math.cos(angle), 32 * Math.sin(angle), held);
      };
      assert.equal(move(26), held);
      assert.equal(move(30), clockwise[(index + sign + 8) % 8]);
    }
  }

  const rom = Buffer.alloc(524288);
  for (const line of (await readFile("tests/fixtures/digital-input.hex", "utf8")).split(/\r?\n/)) {
    if (!line || line.startsWith("#")) continue;
    const [at, ...words] = line.trim().split(/\s+/).map(w => parseInt(w, 16));
    words.forEach((w, i) => rom.writeUInt16BE(w, at+i*2));
  }
  const context = await browser.newContext();
  try {
    // Explicit guest stepping keeps input observations independent of RAF timing.
    await context.addInitScript(() => { window.requestAnimationFrame = () => 1; });
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.goto(url);
    const ready = () => page.waitForFunction(() => !document.getElementById("play").disabled, undefined, {polling:10});
    await page.waitForFunction(() => !document.getElementById("controls").disabled, undefined, {polling:10});
    // Reuse the original licensed ISO container; only its executable is replaced.
    const iso = Buffer.from(await readFile("web/star-collector.iso"));
    const payload = rom.subarray(0x200, 0x300);
    payload.copy(iso, 21*2048);
    iso.writeUInt32BE(payload.length, 0xf4);
    iso.writeUInt32LE(payload.length, 20*2048+68+10);
    iso.writeUInt32BE(payload.length, 20*2048+68+14);
    await page.locator("#disc").setInputFiles({name:"original-digital-input.iso", mimeType:"application/octet-stream", buffer:iso});
    await ready();
    const selectBoot = async mode => {
      if (mode === "bios") {
        await page.locator("#bios").setInputFiles({name:"original-digital-input.bin", mimeType:"application/octet-stream", buffer:rom});
      } else await page.locator("#bios-clear").evaluate(button => button.click());
      await ready();
      assert.equal(await page.locator("#boot-method").textContent(),
        mode === "bios" ? "Auto · User-provided BIOS" : "Auto · BIOS-less HLE");
    };
    await page.evaluate(async () => {
      const {emulator} = await import("./app.js");
      window.inputMasks = [0, 0];
      for (const [port, method] of ["set_buttons", "set_port2_buttons"].entries()) {
        const original = emulator[method].bind(emulator);
        emulator[method] = mask => { window.inputMasks[port] = mask; original(mask); };
      }
      window.inputPads = Array.from({length:2}, (_, index) => ({index, connected:true, mapping:"standard", axes:[],
        buttons:Array.from({length:16}, () => ({pressed:false, value:0}))}));
      Object.defineProperty(navigator, "getGamepads", {configurable:true, value:() => window.inputPads});
    });
    const focus = () => page.locator("#screen").focus();
    const key = (code, down = true, extra = {}) => page.evaluate(({code, down, extra}) => {
      const event = new KeyboardEvent(down ? "keydown" : "keyup", {code, key:code, bubbles:true, cancelable:true, ...extra});
      document.activeElement.dispatchEvent(event);
      return event.defaultPrevented;
    }, {code, down, extra});
    const gamepads = (pressed = [[], []]) => page.evaluate(async pressed => {
      window.inputPads.forEach((pad, port) => pad.buttons.forEach((button, i) => {
        button.pressed = pressed[port].includes(i); button.value = button.pressed ? 1 : 0;
      }));
      (await import("./app.js")).pollGamepads();
    }, pressed);
    const sample = async (masks, packets, label) => {
      const result = await guestReport(page);
      assert(result.fresh, `${label}: guest must complete fresh INTBACK reports`);
      assert.deepEqual(result.masks, masks, `${label}: frontend masks`);
      const expected = packets.flatMap(packet => [0xf1, packet.length === 2 ? 2 : 0x16, ...packet]);
      assert.deepEqual(result.packet, [...expected, ...Array(16-expected.length).fill(255)], `${label}: guest packet`);
    };
    // Identical position-independent code must work under external BIOS and HLE.
    for (const mode of ["bios", "disc"]) {
      await selectBoot(mode);
      await page.locator("#play").click();
      await ready();
      assert(await page.locator("#screen").evaluate(node => node === document.activeElement), "Play focuses the display");
      await sample([0, 0], [neutral, neutral], `${mode} initial`);
      for (const [code, index, mask, packet] of bindings) {
        const physical = code.startsWith("Key") ? code.slice(3).toLowerCase() : code;
        await page.keyboard.down(physical);
        await sample([mask, 0], [packet, neutral], `${mode} ${code}`);
        await page.keyboard.up(physical);
        await sample([0, 0], [neutral, neutral], `${code} release`);
        for (const port of [0, 1]) {
          const pressed = [[], []]; pressed[port] = [index];
          await gamepads(pressed);
          await sample(port ? [0, mask] : [mask, 0], port ? [neutral, packet] : [packet, neutral], `${mode} gamepad ${port} button ${index}`);
          await gamepads();
          await sample([0, 0], [neutral, neutral], "gamepad release");
        }
      }
      // Real Standard Gamepads normally have axes, selecting the ID16 path.
      // Verify every button there too, including keyboard shoulders translated
      // into full-travel triggers while retaining the ordinary trigger hysteresis.
      const pad3d = (packet = neutral, right = 0, left = 0) => [...packet, 128, 128, right, left];
      await page.evaluate(() => {
        window.inputPads[0].axes = [-1, 0];
        window.inputPads[1].axes = [0, 1];
      });
      await page.keyboard.down("z");
      await gamepads([[1], [2]]);
      const tilted = [[0xfe, 255, 0, 128, 0, 0], [0xfd, 255, 128, 255, 0, 0]];
      await sample([64 | 16, 32], [[0xfa, ...tilted[0].slice(1)], tilted[1]], "Keyboard and both tilted pads");
      await page.keyboard.press("Tab");
      await page.keyboard.up("z");
      await gamepads([[1], [2]]);
      await sample([0, 0], [pad3d(), pad3d()], "Tab releases input and prevents gamepad polling");
      await page.keyboard.press("Shift+Tab");
      await gamepads([[1], [2]]);
      await sample([16, 32], tilted, "Returning focus reacquires both pads without the released key");
      await page.evaluate(() => window.inputPads.forEach(pad => { pad.axes = [0, 0]; }));
      await gamepads();
      await sample([0, 0], [pad3d(), pad3d()], "Both pads centered and released");
      for (const [code, index, mask, packet] of bindings) {
        await key(code);
        await sample([mask, 0], [pad3d(packet, code === "KeyQ" ? 255 : 0, code === "KeyW" ? 255 : 0), pad3d()], `${mode} 3D keyboard ${code}`);
        await key(code, false);
        await sample([0, 0], [pad3d(), pad3d()], "3D keyboard release");
        for (const port of [0, 1]) {
          const pressed = [[], []]; pressed[port] = [index];
          await gamepads(pressed);
          const reports = [pad3d(), pad3d()];
          reports[port] = pad3d(packet, index === 7 ? 255 : 0, index === 6 ? 255 : 0);
          await sample(port ? [0, mask] : [mask, 0], reports, `${mode} 3D gamepad ${port} button ${index}`);
          await gamepads();
          await sample([0, 0], [pad3d(), pad3d()], "3D gamepad release");
        }
      }
      // Hysteresis is guest-visible, independently of the adapter's >0.5 bit.
      for (const [level, mask, packet] of [[140,2048,neutral], [146,2048,[255,0x7f]], [100,0,[255,0x7f]], [85,0,neutral]]) {
        await page.evaluate(async level => {
          window.inputPads[0].buttons[7] = {pressed:false, value:level/255};
          (await import("./app.js")).pollGamepads();
        }, level);
        await sample([mask, 0], [pad3d(packet, level), pad3d()], `physical trigger level ${level}`);
      }
      // Keyboard travel must not activate the physical trigger's hysteresis
      // latch, nor clear one already active in the 86..145 hold band. Also move
      // physical travel across each threshold while the keyboard is held.
      for (const [code, index, mask, packet] of [
        ["KeyQ", 7, 2048, [255,0x7f]], ["KeyW", 6, 4096, [255,0xf7]],
      ]) {
        const travel = async level => page.evaluate(async ({index, level}) => {
          window.inputPads[0].buttons[index] = {pressed:false, value:level/255};
          (await import("./app.js")).pollGamepads();
        }, {index, level});
        const report = (digital, level) => pad3d(digital, index === 7 ? level : 0, index === 6 ? level : 0);
        for (const [label, initial, heldLevels, active] of [
          ["inactive", 100, [145, 100], false],
          ["active", 146, [100], true],
          ["activates while held", 100, [146, 100], true],
          ["releases while held", 146, [85, 100], false],
        ]) {
          await gamepads();
          await travel(initial);
          await travel(100);
          await key(code);
          await sample([mask, 0], [report(packet, 255), pad3d()], `${mode} ${code} ${label} held`);
          for (const level of heldLevels) await travel(level);
          await key(code, false);
          await sample([0, 0], [report(active ? packet : neutral, 100), pad3d()], `${mode} ${code} ${label} released`);
          await travel(85);
          await sample([0, 0], [report(neutral, 85), pad3d()], `${code} physical release threshold`);
        }
      }
      await gamepads();
      await key("KeyQ"); await key("KeyW");
      await sample([2048|4096, 0], [pad3d([255,0x77],255,255), pad3d()], "3D keyboard shoulders before blur");
      await page.evaluate(() => window.dispatchEvent(new Event("blur")));
      await sample([0, 0], [pad3d(), pad3d()], "3D blur clears physical and keyboard triggers");
      await key("KeyQ", false); await key("KeyW", false);
      await gamepads();
      await key("KeyQ"); await key("KeyP");
      await gamepads([[0], [6]]);
      await sample([2048|64, 32|4096], [pad3d([0xfb,0x7f],255), pad3d([0xfd,0xf7],0,255)], "3D keyboard/gamepad union on both ports");
      await key("KeyQ", false); await key("KeyP", false);
      await sample([64, 4096], [pad3d([0xfb,255]), pad3d([255,0xf7],0,255)], "3D keyboard release retains physical input");
      await gamepads();
      await page.evaluate(() => window.inputPads.forEach(pad => { pad.axes = []; }));
      await gamepads();
      // Every keyboard bit can be held together; P2's bindings are disjoint.
      for (const [code] of bindings) await key(code);
      for (const code of ["KeyI", "KeyK", "KeyJ", "KeyL", "KeyU", "KeyO", "KeyP", "ShiftRight"]) await key(code);
      await sample([0x1fff, 0xff], [[0, 7], [0, 255]], "simultaneous keyboards");
      for (const [code] of bindings) await key(code, false);
      await sample([0, 0xff], [neutral, [0, 255]], "P1 release leaves P2");
      const p2 = [["KeyI",1,[0xef,255]], ["KeyK",2,[0xdf,255]], ["KeyJ",4,[0xbf,255]], ["KeyL",8,[0x7f,255]],
        ["KeyU",64,[0xfb,255]], ["KeyO",16,[0xfe,255]], ["KeyP",32,[0xfd,255]], ["ShiftRight",128,[0xf7,255]]];
      for (const [code] of p2) await key(code, false);
      await sample([0, 0], [neutral, neutral], "both keyboards released");
      for (const [code, mask, packet] of p2) {
        await key(code);
        await sample([0, mask], [neutral, packet], `P2 ${code}`);
        await key(code, false);
        await sample([0, 0], [neutral, neutral], `P2 ${code} release`);
      }
      // Changed characters/layout/case still use the physical code. Left Shift
      // never controls P2; shortcut modifiers do not acquire emulated buttons.
      await page.keyboard.down("Shift");
      await page.keyboard.down("z");
      await key("KeyZ", true, {key:"Y", repeat:true});
      await sample([64, 0], [[0xfb,255], neutral], "Shift and repeat");
      await key("KeyZ", false, {key:"y", ctrlKey:true});
      await page.keyboard.up("z"); await page.keyboard.up("Shift");
      for (const modifier of ["ctrlKey", "altKey", "metaKey"]) assert.equal(await key("KeyZ", true, {[modifier]:true}), false);
      await sample([0, 0], [neutral, neutral], "modifier keyup and shortcuts");
      await key("KeyX", true, {key:"Ж"});
      await key("KeyZ", true, {key:"Z"});
      await gamepads([[0,3], [7,15]]);
      await sample([64|16|1024, 2048|8], [[0xfa,0xbf], [0x7f,0x7f]], "keyboard/gamepad union");
      await key("KeyZ", false);
      await sample([64|16|1024, 2048|8], [[0xfa,0xbf], [0x7f,0x7f]], "shared A stays held by gamepad");
      await gamepads();
      await sample([16, 0], [[0xfe,255], neutral], "keyboard survives gamepad release");
      await key("KeyX", false);
      // Sparse/disconnected API entries must release only their own port.
      await gamepads([[4], [5]]);
      await page.evaluate(async () => {
        window.inputPads[0].connected = false;
        (await import("./app.js")).pollGamepads();
      });
      await sample([0, 256], [neutral, [255,0xef]], "disconnect preserves P2");
      await page.evaluate(async () => {
        window.disconnectedPad = window.inputPads[0]; window.inputPads[0] = null;
        (await import("./app.js")).pollGamepads();
        window.inputPads[0] = window.disconnectedPad; window.inputPads[0].connected = true;
        window.inputPads[0].buttons.forEach(b => { b.pressed=false; b.value=0; });
        (await import("./app.js")).pollGamepads();
      });
      await sample([0, 256], [neutral, [255,0xef]], "neutral reconnect");
      await gamepads();
      // Release paths run with both keyboard and gamepad state asserted. No
      // adapter repoll is made before observing the actual released guest state.
      for (const action of ["canvas-blur", "window-blur", "hidden", "pause", "settings", "view", "restart", "boot-change"]) {
        await focus(); await key("KeyW"); await key("ShiftRight");
        await gamepads([[0], [1]]);
        await sample([4096|64, 128|16], [[0xfb,0xf7], [0xf6,255]], `${action} held`);
        await page.evaluate(async action => {
          const $ = id => document.getElementById(id);
          const idle = async () => {
            // Let toggle events run, then await the actual Worker control.
            await new Promise(resolve => setTimeout(resolve, 0));
            const deadline = performance.now() + 30000;
            while ($("main").getAttribute("aria-busy") === "true") {
              if (performance.now() > deadline) throw new Error("UI action did not settle");
              await new Promise(resolve => setTimeout(resolve, 1));
            }
          };
          // The disc picker is disabled when a running BIOS has its cover closed.
          if (action === "canvas-blur") $("bios-choose").focus();
          if (action === "window-blur") window.dispatchEvent(new Event("blur"));
          if (action === "hidden") {
            Object.defineProperty(document,"hidden",{configurable:true,value:true});
            document.dispatchEvent(new Event("visibilitychange"));
            delete document.hidden;
          }
          if (action === "pause") {
            if ($("play").textContent === "Resume") { $("play").click(); await idle(); }
            $("play").click();
          }
          if (action === "settings") $("settings").open = true;
          if (action === "view") $("view-debug").click();
          if (action === "restart") $("restart").click();
          await idle();
        }, action);
        if (action === "boot-change") await selectBoot(mode === "bios" ? "disc" : "bios");
        if (action === "settings") await page.waitForFunction(() => document.getElementById("play").textContent === "Resume", undefined, {polling:10});
        // A held key's autorepeat after returning focus cannot reacquire it.
        await focus(); await key("KeyW", true, {repeat:true});
        await sample([0, 0], [neutral, neutral], `${action} released`);
        await key("KeyW", false); await key("ShiftRight", false);
        await gamepads();
        await page.evaluate(() => { document.getElementById("settings").open=false; document.getElementById("view-play").click(); });
      }
      await selectBoot(mode);
      // Input outside the display remains available to normal UI controls.
      await page.locator("#disc-choose").focus();
      assert.equal(await key("KeyZ"), false);
      await sample([0, 0], [neutral, neutral], "unfocused keyboard");
    }
    assert.deepEqual(errors, []);
  } finally { await context.close(); }
  await touchInput(browser, url, rom);
}

async function guestReport(page) {
  return page.evaluate(async () => {
    const {emulator:m} = await import("./app.js");
    const before = (await m.read_long(0x06008044));
    // Two completed reports ensure a command in flight at keyup is retired.
    for (let i=0; i<100 && (await m.read_long(0x06008044))<before+2; i++) (await m.run_steps(1000));
    const packet = (await Promise.all(Array.from({length:4}, async (_, i) => (await m.read_long(0x06008020+i*4)))))
      .flatMap(w => [w>>>24, (w>>>16)&255, (w>>>8)&255, w&255]);
    return {masks:window.inputMasks, packet, fresh:(await m.read_long(0x06008044))>=before+2};
  });
}

async function touchInput(browser, url, rom) {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, deviceScaleFactor: 3 });
  try {
    await context.addInitScript(() => { window.requestAnimationFrame = () => 1; });
    const page = await context.newPage(), errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.goto(url);
    const cdp = await context.newCDPSession(page);
    const wait = predicate => page.waitForFunction(predicate, undefined, { polling: 10 });
    const firmware = { name: "original-digital-input.bin", mimeType: "application/octet-stream", buffer: rom };
    const replacement = Buffer.from(rom);
    replacement[replacement.length - 1] = 1; // Change the firmware identity without changing the polling guest.
    const ready = () => wait(() => !document.getElementById("play").disabled);
    const playing = () => wait(() => {
      const play = document.getElementById("play");
      return play.textContent === "Pause" && !play.disabled;
    });
    const touchAvailability = async enabled => {
      const a = page.getByRole("button", { name: "A", exact: true });
      assert.equal(await a.isEnabled(), enabled);
      assert.equal(await page.locator("#touch-controls button:disabled").count(), enabled ? 0 : 13);
      const opacity = await a.evaluate(node => Number(getComputedStyle(node).opacity));
      assert.equal(opacity < 1, !enabled, "Unavailable touch controls are dimmed");
    };
    await wait(() => !document.getElementById("controls").disabled);
    await touchAvailability(false);
    await page.locator("#bios").setInputFiles(firmware);
    await ready();
    await touchAvailability(false);
    const play = page.locator("#play");
    await play.tap();
    await playing();
    await touchAvailability(true);
    await page.evaluate(() => {
      window.pad = { connected: true, mapping: "standard", axes: [], buttons: Array.from({length: 16}, () => ({ pressed: false, value: 0 })) };
      Object.defineProperty(navigator, "getGamepads", { value: () => [window.pad] });
    });
    const pad = async (pressed, analog = false) => page.evaluate(async ({ pressed, analog }) => {
      window.pad.axes = analog ? [0, 0] : [];
      for (const [i, button] of window.pad.buttons.entries()) {
        button.pressed = pressed.includes(i);
        button.value = Number(button.pressed);
      }
      (await import("./app.js")).pollGamepads();
    }, { pressed, analog });
    const packet = async (expected = neutral, analog = false, label = "") => {
      const actual = await guestReport(page);
      assert(actual.fresh, `Touch INTBACK reports must advance: ${label}`);
      const p1 = [0xf1, analog ? 0x16 : 2, ...expected];
      const p2 = [0xf1, 2, ...neutral];
      assert.deepEqual(actual.packet, [...p1, ...p2, ...Array(16 - p1.length - p2.length).fill(255)], label);
    };
    const point = async (selector, id = 1, u = .5, v = .5) => {
      const box = await page.locator(selector).boundingBox();
      return { id, x: box.x + box.width * u, y: box.y + box.height * v };
    };
    const button = (mask, id = 1) => point(`[data-mask="${mask}"]`, id);
    const dispatch = (type, touchPoints = []) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints });
    // Playwright cannot resize the native window while the element is
    // fullscreen. Apply mobile metrics without changing the native window.
    const rotate = (width, height, screenOrientation = width > height
      ? { type: "landscapePrimary", angle: 90 } : { type: "portraitPrimary", angle: 0 }) => cdp.send("Emulation.setDeviceMetricsOverride", {
      width, height, deviceScaleFactor: 3, mobile: true, screenWidth: width, screenHeight: height,
      screenOrientation,
    });
    const down = (...points) => dispatch("touchStart", points);
    const up = (...points) => dispatch("touchEnd", points);
    const move = (...points) => dispatch("touchMove", points);
    // Empty space beside the shoulders, above each cluster.
    const besideR = (id = 1) => point(".face-buttons", id, .2, -.2);
    const besideL = (id = 1) => point("#dpad", id, .8, -.15);
    const more = page.locator("#more");
    const style = page.locator("#direction");
    const slide = page.locator("#slide-input");
    const showOptions = () => more.evaluate(node => node.click());
    const closeOptions = async () => {
      await page.locator("#player-options").evaluate(menu => menu.close());
      await wait(() => document.activeElement.id === "screen");
    };
    await page.evaluate(() => scrollTo(0, 0));
    assert.equal(await page.locator("#dpad").getAttribute("data-style"), "fixed");
    assert(await slide.isChecked());
    for (const [width, height, uncanceledStart] of [[568, 320, false], [480, 240, true]]) {
      await rotate(width, height);
      await page.locator("#screen").focus();
      await page.keyboard.down("z");
      await packet([0xfb, 0xff], false, "Keyboard A before gap tap");
      const a = await button(64), b = await button(16);
      await page.evaluate(uncanceledStart => {
        window.gapTap = { prevented: false, clicked: false };
        document.addEventListener("pointerdown", event => { window.gapTap.prevented = event.defaultPrevented; }, { once: true });
        document.addEventListener("click", () => { window.gapTap.clicked = true; }, { capture: true, once: true });
        // Exercise an uncanceled touchstart even when Chromium allows cancellation.
        if (uncanceledStart) document.addEventListener("touchstart", event => event.stopPropagation(),
          { capture: true, passive: true, once: true });
      }, uncanceledStart);
      await down({ id: 1, x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 });
      assert.equal(await page.locator(".face-buttons .pressed").count(), 0);
      await up();
      await packet([0xfb, 0xff], false, "Gap tap preserves keyboard A");
      assert.equal(await page.evaluate(() => document.activeElement.id), "screen");
      assert.deepEqual(await page.evaluate(() => window.gapTap), { prevented: true, clicked: false });
      await page.keyboard.up("z");
      await packet();
    }
    // At 480x240 Chromium can snap a wide contact on the edge of the
    // controller to More or Mute. Neither a tap nor a slide may click it.
    for (const [selector, u, mask] of [[".touch-left", .76, 8], [".touch-right", .2, 64]]) {
      const edge = { ...await point(selector, 1, u, .005), radiusX: 30, radiusY: 30 };
      await page.evaluate(() => { window.gapTap.clicked = false; });
      await down(edge);
      await packet(neutral, false, "Wide tap beside the toolbar");
      await up();
      assert.equal(await page.evaluate(() => window.gapTap.clicked), false);
      await down(edge);
      await move(mask === 8 ? await point("#dpad", 1, .8) : await button(mask));
      await packet(bindings.find(binding => binding[2] === mask)[3], false, "Physical start owns the slide");
      await up();
      await packet();
      assert.equal(await page.evaluate(() => window.gapTap.clicked), false);
    }
    await rotate(390, 844);
    await page.evaluate(() => scrollTo(0, 0));
    const a = await button(64), b = await button(16), c = await button(32);
    const gap = { id: 1, x: (b.x + c.x) / 2, y: (b.y + c.y) / 2 };
    const checkFace = async (mask, label) => {
      const pressed = await page.locator(".face-buttons .pressed").evaluateAll(nodes => nodes.map(node => Number(node.dataset.mask)));
      assert.deepEqual(pressed, mask ? [mask] : [], label);
      await packet(mask ? bindings.find(binding => binding[2] === mask)[3] : neutral, false, label);
    };
    const margin = await point(".face-buttons", 1, -.12);
    const above = await point(".touch-right", 1, .3, 0);
    await down({ ...above, y: above.y - 4, radiusX: 24, radiusY: 24 });
    await move(a);
    await checkFace(0, "Blank space between the picture and controller is outside the landing area");
    await up();
    for (const blank of [gap, margin, await besideR()]) {
      await down({ ...blank, radiusX: 24, radiusY: 24 });
      await checkFace(0, "A wide contact in empty space stays neutral");
      for (const target of [a, a, b]) {
        await move(target);
        await checkFace(target === a ? 64 : 16, "Press without lifting");
        await move(blank);
        await checkFace(0, "Release back in empty space");
      }
      await move(c);
      await checkFace(32, "Re-enter C");
      await up();
      await checkFace(0, "Lift after a neutral start");
    }
    // Exercise the full-window fallback. It also keeps utility drags from
    // scrolling the page away from the measured controller coordinates.
    await page.evaluate(() => {
      Object.defineProperty(document, "fullscreenEnabled", { configurable: true, value: false });
    });
    await page.locator("#fullscreen").click();
    await wait(() => document.getElementById("player-shell").classList.contains("full-window"));
    await down(await besideR());
    await move(a);
    await checkFace(64, "Full-window face slide");
    await up();
    for (const selector of ["#screen", "#more", "#mute", "#volume", "#exit-fullscreen"]) {
      await down(await point(selector));
      await move(a);
      await packet(neutral, false, selector + " cannot transfer to A");
      await move(await point("#dpad", 1, .8));
      await packet(neutral, false, selector + " cannot transfer to the controller");
      await up();
    }
    assert(await page.locator("#player-options").isHidden());
    await page.locator("#exit-fullscreen").click();
    await page.evaluate(() => delete document.fullscreenEnabled);
    for (const mask of [128, 2048, 4096]) {
      await down(await button(mask));
      for (const target of [a, await point("#dpad", 1, .8)]) {
        await move(target);
        await packet(bindings.find(binding => binding[2] === mask)[3], false, "Start and shoulders keep ownership");
      }
      await up();
    }
    await down(a);
    await checkFace(64, "Press A");
    await checkFace(64, "Hold A");
    for (const mask of [1024, 512, 256, 32, 16, 64]) {
      await move(await button(mask));
      await checkFace(mask, "Slide to " + mask);
    }
    for (const outside of [gap, { ...a, x: a.x + 18, y: a.y + 18 }, await button(128),
      await button(4096), await point("#dpad"), await point("#play"), await point("#more")]) {
      await move(outside);
      await checkFace(0, "Off the circles");
      await move({ ...a, x: a.x + 20 });
      await checkFace(64, "Re-enter just inside A");
    }
    await move(await point("#more"));
    await up();
    await checkFace(0, "Lift over More");
    assert(await page.locator("#player-options").isHidden());

    const right = await point("#dpad", 5, .8), r = await button(4096, 6);
    const second = await button(16, 2);
    await down(a, second, await button(32, 3), await button(1024, 4), right, r);
    await packet([0x78, 0xb7], false, "Right + R + A/B/C/X");
    await move(b);
    await packet([0x7c, 0xb7], false, "Two fingers on B");
    await up(second);
    await packet([0x7c, 0xb7], false, "Slide still owns B");
    await move(gap);
    await packet([0x7d, 0xb7], false, "Slide releases only B");
    await dispatch("touchCancel");
    await packet();

    await down(a);
    await move(c);
    await slide.evaluate(node => node.click());
    await checkFace(0, "Disabling slide clears the gesture");
    await move(b);
    await checkFace(0, "Setting changes require a new press");
    await up();
    for (const blank of [gap, margin]) {
      await down(blank);
      await move(a);
      await checkFace(0, "Disabled slide ignores neutral starts");
      await up();
    }
    await down(a);
    for (const point of [gap, b]) {
      await move(point);
      await checkFace(64, "Disabled slide holds A");
    }
    await up();
    await checkFace(0, "Disabled slide releases A");
    await showOptions();
    await style.selectOption("dpad");
    await closeOptions();
    const center = await point("#dpad"), outside = await besideL();
    for (const start of [outside, center]) {
      await down(start);
      await packet(neutral, false, "D-pad neutral start with Slide input off");
      await move(await button(1));
      await packet([0xef, 0xff], false, "Enter Up");
      await move(await point("#dpad", 1, .83, .83));
      await packet([0x5f, 0xff], false, "Slide to Down+Right");
      await move(center);
      await packet(neutral, false, "D-pad center");
      await move(a);
      await packet(neutral, false, "D-pad cannot transfer to A");
      await move(await button(4));
      await packet([0xbf, 0xff], false, "Re-enter Left");
      await up();
    }
    await showOptions();
    await slide.check();
    await closeOptions();
    for (const [, , mask, expected] of bindings) {
      await down(await button(mask));
      await packet(expected, false, `Touch button ${mask}`);
      await up();
      await packet(neutral, false, `Release button ${mask}`);
    }
    const upperLeft = await point("#dpad", 1, .16, .16);
    const lowerRight = await point("#dpad", 1, .83, .83);
    const face = await button(64, 2), shoulder = await button(2048, 3);
    await down(upperLeft, face, shoulder);
    await packet([0xab, 0x7f], false, "Up+Left, A and L");
    await move(lowerRight, face, shoulder);
    await packet([0x5b, 0x7f], false, "Slide to Down+Right");
    await up(face);
    await packet([0x5f, 0x7f], false, "Release A independently");
    await up(shoulder);
    await packet([0x5f, 0xff], false, "Release L independently");
    await move({ ...lowerRight, y: lowerRight.y - 220 });
    await packet(neutral, false, "Slide outside captured D-pad");
    await move(upperLeft);
    await packet([0xaf, 0xff], false, "Slide back inside captured D-pad");
    await dispatch("touchCancel");
    await packet();

    await down(face);
    await page.keyboard.down("z");
    await pad([0, 1]);
    assert(await page.locator("#screen").evaluate(node =>
      node === document.activeElement && getComputedStyle(node).outlineStyle === "none"), "Touch retains display focus without an outline");
    await up();
    await packet([0xfa, 0xff], false, "Touch release retains physical A and B");
    await down(face);
    await move({ ...gap, id: face.id });
    await packet([0xfa, 0xff], false, "Sliding off A retains keyboard and gamepad input");
    await move(face);
    await page.keyboard.up("z");
    await pad([]);
    await packet([0xfb, 0xff], false, "Physical release retains touch A after sliding back");
    await pad([1], true);
    await down(shoulder);
    await packet([0xfa, 0x7f, 128, 128, 255, 0], true, "3D pad B plus touch A and full L travel");
    await up(shoulder);
    await packet([0xfa, 0xff, 128, 128, 0, 0], true, "3D overlay releases touch trigger");
    await up();
    await pad([]);

    await page.evaluate(() => {
      document.querySelector(".face-buttons").addEventListener("gotpointercapture", event => {
        window.capturedPointer = event.pointerId;
      }, { once: true });
    });
    await down(await besideR(face.id));
    await move({ ...face, x: face.x + 8 });
    await wait(() => window.capturedPointer !== undefined);
    await packet([0xfb, 0xff], false, "Face group captures a neutral start");
    await page.locator(".face-buttons").evaluate(node => node.releasePointerCapture(window.capturedPointer));
    await move({ ...face, x: face.x + 16 });
    await wait(() => !document.querySelector('[data-mask="64"]').classList.contains("pressed"));
    await packet(neutral, false, "Lost capture releases face button");
    await up();

    for (const mode of ["fixed", "floating"]) {
      await down(face);
      await showOptions();
      await packet(neutral, false, "More releases held controls");
      await up();
      assert(await style.isVisible(), "Lifting A over the menu must not activate Reset");
      await style.selectOption(mode);
      await closeOptions();
      await down(outside, await besideR(face.id));
      await packet(neutral, false, mode + " simultaneous neutral starts");
      const intruder = await point("#dpad", 4, .2);
      await down(intruder);
      await move({ ...intruder, x: intruder.x + 60 }, face);
      await packet([0xfb, 0xff], false, mode + " first thumb owns the stick");
      await up(intruder);
      if (mode === "fixed") {
        await move({ ...outside, x: outside.x - 22 });
        await packet([0xfb, 0xff], false, "Fixed stick waits outside pad");
        await move(await point("#dpad", 1, .8));
        await packet([0x7b, 0xff], false, "Fixed stick enters Right while holding A");
        await move({ ...outside, x: center.x });
        await packet([0xeb, 0xff], false, "Engaged stick keeps steering beyond pad");
        await move(center);
        await packet([0xfb, 0xff], false, "Fixed center releases direction alone");
      }
      await dispatch("touchCancel");
      await packet();
      if (mode === "floating") {
        await down(intruder);
        await packet(neutral, false, "New floating origin on the pad after cancellation");
        await move({ ...intruder, x: intruder.x + 36 });
        await packet([0x7f, 0xff], false, "Direct floating start uses its own origin");
        await up();
      }
      const origin = mode === "fixed" ? center : outside;
      const offset = (x, y) => ({ id: 1, x: origin.x + x, y: origin.y + y });
      await down(origin);
      await packet(neutral, false, mode + " neutral");
      for (const [x, y, byte] of [
        [10, 0, 0xff], [36, 0, 0x7f], [36, 16, 0x7f], [36, 36, 0x5f],
        [36, 14, 0x5f], [0, 36, 0xdf], [-36, 36, 0x9f], [-100, 0, 0xbf],
        [-36, -36, 0xaf], [0, -36, 0xef], [36, -36, 0x6f], [10, 0, 0x7f], [6, 0, 0xff],
      ]) {
        await move(offset(x, y));
        await packet([byte, 0xff], false, `${mode} (${x},${y})`);
        assert(await page.locator("#stick").evaluate(knob => {
          const b = knob.getBoundingClientRect(), pad = knob.parentElement.getBoundingClientRect();
          return b.left >= pad.left && b.top >= pad.top && b.right <= pad.right && b.bottom <= pad.bottom;
        }), "Knob stays within the pad even when the origin is outside");
      }
      const start = await button(128, 4);
      await move(offset(36, 36));
      await down(face, shoulder, start);
      await packet([0x53, 0x7f], false, mode + " diagonal, A, L and Start");
      await up(start);
      await packet([0x5b, 0x7f], false, mode + " independent Start release");
      await style.evaluate(select => {
        select.value = "dpad";
        select.dispatchEvent(new Event("change"));
      });
      await packet(neutral, false, mode + " style change releases held controls");
      await dispatch("touchCancel");
    }
    await pad([1]);
    assert(await page.locator("#dpad").isVisible(), "Gamepad connection leaves pads visible");
    await down(a);
    await move(c);
    await showOptions();
    await page.locator("#toggle-pads").click();
    await wait(() => document.activeElement.id === "screen");
    assert(await page.locator("#dpad").isHidden());
    await move(b);
    await packet(neutral, false, "Hiding pads clears the slide until lift");
    await up();
    await page.keyboard.down("z");
    await packet([0xfa, 0xff], false, "Keyboard and Gamepad API with pads hidden");
    await page.keyboard.down("u");
    const both = await guestReport(page);
    assert(both.fresh);
    assert.deepEqual(both.packet.slice(0, 8), [0xf1, 2, 0xfa, 0xff, 0xf1, 2, 0xfb, 0xff]);
    await page.keyboard.up("u");
    await page.keyboard.up("z");
    await pad([]);
    await showOptions();
    await page.locator("#toggle-pads").click();
    await packet();

    const settle = () => wait(() => document.getElementById("main").getAttribute("aria-busy") === "false");
    for (const action of ["blur", "visibility", "pause", "help", "advanced", "debug", "reset", "media", "fullscreen", "orientation"]) {
      if (await play.textContent() !== "Pause") await play.tap();
      await playing();
      await page.evaluate(() => scrollTo(0, 0));
      await down(await button(64));
      await packet([0xfb, 0xff], false, `${action} held`);
      if (action === "media") {
        await page.locator("#bios").setInputFiles({ ...firmware, buffer: replacement });
        await ready();
      } else if (action === "fullscreen") {
        await page.locator("#fullscreen").click();
        await wait(() => document.fullscreenElement?.id === "player-shell");
      } else if (action === "orientation") await rotate(844, 390);
      else await page.evaluate(action => {
        const selectors = { pause: "#play", help: "#show-help", advanced: "#settings > summary", debug: "#view-debug", reset: "#restart" };
        if (action === "blur") window.dispatchEvent(new Event("blur"));
        else if (action === "visibility") {
          Object.defineProperty(document, "hidden", { configurable: true, value: true });
          document.dispatchEvent(new Event("visibilitychange"));
          delete document.hidden;
        } else document.querySelector(selectors[action]).click();
      }, action);
      await settle();
      await packet(neutral, false, `${action} releases touch before pointerup`);
      await up();
      if (action === "help") await page.keyboard.press("Escape");
      if (action === "advanced" || action === "debug") {
        const panel = action === "advanced" ? "#settings[open] .settings-body" : "#debug-view";
        assert(await page.locator(panel).isVisible());
        assert.equal(await play.textContent(), "Resume");
        await play.tap();
        await playing();
        assert(await page.locator(panel).isVisible());
        await page.evaluate(() => scrollTo(0, 0));
        await down(await button(64));
        await packet([0xfb, 0xff], false, `Touch A after Resume with ${action} open`);
        await up();
        await packet(neutral, false, `Release A with ${action} open`);
        await play.tap();
        await settle();
        await page.locator(action === "advanced" ? "#settings > summary" : "#view-play").click();
        await settle();
      }
      if (action === "fullscreen") {
        await down(await besideR());
        await packet(neutral, false, "Fullscreen neutral face start");
        await move(await button(32));
        await packet([0xfd, 0xff], false, "Fullscreen touch C");
        await rotate(844, 390);
        await wait(() => innerWidth > innerHeight && !document.querySelector('[data-mask="32"]').classList.contains("pressed"));
        await packet(neutral, false, "Rotate fullscreen with C held");
        await up();
        await down(await besideR());
        await move(await button(32));
        await packet([0xfd, 0xff], false, "Landscape fullscreen touch C");
        await move(await button(512));
        await checkFace(512, "Slide after fullscreen rotation");
        await page.locator("#exit-fullscreen").click();
        await wait(() => !document.fullscreenElement);
        await packet(neutral, false, "Exiting fullscreen releases touch");
        await up();
        await rotate(390, 844);
      }
      if (["visibility", "pause", "help", "advanced", "debug"].includes(action)) assert.equal(await play.textContent(), "Resume");
      if (action === "pause") {
        await touchAvailability(false);
        await play.tap();
        await playing();
        await touchAvailability(true);
      }
    }
    await page.evaluate(() => scrollTo(0, 0));
    await down(await button(256));
    await packet([0xff, 0xef], false, "Landscape keeps Z identity");
    await up();
    await packet();

    await down(await button(64));
    await packet([0xfb, 0xff], false, "Landscape-primary holds A");
    await page.evaluate(() => {
      screen.orientation.addEventListener("change", () => { window.orientationChanged = true; }, { once: true });
    });
    await rotate(844, 390, { type: "landscapeSecondary", angle: 270 });
    await wait(() => window.orientationChanged);
    assert.deepEqual(await page.evaluate(() => [innerWidth, innerHeight, screen.orientation.type]), [844, 390, "landscape-secondary"]);
    await packet(neutral, false, "Same-axis rotation releases A before pointerup");
    await up();

    await rotate(320, 568);
    await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets: { left: 30, right: 30 } });
    await wait(() => document.querySelector(".player-stage").clientWidth === 260);
    await page.evaluate(() => scrollTo(0, 0));
    await down(await point("#dpad", 1, .97, .83));
    await packet([0x5f, 0xff], false, "Inset portrait lower-right D-pad corner sends Down+Right");
    await move(await point("#dpad .down", 1, .91, .5));
    await packet([0xdf, 0xff], false, "Inset portrait Down button keeps its full hit area");
    await up();
    await packet();
    assert.deepEqual(errors, []);
  } finally { await context.close(); }
}
