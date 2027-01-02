//! Sketches on a layer, frame by frame: to mark up the picture, and to plan moves and their timing before
//! anything is filmed. They are lines rather than pixels, so each can be undone, erased in part and scaled.

use crate::project::FAR;
use crate::pt::{Pt, pt};
use crate::{Overlay, Project};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A line drawn by hand or with one of the shapes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Stroke {
    /// Red, green, blue: 0 to 255.
    pub color: [u8; 3],
    /// Thickness, in units of the frame's height: 0.005 is a pen, 0.02 a marker.
    pub width: f32,
    /// [x, y] in units of the frame's height, from its top left: in 16:9, x goes from 0 to 1.778. Joined by
    /// straight lines, so a curve needs many. A single one is a dot.
    pub points: Vec<Pt>,
    /// With an arrowhead at its last point.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub arrow: bool,
}

/// What the brush comes with.
pub const COLOR: [u8; 3] = [255, 82, 72];
pub const WIDTH: f32 = 0.006;
pub const WIDTHS: std::ops::RangeInclusive<f32> = 0.001..=0.2;
/// Of strokes: a layer that is drawn much larger or smaller needs others to look as wide as the brush.
pub const STORED: std::ops::RangeInclusive<f32> = 0.00001..=10.0;

impl Default for Stroke {
    fn default() -> Self {
        Stroke { color: COLOR, width: WIDTH, points: Vec::new(), arrow: false }
    }
}

/// One sketch. Without strokes it is blank, which ends the one before it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Sketch {
    /// Its frame, counted from the start of the layer.
    pub at: i64,
    /// From the back to the front.
    pub strokes: Arc<Vec<Stroke>>,
}

impl PartialEq for Sketch {
    fn eq(&self, other: &Sketch) -> bool {
        // Nearly always they are the very same ones, and there may be very many.
        self.at == other.at && (Arc::ptr_eq(&self.strokes, &other.strokes) || self.strokes == other.strokes)
    }
}

/// What is on a sketch layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct SketchLayer {
    /// How many frames the layer lasts.
    pub frames: u32,
    /// Whether each sketch stays until the next one. Otherwise it is only on its own frame.
    pub hold: bool,
    /// Onion skins while one draws: how many sketches before, and how many after.
    pub onion: [u8; 2],
    /// In order, at most one for each frame.
    #[serde(alias = "drawings")]
    pub sketches: Vec<Sketch>,
}

pub const MAX_ONION: u8 = 10;
pub const MAX_FRAMES: u32 = 100_000;

impl Default for SketchLayer {
    fn default() -> Self {
        SketchLayer { frames: 1, hold: true, onion: [1, 1], sketches: Vec::new() }
    }
}

impl SketchLayer {
    /// The sketch that begins at a frame. Here and below frames count from the start of the layer.
    pub fn own(&self, at: i64) -> Option<usize> {
        self.sketches.binary_search_by_key(&at, |d| d.at).ok()
    }

    /// The one that is seen at a frame: its own, or the one that is held until there.
    pub fn shown(&self, at: i64) -> Option<usize> {
        if !self.hold {
            return self.own(at);
        }
        self.sketches.partition_point(|d| d.at <= at).checked_sub(1)
    }

    /// The frame after the last one that a sketch is seen on.
    pub fn end_of(&self, index: usize) -> i64 {
        let at = self.sketches[index].at;
        let next = self.sketches.get(index + 1).map_or(i64::from(self.frames), |d| d.at);
        if self.hold { next.min(i64::from(self.frames)).max(at + 1) } else { at + 1 }
    }

    /// For how many frames of the layer the sketch is shown that is seen at this one.
    pub fn length_at(&self, at: i64) -> i64 {
        self.shown(at).map_or(0, |i| self.end_of(i) - self.sketches[i].at.max(0))
    }

    /// The sketches before a frame and after it that are to shine through, the farthest first, with how far
    /// each is: negative before. Blank ones show nothing, so they do not count.
    pub fn skins(&self, at: i64) -> Vec<(usize, i32)> {
        let filled = |i: &usize| !self.sketches[*i].strokes.is_empty();
        let split = self.sketches.partition_point(|d| d.at < at);
        let before = (0..split).rev().filter(filled).take(self.onion[0].into()).zip(1..).map(|(i, n)| (i, -n));
        let after = (split..self.sketches.len()).filter(|i| self.sketches[*i].at > at).filter(filled).take(self.onion[1].into()).zip(1..);
        let mut skins: Vec<(usize, i32)> = before.chain(after).collect();
        skins.sort_by_key(|(_, n)| (-n.abs(), *n));
        skins
    }

    /// Changes the strokes of the sketch at a frame, making one if there is none.
    pub fn change(&mut self, at: i64, change: impl FnOnce(&mut Vec<Stroke>)) {
        let i = match self.sketches.binary_search_by_key(&at, |d| d.at) {
            Ok(i) => i,
            Err(i) => {
                self.sketches.insert(i, Sketch { at, ..Default::default() });
                i
            }
        };
        change(Arc::make_mut(&mut self.sketches[i].strokes));
    }

    /// Puts a sketch at another frame, where it takes the place of what is there. False if there is none.
    pub fn place(&mut self, from: i64, to: i64, copy: bool) -> bool {
        let Some(i) = self.own(from) else { return false };
        if from == to {
            return true;
        }
        let strokes = self.sketches[i].strokes.clone();
        if !copy {
            self.sketches.remove(i);
        }
        self.change(to, |_| {});
        if let Some(i) = self.own(to) {
            self.sketches[i].strokes = strokes;
        }
        true
    }

