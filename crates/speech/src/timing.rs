//! Placing words where they sound.
//!
//! The engine says roughly when each word was recognised, not when it begins and ends. The
//! recording itself shows where the voice sets in after a pause and where it stops.

use crate::{RATE, Word};
use std::ops::Range;

/// Seconds measured at once.
const FRAME: f64 = 0.01;
/// Quiet for less long than this can be part of a word, such as before the p in "stop".
const GAP: f64 = 0.2;
/// Sound shorter than this is a click.
const CLICK: f64 = 0.03;
/// How far a word is moved at most to the point where the voice sets in.
const REACH: f64 = 0.4;
/// The same for a word recognised in a pause, before the voice that says it.
const EARLY: f64 = 0.8;
/// Longest a word can last: what follows is some other sound.
const LONGEST: f64 = 3.0;
const SHORTEST: f64 = 0.03;

/// Where a recording is loud and where it is quiet, in seconds.
pub struct Loudness {
    sounds: Vec<Range<f64>>,
    pauses: Vec<Range<f64>>,
}

impl Loudness {
    pub fn of(samples: &[f32]) -> Loudness {
        let length = samples.len() as f64 / RATE as f64;
        let frame = (FRAME * RATE as f64) as usize;
        let levels: Vec<f32> = samples.chunks(frame).map(level).collect();

        // The voice is as loud as the loudest ten seconds, the room as the quietest tenth.
        let voice = levels
            .chunks(1000)
            .map(|c| percentile(c, 0.95))
            .fold(f32::MIN, f32::max);
        let room = percentile(&levels, 0.1);
        // Without a clear difference between voice and room, the quiet parts are not reliable.
        let limit = (voice - 38.0).max(room + 8.0).min(voice - 22.0);

        let mut sounds: Vec<Range<f64>> = vec![];
        for (i, _) in levels.iter().enumerate().filter(|(_, l)| **l > limit) {
            let (start, end) = (i as f64 * FRAME, ((i + 1) as f64 * FRAME).min(length));
            match sounds.last_mut() {
                Some(last) if start - last.end < 1.5 * FRAME => last.end = end,
                _ => sounds.push(start..end),
            }
        }
        sounds.retain(|s| s.end - s.start >= CLICK);
        sounds.dedup_by(|next, last| {
            let close = next.start - last.end < GAP;
            if close {
                last.end = next.end;
            }
            close
        });

        let mut pauses = vec![];
        let mut end = 0.0;
        for s in &sounds {
            pauses.push(end..s.start);
            end = s.end;
        }
        pauses.push(end..length);
        pauses.retain(|p| p.end > p.start);
        Loudness { sounds, pauses }
    }

    pub fn pauses(&self) -> &[Range<f64>] {
        &self.pauses
    }

    /// Which sound a word that begins at about `t` belongs to.
    fn sound_at(&self, t: f64) -> Option<usize> {
        // Being early is more likely than being late by as much.
        let away = |s: &Range<f64>| ((s.start - t) * REACH / EARLY).max(t - s.end).max(0.0);
        let nearest = (0..self.sounds.len())
            .min_by(|a, b| away(&self.sounds[*a]).total_cmp(&away(&self.sounds[*b])))?;
        (away(&self.sounds[nearest]) <= REACH).then_some(nearest)
    }
}

/// In decibels, 0 being the loudest there is.
pub fn level(samples: &[f32]) -> f32 {
    let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32;
    10.0 * power.max(1e-12).log10()
}

fn percentile(levels: &[f32], share: f32) -> f32 {
    let mut sorted = levels.to_vec();
    sorted.sort_by(f32::total_cmp);
    sorted
        .get((sorted.len().saturating_sub(1) as f32 * share) as usize)
        .copied()
        .unwrap_or(f32::MIN)
}

/// Makes whole words with their punctuation of what the engine wrote.
pub fn whole_words(words: Vec<Word>) -> Vec<Word> {
    let mut whole: Vec<Word> = vec![];
    let mut opening = String::new();
    for mut word in words {
        word.text = word.text.trim().to_string();
        if word.text.is_empty() {
            continue;
        }
        if !word.text.chars().any(char::is_alphanumeric)
            && !word.text.chars().any(|c| "&%+=@#$€£".contains(c))
        {
            match whole.last_mut() {
                Some(last) if !"¿¡“«(".contains(&word.text) => last.text += &word.text,
                _ => opening += &word.text,
            }
            continue;
        }
        word.text.insert_str(0, &std::mem::take(&mut opening));
        whole.push(word);
    }
    whole
}

