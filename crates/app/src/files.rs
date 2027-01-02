//! Bringing pictures into a project folder. Runs on worker threads.

use fast_image_resize as fir;
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage, metadata::Orientation};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use stopenmotion_core::even::{self, GRID};
use stopenmotion_media::Progress;

pub const IMAGES: &[&str] = &["jpg", "jpeg", "png", "tif", "tiff", "webp", "bmp"];
pub const VIDEOS: &[&str] = &["mp4", "mov", "m4v", "mkv", "webm", "avi", "mpg", "mpeg", "gif"];

pub const SOUNDS: &[&str] = &["wav", "mp3", "m4a", "aac", "flac", "ogg", "opus", "aif", "aiff", "caf", "wma"];

pub fn is_sound(path: &Path) -> bool {
    SOUNDS.contains(&extension(path).as_str())
}
pub fn extension(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}
pub fn is_image(path: &Path) -> bool {
    IMAGES.contains(&extension(path).as_str())
}
pub fn is_video(path: &Path) -> bool {
    VIDEOS.contains(&extension(path).as_str())
}

/// The images among `paths`, folders opened, each folder's files in natural order (2 before 10).
pub fn find_images(paths: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut inside: Vec<PathBuf> = fs::read_dir(path)?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && is_image(p) && !hidden(p))
                .collect();
            inside.sort_by_cached_key(|p| natural_key(&p.file_name().unwrap_or_default().to_string_lossy()));
            found.extend(inside);
        } else {
            found.push(path.clone());
        }
    }
    Ok(found)
}

fn hidden(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

/// Sorts digit runs by value: (text, number) pairs.
pub fn natural_key(name: &str) -> Vec<(String, u128)> {
    let mut key = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let text_end = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
        let (text, tail) = rest.split_at(text_end);
        let number_end = tail.find(|c: char| !c.is_ascii_digit()).unwrap_or(tail.len());
        let (number, tail) = tail.split_at(number_end);
        key.push((text.to_lowercase(), number.parse().unwrap_or(0)));
        rest = tail;
    }
    key
}

/// Creates a new, numbered file in `dir`. Never touches one that is already there.
pub fn claim(dir: &Path, ext: &str) -> io::Result<(File, String)> {
    let mut n = fs::read_dir(dir)?.count() as u64 + 1;
    loop {
        let name = format!("{n:06}.{ext}");
        match OpenOptions::new().write(true).create_new(true).open(dir.join(&name)) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            result => return result.map(|file| (file, name)),
        }
    }
}

/// The pictures in a film's folder that the film does not show, newest first: deleted ones, those
/// that were taken again, and what undo took back.
pub fn unused(dir: &Path, project: &stopenmotion_core::Project) -> Vec<PathBuf> {
    let used: std::collections::HashSet<String> = project.frames.iter().flat_map(|f| f.pictures().into_values()).collect();
    let files = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = files
        .filter(|p| p.is_file() && is_image(p) && !hidden(p))
        .filter(|p| p.file_name().is_some_and(|n| !used.contains(&*n.to_string_lossy())))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, p)| p).collect()
}

/// Copies a picture within a folder and returns the name of the copy. Where the disk can, as on a Mac, both share
/// their room until one is changed.
pub fn copy_picture(dir: &Path, name: &str) -> io::Result<String> {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("png");
    // Only a file that is not there yet can share its room, so it gets its name afterwards.
    let part = dir.join(format!(".copy-{}.{ext}", std::process::id()));
    let _ = fs::remove_file(&part);
    let done = fs::copy(dir.join(name), &part).and_then(|_| {
        let (_, new) = claim(dir, ext)?;
        fs::rename(&part, dir.join(&new)).inspect_err(|_| drop(fs::remove_file(dir.join(&new))))?;
        Ok(new)
    });
    done.inspect_err(|_| drop(fs::remove_file(&part)))
}

