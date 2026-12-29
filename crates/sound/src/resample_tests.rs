use std::f64::consts::TAU;

use super::Resampler;
use crate::RATE;

const RATES: [u32; 13] = [
    8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000, 176_400, 192_000,
];

fn sine(frequency: f64, rate: u32, count: usize) -> Vec<f32> {
    (0..count)
        .map(|i| (0.5 * (i as f64 * frequency * TAU / f64::from(rate)).sin()) as f32)
        .collect()
}

/// In pieces as they come from a microphone.
fn resampled(input: &[f32], rate: u32, piece: usize) -> Vec<f32> {
    let mut resampler = Resampler::new(rate);
    let mut out = Vec::new();
    for piece in input.chunks(piece) {
        resampler.push(piece, &mut out);
    }
    resampler.finish(&mut out);
    out
}

fn loudness(sound: &[f32]) -> f64 {
    let sum: f64 = sound.iter().map(|&v| f64::from(v).powi(2)).sum();
    (sum / sound.len() as f64).sqrt()
}

#[test]
fn ten_seconds_stay_ten_seconds() {
    for rate in RATES.into_iter().chain([44101, 191_999]) {
        let out = resampled(&vec![0.25; 10 * rate as usize], rate, 512);
        assert_eq!(out.len(), 10 * RATE as usize, "{rate}");
        // Also at both ends.
        assert!(out.iter().all(|v| (v - 0.25).abs() < 1e-5), "{rate}");
    }
}

#[test]
fn a_tone_stays_the_same_and_in_its_place() {
    for rate in RATES {
        for frequency in [100.0, 1000.0, 0.4 * f64::from(rate.min(RATE))] {
            let out = resampled(&sine(frequency, rate, rate as usize), rate, 441);
            let expected = sine(frequency, RATE, RATE as usize);
            // At the ends nobody knows how it goes on.
            let inner = 400..RATE as usize - 400;
            for (i, (a, b)) in out[inner.clone()].iter().zip(&expected[inner]).enumerate() {
                assert!((a - b).abs() < 1e-3, "{frequency} at {rate}, {i}: {a}, {b}");
            }
        }
    }
}

#[test]
fn what_is_too_high_is_gone() {
    // Would be heard as 6, 18 and 4 kHz.
    for (frequency, rate) in [(54000.0, 192_000), (30000.0, 96000), (44000.0, 192_000)] {
        let out = resampled(&sine(frequency, rate, rate as usize), rate, 512);
        let left = loudness(&out[400..out.len() - 400]);
        assert!(left < 0.35 * 3e-4, "{frequency} at {rate}: {left}");
    }
}

#[test]
fn low_rates_get_no_mirror_images() {
    // 3 kHz at 8 kHz has one at 5 kHz.
    let out = resampled(&sine(3000.0, 8000, 8000), 8000, 100);
    let expected = sine(3000.0, RATE, RATE as usize);
    let rest: Vec<f32> = out.iter().zip(&expected).map(|(a, b)| a - b).collect();
    let rest = loudness(&rest[400..RATE as usize - 400]);
    assert!(rest < 0.35 * 1e-3, "{rest}");
}

#[test]
fn the_size_of_the_pieces_does_not_matter() {
    for rate in [8000, 44100, 192_000] {
        let input = sine(440.0, rate, rate as usize / 10);
        let whole = resampled(&input, rate, usize::MAX);
        for piece in [1, 7, 480, 4096] {
            assert_eq!(resampled(&input, rate, piece), whole, "{piece} at {rate}");
        }
    }
}

#[test]
fn very_short_recordings() {
    for rate in RATES {
        for count in 0..5 {
            let out = resampled(&vec![0.5; count], rate, 1);
            let expected = (count as f64 * 48000.0 / f64::from(rate)).ceil() as usize;
            assert_eq!(out.len(), expected, "{count} at {rate}");
            assert!(out.iter().all(|v| (v - 0.5).abs() < 1e-5), "{out:?}");
        }
    }
}

#[test]
fn does_not_pile_up_what_it_does_not_need() {
    let mut resampler = Resampler::new(192_000);
    let mut out = Vec::new();
    for _ in 0..1000 {
        resampler.push(&[0.1; 512], &mut out);
        assert!(resampler.input.len() < 1000);
        out.clear();
    }
}
