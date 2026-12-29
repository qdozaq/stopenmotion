//! Every setting of how an export is compressed does what it says.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{assert_near, decode, ffmpeg, names, solid, spec, stream};
use stopenmotion_media::encoding::{Audio, Codec, Dither, Encoding, PngLevel, Speed, TiffCompression};
use stopenmotion_media::{ExportSpec, Format, Progress, export, find_tool};

/// Pictures with something to compress in them, which move.
fn film(dir: &Path, frames: usize) -> Vec<PathBuf> {
    let from = dir.join("source");
    fs::create_dir(&from).unwrap();
    ffmpeg(&format!("-f lavfi -i testsrc2=s=320x240:r=12 -vf noise=alls=12 -frames:v {frames}"), &from.join("%03d.png"));
    names(&from).into_iter().map(|name| from.join(name)).collect()
}

fn made(dir: &Path, frames: &[PathBuf], format: Format, encoding: Encoding) -> PathBuf {
    let out = dir.join(format!("{}.{}", fs::read_dir(dir).unwrap().count(), format.extension()));
    let spec = ExportSpec { width: 320, height: 240, encoding, ..spec(frames.to_vec(), format, out.clone()) };
    let progress = Progress::default();
    export(&spec, &progress).unwrap();
    assert_eq!(progress.get(), 1.0);
    out
}

fn size(path: &Path) -> u64 {
    if path.is_dir() { names(path).iter().map(|n| size(&path.join(n))).sum() } else { fs::metadata(path).unwrap().len() }
}

fn keyframes(video: &Path) -> usize {
    let out = Command::new(find_tool("ffprobe").unwrap())
        .args(["-v", "error", "-select_streams", "v", "-show_entries", "packet=flags", "-of", "csv=p=0"])
        .arg(video).output().unwrap();
    String::from_utf8(out.stdout).unwrap().lines().filter(|l| l.starts_with('K')).count()
}

#[test]
fn every_codec_is_what_it_says_and_plays() {
    let dir = tempfile::tempdir().unwrap();
    let color = [200, 40, 90];
    let frames = vec![solid(&dir.path().join("a.png"), 320, 240, color); 8];
    for format in [Format::Mp4, Format::Mov] {
        for codec in format.codecs() {
            for ten_bit in [false, true] {
                let out = made(dir.path(), &frames, format, Encoding { codec: Some(*codec), ten_bit, ..Default::default() });
                let (name, profile, tag) = match codec {
                    Codec::H264 => ("h264", "High", "avc1"),
                    Codec::H265 => ("hevc", if ten_bit { "Main 10" } else { "Main" }, "hvc1"),
                    Codec::Av1 => ("av1", "Main", "av01"),
                    Codec::ProresProxy => ("prores", "Proxy", "apco"),
                    Codec::ProresLt => ("prores", "LT", "apcs"),
                    Codec::Prores422 => ("prores", "Standard", "apcn"),
                    Codec::ProresHq => ("prores", "HQ", "apch"),
                    Codec::Prores4444 => ("prores", "4444", "ap4h"),
                    Codec::ProresXq => ("prores", "XQ", "ap4x"),
                };
                let what = format!("{format:?} {codec:?} {ten_bit}");
                assert_eq!([stream(&out, "codec_name"), stream(&out, "profile"), stream(&out, "codec_tag_string")], [name, profile, tag], "{what}");
                assert_eq!((stream(&out, "nb_read_frames").as_str(), stream(&out, "color_space").as_str()), ("8", "bt709"), "{what}");
                assert_eq!(stream(&out, "pix_fmt").contains("10"), ten_bit && codec.has_ten_bit() || codec.is_prores() && !stream(&out, "pix_fmt").contains("12"), "{what}");
                let pictures = decode(&out, &dir.path().join(what));
                assert_near(*pictures[4].get_pixel(160, 120), color, 5, "colour");
            }
        }
    }
}

