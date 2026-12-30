//! probe and extract_frames against real files made with ffmpeg.

mod common;

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use common::{assert_near, ffmpeg, try_ffmpeg, names, stream};
use stopenmotion_media::{Error, Progress, Trim, extract_frames, probe};
use tempfile::tempdir;

const X264: &str = "-c:v libx264 -preset ultrafast -pix_fmt yuv420p";

fn trim(start: f64, duration: f64) -> Trim {
    Trim { start, duration: Some(duration) }
}

#[test]
fn probe_reads_size_rate_and_length() {
    let dir = tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    ffmpeg(&format!("-f lavfi -i testsrc2=s=320x180:r=30000/1001:d=2 {X264}"), &clip);
    let info = probe(&clip).unwrap();
    assert_eq!((info.width, info.height), (320, 180));
    assert!((info.fps - 30000.0 / 1001.0).abs() < 1e-9, "{info:?}");
    assert!((info.duration - 2.0).abs() < 0.05, "{info:?}");
}

#[test]
fn rotated_clip_is_upright() {
    let dir = tempdir().unwrap();
    let (flat, rotated) = (dir.path().join("flat.mp4"), dir.path().join("rotated.mp4"));
    ffmpeg(&format!("-f lavfi -i testsrc2=s=320x180:r=10:d=1 {X264}"), &flat);
    if try_ffmpeg(&format!("-display_rotation 90 -i {} -c copy", flat.display()), &rotated).is_err() {
        // Before version 6.
        ffmpeg(&format!("-i {} -c copy -metadata:s:v rotate=90", flat.display()), &rotated);
    }
    let info = probe(&rotated).unwrap();
    assert_eq!((info.width, info.height), (180, 320));
    let out = dir.path().join("out");
    let frames =
        extract_frames(&rotated, &out, Trim::default(), 160, &Progress::default()).unwrap();
    assert_eq!(frames.len(), 10);
    assert_eq!(image::image_dimensions(&frames[0]).unwrap(), (90, 160));
}

#[test]
fn length_is_found_without_a_duration_in_the_file() {
    let dir = tempdir().unwrap();
    // Matroska has no stream duration; a live one no duration at all; raw H.264 no timestamps.
    for (name, args) in [("a.mkv", ""), ("live.mkv", "-live 1"), ("raw.h264", "-r 25")] {
        let clip = dir.path().join(name);
        ffmpeg(&format!("-f lavfi -i testsrc2=s=64x64:r=25:d=2 {X264} {args}"), &clip);
        let info = probe(&clip).unwrap();
        assert!((info.duration - 2.0).abs() < 0.05, "{name}: {info:?}");
    }
}

/// What browsers record: times in milliseconds, and neither a frame rate nor a length.
#[test]
fn frame_rate_is_measured_if_the_file_only_has_a_meaningless_one() {
    let dir = tempdir().unwrap();
    let clip = dir.path().join("recorded.webm");
    let jitter = "settb=1/1000,setpts=PTS+random(0)*12";
    ffmpeg(
        &format!(
            "-f lavfi -i testsrc2=s=64x64:r=30:d=4 -vf {jitter} -fps_mode passthrough \
             -enc_time_base 1/1000 -c:v libvpx -live 1"
        ),
        &clip,
    );
    // ffmpeg always writes the frame duration. Turn that element into an empty one.
    let mut bytes = fs::read(&clip).unwrap();
    let element = [0x23, 0xe3, 0x83, 0x84];
    let at = bytes.windows(4).position(|window| window == element).unwrap();
    bytes[at..at + 2].copy_from_slice(&[0xec, 0x86]);
    fs::write(&clip, bytes).unwrap();
    assert_eq!(stream(&clip, "r_frame_rate"), "1000/1");
    assert_eq!(stream(&clip, "avg_frame_rate"), "0/0");

    let info = probe(&clip).unwrap();
    assert!((info.fps - 30.0).abs() < 0.2, "{info:?}");
    assert!((info.duration - 4.0).abs() < 0.05, "{info:?}");
    let out = dir.path().join("out");
    let frames = extract_frames(&clip, &out, Trim::default(), 64, &Progress::default()).unwrap();
    assert!((119..=121).contains(&frames.len()), "{}", frames.len());
}

#[test]
fn files_that_are_not_video_are_refused() {
    let dir = tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    ffmpeg("-f lavfi -i testsrc2=s=64x64 -frames:v 1", &path("still.png"));
    ffmpeg("-f lavfi -i testsrc2=s=64x64 -frames:v 1", &path("still.jpg"));
    ffmpeg("-f lavfi -i sine=d=1", &path("sound.wav"));
    let cover = format!(
        "-i {} -i {} -map 0 -map 1 -c:v copy -disposition:v attached_pic",
        path("sound.wav").display(),
        path("still.png").display()
    );
    ffmpeg(&cover, &path("cover.m4a"));
    fs::write(path("notes.txt"), "not a video\n".repeat(100)).unwrap();
    fs::write(path("broken.mp4"), "not a video").unwrap();
    for (name, reason) in [
        ("still.png", "still image"),
        ("still.jpg", "still image"),
        ("sound.wav", "no video"),
        ("cover.m4a", "no video"),
        ("notes.txt", "not a video"),
        ("broken.mp4", "not a video"),
        ("absent.mp4", "No such file"),
    ] {
        let error = probe(&path(name)).unwrap_err().to_string();
        assert!(error.contains(reason) && error.contains(name), "{name}: {error}");
        assert!(error.lines().count() < 5, "{error}");
    }
    assert!(probe(dir.path()).unwrap_err().to_string().contains("not a file"));
}

