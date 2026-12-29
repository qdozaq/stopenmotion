//! Onion skinning: which neighbouring frames to overlay, and how strongly.

use crate::project::Slot;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Onion {
    pub enabled: bool,
    /// How many earlier frames to show.
    pub before: u32,
    /// How many later frames to show.
    pub after: u32,
    /// Opacity of the nearest frame, 0..=1.
    pub opacity: f32,
    /// How much of its opacity each further frame loses, 0..=1.
    /// 0: all equally strong. 1: only the nearest one is visible.
    pub falloff: f32,
    /// Colour earlier frames red and later ones blue.
    pub tint: bool,
}

impl Default for Onion {
    fn default() -> Self {
        Onion { enabled: true, before: 2, after: 0, opacity: 0.45, falloff: 0.5, tint: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Skin {
    pub frame: usize,
    pub opacity: f32,
    /// True for a frame that plays earlier than the one being looked at.
    pub earlier: bool,
}

impl Onion {
    pub fn opacity_at(&self, distance: u32) -> f32 {
        let keep = (1.0 - self.falloff).clamp(0.0, 1.0);
        self.opacity.clamp(0.0, 1.0) * keep.powi(distance.saturating_sub(1) as i32)
    }

    /// Skins to draw over `slot`, farthest first so the nearest ends up on top.
    pub fn skins(&self, slot: Slot, live_at: usize, frame_count: usize) -> Vec<Skin> {
        if !self.enabled {
            return Vec::new();
        }
        // `next` is the first later frame. A picture taken now lands just before it.
        let (here, next) = match slot {
            Slot::Live => (live_at, live_at),
            Slot::Frame(i) => (i, i + 1),
            Slot::Empty(_) => return Vec::new(),
        };
        let mut skins = Vec::new();
        for distance in (1..=self.before.max(self.after)).rev() {
            let opacity = self.opacity_at(distance);
            if opacity < 1.0 / 255.0 {
                continue;
            }
            let d = distance as usize;
            if distance <= self.after && next + d - 1 < frame_count {
                skins.push(Skin { frame: next + d - 1, opacity, earlier: false });
            }
            if distance <= self.before && here >= d {
                skins.push(Skin { frame: here - d, opacity, earlier: true });
            }
        }
        skins
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn onion(before: u32, after: u32) -> Onion {
        Onion { before, after, opacity: 0.8, falloff: 0.5, ..Default::default() }
    }
    fn frames(skins: &[Skin]) -> Vec<usize> {
        skins.iter().map(|s| s.frame).collect()
    }

    #[test]
    fn live_shows_the_frames_around_the_insertion_point() {
        assert_eq!(frames(&onion(2, 0).skins(Slot::Live, 5, 5)), [3, 4]);
        assert_eq!(frames(&onion(2, 2).skins(Slot::Live, 3, 5)), [4, 1, 3, 2]);
    }

    #[test]
    fn a_frame_never_shows_itself() {
        assert_eq!(frames(&onion(1, 1).skins(Slot::Frame(2), 5, 5)), [3, 1]);
    }

    #[test]
    fn ends_are_clamped() {
        assert!(onion(3, 0).skins(Slot::Frame(0), 1, 1).is_empty());
        assert!(onion(3, 3).skins(Slot::Live, 0, 0).is_empty());
        assert_eq!(frames(&onion(9, 9).skins(Slot::Frame(1), 3, 3)), [2, 0]);
    }

    #[test]
    fn falloff_controls_how_fast_skins_fade() {
        let o = onion(3, 0);
        assert_eq!([1, 2, 3].map(|d| o.opacity_at(d)), [0.8, 0.4, 0.2]);
        let flat = Onion { falloff: 0.0, ..o };
        assert_eq!(flat.opacity_at(3), 0.8);
        let steep = Onion { falloff: 1.0, ..o };
        assert_eq!(frames(&steep.skins(Slot::Live, 4, 4)), [3]);
    }

    #[test]
    fn off_means_none() {
        assert!(Onion { enabled: false, ..onion(3, 3) }.skins(Slot::Live, 2, 4).is_empty());
    }
}
