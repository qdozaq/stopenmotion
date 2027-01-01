//! Keyframes on the transform of a layer, and layers that follow others. A layer is drawn as if it lay in
//! the middle of the frame, and its matrix takes it from there to where it is. That of its parent comes on
//! top, so the child moves along and can still move by itself.

use crate::guide::Path;
use crate::pt::{Pt, pt};
use crate::{Anchor, Easing, Overlay, Project};
use serde::{Deserialize, Serialize};
use std::ops::{Index, IndexMut};

/// The middle of a 16:9 frame, where a layer is that was never moved. A child that has this position is in
/// the middle of its parent.
pub const HOME: Pt = pt(8.0 / 9.0, 0.5);

/// What can be animated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Property {
    /// [x, y], in units of the frame's height, from its top left.
    Position,
    /// [x, y], or one number for both. 1 = fits the frame.
    Scale,
    /// Degrees, clockwise. More than 360 are several turns.
    Rotation,
    /// 0 to 1.
    Opacity,
}

impl Property {
    pub const ALL: [Property; 4] = [Property::Position, Property::Scale, Property::Rotation, Property::Opacity];

    pub fn name(self) -> &'static str {
        match self {
            Property::Position => "Position",
            Property::Scale => "Scale",
            Property::Rotation => "Rotation",
            Property::Opacity => "Opacity",
        }
    }

    /// How many numbers it has.
    pub fn axes(self) -> usize {
        if matches!(self, Property::Position | Property::Scale) { 2 } else { 1 }
    }
}

/// One number, or two for x and y.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Value {
    One(f32),
    Two(Pt),
}

impl Value {
    /// For x, or the only one; and for y.
    pub fn get(self, axis: usize) -> f32 {
        match self {
            Value::One(v) => v,
            Value::Two(p) if axis == 0 => p.x,
            Value::Two(p) => p.y,
        }
    }
    pub fn pt(self) -> Pt {
        pt(self.get(0), self.get(1))
    }
    fn map(self, other: Value, f: impl Fn(f32, f32) -> f32) -> Value {
        match self {
            Value::One(v) => Value::One(f(v, other.get(0))),
            Value::Two(p) => Value::Two(pt(f(p.x, other.get(0)), f(p.y, other.get(1)))),
        }
    }
    pub fn plus(self, other: Value) -> Value {
        self.map(other, |a, b| a + b)
    }
    fn lerp(self, to: Value, k: f32) -> Value {
        self.map(to, |a, b| a + (b - a) * k)
    }
    /// The other one with only this axis from here.
    pub fn with(self, axis: usize, v: f32) -> Value {
        match self {
            Value::One(_) => Value::One(v),
            Value::Two(p) if axis == 0 => Value::Two(pt(v, p.y)),
            Value::Two(p) => Value::Two(pt(p.x, v)),
        }
    }

    /// Usable for this property: as many numbers as it has, finite and in range.
    pub fn fit(self, property: Property) -> Value {
        let ok = |v: f32, or: f32, least: f32, most: f32| if v.is_finite() { v.clamp(least, most) } else { or };
        match property {
            Property::Position => Value::Two(pt(ok(self.get(0), HOME.x, -100.0, 100.0), ok(self.get(1), HOME.y, -100.0, 100.0))),
            Property::Scale => Value::Two(pt(ok(self.get(0), 1.0, 0.02, 50.0), ok(self.get(1), 1.0, 0.02, 50.0))),
            Property::Rotation => Value::One(ok(self.get(0), 0.0, -36_000.0, 36_000.0)),
            Property::Opacity => Value::One(ok(self.get(0), 0.5, 0.0, 1.0)),
        }
    }
}

