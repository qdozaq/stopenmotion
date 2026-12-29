//! Where every letter goes, and the letters themselves.

use cosmic_text::{
    Attrs, AttrsList, BufferLine, CacheKey, Ellipsize, Hinting, LayoutGlyph, LineEnding, Shaping,
    SwashContent, SwashImage, Wrap,
};
use image::{Rgba, RgbaImage};

use crate::fonts::{Engine, Han};
use crate::{Drawn, Place, Words, over};

/// Lines are laid out on a page this high and then scaled, so they break at the same places at
/// every resolution. Narrow films have a higher page.
const PAGE: f32 = 1000.0;
/// Films narrower than this get smaller words.
const NARROW: f32 = 4.0 / 3.0;
/// Of the film's width. A hair under 90 %, as `Page::for_film` rounds.
const LINE_WIDTH: f32 = 0.89;
/// Above and below, of the film's height. Old televisions cut off the edges, and it looks better.
const MARGIN: f32 = 0.06;
/// Letters are this much of the height of a line.
const EM: f32 = 1.0 / 1.2;
/// Height of capitals, of the size of the letters. About the same in all our fonts.
const CAPITALS: f32 = 0.7;
/// Words are not made smaller than this to keep them whole.
const READABLE: f32 = 0.02 * PAGE;
/// More than anyone can read, even if it did fit.
const LONGEST: usize = 200_000;

struct Page {
    width: f32,
    height: f32,
    /// Pixels per unit.
    scale: f32,
}

impl Page {
    fn for_film(width: u32, height: u32) -> Page {
        let (width, height) = (width as f32, height as f32);
        // 854x480 and 1920x1080 are not quite the same shape, but should break lines alike. In
        // steps of 2 %, chosen so that no usual shape is near the edge of a step.
        let shape = (((width / height).ln() * 44.0).round() / 44.0).exp();
        let page_height = PAGE * (NARROW / shape).max(1.0);
        Page {
            width: page_height * shape,
            height: page_height,
            scale: height.min(width / NARROW) / PAGE,
        }
    }
}

/// A line that was broken to fit, as letters with places relative to the line's start.
struct Line {
    glyphs: Vec<LayoutGlyph>,
    left: f32,
    right: f32,
}

/// The words without a shadow, and the size of the letters in pixels.
pub fn ink(engine: &mut Engine, words: &Words, width: u32, height: u32) -> Option<(Drawn, f32)> {
    let text = clean(&words.text);
    if text.trim().is_empty() || !engine.has_fonts() {
        return None;
    }
    let page = Page::for_film(width, height);
    let wanted =
        if words.size.is_nan() { Words::default().size } else { words.size.clamp(0.02, 0.5) };
    let (size, lines) = Paragraphs::new(engine, words, &text).fit(engine, wanted * PAGE, &page);

    let (size, centre) = (size * page.scale, width as f32 / 2.0);
    let (block, margin) = (size * lines.len() as f32, height as f32 * MARGIN);
    let top = match words.place {
        Place::Top => margin,
        Place::Middle => (height as f32 - block) / 2.0,
        Place::Bottom => height as f32 - margin - block,
    };
    let mut pieces = Vec::new();
    for (number, line) in lines.iter().enumerate() {
        // Capitals in the middle of the line, whatever the font says about itself.
        let baseline = top + size * (number as f32 + (1.0 + CAPITALS * EM) / 2.0);
        let start = centre - (line.left + line.right) / 2.0 * page.scale;
        for glyph in &line.glyphs {
            pieces.extend(piece(engine, glyph, page.scale, start, baseline.round()));
        }
    }
    // Only good for this size.
    engine.glyphs.image_cache.clear();
    Some((assemble(&pieces, words.color, width, height)?, size * EM))
}

/// Without what cannot be drawn, and with one kind of line break.
fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let line_break = |c| matches!(c, '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}');
    text.chars()
        .take(LONGEST)
        .map(|c| {
            if line_break(c) {
                '\n'
            } else if c == '\t' {
                ' '
            } else {
                c
            }
        })
        .filter(|c| *c == '\n' || !c.is_control())
        .collect()
}