/// Runs `write` on a newly claimed file and removes the file again if that fails.
fn write_claimed(
    dir: &Path, ext: &str, write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<String> {
    let (mut file, name) = claim(dir, ext)?;
    write(&mut file).and_then(|()| file.sync_all()).inspect_err(|_| {
        let _ = fs::remove_file(dir.join(&name));
    })?;
    Ok(name)
}

/// Saves RGBA camera pixels without loss. Returns the file name.
pub fn save_capture(dir: &Path, width: u32, height: u32, rgba: &[u8]) -> io::Result<String> {
    let rgb: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    write_claimed(dir, "png", |file| write_png(file, width, height, &rgb))
}

/// Saves a photo exactly as the camera made it, except one that is marked as turned, as not every
/// program looks at that mark. Returns the file name and size.
pub fn save_photo(dir: &Path, jpeg: &[u8]) -> Result<(String, (u32, u32)), String> {
    let mut decoder = ImageReader::with_format(io::Cursor::new(jpeg), image::ImageFormat::Jpeg)
        .into_decoder()
        .map_err(|e| format!("The camera sent a damaged image ({e}). Capture it again."))?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut size = decoder.dimensions();
    let saved = if turned == Orientation::NoTransforms {
        write_claimed(dir, "jpg", |file| file.write_all(jpeg))
    } else {
        let mut image = DynamicImage::from_decoder(decoder)
            .map_err(|e| format!("The camera sent a damaged image ({e}). Capture it again."))?;
        image.apply_orientation(turned);
        let rgb = image.into_rgb8();
        size = rgb.dimensions();
        write_claimed(dir, "png", |file| write_png(file, size.0, size.1, &rgb))
    };
    saved.map(|name| (name, size)).map_err(|e| format!("The frame could not be saved: {e}"))
}

pub fn write_png(out: impl Write, width: u32, height: u32, rgb: &[u8]) -> io::Result<()> {
    let mut encoder = png::Encoder::new(BufWriter::new(out), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgb)?;
    writer.finish()?;
    Ok(())
}

/// Reads an image the right way up.
pub fn read_upright(path: &Path) -> Result<(DynamicImage, Orientation), String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let reader = ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| fail(&e))?;
    let mut decoder = reader.into_decoder().map_err(|e| fail(&e))?;
    stopenmotion_media::check_size(&decoder).map_err(|e| fail(&e))?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| fail(&e))?;
    image.apply_orientation(orientation);
    Ok((image, orientation))
}

pub struct Imported {
    pub files: Vec<String>,
    /// Size of the first one.
    pub size: (u32, u32),
    /// One message for each file that could not be used.
    pub skipped: Vec<String>,
}

/// Copies images into `dir`. Files are copied as they are when every reader will agree on how
/// they look; ones with a rotation tag or transparency are flattened first.
pub fn import_images(paths: &[PathBuf], dir: &Path, progress: &Progress) -> Result<Imported, String> {
    let found = find_images(paths).map_err(|e| e.to_string())?;
    let mut done = Imported { files: Vec::new(), size: (0, 0), skipped: Vec::new() };
    let undo = |done: &Imported| {
        for file in &done.files {
            let _ = fs::remove_file(dir.join(file));
        }
    };
    for (i, path) in found.iter().enumerate() {
        progress.set(i as f32 / found.len() as f32);
        if progress.is_cancelled() {
            undo(&done);
            return Err("cancelled".into());
        }
        let (image, orientation) = match read_upright(path) {
            Ok(read) => read,
            Err(e) => {
                done.skipped.push(e);
                continue;
            }
        };
        let as_is = orientation == Orientation::NoTransforms && !image.color().has_alpha() && is_image(path);
        let saved = if as_is {
            write_claimed(dir, &extension(path), |out| io::copy(&mut File::open(path)?, out).map(drop))
        } else {
            let rgb = flatten(&image);
            write_claimed(dir, "png", |out| write_png(out, rgb.width(), rgb.height(), &rgb))
        };
        match saved {
            Ok(name) => done.files.push(name),
            Err(e) => {
                undo(&done);
                return Err(format!("Could not copy {} into the project: {e}", path.display()));
            }
        }
        if done.files.len() == 1 {
            done.size = (image.width(), image.height());
        }
    }
    match (done.files.is_empty(), done.skipped.first()) {
        (false, _) => Ok(done),
        (true, Some(first)) => Err(format!("None of the images could be read. {first}")),
        (true, None) => Err("There are no images there (jpg, png, tiff, webp or bmp)".into()),
    }
}

