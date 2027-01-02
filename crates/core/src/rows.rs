//! Layers. Each is a row of the timeline and holds one clip, or the parts of one that was cut and
//! others like it. Clips in one row never overlap. The top one is in front.

use crate::{Overlay, Project};

type Span = (i64, Option<i64>);

fn overlap((a, a_end): Span, (b, b_end): Span) -> bool {
    a < b_end.unwrap_or(i64::MAX) && b < a_end.unwrap_or(i64::MAX)
}

/// Where a clip would land.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub start: i64,
    pub row: usize,
    /// In a new row in front of that one, rather than in it.
    pub new_row: bool,
}

impl Project {
    fn span(&self, o: &Overlay) -> Span {
        (o.start, o.end(self.fps))
    }

    pub fn rows(&self) -> usize {
        self.overlays.iter().map(|o| o.row + 1).max().unwrap_or(0)
    }

    /// From the front of the picture to the back.
    pub fn front_first(&self) -> Vec<&Overlay> {
        let mut clips: Vec<&Overlay> = self.overlays.iter().collect();
        clips.sort_by_key(|o| (o.row, o.start));
        clips
    }

    fn others(&self, id: u64, row: usize) -> impl Iterator<Item = &Overlay> {
        self.overlays.iter().filter(move |o| o.row == row && o.id != id)
    }

    fn is_free(&self, id: u64, row: usize, span: Span) -> bool {
        !self.others(id, row).any(|o| overlap(self.span(o), span))
    }

    /// Where clip `id` lands when dropped at `start` in `row`, which may be one past the last.
    /// In its own row it goes to the nearest free place. In another it joins if it fits, and
    /// otherwise gets a row to itself on the far side, so that rows can change places.
    pub fn place(&self, id: u64, start: i64, row: usize) -> Option<Place> {
        let clip = self.overlay(id)?;
        let length = clip.duration(self.fps);
        // At least one frame of it stays in the film.
        let start = start.max(length.map_or(0, |l| 1 - l));
        let span = |start: i64| (start, length.map(|l| start + l));
        if row != clip.row {
            // Sounds and pictures look too different to share a row.
            let alike = self.others(id, row).all(|o| o.kind == clip.kind);
            if row < self.rows() && alike && self.is_free(id, row, span(start)) {
                return Some(Place { start, row, new_row: false });
            }
            let alone_at_the_end = row >= self.rows()
                && clip.row + 1 == self.rows()
                && self.others(id, clip.row).next().is_none();
            if !alone_at_the_end {
                let row = if row > clip.row { (row + 1).min(self.rows()) } else { row };
                return Some(Place { start, row, new_row: true });
            }
        }
        let edges = self.others(id, clip.row).flat_map(|o| {
            let (from, to) = self.span(o);
            [to, length.map(|l| from - l)]
        });
        let start = edges
            .flatten()
            .chain([start])
            .filter(|s| length.is_none_or(|l| s + l > 0) && self.is_free(id, clip.row, span(*s)))
            .min_by_key(|s| (s - start).abs())
            .unwrap_or(clip.start);
        Some(Place { start, row: clip.row, new_row: false })
    }

    pub fn move_overlay(&mut self, id: u64, place: Place) {
        if place.new_row {
            self.overlays.iter_mut().filter(|o| o.row >= place.row).for_each(|o| o.row += 1);
        }
        // A whole layer is in the film, or none of it.
        let export = self.others(id, place.row).next().filter(|_| !place.new_row).map(|o| o.in_film());
        if let Some(clip) = self.overlays.iter_mut().find(|o| o.id == id) {
            (clip.start, clip.row) = (place.start, place.row);
            export.into_iter().for_each(|on| clip.set_in_film(on));
        }
        self.close_rows();
    }

    /// Clip `id` with its ends moved, as far as its source and its neighbours allow.
    pub fn trimmed(&self, id: u64, start: Option<i64>, end: Option<i64>) -> Option<Overlay> {
        let mut clip = self.overlay(id)?.clone();
        let (from, _) = self.span(&clip);
        let spans = || self.others(id, clip.row).map(|o| self.span(o));
        let before = spans().filter(|s| s.0 < from).filter_map(|s| s.1).max();
        let after = spans().filter(|s| s.0 > from).map(|s| s.0).min();
        let start = start.map(|s| s.max(before.unwrap_or(i64::MIN)));
        let end = end.map(|e| e.min(after.unwrap_or(i64::MAX)));
        clip.trim(start, end, self.fps);
        Some(clip)
    }

