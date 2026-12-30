//! With a real model and generated speech:
//! `cargo test --release -- --ignored`
//! Needs macOS, and the recommended model on this computer.

#![cfg(target_os = "macos")]

use std::path::PathBuf;
use std::time::{Duration, Instant};
use stopenmotion_speech::{Error, RATE, Spotter, Spotting, Word, download, find, is_said, models, needs, words};

/// What macOS's own voice says. `[[slnc 1500]]` makes a pause.
fn say(text: &str) -> Vec<f32> {
    let temp = tempfile::tempdir().unwrap();
    let wav = temp.path().join("x.wav");
    let status = std::process::Command::new("say")
        .args(["-v", "Samantha", "--data-format=LEF32@16000", "-o"])
        .args([wav.as_os_str(), text.as_ref()])
        .status();
    assert!(status.unwrap().success());
    let file = std::fs::read(wav).unwrap();
    let data = file.windows(4).position(|w| w == b"data").unwrap() + 8;
    file[data..]
        .as_chunks()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

fn recommended() -> PathBuf {
    find(models()[0].id, "/nowhere".as_ref())
        .expect("the recommended model is not on this computer")
}

fn hear(samples: &[f32]) -> Vec<Word> {
    let found = words(&recommended(), samples, &mut |_| true).unwrap();
    check(&found, samples);
    found
}

/// What the documentation promises of any result.
fn check(found: &[Word], samples: &[f32]) {
    let length = samples.len() as f64 / RATE as f64;
    assert!(
        found
            .iter()
            .all(|w| 0.0 <= w.start && w.start < w.end && w.end <= length),
        "{found:?}"
    );
    assert!(
        found.windows(2).all(|w| w[0].start <= w[1].start),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .all(|w| !w.text.trim().is_empty() && !w.text.contains(' ')),
        "{found:?}"
    );
}

fn plain(found: &[Word]) -> String {
    let text = found
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    text.chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ')
        .collect()
}

/// Where the voice sets in and stops, being at least 0.3 s apart.
fn voices(samples: &[f32]) -> Vec<(f64, f64)> {
    let mut found: Vec<(f64, f64)> = vec![];
    for (i, _) in samples.iter().enumerate().filter(|(_, s)| s.abs() > 0.01) {
        let t = i as f64 / RATE as f64;
        match found.last_mut() {
            Some(last) if t - last.1 < 0.3 => last.1 = t,
            _ => found.push((t, t)),
        }
    }
    found
}

fn silence(seconds: f64) -> Vec<f32> {
    vec![0.0; (seconds * RATE as f64) as usize]
}

/// A steady hiss, the same each time.
fn noise(seconds: f64, loud: f32) -> Vec<f32> {
    let mut state = 1u32;
    let mut next = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 8) as f32 / (1 << 23) as f32 - 1.0
    };
    silence(seconds).iter().map(|_| next() * loud).collect()
}

fn mix(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b.iter().cycle()).map(|(a, b)| a + b).collect()
}

#[test]
#[ignore = "needs the model"]
fn finds_the_words_and_when_they_are_said() {
    let samples = say(
        "Hello there, my name is Peter. [[slnc 1500]] Yesterday the little fox jumped over the wall. \
         [[slnc 1500]] Then it ran away! [[slnc 1500]] Stop.",
    );
    for samples in [samples.clone(), mix(&samples, &noise(10.0, 0.004))] {
        let found = hear(&samples);
        assert_eq!(
            plain(&found),
            "hello there my name is peter yesterday the little fox jumped over the wall then it ran away stop"
        );
        assert!(
            found[5].text.ends_with('.') && found[1].text.ends_with(','),
            "{found:?}"
        );
        // The voice also pauses at the comma.
        let voices = voices(
            &samples
                .iter()
                .map(|s| if s.abs() < 0.02 { 0.0 } else { *s })
                .collect::<Vec<_>>(),
        );
        let last_and_first = [("peter", "yesterday"), ("wall", "then"), ("away", "stop")];
        for ((last, first), v) in last_and_first
            .iter()
            .zip(voices[voices.len() - 4..].windows(2))
        {
            let at = |word: &str| {
                found
                    .iter()
                    .find(|w| plain(std::slice::from_ref(w)) == word)
                    .unwrap()
            };
            let (end, start) = (at(last).end, at(first).start);
            assert!(
                (end - v[0].1).abs() < 0.25,
                "{last} ends at {end}, not {}",
                v[0].1
            );
            assert!(
                (start - v[1].0).abs() < 0.25,
                "{first} starts at {start}, not {}",
                v[1].0
            );
        }
        assert!(found[0].start < 0.25);
    }
}

