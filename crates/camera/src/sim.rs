//! The simulated camera: a ball bouncing across a tabletop, one step per `sim_advance()`.
//!
//! The background is drawn once and the ball only when the step changes, so a normal frame costs
//! one copy plus the small clock hand, which keeps debug builds fast.

use std::f32::consts::{PI, TAU};
use std::io::Cursor;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::shared::{Event, Shared};

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const FRAME_PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 30);

const TABLE_TOP: usize = 420;
const BALL_RADIUS: f32 = 62.0;
/// Where the ball touches the table.
const GROUND: f32 = 590.0;
/// How long the simulated DSLR takes for a photo, and how much larger that is than its live view.
const PHOTO_TIME: Duration = Duration::from_millis(400);
const PHOTO_SCALE: u32 = 3;
const LEFT_END: u64 = 140;
const TRAVEL: u64 = 1000;
const STRIDE: u64 = 26;
const HOP_STEPS: u64 = 8;
const HOP_HEIGHT: f32 = 110.0;

const CLOCK_X: f32 = 1200.0;
const CLOCK_Y: f32 = 80.0;
const CLOCK_RADIUS: f32 = 40.0;
const CLOCK_TURN_SECONDS: f32 = 3.0;

type Rgb = [f32; 3];

/// Delivers frames until the stream is dropped.
pub fn run(shared: &Shared, inbox: &Receiver<Event>) {
    let background = draw_background();
    let mut step = shared.step();
    let mut scene = draw_scene(&background, step);
    let started = Instant::now();
    let mut next = started;
    loop {
        if shared.step() != step {
            step = shared.step();
            scene = draw_scene(&background, step);
        }
        let mut rgba = shared.pixel_buffer(scene.len());
        rgba.copy_from_slice(&scene);
        draw_clock_hand(&mut rgba, started.elapsed());
        shared.publish(WIDTH as u32, HEIGHT as u32, rgba);

        // After a stall (sleep, busy machine) carry on from now instead of catching up in a burst.
        next = (next + FRAME_PERIOD).max(Instant::now());
        match inbox.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Event::Take(taken)) => {
                // Like a real one, it shows nothing new meanwhile.
                std::thread::sleep(PHOTO_TIME);
                taken.done(Ok(photo(shared.step())));
                shared.advance_step();
            }
            _ => return,
        }
    }
}

/// The scene as a JPEG, larger than it is on screen.
pub fn photo(step: u64) -> Vec<u8> {
    let scene = draw_scene(&draw_background(), step);
    let (width, height) = (WIDTH as u32 * PHOTO_SCALE, HEIGHT as u32 * PHOTO_SCALE);
    let picture = image::RgbImage::from_fn(width, height, |x, y| {
        let at = ((y / PHOTO_SCALE) as usize * WIDTH + (x / PHOTO_SCALE) as usize) * 4;
        image::Rgb([scene[at], scene[at + 1], scene[at + 2]])
    });
    let mut jpeg = Cursor::new(Vec::new());
    picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).expect("memory takes any picture");
    jpeg.into_inner()
}

/// Ball centre and roll angle, a function of the step alone.
fn ball_pose(step: u64) -> (f32, f32, f32) {
    let along = (step % (2 * TRAVEL)) * STRIDE % (2 * TRAVEL);
    let x = LEFT_END + along.min(2 * TRAVEL - along);
    let hop = (step % HOP_STEPS) as f32 / HOP_STEPS as f32;
    let lift = HOP_HEIGHT * (hop * PI).sin();
    let x = x as f32;
    (x, GROUND - BALL_RADIUS - lift, x / BALL_RADIUS)
}

fn draw_background() -> Vec<u8> {
    let mut rgba = Vec::with_capacity(WIDTH * HEIGHT * 4);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let across = x as f32 / WIDTH as f32 - 0.45;
            let color = if y < TABLE_TOP {
                // Wall, lit from the upper left.
                let down = y as f32 / TABLE_TOP as f32 - 0.3;
                let light = 1.0 - 0.45 * (across * across + 0.5 * down * down);
                [168.0 * light, 200.0 * light, 206.0 * light]
            } else {
                let depth = (y - TABLE_TOP) as f32 / (HEIGHT - TABLE_TOP) as f32;
                let seam = (y - TABLE_TOP) % 75 < 2;
                let edge = y - TABLE_TOP < 4;
                let light = (0.86 + 0.18 * depth - 0.3 * across * across)
                    * if seam && !edge { 0.86 } else { 1.0 }
                    * if edge { 1.12 } else { 1.0 };
                [204.0 * light, 158.0 * light, 108.0 * light]
            };
            rgba.extend(color.map(|channel| channel as u8));
            rgba.push(255);
        }
    }
    fill(
        &mut rgba,
        CLOCK_X,
        CLOCK_Y,
        CLOCK_RADIUS,
        CLOCK_RADIUS,
        |dx, dy| {
            let distance = (dx * dx + dy * dy).sqrt();
            let color = if distance > CLOCK_RADIUS - 4.0 {
                [70.0, 84.0, 92.0]
            } else {
                [246.0, 244.0, 236.0]
            };
            (color, CLOCK_RADIUS - distance)
        },
    );
    rgba
}

