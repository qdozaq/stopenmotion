use std::f64::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use cpal::{FromSample, I24, SizedSample, U24};

use super::{Ear, FULL, MAX_DELAY, Pipe, ROOM, Tape, meter, polished};
use crate::RATE;
use crate::program::seconds_between;

pub fn sine(volume: f32, frequency: f64, rate: u32, seconds: f64) -> Vec<f32> {
    (0..(seconds * f64::from(rate)).round() as usize)
        .map(|i| volume * (i as f64 * frequency * TAU / f64::from(rate)).sin() as f32)
        .collect()
}

pub fn peak(sound: &[i16]) -> f32 {
    let peak = sound.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
    f32::from(peak) / 32768.0
}

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Records `sound`, given on all channels in the format `T`.
fn recorded<T: SizedSample + FromSample<f32>>(sound: &[f32], rate: u32, channels: usize) -> Vec<i16>
where
    f32: FromSample<T>,
{
    let pipe = Arc::new(Pipe::new());
    let mut ear = Ear::new(pipe.clone(), rate, channels);
    let mut tape = Tape::new(600.0);
    for part in sound.chunks(512) {
        let data: Vec<T> = part
            .iter()
            .flat_map(|&v| std::iter::repeat_n(T::from_sample(v), channels))
            .collect();
        ear.hear(&data, Instant::now(), ms(10));
        assert!(tape.take_from(&pipe));
    }
    assert!(!tape.take_from(&pipe));
    tape.finish()
}

#[test]
fn all_formats_are_understood() {
    fn check<T: SizedSample + FromSample<f32>>(tolerance: i32)
    where
        f32: FromSample<T>,
    {
        let sound = sine(0.8, 1000.0, RATE, 0.1);
        for channels in 1..=8 {
            let out = recorded::<T>(&sound, RATE, channels);
            assert_eq!(out.len(), sound.len());
            for (out, sound) in out.iter().zip(&sound) {
                let off = i32::from(*out) - (sound * 32768.0).round() as i32;
                assert!(off.abs() <= tolerance, "{:?}: {off}", T::FORMAT);
            }
        }
    }
    check::<i8>(400);
    check::<u8>(400);
    check::<i16>(2);
    check::<u16>(2);
    check::<I24>(1);
    check::<U24>(1);
    check::<i32>(1);
    check::<u32>(1);
    check::<i64>(1);
    check::<u64>(1);
    check::<f32>(1);
    check::<f64>(1);
}

#[test]
fn silence_is_zero_in_all_formats() {
    fn check<T: SizedSample>()
    where
        f32: FromSample<T>,
    {
        let pipe = Arc::new(Pipe::new());
        let mut tape = Tape::new(600.0);
        Ear::new(pipe.clone(), RATE, 2).hear(&[T::EQUILIBRIUM; 200], Instant::now(), ms(1));
        assert!(tape.take_from(&pipe));
        assert!(!tape.has_heard() && !tape.is_empty(), "{:?}", T::FORMAT);
        assert_eq!(tape.level(), 0.0);
        assert_eq!(tape.finish(), [0; 100]);
    }
    check::<i8>();
    check::<u8>();
    check::<i16>();
    check::<u16>();
    check::<I24>();
    check::<U24>();
    check::<i32>();
    check::<u32>();
    check::<i64>();
    check::<u64>();
    check::<f32>();
    check::<f64>();
}

#[test]
fn the_length_is_right_at_every_rate() {
    for rate in [8000, 11025, 16000, 22050, 44100, 48000, 96000, 192_000] {
        for channels in [1, 2, 8] {
            let sound = sine(0.8, 200.0, rate, 10.0);
            let out = recorded::<i16>(&sound, rate, channels);
            assert!(out.len().abs_diff(480_000) <= 48, "{}", out.len());
            // A little off at the ends, where nobody knows how it goes on.
            let peak = peak(&out[400..out.len() - 400]);
            assert!((peak - 0.8).abs() < 0.001, "{rate}: {peak}");
        }
    }
}

#[test]
fn channels_are_mixed() {
    let pipe = Arc::new(Pipe::new());
    let mut ear = Ear::new(pipe.clone(), RATE, 4);
    // The last frame is not complete.
    ear.hear(
        &[1.0f32, 0.0, 0.5, 0.5, -1.0, 0.0, 0.0, 0.0, 1.0],
        Instant::now(),
        ms(1),
    );
    let mut out = Vec::new();
    pipe.take(&mut out);
    assert_eq!(out, [0.5, -0.25]);
}

