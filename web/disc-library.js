const DATABASE = "saturn-rust-discs";
const ENTRIES = "entries";
const PREFERENCES = "preferences";
const SELECTED = "selected";
const CHUNK_SIZE = 1024 * 1024;

function openDatabase() {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1);
    let blocked = false;
    request.onupgradeneeded = () => {
      request.result.createObjectStore(ENTRIES, { keyPath: "id" });
      request.result.createObjectStore(PREFERENCES);
    };
    request.onblocked = () => {
      blocked = true;
      reject(new Error("Disc library database is blocked"));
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
      tx.onabort = () => reject(tx.error ?? new Error("Disc library transaction aborted"));
      try {
        const request = operation(tx);
        tx.oncomplete = () => resolve(request?.result);
      } catch (error) {
        tx.abort();
        reject(error);
      }
    });
  } finally {
    db.close();
  }
}

async function directory(create = false) {
  const root = await navigator.storage.getDirectory();
  return root.getDirectoryHandle(DATABASE, { create });
}

// Serialize writes in this tab so clearing or replacing a selection can
// supersede an in-flight import without racing its metadata publication.
let writes = Promise.resolve();
function write(operation) {
  const result = writes.then(operation);
  writes = result.catch(() => {});
  return result;
}

function getEntry(id) {
  return transaction(ENTRIES, "readonly", tx => tx.objectStore(ENTRIES).get(id));
}

export async function listDiscs() {
  const entries = await transaction(ENTRIES, "readonly", tx => tx.objectStore(ENTRIES).getAll());
  return entries.sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
}

export async function selectedDisc() {
  const id = await transaction(PREFERENCES, "readonly", tx => tx.objectStore(PREFERENCES).get(SELECTED));
  if (id === undefined) return null;
  const entry = await getEntry(id);
  if (!entry || entry.removalPending) throw new Error("Saved disc metadata is missing");
  return entry;
}

export function selectDiscCopy(id, current) {
  return write(() => transaction(PREFERENCES, "readwrite", tx => {
    if (!current()) return;
    const preferences = tx.objectStore(PREFERENCES);
    if (id === null) preferences.delete(SELECTED);
    else preferences.put(id, SELECTED);
  }));
}

async function componentFiles(root, entry) {
  const folder = await root.getDirectoryHandle(entry.folder);
  const files = [];
  for (const [index, { size }] of entry.components.entries()) {
    const file = await (await folder.getFileHandle(String(index))).getFile();
    if (file.size !== size) throw new Error("Saved disc component has the wrong length");
    files.push(file);
  }
  return files;
}

export async function readDiscCopy(id) {
  // Reimport can replace the OPFS folder while a picker row is open.
  const entry = await getEntry(id);
  if (!entry || entry.removalPending) throw new Error("Saved disc metadata is missing");
  const files = await componentFiles(await directory(), entry);
  // Keep Blob handles until the normal loader reads the selected image.
  return files.map((file, index) => new File([file], entry.components[index].name));
}

async function digest(data) {
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", data));
  return Array.from(hash, byte => byte.toString(16).padStart(2, "0")).join("");
}

async function identifyDisc(format, files, current) {
  const components = [];
  // Hash every byte in fixed blocks. Web Crypto needs a contiguous input, so
  // hash the block digests and original component names into the library key.
  for (const file of files) {
    const hashes = [];
    for (let offset = 0; offset < file.size; offset += CHUNK_SIZE) {
      if (!current()) return null;
      hashes.push(await digest(await file.slice(offset, offset + CHUNK_SIZE).arrayBuffer()));
    }
    components.push([file.name, file.size, hashes]);
  }
  return digest(new TextEncoder().encode(JSON.stringify([format, components])));
}

async function copyFile(folder, index, file, current) {
  const handle = await folder.getFileHandle(String(index), { create: true });
  const stream = await handle.createWritable();
  try {
    for (let offset = 0; offset < file.size; offset += CHUNK_SIZE) {
      if (!current()) throw new Error("Disc selection changed");
      await stream.write(file.slice(offset, offset + CHUNK_SIZE));
    }
    await stream.close();
  } catch (error) {
    await stream.abort().catch(() => {});
    throw error;
  }
}

async function removeFolder(root, folder) {
  try { await root.removeEntry(folder, { recursive: true }); }
  catch (error) { if (error.name !== "NotFoundError") throw error; }
}

export function rememberDisc(format, sourceFiles, current, needsRepair) {
  return write(async () => {
    if (!current()) return null;
    const root = await directory(true);
    const [primary, ...tracks] = sourceFiles;
    tracks.sort((a, b) => a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
    const files = [primary, ...tracks];
    const id = await identifyDisc(format, files, current);
    if (!id || !current()) return null;
    let existing = await getEntry(id);
    if (existing?.removalPending) {
      await removeFolder(root, existing.folder);
      existing = null;
    }
    let entry = existing && !needsRepair(id) ? existing : null;
    if (entry) {
      try { await componentFiles(root, entry); }
      catch { entry = null; } // Reimport repairs a missing or truncated copy.
    }
    let newFolder;
    let published = false;
    try {
      if (!entry) {
        if (!current()) return null;
        const folder = await root.getDirectoryHandle(crypto.randomUUID(), { create: true });
        newFolder = folder.name;
        for (const [index, file] of files.entries()) await copyFile(folder, index, file, current);
        const components = files.map(({ name, size }) => ({ name, size }));
        const size = components.reduce((total, file) => total + file.size, 0);
        entry = { id, folder: newFolder, name: primary.name, format, components, size };
      }
      await transaction([ENTRIES, PREFERENCES], "readwrite", tx => {
        if (!current()) return;
        if (newFolder) tx.objectStore(ENTRIES).put(entry);
        tx.objectStore(PREFERENCES).put(id, SELECTED);
        published = true;
      });
    } catch (error) {
      published = false;
      throw error;
    } finally {
      if (newFolder && !published) await removeFolder(root, newFolder).catch(() => {});
    }
    if (published && newFolder && existing) await removeFolder(root, existing.folder).catch(() => {});
    return published ? entry : null;
  });
}

export function removeDiscCopy(id) {
  return write(async () => {
    // A queued reimport may have replaced the folder since the picker rendered.
    const entry = await getEntry(id);
    if (!entry) return true;
    // Commit the selection change before touching OPFS. Keep the folder name
    // in IndexedDB so cleanup can be retried even after a reload.
    if (!entry.removalPending) {
      await transaction([ENTRIES, PREFERENCES], "readwrite", tx => {
        tx.objectStore(ENTRIES).put({ ...entry, removalPending: true });
        const preferences = tx.objectStore(PREFERENCES);
        const selected = preferences.get(SELECTED);
        selected.onsuccess = () => {
          if (selected.result === id) preferences.delete(SELECTED);
        };
      });
    }
    try {
      try { await removeFolder(await directory(), entry.folder); }
      catch (error) { if (error.name !== "NotFoundError") throw error; }
      await transaction(ENTRIES, "readwrite", tx => tx.objectStore(ENTRIES).delete(id));
      return true;
    } catch {
      // The selection is already cleared. Leave the pending row for a retry.
      return false;
    }
  });
}
