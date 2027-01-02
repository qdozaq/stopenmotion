//! Everything that touches ffmpeg, ffprobe or yt-dlp, plus image-sequence writing.
//! No UI and no project knowledge: callers pass paths and get paths back.

pub mod encoding;
mod download;
mod export;
mod extract;
mod files;
mod pictures;
mod probe;
mod sound;
mod process;
mod tools;

pub use pictures::{check_size, fit};
pub use process::quiet;
pub use tools::find_tool;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Message tells the user how to install it.
    #[error("{0}")]
    MissingTool(String),
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
pub type Result<T> = std::result::Result<T, Error>;

/// Shared between a running job and whoever shows its progress bar.
#[derive(Clone, Default)]
pub struct Progress {
    permille: Arc<AtomicU32>,
    cancelled: Arc<AtomicBool>,
}
impl Progress {
    pub fn set(&self, fraction: f32) {
        self.permille.store((fraction.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
    }
    pub fn get(&self) -> f32 {
        self.permille.load(Ordering::Relaxed) as f32 / 1000.0
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    /// As displayed, i.e. after applying rotation metadata.
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration: f64,
}

pub fn probe(video: &Path) -> Result<VideoInfo> {
    probe_with(video, &Progress::default())
}

/// [`probe`] that can be cancelled: a long file that does not state its length takes a while.
pub fn probe_with(video: &Path, progress: &Progress) -> Result<VideoInfo> {
    probe::inspect(video, progress).map(|source| source.info)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Trim {
    /// Seconds into the video.
    pub start: f64,
    /// Seconds to keep; None = to the end.
    pub duration: Option<f64>,
}

/// Decodes `video` at its native frame rate into `out_dir/000001.jpg`, ... (created if needed).
/// Never upscales; the longest side is at most `max_side`. Returns the files in order.
/// On error or cancel, files it wrote are removed.
pub fn extract_frames(
    video: &Path, out_dir: &Path, trim: Trim, max_side: u32, progress: &Progress,
) -> Result<Vec<PathBuf>> {
    extract::extract_frames(video, out_dir, trim, max_side, progress)
}

/// Downloads a video by URL (YouTube or anything yt-dlp supports) into `out_dir`, at most 720p,
/// video only. Returns the file. Accepts only http(s) URLs.
pub fn download(url: &str, out_dir: &Path, progress: &Progress) -> Result<PathBuf> {
    download::download(url, out_dir, false, progress)
}

/// [`download`], but only the sound.
pub fn download_sound(url: &str, out_dir: &Path, progress: &Progress) -> Result<PathBuf> {
    download::download(url, out_dir, true, progress)
}

/// Writes the sound of a recording or video as a mono 16-bit WAV file at `rate` samples a second.
pub fn extract_sound(
    source: &Path, out: &Path, rate: u32, trim: Trim, progress: &Progress,
) -> Result<()> {
    sound::extract_sound(source, out, rate, trim, progress)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Jpg,
    Png,
    Tiff,
    Bmp,
    Webp,
    /// For sharing.
    Mp4,
    /// For editing.
    Mov,
    /// Plays by itself, over and over, wherever pictures can go. No sound, few colours.
    Gif,
}
impl Format {
    pub const ALL: [Format; 8] = [
        Format::Jpg,
        Format::Png,
        Format::Tiff,
        Format::Bmp,
        Format::Webp,
        Format::Mp4,
        Format::Mov,
        Format::Gif,
    ];
    /// Whether it is one file rather than one for each frame.
    pub fn is_video(self) -> bool {
        matches!(self, Format::Mp4 | Format::Mov | Format::Gif)
    }
    pub fn has_sound(self) -> bool {
        matches!(self, Format::Mp4 | Format::Mov)
    }
    pub fn extension(self) -> &'static str {
        match self {
            Format::Jpg => "jpg",
            Format::Png => "png",
            Format::Tiff => "tiff",
            Format::Bmp => "bmp",
            Format::Webp => "webp",
            Format::Mp4 => "mp4",
            Format::Mov => "mov",
            Format::Gif => "gif",
        }
    }
}

/// The new value of each pixel value at a gain. The app shows pictures with it too, so that an
/// export looks the same.
pub fn gain_table(gain: f32) -> [u8; 256] {
    std::array::from_fn(|value| (value as f32 * gain).round() as u8)
}

/// Where the picture of a frame is in the whole one that it is a part of, all in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub whole: (u32, u32),
    /// Its left and top edge.
    pub at: (u32, u32),
}

/// Draws over the picture of a frame, given by its index. The color values are premultiplied with the alpha.
pub type Paint = Box<dyn Fn(usize, Window, &mut image::RgbaImage) -> std::result::Result<(), String> + Send + Sync>;

/// What is laid over the frames.
pub struct Over {
    /// One for each frame: equal where it looks the same, and 0 where there is nothing.
    pub looks: Vec<u64>,
    pub paint: Paint,
}

pub struct ExportSpec {
    /// Source image files in playback order. The same path may appear more than once. An empty one is a frame
    /// without a picture, which shows the `ground`.
    pub frames: Vec<PathBuf>,
    /// What to multiply each frame's pixel values by; empty = nothing. See [`gain_table`].
    pub gains: Vec<f32>,
    pub fps: f64,
    /// Output size; sources of another shape are letterboxed on black, never stretched.
    pub width: u32,
    pub height: u32,
    /// Make pictures this large, at least as large as the output, and keep only a part.
    pub whole: Option<(u32, u32)>,
    /// Which part of each frame, 0 = the left or top, 1 = the right or bottom; empty = the middle.
    pub parts: Vec<f32>,
    /// What is over the frames.
    pub over: Option<Over>,
    /// The color where a frame has no picture. None = transparent, in formats that can be, and else black.
    pub ground: Option<[u8; 3]>,
    pub format: Format,
    pub encoding: encoding::Encoding,
    /// A WAV file as long as the frames, for a video that [has sound](Format::has_sound).
    pub sound: Option<PathBuf>,
    /// Video: the output file. Image sequence: a folder, which gets `<name>_0001.<ext>`, ...
    pub out: PathBuf,
    /// File-name stem for image sequences.
    pub name: String,
}

impl ExportSpec {
    /// Whether the file says how transparent each pixel is.
    pub fn has_alpha(&self) -> bool {
        self.ground.is_none() && self.encoding.can_be_transparent(self.format) && self.frames.iter().any(|f| f.as_os_str().is_empty())
    }
}

/// The picture in a file, upright, with its transparency.
pub fn read_rgba(path: &Path) -> std::result::Result<image::RgbaImage, String> {
    pictures::read(path).map(image::DynamicImage::into_rgba8)
}

/// Returns the path written (the file, or the folder for a sequence).
/// Leaves no partial output behind on error or cancel, and never damages an existing file
/// at `out` unless the export succeeded.
pub fn export(spec: &ExportSpec, progress: &Progress) -> Result<PathBuf> {
    export::export(spec, progress)
}