    /// Those that are seen on some frame of the layer. What was trimmed off is not.
    pub fn visible(&self) -> std::ops::Range<usize> {
        let to = self.sketches.partition_point(|d| d.at < i64::from(self.frames));
        let from = self.sketches.partition_point(|d| d.at < 0);
        // The one that is held into the layer, unless another begins with it.
        let held = self.hold && self.own(0).is_none();
        from.saturating_sub(held.into()).min(to)..to
    }

    /// Puts the sketches on ones, twos, threes..., from where the first one is. The layer ends with the last.
    /// What was trimmed off stays so.
    pub fn expose(&mut self, every: u32) {
        let (every, visible, before) = (i64::from(every.max(1)), self.visible(), i64::from(self.frames));
        let Some(first) = self.sketches[visible.clone()].first().map(|d| d.at.max(0)) else { return };
        let end = (first + visible.len() as i64 * every).clamp(1, MAX_FRAMES.into());
        for (i, sketch) in self.sketches[visible.clone()].iter_mut().enumerate() {
            sketch.at = first + i as i64 * every;
        }
        // As far past the end as they were, and past all others.
        let past = (first + visible.len() as i64 * every).max(end) - before;
        self.sketches[visible.end..].iter_mut().for_each(|d| d.at += past);
        self.frames = end as u32;
    }

    /// Holds the sketch that is seen at a frame for so many frames in all. Those after it keep their lengths and
    /// move along.
    pub fn hold_for(&mut self, at: i64, frames: u32) -> bool {
        let Some(i) = self.shown(at).filter(|_| self.hold) else { return false };
        let from = self.sketches[i].at.max(0);
        let by = i64::from(frames.max(1)) - (self.end_of(i) - from);
        self.sketches[i + 1..].iter_mut().for_each(|d| d.at += by);
        self.frames = (i64::from(self.frames) + by).clamp(1, MAX_FRAMES.into()) as u32;
        true
    }

    /// Takes a sketch away. The one before it is held for longer, and after the last one the layer is over.
    pub fn remove(&mut self, at: i64) {
        let Some(i) = self.own(at) else { return };
        if self.hold && i > 0 && i + 1 == self.visible().end {
            self.frames = at.max(1) as u32;
        }
        self.sketches.remove(i);
    }

    /// Forgets what was trimmed off before the start, or after the end: a layer that grows would show it again.
    fn forget_before(&mut self) {
        if let Some(i) = self.shown(0).filter(|_| self.hold) {
            self.sketches.drain(..i);
            self.sketches[0].at = self.sketches[0].at.max(0);
        }
        self.sketches.retain(|d| d.at >= 0);
    }
    fn forget_after(&mut self) {
        self.sketches.retain(|d| d.at < i64::from(self.frames));
    }

    pub(crate) fn shift(&mut self, by: i64) {
        self.sketches.iter_mut().for_each(|d| d.at += by);
    }

    /// Keeps what is before a frame, and returns the rest, which looks as it did.
    pub(crate) fn cut(&mut self, at: i64) -> SketchLayer {
        let mut rest = self.clone();
        rest.frames = (i64::from(self.frames) - at).max(1) as u32;
        // The one that is held across the cut is on both sides of it.
        let first = if self.hold { self.shown(at).unwrap_or(0) } else { self.sketches.partition_point(|d| d.at < at) };
        rest.sketches.drain(..first);
        rest.sketches.first_mut().into_iter().for_each(|d| d.at = d.at.max(at));
        rest.shift(-at);
        self.frames = at.max(1) as u32;
        self.sketches.retain(|d| d.at < at);
        rest
    }

    pub(crate) fn sanitize(&mut self) {
        self.frames = self.frames.clamp(1, MAX_FRAMES);
        self.onion = self.onion.map(|n| n.min(MAX_ONION));
        self.sketches.retain(|d| (-FAR..=FAR).contains(&d.at));
        self.sketches.sort_by_key(|d| d.at);
        self.sketches.dedup_by_key(|d| d.at);
        for sketch in &mut self.sketches {
            // Most are fine, and those should stay shared with the history.
            if !sketch.strokes.iter().all(Stroke::is_sane) {
                tidy(Arc::make_mut(&mut sketch.strokes));
            }
        }
    }
}

/// Makes strokes from a file or a script safe to use.
pub fn tidy(strokes: &mut Vec<Stroke>) {
    for stroke in strokes.iter_mut() {
        stroke.width = if stroke.width.is_finite() { stroke.width.clamp(*STORED.start(), *STORED.end()) } else { WIDTH };
        stroke.points.retain(near);
    }
    strokes.retain(|s| !s.points.is_empty());
}

fn near(p: &Pt) -> bool {
    p.x.abs() < 100.0 && p.y.abs() < 100.0
}

/// The distance from a point to the line between two others.
fn distance(p: Pt, a: Pt, b: Pt) -> f32 {
    let (ab, ap) = (b - a, p - a);
    let long = ab.x * ab.x + ab.y * ab.y;
    let t = if long > 0.0 { ((ap.x * ab.x + ap.y * ab.y) / long).clamp(0.0, 1.0) } else { 0.0 };
    (ap - ab * t).len()
}

/// The pieces of a line. A single point is one that goes nowhere.
fn pieces(points: &[Pt]) -> impl Iterator<Item = (Pt, Pt)> + '_ {
    let dot = (points.len() == 1).then(|| (points[0], points[0]));
    points.windows(2).map(|w| (w[0], w[1])).chain(dot)
}

