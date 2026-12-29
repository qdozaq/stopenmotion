//! Pictures for someone who cannot see the window: a frame, the live view, or many frames on one sheet. They
//! are made from the files and the camera, so they work while the window is covered.

use crate::files;
use image::{DynamicImage, GenericImage, RgbImage, imageops::FilterType};
use std::path::PathBuf;
use std::sync::Arc;
use stopenmotion_camera::Frame;

/// What to look at.
#[derive(Debug, Clone, PartialEq)]
pub enum Of {
    /// What the camera sees.
    Live,
    Frame(usize),
    /// From, to, both included.
    Sheet(usize, usize),
    /// The picture as it is in the window, with layers and onion skins.
    Viewer,
    Window,
}

impl std::str::FromStr for Of {
    type Err = String;
    fn from_str(text: &str) -> Result<Of, String> {
        let number = |t: &str| t.trim().parse::<usize>();
        match text {
            "live" => return Ok(Of::Live),
            "viewer" => return Ok(Of::Viewer),
            "window" => return Ok(Of::Window),
            "all" => return Ok(Of::Sheet(0, usize::MAX)),
            _ => {}
        }
        if let Ok(frame) = number(text) {
            return Ok(Of::Frame(frame));
        }
        match text.split_once('-').map(|(a, b)| (number(a), number(b))) {
            Some((Ok(a), Ok(b))) if a <= b => Ok(Of::Sheet(a, b)),
            _ => Err(format!("Cannot look at {text:?}. Use live, viewer, window, all, a frame such as 12, or frames such as 0-23")),
        }
    }
}

/// What it is made from. Making it takes a while, so that is not done where the window is drawn.
pub enum Source {
    Live(Arc<Frame>),
    Files(Vec<(usize, PathBuf)>),
}

/// The most pictures on one sheet: with more of them one sees nothing.
const MOST: usize = 30;

/// Up to [`MOST`] frames, evenly spread, the first and the last always among them.
pub fn spread(from: usize, to: usize) -> Vec<usize> {
    let count = to - from + 1;
    if count <= MOST {
        return (from..=to).collect();
    }
    (0..MOST).map(|i| from + i * (count - 1) / (MOST - 1)).collect()
}

/// A JPEG whose longer side has this many pixels, or fewer if there are fewer.
pub fn make(source: Source, size: u32) -> Result<Vec<u8>, String> {
    let size = size.clamp(64, 4096);
    let picture = match source {
        Source::Live(frame) => {
            let rgba = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.clone()).ok_or("The camera sent a broken frame")?;
            fitted(&DynamicImage::ImageRgba8(rgba), size, size)
        }
        Source::Files(files) => match files.as_slice() {
            [] => return Err("There are no frames there".into()),
            [(_, file)] => fitted(&files::read_upright(file)?.0, size, size),
            files => sheet(files, size)?,
        },
    };
    jpeg(&picture)
}

/// Any picture, made smaller if it is larger than this.
pub fn small(picture: &DynamicImage, size: u32) -> Result<Vec<u8>, String> {
    let size = size.clamp(64, 4096);
    jpeg(&fitted(picture, size, size))
}

fn jpeg(picture: &RgbImage) -> Result<Vec<u8>, String> {
    let mut jpeg = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85);
    picture.write_with_encoder(encoder).map_err(|e| e.to_string())?;
    Ok(jpeg)
}

fn fitted(picture: &DynamicImage, width: u32, height: u32) -> RgbImage {
    if picture.width() <= width && picture.height() <= height {
        return picture.to_rgb8();
    }
    picture.resize(width, height, FilterType::Triangle).to_rgb8()
}

/// Frames in rows, each with its number.
fn sheet(files: &[(usize, PathBuf)], size: u32) -> Result<RgbImage, String> {
    let columns = (files.len() as f32).sqrt().ceil() as u32;
    let rows = (files.len() as u32).div_ceil(columns);
    let width = (size / columns).max(48);
    let first = files::read_upright(&files[0].1)?.0;
    let height = (width * first.height() / first.width().max(1)).max(16);
    let mut all = RgbImage::from_pixel(columns * width, rows * height, image::Rgb([20, 20, 21]));
    for (i, (frame, file)) in files.iter().enumerate() {
        let (x, y) = (i as u32 % columns * width, i as u32 / columns * height);
        // One that is gone leaves its place empty.
        if let Ok((picture, _)) = files::read_upright(file) {
            let _ = all.copy_from(&fitted(&picture, width - 2, height - 2), x + 1, y + 1);
        }
        number(&mut all, *frame, x + 4, y + 4, (width / 90).clamp(1, 4));
    }
    Ok(all)
}

/// Writes a number, white on black. Each digit is 3 by 5 dots.
fn number(on: &mut RgbImage, value: usize, x: u32, y: u32, dot: u32) {
    const DIGITS: [u16; 10] = [0o75557, 0o26227, 0o71747, 0o71717, 0o55711, 0o74717, 0o74757, 0o71111, 0o75757, 0o75717];
    let text = value.to_string();
    let mut paint = |x: u32, y: u32, w: u32, h: u32, color| {
        for (px, py) in (y..y + h).flat_map(|py| (x..x + w).map(move |px| (px, py))) {
            if px < on.width() && py < on.height() {
                on.put_pixel(px, py, image::Rgb(color));
            }
        }
    };
    paint(x, y, (text.len() as u32 * 4 + 1) * dot, 7 * dot, [0, 0, 0]);
    for (i, digit) in text.bytes().map(|b| DIGITS[usize::from(b - b'0')]).enumerate() {
        for (row, column) in (0..5).flat_map(|r| (0..3).map(move |c| (r, c))) {
            if digit >> (3 * (4 - row) + 2 - column) & 1 == 1 {
                paint(x + (i as u32 * 4 + 1 + column) * dot, y + (1 + row) * dot, dot, dot, [255, 255, 255]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_to_look_at() {
        assert_eq!("12".parse(), Ok(Of::Frame(12)));
        assert_eq!("0-23".parse(), Ok(Of::Sheet(0, 23)));
        assert!("5-2".parse::<Of>().is_err() && "cat".parse::<Of>().is_err());
        assert_eq!(spread(3, 5), [3, 4, 5]);
        let many = spread(0, 999);
        assert_eq!((many.len(), many[0], many[MOST - 1]), (MOST, 0, 999));
    }

    #[test]
    fn a_sheet_has_every_frame_with_its_number() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<_> = (0..5u8)
            .map(|i| {
                let file = dir.path().join(format!("{i}.png"));
                RgbImage::from_pixel(320, 180, image::Rgb([i * 50, 0, 0])).save(&file).unwrap();
                (usize::from(i) + 8, file)
            })
            .collect();
        let sheet = image::load_from_memory(&make(Source::Files(files), 900).unwrap()).unwrap().to_rgb8();
        assert_eq!(sheet.dimensions(), (900, 336));
        assert!(sheet.get_pixel(450, 100)[0].abs_diff(50) < 6 && sheet.get_pixel(450, 280)[0].abs_diff(200) < 6);
        // White dots of the number.
        assert!(sheet.enumerate_pixels().any(|(x, y, p)| x < 40 && y < 40 && p[1] > 200));
    }
}
