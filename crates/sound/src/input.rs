//! The microphone.

use std::sync::Arc;
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, ErrorKind, FromSample, I24, InputCallbackInfo, SampleFormat, SizedSample, Stream,
    StreamConfig, SupportedStreamConfig, U24,
};

use crate::RATE;
use crate::tape::{Ear, Pipe};

/// What `recorder` needs from the sound system. Replaced in tests.
pub trait Inputs {
    /// Listens until dropped.
    type Stream;
    /// Opens the microphone that the user has chosen in the system. The error is for the user.
    /// `lost` is called with another one when it stops working.
    fn open(
        &self,
        pipe: &Arc<Pipe>,
        lost: impl FnMut(String) + Send + 'static,
    ) -> Result<Self::Stream, String>;
}

pub struct Microphones;

pub const NO_INPUT: &str = "No microphone was found. Connect one and record again.";
pub const UNPLUGGED: &str = "The microphone was disconnected. Connect it and record again.";
/// Where permission is missing, some systems say so, and others give silence.
#[cfg(target_os = "macos")]
pub const NOT_ALLOWED: &str = "Nothing is heard from the microphone. The app may not be allowed \
    to use it: allow it in System Settings, Privacy & Security, Microphone, and record again. \
    Or the microphone is switched off.";
#[cfg(target_os = "windows")]
pub const NOT_ALLOWED: &str = "Nothing is heard from the microphone. The app may not be allowed \
    to use it: allow it in Settings, Privacy & security, Microphone, and record again. \
    Or the microphone is switched off.";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const NOT_ALLOWED: &str = "Nothing is heard from the microphone. It may be switched off, or \
    the app may not be allowed to use it: look in the system's settings and record again.";

impl Inputs for Microphones {
    type Stream = Stream;

    fn open(
        &self,
        pipe: &Arc<Pipe>,
        lost: impl FnMut(String) + Send + 'static,
    ) -> Result<Stream, String> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or(NO_INPUT)?;
        let supported = choose_config(&device).map_err(|e| {
            // Without a microphone cpal gives a device that does not exist on macOS.
            if device.id().is_err() {
                NO_INPUT.into()
            } else {
                in_plain_words(&e, NO_INPUT)
            }
        })?;
        let config = supported.config();
        let pipe = pipe.clone();
        let stream = match supported.sample_format() {
            SampleFormat::I8 => build::<i8>(&device, config, pipe, lost),
            SampleFormat::I16 => build::<i16>(&device, config, pipe, lost),
            SampleFormat::I24 => build::<I24>(&device, config, pipe, lost),
            SampleFormat::I32 => build::<i32>(&device, config, pipe, lost),
            SampleFormat::I64 => build::<i64>(&device, config, pipe, lost),
            SampleFormat::U8 => build::<u8>(&device, config, pipe, lost),
            SampleFormat::U16 => build::<u16>(&device, config, pipe, lost),
            SampleFormat::U24 => build::<U24>(&device, config, pipe, lost),
            SampleFormat::U32 => build::<u32>(&device, config, pipe, lost),
            SampleFormat::U64 => build::<u64>(&device, config, pipe, lost),
            SampleFormat::F32 => build::<f32>(&device, config, pipe, lost),
            SampleFormat::F64 => build::<f64>(&device, config, pipe, lost),
            _ => Err(ErrorKind::UnsupportedConfig.into()),
        }
        .map_err(|e| in_plain_words(&e, NO_INPUT))?;
        stream.play().map_err(|e| in_plain_words(&e, NO_INPUT))?;
        Ok(stream)
    }
}

/// `gone`: what to say when there is no such device.
pub fn in_plain_words(error: &cpal::Error, gone: &str) -> String {
    match error.kind() {
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => gone.into(),
        ErrorKind::DeviceBusy => {
            "Another program is using the microphone. Close it and record again.".into()
        }
        ErrorKind::PermissionDenied => NOT_ALLOWED.into(),
        ErrorKind::StreamInvalidated => {
            "The settings of the microphone have changed. Record again.".into()
        }
        _ => format!(
            "The microphone does not work. Choose another one in the system's sound settings and \
             record again. ({error})"
        ),
    }
}

/// What the device is set to, or else something that it can do and `open` can too.
fn choose_config(device: &Device) -> Result<SupportedStreamConfig, cpal::Error> {
    let default = device.default_input_config();
    if let Ok(config) = &default
        && !config.sample_format().is_dsd()
        && config.channels() > 0
        && config.sample_rate() > 0
    {
        return default;
    }
    let mut possible: Vec<_> = device
        .supported_input_configs()?
        .filter(|c| !c.sample_format().is_dsd() && c.channels() > 0 && c.max_sample_rate() > 0)
        .collect();
    possible.sort_by(|a, b| a.cmp_default_heuristics(b));
    let best = possible.pop().ok_or(ErrorKind::UnsupportedConfig)?;
    Ok(best
        .try_with_sample_rate(RATE)
        .unwrap_or_else(|| best.with_max_sample_rate()))
}

fn build<T: SizedSample>(
    device: &Device,
    config: StreamConfig,
    pipe: Arc<Pipe>,
    mut lost: impl FnMut(String) + Send + 'static,
) -> Result<Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let mut ear = Ear::new(pipe, config.sample_rate, usize::from(config.channels));
    device.build_input_stream(
        config,
        move |data: &[T], info: &InputCallbackInfo| {
            let now = Instant::now();
            // Only the time between the two is right everywhere: see `OutputClock`.
            let stamp = info.timestamp();
            ear.hear(data, now, stamp.callback.duration_since(stamp.capture));
        },
        // May be called in the audio callback, so nothing slow for what is not serious.
        move |error| match error.kind() {
            ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {}
            _ => lost(in_plain_words(&error, UNPLUGGED)),
        },
        None,
    )
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
