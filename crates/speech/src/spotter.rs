//! A thread that listens for short utterances and tells what was said, with a model that stays
//! loaded.

use crate::engine::{Engine, check};
use crate::timing::whole_words;
use crate::utterances::Utterances;
use crate::{Error, RATE};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use transcribe_cpp::CancelToken;

/// What was said longer ago is not recognised any more: nobody waits for it now.
const TOO_LATE: Duration = Duration::from_secs(3);

/// How a `Spotter` is doing.
#[derive(Debug, Clone, PartialEq)]
pub enum Spotting {
    /// The model is being checked and loaded. What is said now is not heard.
    Loading,
    Ready,
    /// For the user: says what went wrong and what to do. It stays like this.
    Failed(String),
}

/// Something short that was said on its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    /// As the model wrote it, such as "Capture." Never empty.
    pub text: String,
    /// When the voice stopped, if the samples were given to `hear` as soon as they were there.
    pub ended: Instant,
    /// How long the model took for it.
    pub took: Duration,
}

/// Tells what is said in short utterances, for commands by voice. All methods return at once.
/// Dropping it stops it: the thread ends within milliseconds, or once the model is loaded.
pub struct Spotter {
    shared: Arc<Shared>,
    sound: Sender<Chunk>,
    stop: CancelToken,
    thread: Option<JoinHandle<()>>,
}

/// Threads that were told to end and may still be letting go of their model.
static ENDING: Mutex<Vec<JoinHandle<()>>> = Mutex::new(vec![]);

/// Waits until every `Spotter` that was dropped is gone. Call it before the program ends: the engine
/// aborts if a model is still there then.
pub fn wait_for_the_end() {
    let threads = std::mem::take(&mut *lock(&ENDING));
    threads.into_iter().for_each(|t| drop(t.join()));
}

struct Shared {
    state: Mutex<Spotting>,
    heard: Mutex<Vec<Heard>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// Sound and when it had come.
struct Chunk(Vec<f32>, Instant);

impl Spotter {
    /// `wake` is called on another thread when the state has changed or something was heard.
    pub fn start(model: PathBuf, wake: Arc<dyn Fn() + Send + Sync>) -> Spotter {
        Spotter::start_with(wake, move |stop| {
            check(&model, &mut |_| !stop.is_cancelled())?;
            let mut engine = Engine::load(&model, stop)?;
            // The first time takes much longer. Better now than when somebody waits for it.
            let hiss = |i: u32| (i.wrapping_mul(2_654_435_761) >> 16) as f32 / 65536.0 - 0.5;
            engine.run(&(0..RATE).map(|i| hiss(i) * 0.02).collect::<Vec<_>>())?;
            Ok(move |samples: &[f32]| {
                let words = whole_words(engine.run(samples)?);
                let words: Vec<String> = words.into_iter().map(|w| w.text).collect();
                Ok(words.join(" "))
            })
        })
    }

    /// `load` gives what recognises an utterance.
    fn start_with<L, R>(wake: Arc<dyn Fn() + Send + Sync>, load: L) -> Spotter
    where
        L: FnOnce(&CancelToken) -> Result<R, Error> + Send + 'static,
        R: FnMut(&[f32]) -> Result<String, Error>,
    {
        let shared = Arc::new(Shared {
            state: Mutex::new(Spotting::Loading),
            heard: Mutex::new(vec![]),
            wake,
        });
        let stop = CancelToken::new();
        let (sound, inbox) = channel();
        let (its_shared, its_stop) = (shared.clone(), stop.clone());
        // As much stack as a main thread has: the engine is made for that.
        let thread = std::thread::Builder::new()
            .name("spotter".into())
            .stack_size(8 << 20)
            .spawn(move || {
                if let Err(Error::Failed(why)) = run(&its_shared, &its_stop, &inbox, load) {
                    its_shared.set(Spotting::Failed(why));
                }
            });
        let thread = thread.map_err(|e| {
            *lock(&shared.state) =
                Spotting::Failed(format!("The speech engine could not be started. ({e})"));
        });
        Spotter {
            shared,
            sound,
            stop,
            thread: thread.ok(),
        }
    }

    pub fn state(&self) -> Spotting {
        lock(&self.shared.state).clone()
    }

