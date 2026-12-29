//! Cuts what a microphone hears into the short things that are said on their own.
//!
//! No model is needed for this, so that a quiet room, talk and music cost next to nothing.

use crate::RATE;
use crate::timing::level;
use std::collections::VecDeque;
use std::f32::consts::{SQRT_2, TAU};

/// Samples looked at together: 10 ms. Times below are counted in these.
const FRAME: usize = RATE as usize / 100;
/// A pause this long ends an utterance. The gap before the t in "shoot" is up to 12.
const PAUSE: usize = 25;
/// A pause this long separates an utterance from talk before it.
const LONG_PAUSE: usize = 50;
/// Sound without a long pause for more than this is talk or music.
const LONGEST: usize = 250;
/// Fewer loud frames than this are a click or a knock.
const SHORTEST: usize = 10;
/// Kept from before the voice is loud: the first consonant often is not.
const BEFORE: usize = 20;
/// Kept from after it.
const AFTER: usize = 15;

/// Seconds of the past that tell how loud the room is are 4.
const ROOM: usize = 400;
/// How much of the past must be known before anything can stand out from it.
const WARM_UP: usize = 20;
/// Decibels above the room where a voice begins, and where it still goes on.
const BEGIN: f32 = 10.0;
const GO_ON: f32 = 6.0;
/// Decibels below its loudest where a voice is over: what follows is an echo.
const ECHO: f32 = 30.0;
/// Decibels below which nobody speaks to the microphone.
const SILENT: f32 = -55.0;
/// Hum and rumble are below this frequency, and hardly anything of a voice that matters.
const LOWEST: f32 = 150.0;

/// Something that was said on its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Utterance {
    pub samples: Vec<f32>,
    /// Where it ended, in samples from the very beginning.
    pub end: u64,
}

pub struct Utterances {
    /// What does not fill a frame yet.
    rest: Vec<f32>,
    /// Frames until now.
    count: u64,
    filter: HighPass,
    /// Levels of the last frames.
    room: VecDeque<f32>,
    /// Samples from before the frame that comes next.
    before: VecDeque<f32>,
    sound: Option<Sound>,
    /// Frames of sound since the last long pause, and frames since the last sound.
    talked: usize,
    quiet: usize,
}

/// What may become an utterance.
struct Sound {
    /// Empty once it is known to be talk.
    samples: Vec<f32>,
    /// How many of its frames are loud, and how loud the loudest is.
    loud: usize,
    peak: f32,
}

impl Utterances {
    pub fn new() -> Utterances {
        Utterances {
            rest: vec![],
            count: 0,
            filter: HighPass::new(LOWEST),
            room: VecDeque::new(),
            before: VecDeque::new(),
            sound: None,
            talked: 0,
            quiet: LONG_PAUSE,
        }
    }

    /// Samples until now.
    pub fn heard(&self) -> u64 {
        self.count * FRAME as u64 + self.rest.len() as u64
    }

    /// Listens on. Gives the utterances that are over now.
    pub fn hear(&mut self, samples: &[f32]) -> Vec<Utterance> {
        // One broken sample would stay in the filter for ever.
        let good = |s: &f32| {
            if s.is_finite() {
                s.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        };
        self.rest.extend(samples.iter().map(good));
        let rest = std::mem::take(&mut self.rest);
        let (frames, rest) = rest.as_chunks::<FRAME>();
        self.rest.extend(rest);
        frames.iter().filter_map(|f| self.frame(f)).collect()
    }

    fn frame(&mut self, frame: &[f32; FRAME]) -> Option<Utterance> {
        self.count += 1;
        let level = level(&frame.map(|s| self.filter.next(s)));
        let loud = level > self.limit();
        self.room.push_back(level);
        if self.room.len() > ROOM {
            self.room.pop_front();
        }
        if loud {
            self.talked += 1 + if self.sound.is_some() { self.quiet } else { 0 };
            self.quiet = 0;
        } else {
            self.quiet += 1;
        }
        if self.quiet >= LONG_PAUSE {
            self.talked = 0;
        }
        let done = self.go_on(frame, level, loud);
        self.before.extend(frame);
        let old = self.before.len().saturating_sub(BEFORE * FRAME);
        self.before.drain(..old);
        done
    }

    fn go_on(&mut self, frame: &[f32], level: f32, loud: bool) -> Option<Utterance> {
        if loud && self.sound.is_none() {
            self.sound = Some(Sound {
                samples: self.before.iter().copied().collect(),
                loud: 0,
                peak: level,
            });
        }
        let sound = self.sound.as_mut()?;
        sound.samples.extend(frame);
        if loud {
            sound.loud += 1;
            sound.peak = sound.peak.max(level);
        }
        let talk = self.talked > LONGEST;
        if talk {
            sound.samples.clear();
        }
        if self.quiet < PAUSE {
            return None;
        }
        let mut sound = self.sound.take()?;
        if talk || sound.loud < SHORTEST {
            return None;
        }
        let extra = (PAUSE - AFTER) * FRAME;
        sound.samples.truncate(sound.samples.len() - extra);
        Some(Utterance {
            samples: sound.samples,
            end: (self.count - self.quiet as u64) * FRAME as u64,
        })
    }

    /// The level above which a frame is part of a voice.
    fn limit(&self) -> f32 {
        if self.room.len() < WARM_UP {
            return f32::INFINITY;
        }
        // Voices have gaps, so this is the room even while somebody speaks. It is up to date soon
        // after a fan stops, and takes until the sound before is forgotten when one starts.
        let mut levels: Vec<f32> = self.room.iter().copied().collect();
        let tenth = levels.len() / 10;
        let room = *levels.select_nth_unstable_by(tenth, f32::total_cmp).1;
        match &self.sound {
            Some(sound) => (room + GO_ON).max(sound.peak - ECHO),
            None => room + BEGIN,
        }
        .max(SILENT)
    }
}

/// Takes away what is below a frequency: a second-order Butterworth filter.
struct HighPass {
    /// For the input, the same for the first and the last of three, and for the output.
    b: [f32; 2],
    a: [f32; 2],
    state: [f32; 2],
}

impl HighPass {
    fn new(frequency: f32) -> HighPass {
        let (sin, cos) = (TAU * frequency / RATE as f32).sin_cos();
        let alpha = sin / SQRT_2;
        let a0 = 1.0 + alpha;
        HighPass {
            b: [(1.0 + cos) / 2.0 / a0, -(1.0 + cos) / a0],
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            state: [0.0; 2],
        }
    }

