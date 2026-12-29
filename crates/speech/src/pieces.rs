//! Dividing a long recording into pieces the engine takes well, and joining their words.

use crate::timing::Loudness;
use crate::{RATE, Word};
use std::ops::Range;

/// Seconds. The models are made for sentences, up to about this long.
const LONGEST: f64 = 30.0;
/// A piece is not cut before this, so that the model has context.
const SHORTEST: f64 = 10.0;
/// Pauses shorter than this may be inside a word.
const PAUSE: f64 = 0.3;
/// Where there is no pause to cut at, neighbouring pieces share this much.
const OVERLAP: f64 = 4.0;

/// The pieces in samples. Neighbours meet in a pause, or else overlap.
pub fn pieces(samples: usize, loudness: &Loudness) -> Vec<Range<usize>> {
    let length = samples as f64 / RATE as f64;
    let mut pieces = vec![];
    let mut start = 0.0;
    while length - start > LONGEST {
        let window = start + SHORTEST..start + LONGEST;
        let pause = (loudness.pauses().iter())
            .filter(|p| p.end - p.start >= PAUSE)
            // A long pause can reach out of the window: only the part inside counts.
            .map(|p| p.start.max(window.start)..p.end.min(window.end))
            .filter(|p| p.end - p.start >= PAUSE / 2.0)
            .max_by(|a, b| (a.end - a.start).total_cmp(&(b.end - b.start)));
        let (end, next) = match pause {
            Some(p) => ((p.start + p.end) / 2.0, (p.start + p.end) / 2.0),
            None => (window.end, window.end - OVERLAP),
        };
        pieces.push(start..end);
        start = next;
    }
    pieces.push(start..length);
    let sample = |t: f64| ((t * RATE as f64) as usize).min(samples);
    pieces
        .into_iter()
        .map(|p| sample(p.start)..sample(p.end))
        .collect()
}

/// Adds the words of a piece to those of the pieces before it. Words in `overlap`, the seconds
/// both cover, were found twice, and those at its edges may be cut off.
pub fn join(words: &mut Vec<Word>, mut next: Vec<Word>, overlap: Range<f64>) {
    if overlap.end > overlap.start {
        let middle = (overlap.start + overlap.end) / 2.0;
        // Go over at a word both found, best near the middle.
        let mut best: Option<(f64, usize, usize)> = None;
        for (i, a) in words
            .iter()
            .enumerate()
            .skip_while(|(_, a)| a.start < overlap.start - 0.5)
        {
            for (j, b) in next
                .iter()
                .enumerate()
                .take_while(|(_, b)| b.start < overlap.end + 0.5)
            {
                let apart = (a.start - b.start).abs();
                let cost = apart + 0.1 * (b.start - middle).abs();
                if apart < 0.4 && same(&a.text, &b.text) && best.is_none_or(|(c, ..)| cost < c) {
                    best = Some((cost, i, j));
                }
            }
        }
        match best {
            Some((_, i, j)) => {
                words.truncate(i);
                next.drain(..j);
            }
            None => {
                words.retain(|w| w.start < middle);
                next.retain(|w| w.start >= middle);
            }
        }
    }
    words.append(&mut next);
}

fn same(a: &str, b: &str) -> bool {
    let plain = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    plain(a) == plain(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loudness(length: f64, silences: &[Range<f64>]) -> (usize, Loudness) {
        let samples: Vec<f32> = (0..(length * RATE as f64) as usize)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let quiet = silences.iter().any(|s| s.contains(&t));
                if quiet {
                    0.0
                } else {
                    (t * 1500.0).sin() as f32 * 0.3
                }
            })
            .collect();
        (samples.len(), Loudness::of(&samples))
    }

    fn seconds(pieces: Vec<Range<usize>>) -> Vec<(f64, f64)> {
        let s = |n: usize| (n as f64 / RATE as f64 * 10.0).round() / 10.0;
        pieces.into_iter().map(|p| (s(p.start), s(p.end))).collect()
    }

    fn words(list: &str, from: f64) -> Vec<Word> {
        let word = |(i, text): (usize, &str)| {
            let start = from + i as f64 * 0.5;
            Word {
                text: text.into(),
                start,
                end: start + 0.4,
            }
        };
        list.split(' ')
            .enumerate()
            .filter(|(_, t)| *t != "_")
            .map(word)
            .collect()
    }

    fn text(words: &[Word]) -> String {
        words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_short_recording_is_one_piece() {
        let (n, l) = loudness(12.0, &[5.0..6.0]);
        assert_eq!(seconds(pieces(n, &l)), [(0.0, 12.0)]);
    }

    #[test]
    fn cuts_in_the_middle_of_the_longest_pause() {
        let (n, l) = loudness(50.0, &[5.0..9.0, 14.0..14.6, 20.0..21.0, 31.0..33.0]);
        assert_eq!(seconds(pieces(n, &l)), [(0.0, 20.5), (20.5, 50.0)]);
    }

    #[test]
    fn overlaps_where_nobody_pauses() {
        let (n, l) = loudness(70.0, &[]);
        assert_eq!(
            seconds(pieces(n, &l)),
            [(0.0, 30.0), (26.0, 56.0), (52.0, 70.0)]
        );
    }

    #[test]
    fn a_long_silence_is_divided_too() {
        let (n, l) = loudness(100.0, &[10.0..90.0]);
        let pieces = pieces(n, &l);
        assert!(
            pieces.iter().all(|p| p.len() <= 30 * RATE as usize),
            "{pieces:?}"
        );
        assert!(pieces.windows(2).all(|p| p[0].end == p[1].start));
        assert_eq!((pieces[0].start, pieces.last().unwrap().end), (0, n));
    }

    #[test]
    fn joins_at_a_word_both_found() {
        let mut a = words("we went to the big old hou", 24.0);
        join(
            &mut a,
            words("to the big, old house again.", 25.1),
            25.0..27.4,
        );
        assert_eq!(text(&a), "we went to the big, old house again.");
        assert!(a.is_sorted_by(|x, y| x.start <= y.start));
    }

    #[test]
    fn a_repeated_word_is_not_lost() {
        let mut a = words("no no no no", 25.0);
        join(&mut a, words("no no no yes", 25.6), 25.5..27.0);
        assert_eq!(text(&a), "no no no no yes");
    }

    #[test]
    fn without_a_common_word_each_keeps_its_half() {
        let mut a = words("one two three for", 25.0);
        join(&mut a, words("free four five", 26.0), 25.5..27.0);
        assert_eq!(
            text(&a),
            "one two four five".replace("two four", "two three four")
        );
        let mut a = words("one two", 25.0);
        join(&mut a, words("three", 27.0), 26.0..26.0);
        assert_eq!(text(&a), "one two three");
    }
}
