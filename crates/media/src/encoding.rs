//! How an export is compressed. Each format has its own part of the settings and ignores the rest.

use crate::Format;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Codec {
    /// Plays everywhere.
    H264,
    /// HEVC: about half the size, on devices of the last ten years.
    H265,
    /// Smaller still, but only new devices play it well.
    Av1,
    // For editing.
    ProresProxy,
    ProresLt,
    Prores422,
    ProresHq,
    Prores4444,
    ProresXq,
}

impl Codec {
    pub fn is_prores(self) -> bool {
        !matches!(self, Codec::H264 | Codec::H265 | Codec::Av1)
    }
    /// The constant quality that is used unless another is chosen: hard to tell from the original.
    pub fn default_crf(self) -> u32 {
        match self {
            Codec::H265 => 18,
            Codec::Av1 => 24,
            _ => 16,
        }
    }
    /// The lowest quality. The highest is 1: with 0, H.264 becomes a kind that few players know.
    pub fn worst_crf(self) -> u32 {
        if self == Codec::Av1 { 63 } else { 51 }
    }
    pub fn has_ten_bit(self) -> bool {
        matches!(self, Codec::H265 | Codec::Av1)
    }
    /// The number of a ProRes profile, and what Apple says it takes at 1920 x 1080 and 29.97 fps, in Mb/s.
    pub(crate) fn prores(self) -> Option<(u32, f64)> {
        Some(match self {
            Codec::ProresProxy => (0, 45.0),
            Codec::ProresLt => (1, 102.0),
            Codec::Prores422 => (2, 147.0),
            Codec::ProresHq => (3, 220.0),
            Codec::Prores4444 => (4, 330.0),
            Codec::ProresXq => (5, 495.0),
            _ => return None,
        })
    }
}