#[test]
fn nonsense_does_no_harm() {
    let pipe = Arc::new(Pipe::new());
    let mut ear = Ear::new(pipe.clone(), RATE, 1);
    ear.hear::<f32>(&[], Instant::now(), ms(1));
    assert_eq!(pipe.since(), None);
    let broken = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, 0.5];
    ear.hear(&broken, Instant::now(), Duration::MAX);
    assert!(pipe.since().is_some());
    let mut out = Vec::new();
    pipe.take(&mut out);
    assert_eq!(out, [0.0, 0.0, 0.0, 4.0, 0.5]);
}

/// Lets an ear hear buffers of 10 ms that are so late, in ms, and tells how far off `since` is.
fn off(delay: Duration, late: impl Fn(u64) -> u64) -> f64 {
    let pipe = Arc::new(Pipe::new());
    let mut ear = Ear::new(pipe.clone(), RATE, 1);
    let first = Instant::now() + ms(500);
    assert_eq!(pipe.since(), None);
    for i in 0..300 {
        let now = first + ms(10 * i) + delay + ms(late(i));
        ear.hear(&[0.1f32; 480], now, delay);
    }
    seconds_between(first, pipe.since().unwrap())
}

#[test]
fn knows_when_the_first_sample_was_heard() {
    for delay in [10, 25, 300] {
        assert!(off(ms(delay), |_| 0).abs() < 1e-5);
        // Callbacks that are late, the first ones above all.
        let late = |i| if i < 20 { 40 - 2 * i } else { i % 7 };
        assert!(off(ms(delay), late).abs() < 1e-5);
        assert!((off(ms(delay), |i| 3 + i % 7) - 0.003).abs() < 1e-5);
    }
}

#[test]
fn does_not_believe_impossible_delays() {
    let pipe = Arc::new(Pipe::new());
    let now = Instant::now() + ms(1000);
    // A buffer of 10 ms cannot be younger than that, and an hour is too much.
    for delay in [Duration::ZERO, MAX_DELAY * 720] {
        Ear::new(pipe.clone(), RATE, 1).hear(&[0.1f32; 480], now, delay);
        let since = seconds_between(now, pipe.since().unwrap());
        assert!((since + 0.01).abs() < 1e-5, "{since}");
    }
}

#[test]
fn since_may_be_before_the_start() {
    let pipe = Arc::new(Pipe::new());
    let now = pipe.start;
    Ear::new(pipe.clone(), RATE, 1).hear(&[0.1f32; 480], now, ms(30));
    let since = seconds_between(now, pipe.since().unwrap());
    assert!((since + 0.03).abs() < 1e-5, "{since}");
}

#[test]
fn silence_takes_the_place_of_what_did_not_fit() {
    let pipe = Arc::new(Pipe::new());
    let mut ear = Ear::new(pipe.clone(), RATE, 1);
    let now = Instant::now();
    ear.hear(&vec![0.1f32; ROOM - 10], now, ms(1));
    ear.hear(&[0.2f32; 30], now, ms(1));
    ear.hear(&[0.3f32; 30], now, ms(1));
    let mut out = Vec::new();
    pipe.take(&mut out);
    ear.hear(&[0.4f32; 30], now, ms(1));
    pipe.take(&mut out);
    assert_eq!(out.len(), ROOM + 80);
    let end = &out[ROOM - 10..];
    assert_eq!(end[..10], [0.2; 10]);
    assert_eq!(end[10..60], [0.0; 50]);
    assert_eq!(end[60..], [0.4; 30]);
}

#[test]
fn the_pipe_goes_around_and_its_counters_too() {
    let pipe = Arc::new(Pipe::new());
    let almost = usize::MAX - 1000;
    pipe.written.store(almost, Ordering::Relaxed);
    pipe.read.store(almost, Ordering::Relaxed);
    let mut ear = Ear::new(pipe.clone(), RATE, 1);
    let mut out = Vec::new();
    let sound: Vec<f32> = (0..4000).map(|i| i as f32 / 4000.0).collect();
    for part in sound.chunks(300) {
        ear.hear(part, Instant::now(), ms(1));
        pipe.take(&mut out);
    }
    assert_eq!(out, sound);
}

