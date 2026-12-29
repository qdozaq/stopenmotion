//! The system's fonts, and which of them to use for what.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};

use cosmic_text::fontdb::{Database, Stretch, Style};
use cosmic_text::{Attrs, CacheKeyFlags, Family, FontSystem, SwashCache, Weight};

use crate::{Font, Words};

/// Semi-bold: thin strokes get lost over a picture. Where a family has none, the nearest is used.
const WEIGHT: Weight = Weight(600);

pub struct Engine {
    pub fonts: FontSystem,
    pub glyphs: SwashCache,
    families: HashSet<String>,
}

/// None until first used.
static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

/// Reads the system's list of fonts and opens the usual ones, so that the first `draw` is quick.
/// Takes a moment: call it on a background thread.
pub fn warm_up() {
    for font in [Font::Plain, Font::Book, Font::Typewriter, Font::Hand] {
        crate::draw(&Words { text: "Aé".into(), font, ..Words::default() }, 64, 36);
    }
}

pub fn with_engine<T>(work: impl FnOnce(&mut Engine) -> Option<T>) -> Option<T> {
    with_engine_of(&ENGINE, work)
}

fn with_engine_of<T>(
    engine: &Mutex<Option<Engine>>,
    work: impl FnOnce(&mut Engine) -> Option<T>,
) -> Option<T> {
    let mut slot = engine.lock().unwrap_or_else(PoisonError::into_inner);
    let mut engine = slot.take().unwrap_or_else(Engine::load);
    // The font libraries panic on some damaged fonts. That must not take the film down with it.
    // What they leave behind is not to be trusted, so the next call starts afresh.
    let done = catch_unwind(AssertUnwindSafe(|| work(&mut engine))).ok()?;
    *slot = Some(engine);
    done
}

/// Whether the last drawing went without a panic.
#[cfg(test)]
pub fn is_sound() -> bool {
    ENGINE.lock().unwrap().is_some()
}

impl Engine {
    fn load() -> Engine {
        let (locale, fonts) = FontSystem::new().into_locale_and_db();
        Engine::of(locale, &fonts)
    }

    /// The text library only falls back to fonts of exactly the weight asked for, and tries every
    /// font there is for a letter that none has. So this keeps one upright font of each family,
    /// the nearest to `WEIGHT`, and says it is of that weight.
    pub fn of(locale: String, all: &Database) -> Engine {
        let mut nearest = HashMap::new();
        for face in all.faces() {
            // Names with a dot are for the system's own use. Only its main font is good for all.
            let hidden =
                face.post_script_name.starts_with('.') && face.post_script_name != ".SFNS-Regular";
            if hidden || face.style != Style::Normal || face.stretch != Stretch::Normal {
                continue;
            }
            let Some((family, _)) = face.families.first() else { continue };
            // Of two just as near, the bolder one.
            let distance = (face.weight.0.abs_diff(WEIGHT.0), u16::MAX - face.weight.0);
            let best = nearest.entry(family).or_insert((distance, face));
            if distance < best.0 {
                *best = (distance, face);
            }
        }
        let mut chosen: Vec<_> = nearest.into_values().map(|(_, face)| face.clone()).collect();
        // Always in the same order, so that the same fonts are tried first every time.
        chosen.sort_by(|a, b| a.post_script_name.cmp(&b.post_script_name));
        let mut fonts = Database::new();
        let mut families = HashSet::new();
        for mut face in chosen {
            face.weight = WEIGHT;
            families.extend(face.families.iter().map(|(name, _)| name.clone()));
            fonts.push_face_info(face);
        }
        let fonts = FontSystem::new_with_locale_and_db(locale, fonts);
        Engine { fonts, glyphs: SwashCache::new(), families }
    }

    pub fn has_fonts(&self) -> bool {
        !self.families.is_empty()
    }

