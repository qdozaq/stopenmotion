//! Decoding source pictures and fitting them into the output size.

use std::path::Path;

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage};

use crate::{Error, ExportSpec, Result, Window};

/// Loads pictures at one output size. Keeps the scaler's buffers between pictures.
pub struct Loader {
    width: u32,
    height: u32,
    /// Keep only a part of this size.
    kept: Option<(u32, u32)>,
    resizer: Resizer,
}

impl Loader {
    pub fn new(width: u32, height: u32) -> Loader {
        Loader { width, height, kept: None, resizer: Resizer::new() }
    }

    /// For an export: of pictures made as large as its `whole`, keeps the part it asks for.
    pub fn of(spec: &ExportSpec) -> Loader {
        let (width, height) = spec.whole.unwrap_or((spec.width, spec.height));
        let kept = (spec.width.min(width), spec.height.min(height));
        Loader { kept: (kept != (width, height)).then_some(kept), ..Loader::new(width, height) }
    }

    /// The picture upright, on black, scaled to fit and centred.
    #[cfg(test)]
    pub fn load(&mut self, path: &Path) -> Result<RgbImage> {
        self.load_part(path, 0.5)
    }

    /// The same, but if only a part is kept, this one: 0 = the left or top, 1 = the right or bottom.
    pub fn load_part(&mut self, path: &Path, part: f32) -> Result<RgbImage> {
        let picture = decode(path).and_then(|picture| self.letterbox(picture)).map_err(|reason| {
            Error::Failed(format!("Could not read frame {}: {reason}", path.display()))
        })?;
        let Some((width, height)) = self.kept else { return Ok(picture) };
        let (left, top) = self.window(part).at;
        Ok(image::imageops::crop_imm(&picture, left, top, width, height).to_image())
    }

    /// The size of what it loads.
    pub fn size(&self) -> (u32, u32) {
        self.kept.unwrap_or((self.width, self.height))
    }

    /// Where that is in the whole picture.
    pub fn window(&self, part: f32) -> Window {
        let (width, height) = self.size();
        let offset = |room: u32| (room as f32 * part.clamp(0.0, 1.0)).round() as u32;
        Window { whole: (self.width, self.height), at: (offset(self.width - width), offset(self.height - height)) }
    }

    fn letterbox(&mut self, picture: RgbImage) -> std::result::Result<RgbImage, String> {
        let size = picture.dimensions();
        if size == (self.width, self.height) {
            return Ok(picture);
        }
        let (width, height) = fit(size, (self.width, self.height));
        let fitted = if size == (width, height) {
            picture
        } else {
            let source = ImageRef::new(size.0, size.1, &picture, PixelType::U8x3)
                .map_err(|error| error.to_string())?;
            let mut scaled = Image::new(width, height, PixelType::U8x3);
            let options = ResizeOptions::new()
                .resize_alg(ResizeAlg::Convolution(fast_image_resize::FilterType::Lanczos3));
            self.resizer
                .resize(&source, &mut scaled, &options)
                .map_err(|error| error.to_string())?;
            RgbImage::from_raw(width, height, scaled.into_vec()).expect("buffer matches size")
        };
        if (width, height) == (self.width, self.height) {
            return Ok(fitted);
        }
        let mut canvas = RgbImage::new(self.width, self.height);
        let (left, top) = ((self.width - width) / 2, (self.height - height) / 2);
        image::imageops::replace(&mut canvas, &fitted, left.into(), top.into());
        Ok(canvas)
    }
}

/// The largest size with the shape of `source` inside `bounds`.
pub fn fit(source: (u32, u32), bounds: (u32, u32)) -> (u32, u32) {
    let [source_width, source_height, width, height] =
        [source.0, source.1, bounds.0, bounds.1].map(u64::from);
    let scaled = |side: u64, to: u64, from: u64| ((side * to + from / 2) / from).max(1) as u32;
    if source_width * height >= source_height * width {
        (bounds.0, scaled(source_height, width, source_width))
    } else {
        (scaled(source_width, height, source_height), bounds.1)
    }
}

/// A small file can claim to be a picture that fills all memory. The largest cameras stay far below this.
pub fn check_size(decoder: &impl ImageDecoder) -> image::ImageResult<()> {
    if decoder.total_bytes() <= 1 << 30 {
        return Ok(());
    }
    Err(image::ImageError::Limits(image::error::LimitError::from_kind(image::error::LimitErrorKind::DimensionError)))
}

