// Production Worker, original guest saves and local IndexedDB transactions.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { waitForGuest, waitForLoadedDisc } from "./browser-transport.mjs";

const TRACE = 0x06024000;
const BIOS_TRACE = 0x06028000;
const filename = (name, buffer) => ({ name, mimeType: "application/octet-stream", buffer });
const checksum = bytes => createHash("sha256").update(bytes).digest("hex");
const text = (page, id) => page.locator("#" + id).textContent();
const settings = page => page.locator("#settings > summary");
const ready = page => page.waitForFunction(() => !document.getElementById("controls").disabled);
const standby = page => page.waitForFunction(() => document.getElementById("main").getAttribute("aria-busy") === "false");
const status = (page, from) => page.waitForFunction(from => document.getElementById("save-storage-status").textContent.startsWith(from), from);
const savedStatus = "A saved copy is available locally.";

async function useHostClock(context, url, now) {
  const source = await readFile("web/playback-worker.js", "utf8");
  await context.route(url + "playback-worker.js", route => route.fulfill({
    contentType: "text/javascript", body: `self.testHostTime = ${now()}; Date.now = () => self.testHostTime;\n${source}`,
  }));
}

export function backupIncrementGuest() {
  const rom = Buffer.alloc(524288);
  rom.writeUInt32BE(0x200, 0); // Original reset-vector guest.
  rom.writeUInt32BE(0x060FF000, 4);
  // Load the backup address, read a byte, increment it, write it back and loop.
  [0xD107, 0x6010, 0x7001, 0x2100, 0xAFFE, 0x0009].forEach((word, i) => rom.writeUInt16BE(word, 0x200 + i * 2));
  rom.writeUInt32BE(0x20180001, 0x220);
  return rom;
}

async function openRecovery(page, warning) {
  const advanced = page.locator("#settings");
  assert.equal(await advanced.evaluate(details => details.open), false);
  await page.locator("#more").press("Enter");
  assert(await page.locator("#save-details").isVisible());
  assert.match(await text(page, "save-details"), warning);
  // The recovery shortcut opens Advanced before its queued toggle starts the pause.
  await advanced.evaluate(details => {
    window.recoveryAdvancedOpened = false;
    function opened() {
      if (!details.open) return;
      window.recoveryAdvancedOpened = true;
      details.removeEventListener("toggle", opened);
    }
    details.addEventListener("toggle", opened);
  });
  await page.getByRole("button", { name: "Open Save management" }).focus();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => window.recoveryAdvancedOpened);
  await standby(page);
  assert.equal(await page.evaluate(() => document.activeElement.id), "backup-controls");
}

function guestWords(page, address, count) {
  return page.evaluate(async ({ address, count }) => {
    const { emulator } = await import("./app.js");
    return Promise.all(Array.from({ length: count }, (_, i) => emulator.read_long(address + i * 4)));
  }, { address, count });
}

async function playUntil(page, address) {
  await page.locator("#play").click();
  await waitForDone(page, address);
  await page.locator("#play").click();
}

function waitForDone(page, address) {
  return waitForGuest(page, async address => {
    const { emulator } = await import("./app.js");
    await new Promise(resolve => setTimeout(resolve, 100));
    return (await emulator.read_long(address)) === 0x600D;
  }, address, { timeout: 120000 });
}

function digests(page) {
  return page.evaluate(async () => {
    const { emulator } = await import("./app.js");
    const bytes = await Promise.all([emulator.export_backup_ram(), emulator.export_cartridge_backup_ram()]);
    return Promise.all(bytes.map(async image => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", image)),
      byte => byte.toString(16).padStart(2, "0")).join("")));
  });
}

async function download(page, id) {
  const downloaded = page.waitForEvent("download");
  await page.locator("#" + id).click();
  const file = await downloaded;
  return [file.suggestedFilename(), await readFile(await file.path())];
}

function clockSettings(page) {
  return page.evaluate(async () => {
    const { emulator } = await import("./app.js");
    const bytes = await emulator.export_smpc_battery();
    return [...bytes.slice(0, 2), ...bytes.slice(7, 12)];
  });
}

function injectSoundResetFailure(resetsUntilFailure) {
  const postMessage = Worker.prototype.postMessage;
  Worker.prototype.postMessage = function (message, ...args) {
    if (message.type !== "reset" || --resetsUntilFailure !== 0) return postMessage.call(this, message, ...args);
    Worker.prototype.postMessage = postMessage;
    // Reject only the Sound Worker's reset acknowledgement.
    queueMicrotask(() => this.dispatchEvent(new MessageEvent("message", {
      data: { type: "error", message: "Test Sound Worker reset failure" },
    })));
  };
}

async function failNextSoundReset(worker) {
  await worker.evaluate(injectSoundResetFailure, 1);
}

async function failNextVideoFrame(worker, duringPlayback) {
  await worker.evaluate(duringPlayback => {
    const postMessage = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, ...args) {
      if (message.type !== "frame" || Boolean(message.presentation) !== duringPlayback) {
        return postMessage.call(this, message, ...args);
      }
      Worker.prototype.postMessage = postMessage;
      queueMicrotask(() => this.dispatchEvent(new MessageEvent("message", {
        data: { type: "error", message: "Test Video Worker failure" },
      })));
    };
  }, duringPlayback);
}

async function replacementAfterSoundFailure(browser, url) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    const internal = Buffer.alloc(32768, 0x55);
    const cartridge = Buffer.alloc(524288, 0xA5);
    const clearCartridge = Buffer.alloc(524288);
    const load = async () => {
      await ready(page);
      await settings(page).click();
      await standby(page);
    };
    await page.goto(url);
    await load();
    await page.locator("#cartridge-backup-import").setInputFiles(filename("power-memory.bin", cartridge));
    await page.waitForFunction(() => document.getElementById("cartridge-backup-status").textContent.startsWith("Imported"));
    assert.deepEqual(await digests(page), [checksum(Buffer.alloc(32768)), checksum(cartridge)]);

    for (const clear of [false, true]) {
      await page.locator("#bios").setInputFiles(filename("backup-transport-probe.bin", backupIncrementGuest()));
      await page.waitForFunction(() => !document.getElementById("play").disabled);
      const worker = page.workers().find(worker => worker.url() === url + "playback-worker.js");
      assert(worker);
      await failNextSoundReset(worker);
      if (clear) {
        await page.locator("#cartridge-backup-clear").click();
        await page.getByRole("button", { name: "Erase all saves" }).click();
      } else {
        await page.locator("#backup-import").setInputFiles(filename("internal.bin", internal));
      }
      const id = clear ? "cartridge-backup-status" : "backup-status";
      await page.waitForFunction(id => /Test Sound Worker reset failure/.test(document.getElementById(id).textContent), id);
      await status(page, savedStatus);
      await standby(page);
      const expected = [checksum(internal), checksum(clear ? clearCartridge : cartridge)];
      assert.deepEqual(await digests(page), expected);
      assert.match(await text(page, id), clear ? /^Cleared backup cartridge\./ : /^Imported 32768 backup bytes\./);
      assert.match(await text(page, id), /Reset to boot/);
      assert.equal(await text(page, "player-status"), "Reset required");
      assert.equal(await page.locator("#play").isDisabled(), true);
      assert.equal(await page.locator("#run").isDisabled(), true);
      assert.equal(await page.locator("#restart").isEnabled(), true);
      await page.reload();
      await load();
      assert.deepEqual(await digests(page), expected);
    }
  } finally { await context.close(); }
}

async function cartridgeAfterSoundFailure(browser, url) {
  const context = await browser.newContext();
  try {
    const workerUrl = url + "playback-worker.js";
    const page = await context.newPage();
    const cartridge = Buffer.alloc(524288, 0xA5);
    const selector = page.getByRole("combobox", { name: "Cartridge" });
    const soundError = () => page.waitForFunction(() =>
      document.getElementById("error").textContent.includes("Test Sound Worker reset failure"));
    const installedSlot = () => page.evaluate(async () => (await import("./app.js")).emulator.cartridge());
    await page.goto(url);
    await ready(page);
    await settings(page).click();
    await page.locator("#cartridge-backup-import").setInputFiles(filename("power-memory.bin", cartridge));
    await page.waitForFunction(() => document.getElementById("cartridge-backup-status").textContent.startsWith("Imported"));
    await status(page, savedStatus);
    assert.equal(await selector.inputValue(), "0");

    const worker = page.workers().find(worker => worker.url() === workerUrl);
    assert(worker);
    // The UI first clears execution with the empty BIOS reset.
    await worker.evaluate(injectSoundResetFailure, 2);
    await selector.selectOption("1");
    await soundError();
    await standby(page);
    assert.equal(await installedSlot(), 1);
    assert.equal(await selector.inputValue(), "1", "The selector reflects the installed cartridge after a Sound reset failure");
    assert.equal(await page.evaluate(() => localStorage.getItem("saturn-rust-cartridge")), "1");
    assert.equal(await page.locator("#play").isDisabled(), true);

    const source = await readFile("web/playback-worker.js", "utf8");
    await context.route(workerUrl, route => route.fulfill({
      contentType: "text/javascript", body: `(${injectSoundResetFailure})(1);\n${source}`,
    }));
    await page.reload();
    await soundError();
    assert.equal(await page.locator("#cartridge-backup-export").isEnabled(), true, "Startup keeps Save management enabled");
    await status(page, savedStatus);
    await settings(page).click();
    await standby(page);
    assert.equal(await selector.inputValue(), "1");
    assert.equal(await installedSlot(), 1);
    const [name, exported] = await download(page, "cartridge-backup-export");
    assert.equal(name, "saturn-power-memory.bin");
    assert.deepEqual(exported, cartridge, "Startup still restores and exports the saved Power Memory image");
  } finally { await context.close(); }
}

