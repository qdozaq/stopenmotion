//! How an export is compressed: the part of the export dialog that is different for each format.

use super::theme::WEAK;
use eframe::egui::{self, ComboBox, DragValue, Slider, Ui};
use stopenmotion_media::Format;
use stopenmotion_media::encoding::{Audio, Codec, Dither, Encoding, PngLevel, Speed, TiffCompression};

const WIDTH: f32 = 270.0;

/// A row of the grid.
fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.label(label);
    ui.horizontal(add);
    ui.end_row();
}

fn choose<T: PartialEq + Copy>(ui: &mut Ui, name: &str, width: f32, value: &mut T, options: &[(T, &str)], tip: &str) {
    let now = options.iter().find(|(v, _)| v == value).map_or("", |(_, text)| *text);
    let shown = ComboBox::from_id_salt(name).width(width).selected_text(now).show_ui(ui, |ui| {
        for (option, text) in options {
            ui.selectable_value(value, *option, *text);
        }
    });
    let r = shown.response.accessible_name(name);
    if !tip.is_empty() {
        r.on_hover_text(tip);
    }
}

fn codec_name(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "H.264, plays everywhere",
        Codec::H265 => "H.265 (HEVC), smaller files",
        Codec::Av1 => "AV1, smallest, for newer devices",
        Codec::ProresProxy => "ProRes 422 Proxy",
        Codec::ProresLt => "ProRes 422 LT",
        Codec::Prores422 => "ProRes 422",
        Codec::ProresHq => "ProRes 422 HQ",
        Codec::Prores4444 => "ProRes 4444",
        Codec::ProresXq => "ProRes 4444 XQ",
    }
}

/// What a constant quality looks like. The steps of AV1 are smaller.
fn looks(codec: Codec, crf: u32) -> &'static str {
    let steps = match codec {
        Codec::Av1 => [25, 34, 44],
        Codec::H265 => [20, 25, 31],
        _ => [18, 23, 29],
    };
    ["visually lossless", "high", "medium", "low"][steps.iter().filter(|s| crf > **s).count()]
}

/// What decides how large the file is and how good it looks.
pub fn main(ui: &mut Ui, format: Format, e: &mut Encoding) {
    if let Some(mut codec) = e.codec(format) {
        let options: Vec<_> = format.codecs().iter().map(|c| (*c, codec_name(*c))).collect();
        let was = codec;
        row(ui, "Codec", |ui| choose(ui, "Codec", WIDTH, &mut codec, &options, ""));
        if codec != was {
            // A number for one is another quality in the next.
            (e.codec, e.crf) = (Some(codec), None);
        }
        if !codec.is_prores() {
            row(ui, "Rate control", |ui| rate(ui, codec, e));
        }
        return;
    }
    match format {
        Format::Gif => {
            row(ui, "Colors", |ui| {
                let field = Slider::new(&mut e.colors, 2..=256).logarithmic(true);
                ui.add(field).on_hover_text("Size of the palette. Fewer colors make smaller files.").accessible_name("Colors");
            });
            let options = [
                (Dither::None, "None, flat areas"),
                (Dither::Bayer, "Bayer, steady pattern"),
                (Dither::FloydSteinberg, "Floyd–Steinberg, fine grain"),
                (Dither::Sierra, "Sierra, fine grain"),
            ];
            let tip = "How colors outside of the palette are mixed. None makes the smallest files. Bayer does not flicker.";
            row(ui, "Dithering", |ui| choose(ui, "Dithering", WIDTH, &mut e.dither, &options, tip));
        }
        Format::Jpg => row(ui, "Quality", |ui| quality(ui, e)),
        Format::Webp => {
            let options = [(true, "Lossless"), (false, "Lossy")];
            row(ui, "Compression", |ui| choose(ui, "Compression", WIDTH, &mut e.lossless, &options, ""));
            if !e.lossless {
                row(ui, "Quality", |ui| quality(ui, e));
            }
        }
        Format::Png => {
            let options = [(PngLevel::Fast, "Fast"), (PngLevel::Balanced, "Balanced"), (PngLevel::High, "High")];
            let tip = "Always lossless. Higher levels are much slower and save a tenth at best, on grainy images nothing.";
            row(ui, "Compression", |ui| choose(ui, "Compression", WIDTH, &mut e.png, &options, tip));
        }
        Format::Tiff => {
            let options = [(TiffCompression::None, "None"), (TiffCompression::Lzw, "LZW"), (TiffCompression::Deflate, "Deflate (ZIP)")];
            let tip = "Always lossless. LZW opens in nearly every program. Deflate is smaller.";
            row(ui, "Compression", |ui| choose(ui, "Compression", WIDTH, &mut e.tiff, &options, tip));
        }
        Format::Bmp => row(ui, "Compression", |ui| drop(ui.weak("BMP is always uncompressed"))),
        Format::Mp4 | Format::Mov => {}
    }
}

