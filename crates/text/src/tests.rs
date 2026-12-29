use super::*;

const FONTS: [Font; 4] = [Font::Plain, Font::Book, Font::Typewriter, Font::Hand];

fn words(text: &str) -> Words {
    Words { text: text.into(), ..Words::default() }
}

/// On a card, so without a shade: just the letters.
fn on_card(text: &str) -> Words {
    Words { card: Some([0; 3]), ..words(text) }
}

/// Left, top, right and bottom of the drawing, as fractions of the film.
fn edges(words: &Words, width: u32, height: u32) -> [f32; 4] {
    let drawn = draw(words, width, height).unwrap();
    let right = drawn.x as u32 + drawn.image.width();
    let bottom = drawn.y as u32 + drawn.image.height();
    [
        drawn.x as f32 / width as f32,
        drawn.y as f32 / height as f32,
        right as f32 / width as f32,
        bottom as f32 / height as f32,
    ]
}

#[test]
fn sits_where_it_should() {
    for (width, height) in [(1920, 1080), (1080, 1920), (1000, 1000), (640, 480)] {
        for font in FONTS {
            let at = |place| edges(&Words { font, place, ..on_card("Hxg\nHxg") }, width, height);
            let [top, middle, bottom] = [Place::Top, Place::Middle, Place::Bottom].map(at);
            for [left, _, right, _] in [top, middle, bottom] {
                assert!(
                    (left + right - 1.0).abs() < 0.02,
                    "{font:?} is off the centre: {left} {right}"
                );
            }
            assert!((0.06..0.11).contains(&top[1]), "{font:?} {top:?}");
            assert!((0.89..0.95).contains(&bottom[3]), "{font:?} {bottom:?}");
            assert!((middle[1] + middle[3] - 1.0).abs() < 0.04, "{font:?} {middle:?}");
        }
    }
}

#[test]
fn stays_inside_the_margins() {
    let long = "A story about a fox who found a lantern. ".repeat(30);
    for (width, height) in [(1920, 1080), (1080, 1920), (1000, 1000)] {
        for text in [
            "A line that is wider than the film and has to be broken",
            &long,
            "Donaudampfschifffahrtsgesellschaft",
        ] {
            for font in FONTS {
                for size in [0.05, 0.12, 0.5] {
                    let [left, top, right, bottom] =
                        edges(&Words { font, size, ..on_card(text) }, width, height);
                    assert!(right - left <= 0.905, "{text} {font:?} {size}: {left} to {right}");
                    assert!(
                        top >= 0.055 && bottom <= 0.945,
                        "{text} {font:?} {size}: {top} to {bottom}"
                    );
                }
            }
        }
    }
}

#[test]
fn looks_the_same_at_every_size() {
    for font in FONTS {
        for card in [None, Some([0; 3])] {
            let words = Words {
                font,
                card,
                size: 0.09,
                ..words("The same words at every size, in the preview and in the film")
            };
            let small = edges(&words, 480, 270);
            let large = edges(&words, 3840, 2160);
            for (small, large) in small.iter().zip(large) {
                // Three pixels of the small one: the shade has no sharp end.
                assert!((small - large).abs() < 3.0 / 270.0, "{font:?} {card:?}: {small} {large}");
            }
        }
    }
}

#[test]
fn every_font_looks_different() {
    let drawings = FONTS.map(|font| draw(&Words { font, ..words("Fox") }, 640, 360).unwrap());
    for (index, one) in drawings.iter().enumerate() {
        assert!(drawings[..index].iter().all(|other| other.image != one.image));
    }
}

