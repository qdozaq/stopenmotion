//! The project: its frames in playing order, and everything drawn around them.

use crate::{Angle, Guide, Onion, Overlay, Pictures, Words};
use serde::{Deserialize, Serialize};

/// 2 has angles, 3 has words. Projects without any are still saved as 1, which older versions can open.
pub const VERSION: u32 = 3;
pub const MIN_FPS: f64 = 1.0;
pub const MAX_FPS: f64 = 60.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub id: u64,
    /// File name in the project's `frames/`. Several frames may share one.
    /// Empty if the first angle has no picture in this frame.
    pub file: String,
    /// Files from the other angles.
    #[serde(default, skip_serializing_if = "Pictures::is_empty")]
    pub angles: Pictures,
    /// Marked to come back to, with a note that may be empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// If the part of the picture that the film shows moves: which part it is here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<f32>,
    /// Of a title card: what is written on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<Words>,
}

/// What the playhead is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    /// The camera, at the place the next picture will take.
    Live,
    Frame(usize),
    /// After the last picture, where only references go on. Holds the time.
    Empty(usize),
}

/// No timeline is longer than this, however slowly someone plays a reference.
const LONGEST: i64 = 100_000;

/// The timeline is the frames with one live slot among them, at `live_at` (normally the end).
/// A `pos` counts slots; an `index` counts frames only. References go by time: the number of
/// frames that play before. The live slot has the time of the next picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// What the first angle is called.
    pub first_angle: String,
    /// The other angles.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub angles: Vec<Angle>,
    /// The angle that is shown.
    pub view: u64,
    pub fps: f64,
    /// For how many frames a new picture is up: 1, or 2 for filming "on twos".
    pub per_picture: usize,
    pub looped: bool,
    /// Play the references along with the pictures, to the end of the longest; or only the pictures.
    pub play_all: bool,
    pub frames: Vec<Frame>,
    /// Where the next picture goes, 0..=frames.len().
    pub live_at: usize,
    /// First and last frame to play and export; None = all.
    pub range: Option<[usize; 2]>,
    pub onion: Onion,
    /// Smooth out flicker when playing and exporting.
    pub even_brightness: bool,
    /// The shape of the finished film as width and height; None = that of the pictures.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<[u32; 2]>,
    /// Which part of the picture that is, 0 = the left or top, 1 = the right or bottom.
    pub shape_at: f32,
    /// Whether that part moves during the film, from one picture for which it was chosen to the next.
    pub shape_moves: bool,
    /// Lines that divide the picture in thirds.
    pub show_grid: bool,
    pub show_guides: bool,
    pub guides: Vec<Guide>,
    pub show_overlays: bool,
    pub overlays: Vec<Overlay>,
    /// Pictures that were in the film, and where, to put them back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub taken_out: Vec<TakenOut>,
    pub next_id: u64,
}

/// A picture that was deleted or taken again.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TakenOut {
    pub pictures: Pictures,
    /// For how many frames it was held.
    pub frames: usize,
    /// The picture before it; empty = it was the first.
    pub after: String,
    /// The picture after it; empty = it was the last.
    pub before: String,
    /// The title right in front of it; 0 = none.
    pub title: u64,
    /// The picture that was taken instead; empty = it was deleted.
    pub now: String,
}

impl TakenOut {
    fn has(&self, file: &str) -> bool {
        self.pictures.values().any(|f| f == file)
    }
}

impl Default for Project {
    fn default() -> Self {
        Project {
            version: 1,
            name: "Untitled".into(),
            width: 1920,
            height: 1080,
            first_angle: "Angle 1".into(),
            angles: Vec::new(),
            view: 0,
            fps: 12.0,
            per_picture: 1,
            looped: true,
            play_all: true,
            frames: Vec::new(),
            live_at: 0,
            range: None,
            onion: Onion::default(),
            even_brightness: false,
            shape: None,
            shape_at: 0.5,
            shape_moves: false,
            show_grid: false,
            show_guides: true,
            guides: Vec::new(),
            show_overlays: true,
            overlays: Vec::new(),
            taken_out: Vec::new(),
            next_id: 1,
        }
    }
}

impl Project {
    pub fn aspect(&self) -> f32 {
        let (width, height) = self.size();
        width.max(1) as f32 / height.max(1) as f32
    }

