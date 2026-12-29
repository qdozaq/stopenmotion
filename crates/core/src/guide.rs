//! Motion guides: a bezier path split by perpendicular ticks, one per animation frame.
//! The gap between two ticks is how far to move the object between two pictures.

use crate::pt::{Pt, pt};
use serde::{Deserialize, Serialize};

/// How progress along the path relates to time. `at(0) == 0`, `at(1) == 1`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Easing {
    #[default]
    Linear,
    QuadraticIn,
    QuadraticOut,
    QuadraticInOut,
    CubicIn,
    CubicOut,
    CubicInOut,
    /// Stays until the end, and jumps there.
    Hold,
    /// A curve like CSS `cubic-bezier(x1, y1, x2, y2)`. x is time, y is distance.
    Custom([f32; 4]),
}

impl Easing {
    pub const PRESETS: [Easing; 7] = [
        Easing::Linear,
        Easing::QuadraticIn,
        Easing::QuadraticOut,
        Easing::QuadraticInOut,
        Easing::CubicIn,
        Easing::CubicOut,
        Easing::CubicInOut,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Easing::Linear => "Linear",
            Easing::QuadraticIn => "Quadratic ease-in",
            Easing::QuadraticOut => "Quadratic ease-out",
            Easing::QuadraticInOut => "Quadratic ease-in-out",
            Easing::CubicIn => "Cubic ease-in",
            Easing::CubicOut => "Cubic ease-out",
            Easing::CubicInOut => "Cubic ease-in-out",
            Easing::Hold => "Hold",
            Easing::Custom(_) => "Custom Bézier",
        }
    }

    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let in_out = |n: i32| {
            if t < 0.5 { 0.5 * (2.0 * t).powi(n) } else { 1.0 - 0.5 * (2.0 - 2.0 * t).powi(n) }
        };
        match self {
            Easing::Linear => t,
            Easing::QuadraticIn => t.powi(2),
            Easing::QuadraticOut => 1.0 - (1.0 - t).powi(2),
            Easing::QuadraticInOut => in_out(2),
            Easing::CubicIn => t.powi(3),
            Easing::CubicOut => 1.0 - (1.0 - t).powi(3),
            Easing::CubicInOut => in_out(3),
            Easing::Hold => if t < 1.0 { 0.0 } else { 1.0 },
            Easing::Custom([x1, y1, x2, y2]) => custom(x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2, t),
        }
    }

    /// The custom curve nearest to this one, as a starting point for editing.
    pub fn as_custom(self) -> [f32; 4] {
        match self {
            Easing::Linear | Easing::Hold => [0.33, 0.33, 0.67, 0.67],
            Easing::QuadraticIn => [0.33, 0.0, 0.67, 0.33],
            Easing::QuadraticOut => [0.33, 0.67, 0.67, 1.0],
            Easing::QuadraticInOut => [0.45, 0.0, 0.55, 1.0],
            Easing::CubicIn => [0.32, 0.0, 0.67, 0.0],
            Easing::CubicOut => [0.33, 1.0, 0.68, 1.0],
            Easing::CubicInOut => [0.65, 0.0, 0.35, 1.0],
            Easing::Custom(c) => c,
        }
    }

    /// The two that together are the same as this one, with the first ending at `t`.
    pub fn split(self, t: f32) -> (Easing, Easing) {
        if matches!(self, Easing::Linear | Easing::Hold) {
            return (self, self);
        }
        let [x1, y1, x2, y2] = self.as_custom();
        let curve = [pt(0.0, 0.0), pt(x1.clamp(0.0, 1.0), y1), pt(x2.clamp(0.0, 1.0), y2), pt(1.0, 1.0)];
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if point(&curve, mid).x < t { lo = mid } else { hi = mid }
        }
        let [p0, p1, p2, p3] = curve;
        let (q0, q1, q2) = (p0.lerp(p1, lo), p1.lerp(p2, lo), p2.lerp(p3, lo));
        let (r0, r1) = (q0.lerp(q1, lo), q1.lerp(q2, lo));
        let mid = r0.lerp(r1, lo);
        let part = |from: Pt, a: Pt, b: Pt, to: Pt| {
            let size = to - from;
            // Without a way to go there is nothing to ease.
            if size.x < 1e-4 || size.y.abs() < 1e-4 {
                return Easing::Linear;
            }
            let of = |p: Pt| [(p.x - from.x) / size.x, (p.y - from.y) / size.y];
            let ([x1, y1], [x2, y2]) = (of(a), of(b));
            Easing::Custom([x1, y1, x2, y2])
        };
        (part(p0, q0, r0, mid), part(mid, r1, q2, p3))
    }

    pub fn sanitize(&mut self) {
        if let Easing::Custom(c) = self {
            for v in c {
                *v = if v.is_finite() { v.clamp(-10.0, 10.0) } else { 0.5 };
            }
        }
    }
}

