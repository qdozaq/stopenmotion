use std::time::{Duration, Instant};

use cpal::{FromSample, I24, Sample, SizedSample, StreamInstant};

use super::{OutputClock, spread};
use crate::program::seconds_between;

#[test]
fn late_callbacks_do_not_move_the_clock() {
    let start = Instant::now();
    let mut clock = OutputClock::new(start);
    let delay = Duration::from_millis(15);
    for i in 0..500u64 {
        // Every 10 ms, and up to 40 ms late now and then.
        let regular = Duration::from_millis(10 * i);
        let late = Duration::from_millis(if i % 7 == 3 { 40 } else { 0 });
        let stamp = StreamInstant::new(5000, 0) + regular;
        let heard = clock.heard(start + regular + late, stamp, stamp + delay);
        let off = seconds_between(start + regular + delay, heard);
        assert!(off.abs() < 0.001, "{i}: {off}");
    }
}

#[test]
fn follows_when_the_clocks_part() {
    let start = Instant::now();
    let mut clock = OutputClock::new(start);
    let stamp = StreamInstant::new(5000, 0);
    clock.heard(start, stamp, stamp);
    // The sound card's clock started again, or stood still for a while.
    for (now, stamp) in [(10, 0), (20, 10), (3600, 11)] {
        let now = start + Duration::from_secs(now);
        let stamp = StreamInstant::new(stamp, 0);
        let off = seconds_between(now, clock.heard(now, stamp, stamp));
        assert!(off.abs() < 0.001, "{off}");
    }
}

#[test]
fn all_channels_and_formats_get_the_sound() {
    fn check<T: SizedSample + FromSample<f32> + PartialEq + std::fmt::Debug>(expected: [T; 4]) {
        for channels in [1, 2, 6] {
            let mut out = vec![T::EQUILIBRIUM; 4 * channels];
            spread(&[0.0, 0.5, -1.0, 1.0], &mut out, channels);
            for (frame, expected) in out.chunks(channels).zip(expected) {
                assert!(frame.iter().all(|&v| v == expected), "{out:?}");
            }
        }
    }
    check::<i16>([0, 16384, i16::MIN, i16::MAX]);
    check::<u8>([128, 192, 0, 255]);
    check::<f32>([0.0, 0.5, -1.0, 0.999_999_9]);
    let mut out = [I24::EQUILIBRIUM; 2];
    spread(&[1.0], &mut out, 2);
    assert!(out[0].inner() > 8_388_000 && out[0].inner() < 8_388_608);
}
