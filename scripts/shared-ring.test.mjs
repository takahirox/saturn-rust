import assert from "node:assert/strict";
import { test } from "node:test";
import { Worker } from "node:worker_threads";
import { SharedRing, LINK, createLink, openLink, split, join, InputSender, InputReceiver } from "../web/shared-ring.js";

// xorshift32: the same sequence on every run.
function random(seed) {
  let x = seed >>> 0 || 1;
  return () => { x ^= x << 13; x >>>= 0; x ^= x >>> 17; x ^= x << 5; x >>>= 0; return x; };
}
const bytes = (ring, entry) => [...new Uint8Array(ring.sab, entry.offset, entry.length)];

test("entries come out whole and in order around the end of the buffer", () => {
  for (const size of [64, 136, 1024, 4096]) {
    const sab = new SharedArrayBuffer(size + 32);
    const writer = new SharedRing(sab, 16, size), reader = new SharedRing(sab, 16, size);
    const next = random(size), model = [];
    let pushed = 0, refused = 0, wrapped = 0, last = 0;
    for (let step = 0; step < 60000; step++) {
      const action = next() % 8;
      if (action < 4) {
        const length = next() % (writer.limit + 1), kind = next() % 7, a = next(), b = next();
        const first = Uint8Array.from({ length: next() % (length + 1) }, () => next() & 255);
        const second = Uint16Array.from({ length: (length - first.length) >> 1 }, () => next() & 0xFFFF);
        if (writer.push(kind, a, b, first, second)) {
          model.push({ kind, a, b, data: [...first, ...new Uint8Array(second.buffer)] });
          pushed++;
        } else refused++;
      } else if (action < 7) {
        const entry = reader.pop();
        if (!model.length) { assert.equal(entry, null); continue; }
        const expected = model.shift();
        assert.deepEqual({ kind: entry.kind, a: entry.a, b: entry.b, data: bytes(reader, entry) }, expected);
        assert.equal(entry.offset % 8, 0);
        if (entry.offset < last) wrapped++;
        last = entry.offset;
      } else reader.release();
    }
    assert(pushed > 1000 && refused > 0 && wrapped > 10, `${size}: ${pushed} ${refused} ${wrapped}`);
  }
});

test("an entry up to the limit fits an empty queue wherever its head stands", () => {
  for (const size of [64, 136, 1024]) {
    const sab = new SharedArrayBuffer(size);
    const writer = new SharedRing(sab, 0, size), reader = new SharedRing(sab, 0, size);
    assert.equal(writer.limit, ((size - 16) >> 1) - 16);
    const largest = new Uint8Array(writer.limit).fill(9);
    // Walk the head through every position with eight-byte entries.
    for (let step = 0; step < size; step++) {
      assert.equal(writer.push(7, step, 0, largest), true, `${size} at ${step}`);
      const entry = reader.pop();
      assert.deepEqual([entry.kind, entry.a, entry.length], [7, step, writer.limit]);
      reader.release();
      assert.equal(writer.push(1, 0, 0, new Uint8Array(1)), true);
      assert.equal(reader.pop().length, 1);
      reader.release();
    }
  }
});

test("a batch over the limit travels in pieces", () => {
  const sab = new SharedArrayBuffer(1024);
  const writer = new SharedRing(sab, 0, 1024), reader = new SharedRing(sab, 0, 1024);
  const next = random(3);
  for (const length of [0, 1, writer.limit - 1, writer.limit, writer.limit + 1, 3 * writer.limit, 20000]) {
    const batch = Uint8Array.from({ length }, () => next() & 255), pieces = split(batch, writer.limit), got = [];
    assert.equal(pieces.length, Math.max(1, Math.ceil(length / writer.limit)));
    if (pieces.length === 1) assert.equal(pieces[0], batch);
    pieces.forEach((piece, index) => {
      assert.equal(writer.push(index + 1 < pieces.length ? LINK.PART : LINK.RECORDS, 0, 0, piece), true);
      // The reader frees a piece before the next one needs its room.
      const entry = reader.pop();
      assert.equal(entry.kind, index + 1 < pieces.length ? LINK.PART : LINK.RECORDS);
      got.push(new Uint8Array(sab, entry.offset, entry.length).slice());
      reader.release();
    });
    assert.deepEqual(join(got), batch);
  }
});