    /// The first of the families for this font that has every letter of the text, so that no word
    /// is patched together from two fonts.
    pub fn main_family(&mut self, font: Font, text: &str) -> Family<'static> {
        let (names, generic): (&[&str], _) = match font {
            Font::Plain => (
                &["Avenir Next", "Helvetica Neue", "Segoe UI", "Noto Sans", "DejaVu Sans"],
                Family::SansSerif,
            ),
            Font::Book => (
                &["Iowan Old Style", "Georgia", "Times New Roman", "Noto Serif", "DejaVu Serif"],
                Family::Serif,
            ),
            Font::Typewriter => {
                (&["American Typewriter", "Courier New", "DejaVu Sans Mono"], Family::Monospace)
            }
            Font::Hand => (&["Chalkboard SE", "Comic Sans MS", "Segoe Print"], Family::Cursive),
        };
        // Other scripts have fonts of their own.
        let letters: HashSet<char> = text
            .chars()
            .filter(|c| c.is_alphabetic() && *c < '\u{590}' || ('\u{1e00}'..'\u{2000}').contains(c))
            .collect();
        let present: Vec<&str> =
            names.iter().copied().filter(|name| self.families.contains(*name)).collect();
        let complete = present.iter().copied().find(|name| self.has_letters(name, &letters));
        complete.or(present.first().copied()).map_or(generic, Family::Name)
    }

    fn has_letters(&mut self, family: &str, letters: &HashSet<char>) -> bool {
        let face = self
            .fonts
            .db()
            .faces()
            .find(|face| face.families.iter().any(|(name, _)| name == family));
        let Some(id) = face.map(|face| face.id) else { return false };
        let Some(font) = self.fonts.get_font(id, WEIGHT) else { return false };
        let charmap = font.as_swash().charmap();
        letters.iter().all(|letter| charmap.map(*letter) != 0)
    }

    /// Splits a line where the font has to change, with the best font for each script.
    pub fn spans(
        &self,
        line: &str,
        main: Family<'static>,
        font: Font,
        han: Han,
    ) -> Vec<(usize, Attrs<'static>)> {
        let mut spans: Vec<(usize, Family)> = Vec::new();
        let mut chars = line.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            // These belong to the letter before them.
            if at > 0
                && matches!(c, '\u{300}'..='\u{36f}' | '\u{200c}' | '\u{200d}' | '\u{20e3}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}')
            {
                continue;
            }
            let as_emoji = chars.peek().is_some_and(|(_, next)| *next == '\u{fe0f}');
            let name =
                if as_emoji { Some("Apple Color Emoji") } else { script_family(c, font, han) };
            let family =
                name.filter(|name| self.families.contains(*name)).map_or(main, Family::Name);
            if spans.last().is_none_or(|(_, last)| *last != family) {
                spans.push((at, family));
            }
        }
        // Hinting moves strokes to whole pixels, which looks different at every size.
        let attrs = Attrs::new().weight(WEIGHT).cache_key_flags(CacheKeyFlags::DISABLE_HINTING);
        spans.into_iter().map(|(at, family)| (at, attrs.clone().family(family))).collect()
    }
}

/// Whose shapes to use for the characters that Chinese, Japanese and Korean share.
#[derive(Clone, Copy)]
pub enum Han {
    Japanese,
    Korean,
    Simplified,
    Traditional,
}

impl Han {
    /// By the other letters in the text, or else the language of the system.
    pub fn of(text: &str, locale: &str) -> Han {
        if text.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}')) || locale.starts_with("ja") {
            Han::Japanese
        } else if text.chars().any(|c| matches!(c, '\u{ac00}'..='\u{d7af}'))
            || locale.starts_with("ko")
        {
            Han::Korean
        } else if ["Hant", "TW", "HK"].iter().any(|part| locale.contains(part)) {
            Han::Traditional
        } else {
            Han::Simplified
        }
    }
}

