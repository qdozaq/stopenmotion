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
    pub fn colour(&mut self) -> Rgb {
        [0; 3].map(|_| self.range(25.0, 225.0))
    }
}

type Rgb = [f32; 3];

const WOOD: &[Rgb] = &[[190., 147., 100.], [150., 105., 70.], [205., 175., 135.], [110., 75., 50.]];
const CARDBOARD: &[Rgb] = &[[185., 150., 110.], [168., 128., 90.]];
const PAPER: &[Rgb] = &[[235., 235., 230.], [200., 205., 210.], [225., 215., 195.]];
const PAINT: &[Rgb] =
    &[[160., 190., 196.], [190., 180., 165.], [140., 170., 140.], [200., 170., 170.], [120., 140., 170.]];
const SKIN: &[Rgb] =
    &[[238., 200., 175.], [212., 158., 128.], [185., 130., 98.], [140., 95., 70.], [90., 62., 48.]];
const CLOTH: &[Rgb] = &[
    [52., 60., 96.],
    [40., 40., 45.],
    [225., 225., 220.],
    [125., 35., 40.],
    [90., 110., 80.],
    [150., 150., 155.],
    [195., 175., 140.],
];

fn one_of(dice: &mut Dice, colours: &[Rgb]) -> Rgb {
    let shade = dice.range(0.8, 1.05);
    colours[dice.roll() as usize % colours.len()].map(|c| c * shade)
}

pub fn grey(c: Rgb) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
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
    /// A painted wall, cardboard or paper behind a table of wood, cardboard or paper.
    Studio,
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
    pub colour: Rgb,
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
        let colour = match dice.roll() % 6 {
            0 => one_of(dice, SKIN),
            1 => one_of(dice, CLOTH),
            2 => one_of(dice, WOOD),
            _ => dice.colour(),
        };
        let contrast = dice.range(0.0, 50.0);
        Thing { shape, at, size, angle, colour, contrast, seed: dice.roll() >> 8 }
    }

    fn colour_at(&self, x: f32, y: f32) -> Option<Rgb> {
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
        let skin = one_of(dice, SKIN);
        let sleeve = if dice.chance(0.5) { one_of(dice, CLOTH) } else { skin };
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

    fn colour_at(&self, x: f32, y: f32) -> Option<Rgb> {
        self.parts.iter().rev().find_map(|part| part.colour_at(x, y))
    }
}

/// How the light differs from plain.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub all: f32,
    /// Factor beyond a line, where the line runs (point, angle) and how wide the change is.
    pub part: Option<(f32, (f32, f32), f32, f32)>,
    /// Factors for red and blue, everywhere and beyond that line.
    pub tint: (f32, f32),
    pub part_tint: (f32, f32),
}

pub const DAY: Light = Light { all: 1.0, part: None, tint: (1.0, 1.0), part_tint: (1.0, 1.0) };

