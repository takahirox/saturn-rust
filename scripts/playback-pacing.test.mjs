import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

// Execute the production loop with a virtual host clock. These assertions do
// not require spare CPU capacity on a shared browser/CI machine.
const source = readFileSync(new URL("../web/playback-worker.js", import.meta.url), "utf8");
const from = source.indexOf("async function start(");
const to = source.indexOf("\nasync function dispatch(", from);
const limits = source.match(/^const (?:MAX_PACING_LAG_FIELDS|RESET_PACING_GAP_FIELDS) = .*;$/gm);
assert(from >= 0 && to > from && limits?.length === 2, "production pacing loop must be exercised");

async function simulate({ period = 449204000 / 26874100, cost, paced = true,
  stallAt = 0, stallMs = 0, duration = 5000 }) {
  let now = 0, fields = 0;
  const delays = [], messages = [];
  const context = {
    playing: false, playWanted: true, run: Promise.resolve(), epoch: 0,
    performance: { now: () => now },
    self: { postMessage: message => messages.push(message) },
    stop: async () => { context.playing = false; },
    drainSettledAudio: async () => {},
    delay: async ms => {
      assert(ms > 0);
      delays.push({ after: fields, ms, at: now }); now += ms;
      if (now >= duration) context.playing = false;
    },
    produce: async automatic => {
      if (automatic && !context.playing) return null;
      fields++;
      now += cost(fields, period);
      if (fields === stallAt) now += stallMs;
      if (now >= duration) context.playing = false;
      assert(fields < 100000, "virtual producer must remain bounded");
      return period;
    },
  };
  runInNewContext(`${limits.join('\n')}\n${source.slice(from, to)}\nglobalThis.begin = start;`, context);
  await context.begin({ paced }); await context.run;
  assert.deepEqual(messages, []);
  return { now, fields, delays, guestMs: fields * period };
}

test("short slow fields retain nominal cadence without requiring host headroom", async () => {
  for (const period of [449204000 / 26874100, 20]) {
    const result = await simulate({ period, cost: (field, p) => (field % 22 ? 0.84 : 3.24) * p });
    assert(Math.abs(result.guestMs - 5000) <= period * 2, JSON.stringify(result));
    assert(result.delays.length > 0, "spare time must still be paced");
  }
});

test("slow fields keep the bounded catch-up time after repeated overruns", async () => {
  const result = await simulate({ period: 20, cost: (field, p) => field <= 20 ? p * 2 : p / 10 });
  assert.equal(result.delays[0]?.after, 38);
});

test("a long host stall rebases rather than replaying the wall-time backlog", async () => {
  const period = 449204000 / 26874100;
  const result = await simulate({ period, cost: (_, p) => p / 10, stallAt: 60, stallMs: 1000 });
  assert(Math.abs(result.guestMs - 4000) <= period * 2, JSON.stringify(result));
  const nextDelay = result.delays.find(delay => delay.after >= 60);
  assert(nextDelay && nextDelay.after <= 62, "a long stall must not trigger a long catch-up burst");
});

test("a permanently slow host keeps every produced field and reports its lower rate", async () => {
  const period = 449204000 / 26874100;
  const result = await simulate({ period, cost: (_, p) => p * 2 });
  assert.equal(result.fields, Math.ceil(5000 / (period * 2)));
  assert.equal(result.delays.length, 0, "a slow producer must not add artificial waiting");
});

test("uncapped playback does not acquire pacing waits", async () => {
  const result = await simulate({ cost: () => 1, paced: false });
  assert.equal(result.fields, 5000);
  assert.equal(result.delays.length, 0);
});

test("renderer overlap publishes only one early prefix of a paced field", () => {
  const start = source.indexOf("function replayAtYield(");
  const end = source.indexOf("\nasync function produce(", start);
  assert(start >= 0 && end > start);
  let now = 11, flushes = 0;
  const video = { replayMs: 0 }, pending = new Map();
  const replay = runInNewContext(`(${source.slice(start, end)})`, {
    video, pending, performance: { now: () => now },
    machine: { flush_video_output: () => { flushes++; } },
  });
  assert.equal(replay(20), undefined, "no estimate before a receipt");
  video.replayMs = 5;
  assert.equal(replay(Infinity), undefined, "unpaced playback");
  const onYield = replay(20);
  onYield();
  assert.equal(flushes, 0);
  now = 16;
  onYield();
  onYield();
  assert.equal(flushes, 1);
  replay(20)();
  assert.equal(flushes, 2, "a new field gets its own prefix");

  video.replayMs = 2;
  video.lastReceiptAt = 16;
  now = 18;
  const idle = replay(36);
  now = 30;
  for (let j = 0; j < 10; j++) idle();
  assert.equal(flushes, 2, "a short prefix stays local");
  idle();
  assert.equal(flushes, 3, "an idle renderer starts before the original deadline");
  now = 35;
  idle();
  assert.equal(flushes, 3, "an idle renderer receives one substantial prefix");

  pending.set(1, {});
  const queued = replay(40);
  for (let j = 0; j < 12; j++) queued();
  assert.equal(flushes, 3, "a pending field invalidates the idle estimate");
  now = 37;
  queued();
  assert.equal(flushes, 4, "the original deadline still applies");
  pending.clear();
  now = 40;
  video.lastReceiptAt = now;
  video.replayMs = 6;
  const expensive = replay(51);
  for (let j = 0; j < 11; j++) expensive();
  assert.equal(flushes, 4);
  now = 41;
  expensive();
  assert.equal(flushes, 5, "expensive replay overlaps three extra milliseconds");

  pending.set(2, {});
  const draining = replay(60);
  pending.clear();
  now = 50;
  for (let j = 0; j < 12; j++) draining();
  assert.equal(flushes, 5, "a mid-field receipt cannot enable the extra overlap");
  now = 53;
  draining();
  assert.equal(flushes, 6);
});