fn draw_scene(background: &[u8], step: u64) -> Vec<u8> {
    let mut rgba = background.to_vec();
    let (x, y, roll) = ball_pose(step);

    // The shadow gets wider and fainter as the ball rises.
    let height = (GROUND - BALL_RADIUS - y) / HOP_HEIGHT;
    let (shadow_width, shadow_height) = (70.0 + 24.0 * height, 15.0 + 5.0 * height);
    let darkness = 0.5 - 0.28 * height;
    fill(
        &mut rgba,
        x,
        GROUND,
        shadow_width,
        shadow_height,
        |dx, dy| {
            let (u, v) = (dx / shadow_width, dy / shadow_height);
            ([60.0, 40.0, 30.0], darkness * 1.6 * (1.0 - u * u - v * v))
        },
    );

    fill(&mut rgba, x, y, BALL_RADIUS, BALL_RADIUS, |dx, dy| {
        let distance = (dx * dx + dy * dy).sqrt();
        let segment = ((dy.atan2(dx) - roll).rem_euclid(TAU) / TAU * 6.0) as usize;
        let base: Rgb = if distance < 11.0 || segment % 2 == 1 {
            [248.0, 240.0, 224.0]
        } else if segment == 0 {
            [226.0, 78.0, 62.0]
        } else if segment == 2 {
            [44.0, 122.0, 168.0]
        } else {
            [240.0, 178.0, 52.0]
        };
        let (hx, hy) = (dx / BALL_RADIUS + 0.38, dy / BALL_RADIUS + 0.42);
        let light = (1.1 - 0.32 * (hx * hx + hy * hy)).clamp(0.4, 1.1);
        (base.map(|channel| channel * light), BALL_RADIUS - distance)
    });
    rgba
}

fn draw_clock_hand(rgba: &mut [u8], elapsed: Duration) {
    let turn = elapsed.as_secs_f32() % CLOCK_TURN_SECONDS / CLOCK_TURN_SECONDS * TAU;
    let (sin, cos) = turn.sin_cos();
    let reach = CLOCK_RADIUS - 8.0;
    fill(rgba, CLOCK_X, CLOCK_Y, reach, reach, |dx, dy| {
        // Distance to the segment from the dial centre towards 12 o'clock, turned clockwise.
        let along = (dx * sin - dy * cos).clamp(0.0, reach - 3.0);
        let (ox, oy) = (dx - along * sin, dy + along * cos);
        ([214.0, 60.0, 48.0], 2.5 - (ox * ox + oy * oy).sqrt())
    });
}

/// Blends `paint(dx, dy) -> (color, coverage)` over the box of the given half size around a centre.
fn fill(
    rgba: &mut [u8],
    center_x: f32,
    center_y: f32,
    half_width: f32,
    half_height: f32,
    paint: impl Fn(f32, f32) -> (Rgb, f32),
) {
    let columns = (center_x - half_width).max(0.0) as usize
        ..((center_x + half_width).ceil() as usize + 1).min(WIDTH);
    let rows = (center_y - half_height).max(0.0) as usize
        ..((center_y + half_height).ceil() as usize + 1).min(HEIGHT);
    for y in rows {
        for x in columns.clone() {
            let (color, coverage) = paint(x as f32 - center_x, y as f32 - center_y);
            if coverage <= 0.0 {
                continue;
            }
            let coverage = coverage.min(1.0);
            let start = (y * WIDTH + x) * 4;
            for (channel, target) in rgba[start..start + 3].iter_mut().zip(color) {
                *channel = (*channel as f32 * (1.0 - coverage) + target * coverage) as u8;
            }
        }
    }
}

/// Whether two frames are equal apart from the clock.
#[cfg(test)]
pub fn same_scene(a: &[u8], b: &[u8]) -> bool {
    let clock_left = (CLOCK_X - CLOCK_RADIUS) as usize;
    let clock_bottom = (CLOCK_Y + CLOCK_RADIUS) as usize;
    let rows = |rgba| <[u8]>::as_chunks::<{ WIDTH * 4 }>(rgba).0.iter();
    rows(a).zip(rows(b)).enumerate().all(|(y, (a, b))| {
        let end = if y <= clock_bottom {
            clock_left * 4
        } else {
            a.len()
        };
        a[..end] == b[..end]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_moves_the_ball_and_keeps_it_in_view() {
        for step in 0..3000 {
            let (x, y, _) = ball_pose(step);
            assert_ne!(ball_pose(step + 1).0, x, "step {step}");
            assert!(x - BALL_RADIUS > 0.0 && x + BALL_RADIUS < WIDTH as f32);
            assert!(y + BALL_RADIUS <= GROUND && y > BALL_RADIUS);
        }
    }

    #[test]
    fn the_scene_depends_only_on_the_step() {
        let background = draw_background();
        assert!(draw_scene(&background, 7) == draw_scene(&background, 7));
        assert!(!same_scene(
            &draw_scene(&background, 7),
            &draw_scene(&background, 8)
        ));
    }
}
