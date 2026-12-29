use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::{NO_ANSWER, Pace, Recorder, Recording, TOO_SHORT};
use crate::RATE;
use crate::input::{Inputs, NO_INPUT, NOT_ALLOWED, UNPLUGGED};
use crate::program::seconds_between;
use crate::tape::tests::{peak, sine};
use crate::tape::{Ear, Pipe};

/// A computer with a microphone that hears only what a test says.
#[derive(Clone, Default)]
pub struct Desk(Arc<(Mutex<State>, Condvar)>);

#[derive(Default)]
pub struct State {
    /// Why it cannot be opened.
    pub problem: Option<&'static str>,
    /// Opening takes until this is false.
    pub asking: bool,
    /// How often it was opened, and how many are open.
    opened: usize,
    pub open: usize,
    ear: Option<Ear>,
    lost: Option<Box<dyn FnMut(String) + Send>>,
    /// What comes while it is being closed.
    last_words: Vec<f32>,
}

pub struct Stream(Desk);

impl Drop for Stream {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.open -= 1;
        let last_words = std::mem::take(&mut state.last_words);
        let mut ear = state.ear.take().unwrap();
        ear.hear(&last_words, Instant::now(), Duration::ZERO);
    }
}

impl Inputs for Desk {
    type Stream = Stream;
    fn open(
        &self,
        pipe: &Arc<Pipe>,
        lost: impl FnMut(String) + Send + 'static,
    ) -> Result<Stream, String> {
        let state = self.0.0.lock().unwrap();
        let mut state = self.0.1.wait_while(state, |s| s.asking).unwrap();
        if let Some(problem) = state.problem {
            return Err(problem.into());
        }
        state.opened += 1;
        state.open += 1;
        state.ear = Some(Ear::new(pipe.clone(), RATE, 1));
        state.lost = Some(Box::new(lost));
        Ok(Stream(self.clone()))
    }
}

impl Desk {
    pub fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.0.lock().unwrap()
    }
    fn record(&self) -> Recorder {
        Recorder::start_with(self.clone(), PACE, Arc::new(|| {}))
    }
    pub fn answer(&self) {
        self.lock().asking = false;
        self.0.1.notify_all();
    }
    pub fn wait_open(&self) {
        until("open", || self.lock().open == 1);
    }
    pub fn wait_closed(&self) {
        until("closed", || self.lock().open == 0);
    }
    pub fn say(&self, sound: &[f32]) {
        let mut state = self.lock();
        let ear = state.ear.as_mut().expect("the microphone is open");
        ear.hear(sound, Instant::now(), Duration::from_millis(10));
    }
    pub fn lose(&self) {
        // Not while locked, as closing it needs the lock.
        let mut lost = self.lock().lost.take().unwrap();
        lost(UNPLUGGED.into());
    }
}

pub const PACE: Pace = Pace {
    look: Duration::from_millis(2),
    stuck: Duration::from_secs(60),
    longest: 5.0,
    rolling: false,
};

pub fn until(what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(5), "never: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub fn voice(seconds: f64) -> Vec<f32> {
    sine(0.8, 1000.0, RATE, seconds)
}

fn seconds(recorder: &Recorder) -> f64 {
    match recorder.state() {
        Recording::Running { seconds, .. } => seconds,
        _ => -1.0,
    }
}

fn failed(recorder: &Recorder, problem: &str) -> bool {
    recorder.state() == Recording::Failed(problem.into())
}

#[test]
fn records_until_it_is_stopped() {
    let desk = Desk::default();
    desk.lock().asking = true;
    let recorder = desk.record();
    assert_eq!(recorder.state(), Recording::Opening);
    assert_eq!(recorder.since(), None);
    desk.answer();
    desk.wait_open();
    assert_eq!(recorder.state(), Recording::Opening);
    let said = Instant::now();
    desk.say(&voice(0.01));
    until("running", || seconds(&recorder) == 0.01);
    let Recording::Running { level, .. } = recorder.state() else {
        panic!("not running");
    };
    assert!(level > 0.9 && level < 1.0, "{level}");
    let since = seconds_between(said, recorder.since().unwrap());
    assert!((-0.0101..0.0).contains(&since), "{since}");
    desk.say(&voice(1.0));
    until("more", || seconds(&recorder) == 1.01);
    // This one was not looked at yet.
    desk.say(&voice(0.5));
    let sound = recorder.stop().unwrap();
    assert_eq!(sound.len(), RATE as usize * 151 / 100);
    assert!((peak(&sound) - 0.8).abs() < 0.001);
    desk.wait_closed();
}

