const key = "saturn-rust-player";

export function readPreferences() {
  try {
    return JSON.parse(localStorage.getItem(key)) ?? {};
  } catch {
    return {};
  }
}

export function savePreferences(preferences) {
  try {
    // A volume change in another tab must preserve an explicit clock choice.
    localStorage.setItem(key, JSON.stringify({ ...readPreferences(), ...preferences }));
    return true;
  } catch {
    return false;
  }
}

// Claim the page's one attempt before awaiting either browser call.
let persistenceAttempted = false;
export async function requestPersistence() {
  if (persistenceAttempted) return;
  persistenceAttempted = true;
  try {
    const storage = navigator.storage;
    if (storage?.persisted && storage.persist && !await storage.persisted()) {
      await storage.persist();
    }
  } catch {
    // Normal storage still works on a best-effort basis. Writes report their own errors.
  }
}