    /// The size of the part of an angle's pictures that has the shape of the film.
    pub fn film_size(&self, angle: u64) -> (u32, u32) {
        let (width, height) = self.size_of(angle);
        let Some([w, h]) = self.shape else { return (width, height) };
        let part = |side: u32, to: u32, from: u32| {
            ((u64::from(side) * u64::from(to) + u64::from(from) / 2) / u64::from(from)).max(1) as u32
        };
        if u64::from(width) * u64::from(h) >= u64::from(height) * u64::from(w) {
            (part(height, w, h).min(width), height)
        } else {
            (width, part(width, h, w).min(height))
        }
    }

    /// Which part of the picture the film shows at a frame: between two for which it was chosen it
    /// glides from the one to the other.
    pub fn part_at(&self, index: usize) -> f32 {
        if !self.shape_moves {
            return self.shape_at;
        }
        let chosen = |i: usize| self.frames[i].part.map(|part| (i, part));
        let upto = (index + 1).min(self.frames.len());
        let before = (0..upto).rev().find_map(chosen);
        let after = (upto..self.frames.len()).find_map(chosen);
        match (before, after) {
            (Some((a, from)), Some((b, to))) => {
                // Titles do not count: nobody would see it move there.
                let filmed = |upto: usize| self.frames[a..upto].iter().filter(|f| f.words.is_none()).count() as f32;
                let all = filmed(b);
                if all == 0.0 { to } else { from + (to - from) * filmed(index).min(all) / all }
            }
            (Some((_, part)), None) | (None, Some((_, part))) => part,
            (None, None) => self.shape_at,
        }
    }

    /// Remembers where pictures are that are about to go.
    pub fn note_taken_out(&mut self, from: usize, to: usize) {
        let file = |f: &Frame| f.pictures().into_values().next().unwrap_or_default();
        let filmed = |f: &&Frame| f.words.is_none();
        let mut at = from;
        while at <= to && at < self.frames.len() {
            let (first, last) = self.held(at);
            if self.frames[at].words.is_none() {
                let pictures = self.frames[at].pictures();
                let title = first.checked_sub(1).and_then(|i| self.frames[i].words.as_ref()).map_or(0, |w| w.id);
                let out = TakenOut {
                    frames: last - first + 1,
                    after: self.frames[..first].iter().rfind(filmed).map_or(String::new(), file),
                    before: self.frames[last + 1..].iter().find(filmed).map_or(String::new(), file),
                    title,
                    now: String::new(),
                    pictures,
                };
                self.taken_out.retain(|t| t.pictures != out.pictures);
                self.taken_out.push(out);
            }
            at = last + 1;
        }
        let much = self.taken_out.len().saturating_sub(2000);
        self.taken_out.drain(..much);
    }

    /// Puts other pictures at a frame, and remembers those that were there and what took their place.
    pub fn retaken(&mut self, at: usize, pictures: Pictures) {
        let last = self.held(at).1;
        self.note_taken_out(at, last);
        if let Some(old) = self.taken_out.last_mut() {
            old.now = pictures.values().next().cloned().unwrap_or_default();
        }
        self.replace(at, pictures);
    }

    /// Puts a picture back where it was, or if nobody knows, at `else_at`. Returns its first frame.
    pub fn put_back(&mut self, file: &str, else_at: usize) -> usize {
        // It stays in the list: this may be undone, and done again.
        let known = self.taken_out.iter().find(|t| t.has(file)).cloned();
        let known = known.and_then(|mut t| {
            t.pictures.retain(|angle, _| self.has_angle(*angle));
            (!t.pictures.is_empty()).then_some(t)
        });
        let Some(known) = known else {
            let at = else_at.min(self.frames.len());
            self.insert_shots(at, vec![Pictures::from([(self.view, file.to_owned())]); self.per_picture]);
            return at;
        };
        let at = self.place_of(&known).unwrap_or(else_at.min(self.frames.len()));
        self.insert_shots(at, vec![known.pictures; known.frames.clamp(1, crate::holds::MAX_HOLD)]);
        at
    }

