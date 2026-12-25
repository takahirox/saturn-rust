import assert from "node:assert/strict";
import { waitForGuest, waitForLoadedDisc } from "./browser-transport.mjs";

export function mockWakeLock() {
  const test = window.wake = { requests: [], held: 0, peak: 0, releases: 0 };
  class Sentinel extends EventTarget {
    released = false;
    revoke() {
      if (this.released) return;
      this.released = true;
      test.held--;
      this.dispatchEvent(new Event("release"));
    }
    async release() {
      test.releases++;
      if (test.delayRelease) await new Promise(resolve => { test.finishRelease = resolve; });
      if (test.failRelease) throw new Error("Release refused");
      this.revoke();
    }
  }
  Object.defineProperty(navigator, "wakeLock", { value: {
    async request(type) {
      test.requests.push(type);
      if (test.delayRequest) await new Promise(resolve => { test.finishRequest = resolve; });
      if (test.deny) throw new DOMException("Denied", "NotAllowedError");
      test.peak = Math.max(test.peak, ++test.held);
      return test.lock = new Sentinel();
    },
  } });
}

export async function wakeLockPlayback(browser, url) {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  try {
    const page = await context.newPage(), errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.addInitScript(mockWakeLock);
    await page.goto(url);
    await page.waitForFunction(() => !document.getElementById("controls").disabled);
    const play = page.locator("#play"), more = page.locator("#more");
    const toggle = page.getByRole("checkbox", { name: "Keep screen awake while playing" });
    const check = async (requests, held, status) => {
      await page.waitForFunction(status => document.getElementById("wake-lock-status").textContent.includes(status), status);
      assert.deepEqual(await page.evaluate(() => [wake.requests, wake.held]), [Array(requests).fill("screen"), held]);
    };
    const fields = async () => {
      const from = await page.evaluate(() => machine.state.frames);
      await waitForGuest(page, from => machine.state.frames >= from + 4, from);
    };
    await page.locator("#disc").setInputFiles("web/star-collector.iso");
    await waitForLoadedDisc(page);
    await page.locator("#mute").click();
    await page.evaluate(async () => {
      window.machine = (await import("./app.js")).emulator;
      const start = machine.play.bind(machine);
      machine.play = async () => {
        machine.play = start;
        await new Promise(resolve => { window.startWorker = resolve; });
        return start();
      };
      wake.delayRequest = true;
    });
    await play.evaluate(button => button.click());
    await page.waitForFunction(() => window.startWorker !== undefined);
    await check(0, 0, "inactive");
    await page.evaluate(() => startWorker());
    await check(1, 0, "Requesting");
    await play.click();
    await play.click();
    await fields();
    await check(1, 0, "Requesting");
    await page.evaluate(() => { wake.delayRequest = false; wake.finishRequest(); });
    await check(2, 1, "lock active.");
    assert.equal(await page.evaluate(() => wake.releases), 1, "Discard the stale grant before reacquiring");
    const epoch = await page.evaluate(() => machine.client.epoch);
    await page.locator("#fullscreen").click();
    await page.waitForFunction(() => document.fullscreenElement?.id === "player-shell");
    // Rotate the emulated device without resizing the native fullscreen window.
    const cdp = await context.newCDPSession(page);
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 844, height: 390, deviceScaleFactor: 1, mobile: true, screenWidth: 844, screenHeight: 390,
      screenOrientation: { type: "landscapePrimary", angle: 90 },
    });
    await page.waitForFunction(() => innerWidth === 844 && innerHeight === 390);
    await check(2, 1, "lock active.");
    await page.locator("#exit-fullscreen").click();
    await more.click();
    await page.locator("#direction").selectOption("dpad");
    assert(await toggle.isChecked());
    await fields();
    await check(2, 1, "lock active.");

    await page.evaluate(() => { wake.delayRelease = true; });
    await toggle.uncheck();
    await toggle.check();
    await check(2, 1, "Releasing");
    await page.evaluate(() => { wake.delayRelease = false; wake.finishRelease(); });
    await check(3, 1, "lock active.");
    await toggle.uncheck();
    await check(3, 0, "inactive");
    await fields();
    await page.evaluate(() => { wake.deny = true; });
    await toggle.check();
    await fields();
    await check(4, 0, "unavailable");
    await page.evaluate(() => { wake.deny = false; });
    await page.locator("#player-options .dialog-header button").click();
    await check(5, 1, "lock active.");
    await page.evaluate(() => wake.lock.revoke());
    await fields();
    await check(5, 0, "unavailable");
    await page.locator("#screen").press("ArrowRight");
    await check(6, 1, "lock active.");
    assert.equal(await page.evaluate(() => machine.client.epoch), epoch);

    await more.click();
    await page.locator("#states").click();
    await check(6, 0, "inactive");
    await page.evaluate(() => { wake.delayRequest = true; });
    await page.locator("#state-close").click();
    await check(7, 0, "Requesting");
    const transition = type => page.evaluate(type =>
      window.dispatchEvent(new PageTransitionEvent(type, { persisted: true })), type);
    await transition("pagehide");
    await page.evaluate(() => { wake.delayRequest = false; wake.finishRequest(); });
    await check(7, 0, "inactive");
    await transition("pageshow");
    await check(8, 1, "lock active.");
    await page.evaluate(() => { wake.failRelease = true; });
    await play.click();
    await check(8, 1, "Could not release");
    await page.evaluate(() => { wake.failRelease = false; });
    await play.click();
    await check(8, 1, "lock active.");

    // Retry once on lift-off, even if a drag suppresses the click or a tap
    // produces a click after the request has already been denied.
    await page.evaluate(() => { wake.lock.revoke(); wake.deny = true; });
    const pad = page.locator("#dpad");
    await pad.scrollIntoViewIfNeeded();
    const box = await pad.boundingBox();
    const touch = (type, x) => cdp.send("Input.dispatchTouchEvent", {
      type, touchPoints: x === undefined ? [] : [{ x: box.x + box.width * x, y: box.y + box.height / 2 }],
    });
    await touch("touchStart", .2);
    await touch("touchMove", .8);
    await fields();
    await check(8, 0, "unavailable");
    await touch("touchEnd");
    await fields();
    await check(9, 0, "unavailable");
    const buttonA = page.locator('[data-mask="64"]');
    await buttonA.tap();
    await fields();
    await check(10, 0, "unavailable");
    await page.evaluate(() => { wake.deny = false; });
    await buttonA.tap();
    await check(11, 1, "lock active.");
    await page.evaluate(() => wake.lock.revoke());
    await pad.locator(".right").tap();
    await check(12, 1, "lock active.");

    await play.click();
    await check(12, 0, "inactive");
    await transition("pagehide");
    await transition("pageshow");
    await page.waitForFunction(() => document.getElementById("main").getAttribute("aria-busy") === "false");
    assert.equal(await play.textContent(), "Resume");
    await check(12, 0, "inactive");
    assert.equal(await page.evaluate(() => wake.peak), 1);
    assert.deepEqual(errors, []);
  } finally { await context.close(); }
}
