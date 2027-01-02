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
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ImageFormat, Rgba, RgbaImage, RgbImage};

use crate::encoding::{Audio, Codec, Dither, PngLevel, Speed, TiffCompression};
use crate::files::{failed, ffmpeg_url, move_into, scratch_dir};
use crate::pictures::Loader;
use crate::process::{Job, run};
use crate::tools::require_tool;
use crate::{Error, ExportSpec, Format, Progress, Result, gain_table};

const MAX_SIDE: u32 = 16384;
/// Each decoding thread holds about one picture, so this bounds memory too.
const MAX_THREADS: usize = 8;

/// The same source shown for one or more frames in a row; decoded once.
struct Run<'a> {
    path: &'a Path,
    gain: f32,
    /// See [`ExportSpec::parts`].
    part: f32,
    /// See [`crate::Over::looks`].
    look: u64,
    /// Index of its first frame.
    first: usize,
    count: usize,
}

impl Run<'_> {
    fn load(&self, spec: &ExportSpec, loader: &mut Loader) -> Result<Picture> {
        let mut base = None;
        if !self.path.as_os_str().is_empty() {
            let mut picture = loader.load_part(self.path, self.part)?;
            if self.gain != 1.0 {
                let table = gain_table(self.gain);
                picture.iter_mut().for_each(|value| *value = table[usize::from(*value)]);
            }
            base = Some(picture);
        }
        let over = spec.over.as_ref().filter(|_| self.look != 0);
        let alpha = spec.has_alpha();
        let (width, height) = loader.size();
        let ground = match spec.ground {
            Some([r, g, b]) => Rgba([r, g, b, 255]),
            None if alpha => Rgba([0; 4]),
            None => Rgba([0, 0, 0, 255]),
        };
        let mut picture = match base {
            Some(picture) if over.is_none() && !alpha => return Ok(Picture::Plain(picture)),
            Some(picture) => image::DynamicImage::ImageRgb8(picture).into_rgba8(),
            None => RgbaImage::from_pixel(width, height, ground),
        };
        if let Some(over) = over {
            (over.paint)(self.first, loader.window(self.part), &mut picture).map_err(Error::Failed)?;
        }
        if !alpha {
            // All of it has a picture or a color under it.
            return Ok(Picture::Plain(image::DynamicImage::ImageRgba8(picture).into_rgb8()));
        }
        for Rgba([r, g, b, a]) in picture.pixels_mut() {
            let full = |v: &mut u8| *v = ((u32::from(*v) * 255 + u32::from(*a) / 2) / u32::from(*a).max(1)).min(255) as u8;
            [r, g, b].into_iter().for_each(full);
        }
        Ok(Picture::Transparent(picture))
    }
}

enum Picture {
    Plain(RgbImage),
    Transparent(RgbaImage),
}

impl Picture {
    fn bytes(&self) -> &[u8] {
        match self {
            Picture::Plain(picture) => picture,
            Picture::Transparent(picture) => picture,
        }
    }
    fn padded(self) -> Picture {
        match self {
            Picture::Plain(picture) => Picture::Plain(pad_to_even(picture)),
            Picture::Transparent(picture) => Picture::Transparent(pad_to_even(picture)),
        }
    }
}

