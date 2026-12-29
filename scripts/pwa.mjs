import { saveStates } from "./save-states.mjs";
import { wakeLockPlayback } from "./wake-lock.mjs";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { appendFile, copyFile, cp, readFile, rename, symlink } from "node:fs/promises";
import { join, resolve } from "node:path";
import { waitForGuest, waitForLoadedDisc } from "./browser-transport.mjs";
import { backupIncrementGuest, bios } from "./console-saves.mjs";

async function installation(page, base) {
  const cdp = await page.context().newCDPSession(page);
  const { url, errors, data } = await cdp.send("Page.getAppManifest");
  assert.equal(url, base + "app.webmanifest");
  assert.deepEqual(errors, []);
  const manifest = JSON.parse(data);
  assert(manifest.name && manifest.short_name);
  assert.equal(manifest.display, "standalone");
  assert.equal(manifest.scope, "./");
  assert.equal(manifest.start_url, "./");
  assert.equal(new URL(manifest.id, url).href, base);
  const { appId } = await cdp.send("Page.getAppId");
  if (appId !== undefined) assert.equal(appId, base); // Headless Shell omits the OS app ID.
  assert.equal(manifest.theme_color, await page.locator("meta[name=theme-color]").getAttribute("content"));
  assert.equal(manifest.background_color, manifest.theme_color);
  assert.deepEqual(manifest.icons.map(icon => [icon.sizes, icon.purpose]),
    [["192x192", "any"], ["512x512", "any"], ["512x512", "maskable"]]);
  const apple = await page.locator("link[rel=apple-touch-icon]").getAttribute("href");
  for (const icon of [...manifest.icons, { src: apple, sizes: "180x180" }]) {
    assert.equal(await page.evaluate(async src => {
      const image = new Image();
      image.src = src;
      await image.decode();
      return `${image.naturalWidth}x${image.naturalHeight}`;
    }, icon.src), icon.sizes);
  }
  const { installabilityErrors } = await cdp.send("Page.getInstallabilityErrors");
  // Full Chrome reports the temporary Playwright profile as incognito.
  assert.deepEqual(installabilityErrors.filter(error => error.errorId !== "in-incognito"), []);
  // Standalone uses the same responsive viewport and media slots.
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    // The page moves the shell's controls a frame after its media query changes.
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    assert(await page.evaluate(() => document.documentElement.scrollWidth === innerWidth));
    const screen = await page.locator("#player-shell").boundingBox();
    const media = await page.getByRole("complementary", { name: "Media" }).boundingBox();
    assert(width > 600 ? screen.x + screen.width <= media.x : screen.y + screen.height <= media.y);
  }
  await cdp.detach();
}

const ready = page => page.waitForFunction(() =>
  document.getElementById("offline-status").textContent === "Ready for offline use." &&
  !document.getElementById("controls").disabled);

async function play(page, count) {
  await page.locator("#play").click();
  await waitForGuest(page, async count => {
    const { audio, emulator } = await import("./app.js");
    return audio.node instanceof AudioWorkletNode && (await emulator.export_backup_ram())[0] === count;
  }, count);
  assert.match(await page.locator("#disc-state").textContent(), /Disc inserted/);
  assert.match(await page.locator("#player-status").textContent(), /^Running/);
}

async function pauseAndClose(page) {
  await page.locator("#play").click();
  await page.waitForFunction(() => document.getElementById("save-storage-status").textContent.startsWith("A saved copy"));
  await page.close();
}

