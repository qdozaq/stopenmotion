//! Pictures that stay up for more than one frame: a pause on a pose, or filming "on twos".
//!
//! A held picture is a run of neighbouring frames that share their files. Nothing else marks it,
//! so all that works on frames works on held pictures too, and older versions can open them.

use crate::{Project, Slot};

/// Far longer than anyone wants to look at one picture.
pub const MAX_HOLD: usize = 600;
/// For how many frames a new picture may be up by itself.
pub const MAX_PER_PICTURE: usize = 12;

impl Project {
    /// Whether two frames show the same picture from every angle.
    pub fn same_picture(&self, a: usize, b: usize) -> bool {
        let [Some(a), Some(b)] = [a, b].map(|i| self.frames.get(i)) else { return false };
        a.file == b.file && a.angles == b.angles && a.words == b.words
    }

    /// First and last frame of the picture that is up at a frame. The live slot ends a run:
    /// whoever films between two frames has taken them apart.
    pub fn held(&self, index: usize) -> (usize, usize) {
        let joined = |i: usize| i != self.live_at && self.same_picture(i - 1, i);
        let (mut first, mut last) = (index, index);
        while first > 0 && joined(first) {
            first -= 1;
        }
        while last + 1 < self.frames.len() && joined(last + 1) {
            last += 1;
        }
        (first, last)
    }

    /// Keeps the picture at `index` up for `frames` frames. What comes after it moves along; the
    /// play range keeps its first and last picture. Returns how long it is up now.
    pub fn hold(&mut self, index: usize, frames: usize) -> usize {
        if index >= self.frames.len() {
            return 0;
        }
        let (first, last) = self.held(index);
        let (now, wanted) = (last - first + 1, frames.clamp(1, MAX_HOLD));
        if wanted < now {
            self.remove(first + wanted, last);
        } else if wanted > now {
            let range = self.range;
            let more = wanted - now;
            let (copies, words) = (vec![self.frames[last].pictures(); more], self.frames[last].words.clone());
            self.insert_shots(last + 1, copies);
            self.frames[last + 1..=last + more].iter_mut().for_each(|f| f.words = words.clone());
            let moved = |end: usize, by: bool| if by { end + more } else { end };
            self.range = range.map(|[a, b]| [moved(a, a > last), moved(b, b >= last)]);
        }
        wanted
    }

    /// Puts another picture in the place of the one at a frame, for as long as that is held.
    pub fn replace(&mut self, index: usize, pictures: crate::Pictures) {
        let (first, last) = self.held(index);
        for frame in &mut self.frames[first..=last] {
            let (id, pin, part) = (frame.id, frame.pin.take(), frame.part);
            *frame = crate::Frame { pin, part, ..crate::Frame::new(id, pictures.clone()) };
        }
    }

    /// The frame before the live slot, or the one the playhead is on.
    pub fn frame_near(&self, slot: Slot) -> Option<usize> {
        match slot {
            Slot::Frame(i) => Some(i),
            Slot::Live => self.live_at.checked_sub(1),
            Slot::Empty(_) => self.frames.len().checked_sub(1),
        }
    }

    /// Marks the picture at a frame, or removes the mark. It is kept with its first frame.
    pub fn pin(&mut self, index: usize, note: Option<String>) {
        if index < self.frames.len() {
            let (first, last) = self.held(index);
            self.frames[first..=last].iter_mut().for_each(|f| f.pin = None);
            self.frames[first].pin = note;
        }
    }

    /// The next pinned picture after a frame, going round at the end.
    pub fn next_pin(&self, after: Option<usize>) -> Option<usize> {
        let pinned = |i: &usize| self.frames[*i].pin.is_some();
        let from = after.map_or(0, |i| self.held(i.min(self.frames.len().saturating_sub(1))).1 + 1).min(self.frames.len());
        (from..self.frames.len()).chain(0..from).find(pinned)
    }

    /// How many different pictures there are, counting one that comes back later again. Titles are
    /// not pictures.
    pub fn picture_count(&self) -> usize {
        self.pictures_before(self.frames.len())
    }

