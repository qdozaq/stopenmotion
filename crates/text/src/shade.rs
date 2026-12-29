//! A soft edge and shadow behind the words, so that they can be read on any picture.

use image::{Rgba, RgbaImage};

use crate::{Drawn, over};

/// All of these are fractions of the size of the letters.
const EDGE: f32 = 0.045;
const GLOW: f32 = 0.18;
const DROP: f32 = 0.04;

/// Letters up to this size, of the film's shorter side, get all of that.
const USUAL: f32 = 0.08;

/// The same words with the shade behind them. `em` is the size of the letters in pixels.
pub fn behind(ink: Drawn, em: f32, color: [u8; 3], width: u32, height: u32) -> Drawn {
    // Large letters are easy to read as they are, and a shade as large as theirs looks dirty.
    let usual = USUAL * height.min(width) as f32;
    let em = em.min((em * usual).sqrt());
    // Room for the shade, but not outside the film.
    let room = (em * (GLOW * 2.0 + DROP)).ceil() as u32 + 1;
    let (left, top) = ((ink.x as u32).min(room), (ink.y as u32).min(room));
    let (x, y) = (ink.x as u32 - left, ink.y as u32 - top);
    let size = (
        (ink.image.width() + left + room).min(width - x),
        (ink.image.height() + top + room).min(height - y),
    );
    let mut cover = Plane::new(size.0 as usize, size.1 as usize);
    for (from_y, row) in ink.image.rows().enumerate() {
        let start = (from_y + top as usize) * cover.width + left as usize;
        for (to, pixel) in cover.values[start..].iter_mut().zip(row) {
            *to = f32::from(pixel[3]) / 255.0;
        }
    }
    let edge = Blurred::new(&cover, em * EDGE);
    let glow = Blurred::new(&cover, em * GLOW);

    let shade = if is_light(color) { 0 } else { 255 };
    let mut image = RgbaImage::new(size.0, size.1);
    let (mut edges, mut glows) = (vec![0.0; cover.width], vec![0.0; cover.width]);
    for (y, row) in image.rows_mut().enumerate() {
        edge.row(y as f32, &mut edges);
        glow.row(y as f32 - em * DROP, &mut glows);
        for ((pixel, edge), glow) in row.zip(&edges).zip(&glows) {
            let edge = (edge * 3.0).min(1.0) * 0.8;
            let glow = (glow * 1.3).min(1.0) * 0.45;
            let alpha = edge + glow - edge * glow;
            *pixel = Rgba([shade, shade, shade, (alpha * 255.0 + 0.5) as u8]);
        }
    }
    for (from_x, from_y, pixel) in ink.image.enumerate_pixels() {
        let to = image.get_pixel_mut(from_x + left, from_y + top);
        *to = over(*pixel, *to);
    }
    Drawn { x: x as i32, y: y as i32, image }
}

/// Whether black stands out more against it than white does.
fn is_light(color: [u8; 3]) -> bool {
    let [r, g, b] = color.map(|channel| (f32::from(channel) / 255.0).powf(2.2));
    0.2126 * r + 0.7152 * g + 0.0722 * b > 0.18
}

struct Plane {
    width: usize,
    height: usize,
    values: Vec<f32>,
}

impl Plane {
    fn new(width: usize, height: usize) -> Plane {
        Plane { width, height, values: vec![0.0; width * height] }
    }

    /// Smaller by a whole number, by averaging.
    fn shrunk(&self, step: usize) -> Plane {
        let mut small = Plane::new(self.width.div_ceil(step), self.height.div_ceil(step));
        let share = 1.0 / (step * step) as f32;
        for (y, row) in self.values.chunks_exact(self.width).enumerate() {
            let to = &mut small.values[y / step * small.width..][..small.width];
            for (to, from) in to.iter_mut().zip(row.chunks(step)) {
                *to += from.iter().sum::<f32>() * share;
            }
        }
        small
    }

    /// The average along each row, `radius` to both sides, turned so that the next call does the
    /// columns. The radius need not be whole, or small previews would look different.
    fn averaged(&self, radius: f32) -> Plane {
        let mut turned = Plane::new(self.height, self.width);
        let (whole, part) = (radius as usize, radius.fract());
        let share = 1.0 / (2.0 * radius + 1.0);
        let mut padded = vec![0.0; self.width + 2 * whole + 3];
        for (y, row) in self.values.chunks_exact(self.width).enumerate() {
            padded[whole + 1..][..self.width].copy_from_slice(row);
            let mut sum: f32 = padded[1..=2 * whole + 1].iter().sum();
            for x in 0..self.width {
                turned.values[x * self.height + y] =
                    (sum + part * (padded[x] + padded[x + 2 * whole + 2])) * share;
                sum += padded[x + 2 * whole + 2] - padded[x + 1];
            }
        }
        turned
    }
}

/// A blurred plane, kept small as it has no detail anyway. That is much quicker.
struct Blurred {
    plane: Plane,
    step: usize,
}

impl Blurred {
    /// Two running averages each way: close enough to a real blur, and as quick for any radius.
    fn new(plane: &Plane, radius: f32) -> Blurred {
        let step = (radius / 2.0).max(1.0) as usize;
        let radius = radius / step as f32;
        let small = plane.shrunk(step);
        Blurred {
            plane: small.averaged(radius).averaged(radius).averaged(radius).averaged(radius),
            step,
        }
    }

    /// One row at full size, with everything between the values filled in evenly.
    fn row(&self, y: f32, out: &mut [f32]) {
        let place = |full: f32, count: usize| {
            let at = ((full + 0.5) / self.step as f32 - 0.5).clamp(0.0, (count - 1) as f32);
            (at as usize, (at as usize + 1).min(count - 1), at.fract())
        };
        let (above, below, down) = place(y, self.plane.height);
        let row = |y: usize| &self.plane.values[y * self.plane.width..][..self.plane.width];
        let mixed: Vec<f32> =
            row(above).iter().zip(row(below)).map(|(a, b)| a + (b - a) * down).collect();
        for (x, to) in out.iter_mut().enumerate() {
            let (left, right, along) = place(x as f32, mixed.len());
            *to = mixed[left] + (mixed[right] - mixed[left]) * along;
        }
    }
}
