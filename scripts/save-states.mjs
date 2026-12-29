import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { waitForLoadedDisc, waitForGuest } from "./browser-transport.mjs";
import { backupIncrementGuest, bios } from "./console-saves.mjs";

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
  assert.equal(board.toString("ascii", 0, 8), "SRMACH06");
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

// SRVIDE02 begins with line (u16), fields (u64), phase (u32), PLL,
// PAL, TVMD (u16) and line rendering. Leave the field count unchanged.
function mismatchedVideo(bytes, offset) {
  const copy = Buffer.from(bytes);
  const renderer = copy.subarray(12 + copy.readUInt32BE(8), -32);
  assert.equal(renderer.toString("ascii", 0, 8), "SRVIDE02");
  assert.equal(renderer[40 + 15], 0); // NTSC
  renderer[40 + offset] ^= 1;
  renderer.writeUInt32LE(crc32(renderer.subarray(0, -4)), renderer.length - 4);
  createHash("sha256").update(copy.subarray(0, -32)).digest().copy(copy, copy.length - 32);
  return copy;
}

// Remove the completed RGBA vector from an otherwise valid SRVIDE02 record.
// Repair both integrity checks so the device validator must reject the shape.
function emptyFrame(bytes, width, height) {
  const start = 12 + bytes.readUInt32BE(8);
  const renderer = bytes.subarray(start, -32);
  assert.equal(renderer.toString("ascii", 0, 8), "SRVIDE02");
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

// Inspect the durable pair independently of the Worker's command queue,
// which may be blocked on a deliberately unfinished checkpoint.
async function resumePair(page) {
  return page.evaluate(async () => {
    const read = request => new Promise((resolve, reject) => {
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const db = await read(indexedDB.open("saturn-rust-console"));
    try {
      const tx = db.transaction(["battery", "states"]);
      const battery = tx.objectStore("battery");
      const [head, clock, internal, session] = await Promise.all([
        read(battery.get("head")), read(battery.get("smpc")), read(battery.get("internal")),
        read(tx.objectStore("states").get("session")),
      ]);
      const { generation, playing, blob } = session;
      const boardSize = new DataView(await blob.slice(8, 12).arrayBuffer()).getUint32(0);
      const start = 12 + boardSize + 42; // SRVIDE02 field count
      const frames = Number(new DataView(await blob.slice(start, start + 8).arrayBuffer()).getBigUint64(0, true));
      return { generation, playing, frames, token: head.token, clock: [...clock], internal: internal?.[0] };
    } finally { db.close(); }
  });
}

// Run the guest during the hash, then force the ordinary one-second poll
// across its RTC deadline before allowing the session transaction to start.
async function captureRace(page, dirty) {
  const worker = page.workers().find(w => w.url().endsWith("/playback-worker.js"));
  await worker.evaluate(async dirty => {
    const { ConsoleSaves } = await import(new URL("./console-saves.js", location.href));
    const { flush, poll } = ConsoleSaves.prototype;
    ConsoleSaves.prototype.flush = async function (...args) {
      await flush.apply(this, args);
      ConsoleSaves.prototype.flush = flush;
      // Control the native timer until the test has observed the commit.
      ConsoleSaves.prototype.poll = () => {};
      const digest = crypto.subtle.digest.bind(crypto.subtle);
      crypto.subtle.digest = async (...args) => {
        crypto.subtle.digest = digest;
        const frame = this.machine.frames();
        const before = dirty && this.machine.export_backup_ram()[0];
        const deadline = performance.now() + 5000;
        while (this.machine.frames() === frame || (dirty && this.machine.export_backup_ram()[0] === before)) {
          if (performance.now() > deadline) throw new Error("Guest did not advance during hashing");
          await new Promise(resolve => setTimeout(resolve, 10));
        }
        this.lastCheckpoint = -Infinity;
        poll.call(this);
        await this.saving;
        if (this.error) throw this.error;
        self.polledToken = this.head.token;
        return digest(...args);
      };
    };
  }, dirty);
  const outcome = await page.evaluate(async () => {
    const { emulator } = await import("./app.js");
    const session = await emulator.saveState("session");
    await emulator.play();
    try {
      await emulator.saveState("checkpoint", { session: { ...session, generation: crypto.randomUUID(), playing: true } });
      return "saved";
    } catch (error) { return error.message; }
    finally { await emulator.client.inspect(); }
  });
  const pair = await resumePair(page);
  assert.equal(pair.token, await worker.evaluate(() => self.polledToken));
  if (dirty) assert.match(outcome, /changed during capture/);
  else {
    assert.equal(outcome, "saved");
    assert.deepEqual(await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      await emulator.saveState("resume");
      return [...await emulator.export_smpc_battery()];
    }), pair.clock, "Restore must not rewind the newer native RTC");
  }
  // Simulate process loss without giving the UI a second chance to save.
  await page.evaluate(async () => (await import("./app.js")).emulator.free());
  return pair;
}

async function dirtyResume(browser, base) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    const ready = () => page.waitForFunction(() => !document.querySelector("#backup-controls").disabled);
    await page.goto(base);
    await ready();
    const buffer = backupIncrementGuest();
    buffer.writeUInt16BE(0xaffb, 0x208); // Keep incrementing the shared byte during playback.
    await page.locator("#bios").setInputFiles({ name: "writer.bin", mimeType: "application/octet-stream", buffer });
    await page.locator("#play").click();
    await waitForGuest(page, async () => (await import("./app.js")).emulator.state.frames > 2);
    await page.locator("#play").click();
    const prior = await resumePair(page);
    const newer = await captureRace(page, true);
    assert.equal(newer.generation, prior.generation);
    assert.notEqual(newer.token, prior.token);
    await page.reload();
    await ready();
    assert.match(await page.locator("#state-status").textContent(), /Console saves changed/);
    assert.deepEqual(await resumePair(page), newer);
    assert.equal(await page.evaluate(async () => (await (await import("./app.js")).emulator.export_backup_ram())[0]), newer.internal);
  } finally { await context.close(); }
}