    /// The frame before which a picture that was taken out belongs.
    fn place_of(&self, out: &TakenOut) -> Option<usize> {
        let end_of = |file: &str| {
            let found = self.frames.iter().rposition(|f| f.words.is_none() && f.pictures().values().any(|f| f == file));
            found.filter(|_| !file.is_empty()).map(|i| self.held(i).1 + 1)
        };
        let title = self.frames.iter().rposition(|f| f.words.as_ref().is_some_and(|w| w.id == out.title));
        let mut at = title.filter(|_| out.title != 0).map(|i| i + 1);
        // After the one before it. If that is gone too: after what was taken instead, or after the one
        // before that, and so on.
        let mut after = out.after.as_str();
        for _ in 0..=self.taken_out.len() {
            if at.is_some() {
                break;
            }
            if after.is_empty() {
                at = Some(self.frames.iter().take_while(|f| f.words.is_some()).count());
                break;
            }
            let gone = self.taken_out.iter().find(|t| t.has(after));
            at = end_of(after).or_else(|| gone.and_then(|t| end_of(&t.now)));
            match gone {
                Some(gone) => after = &gone.after,
                None => break,
            }
        }
        let mut at = at?;
        // Behind those that were in front of it, but went before it did, and are back already.
        while let Some(frame) = self.frames.get(at).filter(|f| f.words.is_none())
            && frame.pictures().values().any(|file| self.led_to(file, out))
        {
            at = self.held(at).1 + 1;
        }
        Some(at)
    }

    /// Whether this picture was once in front of that one, with only pictures between that are gone.
    fn led_to(&self, file: &str, out: &TakenOut) -> bool {
        let mut file = file;
        for _ in 0..=self.taken_out.len() {
            let Some(next) = self.taken_out.iter().find(|t| t.has(file)).map(|t| t.before.as_str()) else { return false };
            if out.has(next) {
                return true;
            }
            file = next;
        }
        false
    }

    /// Chooses the part that is shown at a picture; None = no longer there, but on the way.
    pub fn set_part(&mut self, index: usize, part: Option<f32>) {
        if index < self.frames.len() {
            let (first, last) = self.held(index);
            self.frames[first..=last].iter_mut().for_each(|f| f.part = None);
            self.frames[first].part = part;
        }
    }

    pub fn new_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn slot(&self, pos: usize) -> Slot {
        use std::cmp::Ordering::*;
        match pos.cmp(&self.live_at) {
            Less => Slot::Frame(pos),
            Equal => Slot::Live,
            Greater if pos <= self.frames.len() => Slot::Frame(pos - 1),
            Greater => Slot::Empty(self.time_at(pos as i64) as usize),
        }
    }

    /// The time of a timeline position, which may be off either end.
    pub fn time_at(&self, pos: i64) -> i64 {
        // With pictures on both sides of it, the live slot shares its time with the one after it.
        let between = self.live_at < self.frames.len();
        if between && pos > self.live_at as i64 { pos - 1 } else { pos }
    }

    /// Where a time is in the timeline. For that of the live slot, the picture after it if any.
    pub fn pos_at(&self, time: i64) -> i64 {
        let between = self.live_at < self.frames.len();
        if between && time >= self.live_at as i64 { time + 1 } else { time }
    }

    /// The time after everything in the timeline ends. References that never end do not count.
    pub fn end_time(&self) -> usize {
        self.end_with(|_| true)
    }

    fn end_with(&self, counts: impl Fn(&Overlay) -> bool) -> usize {
        let ends = self.overlays.iter().filter(|o| counts(o)).filter_map(|o| o.end(self.fps));
        ends.max().unwrap_or(0).clamp(0, LONGEST).max(self.frames.len() as i64) as usize
    }

    /// The last position in the timeline.
    pub fn last_pos(&self) -> usize {
        let last = self.pos_at(self.end_time() as i64 - 1).max(0) as usize;
        last.max(self.frames.len())
    }

    /// First and last time to play; None when there is nothing.
    pub fn play_span(&self) -> Option<(usize, usize)> {
        if !self.play_all || self.range.is_some() {
            return self.play_range();
        }
        // Words are for pictures, and do not go on without them.
        let shown = |o: &Overlay| o.visible && !o.is_text() && (self.show_overlays || o.in_film());
        Some((0, self.end_with(shown).checked_sub(1)?))
    }

    pub fn pos_of(&self, slot: Slot) -> usize {
        match slot {
            Slot::Live => self.live_at,
            Slot::Frame(i) if i < self.live_at => i,
            Slot::Frame(i) => (i + 1).min(self.frames.len()),
            Slot::Empty(time) => self.pos_at(time as i64) as usize,
        }
    }

    /// The frame number guides and overlays go by. Live counts as the frame about to be taken.
    pub fn time_of(&self, slot: Slot) -> usize {
        match slot {
            Slot::Live => self.live_at,
            Slot::Frame(i) => i,
            Slot::Empty(time) => time,
        }
    }