/// How long the encoder may look for a better way: slower gives smaller files, not better pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    Fast,
    #[default]
    Medium,
    Slow,
    VerySlow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Audio {
    Aac,
    /// Uncompressed, 16 bits. Not in an MP4.
    Pcm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Dither {
    None,
    /// A regular pattern: steady from frame to frame.
    Bayer,
    FloydSteinberg,
    #[default]
    Sierra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PngLevel {
    #[default]
    Fast,
    Balanced,
    /// A tenth smaller at best, of pictures without grain, and far slower.
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TiffCompression {
    #[default]
    None,
    Lzw,
    Deflate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Encoding {
    /// Of an MP4 or MOV; null = H.264 and ProRes 422 HQ. One that the format cannot hold counts as null.
    pub codec: Option<Codec>,
    /// Constant quality of H.264, H.265 and AV1: 1 is the best, 51 (AV1: 63) the worst. Null = as good as
    /// the original to the eye.
    pub crf: Option<u32>,
    /// Average megabits a second to aim for, instead of a constant quality.
    pub bitrate: Option<f64>,
    pub speed: Speed,
    /// Of H.265 and AV1: 10 bits a channel instead of 8, for smoother gradients.
    pub ten_bit: bool,
    /// At most this many frames from one keyframe to the next; null = as the encoder likes.
    pub keyframes: Option<u32>,
    /// Null = AAC in an MP4 and PCM in a MOV.
    pub audio: Option<Audio>,
    /// Kilobits a second of AAC.
    pub audio_bitrate: u32,
    /// Of a GIF: 2 to 256.
    pub colors: u32,
    pub dither: Dither,
    /// Whether a GIF starts over at its end.
    pub repeat: bool,
    /// Of JPEG, and of WebP that is not lossless: 1 to 100.
    pub quality: u32,
    /// Of WebP.
    pub lossless: bool,
    pub png: PngLevel,
    pub tiff: TiffCompression,
}

impl Default for Encoding {
    fn default() -> Encoding {
        Encoding {
            codec: None,
            crf: None,
            bitrate: None,
            speed: Speed::default(),
            ten_bit: false,
            keyframes: None,
            audio: None,
            audio_bitrate: 192,
            colors: 256,
            dither: Dither::default(),
            repeat: true,
            quality: 95,
            lossless: true,
            png: PngLevel::default(),
            tiff: TiffCompression::default(),
        }
    }
}

impl Format {
    /// What an MP4 or MOV can be compressed with, the usual one first.
    pub fn codecs(self) -> &'static [Codec] {
        match self {
            Format::Mp4 => &[Codec::H264, Codec::H265, Codec::Av1],
            Format::Mov => &[
                Codec::ProresHq,
                Codec::Prores422,
                Codec::ProresLt,
                Codec::ProresProxy,
                Codec::Prores4444,
                Codec::ProresXq,
                Codec::H264,
                Codec::H265,
            ],
            _ => &[],
        }
    }
}

impl Encoding {
    pub fn sanitize(&mut self) {
        self.crf = self.crf.map(|crf| crf.clamp(1, 63));
        self.bitrate = self.bitrate.filter(|rate| rate.is_finite()).map(|rate| rate.clamp(0.1, 1000.0));
        self.keyframes = self.keyframes.map(|frames| frames.clamp(1, 1000));
        self.audio_bitrate = self.audio_bitrate.clamp(64, 256);
        self.colors = self.colors.clamp(2, 256);
        self.quality = self.quality.clamp(1, 100);
    }

    /// None for a format that has no choice of them.
    pub fn codec(&self, format: Format) -> Option<Codec> {
        let codecs = format.codecs();
        self.codec.filter(|codec| codecs.contains(codec)).or(codecs.first().copied())
    }

    /// Whether files of this format can be transparent.
    pub fn can_be_transparent(&self, format: Format) -> bool {
        matches!(format, Format::Png | Format::Tiff | Format::Webp)
            || format == Format::Mov && matches!(self.codec(format), Some(Codec::Prores4444 | Codec::ProresXq))
    }

    pub fn crf(&self, codec: Codec) -> u32 {
        self.crf.unwrap_or(codec.default_crf()).clamp(1, codec.worst_crf())
    }

    pub fn audio(&self, format: Format) -> Audio {
        match format {
            Format::Mov => self.audio.unwrap_or(Audio::Pcm),
            _ => Audio::Aac,
        }
    }

    /// About how many bytes the export will take, where that does not depend on what is in the pictures.
    pub fn bytes(&self, format: Format, (width, height): (u32, u32), fps: f64, frames: usize, sound: bool) -> Option<f64> {
        let pixels = f64::from(width) * f64::from(height);
        let seconds = frames as f64 / fps;
        if let Some(codec) = self.codec(format) {
            let megabits = match codec.prores() {
                Some((_, rate)) => rate * pixels / (1920.0 * 1080.0) * fps / 29.97,
                None => self.bitrate?,
            };
            let kilobits = match self.audio(format) {
                _ if !sound => 0.0,
                Audio::Aac => f64::from(self.audio_bitrate),
                Audio::Pcm => 768.0,
            };
            return Some((megabits * 1e6 + kilobits * 1e3) * seconds / 8.0);
        }
        let plain = format == Format::Bmp || format == Format::Tiff && self.tiff == TiffCompression::None;
        plain.then_some(pixels * 3.0 * frames as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_codec_the_format_cannot_hold_is_not_used() {
        let with = |codec| Encoding { codec: Some(codec), ..Default::default() };
        assert_eq!(with(Codec::ProresLt).codec(Format::Mp4), Some(Codec::H264));
        assert_eq!(with(Codec::ProresLt).codec(Format::Mov), Some(Codec::ProresLt));
        assert_eq!(with(Codec::Av1).codec(Format::Mov), Some(Codec::ProresHq));
        assert_eq!(with(Codec::H265).codec(Format::Gif), None);
        let pcm = Encoding { audio: Some(Audio::Pcm), ..Default::default() };
        assert_eq!((pcm.audio(Format::Mp4), pcm.audio(Format::Mov)), (Audio::Aac, Audio::Pcm));
    }

    #[test]
    fn sizes_are_known_where_they_can_be() {
        let size = |e: &Encoding, format| e.bytes(format, (1920, 1080), 24.0, 240, false).map(|b| (b / 1e6).round());
        let plain = Encoding::default();
        assert_eq!((size(&plain, Format::Mp4), size(&plain, Format::Jpg), size(&plain, Format::Gif)), (None, None, None));
        assert_eq!(size(&Encoding { bitrate: Some(8.0), ..Default::default() }, Format::Mp4), Some(10.0));
        assert_eq!((size(&plain, Format::Mov), size(&plain, Format::Bmp)), (Some(220.0), Some(1493.0)));
    }

    #[test]
    fn nonsense_is_put_right() {
        let mut e: Encoding = serde_json::from_str(r#"{"crf":0,"bitrate":-4,"colors":9000,"quality":0,"keyframes":0,"audio_bitrate":1}"#).unwrap();
        e.sanitize();
        assert_eq!((e.crf, e.bitrate, e.colors, e.quality, e.keyframes, e.audio_bitrate), (Some(1), Some(0.1), 256, 1, Some(1), 64));
    }
}