async function rtcResume(browser, base) {
  const context = await browser.newContext({ serviceWorkers: "allow" });
  try {
    await context.addInitScript(() => {
      const post = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (data, ...args) {
        if (data.command === "state" && data.action === "checkpoint") {
          window.departureIntents?.push(data.session.playing);
        }
        if (data.command === "state" && data.action === "resume") {
          this.addEventListener("message", ({ data: reply }) => {
            if (reply.id === data.id) window.restoredFrame = reply.result?.view.frames;
          });
        }
        return post.call(this, data, ...args);
      };
    });
    let page = await context.newPage();
    const ready = () => page.waitForFunction(() => !document.querySelector("#backup-controls").disabled);
    const worker = () => page.workers().find(w => w.url().endsWith("/playback-worker.js"));
    const restored = async prior => {
      await ready();
      assert.equal(await page.locator("#state-status").textContent(), "Session restored.");
      assert.equal(await page.evaluate(() => window.restoredFrame), prior.frames);
      assert.equal(await page.locator("#play").textContent(), prior.playing ? "Pause" : "Resume");
      assert.equal(await page.locator("#disc-selection").textContent(), "star-collector.iso");
    };
    await page.goto(base);
    // The first visit reloads itself once into the isolated page.
    await page.waitForFunction(() => crossOriginIsolated);
    await ready();
    await page.locator("#disc").setInputFiles("web/star-collector.iso");
    await waitForLoadedDisc(page);
    await page.evaluate(async () => { await navigator.serviceWorker.ready; });
    await page.locator("#play").click();
    await waitForGuest(page, async () => (await (await import("./app.js")).emulator.saveState("session"))?.playing);
    const prior = await resumePair(page);
    assert(prior.frames > 0);
    await waitForGuest(page, async frame => (await import("./app.js")).emulator.state.frames > frame + 2, prior.frames);
    await worker().evaluate(() => {
      self.hashStarted = new Promise(resolve => {
        crypto.subtle.digest = () => { resolve(); return new Promise(() => {}); };
      });
    });
    await page.evaluate(() => window.dispatchEvent(new Event("pagehide")));
    await worker().evaluate(() => self.hashStarted);
    const interrupted = await resumePair(page);
    assert.equal(interrupted.generation, prior.generation);
    assert.notEqual(interrupted.token, prior.token);
    assert.notDeepEqual(interrupted.clock, prior.clock);
    await page.close();
    await context.setOffline(true);
    page = await context.newPage();
    await page.goto(base);
    await restored(prior);
    assert.deepEqual(await resumePair(page), interrupted);
    await page.locator("#play").click();
    await page.waitForFunction(() => document.querySelector("#main").getAttribute("aria-busy") === "false");
    const paused = await resumePair(page);
    assert(!paused.playing && paused.frames > prior.frames);
    await page.reload();
    await restored(paused);
    const running = await captureRace(page, false);
    assert.notEqual(running.generation, paused.generation);
    await page.reload();
    await restored(running);
    assert.deepEqual(await resumePair(page), running);

    // A back/forward cache departure can deliver pagehide before the
    // document becomes hidden. Both events describe one running session.
    await page.evaluate(() => {
      window.departureIntents = [];
      window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true }));
      Object.defineProperty(document, "hidden", { configurable: true, value: true });
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await page.waitForFunction(() => document.querySelector("#main").getAttribute("aria-busy") === "false");
    assert.deepEqual(await page.evaluate(() => window.departureIntents), [true]);
    const departure = await resumePair(page);
    assert(departure.playing && departure.generation !== running.generation);
    await page.evaluate(() => {
      delete document.hidden;
      document.dispatchEvent(new Event("visibilitychange"));
      window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true }));
    });
    await page.waitForFunction(() => document.querySelector("#play").textContent === "Pause");
    // Keep the reload from committing another checkpoint over the one under test.
    await page.evaluate(async () => (await import("./app.js")).emulator.free());
    await page.reload();
    await restored(departure);

    // A completed visibility checkpoint retains running intent. Importing
    // even our own clock file afterwards is an explicit replacement.
    await page.evaluate(() => {
      Object.defineProperty(document, "hidden", { value: true });
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await waitForGuest(page, async generation => {
      const { emulator } = await import("./app.js");
      return (await emulator.saveState("session")).generation !== generation;
    }, departure.generation);
    const hidden = await resumePair(page);
    assert(hidden.playing && hidden.frames >= departure.frames);
    await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      await emulator.import_battery_recovery(await emulator.export_battery_recovery());
    });
    const imported = await resumePair(page);
    assert.notEqual(imported.token, hidden.token);
    await page.reload();
    await ready();
    assert.match(await page.locator("#state-status").textContent(), /Console saves changed/);
    assert.deepEqual(await resumePair(page), imported);

    // Corrupt just the stored envelope, leaving native progress intact.
    await page.evaluate(async () => {
      await new Promise((resolve, reject) => {
        const open = indexedDB.open("saturn-rust-console");
        open.onerror = () => reject(open.error);
        open.onsuccess = () => {
          const tx = open.result.transaction("states", "readwrite");
          const store = tx.objectStore("states");
          const request = store.get("session");
          request.onsuccess = () => {
            const session = request.result;
            store.put({ ...session, blob: session.blob.slice(0, -1) }, "session");
          };
          tx.oncomplete = () => { open.result.close(); resolve(); };
          tx.onabort = () => reject(tx.error);
        };
      });
    });
    await page.reload();
    await ready();
    assert.match(await page.locator("#state-status").textContent(), /Damaged Saturn state/);
    assert.deepEqual(await resumePair(page), imported);
  } finally { await context.close(); }
}