/// Transparent parts become black, as they would in an export.
fn flatten(image: &DynamicImage) -> RgbImage {
    let rgba = image.to_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        image::Rgb([r, g, b].map(|c| (c as u16 * a as u16 / 255) as u8))
    })
}

/// Copies an image sequence into `dir` as `000001.<ext>`, ... Returns count, extension and size.
pub fn import_sequence(
    paths: &[PathBuf], dir: &Path, progress: &Progress,
) -> Result<(usize, String, (u32, u32)), String> {
    let found = find_images(paths).map_err(|e| e.to_string())?;
    if found.is_empty() {
        return Err("There are no images there (jpg, png, tiff, webp or bmp)".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut size = (0, 0);
    for (i, path) in found.iter().enumerate() {
        progress.set(i as f32 / found.len() as f32);
        if progress.is_cancelled() {
            return Err("cancelled".into());
        }
        // It may be in the film, so it has to be sharp. Many of them take a lot of room, though. PNG keeps transparency.
        let small = shrink(read_upright(path)?.0, if found.len() == 1 { 3840 } else { 1920 });
        if i == 0 {
            size = (small.width(), small.height());
        }
        let out = dir.join(format!("{:06}.png", i + 1));
        small.save(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    Ok((found.len(), "png".into(), size))
}

/// Scales down so that the longest side is at most `max`.
pub fn shrink(image: DynamicImage, max: u32) -> DynamicImage {
    let (w, h) = (image.width(), image.height());
    if w.max(h) <= max {
        return image;
    }
    let k = max as f64 / w.max(h) as f64;
    let side = |n: u32| ((n as f64 * k).round() as u32).max(1);
    let source = DynamicImage::ImageRgba8(image.into_rgba8());
    let mut out = DynamicImage::new_rgba8(side(w), side(h));
    let options =
        fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Bilinear));
    match fir::Resizer::new().resize(&source, &mut out, &options) {
        Ok(()) => out,
        Err(_) => source.thumbnail(max, max),
    }
}

/// How bright a picture is at each place of the grid. None if it cannot be read.
fn measure(path: &Path) -> Option<Arc<[f32]>> {
    // A decoder that panics on a damaged file must not take the others with it.
    let rgb = std::panic::catch_unwind(|| read_upright(path).ok().map(|(image, _)| image.into_rgb8())).ok()??;
    let (columns, rows) = GRID;
    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
    let mut sums = vec![(0u64, 0u64); columns * rows];
    for (y, line) in rgb.as_raw().chunks_exact(w.max(1) * 3).enumerate() {
        let places = &mut sums[y * rows / h * columns..][..columns];
        for (x, p) in line.as_chunks::<3>().0.iter().enumerate() {
            let (sum, count) = &mut places[x * columns / w];
            *sum += 299 * p[0] as u64 + 587 * p[1] as u64 + 114 * p[2] as u64;
            *count += 1;
        }
    }
    Some(sums.iter().map(|(sum, count)| *sum as f32 / (1000 * (*count).max(1)) as f32).collect())
}

/// By file name; None for one that cannot be read.
pub type Levels = HashMap<String, Option<Arc<[f32]>>>;

/// Measures pictures on several threads, handing each to `done` as it is ready.
pub fn measure_all(
    dir: &Path, files: &[String], stop: &(dyn Fn() -> bool + Sync),
    done: &(dyn Fn(String, Option<Arc<[f32]>>) + Sync),
) {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 6));
    std::thread::scope(|scope| {
        for _ in 0..threads.min(files.len()) {
            scope.spawn(|| {
                while !stop()
                    && let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    done(file.clone(), measure(&dir.join(file)));
                }
            });
        }
    });
}

/// The gain for each frame, given its file.
pub fn gains<'a>(files: impl Iterator<Item = &'a String>, levels: &Levels) -> Vec<f32> {
    let levels: Vec<_> = files.map(|f| levels.get(f).and_then(|l| l.as_deref())).collect();
    even::gains(&levels)
}