fn is_zero(p: &Pt) -> bool {
    *p == Pt::default()
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Keyframe {
    /// Frames after the start of its layer. May be negative.
    pub at: i64,
    pub value: Value,
    /// From this keyframe to the next one.
    #[serde(default)]
    pub easing: Easing,
    /// Of a position: Bézier handles of its path, relative to it, as those of a motion path.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub h_in: Pt,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub h_out: Pt,
}

impl Keyframe {
    pub fn new(at: i64, value: Value) -> Keyframe {
        Keyframe { at, value, easing: Easing::Linear, h_in: Pt::default(), h_out: Pt::default() }
    }
    fn anchor(&self) -> Anchor {
        Anchor { p: self.value.pt(), h_in: self.h_in, h_out: self.h_out }
    }
}

/// The keyframes of a layer, by property and in order of time. A property without any does not move.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Keyframes {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub position: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scale: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rotation: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opacity: Vec<Keyframe>,
}

impl Index<Property> for Keyframes {
    type Output = Vec<Keyframe>;
    fn index(&self, property: Property) -> &Vec<Keyframe> {
        match property {
            Property::Position => &self.position,
            Property::Scale => &self.scale,
            Property::Rotation => &self.rotation,
            Property::Opacity => &self.opacity,
        }
    }
}
impl IndexMut<Property> for Keyframes {
    fn index_mut(&mut self, property: Property) -> &mut Vec<Keyframe> {
        match property {
            Property::Position => &mut self.position,
            Property::Scale => &mut self.scale,
            Property::Rotation => &mut self.rotation,
            Property::Opacity => &mut self.opacity,
        }
    }
}

/// No one sets this many by hand, and everything stays quick with them.
const MOST: usize = 5000;

impl Keyframes {
    pub fn is_empty(&self) -> bool {
        Property::ALL.iter().all(|p| self[*p].is_empty())
    }
    /// Which properties move.
    pub fn animated(&self) -> impl Iterator<Item = Property> + '_ {
        Property::ALL.into_iter().filter(|p| !self[*p].is_empty())
    }
    /// All of them, with the property each is for.
    pub fn all(&self) -> impl Iterator<Item = (Property, &Keyframe)> {
        Property::ALL.into_iter().flat_map(|p| self[p].iter().map(move |k| (p, k)))
    }
    fn each(&mut self, mut f: impl FnMut(Property, &mut Keyframe)) {
        Property::ALL.into_iter().for_each(|p| self[p].iter_mut().for_each(|k| f(p, k)));
    }
    pub fn shift(&mut self, by: i64) {
        self.each(|_, k| k.at += by);
    }

    pub fn sanitize(&mut self) {
        const FAR: i64 = 1_000_000;
        self.each(|p, k| {
            k.at = k.at.clamp(-FAR, FAR);
            k.value = k.value.fit(p);
            k.easing.sanitize();
            for h in [&mut k.h_in, &mut k.h_out] {
                if p != Property::Position || !(h.x.abs() < 100.0 && h.y.abs() < 100.0) {
                    *h = Pt::default();
                }
            }
        });
        for p in Property::ALL {
            self[p].sort_by_key(|k| k.at);
            self[p].dedup_by_key(|k| k.at);
            self[p].truncate(MOST);
        }
    }

    pub fn find(&self, property: Property, at: i64) -> Option<usize> {
        self[property].binary_search_by_key(&at, |k| k.at).ok()
    }

    /// Adds a keyframe that changes nothing of how it moves, or finds the one that is there. None if the
    /// property does not move: then it needs a value.
    pub fn insert(&mut self, property: Property, at: i64) -> Option<usize> {
        if let Some(i) = self.find(property, at) {
            return Some(i);
        }
        let value = value_at(property, &self[property], at as f64)?;
        let track = &mut self[property];
        let i = track.partition_point(|k| k.at < at);
        let mut new = Keyframe::new(at, value);
        if i > 0 && i < track.len() {
            let (a, b) = (track[i - 1], track[i]);
            let time = (at - a.at) as f32 / (b.at - a.at) as f32;
            let along = a.easing.at(time);
            (track[i - 1].easing, new.easing) = a.easing.split(time);
            if property == Property::Position && !(is_zero(&a.h_out) && is_zero(&b.h_in)) && (0.0..=1.0).contains(&along) {
                let mut path = crate::MotionPath { anchors: vec![a.anchor(), b.anchor()], ..Default::default() };
                path.insert_anchor(0, path.path().t_at(along));
                (track[i - 1].h_out, track[i].h_in) = (path.anchors[0].h_out, path.anchors[2].h_in);
                (new.h_in, new.h_out) = (path.anchors[1].h_in, path.anchors[1].h_out);
            }
        }
        // Beyond an end nothing moves. A handle that had no use there would now lead away and back.
        if i == track.len() {
            track[i - 1].h_out = Pt::default();
        } else if i == 0 {
            track[0].h_in = Pt::default();
        }
        track.insert(i, new);
        Some(i)
    }

    /// Gives it a value at this time, with a keyframe there.
    pub fn set(&mut self, property: Property, at: i64, value: Value) {
        match self.insert(property, at) {
            Some(i) => self[property][i].value = value,
            None => self[property].push(Keyframe::new(at, value)),
        }
    }
}