async function importAcrossReset(browser, url) {
  const context = await browser.newContext();
  try {
    // Target the import's write receipt, independent of pause checkpoints.
    await useHostClock(context, url, () => 100000);
    const page = await context.newPage();
    await page.goto(url);
    await ready(page);
    await page.locator("#view-debug").click();
    await settings(page).click();
    await standby(page);
    const worker = page.workers().find(worker => worker.url() === url + "playback-worker.js");
    assert(worker);
    const committed = Buffer.alloc(32768, 0x55);
    for (const abort of [false, true]) {
      // Let IndexedDB commit or roll back normally. Hold the event handler
      // that informs the Worker of the outcome until Reset is requested.
      await worker.evaluate(abort => {
        const transaction = IDBDatabase.prototype.transaction;
        self.importResultAvailable = new Promise(available => {
          IDBDatabase.prototype.transaction = function (...args) {
            const tx = transaction.apply(this, args);
            if (args[1] !== "readwrite") return tx;
            IDBDatabase.prototype.transaction = transaction;
            const event = abort ? "abort" : "complete";
            Object.defineProperty(tx, "on" + event, {
              set(callback) {
                tx.addEventListener(event, receipt => {
                  self.releaseImportResult = () => callback(receipt);
                  available();
                }, { once: true });
              },
            });
            if (abort) {
              const store = tx.objectStore("battery");
              const put = store.put;
              store.put = function (value, key) {
                if (key === "head") throw new DOMException("Test quota failure", "QuotaExceededError");
                return put.call(this, value, key);
              };
            }
            return tx;
          };
        });
      }, abort);
      const image = abort ? Buffer.alloc(32768, 0xA4) : committed;
      await page.locator("#backup-import").setInputFiles(filename("reset-import.bin", image));
      await worker.evaluate(() => self.importResultAvailable);
      await page.evaluate(() => { document.getElementById("reset").click(); });
      assert.equal(await page.locator("#main").getAttribute("aria-busy"), "true");
      assert.match(await text(page, "backup-status"), /^Importing /);
      assert.equal(await page.locator("#backup-import").isDisabled(), true);
      await worker.evaluate(() => { self.releaseImportResult(); });
      await page.waitForFunction(abort => document.getElementById("backup-status").textContent.startsWith(
        abort ? "Backup unchanged: Error: Test quota failure" : "Imported"), abort);
      await standby(page);
      assert.equal((await digests(page))[0], checksum(committed));
    }
    await page.reload();
    await ready(page);
    assert.equal((await digests(page))[0], checksum(committed));
  } finally { await context.close(); }
}

async function importDuringGuestFormat(browser, url) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    await page.goto(url);
    await ready(page);
    await settings(page).click();
    await page.getByRole("combobox", { name: "Cartridge" }).selectOption("1");
    await standby(page);
    const importImage = async (name, bytes) => {
      await page.locator("#cartridge-backup-import").setInputFiles(filename(name, bytes));
      await page.waitForFunction(() => document.getElementById("cartridge-backup-status").textContent.startsWith("Imported"));
      await status(page, savedStatus);
    };
    await importImage("unformatted.bin", Buffer.alloc(524288, 0xA5));
    const iso = await readFile("tests/fixtures/hle-cartridge-backup.iso");
    await page.locator("#disc").setInputFiles(filename("format-guest.iso", iso));
    await waitForLoadedDisc(page);
    const formatting = await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      for (let i = 0; i < 20; i++) {
        await emulator.run_steps(10000);
        const [first, last] = await Promise.all([emulator.read_long(0x24000000), emulator.read_long(0x240FFFFC)]);
        if (first === 0xFF00FF00 && last === 0xFFA5FFA5) return true;
      }
      return false;
    });
    assert(formatting, "The original HLE guest must have cleared only part of Power Memory");
    const replacement = Buffer.alloc(524288, 0x5A);
    await importImage("replacement.bin", replacement);
    assert.equal((await digests(page))[1], checksum(replacement), "The import was acknowledged before attempting to resume");
    const resumeError = await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      const error = await emulator.run_steps(64).then(() => null, error => error.message);
      await emulator.pause();
      return error;
    });
    assert.equal((await digests(page))[1], checksum(replacement), "The paused BUP_Format must never resume over the imported image");
    assert.match(resumeError, /CPU is stopped/);
    assert.equal(await page.locator("#play").isDisabled(), true);
    assert.equal(await page.locator("#run").isDisabled(), true);
    assert.match(await text(page, "cartridge-backup-status"), /Reset to boot/);
    await page.locator("#view-debug").click();
    await page.locator("#reset").click();
    await waitForLoadedDisc(page);
    assert.equal((await digests(page))[1], checksum(replacement));
    await page.reload();
    await ready(page);
    assert.equal((await digests(page))[1], checksum(replacement), "Reload must restore the imported bytes");
  } finally { await context.close(); }
}

async function startupSyncOverHttp(browser, url) {
  const context = await browser.newContext();
  try {
    // Serve the same local assets under an insecure origin, including the Worker.
    const origin = "http://player.test";
    await context.route(origin + "/**", async route => {
      const local = route.request().url().replace(origin, new URL(url).origin);
      await route.fulfill({ response: await route.fetch({ url: local }) });
    });
    const page = await context.newPage();
    await page.goto(origin + new URL(url).pathname);
    await ready(page);
    assert(await page.evaluate(() => !isSecureContext && !crypto.randomUUID));
    assert(await page.locator("#sync-startup").isChecked());
    await page.locator("#bios").setInputFiles(filename("backup-increment-guest.bin", backupIncrementGuest()));
    await page.locator("#play").click();
    await standby(page);
    assert.match(await text(page, "clock-status"), /Clock synced/);
    const incremented = async () => (await (await import("./app.js")).emulator.export_backup_ram())[0] === 1;
    await waitForGuest(page, incremented);
    await page.locator("#play").click();
    await standby(page);
    assert.equal(await text(page, "save-storage-status"), savedStatus);
    await page.reload();
    await ready(page);
    assert.equal((await clockSettings(page))[2], 1);
    assert(await page.evaluate(incremented), "The guest's native save survived reload without randomUUID");
  } finally { await context.close(); }
}

async function sharedClockPreference(browser, url) {
  const context = await browser.newContext({ serviceWorkers: "block" });
  try {
    await useHostClock(context, url, () => Date.UTC(2024, 5, 1));
    const player = await context.newPage();
    const other = await context.newPage();
    for (const page of [player, other]) {
      await page.goto(url);
      await ready(page);
    }
    const startup = player.locator("#sync-startup");
    const preference = other.locator("#sync-startup");
    const click = async id => { await player.locator("#" + id).click(); await standby(player); };
    await player.locator("#bios").setInputFiles(filename("backup-increment-guest.bin", backupIncrementGuest()));
    await player.waitForFunction(() => !document.querySelector("#play").disabled);
    await settings(other).click();
    await preference.uncheck();
    await click("play");
    await click("play");
    assert.equal(await startup.isChecked(), false);
    assert.equal((await clockSettings(player))[2], 0, "Play honored OFF saved in another tab");

    await settings(player).click();
    await click("view-debug");
    await preference.check();
    await click("reset");
    assert.deepEqual((await clockSettings(player)).slice(0, 3), [0x20, 0x24, 1]);
    await player.workers().find(w => w.url() === url + "playback-worker.js")
      .evaluate(() => { self.testHostTime = Date.UTC(2035, 5, 1); });
    await preference.uncheck();
    await click("reset");
    assert.deepEqual((await clockSettings(player)).slice(0, 3), [0x20, 0x24, 1], "Reset honored the newer OFF");
    assert.equal(await startup.isChecked(), false);

    await player.evaluate(() => {
      const save = Storage.prototype.setItem;
      Storage.prototype.setItem = function (key, value) {
        if (key === "saturn-rust-player") throw new DOMException("Denied", "SecurityError");
        return save.call(this, key, value);
      };
    });
    await startup.check();
    assert.match(await text(player, "clock-preference"), /only applies in this tab/);
    await click("reset");
    assert.deepEqual((await clockSettings(player)).slice(0, 3), [0x20, 0x35, 1], "Reset kept the tab-only ON");
    assert.equal(await other.evaluate(() => JSON.parse(localStorage.getItem("saturn-rust-player")).syncClock), false);
  } finally { await context.close(); }
}