struct Paragraphs(Vec<BufferLine>);

impl Paragraphs {
    fn new(engine: &mut Engine, words: &Words, text: &str) -> Paragraphs {
        let main = engine.main_family(words.font, text);
        let han = Han::of(text, engine.fonts.locale());
        let paragraph = |line: &str| {
            let spans = engine.spans(line, main, words.font, han);
            let mut attrs = AttrsList::new(&Attrs::new().family(main));
            for (index, (start, span)) in spans.iter().enumerate() {
                let end = spans.get(index + 1).map_or(line.len(), |(next, _)| *next);
                attrs.add_span(*start..end, span);
            }
            BufferLine::new(line, LineEnding::Lf, attrs, Shaping::Advanced)
        };
        Paragraphs(text.lines().map(paragraph).collect())
    }

    /// The largest size up to `wanted` at which everything fits, as the height of a line.
    fn fit(mut self, engine: &mut Engine, wanted: f32, page: &Page) -> (f32, Vec<Line>) {
        let size = |step: usize| wanted * 0.97_f32.powi(step as i32);
        let line_width = page.width * LINE_WIDTH;
        let mut fits = |step| {
            let mut count = 0;
            self.0.iter_mut().all(|paragraph| {
                let (lines, widest) = measure(engine, paragraph, size(step), line_width);
                count += lines;
                widest <= line_width
                    && count as f32 * size(step) <= page.height * (1.0 - 2.0 * MARGIN)
            })
        };
        // Nearly always the first one fits. Else the first of the smaller ones that does.
        let (mut low, mut high) = if fits(0) { (0, 0) } else { (1, 256) };
        while low < high {
            let middle = (low + high) / 2;
            if fits(middle) { high = middle } else { low = middle + 1 }
        }
        let size = size(low);
        let lines =
            self.0.iter_mut().flat_map(|paragraph| balanced(engine, paragraph, size, line_width));
        (size, lines.collect())
    }
}

fn lay_out<'a>(
    engine: &mut Engine,
    paragraph: &'a mut BufferLine,
    size: f32,
    width: f32,
) -> impl Iterator<Item = Line> + 'a {
    let wrap = if size >= READABLE { Wrap::Word } else { Wrap::WordOrGlyph };
    paragraph.reset_layout();
    paragraph.layout(
        &mut engine.fonts,
        size * EM,
        Some(width),
        wrap,
        Ellipsize::None,
        None,
        1,
        Hinting::Disabled,
    );
    let text = paragraph.text();
    paragraph.layout_opt().into_iter().flatten().map(|line| {
        // Spaces at the ends would move the line off the centre.
        let visible = |glyph: &&LayoutGlyph| {
            !text.get(glyph.start..glyph.end).is_some_and(|part| part.trim().is_empty())
        };
        let glyphs: Vec<LayoutGlyph> = line.glyphs.iter().filter(visible).cloned().collect();
        let left = glyphs.iter().map(|glyph| glyph.x).reduce(f32::min).unwrap_or(0.0);
        let right = glyphs.iter().map(|glyph| glyph.x + glyph.w).reduce(f32::max).unwrap_or(0.0);
        Line { glyphs, left, right }
    })
}

/// How many lines, and how wide the widest is.
fn measure(engine: &mut Engine, paragraph: &mut BufferLine, size: f32, width: f32) -> (usize, f32) {
    lay_out(engine, paragraph, size, width)
        .fold((0, 0.0), |(count, widest), line| (count + 1, widest.max(line.right - line.left)))
}

/// Breaks into lines of about the same length instead of leaving one word on the last.
fn balanced(engine: &mut Engine, paragraph: &mut BufferLine, size: f32, width: f32) -> Vec<Line> {
    let (count, _) = measure(engine, paragraph, size, width);
    let (mut low, mut high) = (width / 2.0, width);
    // In longer texts a short last line looks right.
    if (2..=5).contains(&count) {
        for _ in 0..8 {
            let middle = (low + high) / 2.0;
            let (lines, widest) = measure(engine, paragraph, size, middle);
            if lines == count && widest <= middle { high = middle } else { low = middle }
        }
    }
    lay_out(engine, paragraph, size, high).collect()
}