pub fn export(spec: &ExportSpec, progress: &Progress) -> Result<PathBuf> {
    check(spec)?;
    let runs = runs(spec);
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
    if spec.over.as_ref().is_some_and(|over| over.looks.len() != spec.frames.len()) {
        return fail("It must be known for each frame what is over it".into());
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
    for run in runs(spec).iter().filter(|run| !run.path.as_os_str().is_empty()) {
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

fn runs(spec: &ExportSpec) -> Vec<Run<'_>> {
    let mut runs: Vec<Run> = Vec::new();
    for (first, path) in spec.frames.iter().enumerate() {
        let gain = spec.gains.get(first).copied().unwrap_or(1.0);
        let part = spec.parts.get(first).copied().unwrap_or(0.5);
        let look = spec.over.as_ref().map_or(0, |over| over.looks[first]);
        match runs.last_mut() {
            Some(run) if run.path == path && (run.gain, run.part, run.look) == (gain, part, look) => run.count += 1,
            _ => runs.push(Run { path, gain, part, look, first, count: 1 }),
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
    let encoder = match spec.encoding.codec(spec.format) {
        Some(codec) => Some(Encoder::find(codec, &ffmpeg, progress)?),
        None => None,
    };
    let scratch = scratch_dir(parent)?;
    let file = scratch.path().join("video");
    // Most codecs halve the colour resolution, so sides must be even.
    let (width, height) = (spec.width.next_multiple_of(2), spec.height.next_multiple_of(2));

    let input = || {
        let mut command = Command::new(&ffmpeg);
        command.args(["-v", "error", "-nostats", "-f", "rawvideo", "-pixel_format", if spec.has_alpha() { "rgba" } else { "rgb24" }]);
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
        first.args(["-vf", &format!("palettegen=max_colors={}", spec.encoding.colors), "-update", "1", "-frames:v", "1"]).arg(ffmpeg_url(&palette)?);
        pour(spec, runs, &mut first, progress, 0.0..0.4)?;
        command.arg("-i").arg(ffmpeg_url(&palette)?);
        let dither = match spec.encoding.dither {
            Dither::None => "none",
            Dither::Bayer => "bayer",
            Dither::FloydSteinberg => "floyd_steinberg",
            Dither::Sierra => "sierra2_4a",
        };
        command.args(["-filter_complex", &format!("[0:v][1:v]paletteuse=dither={dither}")]);
        command.args(["-loop", if spec.encoding.repeat { "0" } else { "-1" }]);
    }
    let picture = |command: &mut Command, args: Vec<String>| {
        command.args([
            "-vf",
            "scale=flags=lanczos+accurate_rnd+full_chroma_int:out_color_matrix=bt709:out_range=tv,\
             setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
        ]);
        command.args(args);
        command.args(["-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709"]);
        command.args(["-color_range", "tv", "-fps_mode", "passthrough"]);
        // Where the notes from the first of two passes are kept.
        command.current_dir(scratch.path());
        // AV1's talks a lot.
        command.env("SVT_LOG", "1");
    };
    let mut done = if spec.format == Format::Gif { 0.4 } else { 0.0 };
    if let Some(encoder) = &encoder {
        let two = encoder.has_passes() && spec.encoding.bitrate.is_some();
        if two {
            let mut first = input();
            picture(&mut first, encoder.args(spec, Some(1)));
            first.args(["-f", "null", "-"]);
            pour(spec, runs, &mut first, progress, 0.0..0.4)?;
            done = 0.4;
        }
        if let Some(sound) = &spec.sound {
            command.arg("-i").arg(ffmpeg_url(sound)?);
            command.args(["-map", "0:v", "-map", "1:a", "-c:a"]);
            if spec.encoding.audio(spec.format) == Audio::Pcm {
                command.arg("pcm_s16le");
            } else {
                // Not the default way of "aac": that of ffmpeg 9.1 never ends when a sound begins after
                // silence, and "twoloop" does not always.
                let apple = has_encoder(&ffmpeg, "aac_at", progress)?;
                command.args(if apple { &["aac_at"][..] } else { &["aac", "-aac_coder", "fast"][..] });
                command.args(["-b:a", &format!("{}k", spec.encoding.audio_bitrate)]);
            }
        }
        picture(&mut command, encoder.args(spec, two.then_some(2)));
    }
    command.args(["-f", spec.format.extension()]).arg(ffmpeg_url(&file)?);
    pour(spec, runs, &mut command, progress, done..0.99)?;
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
                        let picture = run.load(spec, &mut loader).map(Picture::padded);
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
                match stdin.write_all(picture.bytes()) {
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
fn pad_to_even<P: image::Pixel<Subpixel = u8>>(picture: image::ImageBuffer<P, Vec<u8>>) -> image::ImageBuffer<P, Vec<u8>> {
    let (width, height) = picture.dimensions();
    if width % 2 == 0 && height % 2 == 0 {
        return picture;
    }
    image::ImageBuffer::from_fn(width.next_multiple_of(2), height.next_multiple_of(2), |x, y| {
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

/// A codec, and which of ffmpeg's encoders makes it.
struct Encoder {
    codec: Codec,
    /// Apple's, for want of the better one.
    apple: bool,
}

impl Encoder {
    fn find(codec: Codec, ffmpeg: &Path, progress: &Progress) -> Result<Encoder> {
        let wanted = match codec {
            Codec::H264 => "libx264",
            Codec::H265 => "libx265",
            Codec::Av1 => "libsvtav1",
            _ => return Ok(Encoder { codec, apple: false }),
        };
        let found = has_encoder(ffmpeg, wanted, progress)?;
        if !found && codec == Codec::Av1 {
            return Err(Error::Failed("This ffmpeg cannot make AV1: it lacks libsvtav1. Choose another codec.".into()));
        }
        Ok(Encoder { codec, apple: !found })
    }

    /// Whether it hits a bitrate better when it has seen the whole film before.
    fn has_passes(&self) -> bool {
        !self.apple && matches!(self.codec, Codec::H264 | Codec::H265)
    }

    fn args(&self, spec: &ExportSpec, pass: Option<u32>) -> Vec<String> {
        let e = &spec.encoding;
        if let Some((profile, _)) = self.codec.prores() {
            let pixels = match profile {
                4.. if spec.has_alpha() => "yuva444p10le -alpha_bits 16",
                4.. => "yuv444p10le",
                _ => "yuv422p10le",
            };
            return words(&format!("-c:v prores_ks -profile:v {profile} -vendor apl0 -pix_fmt {pixels}"));
        }
        let ten = e.ten_bit && self.codec.has_ten_bit();
        let crf = e.crf(self.codec);
        let rate = e.bitrate.map(|megabits| (megabits * 1e6) as u64);
        let mut args = if self.apple {
            // It has a constant quality only on some machines. A quarter bit per pixel is generous, more
            // so for low rates, where frames differ more; six steps of quality halve that.
            let pixels = f64::from(spec.width) * f64::from(spec.height) * spec.fps.max(24.0);
            let steps = f64::from(self.codec.default_crf()) - f64::from(crf);
            let rate = rate.unwrap_or((pixels * 0.25 * (steps / 6.0).exp2()).clamp(1e5, 2e8) as u64);
            let name = if self.codec == Codec::H264 { "h264" } else { "hevc" };
            format!("-c:v {name}_videotoolbox -allow_sw 1 -b:v {rate}")
        } else {
            let (name, presets) = match self.codec {
                Codec::H265 => ("libx265", ["fast", "medium", "slow", "slower"]),
                Codec::Av1 => ("libsvtav1", ["8", "6", "4", "2"]),
                _ => ("libx264", ["fast", "medium", "slow", "veryslow"]),
            };
            let preset = presets[match e.speed {
                Speed::Fast => 0,
                Speed::Medium => 1,
                Speed::Slow => 2,
                Speed::VerySlow => 3,
            }];
            let quality = rate.map_or(format!("-crf {crf}"), |rate| format!("-b:v {rate}"));
            format!("-c:v {name} -preset {preset} {quality}")
        };
        match (self.codec, pass) {
            (Codec::H265, _) if !self.apple => {
                args += " -x265-params log-level=error";
                if let Some(pass) = pass {
                    args += &format!(":pass={pass}:stats=pass.log");
                }
            }
            (_, Some(pass)) => args += &format!(" -pass {pass} -passlogfile pass"),
            _ => {}
        }
        if let Some(frames) = e.keyframes {
            args += &format!(" -g {frames}");
        }
        if self.codec == Codec::H265 {
            // Or QuickTime does not know it.
            args += " -tag:v hvc1";
        }
        args += match (ten, self.apple) {
            (true, true) => " -pix_fmt p010le",
            (true, false) => " -pix_fmt yuv420p10le",
            _ => " -pix_fmt yuv420p",
        };
        if pass != Some(1) {
            args += " -movflags +faststart";
        }
        words(&args)
    }
}

fn words(args: &str) -> Vec<String> {
    args.split(' ').map(String::from).collect()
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
            let picture = encode(&run.load(spec, &mut loader)?, spec)
                .map_err(|error| Error::Failed(format!("Could not write frame {}: {error}", run.first + 1)))?;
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

fn encode(picture: &Picture, spec: &ExportSpec) -> std::result::Result<Vec<u8>, Box<dyn std::error::Error>> {
    let e = &spec.encoding;
    let (picture, transparent) = match picture {
        Picture::Plain(picture) => (picture, None),
        Picture::Transparent(picture) => (&RgbImage::default(), Some(picture)),
    };
    let (width, height) = transparent.map_or(picture.dimensions(), |t| t.dimensions());
    let mut bytes = Cursor::new(Vec::new());
    match spec.format {
        Format::Jpg => picture.write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, e.quality.clamp(1, 100) as u8))?,
        Format::Png => {
            let level = match e.png {
                PngLevel::Fast => CompressionType::Fast,
                PngLevel::Balanced => CompressionType::Default,
                PngLevel::High => CompressionType::Best,
            };
            let encoder = PngEncoder::new_with_quality(&mut bytes, level, FilterType::Adaptive);
            match transparent {
                Some(picture) => picture.write_with_encoder(encoder)?,
                None => picture.write_with_encoder(encoder)?,
            }
        }
        Format::Tiff => {
            use tiff::encoder::{Compression, DeflateLevel, Predictor, TiffEncoder, colortype::{RGB8, RGBA8}};
            let (compression, predictor) = match e.tiff {
                TiffCompression::None => (Compression::Uncompressed, Predictor::None),
                TiffCompression::Lzw => (Compression::Lzw, Predictor::Horizontal),
                TiffCompression::Deflate => (Compression::Deflate(DeflateLevel::Balanced), Predictor::Horizontal),
            };
            let mut encoder = TiffEncoder::new(&mut bytes)?.with_compression(compression).with_predictor(predictor);
            match transparent {
                Some(picture) => {
                    let mut image = encoder.new_image::<RGBA8>(width, height)?;
                    // Says that the fourth value is transparency, and the others are not multiplied with it.
                    image.encoder().write_tag(tiff::tags::Tag::ExtraSamples, &[2u16][..])?;
                    image.write_data(picture)?;
                }
                None => encoder.write_image::<RGB8>(width, height, picture)?,
            }
        }
        Format::Bmp => picture.write_to(&mut bytes, ImageFormat::Bmp)?,
        Format::Webp => {
            let encoder = match transparent {
                Some(picture) => webp::Encoder::from_rgba(picture, width, height),
                None => webp::Encoder::from_rgb(picture, width, height),
            };
            let made = encoder.encode_simple(e.lossless, e.quality.clamp(1, 100) as f32);
            return Ok(made.map_err(|error| format!("{error:?}"))?.to_vec());
        }
        Format::Mp4 | Format::Mov | Format::Gif => unreachable!("videos are written by ffmpeg"),
    }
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
        let summary = |gains: &[f32], looks: [u64; 4]| -> Vec<_> {
            let spec = ExportSpec {
                frames: ["a", "a", "b", "a"].map(PathBuf::from).to_vec(),
                gains: gains.to_vec(),
                over: Some(crate::Over { looks: looks.to_vec(), paint: Box::new(|_, _, _| Ok(())) }),
                fps: 12.0, width: 2, height: 2, whole: None, parts: Vec::new(), ground: None, format: Format::Png,
                encoding: Default::default(), sound: None, out: PathBuf::new(), name: String::new(),
            };
            runs(&spec).iter().map(|run| (run.first, run.count)).collect()
        };
        assert_eq!(summary(&[], [0; 4]), [(0, 2), (2, 1), (3, 1)]);
        assert_eq!(summary(&[1.0, 1.1, 1.0, 1.0], [0; 4]), [(0, 1), (1, 1), (2, 1), (3, 1)]);
        assert_eq!(summary(&[], [5, 6, 6, 6]), [(0, 1), (1, 1), (2, 1), (3, 1)]);
    }

    #[test]
    fn odd_sides_repeat_the_edge() {
        let picture = RgbImage::from_fn(3, 1, |x, _| image::Rgb([x as u8; 3]));
        let padded = pad_to_even(picture);
        assert_eq!(padded.dimensions(), (4, 2));
        assert_eq!(padded.get_pixel(3, 1).0, [2; 3]);
    }
}