async function localClock(browser, url) {
  const context = await browser.newContext({ timezoneId: "Asia/Tokyo", serviceWorkers: "block" });
  let now = Date.UTC(2024, 1, 28, 15, 0, 0, 500); // Thursday, leap day at 00:00:00.500 locally.
  try {
    await useHostClock(context, url, () => now);
    const page = await context.newPage();
    const startup = page.locator("#sync-startup");
    const preferences = () => page.evaluate(() => JSON.parse(localStorage.getItem("saturn-rust-player")));
    const worker = () => page.workers().find(w => w.url() === url + "playback-worker.js");
    const setTime = async value => {
      now = value;
      await worker().evaluate(time => { self.testHostTime = time; }, value);
    };
    const battery = () => page.evaluate(async () => [...await (await import("./app.js")).emulator.export_smpc_battery()]);
    const reload = async () => { await page.reload(); await ready(page); };
    const setHidden = async hidden => {
      await page.evaluate(hidden => {
        Object.defineProperty(document, "hidden", { configurable: true, value: hidden });
        document.dispatchEvent(new Event("visibilitychange"));
        if (!hidden) delete document.hidden;
      }, hidden);
      await standby(page);
    };
    const click = async id => { await page.locator("#" + id).click(); await standby(page); };
    const open = async () => { await settings(page).click(); await standby(page); };
    const select = async rom => {
      await page.locator("#bios").setInputFiles(filename("clock-probe.bin", rom));
      await page.waitForFunction(() => !document.querySelector("#play").disabled);
    };
    await page.goto(url);
    await ready(page);
    assert(await startup.isChecked());
    const probe = await bios();
    probe.writeUInt32BE(0x1400);
    // Keep executing after INTBACK so the paused guest can resume.
    assert.equal(probe.readUInt16BE(0x162A), 0x001B);
    probe.writeUInt32BE(0xAFFE0009, 0x162A);
    await select(probe);
    assert.equal((await battery())[7], 0, "Selecting firmware alone must not set the clock");
    await playUntil(page, BIOS_TRACE + 21 * 4);
    await standby(page);
    assert.deepEqual(await guestWords(page, BIOS_TRACE + 5 * 4, 10),
      [0xC0, 0x20, 0x24, 0x42, 0x29, 0, 0, 0, 0, 1]);
    const captured = await battery();
    // #377: commit another field of ordinary RTC progression, then lose
    // the newer gameplay checkpoint. The previous complete one remains safe.
    await page.evaluate(async () => (await import("./app.js")).emulator.advanceField());
    const advanced = await battery();
    assert.notDeepEqual(advanced, captured);
    now = Date.UTC(2030, 11, 31, 14, 59, 59);
    await reload();
    assert(await startup.isChecked());
    assert.equal(await text(page, "state-status"), "Session restored.");
    assert.deepEqual(await battery(), advanced, "Resume kept the later RTC without adding offline time");
    // A second paused checkpoint must retain that progress on another reopen.
    const generation = () => page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      return (await emulator.saveState("session")).generation;
    });
    const previous = await generation();
    await setHidden(true);
    assert.notEqual(await generation(), previous);
    assert.doesNotMatch(await text(page, "state-status"), /saved locally/);
    await reload();
    assert.equal(await text(page, "state-status"), "Session restored.");
    assert.deepEqual(await battery(), advanced);
    // Neither entering fullscreen nor a visibility pause/resume may use
    // the new host year. The reset-vector guest never executes SETTIME.
    await click("play");
    await click("fullscreen");
    await page.waitForFunction(() => document.fullscreenElement);
    await click("exit-fullscreen");
    await setHidden(true);
    await setHidden(false);
    await page.waitForFunction(() => document.querySelector("#play").textContent === "Pause");
    await click("play");
    const paused = await battery();
    assert.deepEqual(paused.slice(0, 4), captured.slice(0, 4));
    await open();
    await startup.uncheck();
    assert.deepEqual(await battery(), paused);
    await click("sync-now");
    const synced = await battery();
    assert.deepEqual(synced.slice(0, 8), [0x20, 0x30, 0x2C, 0x31, 0x23, 0x59, 0x59, 1]);
    assert.match(await text(page, "clock-status"), /Clock synced/);
    assert.equal(await text(page, "play"), "Resume");
    now += 1000;
    await reload();
    assert.equal(await startup.isChecked(), false);
    assert.equal((await preferences()).syncClock, false);
    assert.deepEqual(await battery(), synced, "Sync now replaced the paused checkpoint");
    await open();
    await startup.check();
    await reload();
    assert.equal((await preferences()).syncClock, true);
    assert(await startup.isChecked());
    assert.deepEqual(await battery(), synced, "Opting in did not change the resumed clock");
    await open();
    await click("view-debug");
    await click("reset");
    assert.deepEqual((await battery()).slice(0, 8), [0x20, 0x31, 0x31, 1, 0, 0, 0, 1]);
    await setTime(Date.UTC(2032, 1, 28, 15, 0, 0, 500));
    await click("frame");
    assert.deepEqual((await battery()).slice(0, 2), [0x20, 0x31], "Reset already synced this boot");
    await click("sync-now");
    const leap = await battery();
    assert.deepEqual(leap.slice(0, 8), [0x20, 0x32, 0x02, 0x29, 0, 0, 0, 1]);
    assert.equal(Buffer.from(leap).readUInt32BE(12), 13437050);
    await setTime(Date.UTC(10000, 0));
    await click("sync-now");
    assert.match(await text(page, "clock-status"), /Clock unchanged/);
    assert.deepEqual(await battery(), leap);

    // Upgrade an existing guest-set console without a player preference.
    await setTime(Date.UTC(2032, 2, 1));
    await startup.uncheck();
    await select(await bios());
    await playUntil(page, BIOS_TRACE + 42 * 4);
    await standby(page);
    await click("reset");
    const manual = await battery();
    assert.deepEqual(manual.slice(0, 4), [0x20, 0x24, 0x32, 0x29]);
    await page.evaluate(() => localStorage.setItem("saturn-rust-player", JSON.stringify({ muted: true })));
    now += 2000;
    await reload();
    assert(await startup.isChecked(), "An initialized clock defaults to sync after upgrade");
    assert.deepEqual((await battery()).slice(0, 6), [0x20, 0x24, 0x43, 1, 0, 0]);
    await open();
    await select(probe);
    await page.locator("#disc").setInputFiles("web/star-collector.iso");
    await page.waitForFunction(() => document.querySelector("#disc-state").textContent === "Loaded locally"
      && !document.querySelector("#play").disabled);
    await playUntil(page, BIOS_TRACE + 21 * 4);
    await standby(page);
    const report = await guestWords(page, BIOS_TRACE + 5 * 4, 16);
    assert.deepEqual(report.slice(0, 8), [0xC0, 0x20, 0x32, 0x13, 1, 9, 0, 2]);
    assert.deepEqual(report.slice(12), [0x12, 0x34, 0x56, 0x78]);
    await click("view-debug");
    await setTime(Date.UTC(2032, 2, 1, 15, 12, 34));
    await click("reset");
    const resetClock = await battery();
    assert.deepEqual(resetClock.slice(0, 8), [0x20, 0x32, 0x23, 2, 0, 0x12, 0x34, 1]);
    assert.deepEqual(await preferences(), { muted: true }, "Default sync did not rewrite player preferences");
    await startup.uncheck();
    await setTime(Date.UTC(2040, 0, 1));
    await click("reset");
    assert.deepEqual(await battery(), resetClock, "Opting out kept the initialized clock on Reset");
    await startup.check();
    assert.deepEqual(await preferences(), { muted: true, syncClock: true });
    await click("play");
    await click("sync-now");
    assert.equal(await text(page, "play"), "Pause", "Sync now preserved running intent");
    await click("play");
    assert.deepEqual((await battery()).slice(0, 2), [0x20, 0x40]);

    // Mismatched timing rejects automatic resume. Only Play starts a new timeline.
    await page.goto(url + "?timing=exact");
    await ready(page);
    assert.match(await text(page, "state-status"), /timing changed/);
    assert.equal(await text(page, "clock-status"), "");
    assert.deepEqual((await battery()).slice(0, 2), [0x20, 0x40]);
    await setTime(Date.UTC(2041, 0, 1));
    await playUntil(page, BIOS_TRACE + 21 * 4);
    assert.deepEqual(await guestWords(page, BIOS_TRACE + 6 * 4, 2), [0x20, 0x41]);
  } finally { await context.close(); }
}

async function pausedClockReload(browser, url) {
  const context = await browser.newContext();
  try {
    let now = 100000;
    await useHostClock(context, url, () => now);
    const page = await context.newPage();
    await page.goto(url);
    await ready(page);
    const snapshot = [0x20, 0x24, 0x11, 1, 0, 0, 0x10, 1, 0x12, 0x34, 0x56, 0x78, 0, 0, 0, 0];
    await page.evaluate(async snapshot => {
      const { emulator } = await import("./app.js");
      await emulator.restore_smpc_battery(Uint8Array.from(snapshot), 0n);
      await emulator.pause();
    }, snapshot);
    await status(page, savedStatus);
    const battery = () => page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      return [...await emulator.export_smpc_battery()];
    });
    const reload = async () => { await page.reload(); await ready(page); };
    assert.deepEqual(await battery(), snapshot, "The session committed its clock before pausing");
    const worker = page.workers().find(worker => worker.url() === url + "playback-worker.js");
    assert(worker);
    now += 20000;
    await worker.evaluate(now => { self.testHostTime = now; }, now);
    assert.deepEqual(await battery(), snapshot, "Paused wall time did not advance the guest clock");
    await page.evaluate(async () => (await import("./app.js")).emulator.pause());
    await reload();
    assert.deepEqual(await battery(), snapshot, "An immediate reload did not count paused time as offline");
    now += 3000;
    await reload();
    snapshot[6] = 0x13;
    assert.deepEqual(await battery(), snapshot, "Time after the acknowledged flush still advances the clock on restore");
  } finally { await context.close(); }
}

async function clockCheckpointAfterRollback(browser, url) {
  const context = await browser.newContext();
  try {
    const workerUrl = url + "playback-worker.js";
    const source = await readFile("web/playback-worker.js", "utf8");
    await context.route(workerUrl, route => route.fulfill({
      contentType: "text/javascript", body: `
        self.testHostTime = 100000;
        self.testElapsed = 0;
        Date.now = () => self.testHostTime;
        performance.now = () => self.testElapsed;
        self.setInterval = poll => { self.testPollSaves = poll; };
        ${source}`,
    }));
    const page = await context.newPage();
    await page.goto(url);
    await ready(page);
    const rom = backupIncrementGuest();
    rom.writeUInt16BE(0xAFFE, 0x200); // Loop without writing to any battery-backed device.
    rom.writeUInt16BE(0x0009, 0x202);
    await page.locator("#bios").setInputFiles(filename("rtc-checkpoint-probe.bin", rom));
    await page.waitForFunction(() => !document.getElementById("play").disabled);
    const revision = await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      await emulator.restore_smpc_battery(await emulator.export_smpc_battery(), 999n);
      await emulator.pause();
      return emulator.smpc_battery_revision();
    });
    const storedClock = async previousToken => {
      const db = await new Promise((resolve, reject) => {
        const request = indexedDB.open("saturn-rust-console");
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
      });
      try {
        return await new Promise((resolve, reject) => {
          const tx = db.transaction("battery");
          const store = tx.objectStore("battery");
          const head = store.get("head"), battery = store.get("smpc");
          tx.oncomplete = () => resolve(head.result.token !== previousToken && { head: head.result, bytes: [...battery.result] });
          tx.onabort = () => reject(tx.error);
        });
      } finally { db.close(); }
    };
    const before = await page.evaluate(storedClock);
    const worker = page.workers().find(worker => worker.url() === workerUrl);
    assert(worker);
    await worker.evaluate(() => { self.testHostTime -= 60000; });
    const clock = await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      // Advance the real guest through the Worker without a pause/flush request.
      await emulator.client.advance(2, { inspect: false });
      return { revision: await emulator.smpc_battery_revision(), bytes: [...await emulator.export_smpc_battery()] };
    });
    assert.equal(clock.revision, revision, "Only ordinary guest clock progression can trigger the checkpoint");
    assert.notEqual(clock.bytes[6], before.bytes[6]);
    await worker.evaluate(() => { self.testElapsed = 30000; self.testPollSaves(); });
    await waitForGuest(page, storedClock, before.head.token, { timeout: 5000 });
    const after = await page.evaluate(storedClock);
    assert.deepEqual(after.bytes, clock.bytes, "Periodic polling committed the new guest clock despite wall-clock rollback");
    assert.equal(after.head.anchor, before.head.anchor, "The offline anchor never moves backward");
  } finally { await context.close(); }
}

