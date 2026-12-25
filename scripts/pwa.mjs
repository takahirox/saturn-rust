import { saveStates } from "./save-states.mjs";
import { wakeLockPlayback } from "./wake-lock.mjs";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { appendFile, copyFile, cp, readFile, rename, symlink } from "node:fs/promises";
import { join, resolve } from "node:path";
import { waitForGuest, waitForLoadedDisc } from "./browser-transport.mjs";
import { backupIncrementGuest } from "./console-saves.mjs";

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
    await ready(online);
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
    await pauseAndClose(playing);

    const updated = await bootOffline(context, base + "index.html", 3);
    assert.equal(await updated.evaluate(async () => (await import("./app.js")).updated), true);
    assert.notEqual(await shell(updated, base, assets), original);
    const names = await updated.evaluate(() => caches.keys());
    assert(other.every(name => names.includes(name)));
    assert.deepEqual(errors, []);
  } finally {
    await context.close();
    await serve(resolve("web"));
  }
}