    /// First and last frame to play; None when there are no frames.
    pub fn play_range(&self) -> Option<(usize, usize)> {
        let last = self.frames.len().checked_sub(1)?;
        let [a, b] = self.range.unwrap_or([0, last]);
        Some((a.min(last), b.clamp(a.min(last), last)))
    }

    /// Adds frames before frame `at`. The live slot and range keep pointing at the same frames,
    /// except that frames added at the live slot go before it. A range that reached the last frame
    /// still does.
    pub fn insert(&mut self, at: usize, files: impl IntoIterator<Item = String>) -> usize {
        self.insert_shots(at, files.into_iter().map(|file| Pictures::from([(0, file)])))
    }

    /// As `insert`, with a picture for each of several angles in every frame.
    pub fn insert_shots(&mut self, at: usize, shots: impl IntoIterator<Item = Pictures>) -> usize {
        let at = at.min(self.frames.len());
        let new: Vec<Frame> = shots.into_iter().map(|shot| Frame::new(self.new_id(), shot)).collect();
        let n = new.len();
        let at_end = at == self.frames.len();
        self.frames.splice(at..at, new);
        if at <= self.live_at {
            self.live_at += n;
        }
        if let Some([a, b]) = &mut self.range {
            if at <= *a {
                *a += n;
            }
            if at <= *b || at_end && at == *b + 1 {
                *b += n;
            }
        }
        n
    }

    /// Puts copies of frames `from..=to` after them.
    pub fn duplicate(&mut self, from: usize, to: usize) -> usize {
        let words: Vec<Option<Words>> = self.frames[from..=to].iter().map(|f| f.words.clone()).collect();
        let copies: Vec<Pictures> = self.frames[from..=to].iter().map(|f| f.pictures()).collect();
        let n = self.insert_shots(to + 1, copies);
        // A copy of a title is another title.
        let mut ids = std::collections::HashMap::new();
        for (i, words) in (to + 1..=to + n).zip(words) {
            self.frames[i].words = words.map(|w| {
                let id = *ids.entry(w.id).or_insert_with(|| self.new_id());
                Words { id, ..w }
            });
        }
        n
    }

    /// Removes frames `from..=to`. Their files stay on disk, so this can be undone.
    pub fn remove(&mut self, from: usize, to: usize) -> usize {
        let to = to.min(self.frames.len().saturating_sub(1));
        if from > to || from >= self.frames.len() {
            return 0;
        }
        let n = to - from + 1;
        self.frames.drain(from..=to);
        // Where a boundary between frames ends up once from..=to is gone.
        let shift = |edge: usize| if edge > to { edge - n } else { edge.min(from) };
        self.live_at = shift(self.live_at);
        if let Some([a, b]) = self.range {
            let (start, end) = (shift(a), shift(b + 1));
            self.range = (start < end).then(|| [start, end - 1]);
        }
        n
    }

    /// Moves frames `from..=to` in front of what is now at timeline position `pos`, which may be
    /// the live slot or the end. The live slot stays between the same other frames.
    /// Returns where the first of them is now, or None if there are no such frames.
    pub fn move_frames(&mut self, from: usize, to: usize, pos: usize) -> Option<usize> {
        if from > to || to >= self.frames.len() {
            return None;
        }
        // The timeline as a list, None being the live slot.
        let mut slots: Vec<Option<Frame>> = self.frames.drain(..).map(Some).collect();
        slots.insert(self.live_at, None);
        let slot_of = |i: usize| if i < self.live_at { i } else { i + 1 };
        let (first, last) = (slot_of(from), slot_of(to));
        let picked = |slot: usize, live: usize| (first..=last).contains(&slot) && slot != live;
        let pos = pos.min(slots.len());
        let before = (0..pos).filter(|s| !picked(*s, self.live_at)).count();
        let (mut moved, mut rest) = (Vec::new(), Vec::new());
        for (slot, item) in slots.into_iter().enumerate() {
            if picked(slot, self.live_at) { moved.push(item) } else { rest.push(item) }
        }
        rest.splice(before..before, moved);
        let live = rest.iter().position(Option::is_none).unwrap_or(0);
        self.frames = rest.into_iter().flatten().collect();
        self.live_at = live;
        Some(if before > live { before - 1 } else { before })
    }

    pub fn guide(&self, id: u64) -> Option<&Guide> {
        self.guides.iter().find(|g| g.id == id)
    }
    pub fn overlay(&self, id: u64) -> Option<&Overlay> {
        self.overlays.iter().find(|o| o.id == id)
    }