async function importWithPendingSetsmem(browser, url) {
  const context = await browser.newContext();
  try {
    await useHostClock(context, url, () => 100000);
    const page = await context.newPage();
    await page.goto(url);
    await ready(page);
    await settings(page).click();
    const originalBattery = await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      const original = await emulator.export_smpc_battery();
      const replacement = original.slice();
      replacement[8] = 0xAA;
      await emulator.restore_smpc_battery(replacement, 0n);
      return [...original];
    });
    const [name, recovery] = await download(page, "smpc-battery-export");
    const importedSettings = await clockSettings(page);
    await page.evaluate(async original => {
      const { emulator } = await import("./app.js");
      await emulator.restore_smpc_battery(Uint8Array.from(original), 0n);
    }, originalBattery);
    const pending = await bios("smpc-reset-pending-17");
    // Skip the fixture's raster wait. This test pauses at the command checkpoint.
    pending.writeUInt16BE(0x0009, 0x230);
    await page.locator("#bios").setInputFiles(filename("pending-setsmem.bin", pending));
    await page.waitForFunction(() => !document.getElementById("play").disabled);

    const queued = await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      for (let step = 0; step < 512; step++) {
        await emulator.step();
        // The original guest marks this point immediately after sampling SF and OREG31.
        if ((await emulator.read_long(0x0601A200)) >>> 24 === 0x55) {
          return Promise.all([emulator.read_long(0x0601A000), emulator.read_long(0x0601A004)]);
        }
      }
      throw new Error("Guest did not reach the pending SETSMEM checkpoint");
    });
    assert.deepEqual(queued, [1, 0x17]);
    assert.notDeepEqual(await clockSettings(page), importedSettings);

    await page.locator("#smpc-battery-import").setInputFiles(filename(name, recovery));
    await page.waitForFunction(() => document.getElementById("smpc-battery-status").textContent.startsWith("Imported"));
    await status(page, savedStatus);
    assert.deepEqual(await clockSettings(page), importedSettings);
    const resumeError = await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      const error = await emulator.run_steps(2048).then(() => null, error => error.message);
      await emulator.pause();
      return error;
    });
    assert.deepEqual(await clockSettings(page), importedSettings, "The stale SETSMEM must not change the imported settings");
    assert.match(resumeError, /CPU is stopped/);
    assert.equal(await page.locator("#play").isDisabled(), true);
    assert.match(await text(page, "smpc-battery-status"), /Reset to boot/);
    await page.reload();
    await ready(page);
    assert.deepEqual(await clockSettings(page), importedSettings, "Reload must restore the imported settings");
  } finally { await context.close(); }
}

async function passiveTabPreservesGuestSave(browser, url) {
  const context = await browser.newContext();
  try {
    let now = 100000;
    await useHostClock(context, url, () => now);
    const loadGuest = async page => {
      await page.locator("#bios").setInputFiles(filename("backup-increment-guest.bin", backupIncrementGuest()));
      await page.waitForFunction(() => !document.getElementById("play").disabled);
    };
    const runGuest = page => page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      await emulator.run_steps(64);
      await emulator.pause();
    });
    const openAdvanced = async page => {
      await page.evaluate(() => {
        window.advancedToggle = new Promise(resolve => document.getElementById("settings")
          .addEventListener("toggle", () => resolve(), { once: true }));
      });
      await settings(page).click();
      await page.evaluate(() => window.advancedToggle);
      await standby(page);
    };
    const writer = await context.newPage();
    await writer.goto(url);
    await ready(writer);
    await loadGuest(writer);
    const image = Buffer.alloc(32768);
    image[0] = 1;
    await runGuest(writer);
    await status(writer, savedStatus);
    assert.equal((await digests(writer))[0], checksum(image));
    await writer.locator("#restart").click();
    await writer.waitForFunction(() => !document.getElementById("play").disabled);

    now += 10000;
    const passive = await context.newPage();
    await passive.goto(url);
    await ready(passive);
    await openAdvanced(passive);
    assert.equal((await digests(passive))[0], checksum(image));

    await runGuest(writer);
    image[0] = 2;
    assert.equal((await digests(writer))[0], checksum(image), "The original guest updated internal backup RAM");
    assert.equal(await text(writer, "save-storage-status"), savedStatus,
      "Opening Advanced in a passive tab must leave the guest writer able to commit");

    // Reverse roles. The idle tab now has a successful commit in this session,
    // and the guest writer has already restored that shared revision.
    await passive.reload();
    await ready(passive);
    assert.equal((await digests(passive))[0], checksum(image), "Reload restored the acknowledged guest write");
    await loadGuest(passive);
    const idleWorker = writer.workers().find(worker => worker.url() === url + "playback-worker.js");
    assert(idleWorker);
    await idleWorker.evaluate(now => { self.testHostTime = now; }, now);
    await openAdvanced(writer);

    await runGuest(passive);
    image[0] = 3;
    assert.equal((await digests(passive))[0], checksum(image), "The new guest writer updated internal backup RAM");
    assert.equal(await text(passive, "save-storage-status"), savedStatus,
      "Opening Advanced in an idle tab that previously saved must leave the new guest writer able to commit");
    await passive.reload();
    await ready(passive);
    assert.equal((await digests(passive))[0], checksum(image), "Reload restored the new guest writer's save");
  } finally { await context.close(); }
}

async function denyStorageOnStartup(page, url, now) {
  const workerUrl = url + "playback-worker.js";
  const source = await readFile("web/playback-worker.js", "utf8");
  await page.route(workerUrl, route => route.fulfill({ contentType: "text/javascript", body: `
    ${now === undefined ? "" : `Date.now = () => ${now};`}
    self.testStorageDenied = true;
    const testDatabase = self.indexedDB;
    Object.defineProperty(self, "indexedDB", { get() {
      if (self.testStorageDenied) throw new DOMException("Test storage denied", "SecurityError");
      return testDatabase;
    } });
    ${source}
  ` }));
  await page.reload();
  await ready(page);
  await status(page, "Could not restore local saves.");
  return playbackWorker(page, url);
}

function playbackWorker(page, url) {
  const worker = page.workers().find(worker => worker.url() === url + "playback-worker.js");
  assert(worker);
  return worker;
}

async function compactSaveWarning(browser, url) {
  const context = await browser.newContext({
    viewport: { width: 480, height: 240 }, isMobile: true, hasTouch: true, serviceWorkers: "block",
  });
  try {
    const page = await context.newPage();
    const cdp = await context.newCDPSession(page);
    await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets: { top: 14, left: 44, right: 44, bottom: 20 } });
    await page.goto(url);
    await denyStorageOnStartup(page, url);
    assert(await page.locator("#sync-startup").isChecked(), "Restore errors do not change the clock default");
    assert(await page.locator("#dpad").isVisible());
    const worker = playbackWorker(page, url);
    assert.equal((await page.locator(".player-stage").boundingBox()).width, 392);
    assert.match(await text(page, "save-warning"), /Could not restore local saves/);
    const unobstructed = node => {
      const { x, width, top, bottom } = node.getBoundingClientRect();
      return [top + 2, (top + bottom) / 2, bottom - 2].every(y =>
        document.elementFromPoint(x + width / 2, y) === node);
    };
    assert.match(await text(page, "problem-toast"), /Could not restore local saves/);
    for (const id of ["insert-disc", "insert-bios"]) {
      assert(await page.locator("#" + id).evaluate(unobstructed), `${id} is unobstructed on startup`);
    }
    await page.locator("#more").tap();
    assert.match(await text(page, "save-details"), /Could not restore local saves/);
    const recovery = page.locator("#open-save-management");
    await recovery.scrollIntoViewIfNeeded();
    assert(await recovery.evaluate(unobstructed), "The entire recovery button is reachable in More");
    await recovery.tap();
    await page.waitForFunction(() => document.activeElement.id === "backup-controls");
    await page.evaluate(() => {
      Storage.prototype.setItem = () => { throw new DOMException("Denied", "SecurityError"); };
    });
    await page.locator("#sync-startup").click();
    assert.match(await text(page, "clock-preference"), /Allow site storage/);
    await page.locator("#sync-now").click();
    await standby(page);
    assert.match(await text(page, "clock-status"), /Clock unchanged.*Reload/);
    assert.equal((await clockSettings(page))[2], 0);

    // Recovery without any media or new checkpoint must retire the startup warning.
    await page.locator("#retry-saves").click();
    assert.match(await text(page, "resume-details"), /Resume unavailable.*Test storage denied/);
    assert.match(await text(page, "save-warning"), /Test storage denied/);
    assert.equal(await text(page, "save-recovery"), "");
    await worker.evaluate(() => { self.testStorageDenied = false; });
    await page.locator("#retry-saves").tap();
    await status(page, "Local storage is available.");
    await standby(page);
    assert.equal(await text(page, "save-warning"), "");
    assert.equal(await text(page, "save-recovery"), "Local storage is available again.");
    assert.equal(await text(page, "state-status"), "");
    assert.equal(await text(page, "resume-details"), "");

    await page.unroute(url + "playback-worker.js");
    await page.reload();
    await ready(page);
    await compactCheckpointWarning(page, url);
  } finally { await context.close(); }
}

