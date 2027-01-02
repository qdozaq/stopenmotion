//! Clips on the layers of the timeline: videos, pictures, motion paths and sketches to animate along with,
//! which are laid over the picture and never part of the film, and the sounds, which can be.

use crate::animate::{HOME, Keyframes};
use crate::{MotionPath, SketchLayer};
use crate::guide::MAX_TICKS;
use crate::sketch::MAX_FRAMES;
use crate::pt::{Pt, pt};
use serde::{Deserialize, Serialize};

/// How source frames map to project frames.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Timing {
    /// Plays at its own speed whatever the project's fps, times `speed`.
    /// A 24 fps clip in a 12 fps project shows every other frame at speed 1.
    RealTime { speed: f64 },
    /// `step` source frames for each project frame, whatever either fps is.
    PerFrame { step: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A video or an image.
    #[default]
    Picture,
    /// Heard, not seen. Its `count` and `fps` are in units of [`SOUND_UNITS`] a second.
    Sound,
    /// A motion path, with a tick for each frame it lasts.
    Path,
    /// Drawn by hand, frame by frame. They were once called drawings.
    #[serde(alias = "drawing")]
    Sketch,
}

/// How many "frames" a second of sound has. Fine enough for any cut to be exact to the ear.
pub const SOUND_UNITS: f64 = 100.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
/// A clip on a layer: a video or image, audio, a motion path, or sketches.
pub struct Overlay {
    pub id: u64,
    pub kind: Kind,
    /// The angle it is laid over. Means nothing for a sound.
    pub angle: u64,
    pub name: String,
    /// File or URL it came from.
    pub source: String,
    /// Folder under the project's `overlays/`, holding `000001.<ext>`, ...
    pub dir: String,
    pub ext: String,
    /// Frames of the source; hundredths of a second for audio.
    pub count: usize,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// For audio, false = muted.
    pub visible: bool,
    /// true = in the film and its exports, false = a reference to animate against. Null = as is usual for its kind:
    /// audio is in the film, all else is a reference. A motion path always is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export: Option<bool>,
    pub locked: bool,
    /// 0 to 1.
    pub opacity: f32,
    /// Of a sound, 0..=1.
    pub volume: f32,
    /// Position [x, y] in units of the frame's height, from its top left: in 16:9 the middle is [0.889, 0.5].
    /// With a parent, [0.889, 0.5] is the middle of the parent. Where there are keyframes, those count instead of
    /// this; the same goes for scale, rotation and opacity.
    pub center: Pt,
    /// [x, y]. 1 = fits the frame.
    pub scale: Pt,
    /// Clockwise, in degrees.
    pub rotation: f32,
    /// The point that is at its position, and that it turns and scales around, from its middle: [x, y] in units
    /// of the frame's height, at scale 1.
    #[serde(skip_serializing_if = "is_middle")]
    pub anchor: Pt,
    /// Id of the layer it follows. Its position, scale and rotation are then relative to that one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
    #[serde(skip_serializing_if = "Keyframes::is_empty")]
    pub keyframes: Keyframes,
    /// Project frame (from 0) that shows its first frame. May be negative.
    pub start: i64,
    pub timing: Timing,
    /// Starts over at the end of its part of the source.
    pub looped: bool,
    /// The part of the source it uses, in source frames. An end of 0 means all the rest.
    pub source_in: f64,
    pub source_out: f64,
    /// Looped only: how far into its part it begins, in source frames.
    pub loop_from: f64,
    /// Looped only: how many project frames it lasts; None = for ever.
    pub length: Option<i64>,
    /// Of a path only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<MotionPath>,
    /// Of a sketch layer only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sketch: Option<SketchLayer>,
    /// Its layer in the timeline. Row 0 is at the top, and in front in the picture.
    pub row: usize,
}

