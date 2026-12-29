//! Plays the sound of a timeline and records the microphone. No UI and no project knowledge.
//!
//! `mix` adds up clips, `program` knows what is heard at which instant, `engine` runs in the
//! audio callback, `output` talks to the sound card and `keeper` opens and closes it.
//!
//! `tape` takes in and keeps what the microphone hears, `resample` brings it to `RATE`, `input`
//! talks to the microphone and `recorder` opens and closes it. `listener` is a recorder that never
//! ends and hands over the sound as it comes.

mod engine;
mod input;
mod keeper;
mod listener;
mod mix;
mod output;
mod program;
mod recorder;
mod resample;
mod tape;

use std::sync::Arc;
use std::time::Instant;

pub use listener::{Listener, Listening};
use program::Program;
pub use recorder::{Recorder, Recording};

/// Samples per second of every recording given to this crate. Mono.
pub const RATE: u32 = 48_000;

/// A piece of a recording on the timeline. Times are in seconds.
#[derive(Clone)]
pub struct Clip {
    pub samples: Arc<[i16]>,
    /// When it starts and ends on the timeline. May start before 0.
    pub start: f64,
    pub end: f64,
    /// The part of the recording that is used. `from` plays at `start`.
    pub from: f64,
    /// Where in the recording to go back to `loop_start` and go on; None = plays once.
    pub loop_end: Option<f64>,
    pub loop_start: f64,
    /// Seconds of recording that go by per second of timeline.
    pub speed: f64,
    pub volume: f32,
}

/// Adds up clips. Pure, so it can be tested without a sound card.
/// Fills `out` with one mono sample for each `1 / rate` seconds from `at` on.
pub fn render(clips: &[Clip], at: f64, rate: u32, out: &mut [f32]) {
    mix::Mix::new(clips, (f64::NEG_INFINITY, f64::INFINITY), false).render(at, rate, out);
}

/// What to play and when.
#[derive(Clone)]
pub struct Playing {
    pub clips: Vec<Clip>,
    /// The timeline was, or will be, at `from` at the instant `since`.
    pub since: Instant,
    pub from: f64,
    /// The part of the timeline that plays, in seconds.
    pub span: (f64, f64),
    /// Goes back to the start of the span at its end; otherwise falls silent.
    pub looped: bool,
}

/// The computer's sound output. Opens it only when there is something to hear, and closes it
/// after a while of silence. All methods return at once and never panic.
pub struct Player {
    /// None when silent.
    keeper: Option<keeper::Keeper>,
}

impl Player {
    /// `silent`: goes through the motions without a sound card, for running without a window.
    pub fn new(silent: bool) -> Player {
        Player {
            keeper: (!silent).then(keeper::Keeper::start),
        }
    }
    /// Plays from now on, in step with the clock in `playing`. Replaces what is playing without a
    /// click or gap where they agree, so it may be called again after every edit.
    pub fn play(&self, playing: Playing) {
        if let Some(keeper) = &self.keeper {
            keeper.set(Some(Program::playing(&playing)));
        }
    }
    /// Plays one short piece of the timeline once: what a frame sounds like when stepping to it.
    /// Stops anything else.
    pub fn blip(&self, clips: Vec<Clip>, at: f64, seconds: f64) {
        if let Some(keeper) = &self.keeper {
            keeper.set(Some(Program::blip(&clips, at, seconds, Instant::now())));
        }
    }
    pub fn stop(&self) {
        if let Some(keeper) = &self.keeper {
            keeper.set(None);
        }
    }
    /// Why nothing can be heard, if so. For the user.
    pub fn problem(&self) -> Option<String> {
        self.keeper.as_ref()?.problem()
    }
}