    /// Cuts clip `id` at project frame `at`. Returns the id of the part from there on.
    pub fn cut_overlay(&mut self, id: u64, at: i64) -> Option<u64> {
        let fps = self.fps;
        let i = self.overlays.iter().position(|o| o.id == id)?;
        let mut rest = self.overlays[i].cut(at, fps)?;
        rest.id = self.new_id();
        rest.name = self.free_name(&rest.name);
        let new = rest.id;
        self.overlays.insert(i + 1, rest);
        Some(new)
    }

    /// `Dance` becomes `Dance 2`, and `Dance 2` becomes `Dance 3`.
    fn free_name(&self, name: &str) -> String {
        let stem = name.rsplit_once(' ').filter(|(_, n)| n.parse::<u32>().is_ok()).map_or(name, |(stem, _)| stem);
        (2..)
            .map(|n| format!("{stem} {n}"))
            .find(|name| !self.overlays.iter().any(|o| o.name == *name))
            .unwrap_or_default()
    }

    /// Puts a new clip in a row of its own: a sound under everything, the others in front.
    pub fn add_overlay(&mut self, clip: Overlay) {
        if clip.is_sound() {
            let row = self.rows();
            return self.overlays.push(Overlay { row, ..clip });
        }
        self.overlays.iter_mut().for_each(|o| o.row += 1);
        self.overlays.push(Overlay { row: 0, ..clip });
    }

    /// Adds the same clip again in a row of its own, in front of it. Returns its id.
    pub fn duplicate_overlay(&mut self, id: u64) -> Option<u64> {
        let mut copy = self.overlay(id)?.clone();
        copy.id = self.new_id();
        copy.name = self.free_name(&copy.name);
        let new = copy.id;
        self.overlays.iter_mut().filter(|o| o.row >= copy.row).for_each(|o| o.row += 1);
        self.overlays.push(copy);
        Some(new)
    }

    /// Moves a whole layer to where another one is, which makes room.
    pub fn move_row(&mut self, from: usize, to: usize) {
        for o in &mut self.overlays {
            o.row = match o.row {
                row if row == from => to,
                row if from < to && (from..=to).contains(&row) => row - 1,
                row if to < from && (to..=from).contains(&row) => row + 1,
                row => row,
            };
        }
    }

    /// What followed it stays where it is at this time.
    pub fn delete_overlay(&mut self, id: u64, time: i64) {
        for child in self.children(id) {
            let next = self.overlay(id).and_then(|o| o.parent);
            self.set_parent(child, next, time);
        }
        self.overlays.retain(|o| o.id != id);
        self.close_rows();
    }

    /// Replaces a clip with one that differs in anything but the part of the source it uses.
    pub fn put_overlay(&mut self, mut clip: Overlay) {
        let Some(i) = self.overlays.iter().position(|o| o.id == clip.id) else { return };
        let old = self.overlays[i].clone();
        clip.row = old.row;
        if clip.looped && !old.looped {
            // Up to the next one in its row, if there is one.
            let next = self.others(clip.id, clip.row).map(|o| o.start).filter(|s| *s > old.start).min();
            clip.length = next.map(|next| next - old.start);
        }
        if clip.start != old.start {
            let wanted = clip.start;
            clip.start = old.start;
            self.reflowing(|p| p.overlays[i] = clip);
            if let Some(place) = self.place(old.id, wanted, old.row) {
                self.move_overlay(old.id, place);
            }
        } else {
            self.reflowing(|p| p.overlays[i] = clip);
        }
    }

    pub fn set_fps(&mut self, fps: f64) {
        self.reflowing(|p| p.fps = fps);
    }

    /// Makes a change that may alter how long clips last. Clips that followed right after another
    /// still do, and none ends up on top of another.
    pub(crate) fn reflowing(&mut self, change: impl FnOnce(&mut Project)) {
        let mut before: Vec<(usize, Span, u64)> =
            self.overlays.iter().map(|o| (o.row, self.span(o), o.id)).collect();
        before.sort();
        change(self);
        let fps = self.fps;
        let mut last: Option<(usize, Option<i64>, Option<i64>)> = None;
        for (row, (start, end), id) in before {
            let Some(clip) = self.overlays.iter_mut().find(|o| o.id == id) else { continue };
            if let Some((last_row, old_end, Some(new_end))) = last
                && last_row == row
                && (old_end == Some(start) || clip.start < new_end)
            {
                clip.start = new_end;
            }
            last = Some((row, end, clip.end(fps)));
        }
        self.untangle();
    }