impl Default for Overlay {
    fn default() -> Self {
        Overlay {
            id: 0,
            kind: Kind::Picture,
            angle: 0,
            name: String::new(),
            source: String::new(),
            dir: String::new(),
            ext: "jpg".into(),
            count: 0,
            width: 16,
            height: 9,
            fps: 24.0,
            visible: true,
            export: None,
            locked: false,
            opacity: 0.5,
            volume: 1.0,
            center: HOME,
            scale: pt(1.0, 1.0),
            rotation: 0.0,
            anchor: Pt::default(),
            parent: None,
            keyframes: Keyframes::default(),
            start: 0,
            timing: Timing::RealTime { speed: 1.0 },
            looped: false,
            source_in: 0.0,
            source_out: 0.0,
            loop_from: 0.0,
            length: None,
            path: None,
            sketch: None,
            row: 0,
        }
    }
}

fn is_middle(p: &Pt) -> bool {
    *p == Pt::default()
}

/// A length in frames, rounded up but not for a rounding error.
fn frames(length: f64) -> i64 {
    ((length - 1e-6).ceil() as i64).max(1)
}

impl Overlay {
    pub fn is_sound(&self) -> bool {
        self.kind == Kind::Sound
    }
    pub fn is_path(&self) -> bool {
        self.kind == Kind::Path
    }
    pub fn is_picture(&self) -> bool {
        self.kind == Kind::Picture
    }
    /// Whether it is part of the film. The rest is only there while one works.
    pub fn in_film(&self) -> bool {
        !self.is_path() && self.export.unwrap_or(self.is_sound())
    }
    /// Makes it part of the film or a reference. What is usual is not written down.
    pub fn set_in_film(&mut self, on: bool) {
        self.export = (on != self.is_sound() && !self.is_path()).then_some(on);
    }

    /// The tick of a path to line the object up with at project frame `at`.
    pub fn tick_for(&self, at: usize) -> Option<usize> {
        let i = at as i64 - self.start;
        (0..self.path.as_ref()?.ticks as i64).contains(&i).then_some(i as usize)
    }

    /// Seconds of the source that go by per second of the film.
    pub fn speed(&self, project_fps: f64) -> f64 {
        self.step(project_fps) * project_fps / self.fps.max(0.01)
    }

    /// Where in the source it is, in source frames, at a point in time given in project frames.
    /// None before its start or after its end.
    pub fn source_at(&self, time: f64, project_fps: f64) -> Option<f64> {
        let since = time - self.start as f64;
        if since < 0.0 || self.duration(project_fps).is_some_and(|d| since >= d as f64) {
            return None;
        }
        let (from, to) = self.used();
        let along = since * self.step(project_fps);
        if self.looped {
            return Some(from + (along + self.loop_from).rem_euclid(to - from));
        }
        Some(from + along).filter(|at| *at < to)
    }

    /// The first point in time, in project frames, at which it reaches `at` in the source.
    /// None if its part of the source does not include that.
    pub fn time_of(&self, at: f64, project_fps: f64) -> Option<f64> {
        let (from, to) = self.used();
        if !(from..to).contains(&at) {
            return None;
        }
        let mut along = at - from;
        if self.looped {
            along = (along - self.loop_from).rem_euclid(to - from);
        }
        let since = along / self.step(project_fps);
        self.duration(project_fps).is_none_or(|d| since < d as f64).then_some(self.start as f64 + since)
    }

    /// Source frames that go by per project frame.
    pub fn step(&self, project_fps: f64) -> f64 {
        match self.timing {
            Timing::RealTime { speed } => self.fps * speed / project_fps.max(0.01),
            Timing::PerFrame { step } => step,
        }
    }

    /// The part of the source it uses, in source frames: from the first, up to the second.
    pub fn used(&self) -> (f64, f64) {
        let count = self.count.max(1) as f64;
        let from = if (0.0..count).contains(&self.source_in) { self.source_in } else { 0.0 };
        let to = if self.source_out > from && self.source_out <= count { self.source_out } else { count };
        (from, to)
    }

    /// Which of its frames shows at project frame `at`; None before its start or after its end.
    pub fn source_index(&self, at: usize, project_fps: f64) -> Option<usize> {
        let since = at as i64 - self.start;
        if self.count == 0 || since < 0 || self.duration(project_fps).is_some_and(|d| since >= d) {
            return None;
        }
        let (from, to) = self.used();
        // The nudge keeps 2.9999999 from showing frame 2 when 3 is meant.
        let mut along = since as f64 * self.step(project_fps) + 1e-6;
        if self.looped {
            along = (along + self.loop_from).rem_euclid(to - from);
        }
        Some(((from + along) as usize).min(to.ceil() as usize - 1))
    }

