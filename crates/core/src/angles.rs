//! Several cameras filming the same thing: every frame has a picture from each angle.
//!
//! Angle 0 is always there and is what a film with one camera consists of. Its pictures are in
//! [`Frame::file`] and its size in the project, as they were before there were others.

use crate::{Frame, Overlay, Project};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_ANGLES: usize = 9;

/// An angle other than the first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Angle {
    pub id: u64,
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// What it is filmed with, so that this need not be chosen again. Up to the app.
    pub camera: Option<String>,
}

impl Default for Angle {
    fn default() -> Self {
        Angle { id: 0, name: String::new(), width: 1920, height: 1080, camera: None }
    }
}

/// The files of one frame, by angle.
pub type Pictures = BTreeMap<u64, String>;

impl Frame {
    /// The picture from an angle, if it has one.
    pub fn picture(&self, angle: u64) -> Option<&str> {
        match angle {
            0 => Some(self.file.as_str()).filter(|f| !f.is_empty()),
            _ => self.angles.get(&angle).map(String::as_str),
        }
    }

    pub fn pictures(&self) -> Pictures {
        let first = self.picture(0).map(|f| (0, f.to_owned()));
        first.into_iter().chain(self.angles.clone()).collect()
    }

    pub(crate) fn new(id: u64, mut pictures: Pictures) -> Frame {
        Frame { id, file: pictures.remove(&0).unwrap_or_default(), angles: pictures, pin: None, part: None, words: None }
    }
}

impl Project {
    /// The ids of all angles, in order.
    pub fn angle_ids(&self) -> impl Iterator<Item = u64> {
        std::iter::once(0).chain(self.angles.iter().map(|a| a.id))
    }

    pub fn has_angle(&self, id: u64) -> bool {
        self.angle_ids().any(|a| a == id)
    }

    pub fn angle_name(&self, id: u64) -> &str {
        match self.angles.iter().find(|a| a.id == id) {
            Some(angle) => &angle.name,
            None => &self.first_angle,
        }
    }

    /// The size of an angle's pictures.
    pub fn size_of(&self, id: u64) -> (u32, u32) {
        match self.angles.iter().find(|a| a.id == id) {
            Some(angle) => (angle.width, angle.height),
            None => (self.width, self.height),
        }
    }

    pub fn set_size(&mut self, id: u64, size: (u32, u32)) {
        match self.angles.iter_mut().find(|a| a.id == id) {
            Some(angle) => (angle.width, angle.height) = size,
            None => (self.width, self.height) = size,
        }
    }

    /// The size of the angle that is shown.
    pub fn size(&self) -> (u32, u32) {
        self.size_of(self.view)
    }

    pub fn has_pictures(&self, angle: u64) -> bool {
        // A title card has no size of its own.
        self.frames.iter().any(|f| f.words.is_none() && f.picture(angle).is_some())
    }

    /// Whether a clip has to do with the angle that is shown. Sounds and words are for all.
    pub fn shows(&self, overlay: &Overlay) -> bool {
        overlay.in_film() || overlay.angle == self.view
    }

    /// Adds an angle and shows it. None if there are as many as there can be.
    pub fn add_angle(&mut self, name: Option<String>, camera: Option<String>) -> Option<u64> {
        if self.angles.len() + 1 >= MAX_ANGLES {
            return None;
        }
        let free = |n: &usize| !self.angle_ids().any(|id| self.angle_name(id) == format!("Angle {n}"));
        let number = (self.angles.len() + 2..).find(free).unwrap_or_default();
        let id = self.new_id();
        let name = name.unwrap_or_else(|| format!("Angle {number}"));
        self.angles.push(Angle { id, name, camera, ..Default::default() });
        self.view = id;
        Some(id)
    }

    /// Removes an angle other than the first, with its pictures and what was drawn for it.
    /// Frames that have no other picture go too.
    pub fn remove_angle(&mut self, id: u64) -> bool {
        let Some(i) = self.angles.iter().position(|a| a.id == id) else { return false };
        self.angles.remove(i);
        for i in (0..self.frames.len()).rev() {
            let frame = &mut self.frames[i];
            if frame.angles.remove(&id).is_some() && frame.file.is_empty() && frame.angles.is_empty() {
                self.remove(i, i);
            }
        }
        self.guides.retain(|g| g.angle != id);
        self.overlays.retain(|o| o.in_film() || o.angle != id);
        self.close_rows();
        if self.view == id {
            self.view = 0;
        }
        true
    }

    /// The picture to play for each frame. Where an angle has none, the one before it stays up, or
    /// the first one is up early, so that all angles keep the same length and stay in step.
    pub fn film(&self, angle: u64) -> Vec<Option<&str>> {
        let mut film: Vec<Option<&str>> = self.frames.iter().map(|f| f.picture(angle)).collect();
        let mut last = film.iter().flatten().next().copied();
        for picture in &mut film {
            last = picture.or(last);
            *picture = last;
        }
        film
    }

