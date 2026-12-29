//! Keeps an eye on the set between two pictures: did the camera move, did the light change, was a
//! hand in the shot? Says so quietly, and is silent when in doubt.

use super::*;
use stopenmotion_camera::Frame as Seen;
use stopenmotion_watch::{Change, Look, Note, compare};

/// How often to look.
const EVERY: Duration = Duration::from_millis(250);
/// Looks in a row that must agree: a bump is there to stay, and a camera takes a while to get used
/// to new light.
const MOVED_FOR: usize = 3;
const LIGHT_FOR: usize = 8;
/// As a part of the width.
const AGREE: f32 = 0.0015;

#[derive(Default)]
pub(super) struct Watching {
    /// What the live view was like when the last picture was taken, of this angle.
    before: Option<(u64, Arc<Look>)>,
    looked_at: Option<Instant>,
    /// A look is being taken on another thread.
    busy: bool,
    /// Changes when what it goes by does, so that late answers are recognised.
    round: u64,
    /// What the last looks found.
    recent: VecDeque<Change>,
    /// What there is to say now.
    pub note: Option<(Note, Change)>,
}

pub(super) struct Looked {
    round: u64,
    change: Change,
}

/// What a picture was like when it was taken, and compared with the one before.
pub(super) struct Kept {
    /// What the round was when it was asked for.
    round: u64,
    angle: u64,
    look: Arc<Look>,
    change: Option<Change>,
}

fn look(frame: &Seen) -> Look {
    Look::of(frame.width, frame.height, 4, &frame.rgba)
}

impl Watching {
    fn forget(&mut self) {
        (self.recent, self.note) = (VecDeque::new(), None);
        self.round += 1;
    }

    fn judge(&mut self) {
        let last = |n: usize| {
            let start = self.recent.len().checked_sub(n)?;
            Some(self.recent.iter().skip(start))
        };
        let now = self.recent.back().copied().unwrap_or_default();
        let moved = now.moved.is_some_and(|(x, y)| {
            last(MOVED_FOR).is_some_and(|mut looks| {
                looks.all(|c| c.moved.is_some_and(|(a, b)| (a - x).abs() < AGREE && (b - y).abs() < AGREE))
            })
        });
        let light = last(LIGHT_FOR).is_some_and(|mut looks| looks.all(|c| c.note() == Some(Note::Light)));
        self.note = if moved {
            Some((Note::Moved, now))
        } else if light {
            Some((Note::Light, now))
        } else {
            // One look that sees nothing is no reason to take back what several have seen.
            self.note.filter(|(note, _)| self.recent.iter().rev().take(3).any(|c| c.note() == Some(*note)))
        };
    }
}

