//! Lists cameras, streams from one for a few seconds, then reopens it to prove that works.
//!
//! `cargo run --example probe [camera id or name]` (default: the first one listed)
//!
//! Prints only size, speed and mean brightness. Never stores or shows an image.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use stopenmotion_camera::{CameraInfo, Status, Stream, list};

const MEASURE_FOR: Duration = Duration::from_secs(4);
/// Long enough for a person to answer the permission question.
const START_WITHIN: Duration = Duration::from_secs(60);

fn main() -> std::process::ExitCode {
    let started = Instant::now();
    let cameras = list();
    println!(
        "{} cameras, listed in {:?}",
        cameras.len(),
        started.elapsed()
    );
    for camera in &cameras {
        println!("  {:?}  id {}", camera.name, camera.id);
    }
    let wanted = std::env::args().nth(1);
    let chosen = match &wanted {
        Some(wanted) => cameras
            .iter()
            .find(|c| c.id == *wanted || c.name == *wanted),
        None => cameras.first(),
    };
    let Some(camera) = chosen else {
        eprintln!("no camera called {wanted:?}");
        return std::process::ExitCode::FAILURE;
    };
    let worked = ["open", "reopen"].iter().all(|label| probe(label, camera));
    // Dropping only signals the camera thread; give it time to switch the camera off.
    std::thread::sleep(Duration::from_secs(1));
    if worked {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

fn probe(label: &str, camera: &CameraInfo) -> bool {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = wakes.clone();
    let opened = Instant::now();
    let stream = Stream::open(
        &camera.id,
        Arc::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }),
    );
    println!(
        "{label} {:?}: returned after {:?}",
        camera.name,
        opened.elapsed()
    );
    while stream.status() == Status::Starting && opened.elapsed() < START_WITHIN {
        std::thread::sleep(Duration::from_millis(5));
    }
    println!(
        "  status {:?} after {:?}",
        stream.status(),
        opened.elapsed()
    );
    let Some(first) = stream.latest() else {
        if stream.status() == Status::Starting {
            println!("  no answer: macOS may be waiting for someone to allow camera access");
        }
        return false;
    };
    std::thread::sleep(MEASURE_FOR);
    let Some(last) = stream.latest() else {
        return false;
    };
    let seconds = (last.at - first.at).as_secs_f64();
    println!(
        "  {}x{}, {:.1} fps, {} frames, {} wakes, mean brightness {:.1} of 255, status {:?}",
        last.width,
        last.height,
        (last.seq - first.seq) as f64 / seconds.max(f64::EPSILON),
        last.seq,
        wakes.load(Ordering::Relaxed),
        mean_brightness(&last.rgba),
        stream.status(),
    );
    let running = stream.status() == Status::Running;
    let dropping = Instant::now();
    drop(stream);
    println!("  drop returned after {:?}", dropping.elapsed());
    running
}

fn mean_brightness(rgba: &[u8]) -> f64 {
    let sum: u64 = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| {
            pixel[..3]
                .iter()
                .map(|channel| *channel as u64)
                .sum::<u64>()
        })
        .sum();
    sum as f64 / (rgba.len() / 4 * 3).max(1) as f64
}
