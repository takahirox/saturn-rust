// Keep one request or release in flight. A pause invalidates even a request
// that completes after the next Resume.
export function screenWakeLock(report) {
  let api;
  try {
    if (window.isSecureContext && typeof navigator.wakeLock?.request === "function") api = navigator.wakeLock;
  } catch { /* Access can be restricted by the browser. */ }

  let wanted = false, busy = false, revision = 0;
  let sentinel = null;
  const unavailable = "Screen wake lock unavailable.";
  const idle = api ? "Screen wake lock inactive." : unavailable;
  report(idle);

  function released(event) {
    if (event.target !== sentinel) return;
    sentinel = null;
    // A revoked lock stays unavailable until another eligible interaction
    // or playback transition. Never request again from the release event.
    if (!busy) report(wanted ? unavailable : idle);
  }

  async function reconcile() {
    if (!api || busy) return;
    busy = true;
    const attempt = revision;
    try {
      if (wanted && !sentinel) {
        report("Requesting screen wake lock…");
        const lock = await api.request("screen");
        if (!lock.released) {
          sentinel = lock;
          lock.addEventListener("release", released, { once: true });
        }
      }
      if (sentinel && (!wanted || attempt !== revision)) {
        report("Releasing screen wake lock…");
        const lock = sentinel;
        await lock.release();
        sentinel = null;
      }
    } catch {
      // A failed release can leave a live handle. Retain it for cleanup
      // instead of acquiring another one on the next Resume.
      if (sentinel?.released) sentinel = null;
    } finally {
      busy = false;
    }
    if (attempt !== revision && wanted && !sentinel) return reconcile();
    if (sentinel) report(wanted ? "Screen wake lock active." : "Could not release screen wake lock.");
    else report(wanted ? unavailable : idle);
  }

  return function update(eligible, retry = false) {
    if (eligible !== wanted) {
      wanted = eligible;
      revision++;
    } else if (!retry || Boolean(sentinel) === wanted) return;
    void reconcile();
  };
}
