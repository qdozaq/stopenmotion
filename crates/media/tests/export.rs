//! export in every format, checked with ffprobe and by decoding the result.

mod common;

use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use common::{assert_near, decode, names, solid, spec, stream};
use image::{Rgb, RgbImage};
use stopenmotion_media::{Error, ExportSpec, Format, Progress, export, probe};
use tempfile::tempdir;

/// Other users may read what was exported, where files have such rights.
#[track_caller]
fn assert_others_can(rights: u32, path: &std::path::Path) {
    #[cfg(unix)]
    {
        let mode = std::os::unix::fs::PermissionsExt::mode(&fs::metadata(path).unwrap().permissions());
        assert_eq!(mode & rights, rights);
    }
    #[cfg(not(unix))]
    let _ = (rights, path);
}

const RED: [u8; 3] = [255, 0, 0];
const COLORS: [[u8; 3]; 6] =
    [RED, [0, 255, 0], [0, 0, 255], [255, 255, 255], [128, 128, 128], [30, 90, 200]];

#[test]
fn videos_keep_count_size_rate_and_colour() {
    let dir = tempdir().unwrap();
    let frames: Vec<PathBuf> = COLORS
        .iter()
        .enumerate()
        .map(|(i, &color)| solid(&dir.path().join(format!("{i}.png")), 64, 48, color))
        .collect();
    for (format, codec, pixels) in
        [(Format::Mp4, "h264", "yuv420p"), (Format::Mov, "prores", "yuv422p10le")]
    {
        let out = dir.path().join(format!("film.{}", format.extension()));
        let progress = Progress::default();
        assert_eq!(export(&spec(frames.clone(), format, out.clone()), &progress).unwrap(), out);
        assert_eq!(progress.get(), 1.0);
        assert_eq!(stream(&out, "codec_name"), codec);
        assert_eq!(stream(&out, "pix_fmt"), pixels);
        assert_eq!(stream(&out, "nb_read_frames"), "6");
        assert_eq!(stream(&out, "avg_frame_rate"), "12/1");
        assert_eq!(stream(&out, "color_range"), "tv");
        for tag in ["color_space", "color_primaries", "color_transfer"] {
            assert_eq!(stream(&out, tag), "bt709", "{format:?} {tag}");
        }
        assert_others_can(0o044, &out);
        let info = probe(&out).unwrap();
        assert_eq!((info.width, info.height), (64, 48));
        assert!((info.duration - 0.5).abs() < 0.001, "{info:?}");
        for (picture, color) in
            decode(&out, &dir.path().join(format.extension())).iter().zip(COLORS)
        {
            assert_near(*picture.get_pixel(32, 24), color, 4, format.extension());
        }
    }
    assert_eq!(stream(&dir.path().join("film.mov"), "profile"), "HQ");
    let mp4 = fs::read(dir.path().join("film.mp4")).unwrap();
    let position = |atom: &[u8]| mp4.windows(4).position(|bytes| bytes == atom).unwrap();
    assert!(position(b"moov") < position(b"mdat"), "not faststart");
}

#[test]
fn any_frame_rate_is_exact() {
    let dir = tempdir().unwrap();
    let frames: Vec<PathBuf> = (0..7)
        .map(|i| solid(&dir.path().join(format!("{i}.png")), 32, 32, [i * 30, 0, 0]))
        .collect();
    for format in [Format::Mp4, Format::Mov] {
        for (fps, exact, count) in [
            (1.0, "1/1", 7),
            (23.976, "24000/1001", 7),
            (30000.0 / 1001.0, "30000/1001", 7),
            (12.5, "25/2", 7),
            (60.0, "60/1", 7),
            (24.0, "24/1", 1),
        ] {
            let out = dir.path().join("film");
            let spec = ExportSpec { fps, ..spec(frames[..count].to_vec(), format, out.clone()) };
            export(&spec, &Progress::default()).unwrap();
            assert_eq!(stream(&out, "nb_read_frames"), count.to_string(), "{format:?} {fps}");
            assert_eq!(stream(&out, "avg_frame_rate"), exact, "{format:?}");
            let duration = probe(&out).unwrap().duration;
            assert!((duration - count as f64 / fps).abs() < 0.002, "{format:?} {fps}: {duration}");
        }
    }
}

