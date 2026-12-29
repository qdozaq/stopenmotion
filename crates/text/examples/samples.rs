//! Draws sheets of samples to look at, and says how long drawing takes.
//! `cargo run --release --example samples`

use std::time::Instant;

use image::{Rgb, RgbImage};
use stopenmotion_text::{Font, Place, Words, draw, put_on, warm_up};

const FONTS: [Font; 4] = [Font::Plain, Font::Book, Font::Typewriter, Font::Hand];
const PLACES: [Place; 3] = [Place::Top, Place::Middle, Place::Bottom];

#[derive(Clone, Copy)]
enum Behind {
    Dark,
    Light,
    White,
    Busy,
}

fn background(kind: Behind, width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        let (u, v) = (x as f32 / height as f32, y as f32 / height as f32);
        Rgb(match kind {
            Behind::Dark => [18 + (v * 30.0) as u8, 24 + (v * 26.0) as u8, 40 + (v * 40.0) as u8],
            Behind::Light => [235 - (v * 30.0) as u8, 225 - (v * 20.0) as u8, 200],
            Behind::White => [255; 3],
            Behind::Busy => {
                // Bricks of all colours, like a shelf of toys.
                let row = (v * 14.0) as u32;
                let brick = (u * 9.0 + (row % 2) as f32 * 0.5) as u32;
                let hash = (row * 73 + brick * 151 + row * brick * 37) % 251;
                let grain = (x * 7919 + y * 104_729 + x * y) % 23;
                [hash * 67 % 256, hash * 131 % 256, hash * 29 % 256]
                    .map(|c| (c * 9 / 10 + grain) as u8)
            }
        })
    })
}

fn frame(words: &Words, kind: Behind, (width, height): (u32, u32)) -> RgbImage {
    let mut picture = background(kind, width, height);
    put_on(&mut picture, words, draw(words, width, height).as_ref());
    picture
}

fn sheet(name: &str, columns: usize, frames: &[RgbImage]) {
    let (width, height) = frames[0].dimensions();
    let rows = frames.len().div_ceil(columns);
    let mut all = RgbImage::from_pixel(
        columns as u32 * (width + 8),
        rows as u32 * (height + 8),
        Rgb([128; 3]),
    );
    for (index, frame) in frames.iter().enumerate() {
        let (x, y) = ((index % columns) as i64, (index / columns) as i64);
        image::imageops::replace(
            &mut all,
            frame,
            x * i64::from(width + 8) + 4,
            y * i64::from(height + 8) + 4,
        );
    }
    std::fs::create_dir_all("samples").unwrap();
    all.save(format!("samples/{name}.png")).unwrap();
}

