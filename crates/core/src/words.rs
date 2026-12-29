//! Words in the film: title cards, which are pictures made of words, and words over pictures.

use crate::{Frame, Kind, Overlay, Pictures, Project};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Font {
    /// A clean sans.
    #[default]
    Plain,
    /// A serif, as in a novel.
    Book,
    Typewriter,
    /// Friendly handwriting.
    Hand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Top,
    #[default]
    Middle,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct Words {
    /// May have line breaks.
    pub text: String,
    pub font: Font,
    pub place: Place,
    /// Height of a line as a fraction of the film's height, 0.02 to 0.5. In films narrower than
    /// 4:3 it is a fraction of three quarters of the width, or few words would fit on a line.
    pub size: f32,
    pub color: [u8; 3],
    /// A colour behind it that covers the whole picture: a title card. None = over the picture.
    pub card: Option<[u8; 3]>,
    /// Which card it is, so that two next to each other that say the same stay two.
    #[serde(skip_serializing_if = "is_zero")]
    pub id: u64,
}

fn is_zero(id: &u64) -> bool {
    *id == 0
}

impl Default for Words {
    fn default() -> Words {
        Words {
            text: String::new(),
            font: Font::default(),
            place: Place::default(),
            size: 0.12,
            color: [255; 3],
            card: None,
            id: 0,
        }
    }
}

const LONGEST_TEXT: usize = 2000;

impl Words {
    pub fn sanitize(&mut self) {
        self.size = if self.size.is_finite() { self.size.clamp(0.02, 0.5) } else { 0.12 };
        if let Some((at, _)) = self.text.char_indices().nth(LONGEST_TEXT) {
            self.text.truncate(at);
        }
    }

    /// The first line, for a list.
    pub fn title(&self) -> &str {
        self.text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Empty")
    }
}

impl Project {
    /// Puts a title card before frame `at`, for `frames` frames. `file` is a picture of its colour,
    /// for programs that do not know about words. In front of the whole film, everything else
    /// moves along, so that sounds and paths stay with their pictures; the camera stays where it
    /// is among the pictures. Returns the first frame of the card.
    pub fn add_card(&mut self, at: usize, words: Words, file: &str, frames: usize) -> usize {
        let at = at.min(self.frames.len());
        let frames = frames.clamp(1, crate::holds::MAX_HOLD);
        let after = at == self.frames.len();
        let live = self.live_at;
        let pictures: Pictures = self.angle_ids().map(|a| (a, file.to_owned())).collect();
        self.insert_shots(at, vec![pictures; frames]);
        let words = Words { id: self.new_id(), ..words };
        for frame in &mut self.frames[at..at + frames] {
            frame.words = Some(words.clone());
        }
        // Pictures go on being taken in front of the credits, not after them.
        self.live_at = if after { live } else { self.live_at };
        if at == 0 && !after {
            self.shift_clips(frames as i64);
        }
        at
    }

    /// Moves all that goes along with the pictures.
    pub fn shift_clips(&mut self, by: i64) {
        self.overlays.iter_mut().for_each(|o| o.start += by);
        self.guides.iter_mut().for_each(|g| g.start += by);
    }

    /// As [`remove`](Project::remove), but when a title at the start goes, all moves back again.
    pub fn delete(&mut self, from: usize, to: usize) {
        let titles = self.frames.iter().take_while(|f| f.words.is_some()).count();
        self.remove(from, to);
        let left = self.frames.iter().take_while(|f| f.words.is_some()).count();
        if left < titles && from < titles {
            self.shift_clips(left as i64 - titles as i64);
        }
    }

    /// What the film is called: its name, or as long as nobody has given it one, its title.
    pub fn shown_name(&self) -> &str {
        let title = self.frames.first().and_then(|f| f.words.as_ref()).map(Words::title);
        title.filter(|t| self.name.starts_with("Untitled") && *t != "Empty").unwrap_or(&self.name)
    }

    /// Changes the words of the card that is up at a frame.
    pub fn set_card(&mut self, index: usize, words: Words, file: &str) {
        let (first, last) = self.held(index);
        let id = self.frames[first].words.as_ref().map_or(0, |w| w.id);
        let words = Words { id, ..words };
        let pictures: Pictures = self.angle_ids().map(|a| (a, file.to_owned())).collect();
        for frame in &mut self.frames[first..=last] {
            let (id, pin) = (frame.id, frame.pin.take());
            *frame = Frame { pin, words: Some(words.clone()), ..Frame::new(id, pictures.clone()) };
        }
    }

    /// Puts words over the pictures from frame `start` on. Returns the id of the clip.
    pub fn add_words(&mut self, words: Words, start: i64, frames: i64) -> u64 {
        let id = self.new_id();
        self.add_overlay(Overlay {
            id,
            kind: Kind::Text,
            name: "Words".into(),
            count: 1,
            looped: true,
            length: Some(frames.max(1)),
            start,
            words: Some(words),
            ..Default::default()
        });
        id
    }

    /// Puts what is said over the pictures as it is said, in phrases short enough to read. `said`
    /// has each word with when it starts and ends, in frames of the film. All in one row.
    /// Returns how many phrases there are.
    /// `sound` is the clip they are said in: subtitles made for it before are replaced, and none
    /// goes on after it.
    pub fn add_subtitles(&mut self, sound: u64, said: &[(String, f64, f64)], look: &Words) -> usize {
        let mut phrases = phrases(said, self.fps);
        if phrases.is_empty() {
            return 0;
        }
        if let Some(end) = self.overlay(sound).and_then(|o| o.end(self.fps)) {
            phrases.iter_mut().for_each(|p| p.2 = p.2.min(end - p.1).max(1));
        }
        let source = format!("said in {sound}");
        self.overlays.retain(|o| o.source != source);
        self.close_rows();
        self.overlays.iter_mut().for_each(|o| o.row += 1);
        for (text, start, frames) in &phrases {
            let id = self.new_id();
            let words = Words { text: text.clone(), card: None, ..look.clone() };
            self.overlays.push(Overlay {
                id,
                kind: Kind::Text,
                name: "Words".into(),
                count: 1,
                looped: true,
                length: Some(*frames),
                start: *start,
                words: Some(words),
                source: source.clone(),
                ..Default::default()
            });
        }
        phrases.len()
    }

    /// The words to show at a frame of the film, those in the back first: its own if it is a card,
    /// and those over it.
    pub fn words_at(&self, index: usize) -> Vec<&Words> {
        let own = self.frames.get(index).and_then(|f| f.words.as_ref());
        let over = self.front_first().into_iter().rev().filter(|o| o.visible && o.source_index(index, self.fps).is_some());
        own.into_iter().chain(over.filter_map(|o| o.words.as_ref())).collect()
    }

    /// Whether there are words anywhere, which older versions do not know about.
    pub fn has_words(&self) -> bool {
        self.frames.iter().any(|f| f.words.is_some()) || self.overlays.iter().any(|o| o.words.is_some())
    }
}

/// The most that is read easily in one go: two lines.
const MOST_LETTERS: usize = 70;

/// Words as phrases: whole sentences, or what is said in one breath. Longer ones are cut into parts
/// of like length, after a comma if there is one near. Each with its first frame and for how many
/// it is up: long enough to read, but never into the next one.
fn phrases(said: &[(String, f64, f64)], fps: f64) -> Vec<(String, i64, i64)> {
    type Said = (String, f64, f64);
    let mut sentences: Vec<Vec<Said>> = Vec::new();
    for (word, start, end) in said {
        let word = word.trim().to_owned();
        if word.is_empty() {
            continue;
        }
        let ends = |w: &str| w.ends_with(['.', '!', '?', '…', '。', '؟']);
        match sentences.last_mut() {
            Some(s) if s.last().is_some_and(|(before, _, last)| !ends(before) && start - last < 0.6 * fps) => {
                s.push((word, *start, *end));
            }
            _ => sentences.push(vec![(word, *start, *end)]),
        }
    }
    let letters = |s: &[Said]| s.iter().map(|w| w.0.chars().count() + 1).sum::<usize>();
    let mut found: Vec<Said> = Vec::new();
    for sentence in sentences {
        let parts = letters(&sentence).div_ceil(MOST_LETTERS);
        let mut rest = &sentence[..];
        for left in (1..=parts).rev() {
            let goal = letters(rest) as f64 / left as f64;
            let cost = |n: usize| {
                let comma = rest[n - 1].0.ends_with([',', ';', ':', '،', '、']);
                (letters(&rest[..n]) as f64 - goal).abs() - if comma { goal * 0.25 } else { 0.0 }
            };
            let last = (rest.len() + 1).saturating_sub(left).max(1);
            let n = if left == 1 { rest.len() } else { (1..=last).min_by(|a, b| cost(*a).total_cmp(&cost(*b))).unwrap_or(1) };
            let (part, more) = rest.split_at(n.min(rest.len()));
            if let (Some(first), Some(end)) = (part.first(), part.last()) {
                let text: Vec<&str> = part.iter().map(|w| w.0.as_str()).collect();
                found.push((text.join(" "), first.1, end.2));
            }
            rest = more;
        }
    }
    let starts: Vec<i64> = found.iter().map(|p| p.1.floor() as i64).collect();
    let phrase = |(i, (text, _, end)): (usize, (String, f64, f64))| {
        let start = starts[i];
        // About fifteen letters a second is a comfortable pace, and a moment to notice it.
        let read = (0.5 + text.chars().count() as f64 / 15.0) * fps;
        let wanted = (end.ceil() as i64 - start).max(read.ceil() as i64);
        let room = starts.get(i + 1).map_or(i64::MAX, |next| next - start);
        (text, start, wanted.min(room).max(1))
    };
    let mut phrases: Vec<_> = found.into_iter().enumerate().map(phrase).collect();
    // Two in one frame cannot both be seen, so they are one.
    for i in (1..phrases.len()).rev() {
        if phrases[i].1 == phrases[i - 1].1 {
            let (text, _, frames) = phrases.remove(i);
            let before = &mut phrases[i - 1];
            before.0 = format!("{} {text}", before.0);
            before.2 = before.2.max(frames);
        }
    }
    phrases
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Guide, Onion, Slot};

    fn words(text: &str) -> Words {
        Words { text: text.into(), card: Some([0, 0, 0]), ..Default::default() }
    }
    fn film(n: usize) -> Project {
        let mut p = Project::default();
        p.insert(0, (0..n).map(|i| format!("{i}.png")));
        p
    }

    #[test]
    fn a_title_goes_before_the_film_and_all_moves_along() {
        let mut p = film(3);
        p.overlays.push(Overlay { id: 50, count: 5, start: 1, ..Default::default() });
        p.guides.push(Guide { id: 51, start: 0, ..Default::default() });
        assert_eq!(p.add_card(0, words("Bear"), "card.png", 24), 0);
        assert_eq!((p.frames.len(), p.live_at, p.held(5)), (27, 27, (0, 23)));
        assert_eq!((p.overlays[0].start, p.guides[0].start), (25, 24));
        assert_eq!(p.words_at(3)[0].text, "Bear");
        assert!(p.words_at(24).is_empty());
        // The first picture is not lined up with a card.
        p.live_at = 24;
        assert!(Onion::default().skins(&p, Slot::Live).is_empty());
    }

    #[test]
    fn without_the_title_all_is_where_it_was() {
        let mut p = film(3);
        p.overlays.push(Overlay { id: 50, count: 5, start: 1, ..Default::default() });
        p.add_card(0, words("Bear"), "card.png", 24);
        assert_eq!((p.shown_name(), p.picture_count(), p.pictures_before(25)), ("Bear", 3, 1));
        p.delete(25, 25);
        assert_eq!(p.overlays[0].start, 25);
        p.delete(0, 23);
        assert_eq!((p.overlays[0].start, p.frames.len(), p.shown_name()), (1, 2, "Untitled"));
        p.hold_all(3);
        assert_eq!((p.frames.len(), p.picture_count(), p.held(4)), (6, 2, (3, 5)));
    }

    #[test]
    fn a_second_title_can_go_too() {
        let mut p = film(3);
        p.overlays.push(Overlay { id: 50, count: 5, start: 1, ..Default::default() });
        p.add_card(0, words("Same"), "card.png", 10);
        p.add_card(0, words("Same"), "card.png", 10);
        assert_eq!((p.held(3), p.held(12), p.overlays[0].start), ((0, 9), (10, 19), 21));
        p.delete(10, 19);
        assert_eq!((p.overlays[0].start, p.frames.len()), (11, 13));
        p.add_card(13, words("End"), "card.png", 5);
        p.delete(13, 17);
        assert_eq!(p.overlays[0].start, 11);
    }

    #[test]
    fn pictures_go_on_before_the_credits() {
        let mut p = film(3);
        assert_eq!(p.add_card(3, words("The end"), "card.png", 2), 3);
        assert_eq!((p.live_at, p.slot(3)), (3, Slot::Live));
        p.insert(p.live_at, ["new.png".into()]);
        assert_eq!((p.frames[3].file.as_str(), p.frames[4].file.as_str()), ("new.png", "card.png"));
    }

    #[test]
    fn two_cards_are_two_pictures_and_change_apart() {
        let mut p = film(0);
        p.add_card(0, words("One"), "card.png", 3);
        p.add_card(3, words("Two"), "card.png", 3);
        p.live_at = 0;
        assert_eq!((p.held(1), p.held(4)), ((0, 2), (3, 5)));
        p.pin(4, Some("typo".into()));
        p.set_card(4, words("Three"), "other.png");
        assert_eq!((p.words_at(5)[0].text.as_str(), p.frames[5].file.as_str()), ("Three", "other.png"));
        assert_eq!((p.words_at(2)[0].text.as_str(), p.frames[3].pin.as_deref()), ("One", Some("typo")));
        assert_eq!(p.hold(4, 5), 5);
        assert_eq!(p.words_at(7)[0].text, "Three");
    }

    #[test]
    fn words_over_pictures_are_there_for_their_time() {
        let mut p = film(10);
        let id = p.add_words(Words { text: "Hello\nthere".into(), ..Default::default() }, 2, 4);
        assert_eq!((0..10).filter(|i| !p.words_at(*i).is_empty()).collect::<Vec<_>>(), [2, 3, 4, 5]);
        let longer = p.trimmed(id, None, Some(9)).unwrap();
        assert_eq!(longer.end(p.fps), Some(9));
        // For every angle, and whatever becomes of the references.
        let b = p.add_angle(None, None).unwrap();
        p.show_overlays = false;
        assert!(p.shows(&p.overlays[0]) && !p.words_at(3).is_empty() && p.has_words());
        p.remove_angle(b);
        assert_eq!(p.overlays.len(), 1);
        p.set_fps(24.0);
        assert_eq!(p.overlays[0].end(24.0), Some(6));
    }

    #[test]
    fn what_is_said_becomes_subtitles() {
        let said = |all: &[(&str, f64, f64)]| all.iter().map(|(w, a, b)| ((*w).to_owned(), *a, *b)).collect::<Vec<_>>();
        let voice = said(&[
            ("Hello", 1.2, 5.0), ("there.", 5.0, 9.0), ("Where", 10.0, 14.0), ("are", 14.0, 16.0), ("you?", 16.0, 20.0),
            ("Here", 60.0, 64.0),
        ]);
        let mut p = film(80);
        p.overlays.push(Overlay { id: 40, kind: Kind::Sound, count: 700, fps: 100.0, ..Default::default() });
        assert_eq!(p.add_subtitles(40, &voice, &Words::default()), 3);
        let clips: Vec<_> = p.front_first().iter().filter(|o| o.is_text()).map(|o| (o.words.as_ref().unwrap().text.clone(), o.start, o.length.unwrap())).collect();
        // The first ends where the next begins; the last is up for long enough to read.
        assert_eq!(clips, [("Hello there.".into(), 1, 9), ("Where are you?".into(), 10, 18), ("Here".into(), 60, 10)]);
        assert_eq!((p.rows(), p.overlay(40).unwrap().row), (2, 1));
        p.untangle();
        assert_eq!(p.rows(), 2, "none is on top of another");
        // Again: they replace each other, and none outlasts the sound.
        p.overlays[0].count = 540;
        p.add_subtitles(40, &voice, &Words::default());
        let texts: Vec<_> = p.overlays.iter().filter(|o| o.is_text()).collect();
        assert_eq!((texts.len(), texts[2].end(p.fps)), (3, Some(65)));
        // Long sentences are split evenly, and words never lost.
        let long: Vec<_> = (0..40).map(|i| (format!("word{i}"), i as f64 * 3.0, i as f64 * 3.0 + 3.0)).collect();
        let split = phrases(&long, 12.0);
        let lengths: Vec<_> = split.iter().map(|p| p.0.chars().count()).collect();
        assert!(split.len() == 4 && lengths.iter().all(|l| (55..80).contains(l)), "{lengths:?}");
        assert_eq!(split.iter().map(|p| p.0.split(' ').count()).sum::<usize>(), 40);
        let bear = "Hello there little bear. Where are you going today? I am going to the moon.";
        let bear: Vec<_> = bear.split(' ').enumerate().map(|(i, w)| (w.to_owned(), i as f64 * 4.0, i as f64 * 4.0 + 3.5)).collect();
        assert_eq!(phrases(&bear, 12.0).iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), [
            "Hello there little bear.", "Where are you going today?", "I am going to the moon."
        ]);
        assert!(phrases(&said(&[(" ", 0.0, 1.0)]), 12.0).is_empty());
    }

    #[test]
    fn nonsense_is_put_right() {
        let mut w = Words { size: f32::NAN, text: "é".repeat(5000), ..Default::default() };
        w.sanitize();
        assert_eq!((w.size, w.text.chars().count()), (0.12, LONGEST_TEXT));
        assert_eq!((words("\n  Hi  \n").title(), words(" ").title()), ("Hi", "Empty"));
    }
}