async function compactCheckpointWarning(page, url) {
  await page.locator("#disc").setInputFiles("web/star-collector.iso");
  await waitForLoadedDisc(page);
  await settings(page).click();
  await standby(page);
  await page.locator("#play").click();
  await waitForGuest(page, async () => {
    const { emulator } = await import("./app.js");
    return (await emulator.saveState("session"))?.playing;
  });
  await status(page, savedStatus);
  assert(await page.locator("#save-storage-status").isVisible());
  assert.equal(await text(page, "save-warning"), "");
  assert.equal(await text(page, "save-recovery"), "");
  await page.reload();
  await ready(page);
  await page.locator("#audio-enable").waitFor();
  assert.equal(await text(page, "play"), "Pause");
  const geometry = () => page.evaluate(() => ({
    boxes: [...document.querySelectorAll("#screen, #crt-screen, .player-toolbar button, #dpad, #touch-controls button")]
      .map(node => node.getBoundingClientRect().toJSON()),
    scroll: [document.documentElement.scrollWidth, document.documentElement.scrollHeight],
  }));
  const before = await geometry();
  const worker = playbackWorker(page, url);
  await worker.evaluate(() => {
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (value, key) {
      if (key === "head") throw new DOMException("Checkpoint quota exceeded", "QuotaExceededError");
      return put.call(this, value, key);
    };
  });
  await page.waitForFunction(() => document.getElementById("state-status").textContent.includes("quota exceeded"),
    null, { timeout: 8000 });
  assert.match(await text(page, "problem-toast"), /unsaved.*Save management/);
  assert.deepEqual(await geometry(), before);
  for (const id of ["audio-enable", "hide-audio", "state-status", "problem-toast"]) {
    assert(await page.locator("#" + id).evaluate(node => {
      const box = node.getBoundingClientRect();
      const overlay = node.closest(".messages").getBoundingClientRect();
      const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
      return box.top >= overlay.top && box.bottom <= overlay.bottom &&
        node.scrollHeight <= node.clientHeight && node.scrollWidth <= node.clientWidth &&
        (node.matches("button") ? hit === node : hit && !hit.closest(".messages"));
    }), `${id} fits the overlay with only audio buttons accepting input`);
  }
  await page.waitForFunction(() => !document.querySelector(".messages p:not(:empty)"), null, { timeout: 6500 });
  assert.deepEqual(await geometry(), before);
}

async function retryAfterGuestRead(browser, url) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    await page.goto(url);
    await ready(page);
    const saved = Buffer.alloc(32768, 0x41);
    await page.evaluate(async size => {
      const { emulator } = await import("./app.js");
      await emulator.import_backup_ram(new Uint8Array(size).fill(0x41));
    }, saved.length);
    await status(page, savedStatus);

    const worker = await denyStorageOnStartup(page, url);
    await page.locator("#bios").setInputFiles(filename("backup-retry-guest.bin", backupIncrementGuest()));
    await page.waitForFunction(() => !document.getElementById("play").disabled);
    const readInGuest = () => page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      for (let i = 0; i < 64; i++) {
        if (emulator.state.special[0] === 0x204) return emulator.state.registers[0];
        await emulator.step();
      }
      throw new Error("The original guest did not reach the instruction after its backup read");
    });
    assert.equal(await readInGuest(), 0, "The guest read empty RAM before storage recovered");
    await openRecovery(page, /Could not restore local saves/);
    await worker.evaluate(() => { self.testStorageDenied = false; });
    await failNextSoundReset(worker);
    await page.locator("#retry-saves").click();
    await standby(page);
    await status(page, savedStatus);
    assert.equal((await digests(page))[0], checksum(saved), "Retry recovered the stored image");

    const resumeError = await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      const error = await emulator.run_steps(64).then(() => null, error => error.message);
      await emulator.pause();
      return error;
    });
    assert.equal((await digests(page))[0], checksum(saved), "The stale guest must never overwrite the recovered byte");
    assert.match(resumeError, /CPU is stopped/);
    assert.equal(await page.locator("#play").isDisabled(), true);
    assert.equal(await page.locator("#run").isDisabled(), true);
    assert.equal(await text(page, "player-status"), "Reset required");
    assert.equal(await text(page, "empty-title"), "Reset to boot with the new console data");
    assert.match(await text(page, "error"), /Playback error \(Test Sound Worker reset failure\)/);

    await page.locator("#restart").click();
    await page.waitForFunction(() => !document.getElementById("play").disabled);
    assert.equal(await readInGuest(), 0x41, "Reset booted the accepted BIOS against the recovered image");
    await page.unroute(url + "playback-worker.js");
    await page.reload();
    await ready(page);
    assert.equal((await digests(page))[0], checksum(saved), "The recovered image survived reload byte-for-byte");
  } finally { await context.close(); }
}

async function exportAfterPlaybackFailure(browser, url) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    await page.goto(url);
    const worker = await denyStorageOnStartup(page, url);
    await page.locator("#bios").setInputFiles(filename("backup-increment-guest.bin", backupIncrementGuest()));
    await page.waitForFunction(() => !document.getElementById("play").disabled);
    await failNextVideoFrame(worker, true);
    await page.locator("#play").click();
    await page.waitForFunction(() => document.getElementById("error").textContent.includes("Test Video Worker failure"));
    assert.match(await text(page, "clock-status"), /Clock unchanged.*Reload/);
    assert.equal((await clockSettings(page))[2], 0);
    await openRecovery(page, /Could not restore local saves/);
    const expected = Buffer.alloc(32768);
    expected[0] = 1;
    const [, exported] = await download(page, "backup-export");
    assert.deepEqual(exported, expected, "An in-flight render failure preserved the original guest's unsaved write");
  } finally { await context.close(); }
}

async function sessionRecovery(page, url, storedImages) {
  const storedRevision = () => page.evaluate(async () => {
    const read = request => new Promise((resolve, reject) => {
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const db = await read(indexedDB.open("saturn-rust-console"));
    try {
      const tx = db.transaction(["battery", "states"]);
      const [head, session] = await Promise.all([
        read(tx.objectStore("battery").get("head")),
        read(tx.objectStore("states").get("session")),
      ]);
      return { head, generation: session?.generation };
    } finally { db.close(); }
  });
  await standby(page);
  const revision = await storedRevision();
  const worker = await denyStorageOnStartup(page, url, 100000);
  await openRecovery(page, /Could not restore local saves/);
  const sessionOnly = page.getByRole("checkbox", { name: "Import for this session only" });
  const hasFocus = () => sessionOnly.evaluate(input => document.activeElement === input);
  assert.equal(await sessionOnly.isEnabled(), true);
  assert.equal(await sessionOnly.isChecked(), false);
  await sessionOnly.focus();
  assert.equal(await hasFocus(), true);
  await page.keyboard.press("Space");
  assert.equal(await sessionOnly.isChecked(), true);
  assert.equal(await hasFocus(), true);
  const recovered = [Buffer.alloc(32768, 0x59), Buffer.alloc(524288, 0xA7)];
  for (const [index, id] of ["backup", "cartridge-backup"].entries()) {
    const bytes = recovered[index];
    await page.locator(`#${id}-import`).setInputFiles(filename(`${id}-recovery.bin`, bytes));
    await page.waitForFunction(id => document.getElementById(id + "-status").textContent.includes("for this session only"), id);
    await status(page, "Console changes are kept in this session.");
    const [, exported] = await download(page, `${id}-export`);
    assert.deepEqual(exported, bytes);
  }
  // Toolbar Reset must boot the imported devices while startup storage
  // remains denied. Even after recovery the old durable session is separate.
  assert.equal(await text(page, "player-status"), "Reset required");
  await page.locator("#more").click();
  await page.locator("#restart").click();
  await standby(page);
  assert.equal(await page.locator("#play").isEnabled(), true);
  assert.match(await text(page, "resume-details"), /Automatic resume is disabled/);
  assert.deepEqual(await digests(page), recovered.map(checksum));
  assert.deepEqual(await storedRevision(), revision);
  // Restore access in the same Worker. Explicit Retry and reset must still
  // leave the stored revision untouched until the session is discarded.
  await worker.evaluate(() => { self.testStorageDenied = false; });
  await page.evaluate(async () => (await import("./app.js")).emulator.retrySaves());
  await page.locator("#play").click();
  await waitForGuest(page, async () => (await import("./app.js")).emulator.state.frames > 0);
  await page.locator("#play").click();
  await standby(page);
  assert.match(await text(page, "resume-details"), /Automatic resume is disabled/);
  assert.deepEqual(await storedRevision(), revision);
  await page.locator("#view-debug").click();
  await page.locator("#reset").click();
  await standby(page);
  await status(page, "Console changes are kept in this session.");
  assert.deepEqual(await digests(page), recovered.map(checksum));
  assert.deepEqual(await storedRevision(), revision);

  const expectedClock = await download(page, "smpc-battery-export");
  await failNextVideoFrame(worker, false);
  const [captureError, exportedFirstByte] = await page.evaluate(async () => {
    const { emulator } = await import("./app.js");
    const [error, bytes] = await Promise.all([
      emulator.framebuffer().then(() => null, error => error.message),
      emulator.export_backup_ram(),
    ]);
    return [error, bytes[0]];
  });
  assert.equal(captureError, "Test Video Worker failure");
  assert.equal(exportedFirstByte, recovered[0][0], "A failed capture in the same batch must leave the export available");
  for (const [index, id] of ["backup", "cartridge-backup"].entries()) {
    const [, exported] = await download(page, `${id}-export`);
    assert.deepEqual(exported, recovered[index], `${id} remains downloadable after renderer failure`);
  }
  assert.deepEqual(await download(page, "smpc-battery-export"), expectedClock, "Clock settings remain downloadable after renderer failure");
  assert.deepEqual(await storedRevision(), revision);
  await page.unroute(url + "playback-worker.js");
  await page.reload();
  await ready(page);
  assert.deepEqual(await digests(page), storedImages);
}

export async function bios(fixture = "cartridge") {
  const bytes = Buffer.alloc(524288);
  for (const line of (await readFile(`tests/fixtures/${fixture}.hex`, "utf8")).trim().split("\n").slice(1)) {
    const [at, ...words] = line.split(/\s+/).map(word => parseInt(word, 16));
    words.forEach((word, i) => bytes.writeUInt16BE(word, at + i * 2));
  }
  return bytes;
}

async function cartridgeChangeDuringBiosSelection(browser, url) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    await page.goto(url);
    await ready(page);
    await settings(page).click();
    await standby(page);
    await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      const resetBios = emulator.reset_bios;
      window.cartridgeResetAcknowledged = new Promise(acknowledged => {
        emulator.reset_bios = async bytes => {
          emulator.reset_bios = resetBios;
          try { return await resetBios(bytes); }
          finally {
            // Hold the cold-reset receipt while the BIOS selection starts a new boot.
            await new Promise(release => {
              window.releaseCartridgeReset = release;
              acknowledged();
            });
          }
        };
      });
    });
    const selector = page.getByRole("combobox", { name: "Cartridge" });
    await selector.selectOption("1");
    await page.evaluate(() => window.cartridgeResetAcknowledged);
    const firmware = await bios();
    firmware.writeUInt32BE(0x1400); // Original read-only cartridge probe.
    await page.locator("#bios").setInputFiles(filename("original-cartridge-probe.bin", firmware));
    await page.evaluate(() => window.releaseCartridgeReset());
    await page.waitForFunction(() => !document.getElementById("play").disabled &&
      document.getElementById("bios-state").textContent === "Loaded locally");
    await playUntil(page, BIOS_TRACE + 21 * 4);
    assert.equal((await guestWords(page, BIOS_TRACE, 1))[0], 0x21, "The surviving BIOS boot detected Power Memory");
    assert.equal(await selector.inputValue(), "1");
  } finally { await context.close(); }
}