    /// Project frames that one pass through its part of the source takes.
    pub fn pass(&self, project_fps: f64) -> i64 {
        if let Some(path) = &self.path {
            return path.ticks.max(1) as i64;
        }
        if let Some(sketch) = &self.sketch {
            return sketch.frames.max(1) as i64;
        }
        let (from, to) = self.used();
        frames((to - from) / self.step(project_fps))
    }

    /// Length in project frames; None if it goes on for ever.
    pub fn duration(&self, project_fps: f64) -> Option<i64> {
        if self.looped { self.length.map(|l| l.max(1)) } else { Some(self.pass(project_fps)) }
    }

    /// The project frame after its last; None if it goes on for ever.
    pub fn end(&self, project_fps: f64) -> Option<i64> {
        self.duration(project_fps).map(|d| self.start + d)
    }

    /// Changes the speed so that one pass takes `frames` project frames.
    pub fn fit_pass(&mut self, frames: i64, project_fps: f64) {
        if let Some(path) = &mut self.path {
            path.ticks = frames.clamp(2, MAX_TICKS as i64) as u32;
            return;
        }
        if let Some(sketch) = &mut self.sketch {
            sketch.frames = frames.clamp(1, MAX_FRAMES.into()) as u32;
            return;
        }
        let (from, to) = self.used();
        let step = (to - from) / frames.max(1) as f64;
        self.timing = match self.timing {
            Timing::RealTime { .. } => Timing::RealTime { speed: step * project_fps / self.fps.max(0.01) },
            Timing::PerFrame { .. } => Timing::PerFrame { step },
        };
    }

    /// Cuts it in two. It keeps what comes before project frame `at`; the rest is returned, and
    /// shows exactly what it showed before. None if `at` is not inside it, and for a path: its
    /// easing is that of the whole move.
    pub fn cut(&mut self, at: i64, project_fps: f64) -> Option<Overlay> {
        let before = at - self.start;
        if self.is_path() || before <= 0 || self.duration(project_fps).is_some_and(|d| before >= d) {
            return None;
        }
        if let Some(sketch) = &mut self.sketch {
            let sketch = Some(sketch.cut(before));
            let mut rest = Overlay { start: at, sketch, ..self.clone() };
            rest.keyframes.shift(-before);
            return Some(rest);
        }
        let rest = self.starting_at(at, project_fps);
        if self.looped {
            self.length = Some(before);
        } else {
            self.source_out = rest.source_in;
        }
        Some(rest)
    }

    /// Moves its start or end, showing more or less of the source while the rest stays where it is.
    /// Goes as far as there is source, and never below one frame.
    pub fn trim(&mut self, start: Option<i64>, end: Option<i64>, project_fps: f64) {
        if self.is_path() {
            // The same move in more or fewer frames.
            let last = self.start + self.pass(project_fps);
            let start = start.unwrap_or(self.start).clamp(last - MAX_TICKS as i64, last - 2);
            let end = end.unwrap_or(last);
            self.fit_pass(end - start, project_fps);
            self.keyframes.shift(self.start - start);
            self.start = start;
            return;
        }
        if self.is_sketch() {
            // What is beyond its ends stays, for when it is made longer again.
            let last = self.start + self.pass(project_fps);
            let most = i64::from(MAX_FRAMES);
            let start = start.unwrap_or(self.start).clamp(last - most, last - 1);
            let end = end.unwrap_or(last).clamp(start + 1, start + most);
            self.fit_pass(end - start, project_fps);
            self.keyframes.shift(self.start - start);
            self.sketch.iter_mut().for_each(|s| s.shift(self.start - start));
            self.start = start;
            return;
        }
        let step = self.step(project_fps);
        let (from, _) = self.used();
        if let Some(mut start) = start {
            if !self.looped {
                start = start.max(self.start - (from / step + 1e-6) as i64);
            }
            if let Some(end) = self.end(project_fps) {
                start = start.min(end - 1);
            }
            *self = self.starting_at(start, project_fps);
        }
        let (from, _) = self.used();
        if let Some(end) = end {
            let length = (end - self.start).max(1);
            if self.looped {
                self.length = Some(length);
            } else if length != self.pass(project_fps) {
                let count = self.count.max(1) as f64;
                self.source_out = (from + length as f64 * step).min(count);
            }
        }
    }

