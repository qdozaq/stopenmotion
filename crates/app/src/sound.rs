//! Sound references: their samples, waveform and words, kept next to the pictures of the others in
//! `overlays/<id>/` as `sound.wav` and `words.json`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use stopenmotion_core::overlay::SOUND_UNITS;
use stopenmotion_core::store::write_atomic;
use stopenmotion_core::{Overlay, Project};

pub const FILE: &str = "sound.wav";
const WORDS: &str = "words.json";
/// Waveform points per second.
pub const PEAKS: usize = 400;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    /// Seconds from the start of the recording.
    pub start: f64,
    pub end: f64,
}

/// What speech recognition found in a recording.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Words {
    /// Id of the model that found them.
    pub model: String,
    pub words: Vec<Word>,
}

pub struct Sound {
    /// Mono, `stopenmotion_sound::RATE` a second.
    pub samples: Arc<[i16]>,
    /// The loudest sample in each `1 / PEAKS` seconds, 0 to 1.
    pub peaks: Vec<f32>,
    /// None until someone has looked for them.
    pub words: Option<Arc<Words>>,
}

pub fn load(dir: &Path) -> Result<Sound, String> {
    let path = dir.join(FILE);
    let bytes = fs::read(&path).map_err(|e| format!("Could not read the audio file {}: {e}", path.display()))?;
    let samples = read_wav(&bytes).ok_or_else(|| format!("The audio file {} is damaged", path.display()))?;
    let loudest = |part: &[i16]| part.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
    let peaks = samples.chunks(stopenmotion_sound::RATE as usize / PEAKS).map(loudest).collect();
    let words = fs::read(dir.join(WORDS)).ok().and_then(|json| serde_json::from_slice(&json).ok());
    Ok(Sound { samples: samples.into(), peaks, words: words.map(Arc::new) })
}

pub fn save_words(dir: &Path, words: &Words) -> std::io::Result<()> {
    write_atomic(&dir.join(WORDS), &serde_json::to_vec_pretty(words)?)
}

/// The samples of a mono 16-bit file, as written by ffmpeg or below.
fn read_wav(bytes: &[u8]) -> Option<Vec<i16>> {
    let mut rest = bytes.strip_prefix(b"RIFF")?.get(8..)?;
    loop {
        let (head, body) = rest.split_at_checked(8)?;
        let size = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
        if head.starts_with(b"data") {
            let data = &body[..size.min(body.len())];
            return Some(data.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect());
        }
        rest = body.get(size + size % 2..)?;
    }
}

pub fn write_wav(path: &Path, rate: u32, samples: &[i16]) -> std::io::Result<()> {
    let size = samples.len() as u32 * 2;
    let mut bytes = Vec::with_capacity(44 + size as usize);
    bytes.extend(b"RIFF");
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * 2).to_le_bytes());
    bytes.extend(b"\x02\0\x10\0data");
    bytes.extend(size.to_le_bytes());
    bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    fs::write(path, bytes)
}

/// What is heard of these clips from `at` on, for this many seconds. Quieter as a whole where it
/// would be too loud for a file, rather than distorted.
pub fn mixed(clips: &[stopenmotion_sound::Clip], at: f64, seconds: f64) -> Vec<i16> {
    let rate = stopenmotion_sound::RATE;
    let mut heard = vec![0.0; (seconds * f64::from(rate)).round() as usize];
    stopenmotion_sound::render(clips, at, rate, &mut heard);
    // Something that goes on is let go of gently: a sound cut off in the middle ends in a click.
    let fade = (rate as usize / 4).min(heard.len());
    let end = heard.len();
    for (i, sample) in heard[end - fade..].iter_mut().enumerate() {
        *sample *= 1.0 - i as f32 / fade as f32;
    }
    let loudest = heard.iter().fold(1.0_f32, |most, s| most.max(s.abs()));
    heard.iter().map(|s| (s / loudest * f32::from(i16::MAX)) as i16).collect()
}

/// The sound of a shutter: two soft clicks.
pub fn click() -> Vec<i16> {
    let rate = stopenmotion_sound::RATE as usize;
    let mut noise = 1_u32;
    let clicks = [(0, 0.5), (rate * 45 / 1000, 0.35)];
    (0..rate * 80 / 1000)
        .map(|i| {
            // A xorshift generator is random enough for a noise.
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let hiss = noise as f32 / u32::MAX as f32 * 2.0 - 1.0;
            let loud: f32 = clicks
                .iter()
                .filter(|(at, _)| i >= *at)
                .map(|(at, loud)| loud * (-((i - at) as f32) / (rate as f32 * 0.004)).exp())
                .sum();
            (hiss * loud * 12_000.0) as i16
        })
        .collect()
}

/// Two low notes: nothing was taken. Unlike the click, as one may not be looking.
pub fn failed() -> Vec<i16> {
    let rate = stopenmotion_sound::RATE as f32;
    let note = |hertz: f32| {
        let length = (rate * 0.16) as usize;
        (0..length).map(move |i| {
            let swell = (i as f32 / length as f32 * std::f32::consts::PI).sin();
            ((i as f32 / rate * hertz * std::f32::consts::TAU).sin() * swell * 11_000.0) as i16
        })
    };
    note(330.0).chain(note(220.0)).collect()
}