#[test]
fn can_be_read_on_its_own_colour() {
    for (color, shade) in [([255; 3], 0), ([255, 220, 0], 0), ([0; 3], 255), ([30, 40, 160], 255)] {
        let words = Words { color, ..words("Fox") };
        for (width, height) in [(480, 270), (1920, 1080)] {
            let drawn = draw(&words, width, height).unwrap();
            let shaded =
                drawn.image.pixels().filter(|p| p[0].abs_diff(shade) < 60 && p[3] > 150).count();
            let letters =
                drawn.image.pixels().filter(|p| p.0 == [color[0], color[1], color[2], 255]).count();
            assert!(letters > 0 && shaded * 3 > letters, "{color:?}: {shaded} around {letters}");
        }
    }
}

#[test]
fn no_shade_on_a_card() {
    let drawn = draw(&on_card("Fox"), 640, 360).unwrap();
    assert!(drawn.image.pixels().all(|pixel| pixel.0[..3] == [255; 3]));
}

#[test]
fn drawing_is_as_small_as_the_ink() {
    for card in [None, Some([0; 3])] {
        let image = draw(&Words { card, ..words("Fox") }, 640, 360).unwrap().image;
        let (right, bottom) = (image.width() - 1, image.height() - 1);
        let row = |y| (0..=right).any(|x| image.get_pixel(x, y)[3] > 0);
        let column = |x| (0..=bottom).any(|y| image.get_pixel(x, y)[3] > 0);
        assert!(row(0) && row(bottom) && column(0) && column(right));
    }
}

#[test]
fn put_on_blends_exactly() {
    let mut picture = RgbImage::from_pixel(4, 1, Rgb([10, 100, 200]));
    let image = RgbaImage::from_fn(3, 1, |x, _| Rgba([200, 100, 0, [0, 128, 255][x as usize]]));
    put_on(&mut picture, &words(""), Some(&Drawn { x: 0, y: 0, image }));
    // (200 * 128 + 10 * 127 + 127) / 255 = 105, (200 * 127 + 127) / 255 = 100
    let expected = [[10, 100, 200], [105, 100, 100], [200, 100, 0], [10, 100, 200]];
    assert_eq!(picture.pixels().map(|pixel| pixel.0).collect::<Vec<_>>(), expected);
}

#[test]
fn put_on_cuts_off_what_is_outside() {
    let image = RgbaImage::from_pixel(3, 3, Rgba([255; 4]));
    for (x, y, inside) in [(-2, -2, 1), (1, 1, 1), (-1, 0, 4), (5, 0, 0), (i32::MAX, i32::MIN, 0)] {
        let mut picture = RgbImage::new(2, 2);
        put_on(&mut picture, &words(""), Some(&Drawn { x, y, image: image.clone() }));
        assert_eq!(picture.pixels().filter(|pixel| pixel.0 == [255; 3]).count(), inside, "{x} {y}");
    }
}

#[test]
fn card_covers_the_picture() {
    let mut picture = RgbImage::from_pixel(64, 36, Rgb([1, 2, 3]));
    let card = Words { card: Some([9, 8, 7]), ..words("") };
    put_on(&mut picture, &card, draw(&card, 64, 36).as_ref());
    assert!(picture.pixels().all(|pixel| pixel.0 == [9, 8, 7]));

    let mut picture = RgbImage::from_pixel(64, 36, Rgb([1, 2, 3]));
    put_on(&mut picture, &words(""), None);
    assert!(picture.pixels().all(|pixel| pixel.0 == [1, 2, 3]));
}

#[test]
fn laying_over() {
    assert_eq!(over(Rgba([1, 2, 3, 255]), Rgba([9; 4])).0, [1, 2, 3, 255]);
    assert_eq!(over(Rgba([1, 2, 3, 0]), Rgba([9; 4])).0, [9; 4]);
    assert_eq!(over(Rgba([255, 255, 255, 128]), Rgba([0, 0, 0, 255])).0, [128, 128, 128, 255]);
    assert_eq!(over(Rgba([200, 0, 0, 100]), Rgba([200, 0, 0, 100])).0, [200, 0, 0, 161]);
}

