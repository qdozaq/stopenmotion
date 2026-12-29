//! Frames to a video file or an image sequence.

use std::fs;
use std::io::{Cursor, ErrorKind, Write};
use std::num::NonZero;
use std::ops::Range;
use std::path::{Path, PathBuf, absolute};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;
use std::thread;

use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage};

use crate::files::{failed, ffmpeg_url, move_into, scratch_dir};
use crate::pictures::Loader;
use crate::process::{Job, run};
use crate::tools::require_tool;
use crate::{Error, ExportSpec, Format, Progress, Result, gain_table};

const MAX_SIDE: u32 = 16384;
/// Each decoding thread holds about one picture, so this bounds memory too.
const MAX_THREADS: usize = 8;
const JPEG_QUALITY: u8 = 95;

/// The same source shown for one or more frames in a row; decoded once.
struct Run<'a> {
    path: &'a Path,
    gain: f32,
    /// See [`ExportSpec::parts`].
    part: f32,
    /// What to put on it, see [`Paint`](crate::Paint).
    thing: usize,
    /// Index of its first frame.
    first: usize,
    count: usize,
}

impl Run<'_> {
    fn load(&self, loader: &mut Loader, spec: &ExportSpec) -> Result<RgbImage> {
        let mut picture = loader.load_part(self.path, self.part)?;
        if self.gain != 1.0 {
            let table = gain_table(self.gain);
            picture.iter_mut().for_each(|value| *value = table[usize::from(*value)]);
        }
        if let Some(paint) = spec.paint.as_ref().filter(|_| self.thing > 0) {
            (paint.draw)(self.thing, &mut picture);
        }
        Ok(picture)
    }
}

pub fn export(spec: &ExportSpec, progress: &Progress) -> Result<PathBuf> {
    check(spec)?;
    let runs = runs(&spec.frames, &spec.gains, &spec.parts, spec.paint.as_ref().map_or(&[], |p| &p.which));
    // Replace what a link points to, not the link.
    let out = fs::canonicalize(&spec.out).or_else(|_| absolute(&spec.out))?;
    let parent = out.parent().ok_or_else(|| failed("write", &out, "it is not a file name"))?;
    fs::create_dir_all(parent).map_err(|error| failed("create", parent, error))?;
    if spec.format.is_video() {
        export_video(spec, &runs, &out, parent, progress)?;
    } else {
        export_sequence(spec, &runs, &out, parent, progress)?;
    }
    progress.set(1.0);
    Ok(spec.out.clone())
}

fn check(spec: &ExportSpec) -> Result<()> {
    let fail = |message: String| Err(Error::Failed(message));
    if spec.frames.is_empty() {
        return fail("There are no frames to export".into());
    }
    if !spec.gains.is_empty() && spec.gains.len() != spec.frames.len() {
        return fail("There must be one gain for each frame".into());
    }
    if !(1..=MAX_SIDE).contains(&spec.width) || !(1..=MAX_SIDE).contains(&spec.height) {
        return fail(format!(
            "Cannot export at {} x {}: each side must be 1 to {MAX_SIDE}",
            spec.width, spec.height
        ));
    }
    if spec.format.is_video() && !(0.01..=1000.0).contains(&spec.fps) {
        return fail(format!("Cannot export at {} frames per second", spec.fps));
    }
    match spec.out.metadata() {
        Ok(meta) if spec.format.is_video() && meta.is_dir() => {
            return Err(failed("write", &spec.out, "a folder with that name exists"));
        }
        Ok(meta) if !spec.format.is_video() && !meta.is_dir() => {
            return Err(failed("write", &spec.out, "a file with that name exists"));
        }
        _ => {}
    }
    // Before the work rather than minutes into it.
    for run in runs(&spec.frames, &spec.gains, &[], &[]) {
        run.path.metadata().map_err(|error| {
            Error::Failed(format!(
                "Could not read frame {}, {}: {error}",
                run.first + 1,
                run.path.display()
            ))
        })?;
    }
    Ok(())
}

fn runs<'a>(frames: &'a [PathBuf], gains: &[f32], parts: &[f32], things: &[usize]) -> Vec<Run<'a>> {
    let mut runs: Vec<Run> = Vec::new();
    for (first, path) in frames.iter().enumerate() {
        let gain = gains.get(first).copied().unwrap_or(1.0);
        let part = parts.get(first).copied().unwrap_or(0.5);
        let thing = things.get(first).copied().unwrap_or(0);
        match runs.last_mut() {
            Some(run) if run.path == path && run.gain == gain && run.part == part && run.thing == thing => run.count += 1,
            _ => runs.push(Run { path, gain, part, thing, first, count: 1 }),
        }
    }
    runs
}

