//! Titles, credits and subtitles: draws words the size of the film they go into.
//!
//! The preview and the export both use [`draw`], so what people see is what they get.

mod fonts;
mod layout;
mod shade;

use image::{Rgb, RgbImage, Rgba, RgbaImage};

pub use fonts::warm_up;

pub use stopenmotion_core::words::{Font, Place, Words};

/// Where to put the drawing, and the drawing with straight (not premultiplied) alpha.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    pub x: i32,
    pub y: i32,
    pub image: RgbaImage,
}

/// Larger films than this do not exist, and their drawings would not fit in memory.
const LARGEST: u32 = 16_384;

/// The words for a film of this size, as small as the ink. None if there is nothing to draw.
/// Does not draw the card.
pub fn draw(words: &Words, width: u32, height: u32) -> Option<Drawn> {
    if width == 0 || height == 0 || width > LARGEST || height > LARGEST {
        return None;
    }
    let (ink, em) = fonts::with_engine(|engine| layout::ink(engine, words, width, height))?;
    let drawn =
        if words.card.is_some() { ink } else { shade::behind(ink, em, words.color, width, height) };
    trim(drawn)
}

/// Puts it on an RGB picture of the size given to `draw`, the card first if there is one.
pub fn put_on(picture: &mut RgbImage, words: &Words, drawn: Option<&Drawn>) {
    if let Some(card) = words.card {
        picture.pixels_mut().for_each(|pixel| *pixel = Rgb(card));
    }
    let Some(drawn) = drawn else { return };
    let (width, height) = (i64::from(picture.width()), i64::from(picture.height()));
    for (y, row) in drawn.image.rows().enumerate() {
        let y = i64::from(drawn.y) + y as i64;
        if !(0..height).contains(&y) {
            continue;
        }
        for (x, from) in row.enumerate() {
            let x = i64::from(drawn.x) + x as i64;
            let alpha = u32::from(from[3]);
            if alpha == 0 || !(0..width).contains(&x) {
                continue;
            }
            let to = picture.get_pixel_mut(x as u32, y as u32);
            to.0 = [0, 1, 2].map(|channel| {
                let sum = u32::from(from[channel]) * alpha + u32::from(to[channel]) * (255 - alpha);
                ((sum + 127) / 255) as u8
            });
        }
    }
}

/// Lays `top` over `under`, both with straight alpha.
fn over(top: Rgba<u8>, under: Rgba<u8>) -> Rgba<u8> {
    let (a, b) = (u32::from(top[3]), u32::from(under[3]));
    if a == 255 || b == 0 {
        return top;
    }
    if a == 0 {
        return under;
    }
    // Both alphas in 255ths, so everything here is in 255 * 255ths.
    let (a, b) = (a * 255, b * (255 - a));
    let all = a + b;
    let mix = |channel: usize| {
        ((u32::from(top[channel]) * a + u32::from(under[channel]) * b + all / 2) / all) as u8
    };
    Rgba([mix(0), mix(1), mix(2), ((all + 127) / 255) as u8])
}

/// Cuts off the empty edges.
fn trim(drawn: Drawn) -> Option<Drawn> {
    let image = &drawn.image;
    let inked = |pixel: &Rgba<u8>| pixel[3] > 0;
    let top = image.rows().position(|mut row| row.any(inked))? as u32;
    let bottom = image.rows().rposition(|mut row| row.any(inked))? as u32;
    let (mut left, mut right) = (image.width(), 0);
    for row in image.rows() {
        left = row.clone().position(inked).map_or(left, |x| left.min(x as u32));
        right = row.clone().rposition(inked).map_or(right, |x| right.max(x as u32));
    }
    let (width, height) = (right - left + 1, bottom - top + 1);
    if (width, height) == image.dimensions() {
        return Some(drawn);
    }
    let image = image::imageops::crop_imm(image, left, top, width, height).to_image();
    Some(Drawn { x: drawn.x + left as i32, y: drawn.y + top as i32, image })
}

#[cfg(test)]
mod tests;