/// Moves words to where they sound, within a recording of `length` seconds.
pub fn place(words: &mut [Word], loudness: &Loudness, length: f64) {
    let mut last_sound = None;
    let mut sounds = vec![];
    for word in words.iter_mut() {
        let sound = loudness.sound_at(word.start);
        if let Some(i) = sound {
            let s = &loudness.sounds[i];
            let first = last_sound.is_none_or(|last| last < i);
            if word.start < s.start || first && word.start - s.start <= REACH {
                word.start = s.start;
            } else if word.start >= s.end {
                word.start = (s.end - 0.1).max(s.start);
            }
            last_sound = Some(i);
        }
        sounds.push(sound);
    }

    // In order, and leaving room for each word at the end of the recording.
    let shortest = SHORTEST.min(length / words.len().max(1) as f64);
    let mut least = 0.0;
    for word in words.iter_mut() {
        word.start = word.start.max(least);
        least = word.start + shortest;
    }
    let mut most = length;
    for word in words.iter_mut().rev() {
        word.start = word.start.min(most - shortest).max(0.0);
        most = word.start;
    }

    for i in 0..words.len() {
        let next = words.get(i + 1).map_or(length, |w| w.start);
        let stop = match sounds[i] {
            Some(s) if loudness.sounds[s].end > words[i].start + shortest => loudness.sounds[s].end,
            Some(_) => words[i].start + shortest,
            None => words[i].end.max(words[i].start + shortest),
        };
        words[i].end = stop.min(next).min(words[i].start + LONGEST);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone during each of `sounds`, over a faint hiss.
    fn recording(length: f64, sounds: &[Range<f64>]) -> Vec<f32> {
        (0..(length * RATE as f64) as usize)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let hiss = ((i * 7919) % 101) as f32 / 101.0 * 0.001;
                let on = sounds.iter().any(|s| s.contains(&t));
                hiss + if on {
                    (t * 1500.0).sin() as f32 * 0.3
                } else {
                    0.0
                }
            })
            .collect()
    }

    fn word(text: &str, start: f64) -> Word {
        Word {
            text: text.into(),
            start,
            end: start + 0.08,
        }
    }

    fn placed(words: &[(&str, f64)], length: f64, sounds: &[Range<f64>]) -> Vec<(f64, f64)> {
        let mut words: Vec<Word> = words.iter().map(|(t, s)| word(t, *s)).collect();
        place(
            &mut words,
            &Loudness::of(&recording(length, sounds)),
            length,
        );
        assert!(
            words.windows(2).all(|w| w[0].start <= w[1].start),
            "{words:?}"
        );
        assert!(
            words
                .iter()
                .all(|w| 0.0 <= w.start && w.start < w.end && w.end <= length),
            "{words:?}"
        );
        let round = |t: f64| (t * 100.0).round() / 100.0;
        words
            .iter()
            .map(|w| (round(w.start), round(w.end)))
            .collect()
    }

    #[test]
    fn hears_sounds_and_pauses() {
        let l = Loudness::of(&recording(4.0, &[0.5..1.0, 1.1..1.5, 2.0..2.01, 3.0..3.5]));
        let near = |found: &[Range<f64>], wanted: &[(f64, f64)]| {
            assert_eq!(found.len(), wanted.len(), "{found:?}");
            for (f, w) in found.iter().zip(wanted) {
                assert!(
                    (f.start - w.0).abs() < 0.02 && (f.end - w.1).abs() < 0.02,
                    "{found:?}"
                );
            }
        };
        near(&l.sounds, &[(0.5, 1.5), (3.0, 3.5)]);
        near(&l.pauses, &[(0.0, 0.5), (1.5, 3.0), (3.5, 4.0)]);
        assert!(Loudness::of(&[]).sounds.is_empty());
    }

    #[test]
    fn steady_noise_is_no_pause() {
        let noise: Vec<f32> = (0..32000u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 16) as f32 / 65536.0 - 0.5)
            .collect();
        assert!(Loudness::of(&noise).pauses.is_empty());
    }

    #[test]
    fn the_first_word_after_a_pause_begins_with_the_voice() {
        let sounds = [0.5..1.5, 3.0..4.0];
        let words = [("a", 0.7), ("b", 1.1), ("c", 2.9), ("d", 3.4)];
        assert_eq!(
            placed(&words, 5.0, &sounds),
            [(0.5, 1.1), (1.1, 1.5), (3.0, 3.4), (3.4, 4.0)]
        );
        // Too far in to have begun there.
        assert_eq!(placed(&[("a", 1.2)], 5.0, &sounds), [(1.2, 1.5)]);
        // Well before the voice, but after a pause.
        assert_eq!(placed(&[("a", 2.4), ("b", 3.3)], 5.0, &sounds)[0].0, 3.0);
        // Just after the voice has stopped: still its last word.
        assert_eq!(
            placed(&[("a", 0.5), ("b", 1.55)], 5.0, &sounds),
            [(0.5, 1.4), (1.4, 1.5)]
        );
    }

    #[test]
    fn odd_times_are_put_right() {
        assert_eq!(placed(&[("a", -0.3)], 1.0, &[]).len(), 1);
        placed(
            &[("a", 0.9), ("b", 0.9), ("c", 0.9), ("d", 5.0)],
            1.0,
            &[0.0..1.0],
        );
        placed(
            &[("a", 0.9), ("b", 0.2), ("c", 0.2)],
            1.0,
            &[0.1..0.3, 0.6..0.7],
        );
        placed(&[("a", 0.0); 50], 0.5, &[0.0..0.5]);
    }

    #[test]
    fn punctuation_joins_its_word() {
        let words = [
            "“", "Hello", ",", " there ", "", "...", "¿", "Tom", "&", "co", "-",
        ]
        .map(|t| word(t, 1.0));
        let text: Vec<String> = whole_words(words.into())
            .into_iter()
            .map(|w| w.text)
            .collect();
        assert_eq!(text, ["“Hello,", "there...", "¿Tom", "&", "co-"]);
        assert!(whole_words(vec![word("...", 0.0)]).is_empty());
    }
}