async function failNextManualSave(worker, message) {
  await worker.evaluate(message => {
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (value, key) {
      if (this.name === "states" && key.startsWith("manual/")) {
        IDBObjectStore.prototype.put = put;
        throw new DOMException(message, "QuotaExceededError");
      }
      return put.call(this, value, key);
    };
  }, message);
}

async function compactSaveFailure(browser, base) {
  const context = await browser.newContext({
    viewport: { width: 480, height: 240 }, isMobile: true, hasTouch: true, serviceWorkers: "block",
  });
  try {
    const page = await context.newPage();
    const cdp = await context.newCDPSession(page);
    await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets: { top: 14, left: 44, right: 44, bottom: 20 } });
    await page.goto(base);
    await page.waitForFunction(() => !document.querySelector("#backup-controls").disabled);
    await page.locator("#disc").setInputFiles("web/star-collector.iso");
    await waitForLoadedDisc(page);
    await page.locator("#more").tap();
    await page.locator("#states").tap();
    const worker = page.workers().find(w => w.url().endsWith("/playback-worker.js"));
    const save = page.locator("#state-save");
    const picker = page.locator("#state-picker");
    const message = page.locator("#state-message");
    const failSave = async () => {
      await failNextManualSave(worker, "Quota exhausted. " + "Storage is full. ".repeat(40));
      await save.tap({ timeout: 5000 });
      await message.filter({ hasText: /Quota exhausted.*Check local storage and retry/ }).waitFor();
      const error = await message.boundingBox(), dialog = await picker.boundingBox();
      assert(error.height > dialog.height, "The quota error exceeds the dialog height");
      assert(error.y >= dialog.y && error.y < dialog.y + dialog.height, "The start of the error is in view");
    };
    await failSave();
    await save.tap({ timeout: 5000 });
    await message.filter({ hasText: "State saved locally." }).waitFor();
    assert.equal(await page.locator("#state-list canvas").count(), 1);
    await failSave();
    await page.locator("#state-close").tap({ timeout: 5000 });
    await picker.waitFor({ state: "hidden" });
  } finally { await context.close(); }
}

