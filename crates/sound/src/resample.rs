//! Brings a recording to `RATE`, piece by piece, without what the new rate cannot hold.

use std::f64::consts::PI;

use crate::RATE;

/// Zero crossings of the sinc on each side.
const CROSSINGS: usize = 32;
/// Entries of the table per zero crossing. In between it is interpolated.
const ENTRIES: usize = 256;
/// Part of the frequencies that both rates can hold where the filter is half way down. With this
/// window it is all the way down at 1, so nothing is folded back.
const CUTOFF: f64 = 0.91;

pub struct Resampler {
    rate: u32,
    /// The right half of a windowed sinc. Ends with zeros.
    table: Vec<f32>,
    /// Entries of the table per sample that comes in.
    scale: f64,
    /// Samples on each side that count.
    reach: u64,
    /// What came in and is still needed, and the number of its first sample.
    input: Vec<f32>,
    first: u64,
    /// Number of the next sample that goes out.
    next: u64,
}

impl Resampler {
    /// `rate` is that of what comes in, and not 0.
    pub fn new(rate: u32) -> Resampler {
        let length = CROSSINGS * ENTRIES;
        let mut table: Vec<f32> = (0..length)
            .map(|i| {
                let x = PI * i as f64 / ENTRIES as f64;
                let sinc = if i == 0 { 1.0 } else { x.sin() / x };
                // Blackman.
                let y = PI * i as f64 / length as f64;
                (sinc * (0.42 + 0.5 * y.cos() + 0.08 * (2.0 * y).cos())) as f32
            })
            .collect();
        table.extend([0.0; 2]);
        let cutoff = CUTOFF * (f64::from(RATE) / f64::from(rate)).min(1.0);
        Resampler {
            rate,
            table,
            scale: cutoff * ENTRIES as f64,
            reach: (CROSSINGS as f64 / cutoff).ceil() as u64,
            input: Vec::new(),
            first: 0,
            next: 0,
        }
    }

    /// Adds to `out` what can be told from the samples until now.
    pub fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        if self.rate == RATE {
            out.extend_from_slice(samples);
            return;
        }
        self.input.extend_from_slice(samples);
        self.run(self.reach, out);
        let needed = self.place().0.saturating_sub(self.reach);
        let done = ((needed - self.first) as usize).min(self.input.len());
        self.input.drain(..done);
        self.first += done as u64;
    }

    /// Adds the rest to `out`: nothing more comes in.
    pub fn finish(mut self, out: &mut Vec<f32>) {
        self.run(0, out);
    }

    /// Goes on as long as there are `ahead` samples after the place where it is.
    fn run(&mut self, ahead: u64, out: &mut Vec<f32>) {
        let end = self.first + self.input.len() as u64;
        loop {
            let (whole, part) = self.place();
            if whole + ahead >= end {
                break;
            }
            out.push(self.value(whole, part));
            self.next += 1;
        }
    }

    /// Where the next sample that goes out is in what comes in. In whole numbers, so that it is
    /// still exact after a long time.
    fn place(&self) -> (u64, f64) {
        let place = self.next * u64::from(self.rate);
        let rate = u64::from(RATE);
        (place / rate, (place % rate) as f64 / f64::from(RATE))
    }

    fn value(&self, whole: u64, part: f64) -> f32 {
        let from = whole.saturating_sub(self.reach).max(self.first);
        let input = &self.input[(from - self.first) as usize..];
        let mut distance = (from as f64 - whole as f64 - part) * self.scale;
        let (mut sum, mut weights) = (0.0, 0.0);
        for value in input.iter().take(2 * self.reach as usize + 1) {
            let entry = distance.abs();
            let index = entry as usize;
            if let Some(&[this, next]) = self.table.get(index..index + 2) {
                let weight = this + (next - this) * (entry - index as f64) as f32;
                sum += value * weight;
                weights += weight;
            }
            distance += self.scale;
        }
        // Not the sum of the whole table, so that the level is right at both ends too.
        sum / weights
    }
}

#[cfg(test)]
#[path = "resample_tests.rs"]
mod tests;