/// What is between two keyframes. `k` goes from 0 to 1, or beyond where the easing overshoots.
fn between(property: Property, a: &Keyframe, b: &Keyframe, k: f32) -> Value {
    if property != Property::Position || is_zero(&a.h_out) && is_zero(&b.h_in) {
        return a.value.lerp(b.value, k);
    }
    let path = Path::new(&[a.anchor(), b.anchor()]);
    let (p, tangent) = path.at(k);
    // Straight on, past an end.
    Value::Two(p + tangent * ((k - k.clamp(0.0, 1.0)) * path.length()))
}

/// The value at a time, counted as the keyframes are. None without keyframes.
pub fn value_at(property: Property, track: &[Keyframe], at: f64) -> Option<Value> {
    let next = track.partition_point(|k| k.at as f64 <= at);
    let (Some(a), Some(b)) = (next.checked_sub(1).map(|i| &track[i]), track.get(next)) else {
        // Before the first, or after the last.
        return track.get(next).or(track.last()).map(|k| k.value);
    };
    let k = a.easing.at(((at - a.at as f64) / (b.at - a.at) as f64) as f32);
    Some(between(property, a, b, k))
}

/// How it goes into a keyframe and out of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Interpolation {
    /// At an even speed on either side.
    Linear,
    /// Slows down to a stop, and speeds up from it (easy ease).
    Ease,
    /// Goes through without stopping, with a speed that fits what comes before and after (auto Bézier).
    Smooth,
    /// Stays until the next one, and jumps there.
    Hold,
}

impl Interpolation {
    pub const ALL: [Interpolation; 4] = [Interpolation::Linear, Interpolation::Ease, Interpolation::Smooth, Interpolation::Hold];

    pub fn name(self) -> &'static str {
        match self {
            Interpolation::Linear => "Linear",
            Interpolation::Ease => "Ease",
            Interpolation::Smooth => "Smooth",
            Interpolation::Hold => "Hold",
        }
    }
}

/// How far it is from one keyframe to the next, with a sign where that means something: along the path for
/// a position, and on the axis that changes most for a scale.
fn distance(property: Property, a: &Keyframe, b: &Keyframe) -> f32 {
    if property == Property::Position && is_zero(&a.h_out) && is_zero(&b.h_in) {
        return (b.value.pt() - a.value.pt()).len();
    }
    if property == Property::Position {
        return Path::new(&[a.anchor(), b.anchor()]).length();
    }
    let by = |axis: usize| b.value.get(axis) - a.value.get(axis);
    if by(1).abs() > by(0).abs() { by(1) } else { by(0) }
}