export async function saveStates(browser, base) {
  await compactSaveFailure(browser, base);
  await rtcResume(browser, base);
  await dirtyResume(browser, base);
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
  const saved = async () => {
    assert.equal((await resumePair(page)).playing, false);
    assert.doesNotMatch(await page.locator("#state-status").textContent(), /saved locally/);
  };
  await page.addInitScript(() => {
    window.persistenceRequests = 0;
    navigator.storage.persisted = async () => false;
    navigator.storage.persist = async () => {
      window.persistenceRequests++;
      return false;
    };
  });
  const requests = () => page.evaluate(() => window.persistenceRequests);
  try {
    await page.goto(base);
    // The first visit reloads itself once into the isolated page.
    await page.waitForFunction(() => crossOriginIsolated);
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
    // Restore paused so Save is the first storage action on this page.
    await page.reload();
    await ready();
    // Let the restore confirmation expire before checking for a duplicate save toast.
    await page.waitForFunction(() => !document.querySelector("#state-status").textContent, null, { timeout: 4000 });
    await click("states");
    assert.equal(await requests(), 0);
    await click("state-save");
    assert.equal(await requests(), 1, "Manual Save requests persistence");
    assert.equal(await rows.count(), 1, await page.locator("#state-message").textContent());
    assert.equal(await page.locator("#state-message").textContent(), "State saved locally.");
    assert.equal(await page.locator("#state-status").textContent(), "");
    await page.waitForFunction(() => !document.querySelector("#state-message").textContent, null, { timeout: 4000 });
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
    await failNextManualSave(worker, "Quota exhausted");
    await click("state-save");
    assert.match(await page.locator("#state-message").textContent(), /Quota.*Check local storage and retry/);
    await click("state-save");
    assert.equal(await rows.count(), 1);
    const exported = page.waitForEvent("download");
    await click("state-export");
    const path = await (await exported).path();
    const screen = () => page.locator("#screen").evaluate(canvas => canvas.toDataURL());
    const savedScreen = await screen();
    const [width, height] = await page.locator("#screen").evaluate(canvas => [canvas.width, canvas.height]);
    const bytes = await readFile(path);
    await page.locator("#state-import").setInputFiles(path);
    await idle();
    assert.equal(await rows.count(), 2);
    assert.equal(await requests(), 1, "Save retries and imports share the first attempt");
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
    const paused = await resumePair(page);
    assert.deepEqual(await rtc(), paused.clock);
    await page.waitForFunction(() => document.querySelector("#offline-status").textContent === "Ready for offline use.");
    await context.setOffline(true);
    await page.reload();
    await ready();
    assert.equal(await clocks(), later, await page.locator("#state-status").textContent());
    assert.equal(await page.locator("#play").textContent(), "Resume");
    assert(await page.locator("#sync-startup").isChecked());
    assert.deepEqual(await rtc(), paused.clock, "Offline automatic resume kept the committed RTC");
    assert.equal(await page.locator("#state-status").textContent(), "Session restored.");
    await page.waitForFunction(() => !document.querySelector("#state-status").textContent, null, { timeout: 4000 });
    await click("states");
    assert(await page.locator("#state-list label").last().locator("input").isChecked());
    assert.equal(await requests(), 0);
    await input.setInputFiles({ name: "broken.srs", mimeType: "application/octet-stream", buffer: Buffer.alloc(80) });
    await idle();
    assert.equal(await requests(), 1, "Import requests persistence even offline");
    assert.match(await page.locator("#state-message").textContent(), /invalid/i);
    assert.equal(await rows.count(), 1);
    await click("state-close");
    await page.goto(base + "?timing=exact");
    await ready();
    assert.equal(await clocks(), 0);
    assert.match(await page.locator("#state-status").textContent(), /Resume unavailable.*timing changed/);
    await page.waitForFunction(() => !document.querySelector("#state-status").textContent, null, { timeout: 6500 });
    await click("more");
    assert(await page.locator("#resume-details").isVisible());
    assert.match(await page.locator("#resume-details").textContent(), /timing changed.*Use Play/);
    await page.keyboard.press("Escape");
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
    // Fail two pause writes. The same failure must not reappear once dismissed,
    // and the next running checkpoint must retire the warning silently.
    await page.workers().find(w => w.url().endsWith("/playback-worker.js")).evaluate(() => {
      const put = IDBObjectStore.prototype.put;
      let remaining = 2;
      IDBObjectStore.prototype.put = function (value, key) {
        if (this.name === "states" && key === "session" && value.blob) {
          if (!--remaining) IDBObjectStore.prototype.put = put;
          throw new Error("Checkpoint quota exceeded");
        }
        return put.call(this, value, key);
      };
    });
    const generation = (await resumePair(page)).generation;
    for (const first of [true, false]) {
      await click("play");
      await click("play");
      assert.equal((await resumePair(page)).generation, generation);
      assert.match(await page.locator("#resume-details").textContent(), /Checkpoint quota exceeded/);
      if (first) {
        assert.match(await page.locator("#state-status").textContent(), /Resume unavailable.*quota/);
        await page.waitForFunction(() => !document.querySelector("#state-status").textContent, null, { timeout: 6500 });
      } else assert.equal(await page.locator("#state-status").textContent(), "");
    }
    await click("play");
    await waitForGuest(page, async later => (await import("./app.js")).emulator.state.clocks > later, later);
    // Wait for a periodic checkpoint with running intent, then reload offline.
    await waitForGuest(page, async () => {
      const { emulator } = await import("./app.js");
      return (await emulator.saveState("session"))?.playing;
    });
    assert.equal(await requests(), 1, "No repeated requests during gameplay or checkpoints");
    assert.equal(await page.locator("#resume-details").textContent(), "");
    assert.equal(await page.locator("#state-status").textContent(), "");
    await page.reload();
    await ready();
    assert.equal(await page.locator("#play").textContent(), "Pause");
    assert(await page.getByRole("button", { name: "Start sound" }).isVisible());
    await click("states");
    await click("state-close");
    await page.waitForFunction(() => document.querySelector("#play").textContent === "Pause");
    assert.equal(await requests(), 0, "Automatic resume and checkpointing do not request persistence");
    assert(await page.getByRole("button", { name: "Start sound" }).isVisible());
    await click("states");
    assert(await page.locator("#state-list label").last().locator("input").isChecked());
    page.once("dialog", dialog => dialog.accept());
    await click("state-load");
    await page.waitForFunction(() => document.querySelector("#play").textContent === "Pause");
    await waitForGuest(page, async at => (await import("./app.js")).emulator.state.clocks > at, at);
    assert(await page.getByRole("button", { name: "Start sound" }).isVisible());
    await click("screen");
    await waitForGuest(page, async () => {
      const { audio } = await import("./app.js");
      return audio.context?.state === "running" && audio.stats.rendered > 0;
    });
    assert.equal(await page.locator("#mute").getAttribute("aria-pressed"), "false");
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