    /// How many of them begin in front of a frame.
    pub fn pictures_before(&self, index: usize) -> usize {
        let begins = |i: &usize| self.frames[*i].words.is_none() && (*i == 0 || !self.same_picture(i - 1, *i));
        (0..index.min(self.frames.len())).filter(begins).count()
    }

    /// Keeps every picture up for this many frames. Titles stay as they are.
    pub fn hold_all(&mut self, frames: usize) {
        let mut i = 0;
        while i < self.frames.len() {
            i = if self.frames[i].words.is_some() { self.held(i).1 + 1 } else { self.held(i).0 + self.hold(i, frames) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &str) -> Project {
        let mut p = Project::default();
        p.insert(0, files.chars().map(String::from));
        p
    }
    fn files(p: &Project) -> String {
        p.frames.iter().map(|f| f.file.as_str()).collect()
    }

    #[test]
    fn a_picture_is_held_and_let_go() {
        let mut p = project("abc");
        assert_eq!(p.hold(1, 4), 4);
        assert_eq!((files(&p).as_str(), p.live_at, p.held(3)), ("abbbbc", 6, (1, 4)));
        // From any of its frames.
        assert_eq!(p.hold(3, 2), 2);
        assert_eq!((files(&p).as_str(), p.live_at), ("abbc", 4));
        assert_eq!((p.hold(1, 0), p.hold(9, 3)), (1, 0));
        assert_eq!((files(&p).as_str(), p.picture_count()), ("abc", 3));
        let ids: std::collections::HashSet<u64> = p.frames.iter().map(|f| f.id).collect();
        assert_eq!(ids.len(), 3);
    }

    #[test]
    fn the_range_keeps_its_pictures() {
        let range = |range, index, frames| {
            let mut p = project("abcd");
            p.range = Some(range);
            p.hold(index, frames);
            p.range.unwrap()
        };
        assert_eq!(range([1, 2], 0, 3), [3, 4]);
        assert_eq!(range([1, 2], 1, 3), [1, 4]);
        assert_eq!(range([1, 2], 2, 3), [1, 4]);
        assert_eq!(range([1, 2], 3, 3), [1, 2]);
        assert_eq!(range([1, 1], 1, 2), [1, 2]);
    }

    #[test]
    fn filming_in_the_middle_of_a_hold_splits_it() {
        let mut p = project("abbbb");
        p.live_at = 3;
        assert_eq!((p.held(1), p.held(4)), ((1, 2), (3, 4)));
        p.insert(3, ["x".into()]);
        assert_eq!((files(&p).as_str(), p.held(5)), ("abbxbb", (4, 5)));
        p.live_at = 0;
        assert_eq!(p.held(0), (0, 0));
    }

    #[test]
    fn pins_stay_with_their_picture() {
        let mut p = project("abbbc");
        assert_eq!(p.next_pin(None), None);
        p.pin(3, Some("tail".into()));
        p.pin(4, Some(String::new()));
        assert_eq!((p.next_pin(None), p.next_pin(Some(1)), p.next_pin(Some(4))), (Some(1), Some(4), Some(1)));
        p.hold(2, 1);
        assert_eq!((p.frames[1].pin.as_deref(), p.frames.len()), (Some("tail"), 3));
        p.hold(1, 3);
        assert_eq!(p.frames.iter().filter(|f| f.pin.is_some()).count(), 2);
        p.pin(2, None);
        assert_eq!(p.next_pin(Some(0)), Some(4));
        assert_eq!(project("").next_pin(Some(3)), None);
    }

    #[test]
    fn angles_count_too() {
        let mut p = Project::default();
        let b = p.add_angle(None, None).unwrap();
        let shot = |x: &str| crate::Pictures::from([(0, "same".to_owned()), (b, x.to_owned())]);
        p.insert_shots(0, [shot("1"), shot("2")]);
        assert_eq!(p.held(0), (0, 0));
        p.hold(1, 3);
        assert_eq!((p.frames[3].pictures(), p.picture_count()), (shot("2"), 2));
    }
}
