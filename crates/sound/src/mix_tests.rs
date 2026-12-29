use std::f64::consts::TAU;
use std::sync::Arc;

use crate::{Clip, RATE, render};

pub fn sine(frequency: f64, seconds: f64) -> Arc<[i16]> {
    (0..(seconds * f64::from(RATE)).round() as usize)
        .map(|i| ((i as f64 * frequency * TAU / f64::from(RATE)).sin() * 16000.0) as i16)
        .collect()
}

pub fn clip(samples: &Arc<[i16]>, start: f64, end: f64, from: f64) -> Clip {
    Clip {
        samples: samples.clone(),
        start,
        end,
        from,
        loop_end: None,
        loop_start: 0.0,
        speed: 1.0,
        volume: 1.0,
    }
}

fn rendered(clips: &[Clip], at: f64, rate: u32, seconds: f64) -> Vec<f32> {
    // Not zeros, to see that everything is overwritten.
    let mut out = vec![9.0; (seconds * f64::from(rate)).round() as usize];
    render(clips, at, rate, &mut out);
    out
}

pub fn biggest_step(sound: &[f32]) -> f32 {
    sound
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

pub fn assert_close(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len());
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        assert!((a - b).abs() < 2e-4, "sample {i}: {a} and {b}");
    }
}

/// Largest step of `sine` with this frequency, with room for fades and rounding.
pub fn slope(frequency: f64, rate: u32) -> f32 {
    (0.49 * TAU * frequency / f64::from(rate)) as f32 * 1.05 + 0.004
}

fn frequency(sound: &[f32], rate: u32) -> f64 {
    let ups: Vec<usize> = (1..sound.len())
        .filter(|&i| sound[i - 1] < 0.0 && sound[i] >= 0.0)
        .collect();
    (ups.len() - 1) as f64 * f64::from(rate) / (ups[ups.len() - 1] - ups[0]) as f64
}

#[test]
fn a_clip_is_heard_only_where_it_is() {
    let samples: Arc<[i16]> = vec![16384; 48000].into();
    let out = rendered(&[clip(&samples, 0.1, 0.2, 0.5)], 0.0, RATE, 0.3);
    assert!(out[..4800].iter().all(|&v| v == 0.0));
    assert!(out[4801..9600].iter().all(|&v| v > 0.0));
    assert!(out[9600..].iter().all(|&v| v == 0.0));
    assert!(out[4800 + 144..9600 - 144].iter().all(|&v| v == 0.5));
}

#[test]
fn the_recording_itself_is_the_limit() {
    let samples: Arc<[i16]> = vec![16384; 4800].into();
    let out = rendered(&[clip(&samples, 0.0, 1.0, -0.1)], 0.0, RATE, 0.4);
    assert!(out[..4800].iter().all(|&v| v == 0.0));
    assert!(out[5000..9400].iter().all(|&v| v == 0.5));
    assert!(out[9600..].iter().all(|&v| v == 0.0));
    assert!(biggest_step(&out) < 0.01);
}

#[test]
fn starts_before_zero() {
    let samples = sine(440.0, 1.0);
    let out = rendered(&[clip(&samples, -0.5, 0.5, 0.0)], 0.0, RATE, 0.1);
    let expected: Vec<f32> = samples[24000..28800]
        .iter()
        .map(|&s| f32::from(s) / 32768.0)
        .collect();
    assert_close(&out, &expected);
}

#[test]
fn cuts_do_not_click() {
    let samples = sine(300.0, 1.0);
    // In the middle of a wave, where it is loudest.
    let cut = 0.1 + 1.0 / 1200.0;
    let out = rendered(&[clip(&samples, 0.1, 0.4, cut)], 0.0, RATE, 0.5);
    assert!(
        biggest_step(&out) < slope(300.0, RATE),
        "{}",
        biggest_step(&out)
    );
}

#[test]
fn pieces_that_abut_equal_the_whole() {
    let samples = sine(440.0, 2.0);
    for (rate, speed) in [(48000, 1.0), (44100, 1.0), (48000, 1.3), (96000, 0.7)] {
        let whole = Clip {
            speed,
            ..clip(&samples, 0.05, 1.05, 0.2)
        };
        let mut pieces = Vec::new();
        let cuts = [0.05, 0.05 + 1.0 / 7.0, 0.3, 0.3017, 0.7123456, 1.05];
        for pair in cuts.windows(2) {
            let from = 0.2 + (pair[0] - 0.05) * speed;
            pieces.push(Clip {
                speed,
                ..clip(&samples, pair[0], pair[1], from)
            });
        }
        pieces.reverse();
        assert_close(
            &rendered(&pieces, 0.0, rate, 1.2),
            &rendered(&[whole], 0.0, rate, 1.2),
        );
    }
}