/// Samples at the rate speech recognition takes: a third of ours.
pub fn for_speech(samples: &[i16]) -> Vec<f32> {
    const { assert!(stopenmotion_sound::RATE == 3 * stopenmotion_speech::RATE) };
    // The average of three is a rough low-pass filter, good enough for speech.
    samples.chunks(3).map(|c| c.iter().map(|s| *s as f32).sum::<f32>() / (c.len() as f32 * 32768.0)).collect()
}

/// A word and when it is said, in project frames.
pub struct Spoken<'a> {
    pub text: &'a str,
    pub start: f64,
    pub end: f64,
}

impl Sound {
    /// The words in the part of the recording a clip uses, in the order they are said.
    pub fn spoken<'a>(&'a self, clip: &Overlay, project: &Project) -> Vec<Spoken<'a>> {
        let words = self.words.iter().flat_map(|w| &w.words);
        let end = clip.end(project.fps).map_or(f64::MAX, |end| end as f64);
        let mut spoken: Vec<_> = words
            .filter_map(|w| {
                // The nudge keeps 14.9999999 from being in frame 14 when 15 is meant.
                let start = clip.time_of(w.start * SOUND_UNITS, project.fps)? + 1e-6;
                let length = (w.end - w.start) * SOUND_UNITS / clip.step(project.fps);
                Some(Spoken { text: &w.text, start, end: (start + length).min(end) })
            })
            .collect();
        spoken.sort_by(|a, b| a.start.total_cmp(&b.start));
        spoken
    }

    /// How loud it is between two places, given in source units.
    pub fn peak(&self, from: f64, to: f64) -> f32 {
        let at = |v: f64| (v / SOUND_UNITS * PEAKS as f64).max(0.0) as usize;
        let from = at(from).min(self.peaks.len());
        let to = at(to).clamp(from, self.peaks.len()).max((from + 1).min(self.peaks.len()));
        self.peaks[from..to].iter().copied().fold(0.0, f32::max)
    }
}

/// A made-up recording for simulated states: a hum for each word, half a second apart.
pub fn simulated(words: &[String]) -> (Vec<i16>, Words) {
    let rate = stopenmotion_sound::RATE as usize;
    let length = |text: &str| 0.12 + 0.05 * text.chars().count().min(8) as f64;
    let mut samples = vec![0i16; (words.len() + 1) * rate / 2];
    let mut found = Vec::new();
    for (i, text) in words.iter().enumerate() {
        let start = 0.25 + i as f64 * 0.5;
        let end = start + length(text).min(0.45);
        for n in (start * rate as f64) as usize..(end * rate as f64) as usize {
            let t = n as f64 / rate as f64;
            let swell = ((t - start) / (end - start) * std::f64::consts::PI).sin();
            let hum = (t * 140.0 * std::f64::consts::TAU).sin() + 0.4 * (t * 420.0 * std::f64::consts::TAU).sin();
            if let Some(sample) = samples.get_mut(n) {
                *sample = (hum * swell * 9000.0) as i16;
            }
        }
        found.push(Word { text: text.clone(), start, end });
    }
    (samples, Words { model: "simulated".into(), words: found })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let (samples, words) = simulated(&["Hello".into(), "there,".into(), "you.".into()]);
        write_wav(&dir.path().join(FILE), stopenmotion_sound::RATE, &samples).unwrap();
        assert_eq!(load(dir.path()).unwrap().words, None);
        save_words(dir.path(), &words).unwrap();
        let sound = load(dir.path()).unwrap();
        assert_eq!((&*sound.samples, sound.words.as_deref()), (&samples[..], Some(&words)));
        assert_eq!(sound.peaks.len(), PEAKS * 2);
        // Loud while it speaks and silent between the words.
        assert!(sound.peak(30.0, 45.0) > 0.2 && sound.peak(68.0, 74.0) < 0.01);
        assert_eq!(sound.peak(900.0, 990.0), 0.0);
        assert_eq!(for_speech(&samples).len(), samples.len() / 3);

        let clip = Overlay {
            kind: stopenmotion_core::Kind::Sound,
            start: 10,
            fps: SOUND_UNITS,
            count: 200,
            source_in: 70.0,
            ..Default::default()
        };
        let project = Project { fps: 12.0, ..Default::default() };
        let spoken = sound.spoken(&clip, &project);
        assert_eq!(spoken.iter().map(|s| s.text).collect::<Vec<_>>(), ["there,", "you."]);
        assert!((spoken[0].start - 10.6).abs() < 1e-5, "{}", spoken[0].start);
    }

    #[test]
    fn damaged_files_are_refused() {
        for bytes in [&b""[..], b"RIFF", b"RIFFxxxxWAVE", b"RIFFxxxxWAVEfmt \xff\xff\xff\xff", b"hello there, not a sound"] {
            assert_eq!(read_wav(bytes), None);
        }
        // Cut short: what is there is used.
        assert_eq!(read_wav(b"RIFFxxxxWAVEdata\x08\0\0\0\x01\0\x02\0\x03"), Some(vec![1, 2]));
    }
}
