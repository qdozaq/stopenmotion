#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

use image::{Rgb, RgbImage};
use stopenmotion_media::{ExportSpec, Format, find_tool};

/// Runs ffmpeg with space-separated `args`, then `out`.
pub fn ffmpeg(args: &str, out: &Path) {
    let result = Command::new(find_tool("ffmpeg").unwrap())
        .args(["-v", "error", "-y"])
        .args(args.split_whitespace())
        .arg(out)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
}

/// One value of the first video stream, as ffprobe prints it.
pub fn stream(file: &Path, entry: &str) -> String {
    let result = Command::new(find_tool("ffprobe").unwrap())
        .args(["-v", "error", "-select_streams", "v:0", "-count_frames", "-show_entries"])
        .arg(format!("stream={entry}"))
        .args(["-of", "default=nw=1:nk=1"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8(result.stdout).unwrap().trim().to_string()
}

pub fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

pub fn solid(path: &Path, width: u32, height: u32, color: [u8; 3]) -> PathBuf {
    RgbImage::from_pixel(width, height, Rgb(color)).save(path).unwrap();
    path.to_path_buf()
}

pub fn spec(frames: Vec<PathBuf>, format: Format, out: PathBuf) -> ExportSpec {
    ExportSpec { frames,
        gains: Vec::new(), fps: 12.0, width: 64, height: 48, whole: None, parts: Vec::new(), sound: None, format, out, name: "film".into(), paint: None }
}

pub fn assert_near(actual: Rgb<u8>, expected: [u8; 3], tolerance: u8, what: &str) {
    let near = (0..3).all(|i| actual[i].abs_diff(expected[i]) <= tolerance);
    assert!(near, "{what}: {:?} is not {expected:?}", actual.0);
}

/// Every frame of a video, decoded by ffmpeg according to the file's own colour tags.
pub fn decode(video: &Path, dir: &Path) -> Vec<RgbImage> {
    std::fs::create_dir(dir).unwrap();
    let source = format!("-i {}", video.display());
    ffmpeg(
        &format!("{source} -fps_mode passthrough -sws_flags accurate_rnd+full_chroma_int"),
        &dir.join("%04d.png"),
    );
    names(dir).iter().map(|name| image::open(dir.join(name)).unwrap().into_rgb8()).collect()
}