    /// The same clip with its start moved to `start` and everything after that as it was.
    fn starting_at(&self, start: i64, project_fps: f64) -> Overlay {
        let moved = start - self.start;
        let by = moved as f64 * self.step(project_fps);
        let (from, to) = self.used();
        let mut clip = Overlay { start, source_in: from, source_out: to, ..self.clone() };
        // They stay at the same frames of the film.
        clip.keyframes.shift(-moved);
        if self.looped {
            clip.loop_from = (self.loop_from + by).rem_euclid(to - from);
            clip.length = self.length.map(|l| l - moved);
        } else {
            clip.source_in = (from + by).max(0.0);
        }
        clip
    }

    pub fn file(&self, index: usize) -> String {
        format!("{}/{:06}.{}", self.dir, index + 1, self.ext)
    }

    /// Size at scale 1: as large as fits inside a picture of `aspect`.
    pub fn fitted(&self, aspect: f32) -> Pt {
        if self.is_sketch() {
            return pt(aspect, 1.0);
        }
        let own = self.width.max(1) as f32 / self.height.max(1) as f32;
        if own > aspect { pt(aspect, aspect / own) } else { pt(own, 1.0) }
    }

    /// Its corners as it is drawn, clockwise from top left. `Project::matrix_of` takes them to where they are.
    pub fn corners(&self, aspect: f32) -> [Pt; 4] {
        let half = self.fitted(aspect) * 0.5;
        // What is drawn is where it was drawn, whatever shape the picture has.
        let middle = if self.is_sketch() { half } else { HOME };
        [pt(-half.x, -half.y), pt(half.x, -half.y), half, pt(-half.x, half.y)].map(|c| middle + c)
    }

