//! A video or image sequence laid over the picture as a guide. Never part of an export.

use crate::pt::{Pt, pt};
use serde::{Deserialize, Serialize};

/// How source frames map to project frames.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Timing {
    /// Plays at its own speed whatever the project's fps, times `speed`.
    /// A 24 fps clip in a 12 fps project shows every other frame at speed 1.
    RealTime { speed: f64 },
    /// `step` source frames for each project frame, whatever either fps is.
    PerFrame { step: f64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    pub id: u64,
    pub name: String,
    /// File or URL it came from.
    pub source: String,
    /// Folder under the project's `overlays/`, holding `000001.<ext>`, ...
    pub dir: String,
    pub ext: String,
    pub count: usize,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub visible: bool,
    pub locked: bool,
    pub opacity: f32,
    /// Centre, in canvas units.
    pub center: Pt,
    /// 1.0 = fitted inside the picture.
    pub scale: Pt,
    /// Clockwise, in degrees.
    pub rotation: f32,
    /// Project frame (from 0) that shows its first frame. May be negative.
    pub start: i64,
    pub timing: Timing,
    pub looped: bool,
}

impl Default for Overlay {
    fn default() -> Self {
        Overlay {
            id: 0,
            name: String::new(),
            source: String::new(),
            dir: String::new(),
            ext: "jpg".into(),
            count: 0,
            width: 16,
            height: 9,
            fps: 24.0,
            visible: true,
            locked: false,
            opacity: 0.5,
            center: pt(8.0 / 9.0, 0.5),
            scale: pt(1.0, 1.0),
            rotation: 0.0,
            start: 0,
            timing: Timing::RealTime { speed: 1.0 },
            looped: false,
        }
    }
}

impl Overlay {
    /// Source frames that go by per project frame.
    pub fn step(&self, project_fps: f64) -> f64 {
        match self.timing {
            Timing::RealTime { speed } => self.fps * speed / project_fps.max(0.01),
            Timing::PerFrame { step } => step,
        }
    }

    /// Which of its frames shows at project frame `at`; None before its start or after its end.
    pub fn source_index(&self, at: usize, project_fps: f64) -> Option<usize> {
        let since = at as i64 - self.start;
        if since < 0 || self.count == 0 {
            return None;
        }
        // The nudge keeps 2.9999999 from showing frame 2 when 3 is meant.
        let index = (since as f64 * self.step(project_fps) + 1e-6).floor().max(0.0) as usize;
        if self.looped { Some(index % self.count) } else { (index < self.count).then_some(index) }
    }

    /// Length in project frames.
    pub fn duration(&self, project_fps: f64) -> usize {
        let step = self.step(project_fps);
        if step <= 0.0 { usize::MAX } else { (self.count as f64 / step - 1e-6).ceil().max(0.0) as usize }
    }

    /// Changes the speed so that it lasts `frames` project frames.
    pub fn fit_duration(&mut self, frames: usize, project_fps: f64) {
        let step = self.count as f64 / frames.max(1) as f64;
        self.timing = match self.timing {
            Timing::RealTime { .. } => Timing::RealTime { speed: step * project_fps / self.fps.max(0.01) },
            Timing::PerFrame { .. } => Timing::PerFrame { step },
        };
    }

    pub fn file(&self, index: usize) -> String {
        format!("{}/{:06}.{}", self.dir, index + 1, self.ext)
    }

    /// Size at scale 1: as large as fits inside a picture of `aspect`.
    pub fn fitted(&self, aspect: f32) -> Pt {
        let own = self.width.max(1) as f32 / self.height.max(1) as f32;
        if own > aspect { pt(aspect, aspect / own) } else { pt(own, 1.0) }
    }

    /// Corners clockwise from top left, in canvas units.
    pub fn corners(&self, aspect: f32) -> [Pt; 4] {
        let size = self.fitted(aspect);
        let half = pt(size.x * self.scale.x / 2.0, size.y * self.scale.y / 2.0);
        [pt(-half.x, -half.y), pt(half.x, -half.y), half, pt(-half.x, half.y)]
            .map(|c| self.center + c.rotated(self.rotation.to_radians()))
    }

    pub fn contains(&self, p: Pt, aspect: f32) -> bool {
        let size = self.fitted(aspect);
        let local = (p - self.center).rotated(-self.rotation.to_radians());
        local.x.abs() <= (size.x * self.scale.x / 2.0).abs()
            && local.y.abs() <= (size.y * self.scale.y / 2.0).abs()
    }