impl Engine {
    /// What seems to have happened since the last picture, for the line under the picture.
    pub fn noticed(&self) -> Option<&'static str> {
        let (note, change) = self.watching.note.filter(|_| self.slot() == Slot::Live && !self.retaking())?;
        Some(match note {
            Note::Moved => "The camera has moved. Tap F to compare",
            Note::Light if change.light > 0.0 => "The light is brighter than before",
            Note::Light => "The light is darker than before",
            Note::Intruder => return None,
        })
    }

    pub(super) fn watch_state(&self) -> Value {
        json!(self.watching.note.map(|(note, change)| json!({
            "note": format!("{note:?}").to_lowercase(),
            "moved": change.moved.map(|(x, y)| [x, y]),
            "light": change.light,
        })))
    }

    /// Call often: looks at the set now and then.
    pub(super) fn watch_set(&mut self) {
        let view = self.project.view;
        if !self.settings.watch || self.slot() != Slot::Live || !self.shots.is_empty() || self.timer_at.is_some() {
            return;
        }
        let w = &mut self.watching;
        let Some((_, before)) = w.before.as_ref().filter(|(angle, _)| *angle == view) else { return };
        if w.busy || w.looked_at.is_some_and(|at| at.elapsed() < EVERY) {
            return;
        }
        let before = before.clone();
        let Some(frame) = self.live_frame_of(view) else { return };
        let w = &mut self.watching;
        (w.busy, w.looked_at) = (true, Some(Instant::now()));
        let (round, tx, wake) = (w.round, self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Message::Looked(Looked { round, change: compare(&before, &look(&frame)) }));
            wake();
        });
    }

    pub(super) fn looked(&mut self, looked: Looked) {
        let w = &mut self.watching;
        w.busy = false;
        if looked.round != w.round {
            return;
        }
        w.recent.push_back(looked.change);
        if w.recent.len() > LIGHT_FOR {
            w.recent.pop_front();
        }
        let before = w.note.map(|n| n.0);
        w.judge();
        if let Some((note, change)) = w.note.filter(|n| Some(n.0) != before) {
            let data = json!({ "what": format!("{note:?}"), "moved": change.moved, "light": change.light });
            self.log.add(Level::Info, "watch", "noticed", data);
        }
    }

    /// Remembers what the set was like at a picture that was just taken from the live view.
    pub(super) fn keep_look(&mut self, angle: u64, frame: Arc<Seen>) {
        if !self.settings.watch || angle != self.project.view {
            return;
        }
        let before = self.watching.before.clone().filter(|(of, _)| *of == angle);
        self.watching.forget();
        let round = self.watching.round;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let look = Arc::new(look(&frame));
            let change = before.map(|(_, before)| compare(&before, &look));
            let _ = tx.send(Message::Kept(Kept { round, angle, look, change }));
            wake();
        });
    }

    pub(super) fn kept(&mut self, kept: Kept) {
        if kept.round != self.watching.round {
            return;
        }
        self.watching.before = Some((kept.angle, kept.look));
        self.watching.forget();
        // While a picture is still there to be taken again without having to move anything.
        if kept.change.is_some_and(|c| c.note() == Some(Note::Intruder)) {
            let text = "Something large was in that picture, perhaps a hand. If it was, press Delete and take it again.";
            self.notify(Level::Warn, "watch", "intruder", text.into(), None);
        }
    }

    /// Another film, another angle or another camera: there is nothing to go by any more.
    pub(super) fn forget_look(&mut self) {
        self.watching.before = None;
        self.watching.forget();
    }

    /// After opening a film, goes by its last picture if that is from the same kind of camera.
    pub(super) fn recall_look(&mut self) {
        if !self.settings.watch || self.watching.before.is_some() || self.watching.busy {
            return;
        }
        let view = self.project.view;
        let Some(last) = self.project.live_at.checked_sub(1) else { return };
        let Some(path) = self.frame_path(last).filter(|_| self.project.frames[last].words.is_none()) else { return };
        let Some(size) = self.live_frame_of(view).map(|f| (f.width, f.height)) else { return };
        if self.recalled.as_ref() == Some(&path) {
            return;
        }
        self.recalled = Some(path.clone());
        let round = self.watching.round;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let Ok(picture) = image::open(path) else { return };
            if (picture.width(), picture.height()) == size {
                let rgb = picture.into_rgb8();
                let look = Arc::new(Look::of(size.0, size.1, 3, &rgb));
                let _ = tx.send(Message::Kept(Kept { round, angle: view, look, change: None }));
                wake();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(changes: &[Change]) -> Vec<Option<Note>> {
        let mut w = Watching::default();
        let see = |c: &Change| {
            w.recent.push_back(*c);
            if w.recent.len() > LIGHT_FOR {
                w.recent.pop_front();
            }
            w.judge();
            w.note.map(|n| n.0)
        };
        changes.iter().map(see).collect()
    }

    #[test]
    fn it_speaks_up_only_when_sure() {
        let still = Change::default();
        let moved = |x| Change { moved: Some((x, 0.0)), ..still };
        let dark = Change { light: -0.2, ..still };
        assert_eq!(seen(&[moved(0.01), still, moved(0.01), moved(0.01)]), [None; 4]);
        assert_eq!(seen(&[moved(0.01), moved(0.02), moved(0.03), moved(0.04)]), [None; 4], "still moving");
        assert_eq!(seen(&[moved(0.01), moved(0.0101), moved(0.01), still])[2..], [Some(Note::Moved); 2]);
        let light = seen(&[dark; 9]);
        assert_eq!((light[6], light[8]), (None, Some(Note::Light)));
        // It is quiet again when all is as it was.
        let mut all = vec![moved(0.01); 3];
        all.extend([still; 3]);
        assert_eq!(seen(&all).last(), Some(&None));
    }
}
