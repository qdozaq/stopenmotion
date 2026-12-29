use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{Keeper, Pace};
use crate::engine::Feed;
use crate::mix::tests::{clip, sine};
use crate::output::{NO_OUTPUT, Outputs};
use crate::program::{Program, seconds_between};
use crate::{Clip, Player, Playing};

/// A computer with outputs that can be plugged in and out.
#[derive(Clone, Default)]
struct Desk(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    chosen: Option<&'static str>,
    /// The names of all that were opened.
    opened: Vec<&'static str>,
    open: usize,
    dead: bool,
    lost: Option<Box<dyn FnMut() + Send>>,
}

struct Stream {
    desk: Desk,
    stop: Arc<AtomicBool>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.desk.0.lock().unwrap().open -= 1;
    }
}

impl Outputs for Desk {
    type Stream = Stream;
    fn chosen(&self) -> Option<String> {
        self.0.lock().unwrap().chosen.map(String::from)
    }
    fn open(
        &self,
        feed: &Arc<Feed>,
        lost: impl FnMut() + Send + 'static,
    ) -> Result<Stream, String> {
        let mut state = self.0.lock().unwrap();
        let name = state.chosen.ok_or(NO_OUTPUT)?;
        state.opened.push(name);
        state.open += 1;
        state.lost = Some(Box::new(lost));
        let stop = Arc::new(AtomicBool::new(false));
        if !state.dead {
            let (feed, stop) = (feed.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    feed.beats.fetch_add(1, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
        }
        Ok(Stream {
            desk: self.clone(),
            stop,
        })
    }
}

impl Desk {
    fn with(chosen: Option<&'static str>) -> (Desk, Keeper) {
        let desk = Desk::default();
        desk.0.lock().unwrap().chosen = chosen;
        let keeper = Keeper::start_with(desk.clone(), PACE);
        (desk, keeper)
    }
    fn choose(&self, name: Option<&'static str>) {
        self.0.lock().unwrap().chosen = name;
    }
    fn wait(&self, what: &str, condition: impl Fn(&State) -> bool) {
        until(what, || condition(&self.0.lock().unwrap()));
    }
}

const PACE: Pace = Pace {
    look: Duration::from_millis(5),
    close: Duration::from_millis(100),
    retry: Duration::from_millis(20),
    stuck: Duration::from_millis(150),
};

fn until(what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(5), "never: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn tone(volume: f32, seconds: f64, looped: bool) -> Playing {
    let sound = Clip {
        volume,
        ..clip(&sine(440.0, seconds), 0.0, seconds, 0.0)
    };
    Playing {
        clips: vec![sound],
        since: Instant::now(),
        from: 0.0,
        span: (0.0, seconds),
        looped,
    }
}

#[test]
fn opens_when_needed_and_closes_after_a_while() {
    let (desk, keeper) = Desk::with(Some("speakers"));
    let silence = Playing {
        clips: vec![],
        ..tone(1.0, 1.0, true)
    };
    keeper.set(Some(Program::playing(&silence)));
    std::thread::sleep(Duration::from_millis(50));
    assert!(desk.0.lock().unwrap().opened.is_empty());
    keeper.set(Some(Program::playing(&tone(1.0, 1.0, true))));
    desk.wait("open", |s| s.open == 1);
    std::thread::sleep(Duration::from_millis(200));
    desk.wait("still open", |s| s.open == 1 && s.opened.len() == 1);
    keeper.set(None);
    let stopped = Instant::now();
    desk.wait("closed", |s| s.open == 0);
    assert!(stopped.elapsed() > Duration::from_millis(80));
    keeper.set(Some(Program::playing(&tone(1.0, 1.0, true))));
    desk.wait("open again", |s| s.open == 1);
    drop(keeper);
    desk.wait("closed for good", |s| s.open == 0);
}

#[test]
fn follows_the_user_to_another_output() {
    let (desk, keeper) = Desk::with(Some("speakers"));
    keeper.set(Some(Program::playing(&tone(1.0, 1.0, true))));
    desk.wait("open", |s| s.open == 1);
    desk.choose(Some("headphones"));
    desk.wait("moved", |s| {
        s.opened == ["speakers", "headphones"] && s.open == 1
    });
    // Reported by the sound system.
    desk.0.lock().unwrap().lost.as_mut().unwrap()();
    desk.wait("opened again", |s| s.opened.len() == 3 && s.open == 1);
    assert_eq!(keeper.problem(), None);
}

#[test]
fn says_when_there_is_no_output() {
    let (desk, keeper) = Desk::with(None);
    assert_eq!(keeper.problem(), None);
    keeper.set(Some(Program::playing(&tone(1.0, 1.0, true))));
    until("problem", || keeper.problem().as_deref() == Some(NO_OUTPUT));
    desk.choose(Some("headphones"));
    desk.wait("open", |s| s.open == 1);
    until("no problem", || keeper.problem().is_none());
    desk.choose(None);
    desk.wait("closed", |s| s.open == 0);
    until("problem", || keeper.problem().is_some());
    // Also goes away when nothing is played.
    keeper.set(None);
    desk.choose(Some("speakers"));
    until("no problem", || keeper.problem().is_none());
}

#[test]
fn opens_a_stuck_output_again() {
    let (desk, keeper) = Desk::with(Some("speakers"));
    desk.0.lock().unwrap().dead = true;
    keeper.set(Some(Program::playing(&tone(1.0, 1.0, true))));
    until("problem", || keeper.problem().is_some());
    desk.0.lock().unwrap().dead = false;
    until("no problem", || keeper.problem().is_none());
    assert!(desk.0.lock().unwrap().opened.len() >= 2);
}

#[test]
fn old_programs_are_freed() {
    let (_desk, keeper) = Desk::with(Some("speakers"));
    let playing = tone(1.0, 1.0, true);
    for _ in 0..100 {
        keeper.set(Some(Program::playing(&playing)));
    }
    let samples = &playing.clips[0].samples;
    until("only the last one", || Arc::strong_count(samples) == 2);
    keeper.set(None);
    until("none", || Arc::strong_count(samples) == 1);
}

#[test]
fn silent_players_do_nothing() {
    let player = Player::new(true);
    let playing = tone(1.0, 1.0, true);
    player.play(playing.clone());
    player.blip(playing.clips, 0.0, 0.1);
    player.stop();
    assert!(player.keeper.is_none());
    assert_eq!(player.problem(), None);
}

#[test]
fn players_can_be_shared() {
    fn check<T: Send + Sync>() {}
    check::<Player>();
}

/// Plays half a second very quietly on the real sound card and tells how well it keeps time:
/// `cargo test real_sound_card -- --ignored --nocapture`
#[test]
#[ignore = "makes a sound"]
fn real_sound_card() {
    let player = Player::new(false);
    let feed = &player.keeper.as_ref().unwrap().shared.feed;
    feed.timings.lock().unwrap().reserve(10_000);
    let playing = tone(0.01, 0.5, false);
    let since = playing.since;
    let called = Instant::now();
    player.play(playing.clone());
    println!("play() took {:?}", called.elapsed());
    for _ in 0..7 {
        std::thread::sleep(Duration::from_millis(100));
        // As after an edit.
        player.play(playing.clone());
    }
    assert_eq!(player.problem(), None);
    let timings = std::mem::take(&mut *feed.timings.lock().unwrap());
    assert!(!timings.is_empty());
    let ms = |name: &str, values: Vec<f64>| {
        let min = values.iter().copied().fold(f64::INFINITY, f64::min) * 1e3;
        let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max) * 1e3;
        let mean = values.iter().sum::<f64>() / values.len() as f64 * 1e3;
        println!("{name}: {min:.3} to {max:.3}, mean {mean:.3} ms");
    };
    println!(
        "{} callbacks of {} samples, the first {:.0} ms after play()",
        timings.len(),
        timings[0].samples,
        seconds_between(since, timings[0].now) * 1e3
    );
    ms(
        "clock ahead of sound",
        timings.iter().filter_map(|t| t.behind).collect(),
    );
    ms(
        "callback until heard",
        timings
            .iter()
            .map(|t| seconds_between(t.now, t.heard))
            .collect(),
    );
    let delay =
        |t: &super::super::engine::tests::Timing| t.stamp.playback.duration_since(t.stamp.callback);
    ms(
        "delay reported by cpal",
        timings.iter().map(|t| delay(t).as_secs_f64()).collect(),
    );
    // How far cpal's callback stamp is ahead of the time when the callback runs.
    let zero = &timings[0];
    ms(
        "jitter of the callback",
        timings
            .iter()
            .map(|t| {
                seconds_between(zero.now, t.now)
                    - (t.stamp.callback.as_nanos() as f64 - zero.stamp.callback.as_nanos() as f64)
                        * 1e-9
            })
            .collect(),
    );
}
