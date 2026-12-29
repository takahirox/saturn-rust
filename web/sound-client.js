// Main consumes a verified Sound prefix while its exclusive Worker computes
// ahead. Every shared input and completed field returns canonical Sound state.
import { LINK, createLink, openLink, sharedMemoryAvailable, split } from "./shared-ring.js";
// Whole 100 ms waits for the owner on the shared link before Main gives up.
const WAITS = 50;
const clock = (lo, hi) => BigInt(lo) | BigInt(hi) << 32n;
const utf8 = new TextDecoder();
class TransportError extends Error {}
// The shared link itself did not carry an entry in time.
class LinkError extends TransportError {}
export const SOUND_TRANSPORT_METHODS = new Set([
  "sound_worker_field_eligible", "export_sound_delta", "restore_remote_sound_delta",
  "remote_sound_projection_range", "accept_remote_sound_projection", "extend_remote_sound_projection",
  "remote_sound_projection_time", "advance_sound_projection_field", "advance_sound_rendezvous_field",
  "sound_rendezvous_boundary", "acknowledge_sound_rendezvous", "reset_sound_transport", "abort_sound_transport",
  "set_remote_sound", "configure_remote_sound", "advance_remote_sound_field", "take_remote_sound_messages",
  "remote_sound_time", "remote_sound_interval", "push_remote_sound_pcm", "restore_remote_sound",
  "settle_remote_sound", "reset_remote_sound", "remote_sound_stats",
]);
export class SoundClient {
  constructor(machine) {
    this.machine = machine;
    this.serial = 0;
    this.waiters = [];
    this.stats = { jobs: 0, extensions: 0, toWorkerBytes: 0, toMainBytes: 0 };
    this.spawn();
  }
  spawn() {
    this.disabled = false; this.failure = null; this.active = false;
    this.remoteFailure = null; this.remoteWaiter = null; this.pcmReplies = 0;
    if (!this.machine.export_sound_delta) { this.disabled = true; this.ready = Promise.resolve(); return; }
    let worker;
    try { worker = this.worker = new Worker(new URL("./sound-worker.js", import.meta.url), { type: "module" }); }
    catch (error) { this.disabled = true; this.failure = error; this.ready = Promise.resolve(); return; }
    const ready = new Promise((resolve, reject) => { this.readyResolve = resolve; this.readyReject = reject; });
    this.ready = ready.catch(() => { this.disabled = true; });
    // With shared memory the relaxed link is two queues and Main waits for
    // the owner without leaving the field (shared-ring.js).
    this.link = null;
    if (this.machine.advance_remote_sound_field && sharedMemoryAvailable() && !this.linkFailed) {
      this.link = openLink(createLink());
      worker.postMessage({ type: "remote-shared", sab: this.link.sab });
    }
    worker.onmessage = ({ data }) => {
      if (this.worker !== worker) return;
      if (data.type === "ready") { this.readyResolve(); return; }
      if (data.type === "settled" && this.settleResolve && data.job === this.serial) {
        this.settleResolve();
        this.settleResolve = this.settleReject = null;
        return;
      }
      if (data.type?.startsWith("remote-")) { this.remoteMessage(data); return; }
      if (data.type === "reset" && this.resetResolve && data.job === this.serial && !this.active) {
        this.pcmReplies = 0;
        const resolve = this.resetResolve;
        this.resetResolve = null; this.resetReject = null; resolve(); return;
      }
      if (data.type === "error") { this.fail(new TransportError(data.message)); return; }
      if (!this.active || data.job !== this.serial) { this.fail(new TransportError("Stale Sound reply")); return; }
      if (data.type === "prefix") {
        if (!(data.prefix instanceof Uint32Array) || data.prefix.length !== 7) {
          this.fail(new TransportError("Invalid Sound prefix")); return;
        }
        this.latest = { stable: clock(data.prefix[4], data.prefix[5]), irq: Boolean(data.prefix[6]), done: data.done };
        for (const waiter of this.waiters.splice(0)) waiter.resolve();
      } else if (data.type === "state" && this.finishResolve && data.state instanceof Uint8Array) {
        this.active = false; this.stats.toMainBytes += data.state.length;
        const resolve = this.finishResolve;
        this.finishResolve = null; this.finishReject = null; resolve(data.state);
      } else this.fail(new TransportError("Unexpected Sound reply"));
    };
    worker.onerror = event => { if (this.worker === worker) this.fail(new TransportError(event.message)); };
  }
  // Relaxed playback: Sound follows Main on the Worker (src/sound/remote.rs).
  // Main forwards ordered records without waiting and stops only before a
  // CPU read of Sound, which waits for the Worker's canonical state.
  remoteMessage(data) {
    const m = this.machine;
    if (data.type === "remote-pcm") {
      this.pcmReplies++;
      if (!this.remoteFailure) m.push_remote_sound_pcm(data.interval, data.pcm);
    } else if (data.type === "remote-state" && this.remoteWaiter?.job === data.job) {
      // The returned state excludes PCM already sent on this FIFO. Keep the
      // replay log intact if any of those replies failed to reach Main.
      if (data.pcmReplies !== this.pcmReplies) {
        this.failRemote(new TransportError("Incomplete remote Sound output"));
        return;
      }
      const waiter = this.remoteWaiter;
      this.remoteWaiter = null; waiter.resolve(data);
    } else this.failRemote(new TransportError(data.message ?? "Unexpected remote Sound reply"));
  }
  failRemote(error) {
    // A link that did not carry its entries is not tried again: the next
    // boot uses messages.
    if (error instanceof LinkError) this.linkFailed = true;
    if (this.remoteFailure) return;
    this.remoteFailure = error;
    const waiter = this.remoteWaiter;
    this.remoteWaiter = null; waiter?.reject(error);
  }
  remoteAvailable() {
    return !this.disabled && !this.remoteFailure && Boolean(this.machine.advance_remote_sound_field);
  }
  postRemoteRecords() {
    const records = this.machine.take_remote_sound_messages();
    if (!records.length || !this.worker) return;
    if (this.link) {
      const pieces = split(records, this.link.toOwner.limit);
      pieces.forEach((piece, index) => this.enqueue(index + 1 < pieces.length ? LINK.PART : LINK.RECORDS, 0, 0, piece));
    } else this.worker.postMessage({ type: "remote-records", records }, [records.buffer]);
  }
  // The shared link. The owner serves its queue from "remote-serve" until
  // the END entry; Main's entries wait in the queue until then.
  // A wait counts towards its limit only when it ran its whole time, so a
  // suspended page does not fail the link.
  enqueue(kind, a, b, ...parts) {
    for (let waits = 0; !this.link.toOwner.push(kind, a, b, ...parts);) {
      if (waits === WAITS) throw new LinkError("Remote Sound queue is full");
      if (this.link.toOwner.waitForRoom(100) === "timed-out") waits++;
    }
  }
  served(work) {
    this.worker.postMessage({ type: "remote-serve" });
    try { return work(); }
    finally {
      try { this.enqueue(LINK.END, 0, 0); }
      catch (error) { this.fail(error); }
    }
  }
  // The owner's output so far; with `job`, wait for that return and apply it.
  receiveShared(job = null) {
    const m = this.machine, { sab, toMain } = this.link;
    for (let waits = 0;;) {
      const seen = toMain.bell();
      let entry;
      while ((entry = toMain.pop())) {
        if (entry.kind === LINK.PCM) {
          if (!this.remoteFailure) m.push_remote_sound_pcm(clock(entry.a, entry.b), new Int16Array(sab, entry.offset, entry.length >> 1));
        } else if (entry.kind === LINK.STATE && entry.a === job) {
          const pcm = new Int16Array(sab, entry.offset, entry.b >> 1);
          const packet = new Uint8Array(sab, entry.offset + entry.b, entry.length - entry.b);
          try { m.restore_remote_sound(pcm, packet); }
          catch (error) { throw new TransportError(String(error?.message ?? error)); }
          finally { toMain.release(); }
          return;
        } else {
          const message = entry.kind === LINK.ERROR ? utf8.decode(new Uint8Array(sab, entry.offset, entry.length).slice())
            : "Unexpected remote Sound reply";
          toMain.release();
          throw new TransportError(message);
        }
      }
      toMain.release();
      if (job === null) return;
      if (waits === WAITS) throw new LinkError("Remote Sound owner did not answer");
      if (toMain.wait(seen, 100) === "timed-out") waits++;
    }
  }
  takeSharedSound(at) {
    if (this.remoteFailure) throw this.remoteFailure;
    const job = ++this.remoteJob >>> 0;
    this.enqueue(LINK.FINISH, Number(at & 0xFFFFFFFFn), Number(at >> 32n), new Uint32Array([job]));
    this.receiveShared(job);
  }
  remoteFinish(at) {
    if (this.remoteFailure) return Promise.reject(this.remoteFailure);
    const job = ++this.remoteJob;
    return new Promise((resolve, reject) => {
      this.remoteWaiter = { job, resolve, reject };
      this.worker.postMessage({ type: "remote-finish", job, at });
    });
  }
  async takeRemoteSound(at) {
    const { pcm, packet } = await this.remoteFinish(at);
    try { this.machine.restore_remote_sound(pcm, packet); }
    catch (error) { throw new TransportError(String(error?.message ?? error)); }
  }
  // A completed field already posted its final frontier. Take the owner's
  // delta just as for a CPU read, even after many fields without a read.
  async settleAtBoundary() {
    if (!this.remoteOn) return;
    const at = this.machine.remote_sound_time();
    if (at != null && this.remoteAvailable()) {
      try {
        if (this.link) this.served(() => this.takeSharedSound(at));
        else await this.takeRemoteSound(at);
        return;
      } catch (error) { this.failRemote(error); }
    }
    this.settle();
  }
  // Synchronous fallback when the owner is unavailable.
  settle() {
    const m = this.machine;
    if (!this.remoteOn) return;
    m.settle_remote_sound();
    if (this.remoteFailure) { m.set_remote_sound(false); this.remoteOn = false; m.take_remote_sound_messages(); }
    else if (this.link) {
      try { this.served(() => this.postRemoteRecords()); }
      catch (error) { this.failRemote(error); }
    } else this.postRemoteRecords();
  }
  // Also fence stale PCM replies after local fallback before encoding.
  async waitForSettlement() {
    if (this.active || this.remoteWaiter || this.settleResolve) throw new TransportError("Sound is still busy");
    if (this.disabled || !this.worker) return;
    await new Promise((resolve, reject) => {
      this.settleResolve = resolve;
      this.settleReject = reject;
      this.worker.postMessage({ type: "settle", job: this.serial });
    });
  }
  async advanceRelaxedField(onYield) {
    const m = this.machine;
    if (!this.remoteOn) { m.set_remote_sound(true); this.remoteOn = true; this.remoteJob = 0; }
    try {
      if (this.link) {
        this.served(() => {
          for (;;) {
            const progress = m.advance_remote_sound_field();
            this.postRemoteRecords();
            this.receiveShared();
            if (progress === 0) return;
            onYield?.();
            if (progress === 2) this.takeSharedSound(m.remote_sound_time());
          }
        });
        return;
      }
      for (;;) {
        const progress = m.advance_remote_sound_field();
        this.postRemoteRecords();
        if (progress === 0) return;
        onYield?.();
        if (progress === 2) await this.takeRemoteSound(m.remote_sound_time());
      }
    } catch (error) {
      if (!(error instanceof TransportError)) throw error;
      // Main retains Sound at the handoff and every record since: finish
      // the field with Sound recomputed and kept locally.
      this.failRemote(error);
      this.settle();
      while (m.advance_remote_sound_field() !== 0);
    }
  }
  fail(error) {
    this.failRemote(error);
    this.disabled = true; this.failure = error;
    this.worker?.terminate(); this.worker = null;
    this.readyReject?.(error); this.finishReject?.(error); this.resetReject?.(error);
    this.settleReject?.(error);
    this.settleResolve = this.settleReject = null;
    this.resetResolve = null; this.resetReject = null;
    this.finishResolve = null; this.finishReject = null;
    for (const waiter of this.waiters.splice(0)) waiter.reject(error);
  }
  close() { this.fail(new TransportError("Sound owner closed")); }
  async reset() {
    await this.ready;
    if (this.active || this.finishResolve || this.waiters.length) throw new TransportError("Reset requires canonical Sound ownership");
    this.machine.reset_sound_transport?.();
    if (this.machine.reset_remote_sound) {
      // Both sides restart their transfers, also after a remote failure.
      this.machine.reset_remote_sound();
      this.machine.take_remote_sound_messages();
      if (!this.disabled && this.worker) {
        // Entries of the old transfers must not reach the new ones.
        if (this.link) this.link = this.linkFailed ? null : openLink(createLink());
        this.worker.postMessage({ type: "remote-reset", sab: this.link?.sab });
        this.remoteFailure = null;
      }
    }
    if (this.disabled || !this.worker) {
      this.close(); this.spawn(); await this.ready; return;
    }
    // Keep a healthy owner and its loaded module. Local media replacement and
    // restart must not fetch scripts or Wasm again; only reset its Rust state.
    this.serial++; this.latest = null;
    await new Promise((resolve, reject) => {
      this.resetResolve = resolve; this.resetReject = reject;
      this.worker.postMessage({ type: "reset", job: this.serial });
    });
  }
  async next(after = null) {
    if (this.failure) throw this.failure;
    if (this.latest && (after === null || this.latest.stable > after || this.latest.done)) return this.latest;
    await new Promise((resolve, reject) => this.waiters.push({ resolve, reject }));
    return this.next(after);
  }
  async begin(state, end) {
    if (this.active) throw new TransportError("Duplicate Sound ownership");
    this.active = true; this.latest = null; this.serial++; this.stats.jobs++; this.stats.toWorkerBytes += state.length;
    this.worker.postMessage({ type: "load", job: this.serial, state, end }, [state.buffer]);
    return this.next();
  }
  finish(at) {
    if (this.failure) return Promise.reject(this.failure);
    if (!this.active || this.finishResolve) return Promise.reject(new TransportError("Invalid Sound return"));
    return new Promise((resolve, reject) => {
      this.finishResolve = resolve; this.finishReject = reject;
      this.worker.postMessage({ type: "finish", job: this.serial, at });
    });
  }
  finishSynchronousField() {
    const m = this.machine;
    m.acknowledge_sound_rendezvous();
    while (!m.advance_sound_rendezvous_field()) m.acknowledge_sound_rendezvous();
  }
  async advanceField(onYield) {
    await this.ready;
    const m = this.machine;
    if (!m.sound_worker_field_eligible() && this.remoteAvailable()) return this.advanceRelaxedField(onYield);
    if (this.disabled || !m.sound_worker_field_eligible()) {
      this.settle();
      m.advance_video_field(); return;
    }
    let remote = false, frontier = 0n, end = 0n, done = false, nativeFailure = false;
    const canonicalize = async () => {
      const state = await this.finish(m.remote_sound_projection_time());
      m.restore_remote_sound_delta(state); remote = false;
    };
    try {
      for (;;) {
        if (!remote) {
          if (!m.sound_worker_field_eligible()) { this.finishSynchronousField(); return; }
          const range = m.remote_sound_projection_range(524288);
          if (range.length) {
            const origin = clock(range[0], range[1]); end = clock(range[2], range[3]);
            const prefix = await this.begin(m.export_sound_delta(), end);
            // Physical controller reports can update SMPC deadlines while Main
            // is stationary. Recheck admission before publishing any prefix.
            const current = m.remote_sound_projection_range(524288);
            if (current.length && clock(current[0], current[1]) === origin) {
              const freshEnd = clock(current[2], current[3]);
              end = freshEnd < end ? freshEnd : end;
              frontier = prefix.stable < end ? prefix.stable : end;
            } else frontier = origin;
            if (frontier > origin) {
              m.accept_remote_sound_projection(origin, end, frontier, prefix.irq); remote = true;
            } else m.restore_remote_sound_delta(await this.finish(origin));
          }
        }
        try { done = m.advance_sound_projection_field(); }
        catch (error) { nativeFailure = true; throw error; }
        if (remote) {
          if (done || m.sound_rendezvous_boundary().length) await canonicalize();
          else {
            const at = m.remote_sound_projection_time();
            if (at !== frontier) throw new TransportError("Main stopped outside its Sound frontier");
            if (at < end) {
              const prefix = await this.next(frontier);
              const through = prefix.stable < end ? prefix.stable : end;
              if (through > at) { m.extend_remote_sound_projection(through); frontier = through; this.stats.extensions++; continue; }
            }
            await canonicalize();
          }
        }
        if (done) return;
        m.acknowledge_sound_rendezvous();
      }
    } catch (error) {
      this.close(); this.active = false;
      // Main retained real hardware at the forecast origin. Replay only that
      // input-free prefix on transport failure, then continue synchronously.
      m.abort_sound_transport();
      if (nativeFailure) throw error;
      if (!done) this.finishSynchronousField();
    }
  }
}