#[test]
fn image_sequences_in_every_format() {
    let dir = tempdir().unwrap();
    let frames: Vec<PathBuf> = COLORS
        .iter()
        .enumerate()
        .map(|(i, &color)| solid(&dir.path().join(format!("{i}.png")), 65, 49, color))
        .collect();
    for format in Format::ALL.into_iter().filter(|format| !format.is_video()) {
        let out = dir.path().join(format!("new {}", format.extension()));
        let spec =
            ExportSpec { width: 65, height: 49, ..spec(frames.clone(), format, out.clone()) };
        assert_eq!(export(&spec, &Progress::default()).unwrap(), out);
        let expected: Vec<String> =
            (1..=6).map(|n| format!("film_{n:04}.{}", format.extension())).collect();
        assert_eq!(names(&out), expected);
        assert_others_can(0o055, &out);
        let tolerance = if format == Format::Jpg { 3 } else { 0 };
        for (name, color) in expected.iter().zip(COLORS) {
            let picture = image::open(out.join(name)).unwrap().into_rgb8();
            assert_eq!(picture.dimensions(), (65, 49));
            assert_near(*picture.get_pixel(64, 48), color, tolerance, name);
        }
    }
}

#[test]
fn other_shapes_are_letterboxed_not_stretched() {
    let dir = tempdir().unwrap();
    let frames = vec![
        solid(&dir.path().join("wide.png"), 200, 50, RED),
        solid(&dir.path().join("tall.png"), 24, 96, RED),
    ];
    for format in [Format::Png, Format::Mp4] {
        let out = dir.path().join(format!("out-{}", format.extension()));
        export(&spec(frames.clone(), format, out.clone()), &Progress::default()).unwrap();
        let pictures: Vec<RgbImage> = match format {
            Format::Png => names(&out)
                .iter()
                .map(|name| image::open(out.join(name)).unwrap().into_rgb8())
                .collect(),
            _ => decode(&out, &dir.path().join("decoded")),
        };
        // 64 x 16 in rows 16..32, and 12 x 48 in columns 26..38.
        for (picture, x, y, color) in [
            (0, 2, 24, RED),
            (0, 61, 24, RED),
            (0, 32, 19, RED),
            (0, 32, 12, [0; 3]),
            (0, 32, 35, [0; 3]),
            (1, 32, 2, RED),
            (1, 32, 45, RED),
            (1, 20, 24, [0; 3]),
            (1, 43, 24, [0; 3]),
        ] {
            assert_near(
                *pictures[picture].get_pixel(x, y),
                color,
                6,
                &format!("{format:?} {x},{y}"),
            );
        }
    }
}

#[test]
fn odd_and_tiny_sizes_become_even() {
    let dir = tempdir().unwrap();
    for (width, height) in [(101, 75), (1, 1), (2, 3)] {
        let source = solid(&dir.path().join("odd.png"), width, height, RED);
        for format in [Format::Mp4, Format::Mov] {
            let out = dir.path().join("odd");
            let spec =
                ExportSpec { width, height, ..spec(vec![source.clone(); 3], format, out.clone()) };
            export(&spec, &Progress::default()).unwrap();
            let info = probe(&out).unwrap();
            let even = (width.next_multiple_of(2), height.next_multiple_of(2));
            assert_eq!((info.width, info.height), even);
            let decoded = dir.path().join(format!("{width}{}", format.extension()));
            let picture = &decode(&out, &decoded)[0];
            assert_near(*picture.get_pixel(even.0 - 1, even.1 - 1), RED, 6, "corner");
        }
    }
}