async function bootOffline(context, url, count) {
  await context.setOffline(true);
  const page = await context.newPage();
  const served = new Set();
  page.on("response", response => {
    if (response.fromServiceWorker() && response.ok()) served.add(response.url());
  });
  const navigation = await page.goto(url);
  assert(navigation.fromServiceWorker());
  assert.equal(page.url(), url);
  await ready(page);
  assert.equal(await page.locator("#bios-selection").textContent(), "increment.bin");
  assert.equal(await page.locator("#disc-selection").textContent(), "local.iso");
  assert.equal(await page.locator("#cartridge").inputValue(), "1");
  assert.equal(await page.locator("#direction").inputValue(), "floating");
  assert.equal(await page.locator("#keep-awake").isChecked(), false, "Off survives offline relaunch");
  assert(await page.locator("#dpad").isVisible(), "Explicit pad choice survives offline reopen");
  assert.equal(await page.evaluate(async () => (await import("./app.js")).emulator.fast_mode()), !url.includes("timing=exact"));
  assert.equal(await page.evaluate(async () => (await import("./app.js")).emulator.lean_cpu()), !url.includes("cpu=timed"));
  await play(page, count);
  for (const path of ["playback-worker.js", "sound-worker.js", "video-worker.js", "pkg/saturn_rust.js", "pkg/saturn_rust_bg.wasm"]) {
    assert(served.has(new URL(path, url).href), `Expected offline response for ${path}`);
  }
  return page;
}

async function shell(page, base, assets) {
  const names = await page.evaluate(() => caches.keys());
  const own = names.filter(name => name.startsWith(`saturn-rust:app-shell:${base}:`));
  assert.equal(own.length, 1);
  const urls = await page.evaluate(async name => (await (await caches.open(name)).keys()).map(r => r.url), own[0]);
  const expected = assets.filter(path => path !== "service-worker.js" && !/\.(iso|bin|cue|txt)$/.test(path));
  assert.deepEqual(urls.sort(), expected.map(path => base + path).sort());
  return own[0];
}

// The page reloads itself once to reach the state its setting asks for.
async function isolated(page, expected) {
  for (let waited = 0; ; waited += 50) {
    const state = await page.evaluate(() => crossOriginIsolated).catch(() => null);
    if (state === expected && await page.evaluate(() => sessionStorage.getItem("saturn-rust:isolation-reload")).catch(() => "") === null) break;
    assert(waited < 30000, `Page must become ${expected ? "" : "not "}cross-origin isolated`);
    await page.waitForTimeout(50);
  }
  await ready(page);
}

// The master loads a 68000 program that counts in sound RAM, turns Sound on,
// and a few times a field reads the counter and writes it back beside it:
// each read takes Sound back from its owner inside a field.
function soundPollGuest() {
  const rom = Buffer.alloc(524288);
  rom.writeUInt32BE(0x200, 0); // Original reset-vector guest.
  rom.writeUInt32BE(0x060FF000, 4);
  [0xD80F, // MOV.L @(pool),R8: the 68000 image in this ROM
    0xD910, // MOV.L @(pool),R9: sound RAM
    0xD110, // MOV.L @(pool),R1: its length in words
    0x6085, // copy: MOV.W @R8+,R0
    0x2901, // MOV.W R0,@R9
    0x7902, // ADD #2,R9
    0x4110, // DT R1
    0x8BFA, // BF copy
    0xE001, // MOV #1,R0
    0xD20E, // MOV.L @(pool),R2: SF
    0x2200, // MOV.B R0,@R2
    0xE006, // MOV #6,R0: SNDON
    0xD20D, // MOV.L @(pool),R2: COMREG
    0x2200, // MOV.B R0,@R2
    0xDB0D, // MOV.L @(pool),R11: the 68000's counter
    0xD10E, // loop: MOV.L @(pool),R1: busy wait
    0x4110, // wait: DT R1
    0x8BFD, // BF wait
    0x63B1, // MOV.W @R11,R3
    0x65B3, // MOV R11,R5
    0x7504, // ADD #4,R5
    0x2531, // MOV.W R3,@R5
    0xAFF7, // BRA loop
    0x0009, // NOP
  ].forEach((word, i) => rom.writeUInt16BE(word, 0x200 + i * 2));
  [0x00001000, 0x25A00000, 0x208, 0x20100063, 0x2010001F, 0x25A00102, 30000]
    .forEach((long, i) => rom.writeUInt32BE(long, 0x240 + i * 4));
  // The 68000: stack and entry, then ADDQ.W #1,($0102).W and BRA.S to it.
  rom.writeUInt32BE(0x1000, 0x1000);
  rom.writeUInt32BE(0x400, 0x1004);
  [0x5278, 0x0102, 0x60FA].forEach((word, i) => rom.writeUInt16BE(word, 0x1400 + i * 2));
  return rom;
}