#[test]
fn nothing_is_lost_between_two_threads() {
    let pipe = Arc::new(Pipe::new());
    let mut ear = Ear::new(pipe.clone(), RATE, 1);
    let count = 2_000_000;
    let speaker = std::thread::spawn(move || {
        for start in (0..count).step_by(500) {
            // Not more than the pipe can hold.
            while ear.pipe.written.load(Ordering::Relaxed) - ear.pipe.read.load(Ordering::Relaxed)
                > ROOM / 2
            {
                std::thread::yield_now();
            }
            let part: Vec<f32> = (start..start + 500)
                .map(|i| i as f32 / count as f32)
                .collect();
            ear.hear(&part, Instant::now(), ms(1));
        }
    });
    let mut out = Vec::new();
    while !speaker.is_finished() {
        pipe.take(&mut out);
    }
    speaker.join().unwrap();
    pipe.take(&mut out);
    assert_eq!(out.len(), count);
    assert!((0..count).all(|i| out[i] == i as f32 / count as f32));
}

#[test]
fn ends_after_the_longest_time() {
    let pipe = Arc::new(Pipe::new());
    let mut ear = Ear::new(pipe.clone(), RATE, 1);
    let mut tape = Tape::new(600.0);
    let second = sine(0.8, 100.0, RATE, 1.0);
    for i in 0..602 {
        assert_eq!(tape.is_full(), i >= 600);
        ear.hear(&second, Instant::now(), ms(1));
        assert!(tape.take_from(&pipe));
    }
    assert_eq!((tape.seconds(), tape.level()), (600.0, 0.0));
    let called = Instant::now();
    assert_eq!(tape.finish().len(), 600 * RATE as usize);
    println!("finish() took {:?}", called.elapsed());
}

#[test]
fn quiet_recordings_are_made_louder() {
    for (volume, expected) in [
        (0.01, 0.04),
        (0.1, 0.4),
        (0.177, 0.708),
        (0.3, 0.708),
        (0.7, 0.708),
        (0.75, 0.75),
        (0.99, 0.99),
        // More than full scale: quieter, not clipped.
        (1.0, FULL),
        (1.5, FULL),
        (3.0, FULL),
    ] {
        let sound = sine(volume, 1000.0, RATE, 0.5);
        let out = polished(&sound);
        assert!((peak(&out) - expected).abs() < 1e-3, "{volume}");
        for (out, sound) in out.iter().zip(&sound) {
            let expected = sound / volume * expected * 32768.0;
            assert!((f32::from(*out) - expected).abs() < 2.0, "{volume}");
        }
    }
}

#[test]
fn the_offset_is_removed() {
    for (offset, volume) in [(0.2, 0.1), (-0.5, 0.1), (0.2, 0.75)] {
        let sound = sine(volume, 1000.0, RATE, 0.5);
        let moved: Vec<f32> = sound.iter().map(|v| v + offset).collect();
        for (a, b) in polished(&moved).iter().zip(polished(&sound)) {
            assert!(a.abs_diff(b) <= 1, "{a} and {b}");
        }
    }
    // Nothing but an offset.
    assert_eq!(polished(&[0.25; 1000]), [0; 1000]);
}

#[test]
fn silence_before_the_permission_stays_silent() {
    let mut sound = vec![0.0; 1000];
    sound.extend(sine(0.1, 1000.0, RATE, 0.5).iter().map(|v| v + 0.2));
    let out = polished(&sound);
    assert_eq!(out.len(), sound.len());
    assert_eq!(out[..1000], [0; 1000]);
    assert!((peak(&out) - 0.4).abs() < 0.001);
    assert!(polished(&[]).is_empty());
}

#[test]
fn the_meter_moves_with_the_voice() {
    assert_eq!(meter(&[]), 0.0);
    assert_eq!(meter(&[0.0; 10]), 0.0);
    // An offset is no sound.
    assert_eq!(meter(&[0.3; 10]), 0.0);
    assert_eq!(meter(&[-1.0, 1.0]), 1.0);
    assert_eq!(meter(&[-3.0, 3.0]), 1.0);
    assert!((meter(&[-0.1, 0.1]) - 2.0 / 3.0).abs() < 1e-6);

    let pipe = Arc::new(Pipe::new());
    let mut ear = Ear::new(pipe.clone(), RATE, 1);
    let mut tape = Tape::new(600.0);
    let mut hear = |sound: &[f32]| {
        ear.hear(sound, Instant::now(), ms(1));
        tape.take_from(&pipe);
        tape.level()
    };
    assert_eq!(hear(&[-1.0, 1.0]), 1.0);
    // Falls slowly.
    assert!((hear(&[0.0; 4800]) - 0.85).abs() < 1e-3);
    assert_eq!(hear(&[0.0; 48000]), 0.0);
}