#[test]
fn repeated_and_many_frames_stay_in_order() {
    let dir = tempdir().unwrap();
    let grey = |i: usize| [(i * 5) as u8; 3];
    let sources: Vec<PathBuf> =
        (0..50).map(|i| solid(&dir.path().join(format!("{i}.png")), 64, 48, grey(i))).collect();
    // Each 1 to 3 times, then the first one again.
    let order: Vec<usize> = (0..50).flat_map(|i| vec![i; i % 3 + 1]).chain([0, 0]).collect();
    let frames: Vec<PathBuf> = order.iter().map(|&i| sources[i].clone()).collect();

    let film = dir.path().join("film.mp4");
    export(&spec(frames.clone(), Format::Mp4, film.clone()), &Progress::default()).unwrap();
    let mut pictures = decode(&film, &dir.path().join("decoded"));
    let folder = dir.path().join("sequence");
    export(&spec(frames, Format::Bmp, folder.clone()), &Progress::default()).unwrap();
    pictures
        .extend(names(&folder).iter().map(|n| image::open(folder.join(n)).unwrap().into_rgb8()));

    assert_eq!(pictures.len(), order.len() * 2);
    for (picture, &i) in pictures.iter().zip(order.iter().chain(&order)) {
        assert_near(*picture.get_pixel(9, 9), grey(i), 2, &format!("source {i}"));
    }
}

#[test]
fn awkward_paths() {
    let dir = tempdir().unwrap();
    for name in ["-dash", "50%d %03d", "it's \"ü\" 日本", "pipe:1", "no extension.xyz"] {
        let folder = dir.path().join(name);
        fs::create_dir(&folder).unwrap();
        let source = solid(&folder.join(format!("{name}.png")), 64, 48, RED);
        let film = folder.join(name);
        export(&spec(vec![source.clone()], Format::Mp4, film.clone()), &Progress::default())
            .unwrap();
        assert_eq!(probe(&film).unwrap().width, 64, "{name}");
        let out = folder.join("sequence");
        let spec = ExportSpec {
            name: format!("../{name}"),
            ..spec(vec![source], Format::Jpg, out.clone())
        };
        export(&spec, &Progress::default()).unwrap();
        assert_eq!(names(&out).len(), 1);
        assert_eq!(names(&folder).len(), 3, "{:?}", names(&folder));
    }
}

#[test]
fn an_existing_folder_keeps_its_other_files() {
    let dir = tempdir().unwrap();
    let source = solid(&dir.path().join("a.png"), 64, 48, RED);
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("notes.txt"), "mine").unwrap();
    fs::write(out.join("film_0001.png"), "old").unwrap();

    let absent = dir.path().join("absent.png");
    let bad = spec(vec![source.clone(), absent], Format::Png, out.clone());
    export(&bad, &Progress::default()).unwrap_err();
    let corrupt = dir.path().join("corrupt.png");
    fs::write(&corrupt, "junk").unwrap();
    let bad = spec(vec![source.clone(), corrupt], Format::Png, out.clone());
    export(&bad, &Progress::default()).unwrap_err();
    assert_eq!(fs::read_to_string(out.join("film_0001.png")).unwrap(), "old");
    assert_eq!(names(&out), ["film_0001.png", "notes.txt"]);

    export(&spec(vec![source; 2], Format::Png, out.clone()), &Progress::default()).unwrap();
    assert_eq!(names(&out), ["film_0001.png", "film_0002.png", "notes.txt"]);
    assert_eq!(image::open(out.join("film_0001.png")).unwrap().width(), 64);
}