#[test]
#[ignore = "needs the model"]
fn single_words_begin_with_the_voice() {
    let list = [
        "banana", "purple", "sunday", "elephant", "apple", "shoes", "window", "forest", "hammer",
        "very",
    ];
    let samples = say(&list.join(" [[slnc 700]] "));
    let found = hear(&samples);
    assert_eq!(plain(&found), list.join(" "));
    let voices = voices(&samples);
    assert_eq!(voices.len(), list.len());
    for (w, v) in found.iter().zip(voices) {
        assert!(
            (w.start - v.0).abs() < 0.1 && (w.end - v.1).abs() < 0.15,
            "{w:?} {v:?}"
        );
    }
}

#[test]
#[ignore = "needs the model"]
fn a_very_short_recording() {
    let mut samples = say("Hello.");
    assert!(samples.len() < RATE as usize);
    assert_eq!(plain(&hear(&samples)), "hello");
    samples.resize(RATE as usize, 0.0);
    assert_eq!(plain(&hear(&samples)), "hello");
    hear(&samples[..100]);
}

#[test]
#[ignore = "needs the model"]
fn no_words_where_nobody_speaks() {
    let music: Vec<f32> = (0..20 * RATE)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let note = [262.0, 330.0, 392.0, 523.0, 440.0, 349.0][(t * 2.0) as usize % 6];
            (1..5)
                .map(|k| (t * note * k as f32 * std::f32::consts::TAU).sin() / k as f32)
                .sum::<f32>()
                * 0.15
                * (-3.0 * (t * 2.0).fract()).exp()
        })
        .collect();
    for (what, samples) in [
        ("silence", silence(5.0)),
        ("hiss", noise(10.0, 0.02)),
        ("noise", noise(10.0, 0.3)),
        ("music", music),
    ] {
        assert_eq!(hear(&samples), [], "{what}");
    }
}

/// Numbered sentences, so that a word lost or doubled where pieces meet shows.
#[test]
#[ignore = "needs the model"]
fn a_long_recording_loses_and_doubles_nothing() {
    let animals = [
        "fox", "horse", "rabbit", "tiger", "monkey", "chicken", "spider", "donkey", "lion",
        "turtle",
    ];
    let places = ["garden", "kitchen", "forest", "castle", "station", "market"];
    let mut sentences = vec![];
    for p in places {
        for a in animals {
            sentences.push(format!(
                "the {a} walked slowly into the {p} and looked for something good to eat"
            ));
        }
    }
    let wanted = sentences.join(" ");
    // With pauses, and in one breath over noise, where there is no pause to cut at.
    let paused = say(&sentences.join(". "));
    let breathless = say(&format!("[[rate 190]] {}", sentences.join(" ")));
    let breathless = mix(&breathless, &noise(10.0, 0.03));
    assert!(paused.len() > 180 * RATE as usize);
    for samples in [paused, breathless] {
        let found = plain(&hear(&samples));
        let (found, wanted): (Vec<_>, Vec<_>) =
            (found.split(' ').collect(), wanted.split(' ').collect());
        assert_eq!(found.len(), wanted.len(), "{found:?}");
        // The model may mishear a word here and there, such as "walk slowly" for "walked slowly".
        let wrong = found.iter().zip(&wanted).filter(|(f, w)| f != w).count();
        println!("{wrong} of {} words misheard", wanted.len());
        assert!(wrong * 20 < wanted.len(), "{found:?}");
    }
}

