//! What the microphone hears: `Ear` takes it in the audio callback, `Pipe` carries it out of
//! there and `Tape` keeps it.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cpal::{FromSample, Sample, SizedSample};

use crate::RATE;
use crate::program::seconds_between;
use crate::resample::Resampler;

/// Samples that wait in the pipe at most: 2.7 seconds at 192 kHz. A power of two.
const ROOM: usize = 1 << 19;
/// Longest delay between sound and callback that is believed.
const MAX_DELAY: Duration = Duration::from_secs(5);
/// Seconds after which the start of the recording is known well enough.
const SETTLED: f64 = 1.0;
/// Louder than any sound card means it. Keeps one broken sample from drowning all others.
const LOUDEST: f32 = 4.0;
/// Peak that quiet recordings are brought to: -3 dB.
const GOOD_PEAK: f32 = 0.708;
/// Most that they are made louder: 12 dB.
const MOST_GAIN: f32 = 4.0;
/// Largest value that fits into an i16.
const FULL: f32 = 32767.0 / 32768.0;
/// Decibels below full scale where the meter starts.
const METER: f32 = 60.0;
/// How far the meter falls in a second.
const FALL: f32 = 1.5;

/// Carries samples from the audio callback to another thread. Neither side waits for the other.
pub struct Pipe {
    /// A ring of f32, as bits.
    samples: Box<[AtomicU32]>,
    /// How many were ever written and read.
    written: AtomicUsize,
    read: AtomicUsize,
    /// Samples per second. 0 until the microphone is opened.
    rate: AtomicU32,
    start: Instant,
    /// When the first sample was heard, in nanoseconds from `start`. `i64::MAX` = not yet.
    since: AtomicI64,
}

impl Pipe {
    pub fn new() -> Pipe {
        Pipe {
            samples: (0..ROOM).map(|_| AtomicU32::new(0)).collect(),
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            rate: AtomicU32::new(0),
            start: Instant::now(),
            since: AtomicI64::new(i64::MAX),
        }
    }

    pub fn since(&self) -> Option<Instant> {
        let nanos = self.since.load(Ordering::Relaxed);
        let apart = Duration::from_nanos(nanos.unsigned_abs());
        match nanos {
            i64::MAX => None,
            0.. => self.start.checked_add(apart),
            _ => self.start.checked_sub(apart),
        }
    }

    /// Adds all that has come to `out`. For one thread at a time.
    fn take(&self, out: &mut Vec<f32>) {
        let read = self.read.load(Ordering::Relaxed);
        let count = self
            .written
            .load(Ordering::Acquire)
            .wrapping_sub(read)
            .min(ROOM);
        out.extend((0..count).map(|i| {
            let bits = self.samples[read.wrapping_add(i) % ROOM].load(Ordering::Relaxed);
            f32::from_bits(bits)
        }));
        self.read.store(read.wrapping_add(count), Ordering::Release);
    }
}

/// Runs in the audio callback. Does not block, allocate or free.
pub struct Ear {
    pipe: Arc<Pipe>,
    rate: u32,
    channels: usize,
    /// How many samples of each channel have come.
    heard: u64,
    /// How many of them did not fit into the pipe. Silence takes their place, so that what comes
    /// after them is not early.
    missing: usize,
}

impl Ear {
    /// Only one for each pipe. `rate` and `channels` are not 0.
    pub fn new(pipe: Arc<Pipe>, rate: u32, channels: usize) -> Ear {
        pipe.rate.store(rate, Ordering::Release);
        Ear {
            pipe,
            rate,
            channels,
            heard: 0,
            missing: 0,
        }
    }

    /// Takes a buffer. `delay`: from when its first sample was in the air until `now`, as far as
    /// the sound system knows.
    pub fn hear<T: SizedSample>(&mut self, data: &[T], now: Instant, delay: Duration)
    where
        f32: FromSample<T>,
    {
        let count = data.len() / self.channels;
        if count == 0 {
            return;
        }
        let rate = f64::from(self.rate);
        let before = self.heard as f64 / rate;
        if before < SETTLED {
            // It cannot have come before it was complete.
            let length = Duration::from_secs_f64(count as f64 / rate);
            let delay = if delay > MAX_DELAY { length } else { delay };
            let since =
                seconds_between(self.pipe.start, now) - delay.max(length).as_secs_f64() - before;
            // Callbacks may run late but never early, and the samples themselves are regular. So
            // the one that was the least late knows best.
            let nanos = (since * 1e9) as i64;
            self.pipe.since.fetch_min(nanos, Ordering::Relaxed);
        }
        self.heard += count as u64;

        let mut written = self.pipe.written.load(Ordering::Relaxed);
        let read = self.pipe.read.load(Ordering::Acquire);
        let mut room = ROOM - written.wrapping_sub(read).min(ROOM);
        let mut write = |value: f32| {
            self.pipe.samples[written % ROOM].store(value.to_bits(), Ordering::Relaxed);
            written = written.wrapping_add(1);
        };
        let silence = self.missing.min(room);
        (0..silence).for_each(|_| write(0.0));
        self.missing -= silence;
        room -= silence;
        let fits = count.min(room);
        for frame in data.chunks_exact(self.channels).take(fits) {
            let sum: f32 = frame.iter().map(|&value| sensible(value)).sum();
            write(sum / self.channels as f32);
        }
        self.missing += count - fits;
        self.pipe.written.store(written, Ordering::Release);
    }
}

