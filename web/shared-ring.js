// One-way queue of whole entries in shared memory, for one writer thread
// and one reader thread. An entry is never split: the reader gets a view
// of the shared bytes, valid until it releases the entry.
const HEAD = 0, TAIL = 1, BELL = 2, HEADER = 16, WRAP = 0xFFFFFFFF;
export class SharedRing {
  // `sab` holds the queue from `offset` for `bytes` bytes; both multiples of 8.
  constructor(sab, offset, bytes) {
    this.state = new Int32Array(sab, offset, 4);
    this.words = new Uint32Array(sab, offset + HEADER, (bytes - HEADER) >> 2);
    this.sab = sab;
    this.base = offset + HEADER;
    this.size = bytes - HEADER;
    this.head = Atomics.load(this.state, HEAD);
    this.tail = this.freed = Atomics.load(this.state, TAIL);
    // The most bytes one entry may carry. A whole entry up to half the
    // buffer fits an empty queue wherever its head stands; a larger one
    // could be refused for ever, so its sender splits it.
    this.limit = (this.size >> 1) - 16;
  }
  // Writer. Appends `kind`, two words and the bytes of `parts` (typed arrays)
  // as one entry. False when the queue has no room for it yet; an entry
  // over the limit is an error.
  push(kind, a, b, ...parts) {
    let length = 0;
    for (const part of parts) length += part.byteLength;
    if (length > this.limit) throw new RangeError("Entry exceeds its queue's limit");
    const need = 16 + ((length + 7) & ~7);
    const tail = this.freed = Atomics.load(this.state, TAIL);
    let head = this.head;
    const room = from => (tail > from ? tail - from : this.size - from + tail) - 8;
    if (this.size - head < need) {
      // Leave the end of the buffer unused. An entry starts at a multiple of
      // eight, so a marker word always fits before the end.
      if (tail > head || tail < need + 8) return false;
      Atomics.store(this.words, head >> 2, WRAP);
      head = 0;
    } else if (room(head) < need) return false;
    const at = head >> 2;
    this.words[at + 1] = kind; this.words[at + 2] = a >>> 0; this.words[at + 3] = b >>> 0;
    let to = this.base + head + 16;
    for (const part of parts) {
      new Uint8Array(this.sab, to, part.byteLength).set(new Uint8Array(part.buffer, part.byteOffset, part.byteLength));
      to += part.byteLength;
    }
    Atomics.store(this.words, at, length);
    this.head = (head + need) % this.size;
    Atomics.store(this.state, HEAD, this.head);
    Atomics.add(this.state, BELL, 1);
    Atomics.notify(this.state, BELL);
    return true;
  }
  // Reader. The next entry, or null.
  pop() {
    const head = Atomics.load(this.state, HEAD);
    if (this.tail === head) return null;
    let length = Atomics.load(this.words, this.tail >> 2);
    if (length === WRAP) { this.tail = 0; length = Atomics.load(this.words, 0); }
    const at = this.tail >> 2;
    const entry = { kind: this.words[at + 1], a: this.words[at + 2], b: this.words[at + 3],
      offset: this.base + this.tail + 16, length };
    this.tail = (this.tail + 16 + ((length + 7) & ~7)) % this.size;
    return entry;
  }
  // Reader. Frees the entries popped so far for the writer.
  release() {
    if (Atomics.load(this.state, TAIL) === this.tail) return;
    Atomics.store(this.state, TAIL, this.tail);
    Atomics.notify(this.state, TAIL);
  }
  // Writer. Sleeps until the reader has freed entries since the push that
  // found no room, or `ms` have passed.
  waitForRoom(ms) { return Atomics.wait(this.state, TAIL, this.freed, ms); }
  // Reader. Sleeps until the writer has appended since `seen`, a value of
  // bell(), or `ms` have passed.
  bell() { return Atomics.load(this.state, BELL); }
  wait(seen, ms) { return Atomics.wait(this.state, BELL, seen, ms); }
}

