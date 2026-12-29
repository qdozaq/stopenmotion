use std::sync::Arc;
use std::time::{Duration, Instant};

use cpal::OutputStreamTimestamp;

use super::{BLOCK, Engine, Feed};
use crate::mix::tests::{assert_close, biggest_step, clip, sine, slope};
use crate::program::Program;
use crate::{Clip, Playing, RATE, render};

/// What a callback of the real sound card was like.
pub struct Timing {
    pub now: Instant,
    pub heard: Instant,
    pub stamp: OutputStreamTimestamp,
    pub samples: usize,
    /// Seconds that the clock is ahead of the sound.
    pub behind: Option<f64>,
}

impl Feed {
    pub fn note(
        &self,
        engine: &Engine,
        now: Instant,
        heard: Instant,
        stamp: &OutputStreamTimestamp,
        samples: usize,
    ) {
        if let Ok(mut timings) = self.timings.try_lock() {
            timings.push(Timing {
                now,
                heard,
                stamp: *stamp,
                samples,
                behind: engine.behind(heard),
            });
        }
    }
}

/// A sound card that exists only on paper.
struct Card {
    feed: Feed,
    engine: Engine,
    start: Instant,
    /// Samples played.
    played: usize,
    /// Seconds that its clock is ahead.
    off: f64,
}

const BUFFER: usize = 480;

impl Card {
    fn new() -> Card {
        Card {
            feed: Feed::default(),
            engine: Engine::new(RATE),
            start: Instant::now() + Duration::from_secs(100),
            played: 0,
            off: 0.0,
        }
    }
    fn instant(&self, seconds: f64) -> Instant {
        self.start + Duration::from_secs_f64(seconds)
    }
    fn set(&self, program: Program) {
        self.feed.set(Some(Arc::new(program)));
    }
    fn play(&mut self, seconds: f64) -> Vec<f32> {
        let mut out = vec![9.0; (seconds * 48000.0).round() as usize];
        for buffer in out.chunks_mut(BUFFER) {
            let heard = self.instant(self.played as f64 / 48000.0 + self.off);
            self.engine.begin(&self.feed, heard);
            for part in buffer.chunks_mut(BLOCK) {
                self.engine.fill(part);
            }
            self.played += buffer.len();
        }
        out
    }
}

fn playing(card: &Card, clips: Vec<Clip>, from: f64, span: (f64, f64), looped: bool) -> Playing {
    Playing {
        clips,
        since: card.start,
        from,
        span,
        looped,
    }
}

fn rendered(clips: &[Clip], at: f64, seconds: f64) -> Vec<f32> {
    let mut out = vec![0.0; (seconds * 48000.0).round() as usize];
    render(clips, at, RATE, &mut out);
    out
}

#[test]
fn follows_the_clock_and_ends_with_the_span() {
    let mut card = Card::new();
    let clips = vec![clip(&sine(440.0, 3.0), 0.0, 3.0, 0.0)];
    card.set(Program::playing(&playing(
        &card,
        clips.clone(),
        0.5,
        (0.0, 1.0),
        false,
    )));
    let out = card.play(0.7);
    assert_close(&out[200..23500], &rendered(&clips, 0.5, 0.7)[200..23500]);
    assert!(out[24000..].iter().all(|&v| v == 0.0));
    assert!(biggest_step(&out) < slope(440.0, RATE));
}

#[test]
fn waits_for_an_instant_to_come() {
    let mut card = Card::new();
    let clips = vec![clip(&sine(440.0, 3.0), 0.0, 3.0, 0.0)];
    let mut later = playing(&card, clips, 0.0, (0.0, 1.0), true);
    later.since = card.instant(0.1);
    card.set(Program::playing(&later));
    let out = card.play(0.2);
    assert!(out[..4800].iter().all(|&v| v == 0.0));
    assert!(out[5000..].iter().any(|&v| v > 0.4));
}

