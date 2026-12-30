//! Feeds recordings to the `Spotter` as fast as a microphone would, and prints what it hears:
//! cargo run --release --example listen -- <folder with models> <model id> <phrase> <recording>...
//! A recording is raw mono: ffmpeg -i word.aiff -f f32le -ac 1 -ar 16000 word.f32

use std::sync::Arc;
use std::time::{Duration, Instant};
use stopenmotion_speech::{RATE, Spotter, Spotting, is_said, needs, wait_for_the_end};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, model, phrase, files @ ..] = &args[..] else {
        return eprintln!("listen <folder with models> <model id> <phrase> <recording>...");
    };
    if let Some(model) = needs(dir.as_ref(), model) {
        return eprintln!("{} is not there", model.name);
    }
    let start = Instant::now();
    let spotter = Spotter::start(dir.as_ref(), model, phrase, Arc::new(|| {}));
    while spotter.state() == Spotting::Loading {
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("{:?} after {:.2?}", spotter.state(), start.elapsed());
    let step = RATE as usize / 30;
    for file in files {
        let bytes = std::fs::read(file).expect("a readable file");
        let mut samples: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        samples.extend(vec![0.0; RATE as usize]);
        let mut said = false;
        for chunk in samples.chunks(step) {
            std::thread::sleep(Duration::from_secs_f64(chunk.len() as f64 / f64::from(RATE)));
            spotter.hear(chunk);
            for heard in spotter.heard() {
                said = true;
                let yes = if is_said(&heard.text, phrase) { "YES" } else { "no " };
                println!("{yes} {:?} {:.0?} after it was said, {:.0?} of it the model: {file}", heard.text, heard.ended.elapsed(), heard.took);
            }
        }
        if !said {
            println!("    nothing: {file}");
        }
    }
    drop(spotter);
    wait_for_the_end();
}
