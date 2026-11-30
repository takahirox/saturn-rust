const DATABASE = "saturn-rust-bios";
const FILES = "files";
const PREFERENCES = "preferences";
const SELECTED = "selected";
export const BIOS_SIZE = 512 * 1024;

function openDatabase() {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1);
    let blocked = false;
    request.onupgradeneeded = () => {
      request.result.createObjectStore(FILES, { keyPath: "id" });
      request.result.createObjectStore(PREFERENCES);
    };
    request.onblocked = () => {
      blocked = true;
      reject(new Error("BIOS storage is blocked"));
    };
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      if (blocked) request.result.close();
      else resolve(request.result);
    };
  });
}

async function transaction(stores, mode, operation) {
  const db = await openDatabase();
  try {
    return await new Promise((resolve, reject) => {
      const tx = db.transaction(stores, mode);
      tx.onabort = () => reject(tx.error ?? new Error("BIOS storage transaction aborted"));
      const request = operation(tx);
      tx.oncomplete = () => resolve(request?.result);
    });
  } finally {
    db.close();
  }
}

export function validBios(bytes) {
  return bytes instanceof Uint8Array && bytes.byteLength === BIOS_SIZE;
}

export async function identifyBios(bytes) {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join("");
}

function validRecord(record) {
  return typeof record?.name === "string" && record.name.length > 0 &&
    record.image instanceof Blob && record.image.size === BIOS_SIZE;
}

export function selectedBios() {
  return transaction(PREFERENCES, "readonly", tx => tx.objectStore(PREFERENCES).get(SELECTED));
}

export async function listBios() {
  // IndexedDB returns Blob handles here. Only selecting an entry reads its bytes.
  const records = await transaction(FILES, "readonly", tx => tx.objectStore(FILES).getAll());
  return records.map(({ id, name }) => ({ id, name: typeof name === "string" && name ? name : "Unnamed BIOS" }))
    .sort((a, b) => a.name.localeCompare(b.name));
}

export async function readBios(id) {
  if (typeof id !== "string" || !/^[a-f0-9]{64}$/.test(id)) throw new Error("Invalid BIOS identity");
  const record = await transaction(FILES, "readonly", tx => tx.objectStore(FILES).get(id));
  if (!validRecord(record)) throw new Error("Saved BIOS file is missing or invalid");
  const bytes = new Uint8Array(await record.image.arrayBuffer());
  if (!validBios(bytes)) throw new Error("Invalid saved BIOS size");
  return { id, name: record.name, bytes };
}

export async function rememberBios({ id, name, bytes }, current) {
  if (bytes && !validBios(bytes)) throw new Error("Invalid BIOS size");
  const existing = await transaction([FILES, PREFERENCES], "readwrite", tx => {
    const files = tx.objectStore(FILES);
    const lookup = files.get(id);
    lookup.onsuccess = () => {
      if (!current()) return;
      if (!validRecord(lookup.result)) {
        if (!bytes) {
          tx.abort();
          return;
        }
        files.put({ id, name, image: new Blob([bytes]) });
      }
      tx.objectStore(PREFERENCES).put(id, SELECTED);
    };
    return lookup;
  });
  return validRecord(existing) ? existing.name : name;
}

export function clearSelectedBios() {
  return transaction(PREFERENCES, "readwrite", tx => tx.objectStore(PREFERENCES).delete(SELECTED));
}

export function removeBios(id, active) {
  return transaction([FILES, PREFERENCES], "readwrite", tx => {
    tx.objectStore(FILES).delete(id);
    const preferences = tx.objectStore(PREFERENCES);
    const selection = preferences.get(SELECTED);
    selection.onsuccess = () => {
      if (active || selection.result === id) preferences.delete(SELECTED);
    };
  });
}