#[derive(Clone, Debug)]
pub struct Scene {
    pub wide: f32,
    pub set: Set,
    seed: u64,
    colours: [Rgb; 2],
    contrast: f32,
    grain: f32,
    props: Vec<Thing>,
    horizon: f32,
    /// How far to the right and down shadows fall, and how much light is left in them.
    shadow: (f32, f32, f32),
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
        let colours = match (set, dice.roll() % 3, dice.roll() % 2) {
            (Set::Studio, wall, table) => [
                one_of(dice, [PAINT, PAINT, [CARDBOARD, PAPER][table as usize]][wall as usize]),
                one_of(dice, [WOOD, [CARDBOARD, PAPER][wall as usize % 2]][table as usize]),
            ],
            _ => [dice.colour(), dice.colour()],
        };
        let paper = dice.range(120.0, 235.0);
        Scene {
            wide,
            set,
            seed: dice.roll() >> 8,
            colours: if set == Set::Plain { [[paper; 3]; 2] } else { colours },
            contrast: match set {
                Set::Textured => dice.range(25.0, 90.0),
                Set::Sparse | Set::Studio => dice.range(0.0, 6.0),
                Set::Plain => dice.range(0.0, 5.0),
                _ => dice.range(2.0, 25.0),
            },
            grain: if set == Set::Stripes || set == Set::Bricks {
                dice.range(0.025, 0.12)
            } else {
                dice.range(0.06, 0.3)
            },
            props: if set == Set::Sparse || set == Set::Studio {
                (0..dice.roll() % 6 + if set == Set::Sparse { 3 } else { 0 })
                    .map(|_| {
                        let share = dice.range(0.003, 0.03);
                        Thing::puppet(dice, wide, share)
                    })
                    .collect()
            } else {
                Vec::new()
            },
            horizon: dice.range(0.55, 0.8),
            shadow: (dice.range(-0.04, 0.04), dice.range(0.0, 0.04), dice.range(0.6, 1.0)),
            things: Vec::new(),
            arm: None,
            light: DAY,
            bump: (0.0, 0.0),
            turn: 0.0,
            scroll: 0.0,
            backdrop: dice.range(0.6, 0.85),
        }
    }

    fn colour_at(&self, x: f32, y: f32) -> Rgb {
        let (right, down, dim) = self.shadow;
        if let Some(c) = self.arm.as_ref().and_then(|arm| arm.colour_at(x, y)) {
            return c;
        }
        let mut shade = 1.0;
        if self.arm.as_ref().is_some_and(|arm| arm.colour_at(x - right, y - down).is_some()) {
            shade = dim;
        }
        // The arm stands before the camera, not on the table, but a bump moves it as little.
        let (sin, cos) = self.turn.sin_cos();
        let (u, v) = (x - self.wide / 2.0, y - 0.5);
        let x = u * cos + v * sin + self.wide / 2.0 - self.bump.0;
        let y = v * cos - u * sin + 0.5 - self.bump.1;
        for thing in self.things.iter().rev() {
            if let Some(c) = thing.colour_at(x, y) {
                return c.map(|c| c * shade);
            }
        }
        if self.things.iter().any(|thing| thing.colour_at(x - right, y - down).is_some()) {
            shade = shade.min(dim);
        }
        let shade = shade * (1.0 - 0.2 * (x / self.wide - 0.4).abs() - 0.15 * y);
        let x = if y < self.backdrop { x - self.scroll } else { x };
        for prop in &self.props {
            if let Some(c) = prop.colour_at(x, y) {
                return c.map(|c| c * shade);
            }
        }
        let board = self.set == Set::Studio && y >= self.horizon;
        // Wood has long lines.
        let (along, across) = if board { (x * 0.15, y * 2.0) } else { (x, y) };
        let rough = 1.0 + self.contrast / 100.0 * texture(self.seed, along, across, self.grain);
        let [a, b] = self.colours;
        let c = match self.set {
            Set::Textured | Set::Plain => a,
            Set::Sparse | Set::Studio => if y < self.horizon { a } else { b },
            Set::Stripes => if (x / self.grain).rem_euclid(1.0) < 0.5 { a } else { b },
            Set::Bricks => {
                let row = (y / self.grain).floor();
                let along = (x / self.grain / 2.2 + row * 0.5).rem_euclid(1.0);
                if along < 0.06 || (y / self.grain).rem_euclid(1.0) < 0.12 { b } else { a }
            }
        };
        c.map(|c| c * shade * rough)
    }

    /// Gives the arm the brightness of what is behind it, so that only its colour tells it.
    pub fn hide_arm(&mut self) {
        let Some(mut arm) = self.arm.take() else { return };
        for part in &mut arm.parts {
            let at = (part.at.0.clamp(0.0, self.wide), part.at.1.clamp(0.0, 1.0));
            let same = grey(self.colour_at(at.0, at.1)) / grey(part.colour);
            part.colour = part.colour.map(|c| (c * same).min(250.0));
        }
        self.arm = Some(arm);
    }

    /// The share of the arm that has another colour than what was there before.
    pub fn arm_stands_out(&self, before: &Scene) -> f32 {
        let (mut all, mut differs) = (0, 0);
        for i in 0..100 * 100 {
            let (x, y) = ((i % 100) as f32 / 100.0 * self.wide, (i / 100) as f32 / 100.0);
            if let Some(c) = self.arm.as_ref().and_then(|arm| arm.colour_at(x, y)) {
                let was = before.colour_at(x, y);
                all += 1;
                differs += (c.iter().zip(was).map(|(a, b)| (a - b).powi(2)).sum::<f32>() > 30.0f32.powi(2)) as i32;
            }
        }
        differs as f32 / all.max(1) as f32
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
                let mut tint = [self.light.tint.0, 1.0, self.light.tint.1];
                if let Some((factor, at, angle, soft)) = self.light.part {
                    let beyond = (u - at.0) * angle.cos() + (v - at.1) * angle.sin();
                    let much = (beyond / soft + 0.5).clamp(0.0, 1.0);
                    light *= 1.0 + (factor - 1.0) * much;
                    tint[0] *= 1.0 + (self.light.part_tint.0 - 1.0) * much;
                    tint[2] *= 1.0 + (self.light.part_tint.1 - 1.0) * much;
                }
                let c = self.colour_at(u, v);
                let random = dice.roll();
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