    /// Whether a point of it, as it is drawn, is on the picture.
    pub fn contains(&self, p: Pt, aspect: f32) -> bool {
        let (size, local) = (self.fitted(aspect), p - HOME);
        local.x.abs() <= size.x / 2.0 && local.y.abs() <= size.y / 2.0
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
        assert_eq!(o.duration(12.0), Some(5));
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
    fn fit_pass_reaches_the_length_asked_for() {
        for timing in [Timing::RealTime { speed: 1.0 }, Timing::PerFrame { step: 1.0 }] {
            let mut o = Overlay { timing, ..clip(29.97, 101) };
            for frames in [1, 7, 24, 101, 300] {
                o.fit_pass(frames, 12.0);
                assert_eq!(o.duration(12.0), Some(frames), "{timing:?}");
            }
        }
    }

    /// What it shows at each project frame.
    fn shown(clips: &[Overlay], fps: f64) -> Vec<Option<usize>> {
        (0..60).map(|at| clips.iter().find_map(|c| c.source_index(at, fps))).collect()
    }

    #[test]
    fn cutting_changes_nothing_that_shows() {
        let looped = Overlay { looped: true, source_in: 3.0, source_out: 10.0, ..clip(24.0, 30) };
        for whole in [
            Overlay { start: 2, ..clip(24.0, 40) },
            Overlay { start: 2, ..clip(29.97, 61) },
            Overlay { start: 2, ..clip(7.0, 13) },
            Overlay { start: 2, timing: Timing::PerFrame { step: 0.3 }, ..clip(24.0, 9) },
            Overlay { start: -5, ..clip(23.976, 77) },
            Overlay { length: Some(33), ..looped.clone() },
            looped,
        ] {
            for at in [3, 4, 9, 14] {
                let mut left = whole.clone();
                let mut middle = left.cut(at, 12.0).unwrap();
                let right = middle.cut(at + 5, 12.0).unwrap();
                assert_eq!(left.end(12.0), Some(at));
                assert_eq!((middle.start, middle.end(12.0)), (at, Some(at + 5)));
                assert_eq!(right.end(12.0), whole.end(12.0));
                assert_eq!(shown(&[left, middle, right], 12.0), shown(std::slice::from_ref(&whole), 12.0), "{at} {whole:?}");
            }
        }
    }

    #[test]
    fn a_word_is_found_in_the_part_that_has_it() {
        // Ten seconds of sound from frame 6, at 12 fps.
        let whole = Overlay { kind: Kind::Sound, start: 6, fps: SOUND_UNITS, count: 1000, ..Default::default() };
        assert_eq!(whole.end(12.0), Some(126));
        assert_eq!(whole.time_of(250.0, 12.0), Some(36.0));
        assert!((whole.source_at(36.0, 12.0).unwrap() - 250.0).abs() < 1e-9);
        assert_eq!(whole.speed(12.0), 1.0);
        let mut left = whole.clone();
        let right = left.cut(40, 12.0).unwrap();
        for at in [0.0, 100.0, 283.0, 284.0, 700.0, 999.0] {
            let parts: Vec<f64> = [&left, &right].iter().filter_map(|c| c.time_of(at, 12.0)).collect();
            assert_eq!(parts.len(), 1, "{at}");
            assert!((parts[0] - whole.time_of(at, 12.0).unwrap()).abs() < 1e-9);
            assert!((right.source_at(parts[0], 12.0).or(left.source_at(parts[0], 12.0)).unwrap() - at).abs() < 1e-6);
        }
        assert_eq!(whole.time_of(1000.0, 12.0), None);
        let slow = Overlay { timing: Timing::RealTime { speed: 0.5 }, ..whole };
        assert_eq!((slow.time_of(250.0, 12.0), slow.speed(12.0)), (Some(66.0), 0.5));
    }

    #[test]
    fn cuts_outside_do_nothing() {
        let mut o = Overlay { start: 2, ..clip(12.0, 5) };
        for at in [-1, 2, 7, 90] {
            assert_eq!(o.cut(at, 12.0), None);
        }
        assert_eq!(o, Overlay { start: 2, ..clip(12.0, 5) });
    }

    #[test]
    fn trimming_hides_and_brings_back() {
        let whole = Overlay { start: 4, ..clip(24.0, 40) };
        let mut o = whole.clone();
        o.trim(Some(9), Some(15), 12.0);
        assert_eq!((o.start, o.end(12.0)), (9, Some(15)));
        for at in 9..15 {
            assert_eq!(o.source_index(at, 12.0), whole.source_index(at, 12.0));
        }
        // Not past either end of the source, nor away altogether.
        o.trim(Some(-50), Some(500), 12.0);
        assert_eq!((o.start, o.end(12.0)), (4, whole.end(12.0)));
        o.trim(Some(500), None, 12.0);
        assert_eq!(o.duration(12.0), Some(1));
        o.trim(None, Some(-500), 12.0);
        assert_eq!(o.duration(12.0), Some(1));

        let mut still = Overlay { looped: true, ..clip(12.0, 1) };
        assert_eq!(still.end(12.0), None);
        still.trim(Some(-3), Some(8), 12.0);
        assert_eq!((still.start, still.end(12.0)), (-3, Some(8)));
        assert_eq!([0, 7, 8].map(|at| still.source_index(at, 12.0)), [Some(0), Some(0), None]);
    }

    #[test]
    fn bad_numbers_mean_the_whole_source() {
        for (source_in, source_out) in [(f64::NAN, f64::NAN), (-3.0, 900.0), (99.0, 0.0)] {
            let o = Overlay { source_in, source_out, ..clip(12.0, 5) };
            assert_eq!(o.duration(12.0), Some(5));
            assert_eq!(o.source_index(4, 12.0), Some(4));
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
        let on = |p| o.contains(o.matrix(0.0).inverse().apply(p), 16.0 / 9.0);
        assert!(on(pt(0.8, 0.8)));
        assert!(!on(pt(1.1, 0.5)));
    }
}
