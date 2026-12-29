//! Alone in its file: it changes the environment of the whole test process.
#![cfg(target_os = "macos")]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;

use common::{assert_near, decode, solid, spec, stream};
use stopenmotion_media::encoding::{Codec, Encoding};
use stopenmotion_media::{Format, Progress, export, find_tool};

#[test]
fn mp4_falls_back_to_the_apple_encoder() {
    let dir = tempfile::tempdir().unwrap();
    let real = find_tool("ffmpeg").unwrap();
    let fake = dir.path().join("ffmpeg");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *-encoders*) exit 0;; *libx264*|*libx265*) exit 1;; esac\nexec '{}' \"$@\"\n",
        real.display()
    );
    fs::write(&fake, script).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let color = [200, 40, 90];
    let source = solid(&dir.path().join("a.png"), 640, 480, color);
    let out = dir.path().join("film.mp4");

    // SAFETY: the only test in this process, and no other thread runs yet.
    unsafe { std::env::set_var("STOPENMOTION_FFMPEG", &fake) };
    let mut spec = spec(vec![source; 20], Format::Mp4, out.clone());
    (spec.width, spec.height) = (640, 480);
    export(&spec, &Progress::default()).unwrap();
    // The same for H.265, in both depths, and at a bitrate.
    let hevc = dir.path().join("hevc.mp4");
    spec.out = hevc.clone();
    spec.encoding = Encoding { codec: Some(Codec::H265), ten_bit: true, bitrate: Some(2.0), ..Default::default() };
    export(&spec, &Progress::default()).unwrap();
    spec.encoding = Encoding { codec: Some(Codec::Av1), ..Default::default() };
    let why = export(&spec, &Progress::default()).unwrap_err().to_string();
    assert!(why.contains("AV1"), "{why}");
    // Without Apple's encoder for sound too.
    common::sound_after_silence(dir.path());
    unsafe { std::env::remove_var("STOPENMOTION_FFMPEG") };

    assert_eq!([stream(&hevc, "codec_name"), stream(&hevc, "profile"), stream(&hevc, "codec_tag_string")], ["hevc", "Main 10", "hvc1"]);
    assert_eq!(stream(&out, "codec_name"), "h264");
    assert_eq!(stream(&out, "nb_read_frames"), "20");
    assert_eq!(stream(&out, "avg_frame_rate"), "12/1");
    assert_eq!(stream(&out, "color_space"), "bt709");
    let pictures = decode(&out, &dir.path().join("decoded"));
    assert_near(*pictures[10].get_pixel(320, 240), color, 5, "colour");
}
