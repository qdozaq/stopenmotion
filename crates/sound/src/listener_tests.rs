use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::ErrorKind;

use super::{KEPT, Listener, Listening, for_listening};
use crate::RATE;
use crate::input::{NO_INPUT, NOT_ALLOWED, UNPLUGGED, in_plain_words};
use crate::recorder::tests::{Desk, PACE, until, voice};
use crate::recorder::{NO_ANSWER, Pace};
use crate::tape::tests::peak;

fn listen(desk: &Desk) -> Listener {
    Listener::start_with(desk.clone(), PACE, Arc::new(|| {}))
}

fn running(listener: &Listener) -> bool {
    matches!(listener.state(), Listening::Running { .. })
}

fn failed(listener: &Listener, problem: &str) -> bool {
    listener.state() == Listening::Failed(for_listening(problem))
}

/// Takes until there are so many samples.
fn take(listener: &Listener, count: usize) -> Vec<i16> {
    let sound = Mutex::new(Vec::new());
    until("enough sound", || {
        let mut sound = sound.lock().unwrap();
        sound.extend(listener.take());
        sound.len() >= count
    });
    sound.into_inner().unwrap()
}

#[test]
fn gives_what_it_hears_once_and_without_gaps() {
    let desk = Desk::default();
    desk.lock().asking = true;
    let listener = listen(&desk);
    assert_eq!(listener.state(), Listening::Opening);
    assert_eq!(listener.take(), []);
    desk.answer();
    desk.wait_open();
    let sound = voice(1.0);
    let mut taken = Vec::new();
    for part in sound.chunks(1000) {
        desk.say(part);
        taken.extend(take(&listener, part.len()));
    }
    assert_eq!(listener.take(), []);
    // As loud as it was, not made louder as a recording is.
    let right = sound.iter().map(|v| (v * 32768.0).round() as i16);
    assert!(taken.into_iter().eq(right));
    let Listening::Running { level } = listener.state() else {
        panic!("not running");
    };
    assert!(level > 0.9 && level < 1.0, "{level}");
}

#[test]
fn goes_on_for_ever_but_keeps_only_the_last_seconds() {
    let desk = Desk::default();
    let listener = listen(&desk);
    desk.wait_open();
    let kept = (KEPT * f64::from(RATE)) as usize;
    // Longer than a recorder of this length would go on.
    for _ in 0..4 {
        desk.say(&vec![0.1; kept / 2]);
        std::thread::sleep(Duration::from_millis(20));
    }
    desk.say(&vec![0.5; kept / 2]);
    until("all has come", || {
        let tape = listener.recorder.shared.tape();
        tape.seconds() == KEPT * 2.5
    });
    let sound = listener.take();
    assert_eq!(sound.len(), kept);
    assert!(sound[..kept / 2].iter().all(|&v| v < 16000));
    assert!(sound[kept / 2..].iter().all(|&v| v > 16000));
    assert!(running(&listener));
    assert_eq!(desk.lock().open, 1);
    desk.say(&voice(0.5));
    let peak = peak(&take(&listener, RATE as usize / 2));
    assert!((peak - 0.8).abs() < 0.001, "{peak}");
}

#[test]
fn comes_back_after_a_pause_of_the_microphone() {
    let desk = Desk::default();
    let pace = Pace {
        stuck: Duration::from_millis(50),
        ..PACE
    };
    let listener = Listener::start_with(desk.clone(), pace, Arc::new(|| {}));
    // Before anything was heard, and after.
    for _ in 0..2 {
        until("problem", || failed(&listener, NO_ANSWER));
        assert_eq!(desk.lock().open, 1);
        desk.say(&voice(0.1));
        until("running", || running(&listener));
        assert_eq!(take(&listener, RATE as usize / 10).len(), 4800);
    }
}

#[test]
fn nobody_who_takes_often_makes_it_look_stuck() {
    let desk = Desk::default();
    let pace = Pace {
        stuck: Duration::from_millis(100),
        ..PACE
    };
    let listener = Listener::start_with(desk.clone(), pace, Arc::new(|| {}));
    desk.wait_open();
    desk.say(&voice(0.01));
    until("running", || running(&listener));
    for _ in 0..200 {
        desk.say(&voice(0.001));
        listener.take();
        std::thread::sleep(Duration::from_millis(1));
        assert!(running(&listener));
    }
}

#[test]
fn says_what_is_wrong() {
    let desk = Desk::default();
    desk.lock().problem = Some(NO_INPUT);
    let listener = listen(&desk);
    until("problem", || failed(&listener, NO_INPUT));

    let desk = Desk::default();
    let listener = listen(&desk);
    desk.wait_open();
    desk.say(&vec![0.0; 3 * RATE as usize]);
    until("problem", || failed(&listener, NOT_ALLOWED));
    desk.say(&voice(0.1));
    until("running", || running(&listener));
    desk.lose();
    until("problem", || failed(&listener, UNPLUGGED));
    desk.wait_closed();
}

#[test]
fn problems_are_about_listening() {
    let errors = [
        ErrorKind::DeviceBusy,
        ErrorKind::StreamInvalidated,
        ErrorKind::Other,
    ]
    .map(|kind| in_plain_words(&kind.into(), NO_INPUT));
    let known = [NO_INPUT, UNPLUGGED, NOT_ALLOWED, NO_ANSWER].map(String::from);
    for problem in errors.iter().chain(&known) {
        let told = for_listening(problem).to_lowercase();
        assert!(told.contains("start listening again"), "{told}");
        assert!(!told.contains("record"), "{told}");
    }
}

#[test]
fn closes_the_microphone_when_dropped() {
    let desk = Desk::default();
    let listener = listen(&desk);
    desk.wait_open();
    drop(listener);
    desk.wait_closed();
}

#[test]
fn wakes_when_there_is_something_to_take() {
    let desk = Desk::default();
    let woken = Arc::new(AtomicUsize::new(0));
    let its = woken.clone();
    let wake = Arc::new(move || {
        its.fetch_add(1, Ordering::Relaxed);
    });
    let listener = Listener::start_with(desk.clone(), PACE, wake);
    desk.wait_open();
    desk.say(&voice(0.1));
    until("woken", || woken.load(Ordering::Relaxed) > 0);
    listener.take();
    // Also for silence, which does not change the level.
    for _ in 0..3 {
        desk.say(&vec![0.0; 3 * RATE as usize / 10]);
        std::thread::sleep(Duration::from_millis(20));
        let before = woken.load(Ordering::Relaxed);
        desk.say(&vec![0.0; RATE as usize / 10]);
        until("woken", || woken.load(Ordering::Relaxed) > before);
    }
}

#[test]
fn listeners_can_be_shared() {
    fn check<T: Send + Sync>() {}
    check::<Listener>();
}
