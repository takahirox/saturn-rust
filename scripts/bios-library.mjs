import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";

export async function biosLibrary(browser, url) {
  // The second variant changes only the original MIT guest's counter address.
  const first = Buffer.alloc(524288);
  for (const line of (await readFile("tests/fixtures/bios-only.hex", "utf8")).trim().split("\n")) {
    if (line.startsWith("#")) continue;
    const [offset, ...words] = line.split(/\s+/).map(word => parseInt(word, 16));
    words.forEach((word, i) => first.writeUInt16BE(word, offset + i * 2));
  }
  const second = Buffer.from(first);
  second.writeUInt32BE(0x06001004, 0x110);
  const identity = bytes => createHash("sha256").update(bytes).digest("hex");
  const name = "original-loop.bin";
  const label = bytes => `${name} · ${identity(bytes).slice(0, 12)}`;
  const file = (buffer, name) => ({ name, buffer, mimeType: "application/octet-stream" });
  const disc = file(await readFile("web/star-collector.iso"), "original-disc.iso");
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    const errors = [], requests = [];
    page.on("pageerror", error => errors.push(error.message));
    page.on("request", request => requests.push([request.method(), request.url(), request.postData()]));
    const control = id => page.locator("#" + id);
    const text = id => control(id).textContent();
    const picker = page.getByRole("dialog", { name: "My BIOS files" });
    const choose = title => picker.getByRole("button", { name: title, exact: true });
    const ready = () => page.waitForFunction(() => !document.getElementById("play").disabled);
    const initialized = () => page.waitForFunction(() => !document.getElementById("controls").disabled);
    const reload = async () => { await page.reload(); await initialized(); };
    const listed = count => page.waitForFunction(count => document.querySelectorAll("#bios-list li").length === count, count);
    const open = async count => { await control("bios-choose").click(); await listed(count); };
    const clear = () => control("bios-clear").click();
    const local = async (bytes, filename = name) => {
      const selected = page.waitForEvent("filechooser");
      await choose("Open local BIOS…").click();
      await (await selected).setFiles(file(bytes, filename));
      await ready();
    };
    const counters = () => page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      return [await emulator.read_long(0x06001000), await emulator.read_long(0x06001004)];
    });

    await page.goto(url);
    await initialized();
    await control("bios-choose").focus();
    await page.keyboard.press("Enter");
    await listed(0);
    assert.equal(await page.evaluate(() => document.activeElement.textContent), "Close");
    await page.keyboard.press("Tab");
    assert.equal(await page.evaluate(() => document.activeElement.id), "bios-open-local");
    // Resolve the focused button after subscribing so Enter cannot race chooser interception.
    const [selected] = await Promise.all([
      page.waitForEvent("filechooser"),
      control("bios-open-local").press("Enter"),
    ]);
    await selected.setFiles(file(first, name));
    await ready();
    await open(1);
    await local(second);
    await open(2);
    await local(first, "same-bytes-different-name.bin");
    assert.equal(await text("bios-selection"), name);

    for (const [width, height] of [[1440, 900], [390, 700]]) {
      await page.setViewportSize({ width, height });
      await open(2);
      assert.equal(await choose(label(first)).getAttribute("aria-pressed"), "true");
      assert.equal(await choose(label(second)).getAttribute("aria-pressed"), "false");
      const bounds = await picker.boundingBox();
      assert(bounds.x >= 0 && bounds.y >= 0 && bounds.x + bounds.width <= width && bounds.y + bounds.height <= height);
      assert(await picker.evaluate(dialog => dialog.scrollWidth === dialog.clientWidth));
      await page.keyboard.press("Escape");
      assert.equal(await picker.isVisible(), false);
      assert.equal(await page.evaluate(() => document.activeElement.id), "bios-choose");
    }
    await open(2);
    const cancelled = page.waitForEvent("filechooser");
    await choose("Open local BIOS…").click();
    await (await cancelled).setFiles([]);
    assert(await picker.isVisible());
    assert.equal(await choose(label(first)).getAttribute("aria-pressed"), "true");
    await page.evaluate(() => { File.prototype.arrayBuffer = () => Promise.reject(new Error("Unexpected local reread")); });
    await choose(label(second)).press("Enter");
    await ready();
    assert.equal(await text("error"), "");

    // Hold the actual IndexedDB Blob read during reload. Play cannot race it.
    await page.addInitScript(() => {
      if (!sessionStorage.getItem("hold-bios-restore")) return;
      sessionStorage.removeItem("hold-bios-restore");
      const read = Blob.prototype.arrayBuffer;
      Blob.prototype.arrayBuffer = function () {
        Blob.prototype.arrayBuffer = read;
        return new Promise(resolve => { window.releaseBiosRestore = () => resolve(read.call(this)); });
      };
    });
    await page.evaluate(() => sessionStorage.setItem("hold-bios-restore", "yes"));
    await page.reload({ waitUntil: "commit" });
    await page.waitForFunction(() => typeof window.releaseBiosRestore === "function");
    assert(await control("play").isDisabled());
    await page.evaluate(() => { window.releaseBiosRestore(); });
    await ready();
    assert.equal(await text("play"), "Play");
    assert.equal(await text("disc-selection"), "No disc selected.");
    assert.deepEqual(await counters(), [0, 0]);
    await control("cartridge").selectOption("1");
    await ready();
    await control("disc").setInputFiles(disc);
    await ready();
    // Keep the deliberately injected calendar through all subsequent cold boots.
    await page.locator("#settings > summary").click();
    await control("sync-startup").uncheck();
    await page.locator("#settings > summary").click();
    const consoleData = await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      const battery = Uint8Array.of(0x20, 0x24, 0x11, 1, 0, 0, 0x10, 1, 0x12, 0x34, 0x56, 0x78, 0, 0, 0, 0);
      await emulator.restore_smpc_battery(battery, 0n);
      await emulator.import_backup_ram(new Uint8Array(32768).fill(0xA5));
      await emulator.import_cartridge_backup_ram(new Uint8Array(524288).fill(0x5A));
      return [0xA5, 0x5A, ...battery.slice(0, 4), ...battery.slice(8, 12)];
    });
    await control("more").click();
    await control("restart").click();
    await ready();
    const checkConsole = async () => {
      assert.equal(await control("cartridge").inputValue(), "1");
      assert.deepEqual(await page.evaluate(async () => {
        const { emulator } = await import("./app.js");
        const battery = await emulator.export_smpc_battery();
        return [(await emulator.export_backup_ram())[0], (await emulator.export_cartridge_backup_ram())[524287],
          ...battery.slice(0, 4), ...battery.slice(8, 12)];
      }), consoleData);
    };
    await control("play").click();
    await page.waitForFunction(async () => {
      const { emulator } = await import("./app.js");
      return (await emulator.read_long(0x06001004)) > 0;
    });
    const previous = (await counters())[1];
    await open(2);
    await choose(label(second)).click();
    await ready();
    assert.equal(await text("play"), "Pause", "Reselecting the active BIOS leaves it running");
    assert((await counters())[1] >= previous, "Reselecting the active BIOS preserves guest progress");
    assert.equal((await counters())[0], 0, "The restored guest uses the second BIOS's counter address");
    await open(2);
    await choose(label(first)).click();
    await ready();
    assert.equal(await text("play"), "Play");
    assert.equal(await text("disc-selection"), disc.name);
    await checkConsole();
    await clear();
    await ready();
    assert.equal(await text("active-mode"), "BIOS-less HLE disc");
    await reload();
    assert.equal(await text("bios-selection"), "No BIOS selected.");
    assert.equal(await text("disc-selection"), disc.name);
    assert.equal(await text("disc-state"), "Saved locally");

    // Inactive removal preserves the current selection. The Debug fixture
    // changes only the tab's media. Active removal persists an empty selection.
    await open(2);
    await choose(label(second)).click();
    await ready();
    await open(2);
    await choose("Remove saved copy of " + label(first)).click();
    await listed(1);
    assert.equal(await choose(name).getAttribute("aria-pressed"), "true");
    await local(first);
    await control("view-debug").click();
    await control("fixture").click();
    await open(2);
    assert.equal(await text("bios-picker-selection"), "No BIOS selected.");
    await choose(label(first)).click();
    await ready();
    await open(2);
    await choose("Remove saved copy of " + label(first)).click();
    await listed(1);
    assert.match(await text("bios-picker-notice"), /BIOS selection cleared/);
    await choose("Close").click();
    await reload();
    assert.equal(await text("bios-selection"), "No BIOS selected.");
    await checkConsole();

    await open(1);
    await choose(name).click();
    await ready();
    const saved = await page.evaluate(async id => {
      const db = await new Promise((resolve, reject) => {
        const request = indexedDB.open("saturn-rust-bios");
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
      });
      try {
        return await new Promise((resolve, reject) => {
          const tx = db.transaction("files", "readwrite");
          const store = tx.objectStore("files");
          const records = store.getAll();
          tx.oncomplete = () => resolve(records.result.map(({ id, image }) => [id, image.size]));
          tx.onabort = () => reject(tx.error);
          store.delete(id);
        });
      } finally { db.close(); }
    }, identity(second));
    assert.deepEqual(saved, [[identity(second), second.length]], "Only BIOS bytes are retained in the media library");
    await reload();
    assert.match(await text("error"), /Could not restore the saved BIOS/);
    await control("disc").setInputFiles(disc);
    await page.waitForFunction(() => document.getElementById("disc-state").textContent === "Loaded locally");
    assert(await control("play").isDisabled(), "A missing saved BIOS blocks HLE even with a disc");
    await open(0);
    assert.match(await text("bios-picker-notice"), /Reopen the original file/);
    await local(first);
    assert.equal(await text("active-mode"), "User-provided BIOS");
    await checkConsole();
    await clear();
    await ready();

    // Failed BIOS writes still allow valid firmware in the current session.
    await page.evaluate(() => {
      const transaction = IDBDatabase.prototype.transaction;
      IDBDatabase.prototype.transaction = function (stores, mode, options) {
        if (this.name === "saturn-rust-bios" && mode === "readwrite") throw new DOMException("Test quota exceeded", "QuotaExceededError");
        return transaction.call(this, stores, mode, options);
      };
    });
    await open(1);
    await local(second, "session-only.bin");
    assert.match(await text("bios-notice"), /session only.*could not remember/);
    assert.equal(await text("active-mode"), "User-provided BIOS");
    await checkConsole();
    await reload();
    assert.equal(await text("bios-selection"), "No BIOS selected.");
    await open(1);
    assert.equal(await choose(name).count(), 1);
    assert.equal(await choose("session-only.bin").count(), 0);
    await checkConsole();
    assert.deepEqual(errors, []);
    assert(requests.every(([method, asset, body]) => method === "GET" && asset.startsWith(url) && !body && !/\.(iso|bin|cue)$/.test(asset)),
      "The browser requests public runtime assets only");
  } finally {
    await context.close();
  }
}