fn sensible<T: SizedSample>(value: T) -> f32
where
    f32: FromSample<T>,
{
    let value = f32::from_sample(value);
    if value.is_finite() {
        value.clamp(-LOUDEST, LOUDEST)
    } else {
        0.0
    }
}

/// The recording until now.
pub struct Tape {
    /// In seconds. What comes later is not kept.
    longest: f64,
    /// Never full: keeps the last `longest` seconds, not the first.
    rolling: bool,
    /// None until something has come.
    resampler: Option<Resampler>,
    /// At `RATE`.
    samples: Vec<f32>,
    /// How many have come, at the rate of the microphone.
    count: u64,
    seconds: f64,
    level: f32,
    /// Whether any of it was not exactly 0.
    heard: bool,
}

impl Tape {
    pub fn new(longest: f64) -> Tape {
        Tape {
            longest,
            rolling: false,
            resampler: None,
            samples: Vec::new(),
            count: 0,
            seconds: 0.0,
            level: 0.0,
            heard: false,
        }
    }

    /// For listening on and on: forgets the oldest when nobody takes it.
    pub fn rolling(longest: f64) -> Tape {
        Tape {
            rolling: true,
            ..Tape::new(longest)
        }
    }

    /// Takes what has come through the pipe. False if there was nothing.
    pub fn take_from(&mut self, pipe: &Pipe) -> bool {
        let mut new = Vec::new();
        pipe.take(&mut new);
        if new.is_empty() {
            return false;
        }
        // Not 0, because something has come.
        let rate = pipe.rate.load(Ordering::Acquire);
        if !self.rolling {
            let most = (self.longest * f64::from(rate)).round() as u64;
            new.truncate((most - self.count) as usize);
        }
        self.count += new.len() as u64;
        self.seconds = self.count as f64 / f64::from(rate);
        self.heard |= new.iter().any(|&v| v != 0.0);
        let fallen = self.level - FALL * new.len() as f32 / rate as f32;
        self.level = if self.is_full() {
            0.0
        } else {
            meter(&new).max(fallen)
        };
        self.resampler
            .get_or_insert_with(|| Resampler::new(rate))
            .push(&new, &mut self.samples);
        if self.rolling {
            let most = (self.longest * f64::from(RATE)) as usize;
            let old = self.samples.len().saturating_sub(most);
            self.samples.drain(..old);
        }
        true
    }

    /// Hands over what it has kept, as it was heard. What comes later follows without a gap.
    pub fn drain(&mut self) -> Vec<i16> {
        // `as` keeps to the range of an i16.
        self.samples
            .drain(..)
            .map(|v| (v * 32768.0).round() as i16)
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn is_full(&self) -> bool {
        !self.rolling && self.seconds >= self.longest
    }

    pub fn is_rolling(&self) -> bool {
        self.rolling
    }

    /// Whether there was any sound at all, however quiet.
    pub fn has_heard(&self) -> bool {
        self.heard
    }

    pub fn seconds(&self) -> f64 {
        self.seconds
    }

    /// How loud it is now, for a meter: 0 to 1.
    pub fn level(&self) -> f32 {
        self.level
    }

    pub fn finish(mut self) -> Vec<i16> {
        if let Some(resampler) = self.resampler {
            resampler.finish(&mut self.samples);
        }
        polished(&self.samples)
    }
}

/// In steps that are heard as equal, because voices hardly move a meter otherwise.
fn meter(sound: &[f32]) -> f32 {
    let (low, high) = range(sound);
    let peak = (high - low) / 2.0;
    // Of silence this is minus infinity.
    (1.0 + 20.0 * peak.log10() / METER).clamp(0.0, 1.0)
}

fn range(sound: &[f32]) -> (f32, f32) {
    let wider = |(low, high): (f32, f32), &v: &f32| (low.min(v), high.max(v));
    let range = sound.iter().fold((f32::INFINITY, f32::NEG_INFINITY), wider);
    if sound.is_empty() { (0.0, 0.0) } else { range }
}

/// Without offset, and louder if it is very quiet.
fn polished(sound: &[f32]) -> Vec<i16> {
    // Before the user allows the microphone there are only zeros, without the offset.
    let silent = sound.iter().take_while(|&&v| v == 0.0).count();
    let (silence, sound) = sound.split_at(silent);
    let sum: f64 = sound.iter().map(|&v| f64::from(v)).sum();
    let offset = (sum / sound.len().max(1) as f64) as f32;
    let (low, high) = range(sound);
    let peak = (high - offset).max(offset - low);
    // Some microphones give more than full scale.
    let gain = (GOOD_PEAK / peak).clamp(1.0, MOST_GAIN).min(FULL / peak);
    let mut out = vec![0; silence.len()];
    // `as` keeps to the range of an i16.
    out.extend(
        sound
            .iter()
            .map(|v| ((v - offset) * gain * 32768.0).round() as i16),
    );
    out
}

#[cfg(test)]
#[path = "tape_tests.rs"]
pub mod tests;
