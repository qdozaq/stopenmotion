//! Alone in its file: it changes the environment of the whole test process.
#![cfg(unix)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::thread;
use std::time::{Duration, Instant};

use common::names;
use stopenmotion_media::{Error, Progress, Trim, extract_frames};

#[test]
fn extraction_can_be_cancelled_while_the_video_is_probed() {
    let dir = tempfile::tempdir().unwrap();
    let (fake, started) = (dir.path().join("ffprobe"), dir.path().join("started"));
    // Stands in for reading a long file.
    fs::write(&fake, format!("#!/bin/sh\ntouch '{}'\nsleep 20\n", started.display())).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let clip = dir.path().join("clip.webm");
    fs::write(&clip, "").unwrap();
    let before = names(dir.path()).len();

    // SAFETY: the only test in this process, and no other thread runs yet.
    unsafe { std::env::set_var("STOPENMOTION_FFPROBE", &fake) };
    let progress = Progress::default();
    let (job, out) = (progress.clone(), dir.path().join("out"));
    let worker = thread::spawn(move || extract_frames(&clip, &out, Trim::default(), 64, &job));
    while !started.exists() && !worker.is_finished() {
        thread::sleep(Duration::from_millis(5));
    }
    let asked = Instant::now();
    progress.cancel();
    let result = worker.join().unwrap();
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
    assert_eq!(names(dir.path()).len(), before + 1, "only the marker is new");
}