#[test]
#[ignore = "needs the model"]
fn times_stay_right_for_an_hour() {
    let sentence = say("The little fox jumped over the wall. [[slnc 1500]]");
    let mut samples = vec![];
    let mut starts = vec![];
    while samples.len() < 3600 * RATE as usize {
        starts.push(samples.len() as f64 / RATE as f64 + voices(&sentence)[0].0);
        samples.extend(&sentence);
    }
    let start = Instant::now();
    let found = hear(&samples);
    println!("an hour took {:?}", start.elapsed());
    assert_eq!(found.len(), 7 * starts.len());
    for (w, start) in found.iter().step_by(7).zip(starts) {
        assert!(
            w.text == "The" && (w.start - start).abs() < 0.1,
            "{w:?} {start}"
        );
    }
}

#[test]
#[ignore = "needs the model"]
fn tells_how_far_it_is_and_can_be_stopped() {
    let sentence = say("The little fox jumped over the wall. [[slnc 1500]]");
    let samples = sentence.repeat(120);
    let mut seen = vec![];
    words(&recommended(), &samples, &mut |p| {
        seen.push(p);
        true
    })
    .unwrap();
    assert!(
        seen.is_sorted()
            && seen.last() == Some(&1.0)
            && seen.iter().any(|p| (0.2..0.8).contains(p)),
        "{seen:?}"
    );

    let mut stopped = None;
    let outcome = words(&recommended(), &samples, &mut |p| {
        if p > 0.2 && stopped.is_none() {
            stopped = Some(Instant::now());
        }
        stopped.is_none()
    });
    assert_eq!(outcome, Err(Error::Cancelled));
    assert!(stopped.unwrap().elapsed() < Duration::from_secs(1));
}

/// Fetches the smallest model from huggingface.co into a folder that is removed afterwards.
#[test]
#[ignore = "downloads 135 MB"]
fn a_downloaded_model_is_found_and_works() {
    let temp = tempfile::tempdir().unwrap();
    let small = models().iter().min_by_key(|m| m.bytes).unwrap();
    let mut seen = vec![];
    let path = download(small.id, temp.path(), &mut |p| {
        seen.push(p);
        true
    });
    let path = path.unwrap();
    assert!(seen.is_sorted() && seen.last() == Some(&1.0), "{seen:?}");
    assert_eq!(find(small.id, temp.path()), Some(path.clone()));
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);

    let samples =
        say("Yesterday the little fox jumped over the wall. [[slnc 1500]] Then it ran away.");
    let found = words(&path, &samples, &mut |_| true).unwrap();
    check(&found, &samples);
    assert_eq!(
        plain(&found),
        "yesterday the little fox jumped over the wall then it ran away"
    );
    let voices = voices(&samples);
    assert!(
        (found[8].start - voices[voices.len() - 1].0).abs() < 0.1,
        "{found:?}"
    );
}

/// With the dictation of the system, which may have to be fetched: hence not among the usual ones.
#[test]
#[ignore = "needs macOS 26"]
fn a_word_is_found_without_a_model() {
    assert_eq!(needs("/nowhere".as_ref(), "none"), None);
    let spotter = Spotter::start("/nowhere".as_ref(), "none", "capture", std::sync::Arc::new(|| {}));
    let start = Instant::now();
    while spotter.state() == Spotting::Loading {
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(spotter.state(), Spotting::Ready);
    for (text, said) in [("Capture.", true), ("Let's capture this later.", false), ("Chapter.", false)] {
        let sound = [vec![0.0; 16_000], say(text), vec![0.0; 8_000]].concat();
        spotter.hear(&sound);
        let start = Instant::now();
        let heard = loop {
            if let Some(heard) = spotter.heard().pop() {
                break heard;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "{text}");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(is_said(&heard.text, "capture"), said, "{heard:?}");
    }
    drop(spotter);
    stopenmotion_speech::wait_for_the_end();
}
