// RELEASE and SHELL are generated from the build and this worker.
const scope = self.registration.scope;
const prefix = `saturn-rust:app-shell:${scope}:`;
const cacheName = prefix + RELEASE;
const entry = new URL("index.html", scope).href;
const assets = new Map(Object.entries(SHELL).map(([path, integrity]) =>
  [new URL(path, scope).href, integrity]));

// Shared memory needs a cross-origin isolated page, which a static host
// cannot declare. Unless this browser turned it off, the shell's document
// carries the headers that do. That choice outlives a release: it is the
// presence of a cache outside the shell's prefix. Every other response of
// the shell carries them whatever the choice: a page that was isolated
// before the choice changed still needs them on the Workers it starts, and
// they cost a page that is not isolated nothing.
const isolationOff = `saturn-rust:isolation-off:${scope}`;
// The page sets this one itself when its isolated player could not start
// (web/app.js). It lasts until the next release, which tries again.
const isolationFailed = `saturn-rust:isolation-failed:${scope}`;
// A browser that refuses its storage gets no headers.
const setting = () => Promise.all([caches.has(isolationOff), caches.has(isolationFailed)])
  .then(found => !found.includes(true), () => false);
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
      await (enabled ? caches.delete(isolationOff) : caches.open(isolationOff));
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
  // Let existing players finish with their own release before retiring it.
  // Also deleted: the opt-in of the release that had isolation off by
  // default, and the note of a player that could not start isolated.
  const retired = caches.keys().then(names => Promise.all(names
    .filter(name => name.startsWith(prefix) && name !== cacheName
      || name === `saturn-rust:isolation:${scope}` || name === isolationFailed)
    .map(name => caches.delete(name))));
  // The setting may have changed while this release waited.
  isolated = retired.then(setting, setting);
  event.waitUntil(retired);
});

self.addEventListener("fetch", event => {
  if (event.request.method !== "GET") return;
  const url = new URL(event.request.url), page = event.request.mode === "navigate";
  if (page) {
    // Keep the query and the fragment in the document URL (e.g. ?timing=exact).
    url.search = url.hash = "";
    if (url.href !== scope && url.href !== entry) return;
    url.href = entry;
  }
  if (!assets.has(url.href)) return;
  event.respondWith(caches.match(url.href, { cacheName })
    .then(response => response ?? fetch(releaseRequest(url.href)))
    .then(async response => !page || await isolated ? isolate(response) : response));
});
