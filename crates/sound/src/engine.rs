//! Runs in the audio callback: plays the current program in step with the clock. Does not block,
//! allocate or free.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Instant;

use crate::mix::FADE;
use crate::program::Program;

/// Seconds between what is heard and the clock that are left alone. Correcting is audible.
const TOLERANCE: f64 = 0.025;
/// Most samples that `Engine::fill` takes at a time.
pub const BLOCK: usize = 256;

/// Hands programs to the audio callback.
#[derive(Default)]
pub struct Feed {
    current: Mutex<Current>,
    /// Goes up with every callback, to see that the sound card is alive.
    pub beats: AtomicU64,
    #[cfg(test)]
    pub timings: Mutex<Vec<tests::Timing>>,
}

#[derive(Default)]
struct Current {
    program: Option<Arc<Program>>,
    /// Goes up with every change.
    number: u64,
}

impl Feed {
    /// The caller must keep another reference to the old program until the engine has let go of
    /// it, so that it is not freed in the audio callback.
    pub fn set(&self, program: Option<Arc<Program>>) {
        let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        let old = std::mem::replace(&mut current.program, program);
        current.number += 1;
        drop(current);
        drop(old);
    }

    pub fn program(&self) -> Option<Arc<Program>> {
        let current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        current.program.clone()
    }
}

pub struct Engine {
    rate: u32,
    voice: Option<Voice>,
    /// What was playing before, and how many samples of the change to `voice` are done.
    fading: Option<(Option<Voice>, u32)>,
    /// Number of the last change taken from the feed.
    seen: u64,
}

struct Voice {
    program: Arc<Program>,
    /// Position on the timeline, not looped, of sample number 0, and the number of the next one.
    start: f64,
    count: u64,
}

impl Voice {
    fn position(&self, rate: u32) -> f64 {
        self.start + self.count as f64 / f64::from(rate)
    }

    fn render(&mut self, rate: u32, out: &mut [f32]) {
        self.program.render(self.position(rate), rate, out);
        self.count += out.len() as u64;
    }
}

impl Engine {
    /// `rate` is not 0.
    pub fn new(rate: u32) -> Engine {
        Engine {
            rate,
            voice: None,
            fading: None,
            seen: 0,
        }
    }

    /// To be called before each buffer. `heard`: when its first sample comes out.
    pub fn begin(&mut self, feed: &Feed, heard: Instant) {
        // One change at a time: cutting a fade short would click.
        if self.fading.is_some() {
            return;
        }
        let current = match feed.current.try_lock() {
            Ok(current) => Some(current),
            Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
            // Next time.
            Err(TryLockError::WouldBlock) => None,
        };
        if let Some(current) = current
            && current.number != self.seen
        {
            self.seen = current.number;
            let program = current.program.clone();
            drop(current);
            self.change(program, heard);
        } else if let Some(off) = self.behind(heard)
            && off.abs() > TOLERANCE
            && let Some(voice) = &self.voice
        {
            self.change(Some(voice.program.clone()), heard);
        }
    }

    /// Seconds that the clock is ahead of the next sample.
    pub fn behind(&self, heard: Instant) -> Option<f64> {
        let voice = self.voice.as_ref().filter(|v| v.program.follows_clock())?;
        Some(voice.program.position(heard)? - voice.position(self.rate))
    }

    fn change(&mut self, program: Option<Arc<Program>>, heard: Instant) {
        let rate = self.rate;
        let old = self.voice.take();
        self.voice = program.and_then(|program| {
            let mut start = program.position(heard)?;
            // Goes on with the very next sample if that is in step with the new clock too.
            // Then a fade between the two is not heard where they agree.
            if let Some(old) = &old
                && old.program.follows_clock()
                && program.follows_clock()
            {
                let next = old.program.local(old.position(rate), rate);
                let ahead = program.ahead(next, program.local(start, rate));
                if ahead.abs() <= TOLERANCE {
                    start += ahead;
                }
            }
            Some(Voice {
                program,
                start,
                count: 0,
            })
        });
        if old.is_some() || self.voice.is_some() {
            self.fading = Some((old, 0));
        }
    }

    /// Fills `out`, at most `BLOCK` samples.
    pub fn fill(&mut self, out: &mut [f32]) {
        match &mut self.voice {
            Some(voice) => voice.render(self.rate, out),
            None => out.fill(0.0),
        }
        let Some((old, done)) = &mut self.fading else {
            return;
        };
        let mut before = [0.0; BLOCK];
        let before = &mut before[..out.len()];
        if let Some(old) = old {
            old.render(self.rate, before);
        }
        let length = (FADE * f64::from(self.rate)) as f32;
        for (i, (new, old)) in out.iter_mut().zip(before).enumerate() {
            let part = ((*done as f32 + i as f32) / length).min(1.0);
            *new = *old + (*new - *old) * part;
        }
        *done += out.len() as u32;
        if *done as f32 >= length {
            self.fading = None;
        }
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
pub mod tests;