    /// As in [`Project::film`], for one frame.
    pub fn film_at(&self, index: usize, angle: u64) -> Option<&str> {
        let upto = self.frames.get(..=index)?;
        let earlier = upto.iter().rev().find_map(|f| f.picture(angle));
        earlier.or_else(|| self.frames[index..].iter().find_map(|f| f.picture(angle)))
    }

    /// For `sanitize`: angles that make sense, and nothing that belongs to one that is not there.
    pub(crate) fn sanitize_angles(&mut self) {
        let mut seen = std::collections::HashSet::from([0]);
        self.angles.retain(|a| seen.insert(a.id));
        self.angles.truncate(MAX_ANGLES - 1);
        for a in &mut self.angles {
            (a.width, a.height) = (a.width.clamp(16, 16_384), a.height.clamp(16, 16_384));
        }
        let ids: Vec<u64> = self.angle_ids().collect();
        for frame in &mut self.frames {
            frame.angles.retain(|id, _| *id != 0 && ids.contains(id));
        }
        if !ids.contains(&self.view) {
            self.view = 0;
        }
        self.guides.iter_mut().filter(|g| !ids.contains(&g.angle)).for_each(|g| g.angle = 0);
        self.overlays.iter_mut().filter(|o| !ids.contains(&o.angle)).for_each(|o| o.angle = 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Guide, Kind};

    fn shot(pictures: &[(u64, &str)]) -> Pictures {
        pictures.iter().map(|(a, f)| (*a, (*f).to_owned())).collect()
    }

    #[test]
    fn angles_stay_in_step_through_edits() {
        let mut p = Project::default();
        let b = p.add_angle(None, Some("cam".into())).unwrap();
        assert_eq!((p.view, p.angle_name(0), p.angle_name(b)), (b, "Angle 1", "Angle 2"));
        p.insert_shots(0, [shot(&[(0, "a1"), (b, "b1")]), shot(&[(0, "a2"), (b, "b2")]), shot(&[(0, "a3")])]);
        p.move_frames(0, 0, 4);
        let files = |angle| p.frames.iter().map(|f| f.picture(angle).unwrap_or("-")).collect::<Vec<_>>();
        assert_eq!((files(0), files(b)), (vec!["a2", "a3", "a1"], vec!["b2", "-", "b1"]));
        assert_eq!(p.film(b), [Some("b2"), Some("b2"), Some("b1")]);
        assert_eq!(p.film_at(1, b), Some("b2"));
        assert_eq!(p.frames[0].pictures(), shot(&[(0, "a2"), (b, "b2")]));
    }

    #[test]
    fn gaps_at_the_start_show_the_first_picture_and_agree() {
        let mut p = Project::default();
        let b = p.add_angle(None, None).unwrap();
        p.insert_shots(0, [shot(&[(0, "a")]), shot(&[(b, "b")]), shot(&[(0, "c")])]);
        for angle in [0, b, 99] {
            let one_by_one: Vec<_> = (0..3).map(|i| p.film_at(i, angle)).collect();
            assert_eq!(p.film(angle), one_by_one);
        }
        assert_eq!(p.film(b), [Some("b"); 3]);
        assert_eq!((p.film(99), p.film_at(3, 0)), (vec![None; 3], None));
    }

    #[test]
    fn removing_an_angle_takes_what_is_its_own() {
        let mut p = Project::default();
        let b = p.add_angle(None, None).unwrap();
        p.insert_shots(0, [shot(&[(0, "a"), (b, "b")]), shot(&[(b, "only")])]);
        p.guides = vec![Guide { id: 50, angle: b, ..Default::default() }, Guide { id: 51, ..Default::default() }];
        p.overlays = vec![
            Overlay { id: 60, angle: b, count: 5, ..Default::default() },
            Overlay { id: 61, angle: b, count: 5, row: 1, kind: Kind::Sound, ..Default::default() },
        ];
        assert!(!p.remove_angle(0) && p.remove_angle(b) && !p.remove_angle(b));
        assert_eq!((p.frames.len(), p.live_at, p.view), (1, 1, 0));
        assert_eq!((p.guides[0].id, p.guides.len(), p.overlays[0].id, p.overlays[0].row), (51, 1, 61, 0));
    }

    #[test]
    fn nonsense_from_a_file_is_put_right() {
        let mut p = Project { view: 77, ..Default::default() };
        p.angles = vec![Angle { id: 3, width: 0, ..Default::default() }, Angle { id: 3, ..Default::default() }, Angle::default()];
        p.insert_shots(0, [shot(&[(0, "a"), (3, "b"), (8, "x")])]);
        p.guides = vec![Guide { id: 5, angle: 9, ..Default::default() }];
        p.sanitize();
        assert_eq!((p.angles.len(), p.angles[0].width, p.view, p.guides[0].angle), (1, 16, 0, 0));
        assert_eq!(p.frames[0].pictures(), shot(&[(0, "a"), (3, "b")]));
        assert!(p.new_id() > 3);
        while p.add_angle(None, None).is_some() {}
        assert_eq!(p.angle_ids().count(), MAX_ANGLES);
    }
}