fn custom(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let axis = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    // x(t) only rises while x1 and x2 are within 0..=1, so bisection always lands.
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if axis(x1, x2, mid) < x { lo = mid } else { hi = mid }
    }
    if x <= 0.0 {
        0.0
    } else if x >= 1.0 {
        1.0
    } else {
        axis(y1, y2, (lo + hi) / 2.0)
    }
}

/// A point the path goes through, with its two handles relative to it.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Anchor {
    /// [x, y] in units of the frame's height, from its top left: in 16:9, x goes from 0 to 1.778.
    pub p: Pt,
    pub h_in: Pt,
    pub h_out: Pt,
}

impl Anchor {
    pub fn corner(p: Pt) -> Anchor {
        Anchor { p, ..Default::default() }
    }
    pub fn smooth(p: Pt, h_out: Pt) -> Anchor {
        Anchor { p, h_in: -h_out, h_out }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct MotionPath {
    /// Red, green, blue: 0 to 255.
    pub color: [u8; 3],
    pub anchors: Vec<Anchor>,
    /// Number of ticks, both ends included: one for each frame that the layer lasts.
    pub ticks: u32,
    pub easing: Easing,
    /// Length of a tick in canvas units.
    pub tick_length: f32,
}

impl Default for MotionPath {
    fn default() -> Self {
        MotionPath {
            color: [255, 196, 61],
            anchors: Vec::new(),
            ticks: 12,
            easing: Easing::Linear,
            tick_length: 0.05,
        }
    }
}

pub const MAX_TICKS: u32 = 2000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tick {
    pub p: Pt,
    /// Unit vector across the path.
    pub normal: Pt,
}

impl MotionPath {
    pub fn path(&self) -> Path {
        Path::new(&self.anchors)
    }

    pub fn tick_marks(&self) -> Vec<Tick> {
        let path = self.path();
        if path.samples.len() < 2 {
            return Vec::new();
        }
        let n = self.ticks.clamp(2, MAX_TICKS);
        (0..n)
            .map(|i| {
                let (p, tangent) = path.at(self.easing.at(i as f32 / (n - 1) as f32));
                Tick { p, normal: tangent.perp() }
            })
            .collect()
    }

    /// Splits the segment at `t` without changing its shape, adding an anchor there.
    pub fn insert_anchor(&mut self, segment: usize, t: f32) {
        let (Some(&a), Some(&b)) = (self.anchors.get(segment), self.anchors.get(segment + 1)) else { return };
        let (p1, p2) = (a.p + a.h_out, b.p + b.h_in);
        let (q0, q1, q2) = (a.p.lerp(p1, t), p1.lerp(p2, t), p2.lerp(b.p, t));
        let (r0, r1) = (q0.lerp(q1, t), q1.lerp(q2, t));
        let mid = r0.lerp(r1, t);
        self.anchors[segment].h_out = q0 - a.p;
        self.anchors[segment + 1].h_in = q2 - b.p;
        self.anchors.insert(segment + 1, Anchor { p: mid, h_in: r0 - mid, h_out: r1 - mid });
    }
}

/// A path measured by arc length, so equal steps are equal distances however it bends.
pub struct Path {
    segments: Vec<[Pt; 4]>,
    samples: Vec<Sample>,
}

#[derive(Clone, Copy)]
struct Sample {
    p: Pt,
    segment: usize,
    t: f32,
    /// Distance from the start of the path.
    at: f32,
}

const STEPS: usize = 96;

impl Path {
    pub fn new(anchors: &[Anchor]) -> Path {
        let segments: Vec<[Pt; 4]> =
            anchors.windows(2).map(|w| [w[0].p, w[0].p + w[0].h_out, w[1].p + w[1].h_in, w[1].p]).collect();
        let mut samples: Vec<Sample> = Vec::with_capacity(segments.len() * (STEPS + 1));
        for (segment, curve) in segments.iter().enumerate() {
            for i in 0..=STEPS {
                let t = i as f32 / STEPS as f32;
                let p = point(curve, t);
                let at = samples.last().map_or(0.0, |s| s.at + (p - s.p).len());
                samples.push(Sample { p, segment, t, at });
            }
        }
        Path { segments, samples }
    }

    pub fn length(&self) -> f32 {
        self.samples.last().map_or(0.0, |s| s.at)
    }

    pub fn points(&self) -> impl Iterator<Item = Pt> + '_ {
        self.samples.iter().map(|s| s.p)
    }

    /// Position and unit tangent at a fraction of the length. Needs at least one segment.
    pub fn at(&self, fraction: f32) -> (Pt, Pt) {
        let want = fraction.clamp(0.0, 1.0) * self.length();
        let i = self.samples.partition_point(|s| s.at < want).clamp(1, self.samples.len() - 1);
        let (a, b) = (self.samples[i - 1], self.samples[i]);
        let span = b.at - a.at;
        // Samples either side of a joint share a position but not a segment.
        let k = if span > 0.0 { (want - a.at) / span } else { 1.0 };
        let (segment, t) = if a.segment == b.segment { (a.segment, a.t + (b.t - a.t) * k) } else { (b.segment, b.t) };
        let curve = &self.segments[segment];
        let p = point(curve, t);
        let tangent = derivative(curve, t).unit().or_else(|| self.chord(i)).unwrap_or(pt(1.0, 0.0));
        (p, tangent)
    }

    /// The place at `t` of the first segment, by its own measure.
    pub fn point(&self, t: f32) -> Pt {
        self.segments.first().map_or(Pt::default(), |curve| point(curve, t))
    }

    /// How far along the only segment, by its own measure, a fraction of the length is.
    pub fn t_at(&self, fraction: f32) -> f32 {
        let want = fraction.clamp(0.0, 1.0) * self.length();
        let i = self.samples.partition_point(|s| s.at < want).clamp(1, self.samples.len() - 1);
        let (a, b) = (self.samples[i - 1], self.samples[i]);
        let span = b.at - a.at;
        a.t + (b.t - a.t) * if span > 0.0 { (want - a.at) / span } else { 1.0 }
    }

    /// Direction from the samples around `i`, for where a handle of length zero leaves no derivative.
    fn chord(&self, i: usize) -> Option<Pt> {
        (1..STEPS).find_map(|r| {
            let (a, b) = (i.saturating_sub(r), (i + r).min(self.samples.len() - 1));
            (self.samples[b].p - self.samples[a].p).unit()
        })
    }

    /// Nearest place on the path: segment, t, and distance to it.
    pub fn nearest(&self, p: Pt) -> Option<(usize, f32, f32)> {
        self.samples
            .windows(2)
            .filter(|w| w[0].segment == w[1].segment)
            .map(|w| {
                let d = w[1].p - w[0].p;
                let along = p - w[0].p;
                let k = ((along.x * d.x + along.y * d.y) / (d.x * d.x + d.y * d.y).max(1e-12)).clamp(0.0, 1.0);
                (w[0].segment, w[0].t + (w[1].t - w[0].t) * k, (p - w[0].p.lerp(w[1].p, k)).len())
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
    }
}

fn point(c: &[Pt; 4], t: f32) -> Pt {
    let u = 1.0 - t;
    c[0] * (u * u * u) + c[1] * (3.0 * u * u * t) + c[2] * (3.0 * u * t * t) + c[3] * (t * t * t)
}

fn derivative(c: &[Pt; 4], t: f32) -> Pt {
    let u = 1.0 - t;
    (c[1] - c[0]) * (3.0 * u * u) + (c[2] - c[1]) * (6.0 * u * t) + (c[3] - c[2]) * (3.0 * t * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(easing: Easing, ticks: u32) -> MotionPath {
        MotionPath {
            anchors: vec![Anchor::corner(pt(0.0, 0.5)), Anchor::corner(pt(1.0, 0.5))],
            easing,
            ticks,
            ..Default::default()
        }
    }
    fn curve() -> MotionPath {
        MotionPath {
            anchors: vec![
                Anchor { p: pt(0.1, 0.9), h_out: pt(0.0, -0.9), ..Default::default() },
                Anchor { p: pt(1.5, 0.8), h_in: pt(-0.2, -0.6), h_out: pt(0.1, 0.3) },
                Anchor { p: pt(1.7, 0.2), ..Default::default() },
            ],
            ..Default::default()
        }
    }
    fn gaps(g: &MotionPath) -> Vec<f32> {
        g.tick_marks().windows(2).map(|w| (w[1].p - w[0].p).len()).collect()
    }

    #[test]
    fn linear_ticks_are_equally_spaced() {
        for g in gaps(&line(Easing::Linear, 5)) {
            assert!((g - 0.25).abs() < 1e-4, "{g}");
        }
    }

    #[test]
    fn linear_spacing_is_by_distance_even_on_a_bent_path() {
        let g = MotionPath { ticks: 200, ..curve() };
        let gaps = gaps(&g);
        let mean = gaps.iter().sum::<f32>() / gaps.len() as f32;
        assert!(gaps.iter().all(|x| (x - mean).abs() < mean * 0.03), "{gaps:?}");
    }

    #[test]
    fn eased_ticks_spread_out_or_bunch_up() {
        for (easing, rising) in [
            (Easing::QuadraticIn, true),
            (Easing::CubicIn, true),
            (Easing::QuadraticOut, false),
            (Easing::CubicOut, false),
        ] {
            let g = gaps(&line(easing, 8));
            assert!(g.windows(2).all(|w| (w[1] > w[0]) == rising), "{easing:?} {g:?}");
        }
        let g = gaps(&line(Easing::CubicInOut, 9));
        assert!(g[0] < g[3] && g[7] < g[4]);
    }

    #[test]
    fn every_easing_starts_at_0_and_ends_at_1() {
        for e in Easing::PRESETS.into_iter().chain([Easing::Custom([0.9, -0.5, 0.1, 1.5])]) {
            assert_eq!(e.at(0.0), 0.0, "{e:?}");
            assert_eq!(e.at(1.0), 1.0, "{e:?}");
        }
    }

    #[test]
    fn custom_curve_matches_known_values() {
        // CSS "ease" at one half.
        assert!((Easing::Custom([0.25, 0.1, 0.25, 1.0]).at(0.5) - 0.8024).abs() < 1e-3);
        for e in Easing::PRESETS {
            for i in 0..=10 {
                let t = i as f32 / 10.0;
                assert!((Easing::Custom(e.as_custom()).at(t) - e.at(t)).abs() < 0.05, "{e:?} {t}");
            }
        }
    }

    #[test]
    fn ticks_stand_across_the_path_and_touch_both_ends() {
        let g = MotionPath { ticks: 20, ..curve() };
        let marks = g.tick_marks();
        assert!((marks[0].p - g.anchors[0].p).len() < 1e-4);
        assert!((marks[19].p - g.anchors[2].p).len() < 1e-4);
        for m in &marks {
            assert!((m.normal.len() - 1.0).abs() < 1e-4 && m.p.x.is_finite());
        }
        let flat = line(Easing::Linear, 3).tick_marks();
        assert!(flat.iter().all(|m| m.normal.x.abs() < 1e-3));
    }

    #[test]
    fn degenerate_paths_are_safe() {
        assert!(MotionPath::default().tick_marks().is_empty());
        let dot = MotionPath { anchors: vec![Anchor::corner(pt(0.2, 0.2)); 3], ..Default::default() };
        assert!(dot.tick_marks().iter().all(|m| m.normal.x.is_finite() && m.p.x.is_finite()));
        assert_eq!(line(Easing::Linear, 0).tick_marks().len(), 2);
    }

    #[test]
    fn inserting_an_anchor_keeps_the_shape() {
        let before = curve();
        let mut after = before.clone();
        after.insert_anchor(0, 0.4);
        assert_eq!(after.anchors.len(), 4);
        for i in 0..=20 {
            let f = i as f32 / 20.0;
            let (a, b) = (before.path().at(f).0, after.path().at(f).0);
            assert!((a - b).len() < 2e-3, "{f}: {a:?} {b:?}");
        }
    }

    #[test]
    fn nearest_finds_the_segment() {
        let (segment, t, d) = curve().path().nearest(pt(1.7, 0.25)).unwrap();
        assert_eq!(segment, 1);
        assert!(t > 0.8 && d < 0.05);
    }
}
