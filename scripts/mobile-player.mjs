import assert from "node:assert/strict";
import { waitForGuest, waitForLoadedDisc } from "./browser-transport.mjs";

export async function mobilePlayer(browser, url) {
  const context = await browser.newContext({
    viewport: { width: 568, height: 320 }, hasTouch: true, isMobile: true,
  });
  try {
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.addInitScript(() => {
      const mode = new URL(location.href).searchParams.get("storage");
      window.permissionCalls = [];
      if (mode === "blocked") {
        Object.defineProperty(window, "localStorage", { get() { throw new DOMException("Denied"); } });
        Object.defineProperty(navigator, "storage", { value: undefined });
      } else if (mode === "unsupported") {
        navigator.storage.persisted = navigator.storage.persist = undefined;
        Object.defineProperty(navigator, "wakeLock", { value: undefined });
      } else {
        navigator.storage.persisted = async () => {
          window.permissionCalls.push("check");
          if (mode === "pending") await new Promise(resolve => { window.finishCheck = resolve; });
          return mode === "granted";
        };
        navigator.storage.persist = async () => {
          window.permissionCalls.push("request");
          if (mode === "throws") throw new DOMException("Denied");
          return mode !== "deny";
        };
      }
    });
    const calls = () => page.evaluate(() => window.permissionCalls);
    const load = async mode => {
      await page.goto(url + "?storage=" + mode);
      await page.waitForFunction(() => !document.getElementById("controls").disabled);
      assert.deepEqual(await calls(), [], "No permission check on load or restore");
    };
    const more = page.locator("#more");
    const menu = page.locator("#player-options");
    const toggle = page.locator("#toggle-pads");
    const settings = () => page.evaluate(async () => {
      const { audio } = await import("./app.js");
      const $ = id => document.getElementById(id);
      return [audio.volume, audio.muted, $("display-filter").value, $("direction").value, $("slide-input").checked, $("touch-controls").hidden];
    });
    const defaults = [1, false, "s-video", "fixed", true, false];
    const play = page.locator("#play");
    const playAndSave = async () => {
      await play.tap();
      await waitForGuest(page, async () => (await import("./app.js")).emulator.state.frames > 2);
      await play.tap();
      await page.waitForFunction(() => document.getElementById("main").getAttribute("aria-busy") === "false");
      assert.equal(await page.evaluate(async () => {
        const { emulator } = await import("./app.js");
        return (await emulator.saveState("session"))?.playing;
      }), false);
      assert.doesNotMatch(await page.locator("#state-status").textContent(), /saved locally/);
    };
    const importDisc = async () => {
      await page.locator("#disc").setInputFiles("web/star-collector.iso");
      await waitForLoadedDisc(page);
    };
    await load("deny");
    assert.deepEqual(await settings(), defaults);
    // The native app's link is for Android alone: not beside the buttons here.
    assert(await page.locator("#insert-bios").isVisible());
    assert.equal(await page.locator("#android-app").getAttribute("hidden"), "");
    await page.locator("#insert-bios").press("Enter");
    await page.locator("#bios-picker").waitFor();
    await page.keyboard.press("Escape");
    assert(await page.locator("#insert-bios").evaluate(node => node === document.activeElement));
    await page.locator("#insert-disc").tap();
    const [files] = await Promise.all([page.waitForEvent("filechooser"), page.locator("#disc-open-local").tap()]);
    await files.setFiles("web/star-collector.iso");
    await page.waitForFunction(() => !document.getElementById("play").disabled);
    assert.equal(await page.locator("#play").textContent(), "Play");
    assert.equal(await page.locator("#player-status").textContent(), "Disc ready");
    assert.deepEqual(await calls(), ["check", "request"], "Local disc import");
    await importDisc();
    assert.deepEqual(await calls(), ["check", "request"], "No retry after denial");
    await page.locator("#volume").press("Home");
    await page.locator("#volume").press("ArrowRight");
    await page.locator("#mute").tap();
    await more.focus();
    await page.keyboard.press("Enter");
    assert(await menu.isVisible());
    await page.locator("#direction").selectOption("floating");
    await menu.getByLabel("Slide input").uncheck();
    await page.locator("#display-filter").selectOption("clean");
    await toggle.tap();
    await load("pending");
    assert.deepEqual(await settings(), [.01, true, "clean", "floating", false, true]);
    assert.equal(await page.locator("#volume-value").textContent(), "1%");
    assert.equal(await page.locator("#mute").getAttribute("aria-pressed"), "true");
    assert.equal(await page.locator("#persist, #persist-status").count(), 0);
    assert.doesNotMatch(await page.locator("#settings").textContent(), /persistent storage/i);
    assert.equal(await page.locator("#settings #backup-controls legend").first().textContent(), "Save management");
    assert.equal(await page.locator("#disc-selection").textContent(), "star-collector.iso");
    await playAndSave();
    assert.deepEqual(await calls(), ["check"], "Play with a remembered disc starts the check without waiting");
    await importDisc();
    await page.evaluate(() => window.finishCheck());
    assert.deepEqual(await calls(), ["check", "request"], "Import shares the pending Play attempt");

    const cdp = await context.newCDPSession(page);
    const insets = { top: 14, left: 44, right: 44, bottom: 20 };
    await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets });
    const picture = page.locator("#screen");
    const full = page.locator("#fullscreen");
    const enterFullscreen = async fallback => {
      await page.evaluate(fallback => {
        if (fallback) Object.defineProperty(document, "fullscreenEnabled", { value: false, configurable: true });
        else delete document.fullscreenEnabled;
      }, fallback);
      await full.tap();
      await page.waitForFunction(() => document.activeElement.id === "screen");
      assert.equal(await page.evaluate(() => Boolean(document.fullscreenElement)), !fallback);
    };
    const geometry = () => page.evaluate(() => {
      const shell = document.getElementById("player-shell");
      return [...shell.querySelectorAll("#screen, #dpad, button, #volume")].filter(node => node.offsetWidth)
        .map(node => node.getBoundingClientRect().toJSON());
    });
    await page.evaluate(() => scrollTo(0, 0));
    const hidden = await geometry();
    let visible;
    for (const fallback of [null, false, true]) {
      if (fallback !== null) await enterFullscreen(fallback);
      assert.deepEqual(await geometry(), hidden, "Same pad-free controls and image as the normal page");
      const large = await picture.boundingBox();
      await more.tap();
      assert.equal(await toggle.textContent(), "Show touch pads");
      await toggle.tap();
      const small = await picture.boundingBox();
      visible ??= await geometry();
      assert.deepEqual(await geometry(), visible, "Same pads, actions and image as the normal page");
      assert.deepEqual(await settings(), [.01, true, "clean", "floating", false, false]);
      assert.equal(small.x + small.width / 2, 284);
      assert.equal(small.y + small.height / 2, 157);
      assert(large.width > small.width && Math.abs(large.width / large.height - 4/3) < .001);
      assert(await page.evaluate(() => {
        const shell = document.getElementById("player-shell");
        return shell.scrollHeight <= innerHeight && [...shell.querySelectorAll("#screen, #dpad, button")].every(node => {
          const b = node.getBoundingClientRect();
          if (!b.width) return true;
          return b.left >= 44 && b.right <= innerWidth - 44 && b.top >= 14 && b.bottom <= innerHeight - 20 &&
            b.width >= 44 && b.height >= 44 && node.contains(document.elementFromPoint(b.x + b.width/2, b.y + b.height/2));
        });
      }), "Picture, pads and toolbar fit within all four safe insets");
      await more.tap();
      assert(await menu.locator("#volume").isVisible(), "Short gutters move the slider to More");
      await toggle.tap();
      assert.deepEqual(await picture.boundingBox(), large);
      if (fallback === null) continue;
      if (fallback) await page.keyboard.press("Escape");
      else await page.locator("#exit-fullscreen").tap();
      await page.waitForFunction(() => document.activeElement.id === "fullscreen");
    }

    await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets: {} });
    await page.evaluate(() => localStorage.setItem("saturn-rust-player", JSON.stringify({
      muted: "false", volume: -1, filter: "invalid", padsVisible: 1, direction: "analog", slideInput: "false", syncClock: "false",
    })));
    await page.evaluate(async () => (await import("./player-settings.js")).savePreferences({ keepAwake: "false" }));
    await load("granted");
    assert.deepEqual(await settings(), defaults);
    assert(await page.locator("#sync-startup").isChecked(), "Only boolean false opts out");
    assert(await page.locator("#keep-awake").isChecked(), "Only boolean false disables the wake lock");
    await importDisc();
    assert.deepEqual(await calls(), ["check"], "Already granted");
    await page.evaluate(() => localStorage.setItem("saturn-rust-player", "{"));
    await load("throws");
    assert.deepEqual(await settings(), defaults);
    await playAndSave();
    assert.deepEqual(await calls(), ["check", "request"], "Rejection does not block playback or saving");
    // Existing profiles can have an explicit D-pad choice and no slide preference.
    await page.evaluate(() => localStorage.setItem("saturn-rust-player", JSON.stringify({ direction: "dpad" })));
    await load("unsupported");
    assert.deepEqual(await settings(), [1, false, "s-video", "dpad", true, false]);
    assert.equal(await play.textContent(), "Resume");
    assert.match(await page.locator("#wake-lock-status").textContent(), /unavailable/);
    await importDisc();
    await playAndSave();
    assert.deepEqual(await calls(), []);

    // With less than 432px of usable width, the pads and toolbar stack below the picture.
    await page.setViewportSize({ width: 480, height: 240 });
    await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets });
    for (const [mode, fallback] of [["normal", null], ["fullscreen", false], ["full window", true]]) {
      await load("blocked");
      await importDisc();
      if (fallback !== null) await enterFullscreen(fallback);
      assert(await page.locator("#dpad").isVisible());
      for (const action of ["Play", "Resume"]) {
        assert.equal(await play.textContent(), action);
        await play.evaluate(button => button.scrollIntoView({ block: "end" }));
        assert(await picture.evaluate(node => node.getBoundingClientRect().bottom <= 0),
          `${mode} scrolls the picture out of view to reach ${action}`);
        await play.tap();
        await page.waitForFunction(() => document.getElementById("play").textContent === "Pause");
        const box = await picture.boundingBox();
        assert(box && box.height > 0 && box.y >= insets.top && box.y + box.height <= 240 - insets.bottom,
          `${mode} ${action} restores the picture inside the safe area: ${JSON.stringify(box)}`);
        await play.tap();
        await page.waitForFunction(() => document.getElementById("play").textContent === "Resume");
      }
      if (fallback !== null) await page.locator("#exit-fullscreen").tap();
    }

    await load("blocked");
    assert(await page.locator("#sync-startup").isChecked(), "Unavailable preferences keep the default");
    assert.deepEqual(await settings(), defaults);

    const settleLayout = () => page.evaluate(() => new Promise(resolve =>
      requestAnimationFrame(() => requestAnimationFrame(resolve))));
    const startLandscape = async () => {
      // Opening the picker below the player leaves the page scrolled on short phones.
      await page.setViewportSize({ width: 844, height: 390 });
      await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets: { left: 59, right: 59, bottom: 21 } });
      await page.locator("#disc-choose").tap();
      const [picker] = await Promise.all([page.waitForEvent("filechooser"), page.locator("#disc-open-local").tap()]);
      await picker.setFiles("web/prism-courier.iso");
      await page.waitForFunction(() => !document.getElementById("play").disabled);
      // Storage notices can push Play entirely offscreen. Reproduce a
      // partially scrolled player without relying on Playwright auto-scroll.
      await page.evaluate(() => scrollTo(0, 100));
      await page.locator("#play").tap();
      await page.waitForFunction(() => document.getElementById("empty-state").hidden);
      assert.equal(await page.evaluate(() => scrollY), 0, "Play returns from Media to the full-height stage");
    };
    const checkPlayer = async (transition, width, top, bottom) => {
      for (const selector of ["#screen", ".touch-left", ".touch-right", ".play-actions", ".sound-actions"]) {
        const box = await page.locator(selector).evaluate(node => node.getBoundingClientRect().toJSON());
        assert(box.width > 0 && box.height > 0 && box.left >= 0 && box.right <= width &&
          box.top >= top && box.bottom <= bottom, `${transition} keeps ${selector} inside safe bounds: ${JSON.stringify(box)}`);
      }
    };
    const rotateToPortrait = async () => {
      await page.setViewportSize({ width: 390, height: 844 });
      // The top inset can arrive after the viewport and side insets have settled.
      await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets: {} });
      await settleLayout();
      await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets: { top: 59, bottom: 34 } });
      await settleLayout();
    };
    const closeMore = async () => {
      await menu.getByText("Close").tap();
      await page.waitForFunction(() => document.activeElement.id === "screen");
    };
    await startLandscape();
    await more.tap();
    const beforeSwipes = await page.evaluate(() => scrollY);
    const menuBox = await menu.boundingBox();
    // Swipe in the dialog padding, past the end of its own scroll range.
    const touch = (type, y) => cdp.send("Input.dispatchTouchEvent", {
      type, touchPoints: y === undefined ? [] : [{ x: menuBox.x + 8, y: menuBox.y + y }],
    });
    for (let i = 0; i < 3; i++) {
      const start = menuBox.height * .7;
      await touch("touchStart", start);
      for (let y = start - 32; y > 0; y -= 32) await touch("touchMove", y);
      await touch("touchEnd");
    }
    await settleLayout();
    assert(await menu.evaluate(node => node.scrollTop > 0), "More can scroll to its lower controls");
    assert.equal(await page.evaluate(() => scrollY), beforeSwipes, "More swipes stay inside the dialog");
    await closeMore();
    await checkPlayer("Closing More after swipes", 844, 0, 390 - 21);
    await rotateToPortrait();
    await checkPlayer("Rotating during playback", 390, 59, 844 - 34);

    await load("blocked");
    await startLandscape();
    await more.tap();
    await rotateToPortrait();
    await closeMore();
    await checkPlayer("Rotating with More open", 390, 59, 844 - 34);

    // Mobile browser chrome can collapse while scrolling from the picture to the disc slot.
    await load("blocked");
    await startLandscape();
    await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets: {} });
    await settleLayout();
    await page.evaluate(() => scrollTo(0, 240));
    const discVisible = () => page.locator("#disc-choose").evaluate(node => {
      const box = node.getBoundingClientRect();
      return box.top >= 0 && box.bottom <= innerHeight;
    });
    assert(await picture.evaluate(node => {
      const box = node.getBoundingClientRect();
      return document.activeElement === node && box.top < 0 && box.bottom > 0;
    }), "Scrolling to media leaves the focused picture partly visible");
    assert(await discVisible(), "Disc button visible before viewport grows");
    await page.setViewportSize({ width: 844, height: 430 });
    await settleLayout();
    assert.equal(await page.evaluate(() => scrollY), 240, "Height changes preserve scrolling toward media");
    assert(await discVisible(), "Disc button stays visible after viewport grows");

    const enterAndExit = async fallback => {
      await enterFullscreen(fallback);
      await page.locator("#exit-fullscreen").tap();
      await page.waitForFunction(() => document.activeElement.id === "fullscreen");
    };
    for (const fallback of [false, true]) {
      await load("blocked");
      await startLandscape();
      await enterAndExit(fallback);
      await rotateToPortrait();
      await checkPlayer(fallback ? "Full-window exit" : "Fullscreen exit", 390, 59, 844 - 34);

      await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets: {} });
      await page.setViewportSize({ width: 568, height: 320 });
      await page.evaluate(() => scrollTo(0, 40));
      await enterAndExit(fallback);
      assert(await page.evaluate(() => {
        const stage = document.querySelector(".player-stage").getBoundingClientRect();
        return stage.top >= 0 && stage.bottom <= innerHeight;
      }), `Player and toolbar visible after exiting ${fallback ? "full window" : "fullscreen"}`);
    }
    await page.locator("#mute").tap();
    await more.tap();
    assert.deepEqual(await settings(), [1, true, "s-video", "fixed", true, false]);
    await page.keyboard.press("Escape");
    assert(await menu.isHidden());

    const gestures = selectors => page.evaluate(selectors => selectors.map(selector => {
      const node = document.querySelector(selector);
      return ["contextmenu", "dragstart", "selectstart"].map(type =>
        node.dispatchEvent(new Event(type, { bubbles: true, cancelable: true })));
    }), selectors);
    const surfaces = ["#screen", "#dpad", ".touch-right", ".player-stage", ".player-toolbar", "#more", "#player-shell"];
    assert.deepEqual(await gestures(surfaces), surfaces.map(() => [false, false, false]));
    const ordinary = ["#volume", "#direction", "#disc-picker", "#settings", "#error-details", "#help p", "#cartridge"];
    assert.deepEqual(await gestures(ordinary), ordinary.map(() => [true, true, true]));
    assert(await page.evaluate(() => {
      const style = selector => getComputedStyle(document.querySelector(selector)).userSelect;
      return style("#screen") === "none" && style("#more") === "none" &&
        ["#help p", "#error-details", "#disc-picker", "#volume"].every(selector => style(selector) !== "none");
    }));
    const selectText = async selector => {
      const item = page.locator(selector).first();
      // Keep the drag away from viewport edges where Chromium auto-scrolls selections.
      await item.evaluate(node => node.scrollIntoView({ block: "center" }));
      const { x, y, width } = await item.boundingBox();
      await page.mouse.move(x + 3, y + 10);
      await page.mouse.down();
      await page.mouse.move(x + width - 3, y + 10, { steps: 10 });
      await page.mouse.up();
      return page.evaluate(() => getSelection().toString());
    };
    assert.equal(await selectText(".touch-start"), "");
    const beforeWheel = await page.evaluate(() => scrollY);
    await page.mouse.wheel(0, 300);
    await page.waitForFunction(before => scrollY > before, beforeWheel);
    await page.setViewportSize({ width: 600, height: 320 });
    await settleLayout();
    assert(await picture.evaluate(node => node.getBoundingClientRect().bottom <= 0),
      "Resizing after scrolling down to media leaves the player offscreen");
    // Let the user select the validation error before session retirement triggers reset.
    await page.evaluate(async () => {
      const { emulator } = await import("./app.js");
      const saveState = emulator.saveState;
      emulator.saveState = async function (action, ...args) {
        if (action === "forget") {
          emulator.saveState = saveState;
          await new Promise(resolve => { window.releaseForget = resolve; });
        }
        return saveState.call(this, action, ...args);
      };
    });
    await page.locator("#bios").setInputFiles({ name: "bad.bin", mimeType: "application/octet-stream", buffer: Buffer.alloc(1) });
    await page.waitForFunction(() => Boolean(window.releaseForget));
    await more.tap();
    await page.locator("#error-details").waitFor();
    const selectedError = await selectText("#error-details");
    assert.match(selectedError, /raw/);
    await page.evaluate(() => window.releaseForget());
    await page.waitForFunction(() => document.getElementById("player-status").textContent === "Stopped");
    assert.equal(await page.evaluate(() => getSelection().toString()), selectedError,
      "Reset preserves the selected BIOS error text");
    await page.locator("#open-help").press("Enter");
    const selectedHelp = await selectText("#help p");
    assert(selectedHelp.trim() && (await page.locator("#help p").first().textContent()).includes(selectedHelp),
      "Dragging across Help selects text from the paragraph");
    await page.keyboard.press("Escape");
    assert.equal(await page.evaluate(() => document.activeElement.id), "more");
    for (const [button, target] of [["media", "setup"], ["advanced", "settings"], ["debug", "debug-view"]]) {
      await enterFullscreen(button === "debug");
      await more.tap();
      await page.locator("#open-" + button).press("Enter");
      await page.waitForFunction(id => document.activeElement.id === id, target);
      assert(!await page.evaluate(() => document.fullscreenElement || !!document.querySelector(".full-window")));
      assert(await page.locator("#" + target).evaluate(node => node.getBoundingClientRect().top < innerHeight));
    }
    assert.deepEqual(errors, []);
    // As an Android phone the page shows the link.
    const android = await browser.newContext({
      viewport: { width: 360, height: 740 }, hasTouch: true, isMobile: true,
      userAgent: "Mozilla/5.0 (Linux; Android 16; Pixel 7a) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/150.0.0.0 Mobile Safari/537.36",
    });
    try {
      const phone = await android.newPage();
      const failures = [];
      phone.on("pageerror", error => failures.push(error.message));
      await phone.goto(url);
      const link = phone.locator("#android-app");
      await link.waitFor({ state: "visible" });
      assert.equal(await link.getAttribute("href"), "https://github.com/takahirox/saturn-rust/releases/latest");
      // Under the two buttons, inside the picture, large enough to touch.
      const [box, bios, picture] = await Promise.all(
        ["#android-app", "#insert-bios", "#empty-state"].map(id => phone.locator(id).boundingBox()));
      assert(box.height >= 44 && box.y >= bios.y + bios.height, "The link is under the buttons");
      assert(box.x >= picture.x && box.x + box.width <= picture.x + picture.width
        && box.y + box.height <= picture.y + picture.height, "The link is inside the picture");
      assert(await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "No sideways overflow");
      assert.deepEqual(failures, []);
    } finally {
      await android.close();
    }
  } finally {
    await context.close();
  }
}
