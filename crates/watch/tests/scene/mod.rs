//! Draws random animation sets, without needing any pictures. Places are in picture heights.

use std::f32::consts::TAU;

/// Repeatable random numbers (splitmix64).
#[derive(Clone)]
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        hash(self.0)
    }
    pub fn range(&mut self, from: f32, to: f32) -> f32 {
        from + (self.roll() >> 40) as f32 / (1u64 << 24) as f32 * (to - from)
    }
    pub fn chance(&mut self, p: f32) -> bool {
        self.range(0.0, 1.0) < p
    }
    pub fn sign(&mut self) -> f32 {
        if self.chance(0.5) { 1.0 } else { -1.0 }
    }
    pub fn colour(&mut self) -> [f32; 3] {
        [0; 3].map(|_| self.range(25.0, 225.0))
    }
}

fn hash(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Smooth random bumps of size 1, from -1 to 1.
fn bumps(seed: u64, x: f32, y: f32) -> f32 {
    let (left, top) = (x.floor(), y.floor());
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (fx, fy) = (ease(x - left), ease(y - top));
    let at = |dx: i64, dy: i64| {
        let place = ((left as i64 + dx) as u64) << 32 ^ ((top as i64 + dy) as u32 as u64);
        (hash(place ^ seed.wrapping_mul(0x9e37_79b9)) >> 48) as f32 / 32768.0 - 1.0
    };
    let upper = at(0, 0) * (1.0 - fx) + at(1, 0) * fx;
    let lower = at(0, 1) * (1.0 - fx) + at(1, 1) * fx;
    upper * (1.0 - fy) + lower * fy
}

/// Bumps of several sizes, the largest `size`.
fn texture(seed: u64, x: f32, y: f32, size: f32) -> f32 {
    let (x, y) = (x / size, y / size);
    0.5 * bumps(seed, x, y) + 0.3 * bumps(seed + 1, x * 2.7, y * 2.7) + 0.2 * bumps(seed + 2, x * 7.0, y * 7.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Set {
    /// Wood, cloth, leaves.
    Textured,
    /// A plain wall and table with a few props.
    Sparse,
    /// A sheet of paper, with at most faint creases.
    Plain,
    Stripes,
    Bricks,
}

#[derive(Clone, Copy, Debug)]
pub enum Shape {
    Ellipse,
    Box,
    /// An outline with this many lumps.
    Blob(f32),
}

#[derive(Clone, Copy, Debug)]
pub struct Thing {
    pub shape: Shape,
    pub at: (f32, f32),
    /// Half the length and half the width.
    pub size: (f32, f32),
    pub angle: f32,
    pub colour: [f32; 3],
    pub contrast: f32,
    pub seed: u64,
}

impl Thing {
    /// A puppet that covers this share of a picture of this shape, wholly inside it.
    pub fn puppet(dice: &mut Dice, wide: f32, share: f32) -> Thing {
        let long = dice.range(1.0, 1.8);
        let shape = match dice.roll() % 3 {
            0 => Shape::Ellipse,
            1 => Shape::Box,
            _ => Shape::Blob((2 + dice.roll() % 5) as f32),
        };
        let area = if matches!(shape, Shape::Box) { 4.0 } else { TAU / 2.0 };
        let half = (share * wide / area / long).sqrt();
        let size = (half * long, half);
        let angle = if share > 0.1 { dice.range(-0.3, 0.3) } else { dice.range(0.0, TAU) };
        let mut place = |room: f32, by: f32| {
            let by = (by * 1.1 + 0.02).min(room / 2.0);
            dice.range(by, room - by)
        };
        let at = (place(wide, size.0), place(1.0, if share > 0.1 { size.1 * 1.3 } else { size.0 }));
        let (colour, contrast) = (dice.colour(), dice.range(0.0, 50.0));
        Thing { shape, at, size, angle, colour, contrast, seed: dice.roll() >> 8 }
    }

    fn colour_at(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        let (x, y) = (x - self.at.0, y - self.at.1);
        let reach = self.size.0.hypot(self.size.1) * 1.3;
        if x.abs() > reach || y.abs() > reach {
            return None;
        }
        let (sin, cos) = self.angle.sin_cos();
        let (u, v) = (x * cos + y * sin, y * cos - x * sin);
        let (a, b) = (u / self.size.0, v / self.size.1);
        let out = match self.shape {
            Shape::Ellipse => a.hypot(b),
            Shape::Box => a.abs().max(b.abs()),
            Shape::Blob(lumps) => a.hypot(b) / (1.0 + 0.25 * (b.atan2(a) * lumps).sin()),
        };
        // Rounded towards the viewer, so darker at its outline.
        let shade = 1.08 - 0.3 * out * out + self.contrast / 128.0 * texture(self.seed, u, v, 0.09);
        (out < 1.0).then(|| self.colour.map(|c| c * shade))
    }
}

/// A forearm with a hand that reaches in from an edge.
#[derive(Clone, Debug)]
pub struct Arm {
    parts: Vec<Thing>,
}

impl Arm {
    /// `edge`: 0 left, 1 top, 2 right, 3 bottom.
    pub fn new(dice: &mut Dice, wide: f32, edge: u64) -> Arm {
        let along = dice.range(0.25, 0.75);
        let (from, inward) = match edge {
            0 => ((0.0, along), 0.0),
            1 => ((along * wide, 0.0), TAU / 4.0),
            2 => ((wide, along), TAU / 2.0),
            _ => ((along * wide, 1.0), -TAU / 4.0),
        };
        let angle = inward + dice.range(-0.45, 0.45);
        let (thick, deep) = (dice.range(0.07, 0.12), dice.range(0.35, 0.65));
        let skin = dice.range(0.35, 1.0);
        let skin = [225.0, 172.0, 140.0].map(|c| c * skin);
        let sleeve = if dice.chance(0.5) { dice.colour() } else { skin };
        let contrast = dice.range(5.0, 30.0);
        let mut part = |away: f32, side: f32, size: (f32, f32), turn: f32, colour| {
            let (sin, cos) = angle.sin_cos();
            let at = (from.0 + away * cos - side * sin, from.1 + away * sin + side * cos);
            Thing { shape: Shape::Ellipse, at, size, angle: angle + turn, colour, contrast, seed: dice.roll() >> 8 }
        };
        let mut parts = vec![
            Thing { shape: Shape::Box, ..part(deep / 2.0 - 0.3, 0.0, (deep / 2.0 + 0.3, thick), 0.0, sleeve) },
            part(deep + 0.05, 0.0, (0.13, thick * 1.25), 0.0, skin),
        ];
        for finger in -1..=2 {
            let f = finger as f32 - 0.5;
            parts.push(part(deep + 0.17, f * thick * 0.55, (0.09, 0.02), f * 0.15, skin));
        }
        Arm { parts }
    }
}

/// How the light differs from plain.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub all: f32,
    /// Factor beyond a line, where the line runs (point, angle) and how wide the change is.
    pub part: Option<(f32, (f32, f32), f32, f32)>,
    /// Factors for red and blue.
    pub tint: (f32, f32),
}

pub const DAY: Light = Light { all: 1.0, part: None, tint: (1.0, 1.0) };

#[derive(Clone, Debug)]
pub struct Scene {
    pub wide: f32,
    pub set: Set,
    seed: u64,
    colours: [[f32; 3]; 2],
    contrast: f32,
    grain: f32,
    props: Vec<Thing>,
    horizon: f32,
    pub things: Vec<Thing>,
    pub arm: Option<Arm>,
    pub light: Light,
    /// How far everything is moved, and turned, as by a bump of the camera.
    pub bump: (f32, f32),
    pub turn: f32,
    /// How far the backdrop above the table is scrolled.
    pub scroll: f32,
    /// Where a scrolling backdrop ends.
    pub backdrop: f32,
}

impl Scene {
    pub fn new(dice: &mut Dice, set: Set, wide: f32) -> Scene {
        let colours = [dice.colour(), dice.colour()];
        let paper = dice.range(120.0, 235.0);
        Scene {
            wide,
            set,
            seed: dice.roll() >> 8,
            colours: if set == Set::Plain { [[paper; 3]; 2] } else { colours },
            contrast: match set {
                Set::Textured => dice.range(25.0, 90.0),
                Set::Sparse => dice.range(0.0, 6.0),
                Set::Plain => dice.range(0.0, 5.0),
                _ => dice.range(2.0, 25.0),
            },
            grain: if set == Set::Stripes || set == Set::Bricks {
                dice.range(0.025, 0.12)
            } else {
                dice.range(0.06, 0.3)
            },
            props: if set == Set::Sparse {
                (0..3 + dice.roll() % 6)
                    .map(|_| {
                        let share = dice.range(0.003, 0.03);
                        Thing::puppet(dice, wide, share)
                    })
                    .collect()
            } else {
                Vec::new()
            },
            horizon: dice.range(0.55, 0.8),
            things: Vec::new(),
            arm: None,
            light: DAY,
            bump: (0.0, 0.0),
            turn: 0.0,
            scroll: 0.0,
            backdrop: dice.range(0.6, 0.85),
        }
    }

    fn colour_at(&self, x: f32, y: f32) -> [f32; 3] {
        for part in self.arm.iter().flat_map(|a| a.parts.iter().rev()) {
            if let Some(c) = part.colour_at(x, y) {
                return c;
            }
        }
        // The arm stands before the camera, not on the table, but a bump moves it as little.
        let (sin, cos) = self.turn.sin_cos();
        let (u, v) = (x - self.wide / 2.0, y - 0.5);
        let x = u * cos + v * sin + self.wide / 2.0 - self.bump.0;
        let y = v * cos - u * sin + 0.5 - self.bump.1;
        for thing in self.things.iter().rev() {
            if let Some(c) = thing.colour_at(x, y) {
                return c;
            }
        }
        let shade = 1.0 - 0.2 * (x / self.wide - 0.4).abs() - 0.15 * y;
        let x = if y < self.backdrop { x - self.scroll } else { x };
        for prop in &self.props {
            if let Some(c) = prop.colour_at(x, y) {
                return c;
            }
        }
        let rough = 1.0 + self.contrast / 100.0 * texture(self.seed, x, y, self.grain);
        let [a, b] = self.colours;
        let c = match self.set {
            Set::Textured | Set::Plain => a,
            Set::Sparse => if y < self.horizon { a } else { b },
            Set::Stripes => if (x / self.grain).rem_euclid(1.0) < 0.5 { a } else { b },
            Set::Bricks => {
                let row = (y / self.grain).floor();
                let along = (x / self.grain / 2.2 + row * 0.5).rem_euclid(1.0);
                if along < 0.06 || (y / self.grain).rem_euclid(1.0) < 0.12 { b } else { a }
            }
        };
        c.map(|c| c * shade * rough)
    }

    /// The scene as a camera shows it, in RGBA. Noise is its standard deviation in levels.
    pub fn draw(&self, width: u32, height: u32, noise: f32, dice: &mut Dice) -> Vec<u8> {
        let grain: Vec<f32> = (0..4096)
            .map(|_| (-2.0 * dice.range(1e-6, 1.0).ln()).sqrt() * (TAU * dice.range(0.0, 1.0)).cos() * noise)
            .collect();
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let (u, v) = ((x as f32 + 0.5) / height as f32, (y as f32 + 0.5) / height as f32);
                let mut light = self.light.all;
                if let Some((factor, at, angle, soft)) = self.light.part {
                    let beyond = (u - at.0) * angle.cos() + (v - at.1) * angle.sin();
                    light *= 1.0 + (factor - 1.0) * (beyond / soft + 0.5).clamp(0.0, 1.0);
                }
                let c = self.colour_at(u, v);
                let (random, tint) = (dice.roll(), [self.light.tint.0, 1.0, self.light.tint.1]);
                for i in 0..3 {
                    let noise = grain[(random >> (12 * i)) as usize % 4096];
                    pixels.push((c[i] * light * tint[i] + noise + 0.5).clamp(0.0, 255.0) as u8);
                }
                pixels.push(255);
            }
        }
        pixels
    }
}