async function production(browser, url) {
  const context = await browser.newContext({ viewport: { width: 360, height: 780 } });
  const now = Date.now();
  // Keep the competing tabs on the same host anchor until a guest or import writes.
  await useHostClock(context, url, () => now);
  const errors = [], unexpectedRequests = [];
  context.on("request", request => {
    if (!request.url().startsWith(url) || request.method() !== "GET" || request.postData()
        || /\.(iso|chd|cue|bin)(?:$|\?)/.test(request.url())) {
      if (!request.url().endsWith("/favicon.ico")) unexpectedRequests.push(request.url());
    }
  });
  const page = await context.newPage();
  page.on("pageerror", error => errors.push(error.message));
  const iso = await readFile("tests/fixtures/hle-cartridge-backup.iso");
  const expected = (await readFile("tests/fixtures/hle-cartridge-backup.tsv", "utf8")).trim().split("\n")
    .map(line => parseInt(line.split("\t")[1], 16));
  try {
    await page.goto(url);
    await ready(page);
    const selector = page.getByRole("complementary", { name: "Media" }).getByRole("combobox", { name: "Cartridge" });
    assert(await selector.isVisible(), "Cartridge is available in Media with Advanced closed");
    assert.equal(await page.getByRole("combobox", { name: "Cartridge", includeHidden: true }).count(), 1);
    assert.equal(await selector.inputValue(), "0");
    assert.equal(await selector.locator("option:checked").textContent(), "No cartridge inserted");
    assert.match(await text(page, "cartridge-note"), /restarts the console and leaves playback paused/);
    await selector.focus();
    await page.keyboard.press("Tab");
    await page.keyboard.press("Shift+Tab");
    assert.equal(await page.evaluate(() => document.activeElement.id), "cartridge");
    await page.keyboard.press("p");
    await standby(page);
    assert.equal(await selector.inputValue(), "1");
    assert.deepEqual(await selector.locator("option").allTextContents(),
      ["None", "Power Memory (512 KiB)", "Expansion RAM (1 MiB)", "Expansion RAM (4 MiB)"]);
    await settings(page).click();
    assert.equal(await page.getByRole("group", { name: "Internal memory · 32 KiB" }).count(), 1);
    assert.equal(await page.getByRole("group", { name: "Backup cartridge · 512 KiB" }).count(), 1);
    await status(page, "Local storage is available.");
    // Keep the guest calendar for the cartridge and recovery checks below.
    await page.locator("#sync-startup").uncheck();
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 360);
    await settings(page).click();

    await page.locator("#disc").setInputFiles(filename("original-cartridge-backup.iso", iso));
    await waitForLoadedDisc(page);
    const worker = page.workers().find(worker => worker.url() === url + "playback-worker.js");
    assert(worker);
    await worker.evaluate(() => {
      const put = IDBObjectStore.prototype.put;
      IDBObjectStore.prototype.put = function (value, key) {
        if (key === "head") throw new DOMException("Test guest save quota failure", "QuotaExceededError");
        return put.call(this, value, key);
      };
      self.removeQuotaFailure = () => { IDBObjectStore.prototype.put = put; };
    });
    await page.locator("#play").click();
    await waitForDone(page, TRACE + (expected.length - 1) * 4);
    await status(page, "Changes are unsaved.");
    assert.equal((await clockSettings(page))[2], 0, "OFF left the fresh HLE clock unset");
    assert.match(await text(page, "player-status"), /^Running/);
    await openRecovery(page, /Changes are unsaved/);
    await worker.evaluate(() => self.removeQuotaFailure());
    await page.locator("#retry-saves").click();
    await status(page, savedStatus);
    assert.equal(await text(page, "save-details"), "");
    assert.equal(await text(page, "save-recovery"), "Local storage is available again.");
    assert.equal(await page.locator("#open-save-management").isVisible(), false);
    await settings(page).click();
    assert.deepEqual(await guestWords(page, TRACE, expected.length), expected);
    const original = await digests(page);

    // Save data belongs to the shared console. The disc, expansion RAM,
    // renderer and audio/trace state are absent from its records.
    assert.deepEqual(await page.evaluate(async () => {
      const dbs = await indexedDB.databases();
      const db = await new Promise((resolve, reject) => {
        const request = indexedDB.open("saturn-rust-console");
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
      });
      const values = await new Promise(resolve => {
        const store = db.transaction("battery").objectStore("battery");
        const keys = store.getAllKeys(), records = store.getAll();
        records.onsuccess = () => resolve([keys.result, records.result.map(record => record.length ?? 0)]);
      });
      db.close();
      return [dbs.map(db => db.name), values, [...Object.keys(localStorage)].sort()];
    }), [["saturn-rust-bios", "saturn-rust-console", "saturn-rust-discs"], [["cartridge", "head", "internal", "smpc"], [524288, 0, 32768, 16]], ["saturn-rust-cartridge", "saturn-rust-player"]]);

    await page.locator("#play").click();
    await standby(page);
    assert.match(await text(page, "player-status"), /^Running/);
    await selector.selectOption("1"); // Dispatches change even when the value is unchanged.
    await standby(page);
    assert.match(await text(page, "player-status"), /^Running/);
    assert.deepEqual(await guestWords(page, TRACE, expected.length), expected);
    await selector.selectOption("3");
    await standby(page);
    assert.deepEqual(await digests(page), original);
    assert.equal(await text(page, "play"), "Resume");
    assert.equal(await text(page, "player-status"), "Paused");
    assert.match(await text(page, "disc-selection"), /original-cartridge-backup.iso/);
    assert.deepEqual(await guestWords(page, TRACE, 2), [0, 0]); // Cold-boot, still paused.
    assert.equal((await guestWords(page, 0x24FFFFFC, 1))[0], 0xFFFFFF5C);
    await page.reload();
    await ready(page);
    assert.equal(await selector.inputValue(), "3");
    assert.deepEqual(await digests(page), original); // Before any guest can execute.
    assert.equal(await text(page, "disc-selection"), "original-cartridge-backup.iso");
    assert.equal(await text(page, "disc-state"), "Saved locally");
    assert.equal(await text(page, "bios-selection"), "No BIOS selected.");
    await selector.selectOption("1");
    await standby(page);
    await settings(page).click();
    const [name, exported] = await download(page, "cartridge-backup-export");
    assert.equal(name, "saturn-power-memory.bin");
    assert.equal(exported.length, 524288);
    assert.equal(checksum(exported), original[1]);
    assert.deepEqual(exported.subarray(0, 8), Buffer.from("SRBUP001"));
    await page.locator("#cartridge-backup-clear").click();
    const dialog = page.getByRole("dialog", { name: "Clear backup cartridge?" });
    assert(await dialog.isVisible());
    assert.equal(await page.evaluate(() => document.activeElement.textContent), "Cancel");
    await page.keyboard.press("Escape");
    assert.equal(await page.evaluate(() => document.activeElement.id), "cartridge-backup-clear");
    assert.deepEqual(await digests(page), original);

    // Cancel an in-flight local cartridge read via the normal boot boundary.
    await page.evaluate(() => {
      const read = File.prototype.arrayBuffer;
      File.prototype.arrayBuffer = function () {
        if (this.name !== "cancel-cartridge.bin") return read.call(this);
        return new Promise(resolve => { window.finishCartridgeRead = () => {
          File.prototype.arrayBuffer = read;
          resolve(read.call(this));
        }; });
      };
    });
    await page.locator("#cartridge-backup-import").setInputFiles(filename("cancel-cartridge.bin", Buffer.alloc(524288, 0x9F)));
    await page.waitForFunction(() => Boolean(window.finishCartridgeRead));
    await page.locator("#view-debug").click();
    await page.locator("#reset").click();
    await page.evaluate(() => { window.finishCartridgeRead(); });
    assert.match(await text(page, "cartridge-backup-status"), /cancelled by boot change/);
    assert.deepEqual(await digests(page), original);
    await page.locator("#view-play").click();
    await settings(page).click();

    const probe = Buffer.from(iso);
    probe.writeUInt32BE(0x0600E000, 0xE28);
    await page.locator("#disc").setInputFiles(filename("another-disc.iso", probe));
    await waitForLoadedDisc(page);
    await playUntil(page, TRACE + 36);
    assert.deepEqual(await guestWords(page, TRACE, 10),
      [0, 0, 0xDECAFBAD, 0, 0, 0x12345678, 1, 0x46494C45, 0xAABBCCDD, 0x600D]);
    const firmware = await bios();
    firmware.writeUInt32BE(0x1400); // Read-only reset vector, no HLE or writes.
    await page.locator("#bios").setInputFiles(filename("original-firmware.bin", firmware));
    await page.waitForFunction(() => !document.getElementById("play").disabled && document.getElementById("bios-state").textContent === "Loaded locally");
    await playUntil(page, BIOS_TRACE + 21 * 4);
    assert.deepEqual(await guestWords(page, BIOS_TRACE, 5), [0x21, 0xFF21, 0xFF00FF21, 0xFF53FF52, 0xFF53FF52]);
    assert.deepEqual(await digests(page), original);
    await status(page, savedStatus);

    const clock = () => page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      return [...await emulator.export_smpc_battery()];
    });
    const battery = await clock();
    await selector.selectOption({ label: "None" });
    await standby(page);
    assert.equal(await selector.locator("option:checked").textContent(), "No cartridge inserted");
    assert.equal(await text(page, "player-status"), "Paused");
    assert.deepEqual(await guestWords(page, BIOS_TRACE, 5), [0, 0, 0, 0, 0]);
    assert.match(await text(page, "disc-selection"), /another-disc.iso/);
    assert.equal(await text(page, "disc-state"), "Cover closed · Disc inserted");
    assert.equal(await text(page, "bios-selection"), "original-firmware.bin");
    assert.equal(await text(page, "bios-state"), "Loaded locally");
    await selector.selectOption("1");
    await standby(page);
    assert.deepEqual(await digests(page), original);
    assert.deepEqual(await clock(), battery);

    const other = await context.newPage();
    await other.goto(url);
    await ready(other);
    await settings(other).click();
    assert.deepEqual(await digests(other), original);
    await settings(page).click();
    await page.locator("#cartridge-backup-clear").click();
    await dialog.getByRole("button", { name: "Erase all saves" }).click();
    await page.waitForFunction(() => document.getElementById("cartridge-backup-status").textContent.includes("Reset to boot"));
    await status(page, savedStatus);
    const cleared = [original[0], checksum(Buffer.alloc(524288))];
    assert.deepEqual(await digests(page), cleared);
    const newerSettings = await clockSettings(page);
    const previous = await clockSettings(other);
    await other.locator("#sync-now").click();
    await standby(other);
    assert.match(await text(other, "clock-status"), /Local saves changed/);
    assert.deepEqual(await clockSettings(other), previous);
    const picker = other.locator("#cartridge-backup-import");
    await picker.setInputFiles(filename("bad-size.bin", Buffer.alloc(524287)));
    await other.waitForFunction(() => document.getElementById("cartridge-backup-status").textContent.includes("received 524287"));
    assert.deepEqual(await digests(other), original);
    await picker.setInputFiles(filename("stale-writer.bin", Buffer.alloc(524288, 0xA5)));
    await status(other, "Changes are unsaved.");
    assert.deepEqual(await digests(other), original);
    await other.locator("#retry-saves").click();
    await status(other, "Changes are unsaved.");
    const [, recovered] = await download(other, "cartridge-backup-export");
    assert.deepEqual(recovered, exported);

    // The stale tab can retain guest SETTIME and SETSMEM after a failed retry.
    // Its recovery file is independent of the newer tab's two backup images.
    const writer = await bios();
    await other.locator("#bios").setInputFiles(filename("original-battery-writer.bin", writer));
    await settings(other).click();
    await playUntil(other, BIOS_TRACE + 42 * 4);
    const guestSettings = [0x20, 0x24, 1, 0x12, 0x34, 0x56, 0x78];
    assert.deepEqual(await clockSettings(other), guestSettings);
    assert.notDeepEqual(newerSettings, guestSettings);
    await openRecovery(other, /Changes are unsaved/);
    await other.locator("#retry-saves").click();
    await standby(other);
    await status(other, "Changes are unsaved.");
    const [clockFile, clockRecovery] = await download(other, "smpc-battery-export");
    assert.equal(clockFile, "saturn-clock-settings.bin");
    assert.equal(clockRecovery.length, 36);
    const importClock = (tab, bytes) => tab.locator("#smpc-battery-import").setInputFiles(filename(clockFile, bytes));
    await importClock(other, clockRecovery);
    await other.waitForFunction(() => document.getElementById("smpc-battery-status").textContent.includes("Local saves changed"));
    assert.deepEqual(await clockSettings(other), guestSettings);
    await other.close();

    await page.reload();
    await ready(page);
    assert.deepEqual(await digests(page), cleared);
    assert.deepEqual(await clockSettings(page), newerSettings);
    await settings(page).click();
    const damagedClock = Buffer.from(clockRecovery);
    damagedClock[24] ^= 1;
    await importClock(page, damagedClock);
    await page.waitForFunction(() => document.getElementById("smpc-battery-status").textContent.includes("Damaged clock"));
    assert.deepEqual(await clockSettings(page), newerSettings);
    await importClock(page, clockRecovery);
    await page.waitForFunction(() => document.getElementById("smpc-battery-status").textContent.startsWith("Imported"));
    await status(page, savedStatus);
    assert.deepEqual(await clockSettings(page), guestSettings);
    assert.deepEqual(await digests(page), cleared);

    // A new import for the cartridge supersedes a pending internal image read.
    await page.evaluate(() => {
      const read = File.prototype.arrayBuffer;
      File.prototype.arrayBuffer = function () {
        if (this.name !== "superseded-internal.bin") return read.call(this);
        return new Promise(resolve => { window.finishInternalRead = async () => {
          File.prototype.arrayBuffer = read;
          resolve(await read.call(this));
        }; });
      };
    });
    await page.locator("#backup-import").setInputFiles(filename("superseded-internal.bin", Buffer.alloc(32768, 0x5A)));
    await page.waitForFunction(() => Boolean(window.finishInternalRead));
    assert.equal(await text(page, "backup-status"), "Reading backup RAM locally…");
    await page.locator("#cartridge-backup-import").setInputFiles(filename(name, exported));
    await page.waitForFunction(() => document.getElementById("cartridge-backup-status").textContent.startsWith("Imported"));
    await status(page, savedStatus);
    await page.evaluate(() => window.finishInternalRead());
    assert.match(await text(page, "backup-status"), /cancelled by a newer import/);
    assert.deepEqual(await digests(page), original);
    await page.reload();
    await ready(page);
    assert.deepEqual(await digests(page), original);
    assert.deepEqual(await clockSettings(page), guestSettings);
    const devtools = await context.newCDPSession(page);
    await devtools.send("Storage.clearDataForOrigin", { origin: new URL(url).origin, storageTypes: "indexeddb,local_storage" });
    await page.reload();
    await ready(page);
    await status(page, "Local storage is available.");
    assert.deepEqual(await digests(page), [checksum(Buffer.alloc(32768)), checksum(Buffer.alloc(524288))]);
    assert.equal(await selector.inputValue(), "0");

    // A firmware reset-vector guest also writes saves and SMPC battery fields.
    await settings(page).click();
    await page.locator("#sync-startup").uncheck();
    await selector.selectOption("1");
    await standby(page);
    await settings(page).click();
    await page.locator("#bios").setInputFiles(filename("original-battery-writer.bin", writer));
    await page.waitForFunction(() => !document.getElementById("play").disabled);
    await playUntil(page, BIOS_TRACE + 42 * 4);
    await status(page, savedStatus);
    const newInternal = Buffer.alloc(32768), newCartridge = Buffer.alloc(524288);
    newInternal.set([0x22, 0x44]);
    newCartridge.set([0xB2, 0xD4, 0x67]);
    newCartridge[524287] = 0x34;
    const firmwareSaves = [checksum(newInternal), checksum(newCartridge)];
    assert.deepEqual(await digests(page), firmwareSaves);
    await page.reload();
    await ready(page);
    assert.deepEqual(await digests(page), firmwareSaves);
    await page.locator("#bios").setInputFiles(filename("original-battery-probe.bin", firmware));
    await page.waitForFunction(() => !document.getElementById("play").disabled);
    await playUntil(page, BIOS_TRACE + 21 * 4);
    const report = await guestWords(page, BIOS_TRACE, 21);
    assert.deepEqual(report.slice(0, 8), [0x21, 0xFF21, 0xFF00FF21, 0xFF22FF44, 0xFFB2FFD4, 0xC0, 0x20, 0x24]);
    assert([0x32, 0x43].includes(report[8]));
    assert.deepEqual(report.slice(17), [0x12, 0x34, 0x56, 0x78]);
    assert.deepEqual(await digests(page), firmwareSaves);
    await sessionRecovery(page, url, firmwareSaves);
    assert.deepEqual(errors, []);
    assert.deepEqual(unexpectedRequests, []);
  } finally { await context.close(); }
}

