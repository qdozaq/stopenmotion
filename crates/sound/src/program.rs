//! What to play, made ready for the audio callback, and which part of it is heard when.

use std::time::Instant;

use crate::mix::{Mix, ROUNDING};
use crate::{Clip, Playing};

/// A blip that could not be played for this many seconds, because there was no sound card, is
/// not played any more. Longer than the delay of wireless speakers.
const STALE: f64 = 3.0;

pub struct Program {
    mix: Mix,
    start: Start,
    span: (f64, f64),
    looped: bool,
}

enum Start {
    /// The timeline is at `from` at the instant `since`.
    Clock { since: Instant, from: f64 },
    /// As soon as the sound card is ready, so that nothing of a short sound is lost.
    WhenReady { asked: Instant },
}

impl Program {
    pub fn playing(playing: &Playing) -> Program {
        let start = Start::Clock {
            since: playing.since,
            from: playing.from,
        };
        let sensible = playing.from.is_finite();
        let clips = if sensible { &playing.clips[..] } else { &[] };
        Program::new(clips, start, playing.span, playing.looped)
    }

    pub fn blip(clips: &[Clip], at: f64, seconds: f64, asked: Instant) -> Program {
        Program::new(clips, Start::WhenReady { asked }, (at, at + seconds), false)
    }

    fn new(clips: &[Clip], start: Start, span: (f64, f64), looped: bool) -> Program {
        let sensible = span.0.is_finite() && span.1.is_finite() && span.0 < span.1;
        Program {
            mix: Mix::new(if sensible { clips } else { &[] }, span, looped),
            start,
            span,
            looped: looped && sensible,
        }
    }

    /// Whether it may still make sound after `now`.
    pub fn is_needed(&self, now: Instant) -> bool {
        let Some(end) = self.mix.end() else {
            return false;
        };
        match self.start {
            Start::Clock { .. } if self.looped => true,
            Start::Clock { since, from } => from + seconds_between(since, now) < end,
            Start::WhenReady { asked } => {
                seconds_between(asked, now) < STALE.min(1.0 + end - self.span.0)
            }
        }
    }

    pub fn follows_clock(&self) -> bool {
        matches!(self.start, Start::Clock { .. })
    }

    /// The position on the timeline to start from for what is heard at `heard`. Goes on past the
    /// end of the span; `local` brings it back. None if it is too late.
    pub fn position(&self, heard: Instant) -> Option<f64> {
        match self.start {
            Start::Clock { since, from } => Some(from + seconds_between(since, heard)),
            Start::WhenReady { asked } => {
                (seconds_between(asked, heard) < STALE).then_some(self.span.0)
            }
        }
    }

    /// The position within the span, if looped.
    pub fn local(&self, position: f64, rate: u32) -> f64 {
        let (first, last) = self.span;
        // What is only a rounding error away from the end is the start.
        let almost = last - ROUNDING / f64::from(rate);
        if !self.looped || position < almost {
            return position;
        }
        let local = first + (position - first) % (last - first);
        if local < almost { local } else { first }
    }

    /// How far `position` is ahead of `other`, the short way around if looped.
    pub fn ahead(&self, position: f64, other: f64) -> f64 {
        let ahead = position - other;
        if !self.looped {
            return ahead;
        }
        let length = self.span.1 - self.span.0;
        ahead - length * (ahead / length).round()
    }

    /// `rate` is not 0.
    pub fn render(&self, position: f64, rate: u32, mut out: &mut [f32]) {
        if !self.looped {
            return self.mix.render(position, rate, out);
        }
        let mut done = 0;
        while !out.is_empty() {
            let local = self.local(position + f64::from(done) / f64::from(rate), rate);
            let left = (self.span.1 - local) * f64::from(rate) - ROUNDING;
            // At least 1, so that it always ends.
            let run = (left.ceil() as usize).clamp(1, out.len());
            let (now, later) = out.split_at_mut(run);
            self.mix.render(local, rate, now);
            done += run as u32;
            out = later;
        }
    }
}

pub fn seconds_between(from: Instant, to: Instant) -> f64 {
    match to.checked_duration_since(from) {
        Some(after) => after.as_secs_f64(),
        None => -from.duration_since(to).as_secs_f64(),
    }
}