#[test]
fn nothing_to_draw() {
    for text in ["", " ", "\n\n", " \t\u{a0}\u{3000} \r\n", "\0\u{7}\u{1b}", "\u{200b}\u{200d}"] {
        assert_eq!(draw(&words(text), 640, 360), None, "{text:?}");
    }
    assert_eq!(draw(&words("Fox"), 0, 360), None);
    assert_eq!(draw(&words("Fox"), 640, 0), None);
    assert_eq!(draw(&words("Fox"), u32::MAX, u32::MAX), None);
}

#[test]
fn survives_anything() {
    let texts = [
        "\u{301}".into(),
        "\u{301}\u{327}\u{20dd}\u{fe0f}\u{200d}".into(),
        "a\u{301}\u{301}\u{301}\u{301}".repeat(50),
        "\u{202e}abc\u{202d}\u{2066}אבג\u{2069}\u{202c} 123".into(),
        "\u{2029}א\u{2029}a\u{85}\u{1c}\u{1d}\u{1e}ب\u{b}\u{c}".into(),
        "\u{e000}\u{ffff}\u{10ffff}\u{fffd}".into(),
        "👨‍👩‍👧‍👦🏽\u{e0067}\u{e007f}🇵🇹🇵".into(),
        "word and word ".repeat(7200),
        "x".repeat(100_000),
        "여우 الثعلب fox 狐 ".repeat(2000),
        "\n".repeat(5000) + "x",
    ];
    for text in &texts {
        for (width, height) in [(1, 1), (640, 360), (1, 2000), (2000, 1), (16, 9)] {
            let words = words(text);
            let mut picture = RgbImage::new(width, height);
            put_on(&mut picture, &words, draw(&words, width, height).as_ref());
            assert!(fonts::is_sound(), "{:?} at {width}x{height}", text.get(..40));
        }
    }
    for size in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MIN_POSITIVE, 1e30] {
        for place in [Place::Top, Place::Middle, Place::Bottom] {
            assert!(draw(&Words { size, place, ..words("Fox g") }, 640, 360).is_some(), "{size}");
        }
    }
}

#[test]
fn survives_random_letters() {
    // Letters from everywhere, mixed. The same ones every time.
    let mut state = 1_u32;
    let mut random = |below: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % below
    };
    let starts = [
        0, 0x20, 0x300, 0x590, 0x600, 0x900, 0xe00, 0x1100, 0x2000, 0x2600, 0x3000, 0x4e00, 0xac00,
        0xfe00, 0x1f300, 0xe0000,
    ];
    for round in 0..300 {
        let text: String = (0..random(40))
            .filter_map(|_| {
                char::from_u32(starts[random(starts.len() as u32) as usize] + random(128))
            })
            .collect();
        draw(&Words { font: FONTS[round % 4], ..words(&text) }, 320, 180);
        assert!(fonts::is_sound(), "{text:?}");
    }
}

#[test]
fn many_threads_draw_the_same() {
    let expected = FONTS.map(|font| draw(&Words { font, ..words("Fox 여우") }, 640, 360));
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let expected = &expected;
            scope.spawn(move || {
                for round in 0..20 {
                    let index = (thread + round) % 4;
                    let drawn = draw(&Words { font: FONTS[index], ..words("Fox 여우") }, 640, 360);
                    assert_eq!(drawn, expected[index]);
                }
                warm_up();
            });
        }
    });
}

#[test]
fn saved_words_can_be_read_again() {
    let all = Words {
        font: Font::Typewriter,
        place: Place::Bottom,
        card: Some([1, 2, 3]),
        ..words("Olá")
    };
    let json = serde_json::to_string(&all).unwrap();
    assert!(json.contains(r#""font":"typewriter","place":"bottom""#), "{json}");
    assert_eq!(serde_json::from_str::<Words>(&json).unwrap(), all);
    assert_eq!(serde_json::from_str::<Words>("{}").unwrap(), Words::default());
}