#[test]
fn looping_is_the_same_as_modulo() {
    let mut card = Card::new();
    let samples = sine(97.0, 3.0);
    let clips = vec![clip(&samples, 0.0, 0.4, 0.0), clip(&samples, 0.5, 3.0, 0.7)];
    // Not a whole number of samples.
    let span = (0.2, 0.2 + 7.0 / 24.0 + 0.00001);
    let mut looped = playing(&card, clips.clone(), 0.3, span, true);
    card.set(Program::playing(&looped));
    let out = card.play(5.0);
    // Away from the edges, where it fades.
    let mut compared = 0;
    for (i, &heard) in out.iter().enumerate().skip(200) {
        let at = span.0 + (0.1 + i as f64 / 48000.0) % (span.1 - span.0);
        if at < span.0 + 0.004 || at > span.1 - 0.004 {
            continue;
        }
        let mut expected = [0.0];
        render(&clips, at, RATE, &mut expected);
        assert!(
            (heard - expected[0]).abs() < 2e-4,
            "{i}: {heard} {}",
            expected[0]
        );
        compared += 1;
    }
    assert!(compared > 200_000);
    assert!(biggest_step(&out) < slope(97.0, RATE));

    // Started long ago.
    looped.since = card.start - Duration::from_secs(50);
    let mut late = Card::new();
    late.start = card.start;
    late.set(Program::playing(&looped));
    let out = late.play(0.05);
    let at = span.0 + 50.1 % (span.1 - span.0);
    assert_close(&out[200..], &rendered(&clips, at, 0.05)[200..]);
}

#[test]
fn what_goes_on_across_the_loop_does_not_dip() {
    let mut card = Card::new();
    let samples: Arc<[i16]> = vec![16384; 96000].into();
    let ambience = Clip {
        loop_end: Some(0.5),
        ..clip(&samples, 0.0, 9.0, 0.0)
    };
    card.set(Program::playing(&playing(
        &card,
        vec![ambience],
        0.0,
        (0.0, 1.0),
        true,
    )));
    let out = card.play(3.5);
    assert!(out[200..].iter().all(|&v| v == 0.5));
}

#[test]
fn playing_the_same_again_changes_nothing() {
    let clips = vec![clip(&sine(440.0, 3.0), 0.0, 2.0, 0.0)];
    let run = |again: bool| {
        let mut card = Card::new();
        // The sound card runs a little beside the clock.
        let mut out = Vec::new();
        for i in 0..30 {
            if again || i == 0 {
                let looped = playing(&card, clips.clone(), 0.0, (0.0, 0.31), true);
                card.set(Program::playing(&looped));
            }
            out.extend(card.play(0.03));
            card.off += 0.0005;
        }
        out
    };
    assert_close(&run(true), &run(false));
}

#[test]
fn an_edit_is_smooth_and_leaves_the_rest_alone() {
    let mut card = Card::new();
    let samples = sine(440.0, 3.0);
    let one = vec![clip(&samples, 0.0, 2.0, 0.0)];
    card.set(Program::playing(&playing(
        &card,
        one.clone(),
        0.0,
        (0.0, 2.0),
        false,
    )));
    let mut out = card.play(0.2);
    // A cut that is not heard, and another clip later on.
    let two = vec![
        clip(&samples, 0.0, 0.25, 0.0),
        clip(&samples, 0.25, 2.0, 0.25),
        clip(&samples, 0.4, 2.0, 1.0),
    ];
    card.set(Program::playing(&playing(
        &card,
        two.clone(),
        0.0,
        (0.0, 2.0),
        false,
    )));
    out.extend(card.play(0.4));
    assert_close(&out[200..], &rendered(&two, 0.0, 0.6)[200..]);
    // Moved elsewhere, and stopped.
    let mut moved = playing(&card, one, 0.0, (0.0, 2.0), false);
    moved.from = 0.3333;
    card.set(Program::playing(&moved));
    out.extend(card.play(0.1));
    card.feed.set(None);
    let end = card.play(0.1);
    assert!(end[200..].iter().all(|&v| v == 0.0));
    out.extend(end);
    // Up to two waves at a time.
    assert!(biggest_step(&out) < 2.0 * slope(440.0, RATE));
}