#[test]
fn lets_go_of_the_microphone_when_dropped() {
    let desk = Desk::default();
    let recorder = desk.record();
    desk.wait_open();
    desk.say(&voice(0.1));
    let dropped = Instant::now();
    drop(recorder);
    desk.wait_closed();
    assert!(dropped.elapsed() < Duration::from_millis(500));
}

#[test]
fn nobody_waits_for_a_slow_microphone() {
    let desks = [Desk::default(), Desk::default()];
    let called = Instant::now();
    let [first, second] = desks.each_ref().map(|desk| {
        desk.lock().asking = true;
        desk.record()
    });
    assert_eq!(first.stop(), Err(TOO_SHORT.into()));
    drop(second);
    assert!(called.elapsed() < Duration::from_millis(500));
    for desk in desks {
        desk.answer();
        // Not kept open when it is ready at last.
        until("opened", || desk.lock().opened == 1);
        desk.wait_closed();
    }
}

#[test]
fn says_when_there_is_no_microphone() {
    let desk = Desk::default();
    desk.lock().problem = Some(NO_INPUT);
    let woken = Arc::new(AtomicUsize::new(0));
    let its = woken.clone();
    let wake = Arc::new(move || {
        its.fetch_add(1, Ordering::Relaxed);
    });
    let recorder = Recorder::start_with(desk, PACE, wake);
    until("problem", || failed(&recorder, NO_INPUT));
    until("woken", || woken.load(Ordering::Relaxed) == 1);
    assert_eq!(recorder.since(), None);
    assert_eq!(recorder.stop(), Err(NO_INPUT.into()));
}

#[test]
fn keeps_what_it_has_when_unplugged() {
    let desk = Desk::default();
    let recorder = desk.record();
    desk.wait_open();
    desk.say(&voice(1.0));
    desk.lock().last_words = voice(0.1);
    desk.lose();
    until("problem", || failed(&recorder, UNPLUGGED));
    desk.wait_closed();
    assert_eq!(desk.lock().opened, 1);
    assert!(recorder.since().is_some());
    assert_eq!(recorder.stop().unwrap().len(), RATE as usize * 11 / 10);
}

#[test]
fn unplugged_before_anything_was_heard() {
    let desk = Desk::default();
    let recorder = desk.record();
    desk.wait_open();
    desk.lose();
    until("problem", || failed(&recorder, UNPLUGGED));
    assert_eq!(recorder.stop(), Err(UNPLUGGED.into()));
}

#[test]
fn nothing_but_zeros_means_not_allowed() {
    let desk = Desk::default();
    let recorder = desk.record();
    desk.wait_open();
    desk.say(&vec![0.0; RATE as usize * 19 / 10]);
    // Nothing has been heard yet, so it may still be asking whether it is allowed.
    assert_eq!(recorder.state(), Recording::Opening);
    desk.say(&vec![0.0; RATE as usize / 10]);
    until("problem", || failed(&recorder, NOT_ALLOWED));
    // Allowed at last. The time until then counts too, or it would not line up.
    desk.say(&voice(0.5));
    until("running", || seconds(&recorder) == 2.5);
    let sound = recorder.stop().unwrap();
    assert_eq!(sound.len(), RATE as usize * 5 / 2);
    assert!(sound[..2 * RATE as usize].iter().all(|&v| v == 0));
}

#[test]
fn zeros_are_no_recording() {
    for seconds in [0.1, 3.0] {
        let desk = Desk::default();
        let recorder = desk.record();
        desk.wait_open();
        desk.say(&vec![0.0; (seconds * f64::from(RATE)) as usize]);
        assert_eq!(recorder.stop(), Err(NOT_ALLOWED.into()));
    }
    // The quietest sound that there is counts.
    let desk = Desk::default();
    let recorder = desk.record();
    desk.wait_open();
    let mut sound = vec![0.0; 3 * RATE as usize];
    sound[1000] = 1.0 / 32768.0;
    desk.say(&sound);
    until("running", || seconds(&recorder) == 3.0);
    assert!(recorder.stop().is_ok());
}