fn off(p: Pt, line: &[Pt]) -> f32 {
    pieces(line).map(|(a, b)| distance(p, a, b)).fold(f32::INFINITY, f32::min)
}

impl Stroke {
    fn is_sane(&self) -> bool {
        STORED.contains(&self.width) && !self.points.is_empty() && self.points.iter().all(near)
    }

    /// The two lines of the arrowhead, if it has one and there is a direction for it.
    fn head(&self) -> Option<[Pt; 3]> {
        let tip = *self.points.last().filter(|_| self.arrow)?;
        let size = (self.width * 4.5).max(0.02);
        // Where it comes from, not how the very end of it trembles.
        let from = self.points.iter().rev().find(|p| (**p - tip).len() > size * 0.8).or(self.points.first())?;
        let back = (*from - tip).unit()? * size;
        Some([tip + back.rotated(0.5), tip, tip + back.rotated(-0.5)])
    }

    /// The line itself and the head, each as one that goes on without a gap.
    pub fn outline(&self) -> Vec<Vec<Pt>> {
        std::iter::once(self.points.clone()).chain(self.head().map(Vec::from)).collect()
    }

    /// All there is to paint.
    fn lines(&self) -> impl Iterator<Item = (Pt, Pt)> + '_ {
        let [a, tip, b] = self.head().unwrap_or([Pt::default(); 3]);
        pieces(&self.points).chain([(a, tip), (tip, b)].into_iter().filter(|_| self.head().is_some()))
    }

    /// Whether it is this near to a point.
    pub fn is_near(&self, p: Pt, distance: f32) -> bool {
        self.lines().any(|(a, b)| self::distance(p, a, b) <= distance + self.width / 2.0)
    }

    /// What is left of it after an eraser of this radius went along a line. None if it was not touched.
    fn erased(&self, along: &[Pt], radius: f32) -> Option<Vec<Stroke>> {
        // It takes away what can be seen, which is as wide as the stroke.
        let reach = radius + self.width / 2.0;
        let step = (radius * 0.25).clamp(0.0005, 0.01);
        let (mut left, mut now) = (Vec::new(), Vec::new());
        let mut touched = false;
        for (i, (a, b)) in pieces(&self.points).enumerate() {
            if i == 0 {
                if off(a, along) > reach { now.push(a) } else { touched = true }
            }
            let long = (b - a).len();
            // Far from all of it there is nothing to look at closely.
            let close = pieces(along).any(|(c, d)| distance((a + b) * 0.5, c, d) <= reach + long / 2.0);
            let parts = if close { (long / step).ceil().clamp(1.0, 20_000.0) as usize } else { 1 };
            for part in 1..=parts {
                let p = a.lerp(b, part as f32 / parts as f32);
                if close && off(p, along) <= reach {
                    touched = true;
                    if !now.is_empty() {
                        left.push(std::mem::take(&mut now));
                    }
                } else {
                    now.push(p);
                }
            }
        }
        if !touched {
            return None;
        }
        // Only the piece with the old end still points somewhere.
        let whole = !now.is_empty();
        if whole {
            left.push(now);
        }
        let last = left.len();
        let piece = |(i, points): (usize, Vec<Pt>)| Stroke { points: simplified(&points, TOLERANCE), arrow: self.arrow && whole && i + 1 == last, ..self.clone() };
        Some(left.into_iter().enumerate().map(piece).collect())
    }
}

/// Takes an eraser along a line. Whether anything was under it.
pub fn erase(strokes: &mut Vec<Stroke>, along: &[Pt], radius: f32) -> bool {
    if !strokes.iter().any(|s| s.erased(along, radius).is_some()) {
        return false;
    }
    *strokes = strokes.drain(..).flat_map(|s| s.erased(along, radius).unwrap_or_else(|| vec![s])).collect();
    true
}

/// How far a simplified line may be from the one that was drawn: a third of a pixel in 1080p.
const TOLERANCE: f32 = 0.0003;

/// The same line with as few points as it takes.
fn simplified(points: &[Pt], tolerance: f32) -> Vec<Pt> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    (keep[0], keep[points.len() - 1]) = (true, true);
    let mut open = vec![(0, points.len() - 1)];
    while let Some((a, b)) = open.pop() {
        let far = (a + 1..b).map(|i| (distance(points[i], points[a], points[b]), i)).max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((_, i)) = far.filter(|(d, _)| *d > tolerance) {
            keep[i] = true;
            open.extend([(a, i), (i, b)]);
        }
    }
    points.iter().zip(keep).filter(|(_, keep)| *keep).map(|(p, _)| *p).collect()
}

/// A line as the hand meant it: round between the places where the pointer was seen, and without the
/// trembling of whole pixels. `pixel` is how large one of those is.
pub fn smooth(points: &[Pt], pixel: f32) -> Vec<Pt> {
    let mut line: Vec<Pt> = Vec::with_capacity(points.len());
    for p in points {
        if line.last().is_none_or(|last| (*p - *last).len() > pixel * 1.5) {
            line.push(*p);
        }
    }
    // It ends where the pointer was let go.
    if line.len() > 1
        && let (Some(end), Some(last)) = (points.last(), line.last_mut())
    {
        *last = *end;
    }
    if line.len() < 3 {
        return line;
    }
    for _ in 0..2 {
        let before = line.clone();
        for i in 1..line.len() - 1 {
            line[i] = before[i - 1] * 0.25 + before[i] * 0.5 + before[i + 1] * 0.25;
        }
    }
    // A curve through all of them (Catmull-Rom), in steps of a few pixels.
    let at = |i: isize| line[i.clamp(0, line.len() as isize - 1) as usize];
    let mut curve = vec![line[0]];
    for i in 0..line.len() as isize - 1 {
        let (a, b, c, d) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let steps = ((c - b).len() / (pixel * 3.0)).ceil().clamp(1.0, 64.0) as i32;
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let (t2, t3) = (t * t, t * t * t);
            curve.push((b * 2.0 + (c - a) * t + (a * 2.0 - b * 5.0 + c * 4.0 - d) * t2 + (b * 3.0 - a - c * 3.0 + d) * t3) * 0.5);
        }
    }
    simplified(&curve, TOLERANCE)
}