    fn next(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.state[0];
        self.state[0] = self.b[1] * x - self.a[0] * y + self.state[1];
        self.state[1] = self.b[0] * x - self.a[1] * y;
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: usize = RATE as usize;

    /// Hiss as from a fan, at this loudness.
    fn room(seconds: f32, loud: f32) -> Vec<f32> {
        let mut seed = 1u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
        };
        (0..(seconds * RATE as f32) as usize).map(|_| next() * loud).collect()
    }

    /// Something like a voice, laid over the sound from a second on.
    fn say(sound: &mut [f32], at: f32, seconds: f32, loud: f32) {
        let from = (at * RATE as f32) as usize;
        for i in 0..(seconds * RATE as f32) as usize {
            let t = i as f32 / RATE as f32;
            let swell = 0.75 + 0.25 * (TAU * 5.0 * t).sin();
            let tone = (1..6).map(|n| (TAU * 190.0 * n as f32 * t).sin() / n as f32).sum::<f32>();
            sound[from + i] += tone * swell * loud * 0.5;
        }
    }

    /// When each utterance ended, and how long it is, in seconds. In pieces of an odd size.
    fn found(sound: &[f32]) -> Vec<(f32, f32)> {
        let mut utterances = Utterances::new();
        let found: Vec<_> = sound.chunks(543).flat_map(|c| utterances.hear(c)).collect();
        let seconds = |n: usize| (n as f32 / RATE as f32 * 100.0).round() / 100.0;
        found.iter().map(|u| (seconds(u.end as usize), seconds(u.samples.len()))).collect()
    }

    #[test]
    fn a_word_is_cut_out_with_a_little_around_it() {
        for noise in [0.0, 0.002, 0.02] {
            let mut sound = room(4.0, noise);
            say(&mut sound, 2.0, 0.5, 0.3);
            let words = found(&sound);
            assert_eq!(words.len(), 1, "{noise}");
            let (end, length) = words[0];
            assert!((end - 2.5).abs() < 0.03 && (0.75..0.95).contains(&length), "{noise}: {words:?}");
        }
    }

    #[test]
    fn it_is_known_soon_after_the_word() {
        let mut sound = room(4.0, 0.002);
        say(&mut sound, 2.0, 0.5, 0.3);
        let mut utterances = Utterances::new();
        let at = sound.chunks(160).position(|c| !utterances.hear(c).is_empty()).unwrap() as f32 / 100.0;
        assert!((2.7..2.8).contains(&at), "{at}");
    }

    #[test]
    fn two_words_with_a_pause_are_two() {
        let mut sound = room(6.0, 0.002);
        say(&mut sound, 1.0, 0.4, 0.3);
        say(&mut sound, 1.55, 0.4, 0.3);
        say(&mut sound, 3.0, 0.4, 0.3);
        assert_eq!(found(&sound).len(), 2, "the first two belong together");
    }

    #[test]
    fn talk_knocks_and_a_steady_noise_are_not_words() {
        // Ten seconds of talk with short gaps.
        let mut talk = room(14.0, 0.002);
        (0..20).for_each(|i| say(&mut talk, 1.0 + i as f32 * 0.5, 0.35, 0.3));
        assert_eq!(found(&talk), []);
        // The word that ends a sentence is part of it.
        let mut end = room(8.0, 0.002);
        say(&mut end, 1.0, 2.7, 0.3);
        say(&mut end, 4.0, 0.4, 0.3);
        assert_eq!(found(&end), []);
        let mut knocks = room(5.0, 0.002);
        [1.0, 2.0, 2.4, 3.5].iter().for_each(|at| say(&mut knocks, *at, 0.05, 0.9));
        assert_eq!(found(&knocks), []);
        // A fan that starts is at most one sound, and too long for a word.
        let mut fan = room(2.0, 0.001);
        fan.extend(room(8.0, 0.05));
        assert_eq!(found(&fan), []);
    }

    #[test]
    fn it_gets_used_to_a_fan() {
        let mut sound = room(2.0, 0.001);
        sound.extend(room(8.0, 0.02));
        say(&mut sound, 8.0, 0.5, 0.4);
        let words = found(&sound);
        assert!(words.len() == 1 && (words[0].0 - 8.5).abs() < 0.05, "{words:?}");
    }

    #[test]
    fn broken_samples_do_no_lasting_harm() {
        let mut sound = room(4.0, 0.002);
        say(&mut sound, 2.0, 0.5, 0.3);
        sound[SECOND] = f32::NAN;
        sound[SECOND + 5] = f32::INFINITY;
        assert_eq!(found(&sound).len(), 1);
    }
}
