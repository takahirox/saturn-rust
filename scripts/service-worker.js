// RELEASE and SHELL are generated from the build and this worker.
const scope = self.registration.scope;
const prefix = `saturn-rust:app-shell:${scope}:`;
const cacheName = prefix + RELEASE;
const entry = new URL("index.html", scope).href;
const assets = new Map(Object.entries(SHELL).map(([path, integrity]) =>
  [new URL(path, scope).href, integrity]));

// Shared memory needs a cross-origin isolated page, which a static host
// cannot declare. While this browser's setting is on, every response of the
// shell carries the headers that do. The setting outlives a release: it is
// the presence of a cache outside the shell's prefix.
const isolation = `saturn-rust:isolation:${scope}`;
// A browser that refuses its storage is one with the setting off.
const setting = () => caches.has(isolation).catch(() => false);
let isolated = setting();
function isolate(response) {
  const headers = new Headers(response.headers);
  headers.set("Cross-Origin-Opener-Policy", "same-origin");
  headers.set("Cross-Origin-Embedder-Policy", "require-corp");
  headers.set("Cross-Origin-Resource-Policy", "same-origin");
  return new Response(response.body, { status: response.status, statusText: response.statusText, headers });
}
self.addEventListener("message", event => {
  if (event.data?.type !== "isolation") return;
  event.waitUntil((async () => {
    const { enabled } = event.data;
    if (typeof enabled === "boolean") {
      await (enabled ? caches.open(isolation) : caches.delete(isolation));
    }
    // Another worker of this scope may have changed it.
    isolated = setting();
    event.ports[0]?.postMessage({ isolated: await isolated });
  })());
});

function releaseRequest(url) {
  return new Request(url, {
    cache: "reload", mode: "same-origin", redirect: "error", integrity: assets.get(url),
  });
}

self.addEventListener("install", event => {
  // addAll commits the batch only when every response matches this build.
  event.waitUntil(caches.open(cacheName).then(cache => cache.addAll([...assets.keys()].map(releaseRequest))));
});

self.addEventListener("activate", event => {
  // The setting may have changed while this release waited.
  isolated = setting();
  // Let existing players finish with their own release before retiring it.
  event.waitUntil(caches.keys().then(names => Promise.all(names
    .filter(name => name.startsWith(prefix) && name !== cacheName)
    .map(name => caches.delete(name)))));
});

self.addEventListener("fetch", event => {
  if (event.request.method !== "GET") return;
  const url = new URL(event.request.url);
  if (event.request.mode === "navigate") {
    // Keep the query in the document URL (e.g. ?timing=exact).
    url.search = "";
    if (url.href !== scope && url.href !== entry) return;
    url.href = entry;
  }
  if (!assets.has(url.href)) return;
  event.respondWith(caches.match(url.href, { cacheName })
    .then(response => response ?? fetch(releaseRequest(url.href)))
    .then(async response => await isolated ? isolate(response) : response));
});