#[test]
fn jumps_back_in_step_only_when_far_off() {
    let mut card = Card::new();
    let clips = vec![clip(&sine(440.0, 9.0), 0.0, 9.0, 0.0)];
    card.set(Program::playing(&playing(
        &card,
        clips.clone(),
        0.0,
        (0.0, 9.0),
        false,
    )));
    let mut out = card.play(0.5);
    card.off = 0.02;
    out.extend(card.play(0.5));
    assert_close(&out[200..], &rendered(&clips, 0.0, 1.0)[200..]);
    // As after sleep: the clock went on without the sound card.
    card.off = 3.0;
    let jump = card.play(0.5);
    assert_close(&jump[200..], &rendered(&clips, 4.0, 0.5)[200..]);
    out.extend(jump);
    // And back.
    card.off = 2.9;
    let jump = card.play(0.5);
    assert_close(&jump[200..], &rendered(&clips, 4.4, 0.5)[200..]);
    out.extend(jump);
    assert!(biggest_step(&out) < slope(440.0, RATE) * 1.5);
    assert_eq!(
        card.engine
            .behind(card.instant(card.played as f64 / 48000.0 + 2.9))
            .map(|b| b.abs() < 1e-6),
        Some(true)
    );
}

#[test]
fn a_blip_is_whole_however_late_the_sound_card_is() {
    let mut card = Card::new();
    let clips = vec![clip(&sine(440.0, 3.0), 0.0, 3.0, 0.0)];
    let asked = card.start - Duration::from_millis(700);
    card.set(Program::blip(&clips, 1.0, 0.1, asked));
    let out = card.play(0.2);
    assert_close(&out[200..4600], &rendered(&clips, 1.0, 0.1)[200..4600]);
    assert!(out[4800..].iter().all(|&v| v == 0.0));
    assert!(biggest_step(&out) < slope(440.0, RATE));
    // Too late.
    let mut card = Card::new();
    card.set(Program::blip(
        &clips,
        1.0,
        0.1,
        card.start - Duration::from_secs(60),
    ));
    assert!(card.play(0.2).iter().all(|&v| v == 0.0));
}

#[test]
fn knows_when_the_sound_card_is_needed() {
    let card = Card::new();
    let clips = vec![clip(&sine(440.0, 1.0), 1.0, 9.0, 0.0)];
    let needed = |p: &Playing, seconds| Program::playing(p).is_needed(card.instant(seconds));
    let once = playing(&card, clips.clone(), 0.0, (0.0, 5.0), false);
    assert!(needed(&once, 0.0) && needed(&once, 1.9) && !needed(&once, 2.1));
    let looped = playing(&card, clips.clone(), 0.0, (0.0, 5.0), true);
    assert!(needed(&looped, 1000.0));
    let elsewhere = playing(&card, clips.clone(), 0.0, (3.0, 5.0), true);
    assert!(!needed(&elsewhere, 0.0));
    assert!(!needed(&playing(&card, vec![], 0.0, (0.0, 5.0), true), 0.0));
    let blip = Program::blip(&clips, 1.0, 0.1, card.start);
    assert!(blip.is_needed(card.instant(0.5)) && !blip.is_needed(card.instant(4.0)));
}

#[test]
fn nonsense_is_silent() {
    let clips = vec![clip(&sine(440.0, 1.0), 0.0, 1.0, 0.0)];
    let nan = f64::NAN;
    for (from, span) in [
        (nan, (0.0, 1.0)),
        (0.0, (nan, 1.0)),
        (0.0, (0.0, nan)),
        (0.0, (0.0, f64::INFINITY)),
        (0.0, (1.0, 0.0)),
        (0.0, (0.0, 0.0)),
    ] {
        for looped in [false, true] {
            let mut card = Card::new();
            card.set(Program::playing(&playing(
                &card,
                clips.clone(),
                from,
                span,
                looped,
            )));
            assert!(card.play(0.1).iter().all(|&v| v == 0.0));
        }
    }
    // Ends, whatever it sounds like.
    let mut card = Card::new();
    card.set(Program::playing(&playing(
        &card,
        clips.clone(),
        0.0,
        (0.0, 1e-9),
        true,
    )));
    card.play(0.1);
    for seconds in [nan, -1.0, 0.0, f64::INFINITY] {
        card.set(Program::blip(&clips, 0.0, seconds, card.start));
        card.play(0.1);
    }
}
