mod common;

use common::ffmpeg;
use std::fs;
use stopenmotion_media::{Progress, Trim, extract_sound};
use tempfile::tempdir;

fn samples(file: &std::path::Path) -> Vec<i16> {
    let bytes = fs::read(file).unwrap();
    let data = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
    bytes[data..].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect()
}

#[test]
fn any_recording_becomes_mono_samples() {
    let dir = tempdir().unwrap();
    // Silent for a second, then a tone, in a stereo file with a difficult name.
    let source = dir.path().join("-voice 100% ü.m4a");
    ffmpeg("-f lavfi -i sine=440:d=2:r=44100,adelay=1000:all=1 -ac 2 -c:a aac", &source);
    let out = dir.path().join("in/sound.wav");
    extract_sound(&source, &out, 48_000, Trim::default(), &Progress::default()).unwrap();
    let all = samples(&out);
    assert!((all.len() as f64 / 48_000.0 - 3.0).abs() < 0.05, "{}", all.len());
    let loud = |s: &[i16]| s.iter().map(|v| v.unsigned_abs()).max().unwrap();
    assert!(loud(&all[..40_000]) < 100 && loud(&all[60_000..100_000]) > 2000);

    let trim = Trim { start: 1.5, duration: Some(0.5) };
    extract_sound(&source, &out, 16_000, trim, &Progress::default()).unwrap();
    let part = samples(&out);
    assert_eq!(part.len(), 8000);
    assert!(loud(&part[..500]) > 2000);
    assert_eq!(fs::read_dir(dir.path().join("in")).unwrap().count(), 1);
}

#[test]
fn what_has_no_sound_says_so() {
    let dir = tempdir().unwrap();
    let silent = dir.path().join("silent.mp4");
    ffmpeg("-f lavfi -i testsrc2=s=64x64:d=1", &silent);
    let voice = dir.path().join("voice.wav");
    ffmpeg("-f lavfi -i sine=440:d=1", &voice);
    let text = dir.path().join("text.mp3");
    fs::write(&text, "hello").unwrap();
    let out = dir.path().join("out.wav");
    let error = |source, start| {
        let trim = Trim { start, duration: None };
        extract_sound(source, &out, 48_000, trim, &Progress::default()).unwrap_err().to_string()
    };
    assert!(error(&silent, 0.0).contains("no sound in it"), "{}", error(&silent, 0.0));
    assert!(error(&voice, 5.0).contains("no sound after"), "{}", error(&voice, 5.0));
    assert!(error(&text, 0.0).contains("text.mp3") || !error(&text, 0.0).is_empty());
    assert!(!out.exists());
}
