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

// Only explicit imports, save actions and the Advanced button request permission.
// Share a single attempt even when two imports race the initial status query.
export function setupPersistence(button, status) {
  let attempted = false;
  async function check(request) {
    if (attempted) return;
    attempted = request;
    button.disabled = true;
    try {
      const storage = navigator.storage;
      if (!storage?.persisted || !storage.persist) throw new Error();
      const granted = await storage.persisted();
      if (!request && attempted) return;
      if (granted || (request && await storage.persist())) {
        status.textContent = "Persistent storage granted.";
      } else {
        status.textContent = request
          ? "Persistence was not granted. You can try again after reloading."
          : "Storage is best effort.";
        button.disabled = request;
      }
    } catch {
      if (request || !attempted) status.textContent = "Persistent storage unavailable.";
    }
  }
  void check(false);
  const request = () => void check(true);
  button.addEventListener("click", request);
  return request;
}