// Each field of a player with the shared Sound link against an emulator in
// the page that keeps Sound to itself: clocks, picture and state. The
// owner's PCM reaches a later packet than local Sound's, so the two are
// compared as streams. Input reports sent while fields run arrive in the
// shared queue and by message, and each is applied once.
async function sharedSound(page, rom, polls) {
  const result = await page.evaluate(async rom => {
    const { default: init, Emulator } = await import("./pkg/saturn_rust.js");
    const { PlaybackClient } = await import("./playback-client.js");
    await init();
    const timed = async promise => {
      let timeout;
      try { return await Promise.race([promise, new Promise((_, reject) => { timeout = setTimeout(() => reject(new Error("The player did not answer")), 15000); })]); }
      finally { clearTimeout(timeout); }
    };
    const same = (a, b, label) => { if (a.length !== b.length || a.some((x, i) => x !== b[i])) throw new Error(label); };
    const reference = new Emulator(), audio = new Map();
    let fields = 0, failure, heard = 0, expected = [];
    const client = new PlaybackClient({
      onError: error => { failure = error; },
      onAudio: packet => { audio.set(packet.sequence, packet.pcm); },
      onFrame: packet => {
        reference.advance_video_field();
        if (packet.fields !== Number(reference.frames()) || packet.clocks !== Number(reference.peripheral_clocks())) throw new Error("Field time changed");
        expected.push(...reference.audio_samples(8192));
        const received = audio.get(packet.sequence);
        if (!received) throw new Error("Frame arrived without its PCM");
        same(received, expected.slice(heard, heard + received.length), "PCM changed");
        heard += received.length;
        audio.delete(packet.sequence);
        same(packet.pixels, reference.framebuffer(), "Image changed");
        fields++;
      },
    });
    const compare = state => {
      same(state.special, [...reference.special_registers()], "Special registers changed");
      same(state.slaveRegisters, [...reference.slave_registers()], "Slave registers changed");
      same(state.registers, [...reference.registers()], "Master registers changed");
      same(state.soundRegisters, [...reference.sound_registers()], "Sound registers changed");
      for (const [key, method] of [["instructions", "instruction_count"], ["soundPc", "sound_pc"],
        ["soundInstructions", "sound_instruction_count"], ["audioGenerated", "audio_generated"]]) {
        if (state[key] !== reference[method]()) throw new Error("State changed: " + key);
      }
      // Sound has returned; only its last packets are still held.
      if (expected.length - heard > 4 * 1024) throw new Error("PCM held back");
    };
    try {
      await timed(client.ready);
      let state, reports = 0, total = 0;
      // Two cold boots: the owner must leave its queue for the second reset.
      for (let boot = 0; boot < 2; boot++) {
        reference.reset_bios(Uint8Array.from(rom));
        await timed(client.reset({ mode: "bios", rom: Uint8Array.from(rom) }));
        expected = []; heard = 0; audio.clear();
        // The player's own modes: relaxed timing and the lean tier.
        for (const method of ["set_fast_mode", "set_lean_cpu"]) reference[method](true);
        await timed(client.invoke(["set_fast_mode", "set_lean_cpu"].map(method => ({ method, args: [true] }))));
        // Stepped fields, then free-running ones, each with a paused return:
        // an inspection takes Sound back from its owner first.
        for (let i = 0; i < 8; i++) { await timed(client.advance(8, { inspect: false })); compare(await timed(client.inspect())); }
        const from = fields;
        await timed(client.play({ paced: false }));
        for (const started = performance.now(); fields < from + 96;) {
          if (failure) throw failure;
          if (performance.now() - started > 15000) throw new Error("The player stopped producing fields");
          client.setInput({ buttons: 0, port2Buttons: 0 }); reports++;
          await new Promise(resolve => setTimeout(resolve, 1));
        }
        state = await timed(client.pause());
        compare(state);
        total += heard;
      }
      const { shared, inField, messages } = state.inputTransport;
      if (shared + messages !== reports) throw new Error(`Input reports applied ${shared} + ${messages} times of ${reports}`);
      if (!inField) throw new Error(`No input report reached a field in progress: ${shared}, ${messages}`);
      return { fields, heard: total, transport: state.soundTransport };
    } finally { client.close(); reference.free(); }
  }, [...rom]);
  assert(result.fields >= 320 && result.heard > 200000);
  assert.equal(result.transport.shared, true, "Sound must use the shared link on an isolated page");
  assert.equal(result.transport.disabled, false);
  const [handoffs, returns, replays] = result.transport.remote;
  // One hand-off and one return for each inspection of the second boot, and
  // for each of the guest's reads.
  assert(handoffs >= (polls ? 150 : 9) && returns === handoffs && replays === 0, `Sound must come back from its owner: ${result.transport.remote}`);
  return result.transport.remote;
}

