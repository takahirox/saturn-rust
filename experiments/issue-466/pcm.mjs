// SPDX-License-Identifier: MIT
// Injected into the measurement page. Observe the existing ordered Worklet
// channel without awaiting its acknowledgements or changing field credit.
export function measurePCM(state, client, delayed) {
  const audio = client.onAudio.bind(client);
  const pending = [];
  const now = () => performance.now();
  state.pcm = [];
  let port, current;
  function observePort(output) {
    if (output.context.sampleRate !== 44100) throw Error("unexpected PCM sample rate");
    port = output.node.port;
    const post = port.postMessage.bind(port);
    port.postMessage = (data, ...args) => {
      if (!data.pcm) return post(data, ...args);
      if (data.stretch || !current || current.post != null) throw Error("unexpected PCM delivery");
      current.frames = data.pcm.length / 2;
      current.post = now();
      post(data, ...args);
      pending.push(current);
    };
    port.addEventListener("message", ({data}) => {
      if (!data.ack) return;
      const entry = pending.shift();
      if (!entry || data.ack !== entry.frames) throw Error("PCM acknowledgement mismatch");
      entry.ack = now();
      entry.queued = data.queued;
    });
  }
  client.onAudio = packet => {
    const entry = {seq:packet.sequence, received:now(), samples:packet.pcm.length / 2};
    state.pcm.push(entry);
    const deliver = () => {
      current = entry;
      if (!port && state.app.audio.node) observePort(state.app.audio);
      entry.delivery = now();
      return audio(packet);
    };
    // PlaybackClient serializes onAudio, including real capacity waits.
    // Empty packets have no send. Sound may return several fields together.
    if (delayed && packet.sequence % 9 === 0)
      return new Promise(resolve => setTimeout(resolve, 24)).then(deliver);
    return deliver();
  };
}
