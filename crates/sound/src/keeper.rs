//! A thread that owns the sound card: opens it when there is something to hear, moves to another
//! one when the user does, and closes it after a while.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::engine::Feed;
use crate::output::{Outputs, SoundCards};
use crate::program::Program;

pub struct Keeper {
    shared: Arc<Shared>,
    orders: Sender<Order>,
}

#[derive(Default)]
struct Shared {
    feed: Arc<Feed>,
    /// Everything that the audio callback may still use, so that it never frees anything.
    programs: Mutex<Vec<Arc<Program>>>,
    problem: Mutex<Option<String>>,
}

enum Order {
    /// The program has changed.
    Look,
    /// The output that was opened as the given number does not work any more.
    Lost(u64),
    Quit,
}

#[derive(Clone, Copy)]
struct Pace {
    /// Between looks at a sound card that is open.
    look: Duration,
    /// Until it is closed when nothing is heard.
    close: Duration,
    /// Until the next try when it could not be opened.
    retry: Duration,
    /// Until it is opened again when it does not ask for sound.
    stuck: Duration,
}

const PACE: Pace = Pace {
    look: Duration::from_millis(500),
    close: Duration::from_secs(10),
    retry: Duration::from_secs(2),
    stuck: Duration::from_secs(3),
};

impl Keeper {
    pub fn start() -> Keeper {
        Keeper::start_with(SoundCards, PACE)
    }

    fn start_with<O: Outputs + Send + 'static>(outputs: O, pace: Pace) -> Keeper {
        let shared = Arc::new(Shared::default());
        let (orders, inbox) = channel();
        let (its_shared, its_orders) = (shared.clone(), orders.clone());
        let thread = std::thread::Builder::new()
            .name("sound".into())
            .spawn(move || run(&outputs, &its_shared, &its_orders, &inbox, pace));
        if let Err(e) = thread {
            shared.set_problem(Some(format!("Sound does not work: {e}")));
        }
        Keeper { shared, orders }
    }

    pub fn set(&self, program: Option<Program>) {
        let program = program.map(Arc::new);
        if let Some(program) = &program {
            self.shared.programs().push(program.clone());
        }
        self.shared.feed.set(program);
        // Fails only if the thread could not be started.
        let _ = self.orders.send(Order::Look);
    }

    pub fn problem(&self) -> Option<String> {
        self.shared.problem()
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.shared.feed.set(None);
        let _ = self.orders.send(Order::Quit);
    }
}

impl Shared {
    fn programs(&self) -> std::sync::MutexGuard<'_, Vec<Arc<Program>>> {
        self.programs.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn free_unused(&self) {
        self.programs().retain(|p| Arc::strong_count(p) > 1);
    }

    fn problem(&self) -> Option<String> {
        let problem = self.problem.lock().unwrap_or_else(|e| e.into_inner());
        problem.clone()
    }

    fn set_problem(&self, new: Option<String>) {
        *self.problem.lock().unwrap_or_else(|e| e.into_inner()) = new;
    }
}

struct Opened<S> {
    _stream: S,
    number: u64,
    /// Which output it is.
    name: Option<String>,
    beats: u64,
    /// When `beats` last went up.
    alive: Instant,
}

fn run<O: Outputs>(
    outputs: &O,
    shared: &Shared,
    orders: &Sender<Order>,
    inbox: &Receiver<Order>,
    pace: Pace,
) {
    let mut opened: Option<Opened<O::Stream>> = None;
    let mut number = 0;
    let mut last_needed = Instant::now();
    let mut next_try = Instant::now();
    let mut needed = false;
    loop {
        let order = if needed || opened.is_some() || shared.problem().is_some() {
            inbox.recv_timeout(pace.look)
        } else {
            inbox.recv().map_err(RecvTimeoutError::from)
        };
        match order {
            Ok(Order::Quit) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Order::Lost(lost)) => {
                opened.take_if(|o| o.number == lost);
            }
            Ok(Order::Look) | Err(RecvTimeoutError::Timeout) => {}
        }
        shared.free_unused();
        let now = Instant::now();
        needed = shared.feed.program().is_some_and(|p| p.is_needed(now));
        if needed {
            last_needed = now;
        }

        if let Some(open) = &mut opened {
            let beats = shared.feed.beats.load(Ordering::Relaxed);
            if beats != open.beats {
                open.beats = beats;
                open.alive = now;
                shared.set_problem(None);
            }
            let stuck = now - open.alive > pace.stuck;
            if stuck {
                shared.set_problem(Some("The sound output does not respond.".into()));
            }
            // Not every sound system tells when the user chooses another output.
            let moved = outputs.chosen() != open.name;
            if stuck || moved || now - last_needed > pace.close {
                opened = None;
            }
        }

        if opened.is_none() && now >= next_try {
            if needed {
                number += 1;
                let (its_orders, its_number) = (orders.clone(), number);
                let lost = move || {
                    let _ = its_orders.send(Order::Lost(its_number));
                };
                let name = outputs.chosen();
                match outputs.open(&shared.feed, lost) {
                    Ok(stream) => {
                        opened = Some(Opened {
                            _stream: stream,
                            number,
                            name,
                            beats: shared.feed.beats.load(Ordering::Relaxed),
                            alive: Instant::now(),
                        });
                        // Not at once if it is lost right away, or this would run in circles.
                        next_try = Instant::now() + pace.look;
                    }
                    Err(problem) => {
                        shared.set_problem(Some(problem));
                        next_try = Instant::now() + pace.retry;
                    }
                }
            } else if shared.problem().is_some() {
                next_try = now + pace.retry;
                // Whether it works will show when it is needed again.
                if outputs.chosen().is_some() {
                    shared.set_problem(None);
                }
            }
        }
    }
    if opened.is_some() {
        // Lets the sound die down instead of cutting it off.
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
#[path = "keeper_tests.rs"]
mod tests;
