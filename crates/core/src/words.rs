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
        for frame in &mut self.frames[at..at + frames] {
            frame.words = Some(words.clone());
        }
        // Pictures go on being taken in front of the credits, not after them.
        self.live_at = if after { live } else { self.live_at };
        if at == 0 && !after {
            let by = frames as i64;
            self.overlays.iter_mut().for_each(|o| o.start += by);
            self.guides.iter_mut().for_each(|g| g.start += by);
        }
        at
    }

    /// Changes the words of the card that is up at a frame.
    pub fn set_card(&mut self, index: usize, words: Words, file: &str) {
        let (first, last) = self.held(index);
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
    fn nonsense_is_put_right() {
        let mut w = Words { size: f32::NAN, text: "é".repeat(5000), ..Default::default() };
        w.sanitize();
        assert_eq!((w.size, w.text.chars().count()), (0.12, LONGEST_TEXT));
        assert_eq!((words("\n  Hi  \n").title(), words(" ").title()), ("Hi", "Empty"));
    }
}