async function isolation(context, base) {
  const page = await context.newPage();
  const reloads = () => page.evaluate(async () => (await import("./app.js")).isolationReload);
  try {
    // The service worker answers a visit with the headers from its first
    // response on, also offline.
    const first = await page.goto(base);
    assert(first.fromServiceWorker());
    assert.equal(await page.evaluate(() => crossOriginIsolated), true);
    await isolated(page, true);
    assert.equal(await reloads(), false);
    // So does an address with a fragment.
    assert((await page.goto(base + "index.html#x")).fromServiceWorker());
    assert.equal(await page.evaluate(() => crossOriginIsolated), true);
    await page.goto(base);
    await isolated(page, true);
    await sharedSound(page, await bios("scsp-clock"), false);
    await sharedSound(page, soundPollGuest(), true);
    await context.setOffline(true);
    const navigation = await page.goto(base);
    assert(navigation.fromServiceWorker());
    assert.equal(await page.evaluate(() => crossOriginIsolated), true);
    await isolated(page, true);
    await context.setOffline(false);
    // A forced reload bypasses the service worker; the page returns.
    const cdp = await context.newCDPSession(page);
    await Promise.all([page.waitForEvent("framenavigated"), cdp.send("Page.reload", { ignoreCache: true })]);
    await isolated(page, true);
    // This browser can turn it off, and that holds without the parameter.
    await page.goto(base + "?isolate=0");
    await isolated(page, false);
    await page.goto(base);
    await isolated(page, false);
    assert.equal(await reloads(), false);
    await page.goto(base + "?isolate=1");
    await isolated(page, true);
    // A page somebody has used stays as it is. This one is used as soon as
    // it listens: an event arrives before the page can ask for its setting.
    const used = await context.newPage();
    try {
      await used.addInitScript(() => {
        const add = EventTarget.prototype.addEventListener;
        EventTarget.prototype.addEventListener = function (type, ...rest) {
          add.call(this, type, ...rest);
          if (this === window && type === "change" && !window.usedOnce) {
            window.usedOnce = true;
            window.dispatchEvent(new Event("change"));
          }
        };
      });
      await used.goto(base);
      const session = await context.newCDPSession(used);
      await Promise.all([used.waitForEvent("framenavigated"), session.send("Page.reload", { ignoreCache: true })]);
      await session.detach();
      await ready(used);
      assert.equal(await used.evaluate(async () => (await import("./app.js")).isolationReload), false);
      assert.equal(await used.evaluate(() => [crossOriginIsolated, window.usedOnce].join()), "false,true");
      // Its next visit is isolated.
      await used.reload();
      assert.equal(await used.evaluate(() => crossOriginIsolated), true);
      // Turned off on a used page, the page stays isolated and its player
      // still starts: the Workers it creates keep their headers. Its next
      // visit is not isolated.
      await used.goto(base + "?isolate=0");
      await ready(used);
      assert.equal(await used.evaluate(async () => (await import("./app.js")).isolationReload), false);
      assert.equal(await used.evaluate(() => crossOriginIsolated), true);
      assert.doesNotMatch(await used.locator("#player-status").textContent(), /failed/);
      await used.goto(base);
      await ready(used);
      assert.equal(await used.evaluate(() => crossOriginIsolated), false);
      await used.goto(base + "?isolate=1");
      await ready(used);
      assert.equal(await used.evaluate(async () => (await import("./app.js")).isolationReload), false);
      await used.reload();
      assert.equal(await used.evaluate(() => crossOriginIsolated), true);
      // A forced reload answers the page from the network and its Workers
      // from the service worker's cache, which can be two releases. A used
      // page whose player then cannot start reloads once, plainly.
      await used.addInitScript(() => {
        if (navigator.serviceWorker.controller) return;
        window.Worker = class { constructor() { throw new Error("No Worker on a page without its service worker"); } };
      });
      const forced = await context.newCDPSession(used);
      await Promise.all([used.waitForEvent("framenavigated"), forced.send("Page.reload", { ignoreCache: true })]);
      await forced.detach();
      await isolated(used, true);
      assert.equal(await used.evaluate(() => [Boolean(navigator.serviceWorker.controller), window.usedOnce].join()), "true,true");
      assert.doesNotMatch(await used.locator("#player-status").textContent(), /failed/);
    } finally { await used.close(); }
    // An isolated page whose player cannot start notes that, which turns
    // isolation off, and starts without it. The note is not the browser's
    // own choice: ?isolate=1 removes it, and so does the next release.
    const notes = target => target.evaluate(scope => Promise.all(["off", "failed"]
      .map(name => caches.has(`saturn-rust:isolation-${name}:${scope}`))), base);
    const failing = await context.newPage();
    try {
      await failing.addInitScript(() => {
        if (!crossOriginIsolated) return;
        window.Worker = class { constructor() { throw new Error("No Worker on an isolated page"); } };
      });
      await failing.goto(base);
      await isolated(failing, false);
      assert.doesNotMatch(await failing.locator("#player-status").textContent(), /failed/);
      assert.deepEqual(await notes(failing), [false, true]);
    } finally { await failing.close(); }
    await page.goto(base + "?isolate=1");
    await isolated(page, true);
    assert.deepEqual(await notes(page), [false, false]);
    // A player that cannot start either way takes the note back and says so.
    const broken = await context.newPage();
    try {
      await broken.addInitScript(() => {
        window.Worker = class { constructor() { throw new Error("No Worker at all"); } };
      });
      await broken.goto(base);
      await broken.waitForFunction(() => document.getElementById("player-status").textContent.startsWith("Initialization failed"));
      assert.deepEqual(await notes(broken), [false, false]);
      assert.equal(await broken.evaluate(() => crossOriginIsolated), false);
    } finally { await broken.close(); }
    await page.goto(base);
    await isolated(page, true);
    await cdp.detach();
  } finally { await page.close(); }
}

