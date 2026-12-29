//! A thread that owns the microphone: opens it, keeps what it hears and lets go of it.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::input::{Inputs, Microphones, NOT_ALLOWED};
use crate::tape::{Pipe, Tape};

/// Seconds of nothing but zeros after which the microphone is probably not allowed.
const SILENT: f64 = 2.0;

pub(crate) const NO_ANSWER: &str = "The microphone does not respond. If the computer asks \
    whether the app may use it, allow it. Otherwise connect it again, or choose another one in \
    the system's sound settings, and record again.";
const TOO_SHORT: &str = "Nothing was recorded, because the microphone was not ready yet. Record \
    again and wait a moment before you stop.";

/// How a recording is going.
#[derive(Clone, Debug, PartialEq)]
pub enum Recording {
    /// The microphone is not ready yet, or the user is being asked for permission.
    Opening,
    Running {
        /// How much was recorded. Stays at 10 minutes, where it ends by itself.
        seconds: f64,
        /// How loud it is, for a meter: 0 is 60 dB below full scale or less, 1 is full scale.
        level: f32,
    },
    /// What is wrong and what to do, for the user. Goes back to `Running` if sound comes after
    /// all, for example because the user has allowed it only now.
    Failed(String),
}

/// Records the microphone. All methods return at once and never panic: opening it and asking for
/// permission take a moment and happen on another thread.
pub struct Recorder {
    pub(crate) shared: Arc<Shared>,
    orders: Sender<Order>,
}

pub(crate) struct Shared {
    pipe: Arc<Pipe>,
    /// Also makes sure that only one thread at a time reads from the pipe.
    tape: Mutex<Tape>,
    problem: Mutex<Option<String>>,
}

enum Order {
    /// The microphone does not work any more, and why.
    Lost(String),
    Quit,
}

#[derive(Clone, Copy)]
pub(crate) struct Pace {
    /// Between looks at what has come.
    pub look: Duration,
    /// Until it is given up when nothing comes.
    pub stuck: Duration,
    /// Seconds that are recorded at most.
    pub longest: f64,
    /// Goes on after that, and keeps only the last of it.
    pub rolling: bool,
}

pub(crate) const PACE: Pace = Pace {
    look: Duration::from_millis(34),
    stuck: Duration::from_secs(3),
    longest: 600.0,
    rolling: false,
};

impl Recorder {
    /// `wake` is called on another thread when there is something new to show, at most about 30
    /// times a second.
    pub fn start(wake: Arc<dyn Fn() + Send + Sync>) -> Recorder {
        Recorder::start_with(Microphones, PACE, wake)
    }

    pub(crate) fn start_with<I: Inputs + Send + 'static>(
        inputs: I,
        pace: Pace,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Recorder {
        let tape = if pace.rolling {
            Tape::rolling(pace.longest)
        } else {
            Tape::new(pace.longest)
        };
        let shared = Arc::new(Shared {
            pipe: Arc::new(Pipe::new()),
            tape: Mutex::new(tape),
            problem: Mutex::new(None),
        });
        let (orders, inbox) = channel();
        let (its_shared, its_orders) = (shared.clone(), orders.clone());
        let thread = std::thread::Builder::new()
            .name("microphone".into())
            .spawn(move || run(&inputs, &its_shared, its_orders, &inbox, pace, &*wake));
        if let Err(e) = thread {
            shared.set_problem(Some(format!(
                "The microphone does not work. Close other programs and record again. ({e})"
            )));
        }
        Recorder { shared, orders }
    }

    pub fn state(&self) -> Recording {
        self.shared.state()
    }

    /// When the first sample was in the air, to line the sound up with what played meanwhile.
    /// None until then. Gets a little more exact during the first second.
    pub fn since(&self) -> Option<Instant> {
        self.shared.pipe.since()
    }

    /// Ends it and gives what was heard, mono at `RATE`, without offset and louder if it was very
    /// quiet. Also after it has failed, if there was something before. The error is for the user.
    pub fn stop(self) -> Result<Vec<i16>, String> {
        // Lets go of the microphone in the meantime.
        let _ = self.orders.send(Order::Quit);
        let mut tape = self.shared.tape();
        tape.take_from(&self.shared.pipe);
        let tape = std::mem::replace(&mut *tape, Tape::new(0.0));
        if tape.has_heard() {
            return Ok(tape.finish());
        }
        Err(self.shared.problem().unwrap_or_else(|| {
            if tape.is_empty() {
                TOO_SHORT.into()
            } else {
                NOT_ALLOWED.into()
            }
        }))
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // Fails only if the thread has let go of the microphone already.
        let _ = self.orders.send(Order::Quit);
    }
}

impl Shared {
    pub(crate) fn tape(&self) -> MutexGuard<'_, Tape> {
        self.tape.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn problem(&self) -> Option<String> {
        let problem = self.problem.lock().unwrap_or_else(|e| e.into_inner());
        problem.clone()
    }

    fn set_problem(&self, new: Option<String>) {
        *self.problem.lock().unwrap_or_else(|e| e.into_inner()) = new;
    }

    fn state(&self) -> Recording {
        if let Some(problem) = self.problem() {
            return Recording::Failed(problem);
        }
        let tape = self.tape();
        if !tape.has_heard() && tape.seconds() >= SILENT {
            Recording::Failed(NOT_ALLOWED.into())
        } else if !tape.has_heard() {
            // Some systems send silence while they ask whether it is allowed.
            Recording::Opening
        } else {
            Recording::Running {
                seconds: tape.seconds(),
                level: tape.level(),
            }
        }
    }
}

fn run<I: Inputs>(
    inputs: &I,
    shared: &Shared,
    orders: Sender<Order>,
    inbox: &Receiver<Order>,
    pace: Pace,
    wake: &(dyn Fn() + Send + Sync),
) {
    let lost = move |problem| {
        let _ = orders.send(Order::Lost(problem));
    };
    let stream = match inputs.open(&shared.pipe, lost) {
        Ok(stream) => stream,
        Err(problem) => {
            shared.set_problem(Some(problem));
            wake();
            return;
        }
    };
    let mut shown = Recording::Opening;
    // When something last came.
    let mut alive = Instant::now();
    loop {
        let mut over = match inbox.recv_timeout(pace.look) {
            Ok(Order::Quit) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Order::Lost(problem)) => Some(problem),
            Err(RecvTimeoutError::Timeout) => None,
        };
        let mut tape = shared.tape();
        let came = tape.take_from(&shared.pipe);
        let (goes_on, full) = (tape.is_empty() || tape.is_rolling(), tape.is_full());
        drop(tape);
        if came {
            alive = Instant::now();
            shared.set_problem(None);
        } else if over.is_none() && alive.elapsed() > pace.stuck {
            if goes_on {
                // Perhaps the user is still being asked, or the computer was asleep. A recording
                // that has begun must end instead: what comes later would be in the wrong place.
                shared.set_problem(Some(NO_ANSWER.into()));
            } else {
                over = Some(NO_ANSWER.into());
            }
        }
        let ends = full || over.is_some();
        if ends {
            break end(stream, shared, over, wake);
        }
        let state = shared.state();
        if state != shown {
            shown = state;
            wake();
        }
    }
}

/// Lets go of the microphone and keeps the rest of what it has heard.
fn end<S>(stream: S, shared: &Shared, problem: Option<String>, wake: &(dyn Fn() + Send + Sync)) {
    drop(stream);
    shared.tape().take_from(&shared.pipe);
    shared.set_problem(problem);
    wake();
}

#[cfg(test)]
#[path = "recorder_tests.rs"]
pub mod tests;