    /// Takes the next samples of the microphone, mono at `RATE` and in pieces of any size. What
    /// is given while the model is loading is ignored: acting on it later would surprise.
    pub fn hear(&self, samples: &[f32]) {
        if *lock(&self.shared.state) == Spotting::Ready {
            // Fails only if the thread has just given up.
            let _ = self.sound.send(Chunk(samples.into(), Instant::now()));
        }
    }

    /// What was said since the last call.
    pub fn heard(&self) -> Vec<Heard> {
        std::mem::take(&mut lock(&self.shared.heard))
    }
}

impl Drop for Spotter {
    fn drop(&mut self) {
        // The thread wakes up because `sound` is dropped too.
        self.stop.cancel();
        let mut ending = lock(&ENDING);
        ending.retain(|t| !t.is_finished());
        ending.extend(self.thread.take());
    }
}

impl Shared {
    fn set(&self, state: Spotting) {
        *lock(&self.state) = state;
        (self.wake)();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Until the `Spotter` is dropped, or something fails.
fn run<L, R>(
    shared: &Shared,
    stop: &CancelToken,
    inbox: &Receiver<Chunk>,
    load: L,
) -> Result<(), Error>
where
    L: FnOnce(&CancelToken) -> Result<R, Error>,
    R: FnMut(&[f32]) -> Result<String, Error>,
{
    let mut recognise = load(stop)?;
    if stop.is_cancelled() {
        return Ok(());
    }
    shared.set(Spotting::Ready);
    let mut utterances = Utterances::new();
    while let Ok(Chunk(samples, came)) = inbox.recv() {
        for utterance in utterances.hear(&samples) {
            let since = (utterances.heard() - utterance.end) as f64 / f64::from(RATE);
            let since = Duration::from_secs_f64(since);
            let ended = came.checked_sub(since).unwrap_or(came);
            let start = Instant::now();
            if start.duration_since(ended) > TOO_LATE {
                continue;
            }
            let text = recognise(&utterance.samples)?;
            if stop.is_cancelled() {
                return Ok(());
            }
            if !text.is_empty() {
                let took = start.elapsed();
                lock(&shared.heard).push(Heard { text, ended, took });
                (shared.wake)();
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn until(what: &str, condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(5), "never: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Silence, half a second of sound, and silence.
    fn word() -> Vec<f32> {
        let rate = RATE as usize;
        let tone = |i: usize| if (rate..rate * 3 / 2).contains(&i) { (i as f32 * 0.3).sin() * 0.3 } else { 0.0 };
        (0..2 * rate).map(tone).collect()
    }

    #[test]
    fn it_tells_what_was_said_and_when() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let count = wakes.clone();
        let wake = Arc::new(move || _ = count.fetch_add(1, Ordering::Relaxed));
        let (go, wait) = channel();
        let spotter = Spotter::start_with(wake, move |_| {
            let _ = wait.recv();
            Ok(|samples: &[f32]| Ok(if samples.len() > 8000 { "Capture.".into() } else { String::new() }))
        });
        // Nothing that is said while it loads.
        assert_eq!(spotter.state(), Spotting::Loading);
        spotter.hear(&word());
        go.send(()).unwrap();
        until("ready", || spotter.state() == Spotting::Ready);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(spotter.heard(), []);
        let before = wakes.load(Ordering::Relaxed);
        let now = Instant::now();
        word().chunks(700).for_each(|c| spotter.hear(c));
        until("a wake", || wakes.load(Ordering::Relaxed) > before);
        let heard = spotter.heard();
        assert_eq!((heard.len(), heard[0].text.as_str()), (1, "Capture."));
        // Half a second of silence came after it.
        assert!(now.duration_since(heard[0].ended) < Duration::from_millis(550));
        assert_eq!(spotter.heard(), []);
    }

    #[test]
    fn what_goes_wrong_is_said() {
        let fails = |_: &CancelToken| Err::<fn(&[f32]) -> Result<String, Error>, _>(Error::Failed("No model".into()));
        let spotter = Spotter::start_with(Arc::new(|| {}), fails);
        until("failed", || spotter.state() == Spotting::Failed("No model".into()));
        spotter.hear(&word());
        drop(spotter);
        wait_for_the_end();
        let later = Spotter::start_with(Arc::new(|| {}), |_| Ok(|_: &[f32]| Err(Error::Failed("Broken".into()))));
        until("ready", || later.state() == Spotting::Ready);
        later.hear(&word());
        until("failed", || later.state() == Spotting::Failed("Broken".into()));
    }
}