/// Changes how it goes into and out of keyframe `i`. The far ends of the two segments stay.
pub fn interpolate(property: Property, track: &mut [Keyframe], i: usize, how: Interpolation) {
    // How far the handles reach. A smooth one that is at a turning point is flat like an eased one, and yet not it.
    let reach = if how == Interpolation::Smooth { 0.36 } else { 0.33 };
    if how == Interpolation::Hold {
        track[i].easing = Easing::Hold;
        return;
    }
    // How much of each segment goes by per frame here.
    let before = i.checked_sub(1).map(|a| ((track[i].at - track[a].at) as f32, distance(property, &track[a], &track[i])));
    let after = track.get(i + 1).map(|b| ((b.at - track[i].at) as f32, distance(property, &track[i], b)));
    let speed = match (before, after) {
        // At a turning point it stops for a moment anyway.
        (Some((_, a)), Some((_, b))) if a * b <= 0.0 => 0.0,
        (Some((t, a)), Some((u, b))) => (a + b) / (t + u),
        _ => 0.0,
    };
    let part = |side: Option<(f32, f32)>| match (how, side) {
        (Interpolation::Linear, _) => reach,
        // An end of the whole move is eased.
        (Interpolation::Smooth, Some((frames, way))) if way.abs() > 1e-6 => {
            // Not so far that it would first go the other way.
            (reach * speed * frames / way).min(1.0)
        }
        _ => 0.0,
    };
    let (into, out) = (part(before), part(after));
    let changed = |easing: Easing, f: &dyn Fn(&mut [f32; 4])| {
        let mut c = easing.as_custom();
        f(&mut c);
        if c.iter().zip(Easing::Linear.as_custom()).all(|(a, b)| (a - b).abs() < 1e-4) { Easing::Linear } else { Easing::Custom(c) }
    };
    // Of the last one too, although it has no use there yet: another may follow.
    let first = if track[i].easing == Easing::Hold { Easing::Linear } else { track[i].easing };
    track[i].easing = changed(first, &|c| (c[0], c[1]) = (reach, out));
    if before.is_some() && track[i - 1].easing != Easing::Hold {
        track[i - 1].easing = changed(track[i - 1].easing, &|c| (c[2], c[3]) = (1.0 - reach, 1.0 - into));
    }
}

/// Which of them it is, if any.
pub fn interpolation(property: Property, track: &[Keyframe], i: usize) -> Option<Interpolation> {
    if track[i].easing == Easing::Hold {
        return Some(Interpolation::Hold);
    }
    let from = i.saturating_sub(1);
    let near = &track[from..(i + 2).min(track.len())];
    Interpolation::ALL.into_iter().filter(|how| *how != Interpolation::Hold).find(|how| {
        let mut changed = near.to_vec();
        interpolate(property, &mut changed, i - from, *how);
        // What the last one does after itself cannot be seen.
        let seen = if near.len() > 1 { near.len() - 1 } else { 1 };
        changed.iter().zip(near).take(seen).all(|(a, b)| {
            a.easing == b.easing || a.easing.as_custom().iter().zip(b.easing.as_custom()).all(|(a, b)| (a - b).abs() < 0.005) && (a.easing == Easing::Hold) == (b.easing == Easing::Hold)
        })
    })
}

/// A keyframe, named by what it is on and the frame of the film it is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct KeyRef {
    /// Id of the layer.
    pub layer: u64,
    pub property: Property,
    /// Frame of the film.
    pub frame: i64,
}

/// All keyframes of one layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct LayerKeyframes {
    pub id: u64,
    pub keyframes: Keyframes,
}

/// Keyframes that are being moved, with how everything was before. However far they go, the others they pass
/// over stay.
#[derive(Debug, Clone, PartialEq)]
pub struct Moving {
    /// With the start of each.
    layers: Vec<(i64, LayerKeyframes)>,
    pub keys: Vec<KeyRef>,
}