#[test]
fn keeps_what_it_has_after_the_longest_time() {
    let desk = Desk::default();
    let recorder = desk.record();
    desk.wait_open();
    desk.say(&voice(4.9));
    desk.say(&voice(1.0));
    // Nobody needs the microphone any more.
    desk.wait_closed();
    let level = 0.0;
    let full = Recording::Running {
        seconds: 5.0,
        level,
    };
    until("full", || recorder.state() == full);
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(recorder.state(), full);
    assert_eq!(recorder.stop().unwrap().len(), 5 * RATE as usize);
}

#[test]
fn a_microphone_that_does_not_answer() {
    let pace = Pace {
        stuck: Duration::from_millis(50),
        ..PACE
    };
    let desk = Desk::default();
    let recorder = Recorder::start_with(desk.clone(), pace, Arc::new(|| {}));
    until("problem", || failed(&recorder, NO_ANSWER));
    // It may be that the user has not answered yet.
    assert_eq!(desk.lock().open, 1);
    desk.say(&voice(0.5));
    until("running", || seconds(&recorder) == 0.5);
    // Stops in the middle. What comes later would be in the wrong place.
    until("problem", || failed(&recorder, NO_ANSWER));
    desk.wait_closed();
    assert_eq!(recorder.stop().unwrap().len(), RATE as usize / 2);
}

#[test]
fn wakes_only_when_there_is_something_new() {
    let desk = Desk::default();
    let woken = Arc::new(Mutex::new(Vec::new()));
    let its = woken.clone();
    let wake = Arc::new(move || its.lock().unwrap().push(Instant::now()));
    let pace = Pace {
        look: super::PACE.look,
        ..PACE
    };
    let recorder = Recorder::start_with(desk.clone(), pace, wake);
    desk.wait_open();
    std::thread::sleep(Duration::from_millis(100));
    assert!(woken.lock().unwrap().is_empty());
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        desk.say(&voice(0.005));
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    let count = woken.lock().unwrap().len();
    assert!((3..=18).contains(&count), "{count}");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(woken.lock().unwrap().len(), count);
    drop(recorder);
}

#[test]
fn wake_may_ask_for_the_state() {
    let desk = Desk::default();
    let recorder: Arc<Mutex<Option<Recorder>>> = Arc::default();
    let seen = Arc::new(Mutex::new(Recording::Opening));
    let (its_recorder, its_seen) = (recorder.clone(), seen.clone());
    let wake = Arc::new(move || {
        if let Some(recorder) = &*its_recorder.lock().unwrap() {
            *its_seen.lock().unwrap() = recorder.state();
        }
    });
    *recorder.lock().unwrap() = Some(Recorder::start_with(desk.clone(), PACE, wake));
    desk.wait_open();
    desk.say(&voice(0.5));
    until("seen", || *seen.lock().unwrap() != Recording::Opening);
    recorder.lock().unwrap().take();
    desk.wait_closed();
}

#[test]
fn recorders_can_be_shared() {
    fn check<T: Send + Sync>() {}
    check::<Recorder>();
}

/// Records two seconds with the real microphone, which may ask for permission:
/// `cargo test real_microphone -- --ignored --nocapture`
#[test]
#[ignore = "listens to the real microphone"]
fn real_microphone() {
    let woken = Arc::new(AtomicUsize::new(0));
    let its = woken.clone();
    let called = Instant::now();
    let recorder = Recorder::start(Arc::new(move || {
        its.fetch_add(1, Ordering::Relaxed);
    }));
    println!("start() took {:?}", called.elapsed());
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(250));
        let since = recorder.since().map(|s| seconds_between(called, s) * 1e3);
        println!("{:?}, since {since:?} ms", recorder.state());
    }
    println!("woken {} times", woken.load(Ordering::Relaxed));
    let stopped = Instant::now();
    let sound = recorder.stop();
    println!("stop() took {:?}", stopped.elapsed());
    let sound = sound.unwrap();
    println!("{} samples, peak {}", sound.len(), peak(&sound));
}
