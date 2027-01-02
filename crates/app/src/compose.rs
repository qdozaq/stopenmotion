//! The layers that are in the film, painted over its frames for an export. They look as in the viewer, only as
//! sharp as the export is.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fast_image_resize as fir;
use image::RgbaImage;
use stopenmotion_core::animate::Matrix;
use stopenmotion_core::pt::{Pt, pt};
use stopenmotion_core::{Overlay, Project, Property, sketch, store};
use stopenmotion_media::{self as media, Window};

/// Bytes of pictures to keep: one that stays for the whole film is read once.
const KEPT: usize = 256 << 20;

pub struct Composer {
    project: Project,
    folder: PathBuf,
    /// From the back to the front.
    layers: Vec<u64>,
    kept: Mutex<Kept>,
}

#[derive(Default)]
struct Kept {
    pictures: HashMap<(PathBuf, (u32, u32)), (u64, Arc<RgbaImage>)>,
    now: u64,
}

/// What of a layer is seen at a moment.
enum Art<'a> {
    Picture(PathBuf),
    Strokes(&'a Arc<Vec<stopenmotion_core::Stroke>>),
}

impl Composer {
    /// Of the film from an angle: all that is in it and visible, or only the layer in this row, whatever it is.
    pub fn new(project: &Project, dir: &Path, angle: u64, only: Option<usize>) -> Composer {
        let mut project = project.clone();
        // Places are in units of the picture from the angle that is shown.
        project.view = angle;
        let wanted = |o: &&Overlay| match only {
            Some(row) => o.row == row,
            None => o.visible && o.in_film(),
        };
        let seen = |o: &&Overlay| !o.is_sound() && !o.is_path() && o.angle == angle;
        let layers = project.front_first().into_iter().rev().filter(seen).filter(wanted).map(|o| o.id).collect();
        Composer { folder: store::overlays_dir(dir), layers, project, kept: Mutex::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    fn seen(&self, time: usize) -> impl Iterator<Item = (&Overlay, Art<'_>, usize, Matrix, f32)> {
        self.layers.iter().filter_map(|id| self.project.overlay(*id)).filter_map(move |o| {
            let (art, which) = if o.is_sketch() {
                let strokes = o.strokes_at(time as i64).filter(|s| !s.is_empty())?;
                (Art::Strokes(strokes), Arc::as_ptr(strokes) as usize)
            } else {
                let index = o.source_index(time, self.project.fps)?;
                (Art::Picture(self.folder.join(o.file(index))), index)
            };
            let opacity = o.value(Property::Opacity, time as f64).get(0).clamp(0.0, 1.0);
            (opacity > 0.0).then(|| (o, art, which, self.project.matrix_of(o, time as f64), opacity))
        })
    }

    /// A number for what is seen at a frame: the same where it looks the same, and 0 if there is nothing.
    pub fn look(&self, time: usize) -> u64 {
        let mut hash = DefaultHasher::new();
        let mut any = false;
        for (o, _, which, Matrix { x, y, at }, opacity) in self.seen(time) {
            any = true;
            (o.id, which).hash(&mut hash);
            [x.x, x.y, y.x, y.y, at.x, at.y, opacity].into_iter().for_each(|v| v.to_bits().hash(&mut hash));
        }
        if any { hash.finish().max(1) } else { 0 }
    }

    pub fn paint(&self, time: usize, window: Window, to: &mut RgbaImage) -> Result<(), String> {
        // The picture is as large as it fits, in the middle.
        let (width, height) = media::fit(self.project.size(), window.whole);
        let edge = |whole: u32, size: u32, at: u32| ((whole - size) / 2) as f32 - at as f32;
        let corner = pt(edge(window.whole.0, width, window.at.0), edge(window.whole.1, height, window.at.1));
        let unit = height as f32;
        for (o, art, _, matrix, opacity) in self.seen(time) {
            let matrix = Matrix { x: matrix.x * unit, y: matrix.y * unit, at: matrix.at * unit + corner };
            let (across, down) = (matrix.x.len(), matrix.y.len());
            match art {
                Art::Strokes(strokes) => {
                    let Some(sheet) = sketch::paint(strokes, across.max(down), None) else { continue };
                    let picture = RgbaImage::from_raw(sheet.width as u32, sheet.height as u32, sheet.rgba).ok_or("A sketch could not be painted")?;
                    lay(to, &picture, sheet.from, sheet.to, &matrix, opacity);
                }
                Art::Picture(path) => {
                    let [from, _, end, _] = o.corners(self.project.aspect());
                    let size = end - from;
                    let side = |v: f32| v.round().clamp(1.0, 16384.0) as u32;
                    let picture = self
                        .picture(&path, (side(size.x * across), side(size.y * down)))
                        .map_err(|e| format!("Could not read a picture of the layer {}, {}: {e}", o.name, path.display()))?;
                    lay(to, &picture, from, end, &matrix, opacity);
                }
            }
        }
        Ok(())
    }

    /// Premultiplied, and no larger than it is shown: a picture that is made smaller while it is painted shimmers.
    fn picture(&self, path: &Path, size: (u32, u32)) -> Result<Arc<RgbaImage>, String> {
        let key = (path.to_owned(), size);
        {
            let mut kept = self.kept.lock().unwrap();
            kept.now += 1;
            let now = kept.now;
            if let Some((used, picture)) = kept.pictures.get_mut(&key) {
                *used = now;
                return Ok(picture.clone());
            }
        }
        let mut picture = media::read_rgba(path)?;
        let (width, height) = (picture.width().min(size.0), picture.height().min(size.1));
        if (width, height) != picture.dimensions() {
            let mut small = image::DynamicImage::new_rgba8(width, height);
            let how = fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Lanczos3));
            fir::Resizer::new().resize(&image::DynamicImage::ImageRgba8(picture), &mut small, &how).map_err(|e| e.to_string())?;
            picture = small.into_rgba8();
        }
        for pixel in picture.pixels_mut().filter(|p| p.0[3] < 255) {
            let alpha = u32::from(pixel.0[3]);
            (0..3).for_each(|i| pixel.0[i] = ((u32::from(pixel.0[i]) * alpha + 127) / 255) as u8);
        }
        let picture = Arc::new(picture);
        let mut kept = self.kept.lock().unwrap();
        let now = kept.now;
        kept.pictures.insert(key, (now, picture.clone()));
        let mut bytes: usize = kept.pictures.values().map(|p| p.1.as_raw().len()).sum();
        while bytes > KEPT && kept.pictures.len() > 1 {
            let Some(oldest) = kept.pictures.iter().min_by_key(|p| p.1.0).map(|p| p.0.clone()) else { break };
            bytes -= kept.pictures.remove(&oldest).map_or(0, |p| p.1.as_raw().len());
        }
        Ok(picture)
    }
}