#[test]
fn quality_bitrate_speed_and_keyframes() {
    let dir = tempfile::tempdir().unwrap();
    let frames = film(dir.path(), 48);
    for codec in [Codec::H264, Codec::H265, Codec::Av1] {
        let with = |change: &dyn Fn(&mut Encoding)| {
            let mut e = Encoding { codec: Some(codec), speed: Speed::Fast, ..Default::default() };
            change(&mut e);
            made(dir.path(), &frames, Format::Mp4, e)
        };
        let plain = with(&|_| {});
        let worse = with(&|e| e.crf = Some(40));
        assert!(size(&worse) * 2 < size(&plain), "{codec:?} {} {}", size(&worse), size(&plain));
        assert!(size(&with(&|e| e.crf = Some(5))) > size(&plain), "{codec:?}");
        // Four seconds at 1 Mb/s are half a megabyte.
        let aimed = size(&with(&|e| e.bitrate = Some(1.0))) as f64 / 5e5;
        assert!((0.7..1.3).contains(&aimed), "{codec:?} {aimed}");
        assert_eq!(keyframes(&with(&|e| e.keyframes = Some(12))), 4, "{codec:?}");
        assert!(keyframes(&plain) < 4, "{codec:?}");
        assert_ne!(size(&with(&|e| e.speed = Speed::VerySlow)), size(&plain), "{codec:?}");
    }
    let notes = names(dir.path()).into_iter().filter(|n| n.contains("pass") || n.contains("stopenmotion")).collect::<Vec<_>>();
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn prores_gets_smaller_from_profile_to_profile() {
    let dir = tempfile::tempdir().unwrap();
    let frames = film(dir.path(), 6);
    let sizes: Vec<u64> = [Codec::ProresProxy, Codec::ProresLt, Codec::Prores422, Codec::ProresHq]
        .map(|codec| size(&made(dir.path(), &frames, Format::Mov, Encoding { codec: Some(codec), ..Default::default() })))
        .into();
    assert!(sizes.is_sorted() && sizes[0] * 2 < sizes[3], "{sizes:?}");
}

#[test]
fn the_sound_is_as_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let frames = film(dir.path(), 24);
    let sound = dir.path().join("sound.wav");
    ffmpeg("-f lavfi -i anoisesrc=d=2:r=48000:a=0.3 -ac 1 -c:a pcm_s16le", &sound);
    let audio = |format, audio, audio_bitrate| {
        let out = dir.path().join(format!("{}.{}", names(dir.path()).len(), format_ending(format)));
        let encoding = Encoding { codec: Some(Codec::H264), audio, audio_bitrate, ..Default::default() };
        let spec = ExportSpec { encoding, sound: Some(sound.clone()), ..spec(frames.clone(), format, out.clone()) };
        export(&spec, &Progress::default()).unwrap();
        let found = Command::new(find_tool("ffprobe").unwrap())
            .args(["-v", "error", "-select_streams", "a", "-show_entries", "stream=codec_name,bit_rate", "-of", "csv=p=0"])
            .arg(&out).output().unwrap();
        let found = String::from_utf8(found.stdout).unwrap();
        let (name, rate) = found.trim().split_once(',').unwrap();
        (name.to_owned(), rate.parse::<f64>().unwrap() / 1000.0)
    };
    assert_eq!(audio(Format::Mov, None, 192).0, "pcm_s16le");
    assert_eq!(audio(Format::Mov, Some(Audio::Aac), 192).0, "aac");
    assert_eq!(audio(Format::Mp4, Some(Audio::Pcm), 192).0, "aac", "an MP4 cannot hold the other");
    let (low, high) = (audio(Format::Mp4, None, 96).1, audio(Format::Mp4, None, 256).1);
    assert!(low * 1.4 < high, "{low} {high}");
}
fn format_ending(format: Format) -> &'static str {
    format.extension()
}

#[test]
fn gifs_have_the_colours_pattern_and_end_that_were_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let frames = film(dir.path(), 4);
    let gif = |e: Encoding| made(dir.path(), &frames, Format::Gif, e);
    let count = |path: &Path| {
        let first = &decode(path, &path.with_extension("pictures"))[0];
        first.pixels().map(|p| p.0).collect::<std::collections::HashSet<_>>().len()
    };
    let (all, few) = (gif(Encoding::default()), gif(Encoding { colors: 8, ..Default::default() }));
    assert!(count(&few) <= 8 && count(&all) > 100, "{} {}", count(&few), count(&all));
    assert!(size(&few) < size(&all));
    let each: std::collections::HashSet<Vec<u8>> = [Dither::None, Dither::Bayer, Dither::FloydSteinberg, Dither::Sierra]
        .map(|dither| fs::read(gif(Encoding { dither, colors: 16, ..Default::default() })).unwrap()).into();
    assert_eq!(each.len(), 4);
    // The note that says how often it is to be played is only there if it starts over.
    let repeats = |path: &Path| fs::read(path).unwrap().windows(11).any(|w| w == b"NETSCAPE2.0");
    assert!(repeats(&all) && !repeats(&gif(Encoding { repeat: false, ..Default::default() })));
}

#[test]
fn pictures_are_compressed_as_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let frames = film(dir.path(), 2);
    let original = image::open(&frames[0]).unwrap().into_rgb8();
    let made = |format, e| {
        let out = made(dir.path(), &frames, format, e);
        let first = image::open(out.join(&names(&out)[0])).unwrap().into_rgb8();
        (size(&out), first == original)
    };
    let tiff = |tiff| made(Format::Tiff, Encoding { tiff, ..Default::default() });
    let (none, lzw, deflate) = (tiff(TiffCompression::None), tiff(TiffCompression::Lzw), tiff(TiffCompression::Deflate));
    assert!(none.1 && lzw.1 && deflate.1 && none.0 > lzw.0 && lzw.0 > deflate.0, "{none:?} {lzw:?} {deflate:?}");
    let png = |png| made(Format::Png, Encoding { png, ..Default::default() });
    let (fast, high) = (png(PngLevel::Fast), png(PngLevel::High));
    assert!(fast.1 && high.1 && png(PngLevel::Balanced).1 && high.0 != fast.0, "{fast:?} {high:?}");
    let jpg = |quality| made(Format::Jpg, Encoding { quality, ..Default::default() }).0;
    assert!(jpg(30) * 2 < jpg(95));
    let webp = |lossless, quality| made(Format::Webp, Encoding { lossless, quality, ..Default::default() });
    let (whole, good, bad) = (webp(true, 50), webp(false, 90), webp(false, 20));
    assert!(whole.1 && !good.1 && whole.0 > good.0 && good.0 > bad.0, "{whole:?} {good:?} {bad:?}");
}
