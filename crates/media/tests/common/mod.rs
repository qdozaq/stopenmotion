#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

use image::{Rgb, RgbImage};
use stopenmotion_media::{ExportSpec, Format, Progress, find_tool};

/// Runs ffmpeg with space-separated `args`, then `out`.
pub fn ffmpeg(args: &str, out: &Path) {
    let done = try_ffmpeg(args, out);
    assert!(done.is_ok(), "{}", done.unwrap_err());
}

pub fn try_ffmpeg(args: &str, out: &Path) -> Result<(), String> {
    let result = Command::new(find_tool("ffmpeg").unwrap())
        .args(["-v", "error", "-y"])
        .args(args.split_whitespace())
        .arg(out)
        .output()
        .unwrap();
    if result.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&result.stderr).into_owned()) }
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
        gains: Vec::new(), fps: 12.0, width: 64, height: 48, whole: None, parts: Vec::new(), over: None, ground: None, sound: None, format, out, name: "film".into(), encoding: Default::default() }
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

/// Exports a film with a sound that begins after silence, which ffmpeg's own way to encode AAC may
/// never get to the end of. Checks that it ends, and that the sound is heard when it should be.
pub fn sound_after_silence(dir: &Path) {
    let picture = solid(&dir.join("sound.png"), 64, 48, [9, 90, 200]);
    for (name, tone) in [("tone", "sine=440:r=48000:d=2,volume=2"), ("noise", "anoisesrc=d=2:r=48000:a=0.5")] {
        let sound = dir.join(format!("{name}.wav"));
        ffmpeg(&format!("-f lavfi -i {tone},adelay=2000 -ac 1 -c:a pcm_s16le"), &sound);
        let out = dir.join(format!("{name}.mp4"));
        let spec = ExportSpec { sound: Some(sound), ..spec(vec![picture.clone(); 48], Format::Mp4, out.clone()) };
        let progress = Progress::default();
        std::thread::scope(|scope| {
            let export = scope.spawn(|| stopenmotion_media::export(&spec, &progress));
            let began = std::time::Instant::now();
            while !export.is_finished() && began.elapsed().as_secs() < 30 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            progress.cancel();
            export.join().unwrap().unwrap_or_else(|e| panic!("{name} did not end: {e}"));
        });
        let heard = dir.join(format!("{name}-heard.wav"));
        ffmpeg(&format!("-i {} -ac 1 -ar 48000 -c:a pcm_s16le", out.display()), &heard);
        let bytes = std::fs::read(&heard).unwrap();
        let data = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
        let first = bytes[data..].as_chunks::<2>().0.iter().position(|s| i16::from_le_bytes(*s).abs() > 1500).unwrap();
        let at = first as f64 / 48_000.0;
        assert!((at - 2.0).abs() < 0.03, "{name} is heard at {at} instead of 2 seconds");
    }
}
