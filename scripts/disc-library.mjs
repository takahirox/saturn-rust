import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { waitForGuest, waitForLoadedDisc } from "./browser-transport.mjs";

const file = (name, buffer) => ({ name, buffer, mimeType: "application/octet-stream" });
const hash = bytes => createHash("sha256").update(bytes).digest("hex");
const MiB = 1024 * 1024;

async function inventory(page) {
  return page.evaluate(async () => {
    const db = await new Promise((resolve, reject) => {
      const request = indexedDB.open("saturn-rust-discs");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const { entries, selected } = await new Promise((resolve, reject) => {
      const tx = db.transaction(["entries", "preferences"]);
      const records = tx.objectStore("entries").getAll();
      const selection = tx.objectStore("preferences").get("selected");
      tx.oncomplete = () => resolve({ entries: records.result, selected: selection.result });
      tx.onabort = () => reject(tx.error);
    });
    db.close();
    const root = await navigator.storage.getDirectory();
    const roots = [];
    for await (const name of root.keys()) roots.push(name);
    const directories = {};
    if (roots.includes("saturn-rust-discs")) {
      const library = await root.getDirectoryHandle("saturn-rust-discs");
      for await (const [name, folder] of library.entries()) {
        const files = [];
        for await (const [key, handle] of folder.entries()) {
          const data = await handle.getFile();
          const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", await data.arrayBuffer()));
          files.push([key, data.size, Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join("")]);
        }
        directories[name] = files.sort(([a], [b]) => Number(a) - Number(b));
      }
    }
    return { entries, selected, directories, roots };
  });
}

export async function discLibrary(browser, url) {
  const iso = file("prism-courier.iso", await readFile("web/prism-courier.iso"));
  const chd = file("mixed-cdlz.chd", await readFile("tests/fixtures/chd/mixed-cdlz.chd"));
  const cue = file("cd-rw.cue", await readFile("tests/fixtures/cd-rw.cue"));
  const tracks = [
    file("CD-RW.SRW", await readFile("tests/fixtures/cd-rw.srw")),
    file("cd-rw-audio.bin", await readFile("tests/fixtures/cd-rw-audio.bin")),
    file("cd-rw.iso", await readFile("tests/fixtures/cd-rw.iso")),
  ];
  const extra = file("unreferenced.bin", Buffer.from("unrelated"));
  const context = await browser.newContext();
  try {
    await context.addInitScript(() => {
      const io = window.discIo = { roots: 0, files: 0, reads: [], writes: [] };
      const getDirectory = StorageManager.prototype.getDirectory;
      StorageManager.prototype.getDirectory = function () { io.roots++; return getDirectory.call(this); };
      const getFile = FileSystemFileHandle.prototype.getFile;
      FileSystemFileHandle.prototype.getFile = function () { io.files++; return getFile.call(this); };
      const read = Blob.prototype.arrayBuffer;
      Blob.prototype.arrayBuffer = function () { io.reads.push(this.size); return read.call(this); };
      const write = FileSystemWritableFileStream.prototype.write;
      FileSystemWritableFileStream.prototype.write = function (chunk) {
        io.writes.push(chunk.size);
        return write.call(this, chunk);
      };
    });
    const page = await context.newPage();
    const requests = [], errors = [];
    page.on("request", request => requests.push([request.url(), request.method(), request.postData()]));
    page.on("pageerror", error => errors.push(error.message));
    const control = id => page.locator("#" + id);
    const text = id => control(id).textContent();
    const initialized = () => page.waitForFunction(() => !document.getElementById("controls").disabled);
    const reload = async () => { await page.reload(); await initialized(); };
    const open = async (count, { duringRepair = false } = {}) => {
      if (duringRepair) await control("disc-choose").evaluate(button => button.click());
      else await control("disc-choose").click();
      assert(await page.getByRole("dialog", { name: "My discs" }).isVisible());
      await page.waitForFunction(count => document.querySelectorAll("#disc-list li").length === count &&
        document.getElementById("disc-library-usage").textContent.includes("used by My discs"), count);
    };
    const close = () => page.getByRole("button", { name: "Close", exact: true }).click();
    const clear = async ({ abort = false } = {}) => {
      await page.evaluate(() => {
        const remove = IDBObjectStore.prototype.delete;
        IDBObjectStore.prototype.delete = function (key) {
          const request = remove.call(this, key);
          if (this.transaction.db.name === "saturn-rust-discs" && this.name === "preferences" && key === "selected") {
            IDBObjectStore.prototype.delete = remove;
            window.finishDiscClear = abort => {
              delete window.finishDiscClear;
              if (abort) this.transaction.abort();
            };
            // Keep the real transaction open even after its delete request succeeds.
            const hold = () => {
              if (window.finishDiscClear) this.get(key).onsuccess = hold;
            };
            request.onsuccess = hold;
          }
          return request;
        };
      });
      await control("disc-clear").evaluate(button => button.click());
      await page.waitForFunction(() => Boolean(window.finishDiscClear));
      assert.equal(await text("disc-state"), "Clearing disc…");
      assert.notEqual(await text("disc-selection"), "No disc selected.");
      await page.evaluate(abort => window.finishDiscClear(abort), abort);
      await page.waitForFunction(() => document.getElementById("disc-selection").textContent === "No disc selected.");
    };
    const pick = async name => {
      await control("disc-list").getByRole("button", { name }).click();
      await page.waitForFunction(() => document.getElementById("main").getAttribute("aria-busy") === "false");
    };
    const stats = () => page.evaluate(() => window.discIo);
    const retired = () => page.evaluate(async () => (await import("./app.js")).emulator.instruction_count());
    const importFiles = async files => {
      await control("disc").setInputFiles(files);
      await page.waitForFunction(() => document.getElementById("disc-state").textContent === "Loaded locally" &&
        !document.getElementById("play").disabled);
    };
    const startRepair = async () => {
      await page.evaluate(() => {
        const getDirectoryHandle = FileSystemDirectoryHandle.prototype.getDirectoryHandle;
        FileSystemDirectoryHandle.prototype.getDirectoryHandle = async function (name, options) {
          const handle = await getDirectoryHandle.call(this, name, options);
          if (this.name === "saturn-rust-discs" && options?.create) {
            FileSystemDirectoryHandle.prototype.getDirectoryHandle = getDirectoryHandle;
            await new Promise(resume => { window.discRepair = { folder: handle.name, resume }; });
          }
          return handle;
        };
      });
      await control("disc").setInputFiles(chd);
      await page.waitForFunction(() => Boolean(window.discRepair));
    };
    const finishRepair = () => page.evaluate(() => {
      const { folder, resume } = window.discRepair;
      delete window.discRepair;
      resume();
      return folder;
    });
    const playAndCheck = async (address, expected) => {
      assert.equal(await text("disc-state"), "Saved locally");
      await control("play").click();
      await waitForGuest(page, async ({ address, expected }) =>
        (await (await import("./app.js")).emulator.read_long(address)) === expected, { address, expected });
      assert.equal(await text("active-mode"), "BIOS-less HLE disc");
      await control("play").click();
    };
    const assertOriginal = (saved, entry, format, files) => {
      assert.match(entry.folder, /^[a-f0-9-]{36}$/);
      assert.deepEqual(Object.keys(entry).sort(), ["components", "folder", "format", "id", "name", "size"]);
      assert.equal(entry.format, format);
      assert.equal(entry.name, files[0].name);
      assert.deepEqual(entry.components, files.map(({ name, buffer }) => ({ name, size: buffer.length })));
      assert.equal(entry.size, files.reduce((size, { buffer }) => size + buffer.length, 0));
      assert.deepEqual(saved.directories[entry.folder], files.map(({ buffer }, i) => [String(i), buffer.length, hash(buffer)]));
    };

    await page.goto(url);
    await initialized();
    await open(0);
    assert.equal(await page.evaluate(() => document.activeElement.textContent), "Close");
    const [picker] = await Promise.all([page.waitForEvent("filechooser"), control("disc-open-local").press("Enter")]);
    await picker.setFiles(iso);
    await waitForLoadedDisc(page);
    await importFiles(chd);
    await importFiles([tracks[2], cue, extra, ...tracks.slice(0, 2)]);
    let saved = await inventory(page);
    assert.deepEqual(saved.roots, ["saturn-rust-discs"]);
    const byName = name => saved.entries.find(entry => entry.name === name);
    assertOriginal(saved, byName(iso.name), "iso", [iso]);
    assertOriginal(saved, byName(chd.name), "chd", [chd]);
    assertOriginal(saved, byName(cue.name), "cue", [cue, ...tracks]);
    assert.equal(saved.selected, byName(cue.name).id);
    const beforeDuplicate = saved;
    await importFiles([cue, ...[...tracks].reverse()]);
    assert.deepEqual(await inventory(page), beforeDuplicate, "CUE reimport reuses one copy despite selection order and unrelated files");

    await reload();
    assert.deepEqual(await stats(), { roots: 0, files: 0, reads: [], writes: [] });
    assert.equal(await text("disc-selection"), cue.name);
    assert.equal(await text("play"), "Play");
    assert.equal(await retired(), "0");
    await open(3);
    assert.match(await text("disc-library-usage"), /KiB used by My discs.*available for this site/);
    assert.equal(await control("disc-list").getByRole("button", { name: /^cd-rw\.cue ·/ }).getAttribute("aria-pressed"), "true");
    assert.equal((await stats()).roots, 0, "Listing never enters OPFS");
    await page.keyboard.press("Escape");
    assert.equal(await page.evaluate(() => document.activeElement.id), "disc-choose");
    await playAndCheck(0x06010000, 0x3800); // Original SRW1 pack via CD FIFO.
    assert.equal((await stats()).files, 4, "Only the selected CUE components were opened");

    await open(3);
    await pick(/^mixed-cdlz\.chd ·/);
    await playAndCheck(0x06010014, 393984); // Hardware Lab guest DMA checksum.
    await open(3);
    await pick(/^prism-courier\.iso ·/);
    await playAndCheck(0x06018004, 112); // Prism Courier's original starting Y position.
    await clear({ abort: true });
    assert.match(await text("disc-notice"), /cleared for this session.*could not remember the change/i);
    await reload();
    assert.equal(await text("disc-selection"), iso.name);
    await clear();
    await reload();
    assert.equal(await text("disc-selection"), "No disc selected.");
    assert(await control("play").isDisabled());
    await open(3);
    assert.equal(await control("disc-list").getByRole("button", { name: /^prism-courier\.iso ·/ }).getAttribute("aria-pressed"), "false");
    assert.deepEqual(await inventory(page), { ...beforeDuplicate, selected: undefined });
    await close();

    // Aborting the metadata removal must leave both the selection and its bytes intact.
    await open(3);
    await pick(/^prism-courier\.iso ·/);
    const beforeAbortedRemoval = await inventory(page);
    assert.equal(beforeAbortedRemoval.selected, byName(iso.name).id);
    await page.evaluate(() => {
      const remove = IDBObjectStore.prototype.delete;
      IDBObjectStore.prototype.delete = function (key) {
        const request = remove.call(this, key);
        if (this.transaction.db.name === "saturn-rust-discs" && this.name === "preferences" && key === "selected") {
          IDBObjectStore.prototype.delete = remove;
          request.addEventListener("success", () => this.transaction.abort());
        }
        return request;
      };
    });
    await open(3);
    await pick("Remove saved copy of " + iso.name);
    assert.equal(await text("disc-library-status"), "Could not remove the saved disc. Try again.");
    await reload();
    assert.equal(await text("disc-selection"), iso.name);
    assert.deepEqual(await inventory(page), beforeAbortedRemoval);
    await playAndCheck(0x06018004, 112);

    await open(3);
    await pick("Remove saved copy of " + iso.name);
    assert.equal(await text("disc-library-status"), "Saved copy removed.");
    const afterRetry = await inventory(page);
    assert.deepEqual(afterRetry.entries, beforeAbortedRemoval.entries.filter(entry => entry.id !== byName(iso.name).id));
    assert.equal(afterRetry.directories[byName(iso.name).folder], undefined);
    assert.equal(afterRetry.selected, undefined);
    await reload();
    assert.equal(await text("disc-selection"), "No disc selected.");

    // Keep the ISO in the library for the later inventory checks.
    await importFiles(iso);

    // Equal-length files with the same name and a difference far from the ends.
    const name = "large-" + "archive".repeat(16) + ".iso";
    const padded = Buffer.alloc(12 * MiB);
    iso.buffer.copy(padded);
    const changed = Buffer.from(padded);
    changed[6 * MiB] = 0x7a;
    await page.evaluate(() => { window.discIo.reads = []; window.discIo.writes = []; });
    await importFiles(file(name, padded));
    const copied = await stats();
    assert.deepEqual(copied.reads.filter(size => size > MiB), [padded.length], "Only the transport reads the full image");
    assert.equal(copied.writes.reduce((sum, size) => sum + size, 0), padded.length);
    assert.equal(Math.max(...copied.writes), MiB);
    await page.evaluate(() => { window.discIo.writes = []; });
    await importFiles(file(name, padded));
    assert.deepEqual((await stats()).writes, []);
    await importFiles(file(name, changed));
    saved = await inventory(page);
    const variants = saved.entries.filter(entry => entry.name === name);
    assert.equal(variants.length, 2);
    assert.equal(new Set(variants.map(entry => entry.folder)).size, 2);
    assertOriginal(saved, variants.find(entry => entry.id === saved.selected), "iso", [file(name, changed)]);

    for (const viewport of [{ width: 1280, height: 800 }, { width: 320, height: 568 }]) {
      await page.setViewportSize(viewport);
      await open(5);
      const selected = control("disc-list").locator("[aria-pressed=true]");
      assert.equal(await selected.count(), 1);
      assert.match(await selected.textContent(), /12\.0 MiB/);
      assert(await selected.evaluate(button => {
        const dialog = button.closest("dialog");
        const bounds = dialog.getBoundingClientRect();
        return bounds.left >= 0 && bounds.right <= innerWidth && bounds.bottom <= innerHeight &&
          dialog.scrollWidth === dialog.clientWidth && button.scrollWidth === button.clientWidth;
      }));
      await close();
    }

    // Interrupted OPFS cleanup remains retryable, and deletion preserves BIOS and console data.
    const bios = Buffer.alloc(524288);
    for (const line of (await readFile("tests/fixtures/bios-only.hex", "utf8")).trim().split("\n")) {
      if (line.startsWith("#")) continue;
      const [at, ...words] = line.split(/\s+/).map(value => parseInt(value, 16));
      words.forEach((word, i) => bios.writeUInt16BE(word, at + i * 2));
    }
    await control("bios").setInputFiles(file("original-bios.bin", bios));
    await page.waitForFunction(() => !document.getElementById("play").disabled);
    await control("cartridge").selectOption("1");
    const consoleData = () => page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      return [(await emulator.export_backup_ram())[42], (await emulator.export_cartridge_backup_ram())[42]];
    });
    await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      await emulator.import_backup_ram(new Uint8Array(32768).fill(0x4a));
      await emulator.import_cartridge_backup_ram(new Uint8Array(524288).fill(0x5b));
    });
    const removalTarget = variants.find(entry => entry.id === saved.selected);
    const removeVariant = "Remove saved copy of " + name + " · " + removalTarget.id.slice(0, 12);
    await page.evaluate(folder => {
      const remove = FileSystemDirectoryHandle.prototype.removeEntry;
      FileSystemDirectoryHandle.prototype.removeEntry = async function (name, options) {
        if (this.name === "saturn-rust-discs" && name === folder) {
          FileSystemDirectoryHandle.prototype.removeEntry = remove;
          throw new DOMException("Test removal failure", "NotAllowedError");
        }
        return remove.call(this, name, options);
      };
    }, removalTarget.folder);
    await open(5);
    await pick(removeVariant);
    assert.equal(await text("disc-library-status"), "Could not finish removing the saved disc. Try again.");
    assert.equal(await text("disc-selection"), "No disc selected.");
    const pendingRemoval = await inventory(page);
    assert.equal(pendingRemoval.selected, undefined);
    assert.deepEqual(pendingRemoval.directories, saved.directories);
    await reload();
    assert.equal(await text("disc-selection"), "No disc selected.");
    await open(5);
    assert(await control("disc-list").getByRole("button", { name: /Removal pending$/ }).isDisabled());
    await pick(removeVariant);
    await page.waitForFunction(() => document.querySelectorAll("#disc-list li").length === 4);
    const afterDelete = await inventory(page);
    assert.equal(afterDelete.selected, undefined);
    assert.equal(afterDelete.directories[removalTarget.folder], undefined);
    await close();
    await reload();
    assert.equal(await text("disc-selection"), "No disc selected.");
    assert.equal(await text("bios-selection"), "original-bios.bin");
    assert.equal(await control("cartridge").inputValue(), "1");
    assert.deepEqual(await consoleData(), [0x4a, 0x5b]);

    // A missing copy is still a selection and attempting Play must fail closed.
    const entry = byName(chd.name);
    await page.evaluate(async folder => {
      const root = await navigator.storage.getDirectory();
      const library = await root.getDirectoryHandle("saturn-rust-discs");
      await (await library.getDirectoryHandle(folder)).removeEntry("0");
    }, entry.folder);
    await open(4);
    await pick(/^mixed-cdlz\.chd ·/);
    await reload();
    assert.equal((await stats()).files, 0);
    assert.equal(await text("disc-selection"), chd.name);
    await control("play").click();
    await page.waitForFunction(() => document.getElementById("error").textContent.includes("Retry in My discs"));
    assert.equal(await retired(), "0", "A failed saved disc must not fall back to the restored BIOS");
    assert(await control("play").isDisabled());
    await open(4);
    await pick(/^mixed-cdlz\.chd ·/); // Explicit retry.
    await control("play").click();
    await page.waitForFunction(() => document.getElementById("error").textContent.includes("Could not open the saved disc"));
    await control("disc-clear").click();
    await page.waitForFunction(() => !document.getElementById("play").disabled);

    // Keep the picker open across repair so the row predates the new folder.
    await startRepair();
    await open(4, { duringRepair: true });
    const chdRow = control("disc-list").getByRole("button", { name: /^mixed-cdlz\.chd ·/ });
    assert.equal(await chdRow.getAttribute("aria-pressed"), "false");
    await finishRepair();
    await page.waitForFunction(() => document.getElementById("main").getAttribute("aria-busy") === "false");
    assert.equal(await text("disc-state"), "Loaded locally");
    assert.equal(await chdRow.getAttribute("aria-pressed"), "true");
    const repaired = await inventory(page);
    assertOriginal(repaired, repaired.entries.find(copy => copy.id === entry.id), "chd", [chd]);
    assert.equal(repaired.entries.length, 4);
    assert.equal(repaired.directories[entry.folder], undefined);
    const beforePick = (await stats()).files;
    await pick(/^mixed-cdlz\.chd ·/);
    assert.equal(await text("disc-state"), "Saved locally");
    assert.equal((await stats()).files, beforePick);
    await control("play").click();
    await waitForGuest(page, async () => (await (await import("./app.js")).emulator.read_long(0x06001000)) > 0);
    assert.equal(await text("active-mode"), "User-provided BIOS");
    assert.equal(await text("disc-state"), "Cover closed · Disc inserted");
    assert.equal((await stats()).files, beforePick + 1);

    // Rejection and picker cancellation preserve the accepted disc and saved copies.
    await reload();
    await control("disc").setInputFiles(file("invalid.iso", Buffer.alloc(1)));
    await page.waitForFunction(() => document.getElementById("error").textContent.includes("complete 2048-byte-sector ISO"));
    await open(4);
    await control("disc").dispatchEvent("cancel");
    await close();
    assert.equal(await text("disc-selection"), chd.name);
    assert.deepEqual(await inventory(page), repaired);

    await reload();
    assert.equal(await text("bios-selection"), "original-bios.bin");
    assert.equal(await text("disc-selection"), chd.name);
    assert.equal((await stats()).files, 0);
    assert.equal(await retired(), "0");

    // A removal queued while reimport repairs a copy must delete the replacement folder.
    const currentCopy = repaired.entries.find(copy => copy.id === entry.id);
    await page.evaluate(async folder => {
      const root = await navigator.storage.getDirectory();
      const library = await root.getDirectoryHandle("saturn-rust-discs");
      await (await library.getDirectoryHandle(folder)).removeEntry("0");
    }, currentCopy.folder);
    await startRepair();
    await open(4, { duringRepair: true });
    await control("disc-list").getByRole("button", { name: "Remove saved copy of " + chd.name }).click();
    await page.waitForFunction(() => document.getElementById("disc-picker-actions").disabled);
    const replacementFolder = await finishRepair();
    assert.notEqual(replacementFolder, currentCopy.folder);
    await page.getByText("Saved copy removed.", { exact: true }).waitFor();
    const afterRepairDelete = await inventory(page);
    assert.deepEqual(afterRepairDelete.entries, repaired.entries.filter(copy => copy.id !== entry.id));
    assert.equal(afterRepairDelete.selected, undefined);
    assert.equal(afterRepairDelete.directories[replacementFolder], undefined, "The replacement OPFS folder was removed");

    assert.deepEqual(errors, []);
    assert(requests.every(([target, method, body]) => target.startsWith(url) && method === "GET" && body === null));
    assert(!requests.some(([target]) => /\.(iso|chd|cue|bin|srw)$/.test(target)));
    console.log("My discs passed: original ISO, CHD, CUE/BINARY and SRW1 files, guest data after restore, bounded copying, identity, layout, deletion and missing-copy recovery.");
  } finally {
    await context.close();
  }
  await storageFailures(browser, url, iso, [cue, ...tracks]);
}