    /// Makes values from a file or a script safe to use: finite, in range, ids unique.
    pub fn sanitize(&mut self) {
        self.width = self.width.clamp(16, 16_384);
        self.height = self.height.clamp(16, 16_384);
        self.fps = if self.fps.is_finite() { self.fps.clamp(MIN_FPS, MAX_FPS) } else { 12.0 };
        // Beyond these no picture has any use for it.
        self.shape = self.shape.filter(|[w, h]| *w > 0 && *h > 0 && w.max(h) / w.min(h) < 10 && w.max(h) < &100_000);
        self.shape_at = if self.shape_at.is_finite() { self.shape_at.clamp(0.0, 1.0) } else { 0.5 };
        for part in self.frames.iter_mut().map(|f| &mut f.part) {
            *part = part.filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 1.0));
        }
        self.per_picture = self.per_picture.clamp(1, crate::holds::MAX_PER_PICTURE);
        self.live_at = self.live_at.min(self.frames.len());
        self.range = self.range.filter(|[a, b]| a <= b && *b < self.frames.len());
        let unit = |v: f32, or: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { or };
        self.onion.opacity = unit(self.onion.opacity, 0.45);
        self.onion.falloff = unit(self.onion.falloff, 0.5);
        self.onion.before = self.onion.before.min(20);
        self.onion.after = self.onion.after.min(20);
        self.sanitize_angles();
        self.frames.iter_mut().filter_map(|f| f.words.as_mut()).for_each(Words::sanitize);
        self.taken_out.retain(|t| t.pictures.values().all(|file| crate::store::is_plain(file)));
        for g in &mut self.guides {
            sanitize_guide(g);
        }
        for o in &mut self.overlays {
            sanitize_overlay(o);
        }
        // Far beyond any real one, and well short of overflowing.
        const TOO_BIG: u64 = 1 << 53;
        let ids = || {
            let frames = self.frames.iter().map(|f| f.id);
            frames.chain(self.angles.iter().map(|a| a.id)).chain(self.guides.iter().map(|g| g.id)).chain(self.overlays.iter().map(|o| o.id))
        };
        let used = ids().filter(|id| *id < TOO_BIG).max().unwrap_or(0);
        let mut next = if self.next_id < TOO_BIG { self.next_id.max(used + 1) } else { used + 1 };
        // Angles keep theirs, because frames go by them.
        let mut seen: std::collections::HashSet<u64> = self.angles.iter().map(|a| a.id).collect();
        let all = self
            .frames
            .iter_mut()
            .map(|f| &mut f.id)
            .chain(self.guides.iter_mut().map(|g| &mut g.id))
            .chain(self.overlays.iter_mut().map(|o| &mut o.id));
        for id in all {
            if *id == 0 || *id >= TOO_BIG || !seen.insert(*id) {
                *id = next;
                seen.insert(next);
                next += 1;
            }
        }
        self.next_id = next;
        // Titles from before they had ids, or copied by hand: each run is one of its own.
        let mut seen = std::collections::HashSet::new();
        let mut i = 0;
        while i < self.frames.len() {
            let last = self.held(i).1;
            if let Some(id) = self.frames[i].words.as_ref().map(|w| w.id)
                && (id == 0 || !seen.insert(id))
            {
                let new = self.new_id();
                seen.insert(new);
                self.frames[i..=last].iter_mut().filter_map(|f| f.words.as_mut()).for_each(|w| w.id = new);
            }
            i = last + 1;
        }
        self.untangle();
    }
}

/// Keeps sums of frame numbers from overflowing.
const FAR: i64 = 1_000_000;

pub fn sanitize_guide(g: &mut Guide) {
    g.start = g.start.clamp(-FAR, FAR);
    if let crate::Easing::Custom(c) = &mut g.easing {
        for v in c {
            *v = if v.is_finite() { v.clamp(-10.0, 10.0) } else { 0.5 };
        }
    }
    g.ticks = g.ticks.clamp(2, crate::guide::MAX_TICKS);
    g.tick_length = if g.tick_length.is_finite() { g.tick_length.clamp(0.0, 2.0) } else { 0.05 };
    g.anchors.retain(|a| [a.p, a.h_in, a.h_out].iter().all(|p| p.x.abs() < 100.0 && p.y.abs() < 100.0));
}