export async function pwa(browser, base, mount, assets) {
  await wakeLockPlayback(browser, base);
  await saveStates(browser, base);
  const context = await browser.newContext({ serviceWorkers: "allow" });
  const errors = [];
  context.on("weberror", error => errors.push(error.error().message));
  // Switch only the test server's symlink. Never edit the publication artifact.
  const serve = async directory => {
    await symlink(directory, join(mount, "next"), "dir");
    await rename(join(mount, "next"), join(mount, "saturn-rust"));
  };
  try {
    const online = await context.newPage();
    await online.goto(base);
    // The first visit reloads itself once into the isolated page.
    await isolated(online, true);
    assert.equal(await online.evaluate(async () => (await navigator.serviceWorker.ready).scope), base);
    await installation(online, base);
    await online.locator("#more").click();
    await online.locator("#keep-awake").uncheck();
    await online.locator("#direction").selectOption("floating");
    await online.locator("#toggle-pads").click();
    const file = (name, buffer) => ({ name, buffer, mimeType: "application/octet-stream" });
    await online.locator("#cartridge").selectOption("1");
    await online.waitForFunction(() => document.getElementById("main").getAttribute("aria-busy") === "false");
    await online.locator("#disc").setInputFiles(file("local.iso", await readFile("web/star-collector.iso")));
    await waitForLoadedDisc(online);
    await online.locator("#bios").setInputFiles(file("increment.bin", backupIncrementGuest()));
    await online.waitForFunction(() => document.getElementById("bios-state").textContent === "Loaded locally");
    await play(online, 1);
    await pauseAndClose(online);

    const playing = await bootOffline(context, base + "?timing=exact", 2);
    const original = await shell(playing, base, assets);
    const other = ["snes-rust:app-shell:test", `saturn-rust:app-shell:${base}other/:test`];
    await playing.evaluate(async names => {
      for (const name of names) await caches.open(name);
    }, other);

    const update = join(mount, "web");
    await cp("web", update, { recursive: true });
    await appendFile(join(update, "app.js"), "\nexport const updated = true;\n");
    execFileSync("python3", [resolve("scripts/build-service-worker.py")], { cwd: mount });
    const wasm = "pkg/saturn_rust_bg.wasm";
    await appendFile(join(update, wasm), "mixed deployment");
    await serve(update);
    await context.setOffline(false);
    // Valid new JS with mismatched Wasm must fail the entire install.
    await playing.evaluate(async () => {
      window.registration = await navigator.serviceWorker.ready;
      registration.addEventListener("updatefound", () => {
        const worker = registration.installing;
        worker.onstatechange = () => { window.installState = worker.state; };
      });
      await registration.update();
    });
    await playing.waitForFunction(() => window.installState === "redundant");
    await copyFile(join("web", wasm), join(update, wasm));
    await playing.evaluate(async () => { await registration.update(); });
    await playing.waitForFunction(() => registration.waiting?.state === "installed");
    const activeScript = await playing.evaluate(async () => (await fetch("./app.js")).text());
    assert.equal(activeScript, await readFile("web/app.js", "utf8"));
    assert.match(await playing.locator("#player-status").textContent(), /^Running/);
    // The waiting release takes over once the browser has stopped the old
    // one, some milliseconds after its last client closed. A navigation
    // inside that gap is still answered by the old release. Watch the
    // hand-over from a page outside the scope, which is no client of it.
    const observer = await context.newPage();
    await observer.goto(new URL("/", base).href);
    await observer.evaluate(async scope => {
      const { waiting } = await navigator.serviceWorker.getRegistration(scope);
      window.activated = new Promise((resolve, reject) => {
        const check = () => {
          if (waiting.state === "activated") resolve();
          else if (waiting.state === "redundant") reject(new Error("The waiting release was discarded"));
        };
        waiting.addEventListener("statechange", check);
        check();
      });
    }, base);
    await pauseAndClose(playing);
    await observer.evaluate(() => Promise.race([window.activated,
      new Promise((_, reject) => setTimeout(() => reject(new Error("The waiting release did not take over")), 30000))]));
    await observer.close();

    const updated = await bootOffline(context, base + "index.html", 3);
    assert.equal(await updated.evaluate(async () => (await import("./app.js")).updated), true);
    assert.notEqual(await shell(updated, base, assets), original);
    const names = await updated.evaluate(() => caches.keys());
    assert(other.every(name => names.includes(name)));
    await pauseAndClose(updated);
    await context.setOffline(false);
    await isolation(context, base);
    assert.deepEqual(errors, []);
  } finally {
    await context.close();
    await serve(resolve("web"));
  }
}