/// Paints a premultiplied picture over another. Its corners are at `from` and `end`, which `matrix` takes to pixels.
fn lay(to: &mut RgbaImage, picture: &RgbaImage, from: Pt, end: Pt, matrix: &Matrix, opacity: f32) {
    let (x, y) = (matrix.x, matrix.y);
    let area = x.x * y.y - x.y * y.x;
    let size = end - from;
    if area.abs() < 1e-6 || size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let corners = [from, pt(end.x, from.y), end, pt(from.x, end.y)].map(|c| matrix.apply(c));
    let (wide, high) = (to.width(), to.height());
    let range = |values: [f32; 4], most: u32| {
        let low = values.into_iter().fold(f32::MAX, f32::min) - 1.0;
        let high = values.into_iter().fold(f32::MIN, f32::max) + 1.0;
        (low.clamp(0.0, most as f32) as u32)..(high.clamp(0.0, most as f32).ceil() as u32)
    };
    let (columns, rows) = (range(corners.map(|c| c.x), wide), range(corners.map(|c| c.y), high));
    let (across, down) = (x.len(), y.len());
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let source = picture.as_raw().as_chunks::<4>().0;
    for row in rows {
        for column in columns.clone() {
            let p = pt(column as f32 + 0.5, row as f32 + 0.5) - matrix.at;
            let p = pt((p.x * y.y - p.y * y.x) / area, (p.y * x.x - p.x * x.y) / area) - from;
            // How much of the pixel it covers, so that edges are smooth when it is turned.
            let inside = |at: f32, size: f32, unit: f32| (at.min(size - at) * unit + 0.5).clamp(0.0, 1.0);
            let cover = inside(p.x, size.x, across) * inside(p.y, size.y, down) * opacity;
            if cover <= 0.0 {
                continue;
            }
            // Between the four pixels around it.
            let place = |at: f32, size: f32, count: usize| {
                let at = (at / size * count as f32 - 0.5).clamp(0.0, (count - 1) as f32);
                let first = at as usize;
                (first, (first + 1).min(count - 1), at - first as f32)
            };
            let ((left, right, fx), (top, bottom, fy)) = (place(p.x, size.x, w), place(p.y, size.y, h));
            let near = [source[top * w + left], source[top * w + right], source[bottom * w + left], source[bottom * w + right]];
            let part = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
            let value = |i: usize| (0..4).map(|n| f32::from(near[n][i]) * part[n]).sum::<f32>() * cover;
            let rest = 1.0 - value(3) / 255.0;
            let pixel = to.get_pixel_mut(column, row);
            for i in 0..4 {
                pixel.0[i] = (value(i) + f32::from(pixel.0[i]) * rest + 0.5) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn put(size: (u32, u32), picture: &RgbaImage, matrix: Matrix, opacity: f32) -> RgbaImage {
        let mut to = RgbaImage::from_pixel(size.0, size.1, Rgba([0, 0, 0, 255]));
        lay(&mut to, picture, pt(0.0, 0.0), pt(1.0, 1.0), &matrix, opacity);
        to
    }

    #[test]
    fn a_picture_at_its_own_size_stays_as_it_is() {
        let picture = RgbaImage::from_fn(8, 8, |x, y| Rgba([x as u8 * 30, y as u8 * 30, 9, 255]));
        let whole = Matrix { x: pt(8.0, 0.0), y: pt(0.0, 8.0), at: pt(0.0, 0.0) };
        assert_eq!(put((8, 8), &picture, whole, 1.0), picture);
        // Made larger it still reaches its edges.
        let red = RgbaImage::from_pixel(2, 2, Rgba([255, 0, 0, 255]));
        assert!(put((8, 8), &red, whole, 1.0).pixels().all(|p| p.0 == [255, 0, 0, 255]));
        // A quarter turn to the right, moved by its height.
        let turned = put((8, 8), &picture, Matrix { x: pt(0.0, 8.0), y: pt(-8.0, 0.0), at: pt(8.0, 0.0) }, 1.0);
        assert_eq!(turned.get_pixel(7, 2), picture.get_pixel(2, 0));
    }

    #[test]
    fn what_is_faint_or_transparent_lets_the_rest_through() {
        let half = RgbaImage::from_pixel(2, 2, Rgba([100, 0, 0, 128]));
        let part = Matrix { x: pt(4.0, 0.0), y: pt(0.0, 8.0), at: pt(2.0, 0.0) };
        let mut to = RgbaImage::from_pixel(8, 8, Rgba([0, 200, 0, 255]));
        lay(&mut to, &half, pt(0.0, 0.0), pt(1.0, 1.0), &part, 0.5);
        assert_eq!((to.get_pixel(1, 4).0, to.get_pixel(6, 4).0), ([0, 200, 0, 255], [0, 200, 0, 255]));
        assert_eq!(to.get_pixel(3, 4).0, [50, 150, 0, 255]);
        // On nothing, what it is and how much.
        let mut to = RgbaImage::new(8, 8);
        lay(&mut to, &half, pt(0.0, 0.0), pt(1.0, 1.0), &part, 1.0);
        assert_eq!((to.get_pixel(3, 4).0, to.get_pixel(7, 4).0), ([100, 0, 0, 128], [0; 4]));
    }
}