async function storageFailures(browser, url) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    const testPage = url + "console-storage-test.html";
    await page.route(testPage, route => route.fulfill({ contentType: "text/html", body: "<title>Console storage test</title>" }));
    await page.goto(testPage);
    const result = await page.evaluate(async () => {
      const { ConsoleSaves, StateStore } = await import("./console-saves.js");
      const { Emulator, default: init } = await import("./pkg/saturn_rust.js");
      await init();
      const require = (value, description) => { if (!value) throw new Error(description); };
      const failed = async (promise, pattern) => {
        try { await promise; } catch (error) {
          const message = error?.message ?? String(error);
          require(pattern.test(message), message);
          return;
        }
        throw new Error("Expected a storage failure");
      };
      const snapshot = Uint8Array.of(0x20, 0x24, 0x32, 0x29, 0x23, 0x59, 0x59, 1, 0x12, 0x34, 0x56, 0x78, 0, 0, 0, 0);
      const plain = new Uint8Array(32768).fill(0x61);
      const newer = new Uint8Array(32768).fill(0x62);
      const received = [];
      let now = 20000;
      const make = machine => new ConsoleSaves(machine, status => received.push(status), { now: () => now });
      const editStorage = (db, edit) => new Promise((resolve, reject) => {
        const tx = db.transaction("battery", "readwrite");
        tx.oncomplete = resolve;
        tx.onabort = reject;
        edit(tx.objectStore("battery"));
      });
      for (const heads of [[{ version: 1 }], [undefined], []]) {
        const stale = make(new Emulator());
        await stale.restore();
        require(stale.state === "empty", "empty storage before concurrent records");
        await editStorage(stale.db, store => {
          store.put(newer, "internal");
          for (const head of heads) store.put(head, "head");
        });
        await failed(stale.replace(0, plain), /Local saves changed/);
        await stale.flush({ retry: true });
        require(stale.state === "write-error" && stale.machine.export_backup_ram()[0] === 0,
          "retry preserved local RAM and refused to adopt the unreadable revision");
        const fresh = make(new Emulator());
        await fresh.restore();
        require(fresh.state === "restore-error", "nonempty storage with a missing or malformed head");
        await editStorage(stale.db, store => {
          const keys = store.getAllKeys(), image = store.get("internal");
          image.onsuccess = () => {
            require(keys.result.join() === (heads.length ? "head,internal" : "internal"),
              "no records created or removed by the rejected first commit");
            require(image.result.every(byte => byte === 0x62), "unreadable stored image was preserved");
          };
        });
        await editStorage(stale.db, store => store.clear());
      }
      const machine = new Emulator(), writer = make(machine);
      await writer.restore();
      require(writer.state === "empty", "fresh storage");
      machine.restore_smpc_battery(snapshot, 0n);
      machine.import_backup_ram(plain);
      const first = writer.flush();
      machine.import_backup_ram(newer); // An asynchronous acknowledgement must leave the newest revision dirty.
      await first;
      require(writer.state === "pending", "stale acknowledgement discarded");
      await writer.flush();
      require(writer.state === "ready", "newest revision committed");

      const target = new Emulator();
      let accessible = false;
      const retry = new ConsoleSaves(target, status => received.push(status), { now: () => now,
        database: () => accessible ? indexedDB : ({ open() { throw new DOMException("denied", "SecurityError"); } }) });
      await retry.restore();
      require(retry.state === "restore-error" && target.export_backup_ram()[0] === 0, "read failure protected");
      await failed(retry.replace(0, plain), /denied/);
      accessible = true;
      now = 19000; // A backward host-clock jump advances by zero.
      await retry.flush({ retry: true });
      require(target.export_backup_ram()[0] === 0x62, "retry restored accepted memory");
      require(target.export_smpc_battery().every((byte, i) => byte === snapshot[i]), "clock rollback changed calendar");

      const originalTx = IDBDatabase.prototype.transaction;
      IDBDatabase.prototype.transaction = function(...args) {
        if (args[1] === "readonly") throw new DOMException("test read failure", "UnknownError");
        return originalTx.apply(this, args);
      };
      const unreadable = make(new Emulator());
      await unreadable.restore();
      IDBDatabase.prototype.transaction = originalTx;
      require(unreadable.state === "restore-error" && unreadable.machine.export_backup_ram()[0] === 0, "read transaction failed");

      now = 22000;
      const later = make(new Emulator());
      await later.restore();
      require([...later.machine.export_smpc_battery().slice(0, 12)].join() ===
        [0x20, 0x24, 0x43, 1, 0, 0, 1, 1, 0x12, 0x34, 0x56, 0x78].join(), "offline leap-day rollover");

      const originalPut = IDBObjectStore.prototype.put;
      IDBObjectStore.prototype.put = function (...args) {
        if (args[1] === "head") throw new DOMException("test quota failure", "QuotaExceededError");
        return originalPut.apply(this, args);
      };
      target.import_backup_ram(plain);
      await retry.flush();
      require(retry.state === "write-error" && target.export_backup_ram()[0] === 0x61, "RAM export after failed commit");
      await failed(retry.replace(0, newer), /quota/);
      const previous = make(new Emulator());
      await previous.restore();
      require(previous.machine.export_backup_ram()[0] === 0x62, "aborted transaction retained previous image");
      IDBObjectStore.prototype.put = originalPut;
      await retry.flush({ retry: true });
      require(retry.state === "ready", "retry acknowledged");
      const changed = make(new Emulator());
      await changed.restore();
      require(changed.machine.export_backup_ram()[0] === 0x61, "retry wrote dirty image");
      // Recovery also works after a successful restore. The dirty session
      // image must stay off disk even when the connection is writable.
      await changed.replace(0, newer, { sessionOnly: true });
      changed.poll();
      await changed.flush({ retry: true });
      require(changed.state === "session-only" && changed.machine.export_backup_ram()[0] === 0x62, "session image remains active");
      const durable = make(new Emulator());
      await durable.restore();
      require(durable.machine.export_backup_ram()[0] === 0x61, "poll and retry preserved the stored image");

      // Modify real IndexedDB records between separate restores.
      const transaction = (key, value) => editStorage(retry.db, store => store.put(value, key));
      await transaction("cartridge", new Uint8Array(524288)); // No matching committed checksum.
      const damaged = make(new Emulator());
      await damaged.restore();
      require(damaged.state === "restore-error" && /Damaged/.test(damaged.error.message), "corruption detected");
      damaged.machine.import_backup_ram(plain);
      await damaged.flush({ retry: true });
      require(damaged.machine.export_backup_ram()[0] === 0x61 && /Export/.test(damaged.error.message), "dirty retry preserved RAM");
      await transaction("head", { ...retry.head, version: 999 });
      const unsupported = make(new Emulator());
      await unsupported.restore();
      require(unsupported.state === "restore-error" && /Unsupported/.test(unsupported.error.message), "unsupported version protected");

      await editStorage(retry.db, store => store.clear());
      now = 30000;
      const source = make(new Emulator()), recovery = make(new Emulator());
      await source.restore();
      await recovery.restore();
      source.machine.restore_smpc_battery(snapshot, 0n);
      const file = source.exportBatteryRecovery();
      const invalidCalendar = file.slice();
      invalidCalendar[19] = 0x30; // February 30, with an otherwise valid file checksum.
      let hash = 2166136261;
      for (const byte of invalidCalendar.subarray(0, 32)) hash = Math.imul(hash ^ byte, 16777619);
      new DataView(invalidCalendar.buffer).setUint32(32, hash);
      const beforeRecovery = recovery.machine.export_smpc_battery();
      await failed(recovery.importBatteryRecovery(invalidCalendar), /Invalid SMPC battery snapshot/);
      require(recovery.state === "empty" &&
        recovery.machine.export_smpc_battery().every((byte, i) => byte === beforeRecovery[i]),
      "invalid calendar left the machine and storage unchanged");

      now = 32000;
      await recovery.importBatteryRecovery(file);
      const expectedRecovery = Uint8Array.of(0x20, 0x24, 0x43, 1, 0, 0, 1, 1, 0x12, 0x34, 0x56, 0x78, 0, 0, 0, 0);
      require(recovery.state === "ready" &&
        recovery.machine.export_smpc_battery().every((byte, i) => byte === expectedRecovery[i]),
      "recovery file advanced across leap-day rollover");
      const reopened = make(new Emulator());
      await reopened.restore();
      require(reopened.machine.export_smpc_battery().every((byte, i) => byte === expectedRecovery[i]),
        "reload restored the acknowledged clock without counting elapsed time twice");
      now = 29000;
      await reopened.importBatteryRecovery(file, { sessionOnly: true });
      require(reopened.state === "session-only" &&
        reopened.machine.export_smpc_battery().every((byte, i) => byte === snapshot[i]),
      "host rollback left the recovered clock unchanged in the current session");
      const durableClock = make(new Emulator());
      await durableClock.restore();
      require(durableClock.machine.export_smpc_battery().every((byte, i) => byte === expectedRecovery[i]),
        "session-only clock recovery preserved the stored snapshot");

      // A second tab can publish a checkpoint without changing the battery token.
      // Sync must check both, including when no follow-up checkpoint is written.
      const staleStates = new StateStore(recovery), states = new StateStore(durableClock);
      await staleStates.session();
      await states.writeCheckpoint({ blob: new Blob(["checkpoint"]) }, states.capture());
      await failed(staleStates.syncClock(), /Local saves changed/);
      require(recovery.machine.export_smpc_battery().every((byte, i) => byte === expectedRecovery[i]),
        "generation conflict left the live RTC unchanged");
      require((await states.session()).blob, "generation conflict preserved the newer checkpoint");
      await states.syncClock();
      const synced = make(new Emulator());
      await synced.restore();
      const retired = await new StateStore(synced).session();
      require(!retired.blob && retired.token === synced.head.token && !synced.head.resume &&
        synced.machine.export_smpc_battery().every((byte, i) => byte === durableClock.battery[i]),
        "sync persisted the new clock and retired the old checkpoint together");

      const withoutStorage = () => new ConsoleSaves(new Emulator(), () => {}, { now: () => now, database: () => null });
      now = 20000;
      const offline = withoutStorage();
      await offline.restore();
      require(offline.state === "restore-error", "local storage unavailable during clock recovery");
      await offline.importBatteryRecovery(file, { sessionOnly: true });
      const reexported = offline.exportBatteryRecovery();
      require(new DataView(reexported.buffer).getBigUint64(8) === 30000n, "re-export kept the accepted recovery anchor");
      now = 30000;
      const roundTrip = withoutStorage();
      await roundTrip.restore();
      await roundTrip.importBatteryRecovery(reexported, { sessionOnly: true });
      require(roundTrip.machine.export_smpc_battery().every((byte, i) => byte === snapshot[i]),
        "re-export during rollback did not add time when the host recovered");
      return received.some(status => status.state === "saving") && received.some(status => status.state === "write-error");
    });
    assert.equal(result, true);
  } finally { await context.close(); }
}

export async function consoleSaves(browser, url) {
  await startupSyncOverHttp(browser, url);
  await sharedClockPreference(browser, url);
  await localClock(browser, url);
  await compactSaveWarning(browser, url);
  await cartridgeAfterSoundFailure(browser, url);
  await clockCheckpointAfterRollback(browser, url);
  await replacementAfterSoundFailure(browser, url);
  await passiveTabPreservesGuestSave(browser, url);
  await cartridgeChangeDuringBiosSelection(browser, url);
  await retryAfterGuestRead(browser, url);
  await exportAfterPlaybackFailure(browser, url);
  await importDuringGuestFormat(browser, url);
  await importWithPendingSetsmem(browser, url);
  await pausedClockReload(browser, url);
  await production(browser, url);
  await importAcrossReset(browser, url);
  await storageFailures(browser, url);
}