fn quality(ui: &mut Ui, e: &mut Encoding) {
    ui.add(Slider::new(&mut e.quality, 1..=100)).on_hover_text("1 to 100. Higher is better and larger.").accessible_name("Quality");
}

fn rate(ui: &mut Ui, codec: Codec, e: &mut Encoding) {
    let mut constant = e.bitrate.is_none();
    let was = constant;
    let tip = "Constant quality spends as many bits as each frame needs. Target bitrate makes the size predictable; it aims for this average.";
    choose(ui, "Rate control", 134.0, &mut constant, &[(true, "Constant quality"), (false, "Target bitrate")], tip);
    if constant != was {
        e.bitrate = (!constant).then_some(10.0);
    }
    if let Some(bitrate) = &mut e.bitrate {
        ui.add(DragValue::new(bitrate).range(0.1..=1000.0).speed(0.1).max_decimals(1).suffix(" Mb/s"))
            .on_hover_text("Average video bitrate, 0.1 to 1000 Mb/s")
            .accessible_name("Bitrate");
        return;
    }
    let mut crf = e.crf(codec);
    let tip = format!("Lower is better and larger: 1 to {}. {} is the default.", codec.worst_crf(), codec.default_crf());
    if ui.add(DragValue::new(&mut crf).range(1..=codec.worst_crf()).speed(0.15).prefix("CRF ")).on_hover_text(tip).accessible_name("CRF").changed() {
        e.crf = Some(crf);
    }
    ui.label(egui::RichText::new(looks(codec, crf)).color(WEAK).size(12.0));
}

/// What one seldom has to change.
pub fn advanced(ui: &mut Ui, format: Format, sound: bool, e: &mut Encoding) {
    let codec = e.codec(format);
    if let Some(codec) = codec.filter(|c| !c.is_prores()) {
        let options = [(Speed::Fast, "Fast"), (Speed::Medium, "Medium"), (Speed::Slow, "Slow"), (Speed::VerySlow, "Very slow")];
        let tip = "Slower presets compress better: smaller files at the same quality.";
        row(ui, "Encoder preset", |ui| choose(ui, "Encoder preset", 134.0, &mut e.speed, &options, tip));
        if codec.has_ten_bit() {
            let tip = "10-bit avoids banding in smooth gradients. Older devices may not play it.";
            row(ui, "Bit depth", |ui| choose(ui, "Bit depth", 134.0, &mut e.ten_bit, &[(false, "8-bit"), (true, "10-bit")], tip));
        }
        row(ui, "Keyframes", |ui| {
            let mut own = e.keyframes.is_some();
            let was = own;
            let tip = "How often a complete frame is stored. More of them make seeking faster and files larger.";
            choose(ui, "Keyframes", 134.0, &mut own, &[(false, "Automatic"), (true, "At least every")], tip);
            if own != was {
                e.keyframes = own.then_some(24);
            }
            if let Some(frames) = &mut e.keyframes {
                ui.add(DragValue::new(frames).range(1..=1000).speed(0.2).suffix(" frames")).accessible_name("Keyframe interval");
            }
        });
    }
    if sound {
        row(ui, "Audio codec", |ui| {
            let mut audio = e.audio(format);
            if format == Format::Mov {
                choose(ui, "Audio codec", 134.0, &mut audio, &[(Audio::Pcm, "PCM, 16-bit"), (Audio::Aac, "AAC")], "PCM is uncompressed, for editing.");
                if audio != e.audio(format) {
                    e.audio = Some(audio);
                }
            } else {
                ui.label("AAC");
            }
            if audio == Audio::Aac {
                let options = [(96, "96 kb/s"), (128, "128 kb/s"), (192, "192 kb/s"), (256, "256 kb/s")];
                choose(ui, "Audio bitrate", 96.0, &mut e.audio_bitrate, &options, "");
            }
        });
    }
    if format == Format::Gif {
        row(ui, "Playback", |ui| choose(ui, "Playback", 134.0, &mut e.repeat, &[(true, "Loop forever"), (false, "Play once")], ""));
    }
    if *e != Encoding::default() {
        row(ui, "", |ui| {
            if ui.button("Reset encoding").on_hover_text("Codec, quality and all other settings of this format").clicked() {
                *e = Encoding::default();
            }
        });
    }
}
