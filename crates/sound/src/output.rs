//! The sound card.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, ErrorKind, FromSample, I24, OutputCallbackInfo, SampleFormat, SizedSample, Stream,
    StreamConfig, StreamInstant, SupportedStreamConfig, U24,
};

use crate::RATE;
use crate::engine::{BLOCK, Engine, Feed};
use crate::program::seconds_between;

/// Longest delay between callback and sound that is believed.
const MAX_DELAY: Duration = Duration::from_secs(5);

/// What `keeper` needs from the sound system. Replaced in tests.
pub trait Outputs {
    /// Plays until dropped.
    type Stream;
    /// Which output the user has chosen in the system. None if there is none.
    fn chosen(&self) -> Option<String>;
    /// Opens that output. The error is for the user. `lost` is called when it stops working or
    /// another one is chosen.
    fn open(
        &self,
        feed: &Arc<Feed>,
        lost: impl FnMut() + Send + 'static,
    ) -> Result<Self::Stream, String>;
}

pub struct SoundCards;

pub const NO_OUTPUT: &str =
    "No sound output was found. Connect speakers or headphones to hear the sound.";

impl Outputs for SoundCards {
    type Stream = Stream;

    fn chosen(&self) -> Option<String> {
        let device = cpal::default_host().default_output_device()?;
        Some(device.id().map(|id| id.to_string()).unwrap_or_default())
    }

    fn open(
        &self,
        feed: &Arc<Feed>,
        lost: impl FnMut() + Send + 'static,
    ) -> Result<Stream, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(NO_OUTPUT)?;
        let supported = choose_config(&device).map_err(|e| in_plain_words(&e))?;
        let config = supported.config();
        let feed = feed.clone();
        let stream = match supported.sample_format() {
            SampleFormat::I8 => build::<i8>(&device, config, feed, lost),
            SampleFormat::I16 => build::<i16>(&device, config, feed, lost),
            SampleFormat::I24 => build::<I24>(&device, config, feed, lost),
            SampleFormat::I32 => build::<i32>(&device, config, feed, lost),
            SampleFormat::I64 => build::<i64>(&device, config, feed, lost),
            SampleFormat::U8 => build::<u8>(&device, config, feed, lost),
            SampleFormat::U16 => build::<u16>(&device, config, feed, lost),
            SampleFormat::U24 => build::<U24>(&device, config, feed, lost),
            SampleFormat::U32 => build::<u32>(&device, config, feed, lost),
            SampleFormat::U64 => build::<u64>(&device, config, feed, lost),
            SampleFormat::F32 => build::<f32>(&device, config, feed, lost),
            SampleFormat::F64 => build::<f64>(&device, config, feed, lost),
            _ => Err(ErrorKind::UnsupportedConfig.into()),
        }
        .map_err(|e| in_plain_words(&e))?;
        stream.play().map_err(|e| in_plain_words(&e))?;
        Ok(stream)
    }
}

fn in_plain_words(error: &cpal::Error) -> String {
    match error.kind() {
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => NO_OUTPUT.into(),
        ErrorKind::DeviceBusy => "Another program is using the sound output.".into(),
        ErrorKind::PermissionDenied => "This computer does not let the app play sound.".into(),
        _ => format!("The sound output does not work: {error}"),
    }
}

/// What the device is set to, or else something that it can do and `open` can too.
fn choose_config(device: &Device) -> Result<SupportedStreamConfig, cpal::Error> {
    let default = device.default_output_config();
    if let Ok(config) = &default
        && !config.sample_format().is_dsd()
        && config.channels() > 0
        && config.sample_rate() > 0
    {
        return default;
    }
    let mut possible: Vec<_> = device
        .supported_output_configs()?
        .filter(|c| !c.sample_format().is_dsd() && c.channels() > 0 && c.max_sample_rate() > 0)
        .collect();
    possible.sort_by(|a, b| a.cmp_default_heuristics(b));
    let best = possible.pop().ok_or(ErrorKind::UnsupportedConfig)?;
    Ok(best
        .try_with_sample_rate(RATE)
        .unwrap_or_else(|| best.with_max_sample_rate()))
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: StreamConfig,
    feed: Arc<Feed>,
    mut lost: impl FnMut() + Send + 'static,
) -> Result<Stream, cpal::Error> {
    let channels = usize::from(config.channels);
    let mut engine = Engine::new(config.sample_rate);
    let mut clock = OutputClock::new(Instant::now());
    device.build_output_stream(
        config,
        move |data: &mut [T], info: &OutputCallbackInfo| {
            let now = Instant::now();
            let stamp = info.timestamp();
            let heard = clock.heard(now, stamp.callback, stamp.playback);
            engine.begin(&feed, heard);
            #[cfg(test)]
            feed.note(&engine, now, heard, &stamp, data.len() / channels);
            let mut mono = [0.0; BLOCK];
            for part in data.chunks_mut(BLOCK * channels) {
                let mono = &mut mono[..part.len() / channels];
                engine.fill(mono);
                spread(mono, part, channels);
            }
            feed.beats.fetch_add(1, Ordering::Relaxed);
        },
        // May be called in the audio callback, so nothing slow for what is not serious.
        move |error| match error.kind() {
            ErrorKind::Xrun | ErrorKind::RealtimeDenied => {}
            _ => lost(),
        },
        None,
    )
}

/// The same sound on all channels.
fn spread<T: SizedSample + FromSample<f32>>(mono: &[f32], out: &mut [T], channels: usize) {
    for (value, frame) in mono.iter().zip(out.chunks_mut(channels)) {
        // 1.0 itself is just outside the range of the whole number formats.
        frame.fill(T::from_sample(value.min(0.999_999_9)));
    }
}

/// Finds out when a buffer is heard on the clock that the pictures follow.
///
/// The callback may run late, but the sound card's time stamps are regular. So how far the two
/// clocks are apart is best known from the callback that was the least late.
///
/// On macOS the stamp called `callback` is really when the buffer reaches the sound card, a buffer
/// later than the callback runs, and `playback` counts that buffer again. Taking the time between
/// the two from the instant when the callback runs is right there and elsewhere.
struct OutputClock {
    start: Instant,
    /// Seconds from `start` minus seconds of the sound card.
    apart: Option<f64>,
}

impl OutputClock {
    fn new(start: Instant) -> OutputClock {
        OutputClock { start, apart: None }
    }

    fn heard(&mut self, now: Instant, callback: StreamInstant, playback: StreamInstant) -> Instant {
        let stamp = callback.as_nanos() as f64 * 1e-9;
        let measured = seconds_between(self.start, now) - stamp;
        let apart = match self.apart {
            // So much later is not a late callback but another clock.
            Some(apart) if measured - apart < 0.5 => {
                // Lets go slowly, because no two clocks run at quite the same speed.
                measured.min(apart + 1e-6)
            }
            _ => measured,
        };
        self.apart = Some(apart);
        let delay = playback.duration_since(callback).min(MAX_DELAY);
        let heard = Duration::try_from_secs_f64(apart + stamp).unwrap_or_default() + delay;
        self.start + heard
    }
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
