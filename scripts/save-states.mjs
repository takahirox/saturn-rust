import assert from "node:assert/strict";
import { waitForLoadedDisc, waitForGuest } from "./browser-transport.mjs";

export async function saveStates(browser, base) {
  const context = await browser.newContext({ serviceWorkers: "allow" });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const ready = () => page.waitForFunction(() => !document.querySelector("#backup-controls").disabled);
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
    await click("states");
    await click("state-save");
    assert.equal(await rows.count(), 1, await page.locator("#state-message").textContent());
    const worker = page.workers().find(w => w.url().endsWith("/playback-worker.js"));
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
    // Interrupt the transaction after the replacement device puts and
    // renderer swap. The previous console, image and recovery must survive.
    const beforeLoad = await clocks();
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
    page.once("dialog", dialog => dialog.accept());
    await click("state-load");
    assert.equal(await clocks(), at, await page.locator("#state-message").textContent());
    await click("states");
    assert(await page.locator("#state-recovery").isVisible());
    page.once("dialog", dialog => dialog.accept());
    await click("state-delete");
    assert.equal(await rows.count(), 1);
    await rows.first().click();
    await click("state-close");
    await click("play");
    await waitForGuest(page, async at => (await import("./app.js")).emulator.state.clocks > at, at);
    await click("play");
    const later = await clocks();
    await page.waitForFunction(() => document.querySelector("#offline-status").textContent === "Ready for offline use.");
    await context.setOffline(true);
    await page.reload();
    await ready();
    assert.equal(await clocks(), later, await page.locator("#state-status").textContent());
    assert.equal(await page.locator("#play").textContent(), "Resume");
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
    assert(await page.locator("#state-list label").last().locator("input").isChecked());
    page.once("dialog", dialog => dialog.accept());
    await click("state-load");
    await page.waitForFunction(() => document.querySelector("#play").textContent === "Pause");
    await waitForGuest(page, async at => (await import("./app.js")).emulator.state.clocks > at, at);
    await click("play");
    await click("restart");
    await page.reload();
    await ready();
    assert.equal(await clocks(), 0);

    // A second owner commits new native data while the manual picker is
    // open. Neither an explicit Load nor automatic resume can overwrite it.
    await click("play");
    await waitForGuest(page, async () => (await import("./app.js")).emulator.state.frames > 2);
    await click("play");
    const stopped = await clocks();
    await click("states");
    await rows.first().click();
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
      await library.selectDiscCopy(null, () => true);
    });
    await page.reload();
    await ready();
    assert.match(await page.locator("#state-status").textContent(), /Media/);
    assert.equal(await clocks(), 0);
    assert.deepEqual(errors, []);
  } catch (error) {
    console.error(errors, await page.evaluate(() => ["error", "state-status", "state-message", "player-status"].map(id => document.getElementById(id)?.textContent)));
    throw error;
  } finally { await context.close(); }
}
