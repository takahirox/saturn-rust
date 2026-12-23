import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { waitForLoadedDisc, waitForGuest } from "./browser-transport.mjs";
import { bios } from "./console-saves.mjs";

// CRC-32/ISO-HDLC for the state records. Node 18 lacks zlib.crc32.
const crcTable = Uint32Array.from({ length: 256 }, (_, value) => {
  for (let bit = 0; bit < 8; bit++) value = (value >>> 1) ^ (value & 1 ? 0xedb88320 : 0);
  return value;
});
function crc32(bytes) {
  let crc = 0xffffffff;
  for (const byte of bytes) crc = (crc >>> 8) ^ crcTable[(crc ^ byte) & 255];
  return ~crc >>> 0;
}

// Star Collector has six consecutive OP1..OP6 tokens and an empty OP7.
// Locate the unique sequence independently of the field at which Play paused.
function invalidPcmWork(bytes) {
  const copy = Buffer.from(bytes);
  const board = copy.subarray(12, 12 + copy.readUInt32BE(8));
  assert.equal(board.toString("ascii", 0, 8), "SRMACH05");
  const matches = [];
  for (let i = 40; i + 36 < board.length - 4; i++) {
    if (board[i] !== 1 || board[i + 1] >= 32 || board[i + 36] !== 0) continue;
    let stage = 0;
    for (; stage < 6; stage++) {
      const offset = i + stage * 6;
      if (board[offset] !== 1 || board[offset + 1] !== ((board[i + 1] - stage) & 31) ||
          board[offset + 2] > 1 || (board[offset + 5] !== 255 && board[offset + 5] >= 7)) break;
    }
    if (stage === 6) matches.push(i);
  }
  assert.equal(matches.length, 1);
  board[matches[0] + 5] = 8;
  board.writeUInt32LE(crc32(board.subarray(0, -4)), board.length - 4);
  createHash("sha256").update(copy.subarray(0, -32)).digest().copy(copy, copy.length - 32);
  return copy;
}

// SRVIDE01 begins with line (u16), fields (u64), phase (u32), PLL,
// PAL, TVMD (u16) and line rendering. Leave the field count unchanged.
function mismatchedVideo(bytes, offset) {
  const copy = Buffer.from(bytes);
  const renderer = copy.subarray(12 + copy.readUInt32BE(8), -32);
  assert.equal(renderer.toString("ascii", 0, 8), "SRVIDE01");
  assert.equal(renderer[40 + 15], 0); // NTSC
  renderer[40 + offset] ^= 1;
  renderer.writeUInt32LE(crc32(renderer.subarray(0, -4)), renderer.length - 4);
  createHash("sha256").update(copy.subarray(0, -32)).digest().copy(copy, copy.length - 32);
  return copy;
}

// Remove the completed RGBA vector from an otherwise valid SRVIDE01 record.
// Repair both integrity checks so the device validator must reject the shape.
function emptyFrame(bytes, width, height) {
  const start = 12 + bytes.readUInt32BE(8);
  const renderer = bytes.subarray(start, -32);
  assert.equal(renderer.toString("ascii", 0, 8), "SRVIDE01");
  const sizes = Buffer.alloc(32);
  [width, height, width, height].forEach((n, i) => sizes.writeBigUInt64LE(BigInt(n), 8 * i));
  const offset = renderer.indexOf(sizes);
  assert(offset > 0 && offset === renderer.lastIndexOf(sizes));
  const length = width * height * 4;
  const pixels = offset - 1 - length; // scan_error = None
  assert.equal(renderer.readBigUInt64LE(pixels - 8), BigInt(length));
  renderer.fill(0, pixels - 8, pixels);
  renderer.fill(0, offset + 16, offset + 32);
  const body = Buffer.concat([bytes.subarray(0, start + pixels), renderer.subarray(offset - 1, -4)]);
  const sum = Buffer.alloc(4);
  sum.writeUInt32LE(crc32(body.subarray(start)));
  return Buffer.concat([body, sum, createHash("sha256").update(body).update(sum).digest()]);
}

