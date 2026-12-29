//! Lists the cameras on USB, opens one, measures its live view and takes photos into a folder.
//!
//! `cargo run --example dslr` only lists them.
//! `cargo run --example dslr -- <folder> [number of photos] [camera id or name]` uses one
//! (default: 3 photos with the first camera). Existing files are not overwritten.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use stopenmotion_dslr::{Camera, News, list, missing};

const MEASURE_FOR: Duration = Duration::from_secs(5);
/// Longer than the crate itself waits before it gives up.
const ANSWER_WITHIN: Duration = Duration::from_secs(180);

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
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
    if let Some(what_to_do) = missing() {
        println!("{what_to_do}");
    }

    let mut arguments = std::env::args().skip(1);
    let Some(folder) = arguments.next() else {
        return Ok(());
    };
    let count: usize = match arguments.next() {
        Some(number) => number
            .parse()
            .map_err(|_| format!("{number} is not a number of photos"))?,
        None => 3,
    };
    let wanted = arguments.next();
    let camera = cameras
        .iter()
        .find(|c| wanted.as_ref().is_none_or(|w| c.id == *w || c.name == *w))
        .ok_or("There is no such camera.")?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("{folder}: {e}"))?;

    for label in ["open", "open again"] {
        println!("{label} {:?}", camera.name);
        let (tell, news) = channel();
        let started = Instant::now();
        let opened = Camera::open(
            &camera.id,
            Arc::new(move |news| {
                let _ = tell.send(news);
            }),
        );
        let first = picture(&news)?;
        println!(
            "  first picture after {:?}, {} KB",
            started.elapsed(),
            first.len() / 1000
        );
        measure(&news)?;
        if label == "open" {
            for number in 1..=count {
                take(&opened, Path::new(&folder), number)?;
            }
            while news.try_recv().is_ok() {}
            let started = Instant::now();
            picture(&news)?;
            println!("  live view is back after {:?}", started.elapsed());
        }
        let dropping = Instant::now();
        drop(opened);
        println!("  drop returned after {:?}", dropping.elapsed());
        // The listener is let go of when the camera is closed.
        while news.recv().is_ok() {}
        println!("  closed after {:?}", dropping.elapsed());
    }
    Ok(())
}

fn picture(news: &Receiver<News>) -> Result<Vec<u8>, String> {
    match news.recv_timeout(ANSWER_WITHIN) {
        Ok(News::Picture(jpeg)) => Ok(jpeg),
        Ok(News::Failed(why)) => Err(why),
        Err(_) => Err("The camera sends no pictures.".into()),
    }
}

fn measure(news: &Receiver<News>) -> Result<(), String> {
    let started = Instant::now();
    let mut count = 0;
    while let Some(left) = MEASURE_FOR.checked_sub(started.elapsed()) {
        match news.recv_timeout(left) {
            Ok(News::Picture(_)) => count += 1,
            Ok(News::Failed(why)) => return Err(why),
            Err(_) => break,
        }
    }
    let rate = f64::from(count) / started.elapsed().as_secs_f64();
    println!("  live view: {rate:.1} pictures a second");
    Ok(())
}

fn take(camera: &Camera, folder: &Path, number: usize) -> Result<(), String> {
    let (tell, answer) = channel();
    let started = Instant::now();
    camera.take(Box::new(move |result| {
        let _ = tell.send(result);
    }));
    let photo = match answer.recv_timeout(ANSWER_WITHIN) {
        Ok(Ok(photo)) => photo,
        Ok(Err(why)) => {
            println!("  photo {number}: {why}");
            return Ok(());
        }
        Err(_) => return Err("The camera did not answer.".into()),
    };
    let took = started.elapsed();
    let path = folder.join(format!("photo-{number:04}.jpg"));
    let file = std::fs::File::create_new(&path);
    let written = file.and_then(|mut file| std::io::Write::write_all(&mut file, &photo.jpeg));
    written.map_err(|e| format!("{}: {e}", path.display()))?;
    println!(
        "  photo {number}: {:.1} MB after {took:?}, {}",
        photo.jpeg.len() as f64 / 1e6,
        path.display()
    );
    Ok(())
}
