//! Prints the words of a recording with their times:
//! `cargo run --release --example words -- recording.wav [model id]`
//!
//! Takes mono WAV files of 16-bit or float samples at 16 kHz, such as those written by
//! `say -o recording.wav --data-format=LEF32@16000 "Hello there"`.

use std::path::Path;
use std::time::Instant;
use stopenmotion_speech::{Error, RATE, find, models, words};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(wav) = args.next() else {
        eprintln!("usage: words recording.wav [model id]\n\nmodels:");
        for m in models() {
            eprintln!(
                "  {:28} {:5} MB  {}: {}",
                m.id,
                m.bytes / 1_000_000,
                m.name,
                m.detail
            );
        }
        std::process::exit(2);
    };
    let id = args.next().unwrap_or(models()[0].id.into());
    if let Err(problem) = run(Path::new(&wav), &id) {
        eprintln!("{problem}");
        std::process::exit(1);
    }
}

fn run(wav: &Path, id: &str) -> Result<(), String> {
    let model =
        find(id, Path::new(".")).ok_or(format!("The model {id} is not on this computer."))?;
    let samples = read(&std::fs::read(wav).map_err(|e| e.to_string())?)
        .ok_or("Not a mono 16 kHz WAV file.")?;
    let start = Instant::now();
    let found = words(&model, &samples, &mut |_| true).map_err(|e| match e {
        Error::Cancelled => "Cancelled.".to_string(),
        Error::Failed(why) => why,
    })?;
    let took = start.elapsed();
    for w in &found {
        println!("{:8.2} {:8.2}  {}", w.start, w.end, w.text);
    }
    let length = samples.len() as f64 / RATE as f64;
    println!(
        "{} words in {length:.1} s of sound, found in {:.2} s",
        found.len(),
        took.as_secs_f64()
    );
    Ok(())
}

fn read(file: &[u8]) -> Option<Vec<f32>> {
    let mut rest = file.strip_prefix(b"RIFF")?.get(8..)?;
    let mut format = (0, 0);
    while let Some((head, body)) = rest.split_at_checked(8) {
        let size = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
        let chunk = &body[..size.min(body.len())];
        match &head[..4] {
            b"fmt " => {
                let number =
                    |at: usize| Some(u16::from_le_bytes(chunk.get(at..at + 2)?.try_into().ok()?));
                let rate = u32::from_le_bytes(chunk.get(4..8)?.try_into().ok()?);
                format = (number(14)?, number(2)?);
                if rate != RATE {
                    return None;
                }
            }
            b"data" => {
                return match format {
                    (16, 1) => Some(
                        chunk
                            .as_chunks()
                            .0
                            .iter()
                            .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
                            .collect(),
                    ),
                    (32, 1) => Some(
                        chunk
                            .as_chunks()
                            .0
                            .iter()
                            .map(|b| f32::from_le_bytes(*b))
                            .collect(),
                    ),
                    _ => None,
                };
            }
            _ => {}
        }
        rest = body.get(size + size % 2..)?;
    }
    None
}
