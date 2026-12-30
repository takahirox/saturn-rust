//! Guest PCM to the host's output device.
//!
//! The board thread pushes the stereo 44.1 kHz frames of each field into a
//! queue; the device's callback resamples them to its own rate. The queue is
//! kept near `RESERVE` by a rate change too small to hear, which also
//! absorbs the difference between the device's clock and the pacing clock.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::Arc;
use std::sync::atomic::{
    AtomicI16, AtomicU32, AtomicU64, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

const GUEST_RATE: f64 = 44_100.0;
/// Frames; a power of two.
const CAPACITY: usize = 1 << 14;
/// Frames queued before playout starts, and the depth playout holds: 54 ms,
/// half of the browser player's reserve.
pub const RESERVE: usize = 2400;
/// A queue this deep is cut back to the reserve at once: after a stall the
/// board makes up its fields, and the rate change alone would leave the
/// sound late for seconds per field.
const TRIM: usize = RESERVE + 4 * 735;
/// The largest rate change, as a fraction.
const NUDGE: f64 = 0.005;

/// One producer, one consumer.
pub struct Queue {
    samples: Box<[AtomicI16]>,
    read: AtomicUsize,
    write: AtomicUsize,
    pub underruns: AtomicU64,
    /// Frames refused because the queue was full.
    pub dropped: AtomicU64,
    /// Frames skipped to bring a deep queue back to the reserve.
    pub trimmed: AtomicU64,
}

impl Queue {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            samples: (0..CAPACITY * 2).map(|_| AtomicI16::new(0)).collect(),
            read: AtomicUsize::new(0),
            write: AtomicUsize::new(0),
            underruns: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            trimmed: AtomicU64::new(0),
        })
    }

    pub fn frames(&self) -> usize {
        self.write
            .load(Acquire)
            .wrapping_sub(self.read.load(Acquire))
    }

    /// Interleaved frames. What does not fit is dropped and counted.
    pub fn push(&self, pcm: &[i16]) {
        let write = self.write.load(Relaxed);
        let room = CAPACITY - write.wrapping_sub(self.read.load(Acquire));
        let frames = (pcm.len() / 2).min(room);
        self.dropped
            .fetch_add((pcm.len() / 2 - frames) as u64, Relaxed);
        for (index, frame) in pcm.as_chunks::<2>().0.iter().take(frames).enumerate() {
            let at = (write.wrapping_add(index) & (CAPACITY - 1)) * 2;
            self.samples[at].store(frame[0], Relaxed);
            self.samples[at + 1].store(frame[1], Relaxed);
        }
        self.write.store(write.wrapping_add(frames), Release);
    }

    fn frame(&self, index: usize) -> [f32; 2] {
        let at = (index & (CAPACITY - 1)) * 2;
        [
            f32::from(self.samples[at].load(Relaxed)) / 32768.0,
            f32::from(self.samples[at + 1].load(Relaxed)) / 32768.0,
        ]
    }
}

/// The open device. Dropping it stops the sound.
pub struct Output {
    stream: cpal::Stream,
    pub queue: Arc<Queue>,
    /// The scale of the output, as an `f32`'s bits.
    volume: Arc<AtomicU32>,
}

impl Output {
    /// `volume` scales the output; 0 keeps the device open and silent.
    pub fn open(volume: f32) -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No sound output device")?;
        let supported = device
            .default_output_config()
            .map_err(|error| error.to_string())?;
        let config: cpal::StreamConfig = supported.into();
        let (rate, channels) = (config.sample_rate, usize::from(config.channels));
        let queue = Queue::new();
        let source = queue.clone();
        let volume = Arc::new(AtomicU32::new(volume.to_bits()));
        let scale = volume.clone();
        let (mut playing, mut phase, mut level) = (false, 0.0f64, RESERVE as f64);
        let stream = device
            .build_output_stream(
                config,
                move |output: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    let volume = f32::from_bits(scale.load(Relaxed));
                    let deep = source.frames();
                    if deep > TRIM {
                        let read = source.read.load(Relaxed);
                        source
                            .read
                            .store(read.wrapping_add(deep - RESERVE), Release);
                        source.trimmed.fetch_add((deep - RESERVE) as u64, Relaxed);
                        level = RESERVE as f64;
                    }
                    level += (source.frames() as f64 - level) * 0.05;
                    let nudge =
                        ((level - RESERVE as f64) / RESERVE as f64 * 0.02).clamp(-NUDGE, NUDGE);
                    let step = GUEST_RATE / f64::from(rate) * (1.0 + nudge);
                    for frame in output.chunks_mut(channels) {
                        frame.fill(0.0);
                        let queued = source.frames();
                        if !playing {
                            if queued < RESERVE {
                                continue;
                            }
                            playing = true;
                        }
                        if queued < 2 {
                            playing = false;
                            source.underruns.fetch_add(1, Relaxed);
                            continue;
                        }
                        let read = source.read.load(Relaxed);
                        let (a, b) = (source.frame(read), source.frame(read.wrapping_add(1)));
                        let at = phase as f32;
                        let stereo = [a[0] + (b[0] - a[0]) * at, a[1] + (b[1] - a[1]) * at];
                        if let [mono] = frame {
                            *mono = (stereo[0] + stereo[1]) * 0.5 * volume;
                        } else {
                            // Further channels stay silent.
                            for (sample, value) in frame.iter_mut().zip(stereo) {
                                *sample = value * volume;
                            }
                        }
                        phase += step;
                        let whole = (phase as usize).min(queued - 1);
                        // Never beyond the last queued frame.
                        phase = (phase - whole as f64).min(1.0);
                        source.read.store(read.wrapping_add(whole), Release);
                    }
                },
                |error| eprintln!("sound output: {error}"),
                None,
            )
            .map_err(|error| error.to_string())?;
        stream.play().map_err(|error| error.to_string())?;
        Ok(Self {
            stream,
            queue,
            volume,
        })
    }

    /// Scale the output from now on; 0 is silent.
    pub fn set_volume(&self, volume: f32) {
        self.volume.store(volume.clamp(0.0, 1.0).to_bits(), Relaxed);
    }

    /// Stop the device's callbacks, or start them again. Android leaves a
    /// stream running while its program is not in front.
    pub fn play(&self, playing: bool) -> Result<(), String> {
        if playing {
            self.stream.play().map_err(|error| error.to_string())
        } else {
            self.stream.pause().map_err(|error| error.to_string())
        }
    }
}