/// Finer than any screen, and short in a file.
pub fn rounded(p: Pt) -> Pt {
    let round = |v: f32| (v * 10_000.0).round() / 10_000.0;
    pt(round(p.x), round(p.y))
}

pub fn rectangle(a: Pt, b: Pt) -> Vec<Pt> {
    vec![a, pt(b.x, a.y), b, pt(a.x, b.y), a]
}

/// Inside the rectangle with these corners.
pub fn ellipse(a: Pt, b: Pt) -> Vec<Pt> {
    let (middle, half) = ((a + b) * 0.5, (b - a) * 0.5);
    let round = (0..=64).map(|i| (i % 64) as f32 / 64.0 * std::f32::consts::TAU);
    round.map(|turn| middle + pt(half.x * turn.cos(), half.y * turn.sin())).collect()
}

/// A sketch in pixels, with nothing around it.
pub struct Sheet {
    pub width: usize,
    pub height: usize,
    /// Where its corners belong.
    pub from: Pt,
    pub to: Pt,
    /// Premultiplied.
    pub rgba: Vec<u8>,
}

/// About how many pixels have to be looked at to paint these.
pub fn effort(strokes: &[Stroke], scale: f32) -> f32 {
    let of = |s: &Stroke| {
        let thick = s.width * scale + 30.0;
        let (mut low, mut high) = (pt(f32::MAX, f32::MAX), pt(f32::MIN, f32::MIN));
        let mut all = 0.0;
        for (a, b) in s.lines() {
            all += ((b - a).len() * scale + thick) * thick;
            (low, high) = (pt(low.x.min(a.x).min(b.x), low.y.min(a.y).min(b.y)), pt(high.x.max(a.x).max(b.x), high.y.max(a.y).max(b.y)));
        }
        all + ((high.x - low.x) * scale + thick) * ((high.y - low.y) * scale + thick)
    };
    strokes.iter().map(of).sum()
}

/// Paints strokes with so many pixels for each unit, all in one color if there is a `tint`. None if there is
/// nothing to see. What is over each other within a stroke is not darker there, so the whole can be faint.
pub fn paint(strokes: &[Stroke], scale: f32, tint: Option<[u8; 3]>) -> Option<Sheet> {
    const MOST: f32 = 4096.0;
    let (mut low, mut high) = (pt(f32::MAX, f32::MAX), pt(f32::MIN, f32::MIN));
    for stroke in strokes {
        let room = stroke.width / 2.0;
        for (a, b) in stroke.lines() {
            low = pt(low.x.min(a.x.min(b.x) - room), low.y.min(a.y.min(b.y) - room));
            high = pt(high.x.max(a.x.max(b.x) + room), high.y.max(a.y.max(b.y) + room));
        }
    }
    if low.x > high.x {
        return None;
    }
    let scale = scale.min(MOST / (high.x - low.x).max(high.y - low.y).max(1e-3));
    // With a pixel around it, or its edges would be cut off when it is turned.
    let size = |v: f32| (v * scale).ceil() as usize + 4;
    let (width, height) = (size(high.x - low.x), size(high.y - low.y));
    let from = low - pt(2.0 / scale, 2.0 / scale);
    let mut rgba = vec![0u8; width * height * 4];
    let mut cover = vec![0.0f32; width * height];
    for stroke in strokes {
        // Thinner than a pixel it would be gaps rather than a line.
        let radius = (stroke.width / 2.0 * scale).max(0.6);
        let edge = radius + 1.0;
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        for (a, b) in stroke.lines() {
            let (a, b) = ((a - from) * scale, (b - from) * scale);
            // In short pieces, as what has to be looked at is the box around each.
            let parts = ((b - a).len() / (radius * 4.0).max(24.0)).ceil().max(1.0);
            for part in 0..parts as usize {
                let (a, b) = (a.lerp(b, part as f32 / parts), a.lerp(b, (part + 1) as f32 / parts));
                let range = |a: f32, b: f32, most: usize| ((a.min(b) - edge).max(0.0) as usize)..((a.max(b) + edge).ceil().max(0.0) as usize + 1).min(most);
                let (xs, ys) = (range(a.x, b.x, width), range(a.y, b.y, height));
                (left, right) = (left.min(xs.start), right.max(xs.end));
                (top, bottom) = (top.min(ys.start), bottom.max(ys.end));
                for y in ys {
                    for x in xs.clone() {
                        let here = (radius + 0.5 - distance(pt(x as f32 + 0.5, y as f32 + 0.5), a, b)).clamp(0.0, 1.0);
                        let old = &mut cover[y * width + x];
                        *old = old.max(here);
                    }
                }
            }
        }
        let color = tint.unwrap_or(stroke.color).map(f32::from);
        for y in top..bottom {
            for x in left..right {
                let i = y * width + x;
                let part = std::mem::take(&mut cover[i]);
                if part > 0.0 {
                    let pixel = &mut rgba[i * 4..i * 4 + 4];
                    for (old, new) in pixel.iter_mut().zip([color[0], color[1], color[2], 255.0]) {
                        *old = (f32::from(*old) * (1.0 - part) + new * part).round() as u8;
                    }
                }
            }
        }
    }
    let to = from + pt(width as f32 / scale, height as f32 / scale);
    Some(Sheet { width, height, from, to, rgba })
}