impl Moving {
    /// The first of them as it was.
    pub fn first(&self) -> Option<(KeyRef, Value)> {
        let key = *self.keys.iter().min_by_key(|k| k.frame)?;
        let (start, layer) = self.layers.iter().find(|(_, l)| l.id == key.layer)?;
        let i = layer.keyframes.find(key.property, key.frame - start)?;
        Some((key, layer.keyframes[key.property][i].value))
    }

    /// Those of locked layers stay where they are.
    pub fn new(project: &Project, keys: &[KeyRef]) -> Moving {
        let open = |id: u64| project.overlay(id).filter(|o| !o.locked);
        let keys: Vec<KeyRef> = keys.iter().copied().filter(|k| open(k.layer).is_some_and(|o| o.key_at(*k).is_some())).collect();
        let mut ids: Vec<u64> = keys.iter().map(|k| k.layer).collect();
        ids.sort();
        ids.dedup();
        let layers = ids.into_iter().filter_map(open).map(|o| (o.start, LayerKeyframes { id: o.id, keyframes: o.keyframes.clone() })).collect();
        Moving { layers, keys }
    }

    /// Later by some frames, and with something added to their values. One that lands on another replaces it.
    pub fn to(&self, by: i64, add: &dyn Fn(Property, Value) -> Value) -> (Vec<LayerKeyframes>, Vec<KeyRef>) {
        let layers = self.layers.iter().map(|(start, layer)| {
            let mut keyframes = layer.keyframes.clone();
            for property in Property::ALL {
                let moves = |k: &Keyframe| self.keys.contains(&KeyRef { layer: layer.id, property, frame: start + k.at });
                let (moved, mut stay): (Vec<Keyframe>, Vec<Keyframe>) = keyframes[property].iter().copied().partition(|k| moves(k));
                let moved: Vec<Keyframe> = moved.into_iter().map(|k| Keyframe { at: k.at + by, value: add(property, k.value).fit(property), ..k }).collect();
                stay.retain(|k| !moved.iter().any(|m| m.at == k.at));
                stay.extend(moved);
                keyframes[property] = stay;
            }
            keyframes.sanitize();
            LayerKeyframes { id: layer.id, keyframes }
        });
        (layers.collect(), self.keys.iter().map(|k| KeyRef { frame: k.frame + by, ..*k }).collect())
    }
}

/// Takes points of a layer to where they are seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    pub x: Pt,
    pub y: Pt,
    pub at: Pt,
}

impl Matrix {
    pub const IDENTITY: Matrix = Matrix { x: pt(1.0, 0.0), y: pt(0.0, 1.0), at: pt(0.0, 0.0) };

    pub fn apply(&self, p: Pt) -> Pt {
        self.turn(p) + self.at
    }
    /// For distances rather than places.
    pub fn turn(&self, p: Pt) -> Pt {
        self.x * p.x + self.y * p.y
    }
    /// `inner` first, then this.
    pub fn after(&self, inner: &Matrix) -> Matrix {
        Matrix { x: self.turn(inner.x), y: self.turn(inner.y), at: self.apply(inner.at) }
    }
    fn moved(&self, by: Pt) -> Matrix {
        Matrix { at: self.apply(by), ..*self }
    }
    fn area(&self) -> f32 {
        self.x.x * self.y.y - self.x.y * self.y.x
    }
    pub fn inverse(&self) -> Matrix {
        let k = 1.0 / if self.area().abs() > 1e-9 { self.area() } else { 1e-9 };
        let turned = Matrix { x: pt(self.y.y, -self.x.y) * k, y: pt(-self.y.x, self.x.x) * k, at: Pt::default() };
        Matrix { at: -turned.turn(self.at), ..turned }
    }
}