fn thread_count(runs: &[Run]) -> usize {
    thread::available_parallelism().map_or(4, NonZero::get).min(MAX_THREADS).min(runs.len())
}

// ---- Video ----

fn export_video(
    spec: &ExportSpec, runs: &[Run], out: &Path, parent: &Path, progress: &Progress,
) -> Result<()> {
    let ffmpeg = require_tool("ffmpeg")?;
    let codec = match spec.format {
        Format::Mov => prores_args(),
        Format::Gif => Vec::new(),
        _ => h264_args(spec, has_encoder(&ffmpeg, "libx264", progress)?),
    };
    let scratch = scratch_dir(parent)?;
    let file = scratch.path().join("video");
    // Both codecs halve the colour resolution, so sides must be even.
    let (width, height) = (spec.width.next_multiple_of(2), spec.height.next_multiple_of(2));

    let input = || {
        let mut command = Command::new(&ffmpeg);
        command.args(["-v", "error", "-nostats", "-f", "rawvideo", "-pixel_format", "rgb24"]);
        command.args(["-video_size", &format!("{width}x{height}")]);
        command.args(["-framerate", &rate(spec.fps), "-i", "pipe:0"]);
        command
    };
    let mut command = input();
    if spec.format == Format::Gif {
        // Its 256 colours are chosen for this film; those of a standard palette look much worse.
        // In two goes, as in one ffmpeg would keep the whole film in memory.
        let palette = scratch.path().join("palette.png");
        let mut first = input();
        first.args(["-vf", "palettegen", "-update", "1", "-frames:v", "1"]).arg(ffmpeg_url(&palette)?);
        pour(spec, runs, &mut first, progress, 0.0..0.4)?;
        command.arg("-i").arg(ffmpeg_url(&palette)?);
        command.args(["-filter_complex", "[0:v][1:v]paletteuse=dither=sierra2_4a", "-loop", "0"]);
    } else {
        if let Some(sound) = &spec.sound {
            command.arg("-i").arg(ffmpeg_url(sound)?);
            command.args(["-map", "0:v", "-map", "1:a", "-c:a"]);
            command.args(if spec.format == Format::Mov {
                &["pcm_s16le"][..]
            } else if has_encoder(&ffmpeg, "aac_at", progress)? {
                &["aac_at", "-b:a", "192k"][..]
            } else {
                // Not the default way: that of ffmpeg 9.1 never ends when a sound begins after silence,
                // and "twoloop" does not always.
                &["aac", "-aac_coder", "fast", "-b:a", "192k"][..]
            });
        }
        command.args([
            "-vf",
            "scale=flags=lanczos+accurate_rnd+full_chroma_int:out_color_matrix=bt709:out_range=tv,\
             setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
        ]);
        command.args(codec);
        command.args(["-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709"]);
        command.args(["-color_range", "tv", "-fps_mode", "passthrough"]);
    }
    command.args(["-f", spec.format.extension()]).arg(ffmpeg_url(&file)?);
    let from = if spec.format == Format::Gif { 0.4 } else { 0.0 };
    pour(spec, runs, &mut command, progress, from..0.99)?;
    fs::rename(&file, out).map_err(|error| failed("write", out, error))
}

/// Runs ffmpeg with all frames as its input. `share` is the part of the progress that this is.
fn pour(
    spec: &ExportSpec, runs: &[Run], command: &mut Command, progress: &Progress, share: Range<f32>,
) -> Result<()> {
    let mut job = Job::spawn("ffmpeg", command, Stdio::piped())?;
    let stdin = job.take_stdin();
    let feeding_failed = AtomicBool::new(false);
    let (fed, encoded) = thread::scope(|scope| {
        let feeder = scope.spawn(|| {
            let fed = feed(spec, runs, stdin, progress, share);
            feeding_failed.store(fed.is_err(), Ordering::Relaxed);
            fed
        });
        // Returns once ffmpeg is gone, which also frees a feeder stuck writing to it.
        let encoded = job
            .finish(|| progress.is_cancelled() || feeding_failed.load(Ordering::Relaxed), |_| {});
        (feeder.join().expect("feeding does not panic"), encoded)
    });
    if progress.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let fed = fed?;
    encoded?;
    if fed != spec.frames.len() {
        return Err(Error::Failed("ffmpeg stopped before the last frame".into()));
    }
    Ok(())
}