impl Overlay {
    pub fn is_sketch(&self) -> bool {
        self.kind == crate::Kind::Sketch
    }

    /// The strokes that are seen at a frame of the film.
    pub fn strokes_at(&self, time: i64) -> Option<&Arc<Vec<Stroke>>> {
        let sketch = self.sketch.as_ref()?;
        let at = time - self.start;
        let i = sketch.shown(at).filter(|_| (0..i64::from(sketch.frames)).contains(&at))?;
        Some(&sketch.sketches[i].strokes)
    }

    /// Whether it has its own sketch on this frame of the film, not one that is held until there.
    pub fn sketched_on(&self, time: i64) -> bool {
        self.sketch.as_ref().is_some_and(|s| (0..i64::from(s.frames)).contains(&(time - self.start)) && s.own(time - self.start).is_some())
    }

    /// Whether there is something of it to see in the picture at a frame of the film.
    pub fn is_seen(&self, time: usize, project_fps: f64) -> bool {
        self.source_index(time, project_fps).is_some() || self.strokes_at(time as i64).is_some_and(|s| !s.is_empty())
    }
}

impl Project {
    /// Whether a sketch layer is at this frame of the film or can grow up to there.
    pub fn can_draw_on(&self, id: u64, time: i64) -> bool {
        let Some(layer) = self.overlay(id) else { return false };
        let end = layer.end(self.fps).unwrap_or(layer.start);
        let between = |o: &Overlay| o.id != id && o.row == layer.row && if time < layer.start { o.start < layer.start && o.end(self.fps).is_none_or(|end| end > time) } else { o.start >= end && o.start <= time };
        (layer.start..end).contains(&time) || !self.overlays.iter().any(between)
    }

    /// Changes how long the sketches of a layer are shown. Where the layer was split, the parts after it move along.
    pub fn retime_sketches(&mut self, id: u64, change: impl FnOnce(&mut SketchLayer)) {
        self.reflowing(|p| {
            if let Some(sketch) = p.overlays.iter_mut().find(|o| o.id == id).and_then(|o| o.sketch.as_mut()) {
                change(sketch);
            }
        });
    }

    /// Puts a sketch at another frame of the film. It takes as many frames as are free before the next one, and the
    /// last one keeps its length. False if there is none at `from`.
    pub fn move_sketch(&mut self, id: u64, from: i64, to: i64, copy: bool) -> Result<bool, String> {
        let old = self.overlays.iter_mut().find(|o| o.id == id).ok_or("There is no such layer")?;
        let start = old.start;
        let Some(sketch) = &mut old.sketch else { return Ok(false) };
        sketch.forget_before();
        sketch.forget_after();
        let from = from.max(start);
        let Some(i) = sketch.own(from - start) else { return Ok(false) };
        let (end, length) = (start + i64::from(sketch.frames), sketch.end_of(i) - sketch.sketches[i].at);
        let was_last = i + 1 == sketch.visible().end && !copy;
        self.sketch_on(id, to, |sketch, at| {
            // The layer may have had to begin earlier, which its sketches are counted from.
            let by = at - to;
            sketch.place(from + by, at, copy);
            let is_last = sketch.sketches.iter().filter(|d| d.at < end + by).all(|d| d.at <= at);
            if !sketch.hold {
                return;
            }
            if is_last && (was_last || to >= end) {
                sketch.frames = (at + length).clamp(1, MAX_FRAMES.into()) as u32;
            } else if was_last {
                sketch.frames = (from + by).clamp(1, MAX_FRAMES.into()) as u32;
            }
        })?;
        Ok(true)
    }