// The page's input reports to the Playback Worker (playback-client.js,
// playback-worker.js). A message is taken between fields, or where a field
// waits for Sound. The same reports in a shared queue are read by a field in
// progress at its yields, so one that arrives before the guest collects its
// pads in that field is seen there, not a field later. Each report travels
// both ways with a serial number and is applied once, in order, from
// whichever arrives first. The queue delivers a report only as the direct
// successor of the last one seen: a report the queue could not hold, or one
// of an epoch this side has not reached, waits for its message, and so does
// every report after it until then.
const INPUTS = 1 << 14, encoder = new TextEncoder(), decoder = new TextDecoder();
export const inputsAvailable = () => globalThis.crossOriginIsolated === true && typeof SharedArrayBuffer === "function";
export class InputSender {
  constructor(shared = inputsAvailable()) {
    this.serial = 0;
    this.sab = shared ? new SharedArrayBuffer(INPUTS) : undefined;
    this.ring = shared ? new SharedRing(this.sab, 0, INPUTS) : null;
  }
  // What the receiver is made from: the queue and the last serial sent.
  handOver() { return { inputs: this.sab, inputSerial: this.serial }; }
  // The message to post for `input`, after queueing it.
  report(epoch, input) {
    const serial = ++this.serial;
    if (this.ring) {
      const bytes = encoder.encode(JSON.stringify(input));
      if (bytes.length <= this.ring.limit) this.ring.push(1, epoch, serial, bytes);
    }
    return { type: "input", epoch, serial, input };
  }
}
export class InputReceiver {
  // `serial` is the sender's when it handed over `sab`.
  constructor(sab, serial = 0) {
    this.ring = sab ? new SharedRing(sab, 0, INPUTS) : null;
    this.serial = serial;
    this.stats = { shared: 0, inField: 0, messages: 0 };
  }
  // The queued reports of `epoch` that follow the last one seen, in order;
  // `inField` when a field in progress asks.
  take(epoch, apply, inField = false) {
    if (!this.ring) return;
    let entry, taken = false;
    while ((entry = this.ring.pop())) {
      taken = true;
      if (entry.b !== this.serial + 1 || entry.a !== epoch) continue;
      const input = JSON.parse(decoder.decode(new Uint8Array(this.ring.sab, entry.offset, entry.length).slice()));
      this.serial = entry.b; this.stats.shared++;
      if (inField) this.stats.inField++;
      apply(input);
    }
    if (taken) this.ring.release();
  }
  // A report's message, unless the queue already delivered it.
  message(data, epoch, apply) {
    if (data.serial <= this.serial) return;
    if (data.serial) this.serial = data.serial;
    if (data.epoch !== epoch) return;
    this.stats.messages++;
    apply(data.input);
  }
}

// The Sound link of relaxed playback (sound-client.js, sound-worker.js):
// Main's records and requests one way, the owner's output and state back.
// PART is the beginning of a batch of records too large for one entry.
export const LINK = { toOwner: 1 << 20, toMain: 1 << 22,
  RECORDS: 1, FINISH: 2, END: 3, PART: 4, PCM: 1, STATE: 2, ERROR: 3 };
// A batch of bytes as pieces no longer than `limit`, and back.
export function split(bytes, limit) {
  const pieces = [];
  let at = 0;
  for (; bytes.length - at > limit; at += limit) pieces.push(bytes.subarray(at, at + limit));
  pieces.push(at ? bytes.subarray(at) : bytes);
  return pieces;
}
export function join(pieces) {
  let length = 0, at = 0;
  for (const piece of pieces) length += piece.length;
  const bytes = new Uint8Array(length);
  for (const piece of pieces) { bytes.set(piece, at); at += piece.length; }
  return bytes;
}
export const sharedMemoryAvailable = () => globalThis.crossOriginIsolated === true
  && typeof SharedArrayBuffer === "function" && typeof Atomics?.wait === "function";
export const createLink = () => new SharedArrayBuffer(LINK.toOwner + LINK.toMain);
export const openLink = sab => ({ sab,
  toOwner: new SharedRing(sab, 0, LINK.toOwner), toMain: new SharedRing(sab, LINK.toOwner, LINK.toMain) });