#[test]
fn errors_name_the_problem_and_leave_the_old_file() {
    let dir = tempdir().unwrap();
    let source = solid(&dir.path().join("a.png"), 64, 48, RED);
    let corrupt = dir.path().join("corrupt.png");
    fs::write(&corrupt, "junk").unwrap();
    let out = dir.path().join("film.mp4");
    fs::write(&out, "old").unwrap();
    let before = names(dir.path());
    let try_export = |frames: Vec<PathBuf>, format| {
        export(&spec(frames, format, out.clone()), &Progress::default()).unwrap_err().to_string()
    };
    let missing = try_export(vec![source.clone(), dir.path().join("gone.png")], Format::Mp4);
    assert!(missing.contains("gone.png") && missing.contains("frame 2"), "{missing}");
    let mut frames = vec![source.clone(); 100];
    frames.push(corrupt);
    let unreadable = try_export(frames, Format::Mov);
    assert!(unreadable.contains("corrupt.png"), "{unreadable}");
    assert!(try_export(vec![], Format::Mp4).contains("no frames"));
    assert!(try_export(vec![source.clone()], Format::Png).contains("a file with that name"));
    let folder = spec(vec![source.clone()], Format::Mp4, dir.path().to_path_buf());
    assert!(export(&folder, &Progress::default()).unwrap_err().to_string().contains("a folder"));
    for fps in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let spec = ExportSpec { fps, ..spec(vec![source.clone()], Format::Mp4, out.clone()) };
        assert!(export(&spec, &Progress::default()).is_err());
    }
    assert_eq!(fs::read_to_string(&out).unwrap(), "old");
    assert_eq!(names(dir.path()), before);
}

#[test]
fn cancel_leaves_the_old_output() {
    let dir = tempdir().unwrap();
    let noise = RgbImage::from_fn(1280, 720, |x, y| {
        let value = x.wrapping_mul(2654435761).wrapping_add(y.wrapping_mul(40503)) >> 3;
        Rgb([value as u8, (value >> 8) as u8, (value >> 16) as u8])
    });
    let sources = [dir.path().join("a.bmp"), dir.path().join("b.bmp")];
    sources.iter().for_each(|path| noise.save(path).unwrap());
    let frames: Vec<PathBuf> = sources.iter().cycle().take(5000).cloned().collect();
    for format in [Format::Mp4, Format::Mov, Format::Webp] {
        let out = dir.path().join("out");
        let kept = if format.is_video() {
            out.clone()
        } else {
            fs::create_dir(&out).unwrap();
            out.join("film_0001.webp")
        };
        fs::write(&kept, "old").unwrap();
        let before = names(dir.path());

        let spec =
            ExportSpec { width: 1280, height: 720, ..spec(frames.clone(), format, out.clone()) };
        let progress = Progress::default();
        let job = progress.clone();
        let worker = thread::spawn(move || export(&spec, &job));
        while progress.get() == 0.0 && !worker.is_finished() {
            thread::sleep(Duration::from_millis(5));
        }
        let asked = Instant::now();
        progress.cancel();
        let result = worker.join().unwrap();
        assert!(matches!(result, Err(Error::Cancelled)), "{format:?} {result:?}");
        assert!(asked.elapsed() < Duration::from_secs(2), "{format:?} {:?}", asked.elapsed());
        assert_eq!(fs::read_to_string(&kept).unwrap(), "old");
        assert_eq!(names(dir.path()), before);
        if out.is_dir() {
            assert_eq!(names(&out), ["film_0001.webp"]);
        } else {
            fs::remove_file(&out).unwrap();
        }
    }
}

#[test]
fn gains_brighten_and_darken_each_frame() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("grey.png");
    RgbImage::from_pixel(64, 48, Rgb([100, 150, 250])).save(&source).unwrap();
    let out = dir.path().join("out");
    let gains = vec![1.0, 0.8, 1.2];
    let even = ExportSpec { gains, ..spec(vec![source.clone(); 3], Format::Png, out.clone()) };
    export(&even, &Progress::default()).unwrap();
    let seen: Vec<_> = names(&out)
        .iter()
        .map(|name| image::open(out.join(name)).unwrap().into_rgb8().get_pixel(5, 5).0)
        .collect();
    assert_eq!(seen, [[100, 150, 250], [80, 120, 200], [120, 180, 255]]);
    let short = ExportSpec { gains: vec![1.0], ..even };
    assert!(export(&short, &Progress::default()).is_err());
}