#[test]
fn extracts_every_frame_at_its_own_size() {
    let dir = tempdir().unwrap();
    // Odd sides, in a format that allows them.
    let clip = dir.path().join("clip.mkv");
    ffmpeg("-f lavfi -i testsrc=s=161x91:r=24:d=1.5 -c:v ffv1", &clip);
    let progress = Progress::default();
    let out = dir.path().join("a/b");
    let frames = extract_frames(&clip, &out, Trim::default(), 1000, &progress).unwrap();
    assert_eq!(frames.len(), 36);
    assert_eq!(frames[0], out.join("000001.jpg"));
    assert_eq!(names(&out).len(), 36, "nothing else is left there");
    assert_eq!(image::image_dimensions(&frames[35]).unwrap(), (161, 91), "never upscaled");
    assert_eq!(progress.get(), 1.0);

    let small =
        extract_frames(&clip, &dir.path().join("c"), Trim::default(), 80, &progress).unwrap();
    assert_eq!(image::image_dimensions(&small[0]).unwrap(), (80, 45));
}

/// Frame n is a grey of 4n + 16, so a picture tells which frame it is.
const COUNTER: &str = "-f lavfi -i color=black:s=32x32:r=FPS:d=2,format=gray,geq=lum=4*N+16";

fn counted(frames: &[std::path::PathBuf]) -> Vec<i32> {
    let grey = |path| i32::from(image::open(path).unwrap().into_luma8().get_pixel(16, 16)[0]);
    frames.iter().map(|path| (grey(path) - 16 + 2) / 4).collect()
}

#[test]
fn trim_is_frame_accurate() {
    let dir = tempdir().unwrap();
    // mkv rounds timestamps to milliseconds, which must not cost a frame.
    for (name, fps, codec) in [
        ("a.mkv", "10", "-c:v ffv1"),
        ("b.mkv", "30000/1001", "-c:v ffv1"),
        // Version 5 does not say by itself that such grey uses the full range.
        ("c.mov", "24", "-c:v libx264 -crf 1 -color_range pc"),
    ] {
        let clip = dir.path().join(name);
        ffmpeg(&format!("{} {codec}", COUNTER.replace("FPS", fps)), &clip);
        let fps = probe(&clip).unwrap().fps;
        let total = (2.0 * fps).round() as i32;
        for (first, count) in [(0, 5), (1, 1), (7, 10), (total - 3, 3), (total - 1, 1)] {
            let out = dir.path().join(format!("{name}-{first}"));
            let part = trim(f64::from(first) / fps, f64::from(count) / fps);
            let frames = extract_frames(&clip, &out, part, 100, &Progress::default()).unwrap();
            let expected: Vec<i32> = (first..first + count).collect();
            assert_eq!(counted(&frames), expected, "{name} from {first}");
        }
        // Between two frames, the earlier one is on screen.
        let out = dir.path().join(format!("{name}-between"));
        let part = Trim { start: 3.6 / fps, duration: None };
        let frames = extract_frames(&clip, &out, part, 100, &Progress::default()).unwrap();
        assert_eq!(counted(&frames), (3..total).collect::<Vec<_>>(), "{name}");
    }
}

#[test]
fn trim_outside_the_video_is_an_error() {
    let dir = tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    ffmpeg(&format!("-f lavfi -i testsrc2=s=64x64:r=10:d=1 {X264}"), &clip);
    let out = dir.path().join("out");
    let try_trim = |part| extract_frames(&clip, &out, part, 64, &Progress::default());
    let error = try_trim(trim(5.0, 1.0)).unwrap_err().to_string();
    assert!(error.contains("starts at 5.00 s") && error.contains("1.00 s long"), "{error}");
    assert!(try_trim(trim(-1.0, 1.0)).is_err());
    assert!(try_trim(trim(0.0, 0.0)).is_err());
    assert!(try_trim(trim(f64::NAN, 1.0)).is_err());
    assert!(!out.exists());
    assert_eq!(try_trim(trim(0.5, 100.0)).unwrap().len(), 5, "too long means to the end");
}