/// Writes all frames to ffmpeg in order; returns how many it took. Fewer than all if ffmpeg quit,
/// in which case ffmpeg knows the reason.
fn feed(
    spec: &ExportSpec, runs: &[Run], mut stdin: ChildStdin, progress: &Progress, share: Range<f32>,
) -> Result<usize> {
    let threads = thread_count(runs);
    thread::scope(|scope| {
        // Thread k decodes every run whose index is k modulo the number of threads, and hands
        // each over before starting the next. Taking turns restores the order.
        let decoders: Vec<_> = (0..threads)
            .map(|index| {
                let (sender, receiver) = sync_channel(0);
                scope.spawn(move || {
                    let mut loader = Loader::of(spec);
                    for run in runs.iter().skip(index).step_by(threads) {
                        let picture = run.load(&mut loader, spec).map(pad_to_even);
                        if sender.send(picture).is_err() {
                            break;
                        }
                    }
                });
                receiver
            })
            .collect();

        let mut written = 0;
        for (index, run) in runs.iter().enumerate() {
            let picture = decoders[index % threads]
                .recv()
                .map_err(|_| Error::Failed("A decoding thread stopped".into()))??;
            for _ in 0..run.count {
                match stdin.write_all(&picture) {
                    Ok(()) => written += 1,
                    Err(error) if error.kind() == ErrorKind::BrokenPipe => return Ok(written),
                    Err(error) => return Err(error.into()),
                }
                let part = written as f32 / spec.frames.len() as f32;
                progress.set(share.start + (share.end - share.start) * part);
            }
        }
        Ok(written)
    })
}

/// Repeats the last column or row, which shows less than a black line or a rescale.
fn pad_to_even(picture: RgbImage) -> RgbImage {
    let (width, height) = picture.dimensions();
    if width % 2 == 0 && height % 2 == 0 {
        return picture;
    }
    RgbImage::from_fn(width.next_multiple_of(2), height.next_multiple_of(2), |x, y| {
        *picture.get_pixel(x.min(width - 1), y.min(height - 1))
    })
}

/// As ffmpeg wants it. It finds the exact fraction for a decimal by itself, but 23.976 and the
/// like are short for a rate that is not quite that.
fn rate(fps: f64) -> String {
    let nominal = fps.round();
    if fps != nominal && (nominal * 1000.0 / 1001.0 - fps).abs() < 0.0006 {
        format!("{}/1001", nominal * 1000.0)
    } else {
        fps.to_string()
    }
}

fn has_encoder(ffmpeg: &Path, name: &str, progress: &Progress) -> Result<bool> {
    let mut found = false;
    run("ffmpeg", Command::new(ffmpeg).args(["-v", "error", "-encoders"]), progress, |line| {
        found |= line.split_whitespace().nth(1) == Some(name);
    })?;
    Ok(found)
}

fn h264_args(spec: &ExportSpec, libx264: bool) -> Vec<String> {
    let args = if libx264 {
        "-c:v libx264 -preset medium -crf 16".into()
    } else {
        // Apple's encoder has a constant-quality mode only on some machines. A quarter bit per
        // pixel is generous, more so for low rates, where frames differ more.
        let pixels = f64::from(spec.width) * f64::from(spec.height) * spec.fps.max(24.0);
        let bitrate = (pixels * 0.25).clamp(1e6, 2e8) as u64;
        format!("-c:v h264_videotoolbox -allow_sw 1 -b:v {bitrate}")
    };
    format!("{args} -pix_fmt yuv420p -movflags +faststart").split(' ').map(String::from).collect()
}

fn prores_args() -> Vec<String> {
    "-c:v prores_ks -profile:v 3 -vendor apl0 -pix_fmt yuv422p10le"
        .split(' ')
        .map(String::from)
        .collect()
}

// ---- Image sequence ----