impl Overlay {
    /// What of it can be animated. The opacity of a path is that of its color.
    pub fn properties(&self) -> &'static [Property] {
        match self.kind {
            crate::Kind::Picture | crate::Kind::Drawing => &Property::ALL,
            crate::Kind::Path => &[Property::Position, Property::Scale, Property::Rotation],
            crate::Kind::Sound => &[],
        }
    }

    /// Whether it has something that older versions do not know.
    pub fn is_animated(&self) -> bool {
        !self.keyframes.is_empty() || self.parent.is_some() || self.anchor != Pt::default()
    }

    /// The value in its own field, which is the one it has where there are no keyframes.
    pub fn value_of(&self, property: Property) -> Value {
        match property {
            Property::Position => Value::Two(self.center),
            Property::Scale => Value::Two(self.scale),
            Property::Rotation => Value::One(self.rotation),
            Property::Opacity => Value::One(self.opacity),
        }
    }

    pub fn fix(&mut self, property: Property, value: Value) {
        match property {
            Property::Position => self.center = value.pt(),
            Property::Scale => self.scale = value.pt(),
            Property::Rotation => self.rotation = value.get(0),
            Property::Opacity => self.opacity = value.get(0),
        }
    }

    /// `time` is in frames of the film.
    pub fn value(&self, property: Property, time: f64) -> Value {
        // An easing may overshoot, but there is no opacity above 1 and no scale below 0.
        value_at(property, &self.keyframes[property], time - self.start as f64).map_or(self.value_of(property), |v| v.fit(property))
    }

    /// Changes a value: with a keyframe at this time if it moves, or else for good.
    pub fn set_value(&mut self, property: Property, time: i64, value: Value) {
        if self.keyframes[property].is_empty() {
            self.fix(property, value.fit(property));
        } else {
            self.keyframes.set(property, time - self.start, value.fit(property));
        }
    }

    /// The same as it is at this time, with that in its own fields.
    pub fn posed(&self, time: i64) -> Overlay {
        let mut posed = self.clone();
        for p in Property::ALL {
            posed.fix(p, self.value(p, time as f64));
        }
        posed
    }

    /// Takes over what was changed in one that was posed for this time.
    pub fn take_pose(&mut self, before: &Overlay, now: &Overlay, time: i64) {
        for p in Property::ALL {
            if before.value_of(p) != now.value_of(p) {
                self.set_value(p, time, now.value_of(p));
            }
        }
    }

    pub fn key_at(&self, key: KeyRef) -> Option<&Keyframe> {
        self.keyframes.find(key.property, key.frame - self.start).map(|i| &self.keyframes[key.property][i])
    }

    /// From where it is drawn to where it is within its parent.
    pub fn matrix(&self, time: f64) -> Matrix {
        let (at, scale) = (self.value(Property::Position, time).pt(), self.value(Property::Scale, time).pt());
        let turn = self.value(Property::Rotation, time).get(0).to_radians();
        Matrix { x: pt(scale.x, 0.0).rotated(turn), y: pt(0.0, scale.y).rotated(turn), at }.moved(-(HOME + self.anchor))
    }

    /// How far the tick of a path has gone from its first one.
    fn travel(&self, time: f64) -> Pt {
        let Some(path) = self.path.as_ref().filter(|p| p.anchors.len() > 1) else { return Pt::default() };
        let along = (time - self.start as f64) / (path.ticks.max(2) - 1) as f64;
        path.path().at(path.easing.at(along as f32)).0 - path.anchors[0].p
    }
}

impl Project {
    /// Those it follows, the nearest first.
    fn ancestors<'a>(&'a self, o: &'a Overlay) -> impl Iterator<Item = &'a Overlay> {
        // In a file they might go around in a circle.
        std::iter::successors(o.parent.and_then(|id| self.overlay(id)), |o| o.parent.and_then(|id| self.overlay(id))).take(self.overlays.len())
    }

    /// Where the parent of this one is; as it is if it has none.
    pub fn parent_matrix(&self, o: &Overlay, time: f64) -> Matrix {
        // What follows a path is carried along it.
        self.ancestors(o).fold(Matrix::IDENTITY, |inner, p| p.matrix(time).moved(p.travel(time)).after(&inner))
    }