    /// New scale when a corner grabbed at `from` is dragged to `to`.
    /// Keeps proportions unless `free`, which scales x and y on their own.
    pub fn scale_by_drag(&self, from: Pt, to: Pt, free: bool) -> Pt {
        const MIN: f32 = 0.02;
        let turn = -self.rotation.to_radians();
        let (a, b) = ((from - self.center).rotated(turn), (to - self.center).rotated(turn));
        if free {
            let ratio = |a: f32, b: f32| if a.abs() < 1e-4 { 1.0 } else { b / a };
            pt((self.scale.x * ratio(a.x, b.x)).max(MIN), (self.scale.y * ratio(a.y, b.y)).max(MIN))
        } else {
            let smallest = self.scale.x.min(self.scale.y).max(MIN);
            let k = (b.len() / a.len().max(1e-4)).max(MIN / smallest);
            self.scale * k
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(fps: f64, count: usize) -> Overlay {
        Overlay { fps, count, ..Default::default() }
    }

    #[test]
    fn real_time_skips_frames_to_keep_speed() {
        let o = clip(24.0, 10);
        let shown: Vec<_> = (0..6).map(|f| o.source_index(f, 12.0)).collect();
        assert_eq!(shown, [Some(0), Some(2), Some(4), Some(6), Some(8), None]);
        assert_eq!(o.duration(12.0), 5);
    }

    #[test]
    fn slow_clip_repeats_frames() {
        let shown: Vec<_> = (0..5).map(|f| clip(12.0, 2).source_index(f, 24.0)).collect();
        assert_eq!(shown, [Some(0), Some(0), Some(1), Some(1), None]);
    }

    #[test]
    fn stretch_and_per_frame() {
        let half = Overlay { timing: Timing::RealTime { speed: 0.5 }, ..clip(24.0, 10) };
        assert_eq!(half.source_index(3, 12.0), Some(3));
        let each = Overlay { timing: Timing::PerFrame { step: 1.0 }, ..clip(24.0, 10) };
        assert_eq!(each.source_index(7, 12.0), Some(7));
    }

    #[test]
    fn fractional_rates_do_not_slip() {
        let o = clip(29.97, 30_000);
        for f in 0..9000 {
            assert_eq!(o.source_index(f, 29.97), Some(f));
        }
    }

    #[test]
    fn start_offsets_and_loop() {
        let late = Overlay { start: 3, ..clip(12.0, 2) };
        assert_eq!([2, 3, 4, 5].map(|f| late.source_index(f, 12.0)), [None, Some(0), Some(1), None]);
        let early = Overlay { start: -4, ..clip(12.0, 10) };
        assert_eq!(early.source_index(0, 12.0), Some(4));
        let looped = Overlay { looped: true, ..clip(12.0, 3) };
        assert_eq!(looped.source_index(7, 12.0), Some(1));
    }

    #[test]
    fn fit_duration_reaches_the_length_asked_for() {
        for timing in [Timing::RealTime { speed: 1.0 }, Timing::PerFrame { step: 1.0 }] {
            let mut o = Overlay { timing, ..clip(29.97, 101) };
            for frames in [1, 7, 24, 101, 300] {
                o.fit_duration(frames, 12.0);
                assert_eq!(o.duration(12.0), frames, "{timing:?}");
            }
        }
    }

    #[test]
    fn scaling_is_even_unless_free() {
        let o = Overlay { center: pt(0.0, 0.0), ..clip(24.0, 1) };
        assert_eq!(o.scale_by_drag(pt(0.3, 0.4), pt(0.6, 0.8), false), pt(2.0, 2.0));
        assert_eq!(o.scale_by_drag(pt(0.5, 0.5), pt(1.0, 0.5), true), pt(2.0, 1.0));
        // Turned a quarter turn, a sideways drag on screen changes its own height.
        let turned = Overlay { rotation: 90.0, ..o };
        let s = turned.scale_by_drag(pt(0.5, 0.5), pt(1.0, 0.5), true);
        assert!((s.x - 1.0).abs() < 1e-4 && (s.y - 2.0).abs() < 1e-4, "{s:?}");
    }

    #[test]
    fn hit_test_follows_rotation() {
        let o = Overlay { center: pt(0.8, 0.5), scale: pt(0.5, 0.1), rotation: 90.0, ..clip(24.0, 1) };
        assert!(o.contains(pt(0.8, 0.8), 16.0 / 9.0));
        assert!(!o.contains(pt(1.1, 0.5), 16.0 / 9.0));
    }
}