fn export_sequence(
    spec: &ExportSpec, runs: &[Run], out: &Path, parent: &Path, progress: &Progress,
) -> Result<()> {
    let exists = out.is_dir();
    let scratch = scratch_dir(if exists { out } else { parent })?;
    // The scratch folder itself is private to the user; this one gets normal permissions.
    let folder = scratch.path().join("frames");
    fs::create_dir(&folder)?;

    let digits = spec.frames.len().to_string().len().max(4);
    let stem = safe_stem(&spec.name);
    let names: Vec<String> = (1..=spec.frames.len())
        .map(|number| format!("{stem}_{number:0digits$}.{}", spec.format.extension()))
        .collect();

    let next = AtomicUsize::new(0);
    let written = AtomicUsize::new(0);
    let failure = Mutex::new(None);
    let write_runs = || -> Result<()> {
        let mut loader = Loader::of(spec);
        while let Some(run) = runs.get(next.fetch_add(1, Ordering::Relaxed)) {
            let picture = encode(&run.load(&mut loader, spec)?, spec.format)
                .map_err(|error| failed("convert", run.path, error))?;
            for name in &names[run.first..run.first + run.count] {
                if progress.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                let file = folder.join(name);
                fs::write(&file, &picture).map_err(|error| failed("write", &file, error))?;
                let written = written.fetch_add(1, Ordering::Relaxed) + 1;
                progress.set(written as f32 / names.len() as f32 * 0.99);
            }
        }
        Ok(())
    };
    thread::scope(|scope| {
        for _ in 0..thread_count(runs) {
            scope.spawn(|| {
                if let Err(error) = write_runs() {
                    // Leaves nothing for the other threads to start on.
                    next.store(runs.len(), Ordering::Relaxed);
                    failure.lock().unwrap().get_or_insert(error);
                }
            });
        }
    });
    if progress.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if let Some(error) = failure.into_inner().unwrap() {
        return Err(error);
    }

    if exists {
        move_into(&folder, out, &names)?;
    } else {
        fs::rename(&folder, out).map_err(|error| failed("write", out, error))?;
    }
    Ok(())
}

fn encode(picture: &RgbImage, format: Format) -> image::ImageResult<Vec<u8>> {
    let format = match format {
        Format::Jpg => {
            let mut bytes = Vec::new();
            picture.write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY))?;
            return Ok(bytes);
        }
        Format::Png => ImageFormat::Png,
        Format::Tiff => ImageFormat::Tiff,
        Format::Bmp => ImageFormat::Bmp,
        // The image crate only writes lossless WebP.
        Format::Webp => ImageFormat::WebP,
        Format::Mp4 | Format::Mov | Format::Gif => unreachable!("videos are written by ffmpeg"),
    };
    let mut bytes = Cursor::new(Vec::new());
    picture.write_to(&mut bytes, format)?;
    Ok(bytes.into_inner())
}

/// A file-name stem that stays in its folder and works on other systems too.
fn safe_stem(name: &str) -> String {
    let mut stem: String = name
        .trim()
        .trim_start_matches('.')
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    // File systems allow 255 bytes for the whole name.
    stem.truncate(stem.floor_char_boundary(200));
    if stem.is_empty() { "frame".into() } else { stem }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_cannot_leave_the_folder() {
        for (name, stem) in [
            ("My film", "My film"),
            ("../../etc/passwd", "_.._etc_passwd"),
            ("..", "frame"),
            ("", "frame"),
            ("/abs", "_abs"),
            ("a\0b\nc:d", "a_b_c_d"),
            ("50%d ü", "50%d ü"),
        ] {
            assert_eq!(safe_stem(name), stem);
        }
        assert_eq!(safe_stem(&"ü".repeat(300)).len(), 200);
    }

    #[test]
    fn rates_are_exact() {
        assert_eq!(rate(12.0), "12");
        assert_eq!(rate(12.5), "12.5");
        assert_eq!(rate(23.976), "24000/1001");
        assert_eq!(rate(24000.0 / 1001.0), "24000/1001");
        assert_eq!(rate(29.97), "30000/1001");
        assert_eq!(rate(59.94), "60000/1001");
        assert_eq!(rate(0.5), "0.5");
        assert_eq!(rate(23.98), "23.98");
    }

    #[test]
    fn repeats_become_one_run() {
        let frames = ["a", "a", "b", "a"].map(PathBuf::from);
        let summary = |gains: &[f32]| -> Vec<_> {
            runs(&frames, gains, &[], &[]).iter().map(|run| (run.first, run.count)).collect()
        };
        assert_eq!(summary(&[]), [(0, 2), (2, 1), (3, 1)]);
        assert_eq!(summary(&[1.0, 1.1, 1.0, 1.0]), [(0, 1), (1, 1), (2, 1), (3, 1)]);
    }

    #[test]
    fn odd_sides_repeat_the_edge() {
        let picture = RgbImage::from_fn(3, 1, |x, _| image::Rgb([x as u8; 3]));
        let padded = pad_to_even(picture);
        assert_eq!(padded.dimensions(), (4, 2));
        assert_eq!(padded.get_pixel(3, 1).0, [2; 3]);
    }
}