#[test]
fn a_cut_between_different_places_fades() {
    let samples: Arc<[i16]> = vec![16384; 48000].into();
    let out = rendered(
        &[clip(&samples, 0.0, 0.1, 0.0), clip(&samples, 0.1, 0.2, 0.5)],
        0.0,
        RATE,
        0.2,
    );
    assert!(out[4800] < 0.01);
    // The same samples in another recording are another recording.
    let copy: Arc<[i16]> = vec![16384; 48000].into();
    let out = rendered(
        &[clip(&samples, 0.0, 0.1, 0.0), clip(&copy, 0.1, 0.2, 0.1)],
        0.0,
        RATE,
        0.2,
    );
    assert!(out[4800] < 0.01);
}

#[test]
fn a_change_of_volume_at_a_cut_is_smooth_and_does_not_dip() {
    let samples: Arc<[i16]> = vec![16384; 48000].into();
    let quiet = Clip {
        volume: 0.5,
        ..clip(&samples, 0.1, 0.2, 0.1)
    };
    let out = rendered(&[clip(&samples, 0.0, 0.1, 0.0), quiet], 0.0, RATE, 0.15);
    assert!(out[200..].iter().all(|&v| (0.249..0.501).contains(&v)));
    assert!(biggest_step(&out) < 0.01);
    assert!((out[7000] - 0.25).abs() < 1e-4);
}

#[test]
fn one_piece_continues_only_one_other() {
    let samples: Arc<[i16]> = vec![8192; 48000].into();
    let pieces = [
        clip(&samples, 0.0, 0.1, 0.0),
        clip(&samples, 0.0, 0.1, 0.0),
        clip(&samples, 0.1, 0.2, 0.1),
    ];
    assert!(biggest_step(&rendered(&pieces, 0.0, RATE, 0.3)) < 0.01);
}

#[test]
fn speed_changes_the_frequency() {
    let samples = sine(440.0, 3.0);
    for rate in [22050, 44100, 48000, 96000] {
        for speed in [0.5, 1.0, 2.0] {
            let fast = Clip {
                speed,
                ..clip(&samples, 0.0, 1.0, 0.0)
            };
            let out = rendered(&[fast], 0.0, rate, 1.0);
            let heard = frequency(&out[500..out.len() - 500], rate);
            assert!(
                (heard - 440.0 * speed).abs() < 1.0,
                "{rate} {speed}: {heard}"
            );
            assert!(biggest_step(&out) < slope(440.0 * speed, rate));
        }
    }
}

#[test]
fn a_loop_goes_back_exactly() {
    // Every sample is different, so any slip shows.
    let samples: Arc<[i16]> = (0..20000).map(|i| (i % 30000) as i16).collect();
    let (start, end) = (1000usize, 5801usize);
    let looped = Clip {
        loop_start: start as f64 / 48000.0,
        loop_end: Some(end as f64 / 48000.0),
        ..clip(&samples, 0.0, 10.0, 0.0)
    };
    let out = rendered(&[looped], 0.0, RATE, 3.0);
    for (i, &value) in out.iter().enumerate().skip(200) {
        let source = if i < end {
            i
        } else {
            start + (i - end) % (end - start)
        };
        assert!(
            (value * 32768.0 - source as f32).abs() < 0.01,
            "{i}: {value}"
        );
    }
}

#[test]
fn loops_are_smooth_at_any_speed_and_rate() {
    let samples = sine(440.0, 1.0);
    // Whole waves, but not a whole number of samples.
    let looped = |speed| Clip {
        loop_start: 11.0 / 440.0,
        loop_end: Some(62.0 / 440.0),
        speed,
        ..clip(&samples, 0.0, 3.0, 0.0)
    };
    for rate in [44100, 48000] {
        for speed in [0.5, 1.0, 1.7] {
            let out = rendered(&[looped(speed)], 0.0, rate, 3.0);
            assert!(biggest_step(&out) < slope(440.0 * speed, rate));
            let heard = frequency(&out[500..out.len() - 500], rate);
            assert!((heard - 440.0 * speed).abs() < 0.5, "{heard}");
        }
    }
}

#[test]
fn a_cut_loop_equals_the_whole() {
    let samples = sine(330.0, 1.0);
    let whole = Clip {
        loop_start: 0.1,
        loop_end: Some(0.35),
        ..clip(&samples, 0.0, 2.0, 0.05)
    };
    // The second cut is exactly where the loop goes back; both ways to say where that is.
    for from in [0.1, 0.35] {
        let part = |start, end, from| Clip {
            start,
            end,
            from,
            ..whole.clone()
        };
        let pieces = [
            part(0.0, 0.2, 0.05),
            part(0.2, 0.8, 0.25),
            part(0.8, 2.0, from),
        ];
        assert_close(
            &rendered(&pieces, 0.0, RATE, 2.1),
            &rendered(std::slice::from_ref(&whole), 0.0, RATE, 2.1),
        );
    }
}

#[test]
fn rendering_in_parts_equals_rendering_at_once() {
    let samples = sine(440.0, 1.0);
    let clips = [
        clip(&samples, 0.013, 0.5, 0.0),
        clip(&samples, 0.2, 0.9, 0.31),
    ];
    let whole = rendered(&clips, 0.0, 44100, 1.0);
    let mut parts = vec![9.0; whole.len()];
    for (i, part) in parts.chunks_mut(97).enumerate() {
        render(&clips, (i * 97) as f64 / 44100.0, 44100, part);
    }
    assert_close(&parts, &whole);
}

