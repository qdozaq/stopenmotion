//! Adds up clips that were checked and joined beforehand, so that adding them up is quick and
//! does not allocate.

use std::sync::Arc;

use crate::{Clip, RATE};

/// Seconds that a sound takes to come up or die down where it is cut, so that it does not click.
pub const FADE: f64 = 0.003;
/// Edges closer together than this (half a sample) are the same.
const SAME_TIME: f64 = 0.5 / RATE as f64;
const SAME_SAMPLE: f64 = 0.5;
/// In samples of the output. Hides rounding errors in times.
pub const ROUNDING: f64 = 1e-6;
const BLOCK: usize = 256;

pub struct Mix {
    pieces: Vec<Piece>,
}

/// A clip that makes sound. Positions in the recording are in samples.
struct Piece {
    samples: Arc<[i16]>,
    /// The recording is at `first` when the timeline is at `start`.
    start: f64,
    first: f64,
    samples_per_second: f64,
    /// Goes from the second position back to the first.
    looping: Option<(f64, f64)>,
    volume: f32,
    /// The part of the timeline where it is heard: also within the span and the recording.
    enters: f64,
    leaves: f64,
    /// Volume to come up from: 0, or that of the piece that this one continues.
    enters_at_volume: f32,
    /// False if another piece continues this one.
    fades_out: bool,
}

impl Mix {
    /// Only what is within `span` is heard. `looped`: the start of the span follows its end.
    pub fn new(clips: &[Clip], span: (f64, f64), looped: bool) -> Mix {
        let mut pieces: Vec<Piece> = clips.iter().filter_map(|c| Piece::new(c, span)).collect();
        join(&mut pieces, looped.then_some(span));
        Mix { pieces }
    }

    /// When the last sound is over. None if there is none at all.
    pub fn end(&self) -> Option<f64> {
        self.pieces.iter().map(|p| p.leaves).reduce(f64::max)
    }

    pub fn render(&self, at: f64, rate: u32, out: &mut [f32]) {
        out.fill(0.0);
        if rate == 0 || !at.is_finite() {
            return;
        }
        for piece in &self.pieces {
            piece.add(at, f64::from(rate), out);
        }
        for value in out {
            *value = if value.is_nan() {
                0.0
            } else {
                value.clamp(-1.0, 1.0)
            };
        }
    }
}

/// A cut in a recording must not be heard: a piece does not fade where another one goes on with
/// the same recording at the same position. If their volumes differ, the second one starts at
/// the volume of the first. Each start continues at most one end, else the level would jump.
fn join(pieces: &mut [Piece], looped: Option<(f64, f64)>) {
    let mut taken = vec![false; pieces.len()];
    for a in 0..pieces.len() {
        for b in 0..pieces.len() {
            let (end, start) = (pieces[a].leaves, pieces[b].enters);
            let follows = a != b && (end - start).abs() < SAME_TIME;
            let wraps = looped.is_some_and(|(first, last)| {
                (end - last).abs() < SAME_TIME && (start - first).abs() < SAME_TIME
            });
            if taken[b] || !(follows || wraps) || !pieces[a].goes_on_in(&pieces[b]) {
                continue;
            }
            taken[b] = true;
            pieces[a].fades_out = false;
            pieces[b].enters_at_volume = pieces[a].volume;
            // Exactly the same time, so that no sample is lost or doubled.
            if follows {
                pieces[b].enters = end;
            } else if let Some((first, last)) = looped {
                pieces[a].leaves = last;
                pieces[b].enters = first;
            }
            break;
        }
    }
}

impl Piece {
    /// None if it cannot be heard or makes no sense.
    fn new(clip: &Clip, span: (f64, f64)) -> Option<Piece> {
        let rate = f64::from(RATE);
        let sensible = clip.start.is_finite()
            && clip.from.is_finite()
            && clip.speed.is_finite()
            && clip.speed > 0.0
            && clip.volume.is_finite()
            && clip.volume > 0.0
            && !clip.samples.is_empty()
            && !clip.end.is_nan();
        if !sensible {
            return None;
        }
        let looping = match clip.loop_end {
            None => None,
            Some(end) => {
                let (start, end) = (
                    whole_if_close(clip.loop_start * rate),
                    whole_if_close(end * rate),
                );
                // Not finite and backwards are refused as well.
                if !(start.is_finite() && end.is_finite() && end - start >= 1.0) {
                    return None;
                }
                Some((start, end))
            }
        };
        let when = |sample: f64| clip.start + (sample / rate - clip.from) / clip.speed;
        let enters = clip.start.max(when(0.0)).max(span.0);
        let mut leaves = clip.end.min(span.1);
        if looping.is_none() {
            leaves = leaves.min(when(clip.samples.len() as f64));
        }
        // Also false if one of them is NaN.
        (enters.is_finite() && enters < leaves).then(|| Piece {
            samples: clip.samples.clone(),
            start: clip.start,
            first: clip.from * rate,
            samples_per_second: clip.speed * rate,
            looping,
            volume: clip.volume,
            enters,
            leaves,
            enters_at_volume: 0.0,
            fades_out: true,
        })
    }