    /// From where a layer is drawn to where it is seen.
    pub fn matrix_of(&self, o: &Overlay, time: f64) -> Matrix {
        self.parent_matrix(o, time).after(&o.matrix(time))
    }

    /// Why one cannot follow the other, if so.
    pub fn cannot_follow(&self, child: u64, parent: u64) -> Option<String> {
        let (Some(o), Some(p)) = (self.overlay(child), self.overlay(parent)) else { return Some("There is no such layer".into()) };
        if o.is_sound() || p.is_sound() {
            Some("Audio has no place in the picture, so it cannot have a parent or be one".into())
        } else if child == parent {
            Some("A layer cannot be its own parent".into())
        } else if o.angle != p.angle {
            Some("They belong to different angles".into())
        } else {
            self.ancestors(p).any(|a| a.id == child).then(|| format!("{} already follows {}", p.name, o.name))
        }
    }

    pub fn children(&self, id: u64) -> Vec<u64> {
        self.overlays.iter().filter(|o| o.parent == Some(id)).map(|o| o.id).collect()
    }

    /// Lets it follow another one, or none, from where it is at this time: nothing jumps.
    pub fn set_parent(&mut self, child: u64, parent: Option<u64>, time: i64) {
        let Some(i) = self.overlays.iter().position(|o| o.id == child) else { return };
        let old = self.parent_matrix(&self.overlays[i], time as f64);
        self.overlays[i].parent = parent;
        let change = self.parent_matrix(&self.overlays[i], time as f64).inverse().after(&old);
        let o = &mut self.overlays[i];
        let (scale, turn) = (o.value(Property::Scale, time as f64).pt(), o.value(Property::Rotation, time as f64).get(0));
        let axes = [pt(scale.x, 0.0), pt(0.0, scale.y)].map(|a| change.turn(a.rotated(turn.to_radians())));
        // A parent that is stretched and turned would also slant it. That is left out.
        let grown = pt(axes[0].len() / scale.x, (change.area() * scale.y * scale.x / axes[0].len()).abs() / scale.y);
        let turned = axes[0].y.atan2(axes[0].x).to_degrees() - turn;
        // The nearest way around, or a full turn would come on top.
        let turned = turned - (turned / 360.0).round() * 360.0;
        let change_of = |p: Property, v: Value| match p {
            Property::Position => Value::Two(change.apply(v.pt())),
            Property::Scale => Value::Two(pt(v.get(0) * grown.x, v.get(1) * grown.y)),
            Property::Rotation => Value::One(v.get(0) + turned),
            Property::Opacity => v,
        };
        for p in Property::ALL {
            o.fix(p, change_of(p, o.value_of(p)).fit(p));
        }
        // Without keyframes there are no turns to count.
        o.rotation %= 360.0;
        o.keyframes.each(|p, k| {
            k.value = change_of(p, k.value).fit(p);
            (k.h_in, k.h_out) = (change.turn(k.h_in), change.turn(k.h_out));
        });
    }

    /// Moves the point that it turns and scales around, and leaves the picture where it is at this time.
    pub fn set_anchor(&mut self, id: u64, anchor: Pt, time: i64) {
        let Some(o) = self.overlays.iter_mut().find(|o| o.id == id) else { return };
        let by = o.matrix(time as f64).turn(anchor - o.anchor);
        o.anchor = anchor;
        o.center = o.center + by;
        o.keyframes.position.iter_mut().for_each(|k| k.value = k.value.plus(Value::Two(by)));
    }

    /// Without parents that are not there, and circles.
    pub(crate) fn sanitize_parents(&mut self) {
        for i in 0..self.overlays.len() {
            if let Some(parent) = self.overlays[i].parent.take()
                && self.cannot_follow(self.overlays[i].id, parent).is_none()
            {
                self.overlays[i].parent = Some(parent);
            }
        }
    }
}

#[cfg(test)]
#[path = "animate_tests.rs"]
mod tests;
