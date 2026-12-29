//! Drawn pictures for simulated states, so the app can be tested without a camera or files.

use image::{Rgb, RgbImage, Rgba, RgbaImage};

/// How bright the light is at frame `i` when it flickers by up to `amount`.
pub fn light(i: usize, amount: f32) -> f32 {
    1.0 + amount * (((i * i * 7 + i * 5) % 19) as f32 / 9.0 - 1.0)
}

/// Frame `i` of `n`: a ball flying in an arc over a table.
pub fn frame(i: usize, n: usize, w: u32, h: u32, light_level: f32) -> RgbImage {
    let t = i as f32 / n.saturating_sub(1).max(1) as f32;
    let (cx, cy) = ball(t);
    RgbImage::from_fn(w, h, |x, y| {
        let (u, v) = (x as f32 / h as f32, y as f32 / h as f32);
        let backdrop = if v < 0.72 { [62.0, 78.0, 96.0] } else { [150.0, 112.0, 78.0] };
        let shade = 1.0 - 0.35 * (u / (w as f32 / h as f32) - 0.4).abs() - 0.2 * v;
        let mut c = backdrop.map(|c| c * shade);
        let shadow = ((u - cx) / 0.13).powi(2) + ((v - 0.86) / 0.025).powi(2);
        if shadow < 1.0 {
            c = c.map(|c| c * (0.55 + 0.45 * shadow));
        }
        let d = (u - cx).hypot(v - cy) / 0.09;
        if d < 1.0 {
            let light = (1.15 - ((u - cx + 0.03).hypot(v - cy + 0.03) / 0.09) * 0.55).max(0.3);
            c = [232.0, 96.0, 58.0].map(|c: f32| c * light);
        }
        Rgb(c.map(|c| (c * light_level).clamp(0.0, 255.0) as u8))
    })
}

fn ball(t: f32) -> (f32, f32) {
    (0.2 + 1.35 * t, 0.78 - 0.55 * (1.0 - (2.0 * t - 1.0).powi(2)))
}

/// Frame `i` of `n` of a reference clip: a green hand sweeping round, on a clear background.
pub fn overlay(i: usize, n: usize, w: u32, h: u32) -> RgbaImage {
    let angle = i as f32 / n.max(1) as f32 * std::f32::consts::TAU;
    let (dx, dy) = (angle.sin(), -angle.cos());
    RgbaImage::from_fn(w, h, |x, y| {
        let (u, v) = ((x as f32 - w as f32 / 2.0) / h as f32, y as f32 / h as f32 - 0.5);
        let border = x < 4 || y < 4 || x + 4 >= w || y + 4 >= h;
        let along = u * dx + v * dy;
        let hand = (0.0..0.4).contains(&along) && (u * dy - v * dx).abs() < 0.02;
        let ring = (u.hypot(v) - 0.42).abs() < 0.012;
        if border || hand || ring { Rgba([90, 230, 140, 255]) } else { Rgba([20, 60, 40, 90]) }
    })
}