    /// Where in the recording it is at `time`, not looped.
    fn position(&self, time: f64) -> f64 {
        self.first + (time - self.start) * self.samples_per_second
    }

    fn looped(&self, position: f64) -> f64 {
        match self.looping {
            Some((start, end)) if position >= end => start + (position - end) % (end - start),
            _ => position,
        }
    }

    /// Whether `next` starts where this one ends in the same recording.
    fn goes_on_in(&self, next: &Piece) -> bool {
        if !Arc::ptr_eq(&self.samples, &next.samples) {
            return false;
        }
        let end = self.looped(self.position(self.leaves));
        let start = next.looped(next.position(next.enters));
        let apart = (end - start).abs();
        // The start and the end of a loop are the same place.
        let around = self.looping.is_some_and(|(first, last)| {
            end > first - SAME_SAMPLE && (apart - (last - first)).abs() < SAME_SAMPLE
        });
        apart < SAME_SAMPLE || around
    }

    fn add(&self, at: f64, rate: f64, out: &mut [f32]) {
        let index =
            |time: f64| (((time - at) * rate - ROUNDING).ceil().max(0.0) as usize).min(out.len());
        let (first, last) = (index(self.enters), index(self.leaves));
        let step = self.samples_per_second / rate;
        let comes_up = self.enters_at_volume != self.volume;
        let mut heard = [0.0f32; BLOCK];
        for start in (first..last).step_by(BLOCK) {
            let block = &mut out[start..last.min(start + BLOCK)];
            let heard = &mut heard[..block.len()];
            let time = at + start as f64 / rate;
            let end = time + block.len() as f64 / rate;
            self.read(self.position(time), step, heard);
            if (comes_up && time < self.enters + FADE)
                || (self.fades_out && end > self.leaves - FADE)
            {
                for (i, (out, value)) in block.iter_mut().zip(heard).enumerate() {
                    *out += *value * self.volume_at(time + i as f64 / rate);
                }
            } else {
                for (out, value) in block.iter_mut().zip(heard) {
                    *out += *value * self.volume;
                }
            }
        }
    }

    fn volume_at(&self, time: f64) -> f32 {
        let up = ((time - self.enters) / FADE).clamp(0.0, 1.0) as f32;
        let volume = self.enters_at_volume + (self.volume - self.enters_at_volume) * up;
        if self.fades_out {
            volume * ((self.leaves - time) / FADE).clamp(0.0, 1.0) as f32
        } else {
            volume
        }
    }

    /// Fills `out` with the recording from `position` on, `step` samples at a time.
    fn read(&self, mut position: f64, step: f64, mut out: &mut [f32]) {
        while !out.is_empty() {
            position = self.looped(position);
            let mut run = out.len();
            if let Some((_, end)) = self.looping {
                // At least 1, so that it always ends.
                run = (((end - position) / step).ceil() as usize).clamp(1, run);
            }
            let (now, later) = out.split_at_mut(run);
            for (i, value) in now.iter_mut().enumerate() {
                *value = self.value(position + i as f64 * step);
            }
            position += run as f64 * step;
            out = later;
        }
    }

    /// The recording between two samples. The sample after the end of a loop is its start.
    fn value(&self, position: f64) -> f32 {
        let whole = position.floor();
        let next = match self.looping {
            Some((start, end)) if whole + 1.0 >= end => self.between(start + (whole + 1.0 - end)),
            _ => self.sample(whole + 1.0),
        };
        let this = self.sample(whole);
        this + (next - this) * (position - whole) as f32
    }

    fn between(&self, position: f64) -> f32 {
        let whole = position.floor();
        let (this, next) = (self.sample(whole), self.sample(whole + 1.0));
        this + (next - this) * (position - whole) as f32
    }

    /// `index` is a whole number. Silence outside the recording.
    fn sample(&self, index: f64) -> f32 {
        if index < 0.0 {
            return 0.0;
        }
        self.samples
            .get(index as usize)
            .map_or(0.0, |&s| f32::from(s) / 32768.0)
    }
}

fn whole_if_close(samples: f64) -> f64 {
    let whole = samples.round();
    if (samples - whole).abs() < ROUNDING {
        whole
    } else {
        samples
    }
}

#[cfg(test)]
#[path = "mix_tests.rs"]
pub mod tests;