/// A letter in pixels, and where its top left corner goes.
type Piece = (i32, i32, SwashImage);

fn piece(
    engine: &mut Engine,
    glyph: &LayoutGlyph,
    scale: f32,
    start: f32,
    baseline: f32,
) -> Option<Piece> {
    // No font has it. An empty box in a film helps nobody.
    if glyph.glyph_id == 0 {
        return None;
    }
    let place = (
        start + (glyph.x + glyph.font_size * glyph.x_offset) * scale,
        baseline + (glyph.y - glyph.font_size * glyph.y_offset) * scale,
    );
    let (key, x, y) = CacheKey::new(
        glyph.font_id,
        glyph.glyph_id,
        glyph.font_size * scale,
        place,
        glyph.font_weight,
        glyph.cache_key_flags,
    );
    let image = engine.glyphs.get_image(&mut engine.fonts, key).clone()?;
    let at = image.placement;
    (at.width > 0 && at.height > 0).then_some((
        x.saturating_add(at.left),
        y.saturating_sub(at.top),
        image,
    ))
}

/// All letters in one picture, without what is outside the film.
fn assemble(pieces: &[Piece], color: [u8; 3], width: u32, height: u32) -> Option<Drawn> {
    let right = |(x, _, image): &Piece| x.saturating_add_unsigned(image.placement.width);
    let bottom = |(_, y, image): &Piece| y.saturating_add_unsigned(image.placement.height);
    let left = pieces.iter().map(|piece| piece.0).min()?.max(0);
    let top = pieces.iter().map(|piece| piece.1).min()?.max(0);
    let right = pieces.iter().map(right).max()?.min(width as i32);
    let bottom = pieces.iter().map(bottom).max()?.min(height as i32);
    if left >= right || top >= bottom {
        return None;
    }
    let [r, g, b] = color;
    let mut all =
        RgbaImage::from_pixel((right - left) as u32, (bottom - top) as u32, Rgba([r, g, b, 0]));
    for (x, y, image) in pieces {
        let (row_length, x, y) = (image.placement.width as usize, x - left, y - top);
        let mut put = |index: usize, pixel: Rgba<u8>| {
            let (x, y) = (x + (index % row_length) as i32, y + (index / row_length) as i32);
            if pixel[3] > 0
                && x >= 0
                && y >= 0
                && let Some(to) = all.get_pixel_mut_checked(x as u32, y as u32)
            {
                *to = over(pixel, *to);
            }
        };
        match image.content {
            SwashContent::Mask => {
                image.data.iter().enumerate().for_each(|(i, alpha)| put(i, Rgba([r, g, b, *alpha])))
            }
            SwashContent::Color => {
                image
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .enumerate()
                    .for_each(|(i, pixel)| put(i, Rgba(*pixel)));
            }
            // Never asked for.
            SwashContent::SubpixelMask => {}
        }
    }
    Some(Drawn { x: left, y: top, image: all })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Font, fonts::with_engine};

    /// The text of each line, the height of a line, and how many letters no font has.
    fn broken(words: &Words, width: u32, height: u32) -> (Vec<String>, f32, usize) {
        with_engine(|engine| {
            let text = clean(&words.text);
            let page = Page::for_film(width, height);
            let (size, lines) =
                Paragraphs::new(engine, words, &text).fit(engine, words.size * PAGE, &page);
            let missing = lines
                .iter()
                .flat_map(|line| &line.glyphs)
                .filter(|glyph| glyph.glyph_id == 0)
                .count();
            // Letters are numbered within their paragraph, which is enough to compare.
            let ranges = lines.iter().map(|line| {
                let start = line.glyphs.iter().map(|glyph| glyph.start).min();
                let end = line.glyphs.iter().map(|glyph| glyph.end).max();
                format!("{start:?} to {end:?}")
            });
            Some((ranges.collect(), size, missing))
        })
        .unwrap()
    }

    fn words(text: &str) -> Words {
        Words { text: text.into(), ..Words::default() }
    }

    #[test]
    fn lines_break_at_the_same_places_at_every_size() {
        let texts = [
            "The same words break at the same places, small and large, in the preview and in the film.",
            "여우와 등불 이야기 그리고 아주 긴 겨울밤의 노래와 춤",
            "الثعلب والفانوس السحري في ليلة شتاء طويلة جدا وباردة",
        ];
        for text in texts {
            for font in [Font::Plain, Font::Book, Font::Typewriter, Font::Hand] {
                for size in [0.05, 0.12, 0.31] {
                    let words = Words { font, size, ..words(text) };
                    let film = broken(&words, 3840, 2160);
                    for (width, height) in
                        [(480, 270), (640, 360), (854, 480), (1366, 768), (1920, 1080)]
                    {
                        assert_eq!(
                            broken(&words, width, height),
                            film,
                            "{text} at {width}x{height}"
                        );
                    }
                    assert_eq!(broken(&words, 270, 480), broken(&words, 2160, 3840));
                }
            }
        }
    }

    #[test]
    fn no_letter_is_missing() {
        let texts = [
            "Ação, coração, Épico, à, ü, ñ",
            "여우와 등불",
            "الثعلب والفانوس",
            "लोमड़ी और लालटेन की कहानी",
            "きつねとランタンの物語。「はい」",
            "狐狸和灯笼的故事",
            "Лисица и фонарь",
            "Η αλεπού",
            "Con cáo và chiếc đèn lồng",
            "השועל",
            "สุนัขจิ้งจอก",
            "ქართული Հայերեն አማርኛ",
            "தமிழ் বাংলা తెలుగు ਪੰਜਾਬੀ ગુજરાતી ಕನ್ನಡ മലയാളം සිංහල",
            "မြန်မာ ខ្មែរ ລາວ ᠮᠣᠩᠭᠣᠯ བོད་ اردو",
            "🦊 ❤️ ⭐ 👍🏽",
            "© 2024 – “quotes” … ♥ → ★",
        ];
        if !cfg!(target_os = "macos") {
            return;
        }
        for text in texts {
            for font in [Font::Plain, Font::Book, Font::Typewriter, Font::Hand] {
                assert_eq!(
                    broken(&Words { font, ..words(text) }, 1920, 1080).2,
                    0,
                    "{text} in {font:?}"
                );
            }
        }
    }

    #[test]
    fn line_breaks_and_blank_lines_are_kept() {
        assert_eq!(broken(&words("One\n\nTwo\r\nThree"), 1920, 1080).0.len(), 4);
        assert_eq!(broken(&words("\n\nOne\n\n"), 1920, 1080).0.len(), 4);
    }

    #[test]
    fn shrinks_only_what_does_not_fit() {
        let height = |text: &str| broken(&words(text), 1920, 1080).1;
        assert_eq!(height("Short"), 120.0);
        assert_eq!(height("A few more words than fit on one line, but not too many"), 120.0);
        let long = "Many words. ".repeat(100);
        assert!(height(&long) < 90.0);
        assert!(height(&"m".repeat(40)) < 90.0);
        let (lines, size, _) = broken(&words(&long), 1920, 1080);
        assert!(lines.len() as f32 * size <= 880.0);
        // One word, still on one line. A silly one is broken instead of getting too small to read.
        assert_eq!(broken(&words(&"m".repeat(40)), 1920, 1080).0.len(), 1);
        let (lines, size, _) = broken(&words(&"m".repeat(400)), 1920, 1080);
        assert!(lines.len() > 1 && size > 15.0);
    }

    #[test]
    fn lines_are_about_the_same_length() {
        let words = words("The fox went out on a chilly night and prayed for light");
        let widths = with_engine(|engine| {
            let page = Page::for_film(1920, 1080);
            let (_, lines) = Paragraphs::new(engine, &words, &words.text).fit(engine, 120.0, &page);
            Some(lines.iter().map(|line| line.right - line.left).collect::<Vec<_>>())
        })
        .unwrap();
        assert_eq!(widths.len(), 2);
        assert!(widths[1] > widths[0] * 0.75, "{widths:?}");
    }
}