test("an entry over the limit is an error and the queue stays usable", () => {
  const sab = new SharedArrayBuffer(256);
  const writer = new SharedRing(sab, 0, 256), reader = new SharedRing(sab, 0, 256);
  assert.throws(() => writer.push(1, 0, 0, new Uint8Array(writer.limit + 1)), RangeError);
  assert.equal(reader.pop(), null);
  assert.equal(writer.push(1, 2, 3, new Uint8Array([4, 5, 6])), true);
  const entry = reader.pop();
  assert.deepEqual([entry.kind, entry.a, entry.b, bytes(reader, entry)], [1, 2, 3, [4, 5, 6]]);
  assert.equal(reader.pop(), null);
});

test("popped entries stay intact until released", () => {
  const sab = new SharedArrayBuffer(128);
  const writer = new SharedRing(sab, 0, 128), reader = new SharedRing(sab, 0, 128);
  assert(writer.push(1, 0, 0, new Uint8Array(40).fill(1)));
  assert(writer.push(2, 0, 0, new Uint8Array(24).fill(2)));
  const first = reader.pop(), second = reader.pop();
  // The writer sees no room while the reader still holds both entries.
  assert.equal(writer.push(3, 0, 0, new Uint8Array(40).fill(3)), false);
  assert.deepEqual(bytes(reader, first), Array(40).fill(1));
  assert.deepEqual(bytes(reader, second), Array(24).fill(2));
  reader.release();
  // The release came after the refused push: the writer must not sleep on it.
  assert.equal(writer.waitForRoom(2000), "not-equal");
  assert.equal(writer.push(3, 0, 0, new Uint8Array(40).fill(3)), true);
  assert.deepEqual(bytes(reader, reader.pop()), Array(40).fill(3));
});

test("a link carries both directions between two threads", async () => {
  const sab = createLink(), link = openLink(sab), count = 20000;
  // The other thread answers each entry with its bytes reversed, and
  // sleeps on the bell when it has none.
  const worker = new Worker(`
    const { workerData } = require("node:worker_threads");
    import(workerData.module).then(({ openLink }) => {
      const link = openLink(workerData.sab);
      for (let done = 0; done < workerData.count;) {
        const seen = link.toOwner.bell();
        let entry, worked = false;
        while ((entry = link.toOwner.pop())) {
          worked = true; done++;
          const reply = new Uint8Array(workerData.sab, entry.offset, entry.length).slice().reverse();
          for (let waits = 0; !link.toMain.push(entry.kind, entry.b, entry.a, reply); waits++) {
            if (waits === 3000) throw new Error("No room for a reply");
            link.toMain.waitForRoom(10);
          }
        }
        link.toOwner.release();
        if (!worked) link.toOwner.wait(seen, 1000);
      }
    });`, { eval: true, workerData: { sab, count, module: new URL("../web/shared-ring.js", import.meta.url).href } });
  const failed = new Promise((_, reject) => { worker.once("error", reject); });
  const next = random(7), sent = [];
  let received = 0, waits = 0;
  const receive = () => {
    let entry;
    while ((entry = link.toMain.pop())) {
      const expected = sent.shift();
      assert.deepEqual([entry.kind, entry.a, entry.b], [expected.kind, expected.b, expected.a]);
      assert.deepEqual(bytes(link.toMain, entry), expected.data.reverse());
      received++;
    }
    link.toMain.release();
  };
  await Promise.race([failed, (async () => {
    for (let i = 0; i < count; i++) {
      const data = Array.from({ length: next() % 3000 }, () => next() & 255);
      const item = { kind: 1 + next() % 3, a: next(), b: next(), data };
      // A full queue either way empties as both sides keep reading.
      for (const started = Date.now(); !link.toOwner.push(item.kind, item.a, item.b, Uint8Array.from(data)); waits++) {
        assert(Date.now() - started < 30000, "The other thread must make room");
        receive(); link.toOwner.waitForRoom(10);
      }
      sent.push(item);
      if (i % 64 === 0) { receive(); await null; }
    }
    for (const started = Date.now(); received < count;) {
      assert(Date.now() - started < 30000, "The other thread must answer every entry");
      const seen = link.toMain.bell();
      receive();
      if (received < count) link.toMain.wait(seen, 100);
    }
  })()]);
  assert.equal(sent.length, 0);
  assert.equal(LINK.toOwner + LINK.toMain, sab.byteLength);
  await worker.terminate();
});

