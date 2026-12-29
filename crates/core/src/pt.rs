//! A 2D point in canvas units: the picture is 1.0 tall and `aspect` wide, origin top left.
//! Both axes use the same unit, so angles and distances are true on screen.

use serde::{Deserialize, Serialize};
use std::ops::{Add, Mul, Neg, Sub};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(from = "[f32; 2]", into = "[f32; 2]")]
#[schemars(with = "[f32; 2]")]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

pub const fn pt(x: f32, y: f32) -> Pt {
    Pt { x, y }
}

impl Pt {
    pub fn len(self) -> f32 {
        self.x.hypot(self.y)
    }
    pub fn lerp(self, to: Pt, t: f32) -> Pt {
        self + (to - self) * t
    }
    /// Unit vector, or None when too short to have a direction.
    pub fn unit(self) -> Option<Pt> {
        let l = self.len();
        (l > 1e-6).then(|| self * (1.0 / l))
    }
    /// Turned a quarter turn.
    pub fn perp(self) -> Pt {
        pt(-self.y, self.x)
    }
    pub fn rotated(self, radians: f32) -> Pt {
        let (s, c) = radians.sin_cos();
        pt(self.x * c - self.y * s, self.x * s + self.y * c)
    }
}

impl From<[f32; 2]> for Pt {
    fn from([x, y]: [f32; 2]) -> Pt {
        pt(x, y)
    }
}
impl From<Pt> for [f32; 2] {
    fn from(p: Pt) -> [f32; 2] {
        [p.x, p.y]
    }
}
impl Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        pt(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        pt(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f32> for Pt {
    type Output = Pt;
    fn mul(self, k: f32) -> Pt {
        pt(self.x * k, self.y * k)
    }
}
impl Neg for Pt {
    type Output = Pt;
    fn neg(self) -> Pt {
        self * -1.0
    }
}
