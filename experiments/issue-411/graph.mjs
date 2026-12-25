// One field. Board -> sealed Sound + raster events -> owner FIFOs.
// Only Rust's Yield certifies a sealed prefix and permission to resume.
// Hold creates a zero-delay Sound -> Board edge even with an empty outbox.
export function fieldGraph(machine, send) {
  let count = 0, last;
  const buffer = new Uint8Array(3 * 9);
  function drain() {
    if (count) send(buffer.slice(0, 9 * count));
    count = 0;
  }
  return progress => {
    const bytes = machine.take_remote_sound_messages();
    // Whitelist exactly one FRONTIER and require the owner's current time.
    // Writes, enable changes, handoff, abandonment and unknown records
    // fence the group. Never consume through a predicted future frontier.
    const time = bytes.length === 9 && bytes[0] === 4
      ? new DataView(bytes.buffer, bytes.byteOffset).getBigUint64(1, true) : undefined;
    if (progress !== 1 || time === undefined || time !== machine.remote_sound_time()
        || (last !== undefined && time <= last)) {
      drain();
      if (bytes.length) send(bytes);
      last = undefined;
      return false;
    }
    last = time;
    buffer.set(bytes, count++ * 9);
    if (count === 3) {
      // No intervening input or ownership edge. All three advances still
      // execute. Only the packet and the raster release are coalesced.
      drain();
      machine.flush_video_output();
      return true;
    }
    return false;
  };
}