// Input reports travel by message and, with shared memory, in a queue too.
function inputs(shared = true) {
  const sender = new InputSender(shared), receiver = new InputReceiver(sender.sab), applied = [];
  return { sender, receiver, applied, apply: input => applied.push(input.buttons) };
}

test("an input report is applied once, from the queue or from its message", () => {
  const { sender, receiver, applied, apply } = inputs();
  const messages = [1, 2, 3, 4, 5].map(buttons => sender.report(7, { buttons }));
  assert.deepEqual(messages.map(message => [message.type, message.epoch, message.serial]),
    [1, 2, 3, 4, 5].map(serial => ["input", 7, serial]));
  // A field in progress takes the queued reports before their messages arrive.
  const sixth = sender.report(7, { buttons: 6 });
  receiver.take(7, apply);
  assert.deepEqual(applied, [1, 2, 3, 4, 5, 6]);
  for (const message of messages) receiver.message(message, 7, apply);
  assert.deepEqual(applied, [1, 2, 3, 4, 5, 6]);
  // A message that arrives first fences its queue entry, and the entries before it.
  const next = [7, 8, 9].map(buttons => sender.report(7, { buttons }));
  receiver.message(sixth, 7, apply);
  receiver.message(next[0], 7, apply);
  receiver.message(next[1], 7, apply);
  receiver.take(7, apply);
  receiver.message(next[2], 7, apply);
  receiver.take(7, apply);
  assert.deepEqual(applied, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
  assert.deepEqual(receiver.stats, { shared: 7, inField: 0, messages: 2 });
});

test("a queued report keeps its nested state", () => {
  const { sender, receiver } = inputs(), seen = [];
  const ports = [];
  ports[1] = { pad3d: { connected: true, x: 12, y: 250, right: 255, left: 0 }, digital: 0x1800 };
  const input = { buttons: 0x1FFF, port2Buttons: 3, ports };
  sender.report(1, input);
  receiver.take(1, report => seen.push(report));
  assert.deepEqual(seen, [{ buttons: 0x1FFF, port2Buttons: 3, ports: [null, ports[1]] }]);
});

test("a report of another epoch is left to its message", () => {
  const { sender, receiver, applied, apply } = inputs();
  // Sent for the machine after a reset this side has not performed yet.
  const early = sender.report(2, { buttons: 1 });
  receiver.take(1, apply);
  receiver.message(early, 1, apply);
  assert.deepEqual(applied, []);
  // The reset has happened when its message arrives: the report applies.
  const late = sender.report(2, { buttons: 2 });
  receiver.message(late, 2, apply);
  receiver.take(2, apply);
  assert.deepEqual(applied, [2]);
  // A report of a machine that is gone applies neither way.
  const stale = sender.report(2, { buttons: 3 });
  receiver.take(3, apply);
  receiver.message(stale, 3, apply);
  assert.deepEqual(applied, [2]);
  assert.deepEqual(receiver.stats, { shared: 0, inField: 0, messages: 1 });
  // Its message was seen all the same: the queue delivers the next report.
  sender.report(3, { buttons: 4 });
  receiver.take(3, apply, true);
  assert.deepEqual(applied, [2, 4]);
});

test("a report the queue missed keeps the reports after it for their messages", () => {
  const { sender, receiver, applied, apply } = inputs();
  // The receiver reads nothing while the queue fills: the last reports
  // travel by message only.
  const messages = Array.from({ length: 400 }, (_, buttons) => sender.report(1, { buttons, port2Buttons: 0 }));
  receiver.take(1, apply, true);
  const queued = applied.length;
  assert(queued > 50 && queued < 400, String(queued));
  // The queue has room again, and a field in progress reads it before the
  // messages of the reports it missed arrive.
  const later = [400, 401].map(buttons => sender.report(1, { buttons, port2Buttons: 0 }));
  receiver.take(1, apply, true);
  assert.equal(applied.length, queued);
  for (const message of [...messages, ...later]) receiver.message(message, 1, apply);
  assert.deepEqual(applied, Array.from({ length: 402 }, (_, buttons) => buttons));
  // The queue delivers again once the messages have caught up.
  sender.report(1, { buttons: 402 });
  receiver.take(1, apply, true);
  assert.equal(applied.at(-1), 402);
  assert.deepEqual(receiver.stats, { shared: queued + 1, inField: queued + 1, messages: 402 - queued });
});

test("a report for a reset this side has not reached is not lost to a field of the old machine", () => {
  const { sender, receiver, applied, apply } = inputs();
  const early = sender.report(2, { buttons: 1 });
  const next = sender.report(2, { buttons: 2 });
  // A field of the old machine reads the queue, then the reset happens,
  // then the messages arrive.
  receiver.take(1, apply, true);
  receiver.message(early, 2, apply);
  receiver.take(2, apply, true);
  receiver.message(next, 2, apply);
  assert.deepEqual(applied, [1, 2]);
});

test("a receiver made later starts from the sender's serial", () => {
  const sender = new InputSender(true), applied = [], apply = input => applied.push(input.buttons);
  const first = new InputReceiver();
  first.message(sender.report(1, { buttons: 1 }), 1, apply);
  const { inputs: sab, inputSerial } = sender.handOver();
  const receiver = new InputReceiver(sab, inputSerial);
  sender.report(1, { buttons: 2 });
  receiver.take(1, apply, true);
  assert.deepEqual(applied, [1, 2]);
  assert.deepEqual(receiver.stats, { shared: 1, inField: 1, messages: 0 });
});

test("a full queue leaves reports to their messages", () => {
  const { sender, receiver, applied, apply } = inputs();
  const messages = Array.from({ length: 2000 }, (_, buttons) => sender.report(1, { buttons, port2Buttons: 0 }));
  for (const message of messages) receiver.message(message, 1, apply);
  receiver.take(1, apply);
  assert.deepEqual(applied, messages.map(message => message.input.buttons));
  assert.deepEqual(receiver.stats, { shared: 0, inField: 0, messages: 2000 });
  // The queue is usable again once it has been read.
  sender.report(1, { buttons: 5000 });
  receiver.take(1, apply, true);
  assert.equal(applied.at(-1), 5000);
  assert.deepEqual(receiver.stats, { shared: 1, inField: 1, messages: 2000 });
});

test("without shared memory every report applies from its message", () => {
  const { sender, receiver, applied, apply } = inputs(false);
  assert.equal(sender.sab, undefined);
  receiver.take(1, apply);
  receiver.message(sender.report(1, { buttons: 1 }), 1, apply);
  receiver.message(sender.report(2, { buttons: 2 }), 1, apply);
  // A message without a serial number, from an older page, applies too.
  receiver.message({ type: "input", epoch: 1, input: { buttons: 3 } }, 1, apply);
  assert.deepEqual(applied, [1, 3]);
  assert.deepEqual(receiver.stats, { shared: 0, inField: 0, messages: 2 });
});