fn main() {
    let start = Instant::now();
    warm_up();
    println!("warm_up: {:.1?}", start.elapsed());

    let words = |text: &str| Words { text: text.into(), ..Words::default() };
    let wide = (800, 450);

    let mut frames = Vec::new();
    for font in FONTS {
        for kind in [Behind::Dark, Behind::Light, Behind::Busy] {
            frames.push(frame(&Words { font, ..words("The Fox and the Lantern") }, kind, wide));
        }
    }
    sheet("fonts", 3, &frames);

    let mut frames = Vec::new();
    for place in PLACES {
        for kind in [Behind::Busy, Behind::White, Behind::Dark] {
            let text = "“Where did everybody go?”\n– To the moon, I think.";
            frames.push(frame(&Words { place, size: 0.07, ..words(text) }, kind, wide));
        }
    }
    sheet("places", 3, &frames);

    let cards = [
        (Font::Plain, "A Raposa e o Coração", [255, 214, 10], [20, 33, 61]),
        (Font::Book, "The Last Winter\n\na film by Paula Gonçalves", [240, 230, 210], [60, 20, 25]),
        (Font::Typewriter, "Chapter One:\nThe Letter", [40, 40, 40], [240, 234, 220]),
        (Font::Hand, "My Dog’s Birthday!", [255, 255, 255], [239, 90, 111]),
    ];
    let cards = cards.map(|(font, text, color, card)| {
        frame(&Words { font, color, card: Some(card), ..words(text) }, Behind::Dark, wide)
    });
    sheet("cards", 2, &cards);

    let languages = [
        "Ação, emoção e açúcar",
        "여우와 등불 이야기",
        "الثعلب والفانوس السحري",
        "लोमड़ी और लालटेन की कहानी",
        "きつねとランタンの物語",
        "狐狸和灯笼的故事",
        "Лисица и фонарь",
        "Η αλεπού και το φανάρι",
        "Con cáo và chiếc đèn lồng",
        "השועל והעששית",
        "สุนัขจิ้งจอกกับโคมไฟ",
        "Fox 🦊 & lantern 🏮 ❤️ 👨‍👩‍👧 ⭐ 👍🏽",
    ];
    for font in FONTS {
        let frames: Vec<_> = languages
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let kind = [Behind::Dark, Behind::Busy, Behind::Light][(i + i / 3) % 3];
                frame(&Words { font, ..words(text) }, kind, (600, 338))
            })
            .collect();
        sheet(&format!("languages_{}", format!("{font:?}").to_lowercase()), 3, &frames);
    }

    let tall =
        ["The Fox and the Lantern", "여우와 등불 이야기", "Supercalifragilisticexpialidocious"];
    let mut frames = Vec::new();
    for (index, text) in tall.iter().enumerate() {
        frames.push(frame(
            &Words { font: FONTS[index], place: PLACES[index], ..words(text) },
            Behind::Busy,
            (405, 720),
        ));
    }
    frames.push(frame(
        &Words {
            size: 0.06,
            place: Place::Bottom,
            ..words("Look, it is snowing! Let us go outside before it melts.")
        },
        Behind::Light,
        (405, 720),
    ));
    sheet("tall", 4, &frames);

    let square: Vec<_> = FONTS
        .iter()
        .map(|font| {
            frame(
                &Words { font: *font, ..words("The Fox and the Lantern") },
                Behind::Busy,
                (500, 500),
            )
        })
        .collect();
    sheet("square", 4, &square);

    let long =
        "Once upon a time there was a small fox who had found a lantern in the snow. ".repeat(12);
    let credits = "Directed by\nMaria João\n\nAnimated by\nClass 4B\n\nMusic\nGrandpa Kim\n\nThank you\nEverybody at home";
    let sizes = [
        frame(&words(&long), Behind::Busy, wide),
        frame(
            &Words { font: Font::Book, card: Some([15; 3]), ..words(credits) },
            Behind::Dark,
            wide,
        ),
        frame(&Words { size: 0.5, ..words("BOO!") }, Behind::Busy, wide),
        frame(&Words { size: 0.5, font: Font::Hand, ..words("Unbelievable") }, Behind::Light, wide),
    ];
    sheet("sizes", 2, &sizes);

    let colors = [
        [255, 214, 10],
        [220, 40, 40],
        [20, 20, 20],
        [30, 60, 200],
        [120, 220, 140],
        [255, 255, 255],
    ];
    let mut frames = Vec::new();
    for color in colors {
        for kind in [Behind::Dark, Behind::Light, Behind::Busy] {
            frames.push(frame(&Words { color, size: 0.2, ..words("Colours") }, kind, (500, 281)));
        }
    }
    sheet("colors", 6, &frames);

    // The same words at the size of a small preview and of a film, to compare.
    let text = Words {
        place: Place::Bottom,
        size: 0.08,
        ..words("The same words, small and large, break at the same place.")
    };
    let small = frame(&text, Behind::Busy, (480, 270));
    let small =
        image::imageops::resize(&small, 1920, 1080, image::imageops::FilterType::CatmullRom);
    sheet("preview_and_film", 1, &[small, frame(&text, Behind::Busy, (1920, 1080))]);

    let time = |name: &str, words: &Words, width: u32, height: u32| {
        draw(words, width, height);
        let start = Instant::now();
        for _ in 0..20 {
            std::hint::black_box(draw(words, width, height));
        }
        println!("{name} {width}x{height}: {:.2?}", start.elapsed() / 20);
    };
    let subtitle = Words {
        size: 0.07,
        place: Place::Bottom,
        ..words("Look, it is snowing!\nLet us go outside.")
    };
    for (width, height) in [(480, 270), (1920, 1080), (3840, 2160)] {
        time("title", &words("The Fox and the Lantern"), width, height);
        time("subtitle", &subtitle, width, height);
        time(
            "card",
            &Words { card: Some([0; 3]), ..words("The Fox and the Lantern") },
            width,
            height,
        );
        time("credits", &words(credits), width, height);
        time("full page", &words(&long), width, height);
        time("huge", &Words { size: 0.5, ..words("BOO!") }, width, height);
    }
    for (name, text) in [
        ("100 KB", "word and word ".repeat(7200)),
        ("100 KB no spaces", "a".repeat(100_000)),
        ("unknown letters", "\u{e123}\u{10fffd} ".repeat(50)),
    ] {
        let start = Instant::now();
        draw(&words(&text), 1920, 1080);
        println!("{name}: {:.1?}", start.elapsed());
    }
}