/// Turns a name into a folder or file name.
pub fn safe_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '-' } else { c })
        .take(80)
        .collect();
    let clean = clean.trim().trim_matches('.').trim();
    if clean.is_empty() { "Untitled".into() } else { clean.into() }
}

/// As [`free_path`], for a file with this ending.
pub fn free_name(parent: &Path, name: &str, ending: &str) -> PathBuf {
    let numbered = |n: usize| if n == 1 { format!("{name}{ending}") } else { format!("{name} {n}{ending}") };
    (1..).map(|n| parent.join(numbered(n))).find(|p| !p.exists()).expect("there is always a next number")
}

/// `dir/name`, or `dir/name 2` and so on when taken.
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let name = safe_name(name);
    std::iter::once(name.clone())
        .chain((2..).map(|n| format!("{name} {n}")))
        .map(|n| dir.join(n))
        .find(|p| !p.exists())
        .expect("an endless iterator")
}

/// Puts the home folder in place of a leading `~`.
pub fn expand(path: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => crate::settings::home().join(rest),
        Err(_) => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut names = ["a10.png", "a2.png", "A1.png", "b.png", "a2b.png"];
        names.sort_by_key(|n| natural_key(n));
        assert_eq!(names, ["A1.png", "a2.png", "a2b.png", "a10.png", "b.png"]);
    }

    #[test]
    fn claim_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("000002.png"), "mine").unwrap();
        let names: Vec<_> = (0..3).map(|_| claim(dir.path(), "png").unwrap().1).collect();
        assert_eq!(names, ["000003.png", "000004.png", "000005.png"]);
        assert_eq!(fs::read_to_string(dir.path().join("000002.png")).unwrap(), "mine");
    }

    #[test]
    fn import_copies_in_order_and_reports_bad_files() {
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for (n, shade) in [(1, 10), (2, 20), (10, 30)] {
            RgbImage::from_pixel(8, 6, image::Rgb([shade; 3])).save(from.path().join(format!("f{n}.png"))).unwrap();
        }
        fs::write(from.path().join("f3.jpg"), "not a picture").unwrap();
        fs::write(from.path().join("notes.txt"), "hello").unwrap();
        let done = import_images(&[from.path().into()], to.path(), &Progress::default()).unwrap();
        assert_eq!((done.files.len(), done.size, done.skipped.len()), (3, (8, 6), 1));
        let shades: Vec<u8> =
            done.files.iter().map(|f| image::open(to.path().join(f)).unwrap().to_rgb8()[(0, 0)].0[0]).collect();
        assert_eq!(shades, [10, 20, 30]);
        assert!(done.skipped[0].contains("f3.jpg"));
    }

    #[test]
    fn transparency_becomes_black() {
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = from.path().join("t.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 100, 0, 0])).save(&path).unwrap();
        let done = import_images(&[path], to.path(), &Progress::default()).unwrap();
        assert_eq!(image::open(to.path().join(&done.files[0])).unwrap().to_rgba8()[(1, 1)].0, [0, 0, 0, 255]);
    }

    #[test]
    fn capture_round_trips_without_loss() {
        let dir = tempfile::tempdir().unwrap();
        let rgba: Vec<u8> = (0..64 * 48).flat_map(|i| [i as u8, (i / 7) as u8, (i / 64) as u8, 255]).collect();
        let name = save_capture(dir.path(), 64, 48, &rgba).unwrap();
        assert_eq!(image::open(dir.path().join(name)).unwrap().to_rgba8().into_raw(), rgba);
    }

    #[test]
    fn names() {
        assert_eq!(safe_name("../../a:b"), "-..-a-b");
        assert_eq!(safe_name("  ..  "), "Untitled");
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("Film")).unwrap();
        assert_eq!(free_path(dir.path(), "Film"), dir.path().join("Film 2"));
    }

    #[test]
    fn shrink_keeps_shape_and_never_enlarges() {
        let big = shrink(DynamicImage::new_rgb8(4000, 1000), 1280);
        assert_eq!((big.width(), big.height()), (1280, 320));
        assert_eq!(shrink(DynamicImage::new_rgb8(40, 10), 1280).width(), 40);
    }
}