async function storedProgress(page) {
  return page.evaluate(async () => {
    const read = request => new Promise((resolve, reject) => {
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const db = await read(indexedDB.open("saturn-rust-console"));
    try {
      const tx = db.transaction(["battery", "states"]);
      const battery = tx.objectStore("battery");
      const states = tx.objectStore("states");
      const [head, session, recovery, index, ...devices] = await Promise.all([
        read(battery.get("head")), read(states.get("session")), read(states.get("recovery")), read(states.get("index")),
        ...["internal", "cartridge", "smpc"].map(key => read(battery.get(key))),
      ]);
      const hashes = await Promise.all([...devices, ...recovery ?? []].map(async image =>
        image && Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", image)))));
      return { head, generation: session.generation, hashes, manual: index.map(({ id, date }) => [id, date]) };
    } finally { db.close(); }
  });
}

export async function denySessionDiscard(page) {
  await page.evaluate(() => {
    const set = Storage.prototype.setItem;
    Storage.prototype.setItem = function (key, value) {
      if (key === "saturn-rust-discarded-session") {
        Storage.prototype.setItem = set;
        throw new DOMException("Marker denied", "SecurityError");
      }
      return set.call(this, key, value);
    };
  });
  await page.workers().find(w => w.url().endsWith("/playback-worker.js")).evaluate(() => {
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (value, key) {
      if (this.name === "states" && key === "session" && !value.blob) {
        IDBObjectStore.prototype.put = put;
        throw new Error("Tombstone denied");
      }
      return put.call(this, value, key);
    };
  });
}

async function rotationStates(browser, base) {
  const buffer = await bios("sprite-rotation16");
  for (const query of ["", "?cpu=timed", "?timing=exact"]) {
    const context = await browser.newContext();
    try {
      const page = await context.newPage();
      await page.goto(base + query);
      await page.waitForFunction(() => !document.querySelector("#backup-controls").disabled);
      await page.locator("#bios").setInputFiles({ name: "rotation.bin", mimeType: "application/octet-stream", buffer });
      await page.waitForFunction(() => !document.querySelector("#play").disabled);
      await page.evaluate(async () => {
        const { emulator } = await import("./app.js");
        const advance = fields => emulator.client.advance(fields, { inspect: false });
        const same = (a, b) => a.length === b.length && a.every((byte, i) => byte === b[i]);
        // Field 2 has consumed the guest's last RPRCTL requests in the
        // renderer. The board still holds the written value.
        await advance(2);
        const captured = await emulator.framebuffer();
        const { id } = await emulator.saveState("save");
        await emulator.saveState("checkpoint", { session: { playing: false } });
        await advance(1);
        const next = await emulator.framebuffer();
        if (same(captured, next)) throw new Error("Expected rotation guest to change the next field");
        for (const action of ["resume", "load"]) {
          const restored = await emulator.saveState(action, action === "load" ? { id } : {});
          if (restored.view.frames !== 2 || !same(restored.pixels, captured)) {
            throw new Error(action + " lost the captured rotation field");
          }
          await advance(1);
          if (!same(await emulator.framebuffer(), next)) throw new Error(action + " changed rotation continuation");
        }
      });
    } finally { await context.close(); }
  }
}

async function delayedSound(browser, base, manual) {
  const context = await browser.newContext({ serviceWorkers: "block" });
  try {
    const page = await context.newPage();
    await page.goto(base);
    await page.waitForFunction(() => !document.querySelector("#backup-controls").disabled);
    await page.locator("#bios").setInputFiles({
      name: "clock.bin", mimeType: "application/octet-stream", buffer: await bios("scsp-clock"),
    });
    await page.locator("#play").click();
    await waitForGuest(page, async () => (await import("./app.js")).audio.stats.rendered > 0);
    // Withhold only remote PCM until Main has recomputed the outstanding
    // interval. Release the stale replies and let later intervals run normally.
    const worker = page.workers().find(w => w.url().endsWith("/playback-worker.js"));
    await worker.evaluate(async () => {
      const { SoundClient } = await import(new URL("./sound-client.js", location.href));
      const held = [];
      const { remoteMessage, waitForSettlement } = SoundClient.prototype;
      SoundClient.prototype.remoteMessage = function (data) {
        if (data.type === "remote-pcm") held.push(data);
        else remoteMessage.call(this, data);
      };
      SoundClient.prototype.waitForSettlement = async function () {
        await waitForSettlement.call(this);
        Object.assign(SoundClient.prototype, { remoteMessage, waitForSettlement });
        self.delayedFrames = held.reduce((n, data) => n + data.pcm.length / 2, 0);
        for (const data of held) remoteMessage.call(this, data);
      };
    });
    const start = await page.evaluate(async () => {
      const { emulator, audio } = await import("./app.js");
      return { fields: emulator.state.frames, received: audio.stats.received };
    });
    if (manual) {
      await waitForGuest(page, async fields => (await import("./app.js")).emulator.state.frames >= fields + 36, start.fields);
      await page.locator("#states").click();
      await page.locator("#state-save").click();
      await page.locator("#state-list canvas").waitFor();
      page.once("dialog", dialog => dialog.accept());
      await page.locator("#state-load").click();
      await page.locator("#state-close").waitFor({ state: "hidden" });
    } else {
      // Wait for the player's scheduled checkpoint without pausing playback.
      await waitForGuest(page, async () => {
        const { emulator } = await import("./app.js");
        return (await emulator.saveState("session"))?.playing;
      });
    }
    const delayed = await worker.evaluate(() => self.delayedFrames);
    assert(delayed > 2 * 8192, `Expected multiple rings of delayed PCM, got ${delayed}`);
    const before = await page.evaluate(async () => {
      const { emulator, audio } = await import("./app.js");
      return { fields: emulator.state.frames, rendered: audio.stats.rendered };
    });
    // Require a further ring of fresh PCM beyond the delayed interval.
    await waitForGuest(page, async ({ fields, rendered, received }) => {
      const { emulator, audio } = await import("./app.js");
      return emulator.state.frames >= fields + 24 && audio.stats.received >= received &&
        audio.stats.rendered >= rendered + 16384;
    }, { ...before, received: start.received + delayed + 8192 });
    assert.equal(await page.evaluate(async () => (await import("./app.js")).audio.stats.dropped), 0);
  } finally { await context.close(); }
}

export async function saveStates(browser, base) {
  await delayedSound(browser, base, true);
  await delayedSound(browser, base, false);
  await rotationStates(browser, base);
  const context = await browser.newContext({ serviceWorkers: "allow" });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const ready = () => page.waitForFunction(() => !document.querySelector("#backup-controls").disabled);
  const rtc = () => page.evaluate(async () => [...await (await import("./app.js")).emulator.export_smpc_battery()]);
  const clocks = () => page.evaluate(async () => (await import("./app.js")).emulator.state.clocks);
  const idle = () => page.waitForFunction(() => !document.querySelector("#state-close").disabled &&
    document.querySelector("#main").getAttribute("aria-busy") === "false");
  const click = async id => { await page.locator("#" + id).click(); await idle(); };
  const rows = page.locator("#state-list canvas");
  const saved = () => page.waitForFunction(() => document.querySelector("#state-status").textContent.includes("saved locally"));
  try {
    await page.goto(base);
    await ready();
    await page.locator("#disc").setInputFiles("web/star-collector.iso");
    await waitForLoadedDisc(page);
    await click("play");
    await waitForGuest(page, async () => (await import("./app.js")).emulator.state.frames >= 8);
    await click("play");
    await saved();
    const at = await clocks();
    const manualClock = await rtc();
    assert.equal(manualClock[7], 1, "HLE cold boot set the clock");
    await click("states");
    await click("state-save");
    assert.equal(await rows.count(), 1, await page.locator("#state-message").textContent());
    const worker = page.workers().find(w => w.url().endsWith("/playback-worker.js"));
    const { manual } = await storedProgress(page);
    await click("state-close");
    await worker.evaluate(() => {
      const get = IDBObjectStore.prototype.get;
      IDBObjectStore.prototype.get = function (key) {
        const request = get.call(this, key);
        if (this.name === "states" && key === "index") {
          IDBObjectStore.prototype.get = get;
          this.transaction.abort();
        }
        return request;
      };
    });
    await click("states");
    assert.match(await page.locator("#state-message").textContent(), /aborted/);
    assert.equal(await page.locator("#state-list input").count(), 0);
    assert(await page.locator("#state-save").isDisabled());
    await page.locator("#state-save").evaluate(button => button.click());
    await idle();
    assert.deepEqual((await storedProgress(page)).manual, manual);
    await click("state-retry");
    assert.equal(await rows.count(), 1);
    assert(await page.locator("#state-list label").last().locator("input").isChecked());
    assert(await page.locator("#state-save").isEnabled());
    await worker.evaluate(() => {
      const put = IDBObjectStore.prototype.put;
      IDBObjectStore.prototype.put = function (value, key) {
        if (this.name === "states" && key.startsWith("manual/")) {
          IDBObjectStore.prototype.put = put;
          throw new DOMException("Quota exhausted", "QuotaExceededError");
        }
        return put.call(this, value, key);
      };
    });
    await click("state-save");
    assert.match(await page.locator("#state-message").textContent(), /Quota/);
    await click("state-save");
    assert.equal(await rows.count(), 1);
    const exported = page.waitForEvent("download");
    await click("state-export");
    const path = await (await exported).path();
    const screen = () => page.locator("#screen").evaluate(canvas => canvas.toDataURL());
    const savedScreen = await screen();
    const [width, height] = await page.locator("#screen").evaluate(canvas => [canvas.width, canvas.height]);
    const bytes = await readFile(path);
    await page.locator("#state-import").setInputFiles({ name: "broken.srs", mimeType: "application/octet-stream", buffer: Buffer.alloc(80) });
    await idle();
    assert.match(await page.locator("#state-message").textContent(), /invalid/i);
    assert.equal(await rows.count(), 1);
    await page.locator("#state-import").setInputFiles(path);
    await idle();
    assert.equal(await rows.count(), 2);
    await click("state-close");
    await click("play");
    await waitForGuest(page, async at => (await import("./app.js")).emulator.state.clocks > at, at);
    await click("play");
    await click("states");
    await rows.last().click();
    assert(await clocks() > at);
    page.once("dialog", dialog => dialog.dismiss());
    await click("state-load");
    assert(await clocks() > at);
    // Exercise both Import and Load with each independently malformed file.
    const beforeLoad = await clocks();
    const beforeScreen = await screen();
    const progress = await storedProgress(page);
    const input = page.locator("#state-import");
    const rejectLoad = () => assert.rejects(input.evaluate(async input => {
      const { emulator } = await import("./app.js");
      await emulator.saveState("load", { file: input.badState });
    }), /Invalid or incompatible Saturn state/);
    for (const [name, buffer] of [
      ["pcm.srs", invalidPcmWork(bytes)],
      ["pal.srs", mismatchedVideo(bytes, 15)],
      ["phase.srs", mismatchedVideo(bytes, 10)],
      ["lines.srs", mismatchedVideo(bytes, 18)],
      ["empty-frame.srs", emptyFrame(Buffer.from(bytes), width, height)],
    ]) {
      await input.evaluate(input => input.addEventListener("change", () => {
        input.badState = input.files[0];
      }, { capture: true, once: true }));
      await input.setInputFiles({ name, mimeType: "application/octet-stream", buffer });
      await idle();
      assert.match(await page.locator("#state-message").textContent(), /Invalid or incompatible Saturn state/);
      assert.equal(await rows.count(), 2);
      await rejectLoad();
      assert.equal(await clocks(), beforeLoad);
      assert.equal(await screen(), beforeScreen);
      assert.deepEqual(await storedProgress(page), progress);
    }
    // Interrupt the transaction after the replacement device puts and
    // renderer swap. The previous console, image and recovery must survive.
    await worker.evaluate(() => {
      const put = IDBObjectStore.prototype.put;
      IDBObjectStore.prototype.put = function (value, key) {
        const request = put.call(this, value, key);
        if (this.name === "states" && key === "session" && !value.blob) {
          IDBObjectStore.prototype.put = put;
          this.transaction.abort();
        }
        return request;
      };
    });
    page.once("dialog", dialog => dialog.accept());
    await click("state-load");
    assert.match(await page.locator("#state-message").textContent(), /aborted/);
    assert.equal(await clocks(), beforeLoad);
    assert.equal(await page.evaluate(async () => (await import("./app.js")).emulator.saveState("recovery")), undefined);
    // Lose renderer cleanup after the successful retry commits. The page
    // must still adopt the restored epoch and image and accept later frames.
    const epoch = () => page.evaluate(async () => (await import("./app.js")).emulator.client.epoch);
    const previousEpoch = await epoch();
    await worker.evaluate(() => {
      const post = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (data, ...args) {
        if (data.type === "discard" || data.action === "discard") {
          Worker.prototype.postMessage = post;
          self.discardFailed = true;
          throw new Error("Renderer discard lost");
        }
        return post.call(this, data, ...args);
      };
    });
    page.once("dialog", dialog => dialog.accept());
    await click("state-load");
    assert.equal(await worker.evaluate(() => self.discardFailed), true);
    assert(await page.locator("#state-picker").isHidden());
    assert.equal(await epoch(), previousEpoch + 1);
    assert.equal(await clocks(), at, await page.locator("#state-message").textContent());
    assert.deepEqual(await rtc(), manualClock, "Load restored the exact captured RTC");
    assert(await screen() === savedScreen, "Load did not present the captured frame");
    await click("states");
    assert(await page.locator("#state-recovery").isVisible());
    const withRecovery = await storedProgress(page);
    await rejectLoad();
    assert.deepEqual(await storedProgress(page), withRecovery);
    page.once("dialog", dialog => dialog.accept());
    await click("state-delete");
    assert.equal(await rows.count(), 1);
    await rows.first().click();
    await click("state-close");
    await click("play");
    await waitForGuest(page, async at => (await import("./app.js")).emulator.state.clocks > at, at);
    await click("play");
    const later = await clocks();
    const resumeClock = await rtc();
    await page.waitForFunction(() => document.querySelector("#offline-status").textContent === "Ready for offline use.");
    await context.setOffline(true);
    await page.reload();
    await ready();
    assert.equal(await clocks(), later, await page.locator("#state-status").textContent());
    assert.equal(await page.locator("#play").textContent(), "Resume");
    assert(await page.locator("#sync-startup").isChecked());
    assert.deepEqual(await rtc(), resumeClock, "Offline automatic resume retained the captured RTC");
    await click("states");
    assert(await page.locator("#state-list label").last().locator("input").isChecked());
    await click("state-close");
    await page.goto(base + "?timing=exact");
    await ready();
    assert.equal(await clocks(), 0);
    assert.match(await page.locator("#state-status").textContent(), /timing changed/);
    await page.goto(base);
    await ready();
    assert.equal(await clocks(), later);
    // Both tabs resumed the same timeline. Resetting the stale one must
    // neither replace nor mark the newer generation as discarded.
    const stale = await context.newPage();
    await stale.goto(base);
    await stale.waitForFunction(() => document.querySelector("#state-status").textContent === "Session restored.");
    await click("play");
    await waitForGuest(page, async later => (await import("./app.js")).emulator.state.clocks > later, later);
    await click("play");
    await saved();
    const newer = await clocks();
    await stale.locator("#restart").click();
    assert.match(await stale.locator("#state-status").textContent(), /another tab/);
    await stale.reload();
    await stale.waitForFunction(() => !document.querySelector("#backup-controls").disabled);
    assert.equal(await stale.evaluate(async () => (await import("./app.js")).emulator.state.clocks), newer,
      await stale.locator("#state-status").textContent());
    await stale.close();
    await click("play");
    await waitForGuest(page, async later => (await import("./app.js")).emulator.state.clocks > later, later);
    // Wait for a periodic checkpoint with running intent, then reload offline.
    await waitForGuest(page, async () => {
      const { emulator } = await import("./app.js");
      return (await emulator.saveState("session"))?.playing;
    });
    await page.reload();
    await ready();
    assert.equal(await page.locator("#play").textContent(), "Pause");
    assert(await page.locator("#audio-enable").isVisible());
    await click("states");
    await click("state-close");
    await page.waitForFunction(() => document.querySelector("#play").textContent === "Pause");
    assert(await page.locator("#audio-enable").isVisible());
    await click("states");
    assert(await page.locator("#state-list label").last().locator("input").isChecked());
    page.once("dialog", dialog => dialog.accept());
    await click("state-load");
    await page.waitForFunction(() => document.querySelector("#play").textContent === "Pause");
    await waitForGuest(page, async at => (await import("./app.js")).emulator.state.clocks > at, at);
    assert(await page.locator("#audio-enable").isVisible());
    await click("audio-enable");
    await waitForGuest(page, async () => {
      const { audio } = await import("./app.js");
      return audio.context?.state === "running" && audio.stats.rendered > 0;
    });
    assert(await page.locator("#audio-enable").isHidden());
    await click("play");
    // Hold the resume command after retained media is mounted. The toolbar,
    // media pickers and direct file changes must wait for startup to finish.
    await page.addInitScript(() => {
      const action = sessionStorage.holdState;
      if (!action) return;
      delete sessionStorage.holdState;
      const post = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (data, ...args) {
        if (data.command !== "state" || data.action !== action) return post.call(this, data, ...args);
        Worker.prototype.postMessage = post;
        window.releaseState = () => post.call(this, data, ...args);
      };
    });
    await page.evaluate(() => { sessionStorage.holdState = "resume"; });
    await page.reload();
    await page.waitForFunction(() => Boolean(window.releaseState));
    for (const id of ["restart", "play", "states", "disc-choose", "bios-choose"]) {
      assert(await page.locator("#" + id).isDisabled(), id);
    }
    await page.evaluate(() => document.querySelector("#restart").click());
    await page.locator("#disc").setInputFiles("web/prism-courier.iso");
    await page.evaluate(() => window.releaseState());
    await ready();
    assert.equal(await page.locator("#disc-selection").textContent(), "star-collector.iso");
    assert.equal(await page.locator("#state-status").textContent(), "Session restored.");
    await click("restart");
    await page.reload();
    await ready();
    assert.equal(await clocks(), 0);

    // Interrupt the first session read, then both startup reads and Reset.
    // In the latter case Reset must wait for an explicit retry after recovery.
    for (const persistent of [false, true]) {
      await click("play");
      await waitForGuest(page, async () => (await import("./app.js")).emulator.state.frames > 2);
      await click("play");
      await saved();
      assert(await clocks() > 0);
      await page.evaluate(() => { sessionStorage.holdState = "session"; });
      await page.reload();
      await page.waitForFunction(() => Boolean(window.releaseState));
      const playback = page.workers().find(w => w.url().endsWith("/playback-worker.js"));
      await playback.evaluate(persistent => {
        const get = IDBObjectStore.prototype.get;
        self.restoreReads = () => { IDBObjectStore.prototype.get = get; };
        IDBObjectStore.prototype.get = function (key) {
          if (this.name === "states" && key === "session") {
            if (!persistent) self.restoreReads();
            throw new Error("Interrupted session read");
          }
          return get.call(this, key);
        };
      }, persistent);
      await page.evaluate(() => window.releaseState());
      await ready();
      assert.match(await page.locator("#state-status").textContent(), /Interrupted session read/);
      assert.equal(await clocks(), 0);
      const discarded = await storedProgress(page);
      await click("restart");
      if (persistent) {
        assert.match(await page.locator("#state-status").textContent(), /Reset cancelled.*Retry/);
        assert.deepEqual(await storedProgress(page), discarded);
        await click("view-debug");
        await click("reset");
        assert.match(await page.locator("#state-status").textContent(), /Reset cancelled.*Retry/);
        assert.deepEqual(await storedProgress(page), discarded);
        await playback.evaluate(() => self.restoreReads());
        await click("reset");
        await click("view-play");
      }
      assert.notEqual((await storedProgress(page)).generation, discarded.generation);
      await page.reload();
      await ready();
      assert.equal(await clocks(), 0);
    }

    // With neither a fallback marker nor a committed tombstone, Reset
    // must preserve the paused machine and its generation for a retry.
    await click("play");
    await waitForGuest(page, async () => (await import("./app.js")).emulator.state.frames > 2);
    await click("play");
    await saved();
    const beforeReset = await clocks();
    const durable = await storedProgress(page);
    await denySessionDiscard(page);
    await click("restart");
    assert.match(await page.locator("#state-status").textContent(), /Reset cancelled.*Retry.*Tombstone denied/);
    assert.equal(await clocks(), beforeReset);
    assert.deepEqual(await storedProgress(page), durable);
    await click("restart");
    assert.notEqual((await storedProgress(page)).generation, durable.generation);
    await page.reload();
    await ready();
    assert.equal(await clocks(), 0);

    // Reopening identical media is a new boot even though the fingerprint
    // is unchanged. Exercise both the file loader and the deferred library.
    for (const fromLibrary of [false, true]) {
      await click("play");
      await waitForGuest(page, async () => (await import("./app.js")).emulator.state.frames > 2);
      await click("play");
      await saved();
      const stopped = await clocks();
      const picture = await screen();
      const previous = await storedProgress(page);
      const replace = async () => {
        await click("disc-choose");
        if (fromLibrary) {
          await page.locator("#disc-list [data-disc-id]").first().click();
        } else {
          const chooser = page.waitForEvent("filechooser");
          await click("disc-open-local");
          await (await chooser).setFiles("web/star-collector.iso");
        }
        await page.waitForFunction(() => !document.getElementById("play").disabled);
        await idle();
      };
      await denySessionDiscard(page);
      await replace();
      assert.match(await page.locator("#state-status").textContent(), /Disc change cancelled.*Retry.*Tombstone denied/);
      assert.equal(await page.locator("#play").textContent(), "Resume");
      assert.equal(await clocks(), stopped);
      assert.equal(await screen(), picture);
      assert.deepEqual(await storedProgress(page), previous);
      await replace();
      assert.equal(await page.locator("#play").textContent(), "Play");
      assert.notEqual((await storedProgress(page)).generation, previous.generation);
      if (!fromLibrary) assert.equal(await clocks(), 0);
      await page.reload();
      await ready();
      assert.equal(await clocks(), 0);
      assert.equal(await page.locator("#play").textContent(), "Play");
    }

    // A second owner commits new native data while the manual picker is
    // open. Neither an explicit Load nor automatic resume can overwrite it.
    await click("play");
    await waitForGuest(page, async () => (await import("./app.js")).emulator.state.frames > 2);
    await click("play");
    const stopped = await clocks();
    await click("states");
    // Fill the shared store before this disc becomes unavailable.
    for (let i = 1; i < 16; i++) {
      await page.locator("#state-list input").first().check();
      await click("state-save");
    }
    assert.equal(await rows.count(), 16);
    await rows.last().click();
    await page.evaluate(async () => {
      const { ConsoleSaves } = await import("./console-saves.js");
      const { default: init, Emulator } = await import("./pkg/saturn_rust.js");
      await init();
      const other = new ConsoleSaves(new Emulator(), () => {});
      await other.restore();
      await other.replace(0, new Uint8Array(32768).fill(73));
      other.db.close();
      other.machine.free();
    });
    page.once("dialog", dialog => dialog.accept());
    await click("state-load");
    assert.match(await page.locator("#state-message").textContent(), /another tab/);
    assert.equal(await clocks(), stopped);
    await page.reload();
    await ready();
    assert.match(await page.locator("#state-status").textContent(), /changed/);
    assert.equal(await clocks(), 0);
    assert.equal(await page.evaluate(async () => (await (await import("./app.js")).emulator.export_backup_ram())[0]), 73);
    await page.evaluate(async () => {
      const library = await import("./disc-library.js");
      await library.removeDiscCopy((await library.selectedDisc()).id);
    });
    await page.reload();
    await ready();
    assert.match(await page.locator("#state-status").textContent(), /Media/);
    assert.equal(await clocks(), 0);
    await click("states");
    const others = page.locator("#state-other-list");
    assert(await page.locator("#state-current").isHidden());
    assert(await others.isVisible());
    assert.equal(await others.locator("canvas").count(), 16);
    await click("state-close");

    await page.locator("#disc").setInputFiles("web/prism-courier.iso");
    await waitForLoadedDisc(page);
    await click("play");
    await waitForGuest(page, async () => (await import("./app.js")).emulator.state.frames > 2);
    await click("play");
    await click("states");
    await click("state-save");
    assert.match(await page.locator("#state-message").textContent(), /16 states stored/);
    assert.equal(await rows.count(), 0);
    assert(await page.locator("#state-load").isDisabled());
    await page.locator("#state-other summary").click();
    const full = await storedProgress(page);
    const oldest = full.manual.at(-1)[0];
    const useOldest = action => page.evaluate(async ({ action, id }) =>
      (await import("./app.js")).emulator.saveState(action, { id }), { action, id: oldest });
    await assert.rejects(useOldest("load"), /Select the matching disc/);
    await assert.rejects(useOldest("save"), /Cannot overwrite/);
    const backup = page.waitForEvent("download");
    await others.getByRole("button", { name: "Export" }).last().click();
    await idle();
    assert(bytes.equals(await readFile(await (await backup).path())));
    const removeOldest = async accept => {
      page.once("dialog", dialog => accept ? dialog.accept() : dialog.dismiss());
      await others.getByRole("button", { name: "Delete" }).last().click();
      await idle();
    };
    await removeOldest(false);
    assert.deepEqual(await storedProgress(page), full);
    await removeOldest(true);
    assert.deepEqual((await storedProgress(page)).manual, full.manual.slice(0, -1));
    await click("state-save");
    assert.equal(await rows.count(), 1);
    const prism = page.waitForEvent("download");
    await click("state-export");
    const prismPath = await (await prism).path();
    await input.setInputFiles(prismPath);
    await idle();
    assert.match(await page.locator("#state-message").textContent(), /16 states stored/);
    await removeOldest(true);
    assert(await page.locator("#state-list input").last().isChecked());
    await input.setInputFiles(prismPath);
    await idle();
    assert.equal(await rows.count(), 2);
    assert.equal(await others.locator("canvas").count(), 14);
    const prismClocks = await clocks();
    await click("state-close");

    // Cold selection must allow an explicit Load before the first Play.
    for (const name of ["star-collector.iso", "prism-courier.iso"]) {
      await page.locator("#disc").setInputFiles("web/" + name);
      await page.waitForFunction(name => document.querySelector("#disc-selection").textContent === name, name);
      await waitForLoadedDisc(page);
    }
    assert.equal(await clocks(), 0);
    assert(await page.locator("#states").isEnabled());
    await click("states");
    assert.equal(await rows.count(), 2);
    await rows.last().click();
    page.once("dialog", dialog => dialog.accept());
    await click("state-load");
    assert.equal(await clocks(), prismClocks);
    assert.equal(await page.locator("#play").textContent(), "Resume");
    assert.deepEqual(errors, []);
  } catch (error) {
    console.error(errors, await page.evaluate(() => ["error", "state-status", "state-message", "player-status"].map(id => document.getElementById(id)?.textContent)));
    throw error;
  } finally { await context.close(); }
}