#[test]
fn a_sound_may_begin_after_silence() {
    common::sound_after_silence(tempdir().unwrap().path());
}

#[test]
fn what_is_laid_over_is_in_every_format_and_the_rest_transparent_where_that_can_be() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("blue.png");
    image::RgbImage::from_pixel(64, 48, image::Rgb([0, 0, 200])).save(&source).unwrap();
    // Two frames with a picture and two without. Over the second and the last one a half-transparent red at the left.
    let over = || stopenmotion_media::Over {
        looks: vec![0, 1, 0, 1],
        paint: Box::new(|_, window, picture| {
            assert_eq!((window.whole, window.at), ((64, 48), (0, 0)));
            for (x, _, pixel) in picture.enumerate_pixels_mut().filter(|p| p.0 < 32) {
                let _ = x;
                let [_, _, b, a] = pixel.0;
                pixel.0 = [127, 0, b / 2, 127 + a / 2];
            }
            Ok(())
        }),
    };
    let codec = |codec| stopenmotion_media::encoding::Encoding { codec: Some(codec), ..Default::default() };
    use stopenmotion_media::encoding::Codec;
    for (format, encoding, clear) in [
        (Format::Png, Default::default(), true),
        (Format::Tiff, Default::default(), true),
        (Format::Webp, stopenmotion_media::encoding::Encoding { lossless: true, ..Default::default() }, true),
        (Format::Bmp, Default::default(), false),
        (Format::Jpg, Default::default(), false),
        (Format::Mov, codec(Codec::Prores4444), true),
        (Format::Mov, codec(Codec::ProresHq), false),
        (Format::Mp4, Default::default(), false),
    ] {
        for ground in [None, Some([0, 255, 0])] {
            let mut out = dir.path().join(format!("{format:?} {:?} {}", encoding.codec, ground.is_some()));
            if format.is_video() {
                out.as_mut_os_string().push(format!(".{}", format.extension()));
            }
            let nothing = std::path::PathBuf::new();
            let spec = ExportSpec { over: Some(over()), ground, encoding: encoding.clone(), ..spec(vec![source.clone(), source.clone(), nothing.clone(), nothing], format, out.clone()) };
            assert_eq!(spec.has_alpha(), clear && ground.is_none(), "{format:?}");
            export(&spec, &Progress::default()).unwrap();
            let frame = |n: u32| {
                if !format.is_video() {
                    return image::open(out.join(format!("film_{n:04}.{}", format.extension()))).unwrap().into_rgba8();
                }
                let png = dir.path().join("frame.png");
                let args = ["-v", "error", "-y", "-i", out.to_str().unwrap(), "-vf", &format!("select=eq(n\\,{})", n - 1), "-frames:v", "1", "-update", "1", png.to_str().unwrap()];
                assert!(std::process::Command::new("ffmpeg").args(args).status().unwrap().success());
                image::open(png).unwrap().into_rgba8()
            };
            let near = |n: u32, x: u32, wanted: [u8; 4]| {
                let found = frame(n).get_pixel(x, 20).0;
                assert!(found.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) < 14), "{format:?} {:?} {ground:?} frame {n}: {found:?}, not {wanted:?}", encoding.codec);
            };
            near(1, 12, [0, 0, 200, 255]);
            near(2, 12, [127, 0, 100, 254]);
            near(2, 52, [0, 0, 200, 255]);
            match ground {
                None if clear => {
                    assert_eq!(frame(3).get_pixel(12, 20).0[3], 0);
                    assert!(frame(4).get_pixel(52, 20).0[3] < 3);
                    near(4, 12, [255, 0, 0, 127]);
                }
                None => {
                    near(3, 12, [0, 0, 0, 255]);
                    near(4, 12, [127, 0, 0, 255]);
                }
                Some(_) => near(4, 52, [0, 255, 0, 255]),
            }
        }
    }
}
