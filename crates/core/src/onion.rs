//! Onion skinning: which neighbouring frames to overlay, and how strongly.

use crate::project::{Project, Slot};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Onion {
    pub enabled: bool,
    /// How many earlier pictures to show.
    pub before: u32,
    /// How many later pictures to show.
    pub after: u32,
    /// Opacity of the nearest frame, 0..=1.
    pub opacity: f32,
    /// How much of its opacity each further frame loses, 0..=1.
    /// 0: all equally strong. 1: only the nearest one is visible.
    pub falloff: f32,
    /// Colour earlier frames red and later ones blue.
    pub tint: bool,
    /// Also over pictures that were taken, not only over the live view.
    pub on_pictures: bool,
}

impl Default for Onion {
    fn default() -> Self {
        Onion { enabled: true, before: 2, after: 0, opacity: 0.45, falloff: 0.5, tint: false, on_pictures: false }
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

    /// Skins to draw over `slot`, farthest first so the nearest ends up on top. A picture that is
    /// held for several frames counts once, or it would hide the ones around it.
    pub fn skins(&self, project: &Project, slot: Slot) -> Vec<Skin> {
        if !self.enabled {
            return Vec::new();
        }
        // `next` is the first later frame. A picture taken now lands just before it.
        let (here, next) = match slot {
            Slot::Live => (project.live_at, project.live_at),
            Slot::Frame(i) if self.on_pictures && i < project.frames.len() => {
                let (first, last) = project.held(i);
                (first, last + 1)
            }
            Slot::Frame(_) | Slot::Empty(_) => return Vec::new(),
        };
        // Nothing can be lined up with a title.
        let is_picture = |i: &usize| project.frames[*i].words.is_none();
        let mut earlier: Vec<usize> = std::iter::successors(here.checked_sub(1), |i| project.held(*i).0.checked_sub(1))
            .filter(is_picture)
            .take(self.before as usize)
            .collect();
        let mut later: Vec<usize> = std::iter::successors(Some(next), |i| Some(project.held(*i).1 + 1))
            .take_while(|i| *i < project.frames.len())
            .filter(is_picture)
            .take(self.after as usize)
            .collect();
        if project.looped && matches!(slot, Slot::Frame(_)) {
            // In a loop the last picture is before the first one, and has to fit it.
            let n = project.frames.len();
            let back = std::iter::successors(n.checked_sub(1), |i| project.held(*i).0.checked_sub(1)).take_while(|i| *i >= next);
            earlier.extend(back.filter(is_picture).take((self.before as usize).saturating_sub(earlier.len())));
            let on = std::iter::successors(Some(0), |i| Some(project.held(*i).1 + 1)).take_while(|i| *i < here);
            later.extend(on.filter(is_picture).take((self.after as usize).saturating_sub(later.len())));
        }
        let mut skins = Vec::new();
        for distance in (1..=self.before.max(self.after)).rev() {
            let opacity = self.opacity_at(distance);
            if opacity < 1.0 / 255.0 {
                continue;
            }
            let nth = distance as usize - 1;
            skins.extend(later.get(nth).map(|&frame| Skin { frame, opacity, earlier: false }));
            skins.extend(earlier.get(nth).map(|&frame| Skin { frame, opacity, earlier: true }));
        }
        skins
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn onion(before: u32, after: u32) -> Onion {
        Onion { before, after, opacity: 0.8, falloff: 0.5, on_pictures: true, ..Default::default() }
    }
    fn frames(skins: &[Skin]) -> Vec<usize> {
        skins.iter().map(|s| s.frame).collect()
    }

    fn film(live_at: usize, n: usize) -> Project {
        let mut p = Project::default();
        p.insert(0, (0..n).map(|i| i.to_string()));
        Project { live_at, looped: false, ..p }
    }

    #[test]
    fn in_a_loop_the_ends_meet() {
        let mut p = film(6, 6);
        p.looped = true;
        assert_eq!(frames(&onion(1, 1).skins(&p, Slot::Frame(5))), [0, 4]);
        assert_eq!(frames(&onion(2, 0).skins(&p, Slot::Frame(0))), [4, 5]);
        assert_eq!(frames(&onion(9, 0).skins(&p, Slot::Frame(2))), [3, 4, 5, 0, 1]);
        // The next picture is not known to be the last one.
        assert_eq!(frames(&onion(1, 1).skins(&p, Slot::Live)), [5]);
    }

    #[test]
    fn a_held_picture_counts_once() {
        let mut p = film(4, 4);
        p.hold(2, 5);
        p.hold(7, 3);
        // 0 1 2 2 2 2 2 3 3 3
        assert_eq!(frames(&onion(3, 0).skins(&p, Slot::Live)), [1, 6, 9]);
        assert_eq!(frames(&onion(1, 1).skins(&p, Slot::Frame(4))), [7, 1]);
        assert_eq!(frames(&onion(0, 9).skins(&p, Slot::Frame(0))), [7, 2, 1]);
    }

    #[test]
    fn live_shows_the_frames_around_the_insertion_point() {
        assert_eq!(frames(&onion(2, 0).skins(&film(5, 5), Slot::Live)), [3, 4]);
        assert_eq!(frames(&onion(2, 2).skins(&film(3, 5), Slot::Live)), [4, 1, 3, 2]);
    }

    #[test]
    fn a_frame_never_shows_itself() {
        assert_eq!(frames(&onion(1, 1).skins(&film(5, 5), Slot::Frame(2))), [3, 1]);
    }

    #[test]
    fn ends_are_clamped() {
        assert!(onion(3, 0).skins(&film(1, 1), Slot::Frame(0)).is_empty());
        assert!(onion(3, 3).skins(&film(0, 0), Slot::Live).is_empty());
        assert_eq!(frames(&onion(9, 9).skins(&film(3, 3), Slot::Frame(1))), [2, 0]);
    }

    #[test]
    fn falloff_controls_how_fast_skins_fade() {
        let o = onion(3, 0);
        assert_eq!([1, 2, 3].map(|d| o.opacity_at(d)), [0.8, 0.4, 0.2]);
        let flat = Onion { falloff: 0.0, ..o };
        assert_eq!(flat.opacity_at(3), 0.8);
        let steep = Onion { falloff: 1.0, ..o };
        assert_eq!(frames(&steep.skins(&film(4, 4), Slot::Live)), [3]);
    }

    #[test]
    fn pictures_are_shown_as_they_are_unless_asked_for() {
        let o = Onion { on_pictures: false, ..onion(3, 3) };
        assert!(o.skins(&film(4, 4), Slot::Frame(2)).is_empty());
        assert_eq!(o.skins(&film(4, 4), Slot::Live).len(), 3);
    }

    #[test]
    fn off_means_none() {
        assert!(Onion { enabled: false, ..onion(3, 3) }.skins(&film(2, 4), Slot::Live).is_empty());
    }
}