/// Emoji without a mark that says so. The others start at U+1F000.
const EMOJI: &str = "⌚⌛⏩⏪⏫⏬⏰⏳◽◾☔☕♈♉♊♋♌♍♎♏♐♑♒♓♿⚓⚡⚪⚫⚽⚾⛄⛅⛎⛔⛪⛲⛳⛵⛺⛽✅✊✋✨❌❎❓❔❕❗➕➖➗➰➿⬛⬜⭐⭕";

/// The font of macOS that goes best with ours. None = leave it to ours, then the text library.
fn script_family(c: char, font: Font, han: Han) -> Option<&'static str> {
    let han = if matches!(c, '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7af}')
    {
        Han::Korean
    } else {
        han
    };
    let [plain, book, hand] = match c {
        '\u{590}'..='\u{5ff}' => ["Arial Hebrew"; 3],
        '\u{600}'..='\u{6ff}'
        | '\u{750}'..='\u{77f}'
        | '\u{fb50}'..='\u{fdff}'
        | '\u{fe70}'..='\u{fefe}' => ["Geeza Pro"; 3],
        '\u{900}'..='\u{97f}' => ["Kohinoor Devanagari", "ITF Devanagari", "Shree Devanagari 714"],
        '\u{e00}'..='\u{e7f}' => ["Thonburi"; 3],
        '\u{1100}'..='\u{11ff}'
        | '\u{2e80}'..='\u{9fff}'
        | '\u{ac00}'..='\u{d7af}'
        | '\u{f900}'..='\u{faff}'
        | '\u{ff00}'..='\u{ffef}'
        | '\u{20000}'..='\u{3ffff}' => match han {
            Han::Japanese => ["Hiragino Sans", "Hiragino Mincho ProN", "Hiragino Maru Gothic ProN"],
            Han::Korean => ["Apple SD Gothic Neo", "AppleMyungjo", "Apple SD Gothic Neo"],
            Han::Simplified => ["Hiragino Sans GB", "Songti SC", "Hiragino Sans GB"],
            Han::Traditional => ["Heiti TC", "Songti TC", "Heiti TC"],
        },
        '\u{1f000}'..='\u{1faff}' => ["Apple Color Emoji"; 3],
        _ if EMOJI.contains(c) => ["Apple Color Emoji"; 3],
        _ => return None,
    };
    Some(match font {
        Font::Plain | Font::Typewriter => plain,
        Font::Book => book,
        Font::Hand => hand,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout;

    #[test]
    fn works_without_any_fonts() {
        let mut engine = Engine::of("en-US".into(), &Database::new());
        let words = Words { text: "Hello".into(), ..Words::default() };
        assert!(layout::ink(&mut engine, &words, 640, 360).is_none());
    }

    #[test]
    fn works_when_our_fonts_are_missing() {
        let mut all = Database::new();
        all.load_system_fonts();
        let Some(other) = all.faces().find(|face| face.post_script_name == "Verdana").cloned()
        else {
            return;
        };
        let mut few = Database::new();
        few.push_face_info(other);
        let mut engine = Engine::of("en-US".into(), &few);
        for font in [Font::Plain, Font::Book, Font::Typewriter, Font::Hand] {
            let words = Words { text: "Hello 여우 🦊".into(), font, ..Words::default() };
            assert!(layout::ink(&mut engine, &words, 640, 360).is_some());
        }
    }

    #[test]
    fn a_panic_does_not_spoil_the_next_drawing() {
        let own = Mutex::new(None);
        assert_eq!(
            with_engine_of(&own, |_| -> Option<()> { panic!("a damaged font (this is part of the test)") }),
            None
        );
        assert_eq!(with_engine_of(&own, |engine| Some(engine.has_fonts())), Some(true));
    }

    #[test]
    fn words_are_not_patched_together() {
        with_engine(|engine| {
            // Many fonts have no Vietnamese letters, so this has to come from one that does.
            let family = engine.main_family(Font::Book, "chiếc đèn lồng");
            let Family::Name(name) = family else { return Some(()) };
            assert!(engine.has_letters(name, &"chiếcđènlồng".chars().collect()), "{name}");
            Some(())
        });
    }
}