async function storageFailures(browser, url, iso, mixed) {
  for (const quota of [false, true]) {
    const context = await browser.newContext();
    try {
      const page = await context.newPage();
      await page.goto(url);
      await page.waitForFunction(() => !document.getElementById("controls").disabled);
      if (quota) {
        await page.locator("#disc").setInputFiles(iso);
        await waitForLoadedDisc(page);
      }
      const before = await inventory(page);
      await page.evaluate(quota => {
        if (!quota) Object.defineProperty(navigator.storage, "getDirectory", { value: undefined, configurable: true });
        else {
          const write = FileSystemWritableFileStream.prototype.write;
          let writes = 0;
          FileSystemWritableFileStream.prototype.write = function (chunk) {
            if (++writes === 2) throw new DOMException("Test storage full", "QuotaExceededError");
            return write.call(this, chunk);
          };
        }
      }, quota);
      await page.locator("#disc").setInputFiles(quota ? mixed : iso);
      await waitForLoadedDisc(page);
      assert.match(await page.locator("#disc-notice").textContent(), /this session only.*could not remember/);
      await page.locator("#play").click();
      await waitForGuest(page, async ({ address, expected }) =>
        (await (await import("./app.js")).emulator.read_long(address)) === expected,
      quota ? { address: 0x060103fc, expected: 0x600d } : { address: 0x06018004, expected: 112 });
      await page.locator("#play").click();
      if (!quota) await page.evaluate(() => { delete navigator.storage.getDirectory; });
      const saved = await inventory(page);
      assert.deepEqual(saved.entries, before.entries);
      assert.deepEqual(saved.directories, before.directories);
      assert.equal(saved.selected, undefined);
      await page.reload();
      await page.waitForFunction(() => !document.getElementById("controls").disabled);
      assert.equal(await page.locator("#disc-selection").textContent(), "No disc selected.");
    } finally {
      await context.close();
    }
  }
  console.log("My discs failure paths passed: unavailable OPFS, partial-write quota failure, cleanup and session-only guest playback.");
}
