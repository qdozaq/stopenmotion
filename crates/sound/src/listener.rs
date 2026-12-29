//! Listens to the microphone for as long as somebody wants to know what it hears.

use std::sync::Arc;

use crate::input::{Inputs, Microphones};
use crate::recorder::{PACE, Pace, Recorder, Recording};

/// Seconds of sound that are kept when nobody takes them.
const KEPT: f64 = 3.0;

/// How the listening is going.
#[derive(Clone, Debug, PartialEq)]
pub enum Listening {
    /// The microphone is not ready yet, or the user is being asked for permission.
    Opening,
    Running {
        /// How loud it is, for a meter: 0 is 60 dB below full scale or less, 1 is full scale.
        level: f32,
    },
    /// What is wrong and what to do, for the user. Goes back to `Running` if sound comes after
    /// all. After the microphone was disconnected it does not: start another `Listener` then.
    Failed(String),
}

/// An open microphone. All methods return at once and never panic. Dropping it closes the
/// microphone.
pub struct Listener {
    recorder: Recorder,
}

impl Listener {
    /// `wake` is called on another thread when there is sound to take or something new to show,
    /// at most about 30 times a second.
    pub fn start(wake: Arc<dyn Fn() + Send + Sync>) -> Listener {
        Listener::start_with(Microphones, PACE, wake)
    }

    fn start_with<I: Inputs + Send + 'static>(
        inputs: I,
        pace: Pace,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Listener {
        let pace = Pace {
            longest: KEPT,
            rolling: true,
            ..pace
        };
        Listener {
            recorder: Recorder::start_with(inputs, pace, wake),
        }
    }

    pub fn state(&self) -> Listening {
        match self.recorder.state() {
            Recording::Opening => Listening::Opening,
            Recording::Running { level, .. } => Listening::Running { level },
            Recording::Failed(problem) => Listening::Failed(for_listening(&problem)),
        }
    }

    /// What was heard since the last call, mono at `RATE`. Only the last three seconds if that
    /// was longer ago.
    pub fn take(&self) -> Vec<i16> {
        // Not what is still in the pipe: the microphone's thread has to see that itself, to know
        // that the microphone works.
        self.recorder.shared.tape().drain()
    }
}

/// The recorder's advice ends with what to do again.
fn for_listening(problem: &str) -> String {
    problem
        .replace("record again", "start listening again")
        .replace("Record again", "Start listening again")
}

#[cfg(test)]
#[path = "listener_tests.rs"]
mod tests;