#[test]
fn variable_frame_rate_stays_in_time() {
    let dir = tempdir().unwrap();
    let clip = dir.path().join("vfr.mp4");
    // 30 fps for a second, then every third frame, with the colour changing at 2 s exactly.
    let filter = "-f lavfi -i color=black:s=64x64:r=30:d=2[a];color=white:s=64x64:r=30:d=2[b];\
                  [a][b]concat,select='lt(n,30)+not(mod(n,3))'";
    ffmpeg(&format!("{filter} -fps_mode vfr {X264}"), &clip);
    let info = probe(&clip).unwrap();
    let frames =
        extract_frames(&clip, &dir.path().join("out"), Trim::default(), 64, &Progress::default())
            .unwrap();
    assert!((frames.len() as f64 / info.fps - 4.0).abs() < 0.15, "{} {info:?}", frames.len());
    let change = frames
        .iter()
        .position(|path| image::open(path).unwrap().into_luma8().get_pixel(9, 9)[0] > 128)
        .unwrap();
    assert!((change as f64 / info.fps - 2.0).abs() <= 1.0 / info.fps, "{change} {info:?}");
}

#[test]
fn colours_and_range_are_right() {
    let dir = tempdir().unwrap();
    let bars = "color=red:s=SIZE:r=5:d=1,drawbox=w=iw/3:color=white:t=fill,drawbox=x=iw*2/3:w=iw/3:color=black:t=fill";
    // Tagged; and HD without a tag, which means bt709; and SD without a tag, bt601.
    for (name, size, matrix, tag) in [
        ("tagged", "360x240", "bt709", "-colorspace bt709 -color_range tv"),
        ("hd", "1280x720", "bt709", ""),
        ("sd", "360x240", "bt601", ""),
    ] {
        let clip = dir.path().join(format!("{name}.mkv"));
        // Rawvideo and FFV1 cannot carry the tag on, so the untagged ones stay so.
        let convert = format!("scale=out_color_matrix={matrix}:out_range=tv,format=yuv444p");
        let untag = if tag.is_empty() { ",setparams=colorspace=unknown:range=unknown" } else { "" };
        ffmpeg(
            &format!(
                "-f lavfi -i {},{convert}{untag} -c:v libx264 -crf 1 {tag}",
                bars.replace("SIZE", size)
            ),
            &clip,
        );
        let expected_tag = if tag.is_empty() { "unknown" } else { "bt709" };
        assert_eq!(stream(&clip, "color_space"), expected_tag);
        let frames = extract_frames(
            &clip,
            &dir.path().join(name),
            Trim::default(),
            9999,
            &Progress::default(),
        )
        .unwrap();
        let picture = image::open(&frames[2]).unwrap().into_rgb8();
        let (width, middle) = (picture.width(), picture.height() / 2);
        for (x, color) in [(width / 6, [255; 3]), (width / 2, [255, 0, 0]), (width * 5 / 6, [0; 3])]
        {
            assert_near(*picture.get_pixel(x, middle), color, 4, name);
        }
    }
}

#[test]
fn awkward_paths_and_existing_files() {
    let dir = tempdir().unwrap();
    let plain = dir.path().join("plain.mp4");
    ffmpeg(&format!("-f lavfi -i testsrc2=s=64x64:r=10:d=1 {X264}"), &plain);
    for name in ["-dash.mp4", "50%d %03d.mp4", "it's \"ü\" 日本.mp4", "pipe:1.mp4"] {
        let clip = dir.path().join(name);
        fs::copy(&plain, &clip).unwrap();
        let out = dir.path().join(format!("-out {name}"));
        fs::create_dir(&out).unwrap();
        fs::write(out.join("000099.jpg"), "mine").unwrap();
        fs::write(out.join("000001.jpg"), "from an earlier run").unwrap();
        let frames =
            extract_frames(&clip, &out, Trim::default(), 64, &Progress::default()).unwrap();
        assert_eq!(frames.len(), 10, "{name}");
        assert_eq!(image::image_dimensions(&frames[0]).unwrap(), (64, 64));
        assert_eq!(fs::read_to_string(out.join("000099.jpg")).unwrap(), "mine");
        assert_eq!(names(&out).len(), 11);
    }
}

#[test]
fn cancelled_extraction_removes_only_its_own_files() {
    let dir = tempdir().unwrap();
    let clip = dir.path().join("long.mp4");
    ffmpeg(&format!("-f lavfi -i testsrc2=s=1280x720:r=30:d=60 {X264}"), &clip);
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("000001.jpg"), "mine").unwrap();
    let progress = Progress::default();
    let job = progress.clone();
    let (clip, folder) = (clip.clone(), out.clone());
    let worker = thread::spawn(move || extract_frames(&clip, &folder, Trim::default(), 1280, &job));
    while progress.get() == 0.0 && !worker.is_finished() {
        thread::sleep(Duration::from_millis(5));
    }
    let asked = Instant::now();
    progress.cancel();
    let result = worker.join().unwrap();
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(asked.elapsed() < Duration::from_secs(1));
    assert_eq!(names(&out), ["000001.jpg"]);
    assert_eq!(fs::read_to_string(out.join("000001.jpg")).unwrap(), "mine");
}