pub fn sanitize_overlay(o: &mut Overlay) {
    use crate::Timing;
    if o.is_text() {
        o.words.get_or_insert_default().sanitize();
        (o.count, o.looped) = (1, true);
        o.length = Some(o.length.unwrap_or(24));
    } else {
        o.words = None;
    }
    o.start = o.start.clamp(-FAR, FAR);
    o.count = o.count.min(10_000_000);
    let or = |v: f32, or: f32| if v.is_finite() { v } else { or };
    o.opacity = or(o.opacity, 0.5).clamp(0.0, 1.0);
    o.volume = or(o.volume, 1.0).clamp(0.0, 1.0);
    o.rotation = or(o.rotation, 0.0) % 360.0;
    o.scale = crate::pt::pt(or(o.scale.x, 1.0).clamp(0.02, 50.0), or(o.scale.y, 1.0).clamp(0.02, 50.0));
    o.center = crate::pt::pt(or(o.center.x, 0.5).clamp(-20.0, 20.0), or(o.center.y, 0.5).clamp(-20.0, 20.0));
    o.fps = if o.fps.is_finite() { o.fps.clamp(0.1, 1000.0) } else { 24.0 };
    o.length = o.length.map(|l| l.clamp(1, FAR));
    if !o.looped {
        (o.length, o.loop_from) = (None, 0.0);
    }
    for v in [&mut o.source_in, &mut o.source_out, &mut o.loop_from] {
        *v = if v.is_finite() { v.max(0.0) } else { 0.0 };
    }
    let rate = |v: f64| if v.is_finite() { v.clamp(0.001, 1000.0) } else { 1.0 };
    o.timing = match o.timing {
        Timing::RealTime { speed } => Timing::RealTime { speed: rate(speed) },
        Timing::PerFrame { step } => Timing::PerFrame { step: rate(step) },
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(n: usize) -> Project {
        let mut p = Project::default();
        p.insert(0, (0..n).map(|i| i.to_string()));
        p
    }
    fn files(p: &Project) -> String {
        p.frames.iter().map(|f| f.file.as_str()).collect()
    }

    #[test]
    fn slots_and_positions_agree() {
        let mut p = project(4);
        for live_at in 0..=4 {
            p.live_at = live_at;
            for pos in 0..=4 {
                assert_eq!(p.pos_of(p.slot(pos)), pos, "live {live_at} pos {pos}");
            }
            assert_eq!(p.slot(live_at), Slot::Live);
        }
        p.live_at = 1;
        assert_eq!([0, 1, 2, 3, 4, 99].map(|i| p.slot(i)), {
            use Slot::*;
            [Frame(0), Live, Frame(1), Frame(2), Frame(3), Empty(98)]
        });
    }

    #[test]
    fn times_and_positions_agree() {
        let mut p = project(4);
        for live_at in 0..=4 {
            p.live_at = live_at;
            for time in 0..9 {
                let pos = p.pos_at(time);
                assert_eq!(p.time_at(pos), time, "live {live_at} time {time}");
                assert_eq!(p.time_of(p.slot(pos as usize)), time as usize);
                assert_eq!(p.pos_of(p.slot(pos as usize)), pos as usize);
            }
            assert_eq!(p.time_at(live_at as i64), live_at as i64);
        }
    }

    #[test]
    fn what_plays() {
        let clip = Overlay { count: 24, fps: 24.0, start: 2, ..Default::default() };
        let still = Overlay { count: 1, looped: true, ..Default::default() };
        let mut p = project(5);
        p.overlays = vec![still.clone(), clip.clone()];
        assert_eq!((p.play_span(), p.last_pos()), (Some((0, 13)), 13));
        p.live_at = 1;
        assert_eq!(p.last_pos(), 14);
        p.play_all = false;
        assert_eq!(p.play_span(), Some((0, 4)));
        p.play_all = true;
        p.range = Some([1, 3]);
        assert_eq!(p.play_span(), Some((1, 3)));
        p.range = None;
        p.overlays[1].visible = false;
        assert_eq!(p.play_span(), Some((0, 4)));
        // Without pictures the reference still plays, a still by itself does not.
        let mut p = Project { overlays: vec![clip], ..project(0) };
        assert_eq!(p.play_span(), Some((0, 13)));
        p.overlays = vec![still];
        assert_eq!((p.play_span(), p.last_pos()), (None, 0));
    }

    #[test]
    fn taking_pictures_in_the_middle_keeps_going_there() {
        let mut p = project(4);
        p.live_at = 2;
        p.insert(p.live_at, ["a".into()]);
        p.insert(p.live_at, ["b".into()]);
        assert_eq!(files(&p), "01ab23");
        assert_eq!(p.live_at, 4);
    }

    #[test]
    fn range_follows_its_frames() {
        let mut p = project(6);
        p.range = Some([2, 4]);
        p.insert(0, ["x".into()]);
        assert_eq!(p.range, Some([3, 5]));
        p.insert(4, ["y".into()]);
        assert_eq!(p.range, Some([3, 6]));
        p.remove(0, 3);
        assert_eq!(p.range, Some([0, 2]));
        p.remove(0, 2);
        assert_eq!(p.range, None);
    }

    #[test]
    fn remove_moves_the_live_slot() {
        let mut p = project(6);
        assert_eq!(p.remove(1, 2), 2);
        assert_eq!((files(&p).as_str(), p.live_at), ("0345", 4));
        p.live_at = 1;
        p.remove(0, 99);
        assert_eq!((p.frames.len(), p.live_at), (0, 0));
        assert_eq!(p.remove(0, 0), 0);
    }

    #[test]
    fn frames_move_where_asked_and_live_keeps_its_place() {
        // The timeline with the live slot as "-".
        fn moved(live_at: usize, from: usize, to: usize, pos: usize) -> (String, Option<usize>) {
            let mut p = project(5);
            p.live_at = live_at;
            let first = p.move_frames(from, to, pos);
            let mut s = files(&p);
            s.insert(p.live_at, '-');
            (s, first)
        }
        let ok = |s: &str, first| (s.to_owned(), Some(first));
        assert_eq!(moved(5, 0, 0, 4), ok("12304-", 3));
        assert_eq!(moved(5, 4, 4, 0), ok("40123-", 0));
        assert_eq!(moved(5, 0, 1, 5), ok("23401-", 3));
        // Around a live slot in the middle: 01-234.
        assert_eq!(moved(2, 3, 3, 1), ok("031-24", 1));
        assert_eq!(moved(2, 2, 2, 2), ok("012-34", 2));
        assert_eq!(moved(2, 1, 1, 3), ok("0-1234", 1));
        assert_eq!(moved(2, 0, 0, 6), ok("1-2340", 4));
        // A block with the live slot inside it.
        assert_eq!(moved(2, 1, 2, 6), ok("0-3412", 3));
        // Onto itself changes nothing.
        assert_eq!(moved(5, 1, 3, 2), ok("01234-", 1));
        assert_eq!(moved(5, 3, 9, 0), ("01234-".into(), None));
    }

    #[test]
    fn a_range_to_the_end_takes_in_new_pictures() {
        let mut p = project(4);
        p.range = Some([1, 3]);
        p.insert(4, ["a".into()]);
        assert_eq!(p.range, Some([1, 4]));
        p.range = Some([1, 2]);
        p.insert(5, ["b".into()]);
        assert_eq!(p.range, Some([1, 2]));
    }

    #[test]
    fn extreme_numbers_are_tamed() {
        let mut p = project(1);
        p.next_id = u64::MAX;
        p.frames[0].id = u64::MAX;
        p.range = Some([0, usize::MAX]);
        p.guides.push(Guide {
            start: i64::MIN,
            easing: crate::Easing::Custom([f32::INFINITY, 0.0, 1.0, 1.0]),
            ..Default::default()
        });
        p.overlays.push(Overlay { start: i64::MAX, count: usize::MAX, ..Default::default() });
        p.sanitize();
        assert!(p.next_id < 10 && p.range.is_none());
        assert_eq!(p.guides[0].tick_for(3), None);
        assert_eq!(p.overlays[0].source_index(3, 12.0), None);
        assert!(p.last_pos() <= 100_000);
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }

    #[test]
    fn play_range_is_always_valid() {
        assert_eq!(project(0).play_range(), None);
        let mut p = project(3);
        assert_eq!(p.play_range(), Some((0, 2)));
        p.range = Some([5, 9]);
        assert_eq!(p.play_range(), Some((2, 2)));
    }

    #[test]
    fn the_film_is_the_largest_part_of_its_shape() {
        let mut p = Project { width: 1920, height: 1080, ..Default::default() };
        let mut size = |shape| {
            p.shape = shape;
            p.sanitize();
            p.film_size(0)
        };
        assert_eq!(size(None), (1920, 1080));
        assert_eq!(size(Some([9, 16])), (608, 1080));
        assert_eq!(size(Some([1, 1])), (1080, 1080));
        assert_eq!(size(Some([4, 3])), (1440, 1080));
        assert_eq!(size(Some([21, 9])), (1920, 823));
        assert_eq!(size(Some([16, 9])), (1920, 1080));
        assert_eq!(size(Some([0, 9])), (1920, 1080));
        assert_eq!(size(Some([1, 5000])), (1920, 1080));
    }

    #[test]
    fn the_part_that_is_shown_glides_between_the_chosen_ones() {
        let mut p = project(10);
        p.shape_at = 0.3;
        p.set_part(2, Some(0.0));
        p.set_part(6, Some(1.0));
        assert_eq!(p.part_at(4), 0.3, "it does not move until it is told to");
        p.shape_moves = true;
        assert_eq!([0, 2, 3, 4, 6, 9, 10].map(|i| p.part_at(i)), [0.0, 0.0, 0.25, 0.5, 1.0, 1.0, 1.0]);
        // It belongs to its picture, however long that is held and wherever it goes.
        p.hold(6, 3);
        assert_eq!((p.part_at(8), p.frames.iter().filter(|f| f.part.is_some()).count()), (1.0, 2));
        p.set_part(7, None);
        assert_eq!(p.part_at(9), 0.0);
        p.set_part(2, None);
        assert_eq!(p.part_at(9), 0.3);
        p.frames[1].part = Some(f32::NAN);
        p.sanitize();
        assert_eq!((p.part_at(1), project(0).part_at(5)), (0.3, 0.5));
    }

    #[test]
    fn pictures_go_back_where_they_were() {
        let mut p = project(6);
        p.hold(2, 3);
        // 0 1 2 2 2 3 4 5
        p.note_taken_out(0, 4);
        p.remove(0, 4);
        assert_eq!((files(&p).as_str(), p.put_back("0", 9)), ("345", 0));
        assert_eq!((p.put_back("2", 9), files(&p).as_str()), (1, "0222345"), "1 is not there, but 0 is");
        assert_eq!((p.put_back("1", 9), files(&p).as_str()), (1, "01222345"));
        assert_eq!((p.put_back("x", 99), p.live_at), (8, 9));
    }

    #[test]
    fn neighbours_go_back_in_their_order() {
        // One after the other, as Delete pressed again and again does.
        for order in [[1, 2, 3], [3, 2, 1], [2, 1, 3], [3, 1, 2], [1, 3, 2], [2, 3, 1]] {
            for gone in [[1, 1, 1], [3, 2, 1], [2, 1, 1]] {
                let mut p = project(5);
                for i in gone {
                    p.note_taken_out(i, i);
                    p.remove(i, i);
                }
                assert_eq!(files(&p), "04");
                for file in order {
                    p.put_back(&file.to_string(), 0);
                }
                assert_eq!(files(&p), "01234", "{gone:?} {order:?}");
            }
        }
    }

    #[test]
    fn a_picture_goes_back_after_what_was_taken_instead_and_after_undo() {
        let mut p = project(3);
        p.note_taken_out(2, 2);
        p.remove(2, 2);
        p.retaken(1, Pictures::from([(p.view, "x".to_owned())]));
        let before = p.clone();
        assert_eq!((p.put_back("2", 0), files(&p).as_str()), (2, "0x2"));
        p.frames = before.frames;
        assert_eq!((p.put_back("2", 0), files(&p).as_str()), (2, "0x2"), "again after an undo");
    }

    #[test]
    fn the_first_picture_of_a_scene_goes_back_behind_its_title() {
        let mut p = project(4);
        let words = crate::Words { text: "Two".into(), card: Some([0; 3]), ..Default::default() };
        p.add_card(2, words, "card.png", 3, false);
        for _ in 0..2 {
            p.note_taken_out(5, 5);
            p.remove(5, 5);
        }
        assert_eq!((p.put_back("2", 0), p.put_back("3", 0)), (5, 6));
    }

    #[test]
    fn sanitize_repairs_bad_input() {
        let mut p = project(2);
        p.fps = f64::NAN;
        p.live_at = 40;
        p.range = Some([1, 9]);
        p.frames[1].id = p.frames[0].id;
        p.guides.push(Guide { ticks: 0, ..Default::default() });
        p.overlays.push(Overlay { opacity: f32::INFINITY, ..Default::default() });
        p.next_id = 0;
        p.sanitize();
        assert_eq!((p.fps, p.live_at, p.range), (12.0, 2, None));
        let mut ids =
            [p.frames[0].id, p.frames[1].id, p.guides[0].id, p.overlays[0].id, p.next_id].to_vec();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 5);
        assert_eq!(p.overlays[0].opacity, 0.5);
    }
}