    /// Gives clips that overlap others in their row one of their own, later ones in front.
    pub fn untangle(&mut self) {
        // From a file these may be anything; what counts is their order.
        self.close_rows();
        for i in 1..self.overlays.len() {
            let span = self.span(&self.overlays[i]);
            let row = self.overlays[i].row;
            if self.overlays[..i].iter().any(|o| o.row == row && overlap(self.span(o), span)) {
                self.overlays.iter_mut().for_each(|o| o.row += 1);
                self.overlays[i].row = 0;
            }
        }
        self.close_rows();
    }

    /// Leaves no row empty.
    pub(crate) fn close_rows(&mut self) {
        let mut used: Vec<usize> = self.overlays.iter().map(|o| o.row).collect();
        used.sort_unstable();
        used.dedup();
        for o in &mut self.overlays {
            o.row = used.partition_point(|row| *row < o.row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Timing;

    /// Clips of `(row, start, length)` at 12 fps, with ids from 1.
    fn project(clips: &[(usize, i64, usize)]) -> Project {
        let mut p = Project { fps: 12.0, ..Default::default() };
        for &(row, start, count) in clips {
            let id = p.new_id();
            p.overlays.push(Overlay { id, row, start, count, fps: 12.0, name: "Clip".into(), ..Default::default() });
        }
        p
    }
    /// `(id, row, start, end)`, front first.
    fn layout(p: &Project) -> Vec<(u64, usize, i64, i64)> {
        p.front_first().iter().map(|o| (o.id, o.row, o.start, o.end(p.fps).unwrap_or(-1))).collect()
    }
    fn drop_at(p: &mut Project, id: u64, start: i64, row: usize) -> Vec<(u64, usize, i64, i64)> {
        let place = p.place(id, start, row).unwrap();
        p.move_overlay(id, place);
        layout(p)
    }

    #[test]
    fn in_its_row_a_clip_goes_to_the_nearest_gap() {
        let p = project(&[(0, 0, 10), (0, 20, 10), (0, 34, 4)]);
        let at = |id, start| p.place(id, start, 0).unwrap().start;
        assert_eq!(at(3, 12), 12);
        assert_eq!(at(3, 8), 10);
        assert_eq!(at(3, 18), 16);
        assert_eq!(at(3, 26), 30);
        assert_eq!(at(1, 1), 1);
        assert_eq!(at(1, 14), 10);
        // Partly before the film is fine, all of it is not.
        assert_eq!(at(1, -4), -4);
        assert_eq!(at(1, -40), -9);
    }

    #[test]
    fn between_rows_it_joins_or_gets_its_own() {
        let start = [(0, 0, 10), (1, 0, 10), (1, 20, 5)];
        assert_eq!(drop_at(&mut project(&start), 1, 10, 1), [(2, 0, 0, 10), (1, 0, 10, 20), (3, 0, 20, 25)]);
        // No room: it goes behind them, so the two rows change places.
        let swapped = [(2, 0, 0, 10), (3, 0, 20, 25), (1, 1, 5, 15)];
        assert_eq!(drop_at(&mut project(&start), 1, 5, 1), swapped);
        // The other way, one of two leaves for a row in front.
        assert_eq!(drop_at(&mut project(&start), 3, 3, 0), [(3, 0, 3, 8), (1, 1, 0, 10), (2, 2, 0, 10)]);
        // Below the last row is a new one, unless it was alone there already.
        assert_eq!(drop_at(&mut project(&start), 3, 20, 2), [(1, 0, 0, 10), (2, 1, 0, 10), (3, 2, 20, 25)]);
        let mut p = project(&[(0, 0, 10), (1, 0, 10)]);
        assert_eq!(drop_at(&mut p, 2, 4, 2), [(1, 0, 0, 10), (2, 1, 4, 14)]);
    }

    #[test]
    fn trimming_stops_at_the_neighbours() {
        let mut p = project(&[(0, 0, 30)]);
        let second = p.cut_overlay(1, 10).unwrap();
        let third = p.cut_overlay(second, 20).unwrap();
        assert_eq!(p.overlays.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Clip", "Clip 2", "Clip 3"]);
        let span = |o: Option<Overlay>| o.map(|o| (o.start, o.end(12.0).unwrap())).unwrap();
        assert_eq!(span(p.trimmed(second, Some(2), Some(28))), (10, 20));
        assert_eq!(span(p.trimmed(second, Some(13), Some(17))), (13, 17));
        p.delete_overlay(third, 0);
        assert_eq!(span(p.trimmed(second, None, Some(28))), (10, 28));
        assert_eq!(p.cut_overlay(second, 10), None);
    }

    #[test]
    fn cut_clips_stay_together_when_speeds_change() {
        let mut p = project(&[(0, 5, 24), (0, 40, 6)]);
        let rest = p.cut_overlay(1, 15).unwrap();
        let before = layout(&p);
        p.set_fps(24.0);
        assert_eq!(layout(&p), [(1, 0, 5, 25), (rest, 0, 25, 53), (2, 0, 53, 65)]);
        p.set_fps(12.0);
        assert_eq!(layout(&p)[..2], before[..2]);

        // Half speed for the first part pushes the second along, and back.
        let mut p = project(&[(0, 0, 20)]);
        let rest = p.cut_overlay(1, 10).unwrap();
        let slow = Overlay { timing: Timing::RealTime { speed: 0.5 }, ..p.overlays[0].clone() };
        let normal = p.overlays[0].clone();
        p.put_overlay(slow);
        assert_eq!(layout(&p), [(1, 0, 0, 20), (rest, 0, 20, 30)]);
        p.put_overlay(normal);
        assert_eq!(layout(&p), [(1, 0, 0, 10), (rest, 0, 10, 20)]);
    }

    #[test]
    fn looping_fills_the_gap_and_typing_a_start_keeps_clips_apart() {
        let mut p = project(&[(0, 0, 4), (0, 10, 5)]);
        p.put_overlay(Overlay { looped: true, ..p.overlays[0].clone() });
        assert_eq!(layout(&p), [(1, 0, 0, 10), (2, 0, 10, 15)]);
        p.put_overlay(Overlay { looped: true, ..p.overlays[1].clone() });
        assert_eq!(layout(&p), [(1, 0, 0, 10), (2, 0, 10, -1)]);
        p.put_overlay(Overlay { start: 6, ..p.overlays[1].clone() });
        assert_eq!(layout(&p), [(1, 0, 0, 10), (2, 0, 10, -1)]);
    }

    #[test]
    fn projects_from_before_rows_get_them() {
        let mut p = project(&[(0, 0, 10), (0, 5, 10), (0, 30, 10), (900, 0, 3)]);
        p.sanitize();
        assert_eq!(layout(&p), [(2, 0, 5, 15), (1, 1, 0, 10), (3, 1, 30, 40), (4, 2, 0, 3)]);
        p.delete_overlay(2, 0);
        assert_eq!(p.rows(), 2);
        let id = p.new_id();
        p.add_overlay(Overlay { id, count: 5, fps: 12.0, ..Default::default() });
        assert_eq!((p.front_first()[0].id, p.rows()), (id, 3));
    }

    #[test]
    fn whole_layers_change_places() {
        let start = [(0, 0, 5), (1, 0, 5), (1, 9, 5), (2, 0, 5)];
        let after = |from, to| {
            let mut p = project(&start);
            p.move_row(from, to);
            p.front_first().iter().map(|o| o.id).collect::<Vec<_>>()
        };
        assert_eq!((after(1, 0), after(0, 2), after(2, 0), after(1, 1)), (vec![2, 3, 1, 4], vec![2, 3, 4, 1], vec![4, 1, 2, 3], vec![1, 2, 3, 4]));
    }

    #[test]
    fn a_path_is_stretched_but_not_cut() {
        let mut p = Project { fps: 12.0, ..Default::default() };
        p.add_overlay(Overlay { id: 1, kind: crate::Kind::Path, start: 4, path: Some(crate::MotionPath { ticks: 10, ..Default::default() }), ..Default::default() });
        let span = |o: &Overlay| (o.start, o.end(12.0).unwrap(), o.path.as_ref().unwrap().ticks);
        assert_eq!([3, 4, 13, 14].map(|at| p.overlays[0].tick_for(at)), [None, Some(0), Some(9), None]);
        assert_eq!(span(&p.trimmed(1, None, Some(20)).unwrap()), (4, 20, 16));
        assert_eq!(span(&p.trimmed(1, Some(8), None).unwrap()), (8, 14, 6));
        assert_eq!(span(&p.trimmed(1, Some(99), None).unwrap()), (12, 14, 2));
        assert_eq!(p.cut_overlay(1, 8), None);
        p.set_fps(24.0);
        assert_eq!(span(&p.overlays[0]), (4, 14, 10), "it goes by frames");
    }

    #[test]
    fn sounds_keep_to_their_own_rows() {
        let mut p = project(&[(0, 0, 5)]);
        let id = p.new_id();
        p.add_overlay(Overlay { id, kind: crate::Kind::Sound, count: 100, fps: 100.0, ..Default::default() });
        assert_eq!(p.overlay(id).unwrap().row, 1);
        // There is room next to the picture, but it gets a row above it instead.
        assert_eq!(drop_at(&mut p, id, 20, 0), [(id, 0, 20, 32), (1, 1, 0, 5)]);
    }
}