    /// Changes what is on a sketch layer at a frame of the film. Outside the layer, that grows up to there.
    /// Fails if another part of it is in the way.
    pub fn sketch_on(&mut self, id: u64, time: i64, change: impl FnOnce(&mut SketchLayer, i64)) -> Result<(), String> {
        let layer = self.overlay(id).filter(|o| o.is_sketch()).ok_or("There is no such sketch layer")?;
        let end = layer.end(self.fps).unwrap_or(layer.start);
        let (start, end) = ((time < layer.start).then_some(time), (time >= end).then_some(time + 1));
        if let Some(sketch) = self.overlays.iter_mut().find(|o| o.id == id).and_then(|o| o.sketch.as_mut()) {
            if start.is_some() {
                sketch.forget_before();
            }
            if end.is_some() {
                sketch.forget_after();
            }
        }
        let mut layer = self.trimmed(id, start, end).ok_or("There is no such sketch layer")?;
        if !(layer.start..layer.end(self.fps).unwrap_or(layer.start)).contains(&time) {
            return Err(format!("{} cannot reach frame {}: another part of it is there", layer.name, time + 1));
        }
        let at = time - layer.start;
        let sketch = layer.sketch.get_or_insert_default();
        change(sketch, at);
        // Not over what comes after it in its row.
        let next = self.overlays.iter().filter(|o| o.id != id && o.row == layer.row && o.start > layer.start).map(|o| o.start - layer.start).min();
        sketch.frames = next.map_or(sketch.frames, |next| sketch.frames.min(next as u32));
        if let Some(old) = self.overlays.iter_mut().find(|o| o.id == id) {
            *old = layer;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    fn line(points: &[[f32; 2]]) -> Stroke {
        Stroke { width: 0.01, points: points.iter().map(|p| (*p).into()).collect(), ..Default::default() }
    }
    fn sketch(at: &[i64]) -> SketchLayer {
        // Each with as many strokes as its number, to tell them apart.
        let sketch = |(i, at): (usize, &i64)| Sketch { at: *at, strokes: Arc::new(vec![line(&[[0.1, 0.1], [0.9, 0.1]]); i + 1]) };
        SketchLayer { frames: 24, sketches: at.iter().enumerate().map(sketch).collect(), ..Default::default() }
    }
    fn frames(s: &SketchLayer) -> Vec<(i64, usize)> {
        s.sketches.iter().map(|d| (d.at, d.strokes.len())).collect()
    }
    fn layer(id: u64, start: i64, sketch: SketchLayer) -> Overlay {
        Overlay { id, start, kind: Kind::Sketch, sketch: Some(sketch), ..Default::default() }
    }

    #[test]
    fn a_sketch_is_held_until_the_next_or_only_on_its_frame() {
        let mut s = sketch(&[2, 5]);
        assert_eq!([0, 2, 4, 5, 20].map(|at| s.shown(at)), [None, Some(0), Some(0), Some(1), Some(1)]);
        assert_eq!((s.end_of(0), s.end_of(1)), (5, 24));
        s.hold = false;
        assert_eq!([2, 4, 5, 20].map(|at| s.shown(at)), [Some(0), None, Some(1), None]);
        assert_eq!(s.end_of(1), 6);
    }

    #[test]
    fn onion_skins_are_those_around_it_the_nearest_on_top() {
        let mut s = sketch(&[0, 4, 8, 12]);
        s.onion = [2, 1];
        assert_eq!(s.skins(8), [(0, -2), (1, -1), (3, 1)]);
        // Between two, the one that is held there is the one before.
        assert_eq!(s.skins(9), [(1, -2), (2, -1), (3, 1)]);
        s.change(4, Vec::clear);
        assert_eq!(s.skins(8), [(0, -1), (3, 1)], "a blank one shows nothing");
    }

    #[test]
    fn sketches_are_moved_copied_and_put_on_twos() {
        let mut s = sketch(&[0, 3, 10]);
        assert!(s.place(3, 6, false) && !s.place(3, 7, false));
        assert_eq!(frames(&s), [(0, 1), (6, 2), (10, 3)]);
        assert!(s.place(0, 6, true));
        assert_eq!(frames(&s), [(0, 1), (6, 1), (10, 3)], "it takes the place of the other");
        s.expose(2);
        assert_eq!(frames(&s), [(0, 1), (2, 1), (4, 3)]);
        s.expose(20);
        assert_eq!((frames(&s)[2].0, s.frames), (40, 60), "the layer makes room");
    }

    #[test]
    fn a_sketch_is_held_longer_and_the_others_move_along() {
        let mut s = SketchLayer { frames: 9, ..sketch(&[0, 3, 6]) };
        assert!(s.hold_for(4, 5));
        assert_eq!((frames(&s), s.frames), (vec![(0, 1), (3, 2), (8, 3)], 11));
        assert!(s.hold_for(10, 1) && s.hold_for(0, 1));
        assert_eq!((frames(&s), s.frames), (vec![(0, 1), (1, 2), (6, 3)], 7));
        // The one before takes the room of one that goes, and with the last one the layer gets shorter.
        s.remove(1);
        assert_eq!((frames(&s), s.end_of(0), s.frames), (vec![(0, 1), (6, 3)], 6, 7));
        s.remove(6);
        assert_eq!((frames(&s), s.frames), (vec![(0, 1)], 6));
    }

    #[test]
    fn one_that_is_moved_takes_what_is_free() {
        let moved = |from: i64, to: i64, copy: bool| {
            let mut p = Project::default();
            p.overlays.push(layer(1, 10, SketchLayer { frames: 8, ..sketch(&[0, 2, 5]) }));
            assert!(p.move_sketch(1, from, to, copy).unwrap());
            let o = p.overlay(1).unwrap();
            (o.start, frames(o.sketch.as_ref().unwrap()), o.end(12.0).unwrap())
        };
        assert_eq!(moved(12, 13, false), (10, vec![(0, 1), (3, 2), (5, 3)], 18));
        // The last one keeps its length, wherever it goes.
        assert_eq!(moved(15, 20, false), (10, vec![(0, 1), (2, 2), (10, 3)], 23));
        assert_eq!(moved(15, 11, false), (10, vec![(0, 1), (1, 3), (2, 2)], 15));
        // So does one that becomes the last, and a layer begins earlier if it has to.
        assert_eq!(moved(12, 30, true), (10, vec![(0, 1), (2, 2), (5, 3), (20, 2)], 33));
        assert_eq!(moved(12, 8, false), (8, vec![(0, 2), (2, 1), (7, 3)], 18));
    }

    #[test]
    fn a_split_layer_is_retimed_as_if_it_were_whole() {
        let mut p = Project::default();
        p.overlays.push(layer(1, 0, SketchLayer { frames: 10, ..sketch(&[0, 5]) }));
        p.overlays.push(layer(2, 10, SketchLayer { frames: 4, ..sketch(&[0]) }));
        let mut held = |frames: u32| {
            p.retime_sketches(1, |s| _ = s.hold_for(0, frames));
            p.overlays.iter().map(|o| (o.row, o.start, o.end(12.0).unwrap(), o.sketch.as_ref().unwrap().visible().len())).collect::<Vec<_>>()
        };
        assert_eq!(held(10), [(0, 0, 15, 2), (0, 15, 19, 1)]);
        assert_eq!(held(5), [(0, 0, 10, 2), (0, 10, 14, 1)]);
    }

    #[test]
    fn what_was_trimmed_off_does_not_come_back_when_one_draws_beside_it() {
        let drawn = |time: i64| {
            let mut p = Project::default();
            let mut o = layer(1, 10, sketch(&[0, 2, 4, 6, 8]));
            o.trim(Some(13), Some(16), 12.0);
            p.overlays.push(o);
            p.sketch_on(1, time, |s, at| s.change(at, |strokes| strokes.push(line(&[[0.0, 0.0]])))).unwrap();
            let o = p.overlay(1).unwrap();
            let s = o.sketch.as_ref().unwrap();
            s.sketches[s.visible()].iter().map(|d| (o.start + d.at, d.strokes.len())).collect::<Vec<_>>()
        };
        assert_eq!(drawn(16), [(13 - 1, 2), (14, 3), (16, 1)]);
        assert_eq!(drawn(10), [(10, 1), (13, 2), (14, 3)]);
    }

    #[test]
    fn what_was_trimmed_off_stays_off_when_the_rest_is_retimed() {
        let mut o = layer(1, 0, sketch(&[0, 4, 8, 12, 20]));
        o.trim(Some(6), Some(16), 12.0);
        let s = o.sketch.as_mut().unwrap();
        assert_eq!(frames(s), [(-6, 1), (-2, 2), (2, 3), (6, 4), (14, 5)]);
        assert_eq!(s.visible(), 1..4, "the second is held into it");
        s.expose(2);
        assert_eq!((frames(s), s.frames), (vec![(-6, 1), (0, 2), (2, 3), (4, 4), (10, 5)], 6));
        s.expose(5);
        assert_eq!((frames(s), s.frames), (vec![(-6, 1), (0, 2), (5, 3), (10, 4), (19, 5)], 15));
        s.hold = false;
        s.change(-1, |_| {});
        assert_eq!(s.visible(), 2..5);
        let mut nothing = sketch(&[30]);
        nothing.expose(2);
        assert_eq!(frames(&nothing), [(30, 1)]);
    }

    #[test]
    fn a_layer_is_never_trimmed_to_somewhere_else() {
        for far in [i64::MIN, -1_500_000, -200_000] {
            let mut o = layer(1, 10, sketch(&[0, 4]));
            o.trim(Some(far), None, 12.0);
            assert_eq!((o.end(12.0), o.strokes_at(12).map(|s| s.len())), (Some(34), Some(1)), "{far}");
            o.trim(None, Some(i64::MAX), 12.0);
            assert!(o.end(12.0).unwrap() - o.start <= i64::from(MAX_FRAMES));
        }
    }

    #[test]
    fn a_layer_is_trimmed_and_split_without_a_change_to_what_is_seen() {
        let whole = layer(1, 10, sketch(&[0, 4, 8]));
        let seen = |o: &Overlay, times: std::ops::Range<i64>| times.map(|t| o.strokes_at(t).map(|s| s.len())).collect::<Vec<_>>();
        for (hold, at) in [(true, 16), (true, 14), (true, 11), (false, 14), (false, 16)] {
            let mut left = whole.clone();
            left.sketch.as_mut().unwrap().hold = hold;
            let before = seen(&left, 10..34);
            let right = left.cut(at, 12.0).unwrap();
            assert_eq!((left.end(12.0), right.start, right.end(12.0)), (Some(at), at, Some(34)));
            assert_eq!([seen(&left, 10..at), seen(&right, at..34)].concat(), before, "{hold} {at}");
        }
        let mut short = whole.clone();
        short.trim(Some(16), Some(20), 12.0);
        assert_eq!((short.start, short.end(12.0)), (16, Some(20)));
        assert_eq!(seen(&short, 16..20), seen(&whole, 16..20));
        // Nothing was lost.
        short.trim(Some(10), Some(34), 12.0);
        assert_eq!(seen(&short, 10..34), seen(&whole, 10..34));
    }

    #[test]
    fn a_layer_grows_to_where_one_draws_but_not_over_its_other_part() {
        let mut p = Project { overlays: vec![layer(1, 10, sketch(&[0])), layer(2, 40, sketch(&[0]))], ..Default::default() };
        p.sketch_on(1, 4, |s, at| s.change(at, |strokes| strokes.push(line(&[[0.0, 0.0]])))).unwrap();
        let one = p.overlay(1).unwrap();
        assert_eq!((one.start, one.end(12.0), frames(one.sketch.as_ref().unwrap())), (4, Some(34), vec![(0, 1), (6, 1)]));
        p.sketch_on(1, 37, |s, at| s.change(at, |_| {})).unwrap();
        assert_eq!(p.overlay(1).unwrap().end(12.0), Some(38));
        p.sketch_on(1, 4, |s, _| s.expose(30)).unwrap();
        assert_eq!(p.overlay(1).unwrap().end(12.0), Some(40), "up to the other one");
        assert!(p.sketch_on(1, 45, |_, _| {}).unwrap_err().contains("frame 46"));
        assert!(p.sketch_on(9, 1, |_, _| {}).is_err());
        for time in 0..80 {
            for id in [1, 2] {
                assert_eq!(p.can_draw_on(id, time), p.clone().sketch_on(id, time, |_, _| {}).is_ok(), "{id} {time}");
            }
        }
    }

    #[test]
    fn the_eraser_takes_away_what_it_goes_over() {
        let mut strokes = vec![Stroke { arrow: true, ..line(&[[0.0, 0.5], [1.0, 0.5]]) }, line(&[[0.0, 0.9], [1.0, 0.9]])];
        assert!(!erase(&mut strokes, &[pt(0.5, 0.2)], 0.05), "nothing is there");
        assert!(erase(&mut strokes, &[pt(0.5, 0.2), pt(0.5, 0.6)], 0.05));
        let ends: Vec<_> = strokes.iter().map(|s| (s.points[0].x, s.points[s.points.len() - 1].x, s.arrow)).collect();
        let (a, b) = (ends[0].1, ends[1].0);
        // A gap as wide as the eraser can be seen between the round ends.
        assert!((a - 0.445).abs() < 0.012 && (b - 0.555).abs() < 0.012, "{ends:?}");
        assert_eq!(ends, [(0.0, a, false), (b, 1.0, true), (0.0, 1.0, false)]);
        assert_eq!(strokes[0].points.len(), 2, "a straight line needs no more");
        // With its tip, an arrow loses the head.
        assert!(erase(&mut strokes, &[pt(1.0, 0.5)], 0.05) && !strokes[1].arrow);
        assert!(erase(&mut strokes, &[pt(0.0, 0.5), pt(1.0, 0.5)], 0.05));
        assert_eq!(strokes.len(), 1);
        let mut dot = vec![line(&[[0.3, 0.3]])];
        assert!(erase(&mut dot, &[pt(0.3, 0.3)], 0.01) && dot.is_empty());
    }

    #[test]
    fn a_line_by_hand_becomes_smooth_and_short() {
        // A circle as a pointer sees it, in whole pixels of a picture 800 high.
        let pixel = 1.0 / 800.0;
        let snap = |v: f32| (v / pixel).round() * pixel;
        let raw: Vec<Pt> = (0..=300).map(|i| i as f32 / 300.0 * 6.0).map(|a| pt(snap(0.5 + 0.3 * a.cos()), snap(0.5 + 0.3 * a.sin()))).collect();
        let curve = smooth(&raw, pixel);
        assert!(curve.len() < 90, "{}", curve.len());
        for p in &curve {
            assert!(((*p - pt(0.5, 0.5)).len() - 0.3).abs() < 0.0018, "{p:?}");
        }
        assert!((curve[0] - raw[0]).len() < 1e-5 && (curve[curve.len() - 1] - raw[300]).len() < 1e-5);
        // Fast, with few places in between, it is still round.
        let few: Vec<Pt> = (0..=12).map(|i| i as f32 / 2.0).map(|a| pt(0.5 + 0.3 * a.cos(), 0.5 + 0.3 * a.sin())).collect();
        assert!(smooth(&few, pixel).len() > 30);
        assert_eq!(smooth(&[pt(0.1, 0.1), pt(0.1, 0.1)], pixel), [pt(0.1, 0.1)], "a click is a dot");
        assert_eq!(smooth(&[], pixel), []);
    }

    #[test]
    fn strokes_are_painted_even_where_they_cross_themselves() {
        let cross = line(&[[0.1, 0.5], [0.9, 0.5], [0.5, 0.5], [0.5, 0.1], [0.5, 0.9]]);
        let sheet = paint(&[Stroke { color: [200, 100, 0], width: 0.1, ..cross }], 200.0, None).unwrap();
        let at = |x: f32, y: f32| {
            let [x, y] = [x - sheet.from.x, y - sheet.from.y].map(|v| (v * 200.0) as usize);
            <[u8; 4]>::try_from(&sheet.rgba[(y * sheet.width + x) * 4..][..4]).unwrap()
        };
        assert_eq!([at(0.5, 0.5), at(0.2, 0.5), at(0.5, 0.8)], [[200, 100, 0, 255]; 3]);
        assert_eq!(at(0.2, 0.2), [0; 4]);
        assert!((sheet.to.x - sheet.from.x - 0.9).abs() < 0.03);
        let tinted = paint(&[Stroke { width: 0.05, ..line(&[[0.5, 0.5]]) }], 200.0, Some([1, 2, 3])).unwrap();
        assert!(tinted.rgba.chunks(4).any(|p| p == [1, 2, 3, 255]));
        assert!(paint(&[], 200.0, None).is_none());
        // However far apart they are, it stays a picture that fits in memory.
        let far = paint(&[line(&[[-90.0, 0.0]]), line(&[[90.0, 90.0]])], 2000.0, None).unwrap();
        assert!(far.width <= 4100 && far.height <= 4100);
    }

    #[test]
    fn what_makes_no_sense_is_left_out() {
        let mut s = sketch(&[5, 2, 2]);
        s.frames = 0;
        s.change(2, |strokes| strokes.extend([line(&[[f32::NAN, 0.0]]), Stroke { width: f32::INFINITY, ..line(&[[0.1, 0.2]]) }]));
        s.sanitize();
        assert_eq!((s.frames, s.sketches.len(), s.sketches[0].at, s.sketches[1].at), (1, 2, 2, 5));
        assert!(s.sketches[0].strokes.iter().all(Stroke::is_sane));
    }
}
