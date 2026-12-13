// Playwright encodes each array element as a separate protocol value. Keep bulk
// numeric data in one lossless JSON string, then restore the exact plain array
// before running the original callback/assertions. This is test transport only.
export function pack(value) {
  if (Array.isArray(value)) {
    // findIndex visits holes as undefined, so sparse arrays stay on the normal
    // protocol path instead of JSON silently replacing their holes with null.
    if (value.length >= 4096 && value.findIndex(v => !Number.isFinite(v) || Object.is(v, -0)) === -1) {
      return { __saturnNumericArray: JSON.stringify(value) };
    }
    return value.map(pack);
  }
  if (value && Object.getPrototypeOf(value) === Object.prototype) {
    if (Object.hasOwn(value, "__saturnNumericArray")) throw new Error("Reserved transport key");
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, pack(v)]));
  }
  return value;
}

export function unpack(value) {
  if (Array.isArray(value)) return value.map(unpack);
  if (value && Object.getPrototypeOf(value) === Object.prototype) {
    if (Object.hasOwn(value, "__saturnNumericArray")) {
      if (Object.keys(value).length !== 1) throw new Error("Malformed numeric array envelope");
      return JSON.parse(value.__saturnNumericArray);
    }
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, unpack(v)]));
  }
  return value;
}

// Playwright's synchronous polling treats an async predicate's Promise as
// truthy. Await the real Worker result before accepting a guest condition.
export async function waitForGuest(page, predicate, argument, {timeout = 30000} = {}) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    if (await page.evaluate(predicate, argument)) return;
    await page.waitForTimeout(10);
  }
  throw new Error(`Guest predicate did not become true within ${timeout} ms`);
}

// Machine status alone can still describe the preceding disc during an async
// local replacement. Only query the new guest after the selection is accepted.
export function waitForLoadedDisc(page, { timeout = 30000 } = {}) {
  return page.waitForFunction(() =>
    document.getElementById("status").textContent === "Ready"
    && document.getElementById("disc-state").textContent === "Loaded locally"
    && document.getElementById("main").getAttribute("aria-busy") === "false"
    && !document.getElementById("play").disabled, undefined, { timeout });
}

export function instrumentPage(page, { compact, record }) {
  // A control action now finishes after its Worker operation. Keep ordinary
  // click assertions at that completed UI boundary; tests observing an in-flight
  // transition use evaluate(button => button.click()) explicitly.
  const locator = page.locator.bind(page);
  page.locator = (...args) => {
    const target = locator(...args), click = target.click.bind(target);
    target.click = async (...options) => {
      const result = await click(...options);
      await page.waitForFunction(() => document.getElementById("main")?.getAttribute("aria-busy") !== "true", undefined, {polling:10});
      return result;
    };
    return target;
  };
  const evaluate = page.evaluate.bind(page);
  page.evaluate = async (callback, argument) => {
    if (typeof callback !== "function") throw new Error("Expected a serializable browser callback");
    // Like Playwright itself, compile the trusted test callback's source in the
    // page. No callback executes locally and no closure is transferred.
    const wrapped = new Function(`return async (wire) => {
      const pack = ${pack};
      const unpack = ${unpack};
      const started = performance.now();
      const result = await (${callback})( ${compact ? "unpack(wire)" : "wire"} );
      return { result: ${compact ? "pack(result)" : "result"}, browserMs: performance.now() - started };
    }`)();
    const started = performance.now();
    let browserMs;
    try {
      const response = await evaluate(wrapped, compact ? pack(argument) : argument);
      browserMs = response.browserMs;
      return compact ? unpack(response.result) : response.result;
    } finally {
      record("evaluate-wall", performance.now() - started, browserMs);
    }
  };
  for (const [method, category] of [["goto", "network-and-init"], ["waitForFunction", "polling-wall"]]) {
    const original = page[method].bind(page);
    page[method] = async (...args) => {
      const started = performance.now();
      try { return await original(...args); }
      finally { record(category, performance.now() - started); }
    };
  }
}

export function instrumentBrowser(browser, timings, mode = process.env.BROWSER_TRANSPORT ?? "compact") {
  if (!["compact", "raw"].includes(mode)) throw new Error(`Unknown BROWSER_TRANSPORT: ${mode}`);
  const newContext = browser.newContext.bind(browser);
  // Only the PWA scenario needs a shell install. Keep request interception
  // (including missing-build and Worker failure probes) in other contexts.
  browser.newContext = async options => {
    const context = await newContext({ serviceWorkers: "block", ...options });
    context.on("page", page => instrumentPage(page, {
      compact: mode === "compact",
      record: (category, ms, browserMs) => timings.operation(category, ms, browserMs),
    }));
    return context;
  };
  console.log(`BROWSER_TRANSPORT ${mode}`);
}