#[test]
fn never_louder_than_one() {
    let samples = sine(440.0, 1.0);
    let clips = vec![clip(&samples, 0.0, 1.0, 0.0); 5];
    let out = rendered(&clips, 0.0, RATE, 1.0);
    assert!(out.iter().all(|v| (-1.0..=1.0).contains(v)));
    assert!(out.contains(&1.0));
}

#[test]
fn nonsense_is_silent() {
    let samples = sine(440.0, 1.0);
    let good = clip(&samples, 0.0, 1.0, 0.0);
    let nan = f64::NAN;
    let inf = f64::INFINITY;
    let bad = [
        Clip {
            samples: Vec::new().into(),
            ..good.clone()
        },
        Clip {
            start: nan,
            ..good.clone()
        },
        Clip {
            start: -inf,
            ..good.clone()
        },
        Clip {
            end: nan,
            ..good.clone()
        },
        Clip {
            end: -1.0,
            ..good.clone()
        },
        Clip {
            from: nan,
            ..good.clone()
        },
        Clip {
            from: inf,
            ..good.clone()
        },
        Clip {
            from: 5.0,
            ..good.clone()
        },
        Clip {
            speed: 0.0,
            ..good.clone()
        },
        Clip {
            speed: -1.0,
            ..good.clone()
        },
        Clip {
            speed: nan,
            ..good.clone()
        },
        Clip {
            speed: inf,
            ..good.clone()
        },
        Clip {
            volume: f32::NAN,
            ..good.clone()
        },
        Clip {
            volume: f32::INFINITY,
            ..good.clone()
        },
        Clip {
            volume: -1.0,
            ..good.clone()
        },
        Clip {
            loop_end: Some(0.0),
            ..good.clone()
        },
        Clip {
            loop_end: Some(0.5),
            loop_start: 0.5,
            ..good.clone()
        },
        Clip {
            loop_end: Some(0.5),
            loop_start: 0.6,
            ..good.clone()
        },
        Clip {
            loop_end: Some(nan),
            ..good.clone()
        },
        Clip {
            loop_end: Some(inf),
            ..good.clone()
        },
        Clip {
            loop_end: Some(0.5),
            loop_start: nan,
            ..good.clone()
        },
    ];
    for (i, bad) in bad.into_iter().enumerate() {
        let out = rendered(&[bad], 0.0, RATE, 0.1);
        assert!(out.iter().all(|&v| v == 0.0), "{i}");
    }
    for at in [nan, inf, -inf] {
        assert!(
            rendered(std::slice::from_ref(&good), at, RATE, 0.1)
                .iter()
                .all(|&v| v == 0.0)
        );
    }
    let mut out = [9.0; 10];
    render(std::slice::from_ref(&good), 0.0, 0, &mut out);
    assert_eq!(out, [0.0; 10]);
    render(&[good], 0.0, RATE, &mut []);
}

#[test]
fn extremes_end_and_stay_within_bounds() {
    let samples = sine(440.0, 1.0);
    let good = clip(&samples, 0.0, 1.0, 0.0);
    let looped = Clip {
        loop_end: Some(0.5),
        ..good.clone()
    };
    let extreme = [
        Clip {
            speed: 1e300,
            ..good.clone()
        },
        Clip {
            speed: 1e300,
            ..looped.clone()
        },
        Clip {
            speed: 1e9,
            ..looped.clone()
        },
        Clip {
            speed: 1e-300,
            ..looped.clone()
        },
        Clip {
            speed: f64::MIN_POSITIVE,
            ..good.clone()
        },
        Clip {
            from: 1e300,
            ..looped.clone()
        },
        Clip {
            from: -1e300,
            ..looped.clone()
        },
        Clip {
            start: -1e300,
            ..looped.clone()
        },
        Clip {
            end: f64::INFINITY,
            ..looped.clone()
        },
        Clip {
            loop_end: Some(1e300),
            ..looped.clone()
        },
        Clip {
            loop_end: Some(1.0 / 48000.0),
            speed: 1000.0,
            ..looped.clone()
        },
        Clip {
            loop_start: -1e300,
            ..looped
        },
        Clip {
            volume: f32::MAX,
            ..good
        },
    ];
    for clip in extreme {
        for at in [0.0, -1e300, 1e300] {
            let out = rendered(std::slice::from_ref(&clip), at, RATE, 0.1);
            assert!(out.iter().all(|v| (-1.0..=1.0).contains(v)));
        }
    }
}

#[test]
fn twenty_clips_are_quick() {
    let samples = sine(440.0, 10.0);
    let clips = vec![
        Clip {
            speed: 1.1,
            loop_end: Some(0.5),
            ..clip(&samples, 0.0, 9.0, 0.0)
        };
        20
    ];
    let start = std::time::Instant::now();
    rendered(&clips, 0.0, RATE, 5.0);
    let part = start.elapsed().as_secs_f64() / 5.0;
    println!("{:.1}% of real time", part * 100.0);
    assert!(part < 0.5, "{part}");
}