/// The picture in a file, upright.
pub fn read(path: &Path) -> std::result::Result<DynamicImage, String> {
    let read = || -> image::ImageResult<(DynamicImage, Orientation)> {
        let mut decoder = ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
        check_size(&decoder)?;
        // A damaged tag does not make a picture unusable, and the app shows such pictures too.
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        Ok((DynamicImage::from_decoder(decoder)?, orientation))
    };
    let (mut picture, orientation) = read().map_err(|error| error.to_string())?;
    picture.apply_orientation(orientation);
    Ok(picture)
}

fn decode(path: &Path) -> std::result::Result<RgbImage, String> {
    let picture = read(path)?;
    if !picture.color().has_alpha() {
        return Ok(picture.into_rgb8());
    }
    // On black, like the bars. Just dropping alpha would reveal whatever is stored underneath.
    let picture = picture.into_rgba8();
    let mut flat = RgbImage::new(picture.width(), picture.height());
    for (from, to) in picture.pixels().zip(flat.pixels_mut()) {
        let alpha = u16::from(from[3]);
        to.0 = [0, 1, 2].map(|channel| ((u16::from(from[channel]) * alpha + 127) / 255) as u8);
    }
    Ok(flat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, Rgba, RgbaImage};

    #[test]
    fn fit_keeps_the_shape() {
        assert_eq!(fit((1920, 1080), (1280, 720)), (1280, 720));
        assert_eq!(fit((100, 200), (300, 100)), (50, 100));
        assert_eq!(fit((200, 100), (100, 300)), (100, 50));
        assert_eq!(fit((10000, 1), (100, 100)), (100, 1));
    }

    #[test]
    fn letterbox_centres_on_black() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tall.png");
        RgbImage::from_pixel(20, 40, Rgb([200, 100, 50])).save(&path).unwrap();
        let picture = Loader::new(60, 40).load(&path).unwrap();
        for (x, _, pixel) in picture.enumerate_pixels() {
            let expected = if (20..40).contains(&x) { [200, 100, 50] } else { [0, 0, 0] };
            assert_eq!(pixel.0, expected, "column {x}");
        }
    }

    #[test]
    fn transparency_is_flattened_on_black() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("alpha.png");
        let mut picture = RgbaImage::from_pixel(2, 1, Rgba([255, 255, 255, 0]));
        picture.put_pixel(1, 0, Rgba([200, 100, 0, 128]));
        picture.save(&path).unwrap();
        let flat = Loader::new(2, 1).load(&path).unwrap();
        assert_eq!(flat.as_raw(), &[0, 0, 0, 100, 50, 0]);
    }

    #[test]
    fn camera_orientation_is_applied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("turned.jpg");
        // A big-endian TIFF header with one entry: orientation 6, a quarter turn clockwise.
        let exif = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let picture = RgbImage::from_fn(32, 16, |x, _| Rgb([if x < 16 { 255 } else { 0 }; 3]));
        let mut encoder =
            image::codecs::jpeg::JpegEncoder::new(std::fs::File::create(&path).unwrap());
        image::ImageEncoder::set_exif_metadata(&mut encoder, exif.to_vec()).unwrap();
        encoder.encode_image(&picture).unwrap();
        let upright = Loader::new(16, 32).load(&path).unwrap();
        assert!(upright.get_pixel(8, 2)[0] > 250 && upright.get_pixel(8, 29)[0] < 5);
    }

    #[test]
    fn a_picture_with_a_damaged_orientation_tag_is_still_used() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut off.webp");
        let mut file = Vec::new();
        let mut encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut file);
        image::ImageEncoder::set_exif_metadata(&mut encoder, vec![0; 64]).unwrap();
        encoder.encode(&[200, 100, 50].repeat(16), 4, 4, image::ColorType::Rgb8.into()).unwrap();
        file.truncate(file.len() - 32);
        std::fs::write(&path, file).unwrap();
        let mut decoder = ImageReader::open(&path).unwrap().into_decoder().unwrap();
        assert!(decoder.orientation().is_err(), "the tag should be unreadable");
        let picture = Loader::new(4, 4).load(&path).unwrap();
        assert!(picture.pixels().all(|pixel| pixel.0 == [200, 100, 50]));
    }
}
