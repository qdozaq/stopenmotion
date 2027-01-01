//! Drawing layers: what is drawn on which frame.

use super::*;
use stopenmotion_core::animate::HOME;
use stopenmotion_core::sketch::{self, Sketch};

impl Engine {
    /// The drawing layer that an action is about: the given one, or the chosen one if it is one.
    fn drawing_layer(&self, id: Option<u64>) -> Result<Option<u64>, String> {
        let Some(id) = id.or(self.chosen().filter(|o| o.is_drawing()).map(|o| o.id)) else { return Ok(None) };
        let layer = self.unlocked(id)?;
        if !layer.is_drawing() {
            return Err(format!("{} is not a drawing layer", layer.name));
        }
        Ok(Some(id))
    }

    /// Whether Delete means the drawing on this frame: always while one draws, and else when the layer is what
    /// was chosen last and there is one here.
    pub fn drawing_comes_first(&self) -> bool {
        self.tool == Tool::Draw || self.picked.is_none() && self.chosen().is_some_and(|o| o.drawing_on(self.time()))
    }

    fn that_layer(&self, id: Option<u64>) -> Result<u64, String> {
        self.drawing_layer(id)?.ok_or("No drawing layer is selected. Give its id".into())
    }

    /// The part to draw on at a frame, where a layer was split: the one that is there, or that can grow up to
    /// there without getting in the way of another.
    fn part_at(&self, id: u64, frame: i64) -> u64 {
        let Some(layer) = self.project.overlay(id) else { return id };
        let parts = || self.project.overlays.iter().filter(|o| o.is_drawing() && (o.row, o.angle) == (layer.row, layer.angle));
        let before = parts().filter(|o| o.start <= frame).max_by_key(|o| o.start);
        before.or_else(|| parts().min_by_key(|o| o.start)).map_or(id, |o| o.id)
    }

    /// While one draws, there is a layer to draw on: the one that is chosen, or else the one in front. Without
    /// any the first stroke makes it. One that is locked or hidden stays chosen, and the viewer says why it takes
    /// no strokes.
    pub(super) fn take_drawing_layer(&mut self) {
        if self.tool != Tool::Draw || self.playing() {
            return;
        }
        let here = |o: &&Overlay| o.is_drawing() && self.project.shows(o);
        let layer = self.chosen().filter(here).map(|o| o.id).or_else(|| {
            let front = self.project.front_first().into_iter().filter(here).find(|o| !o.locked && o.visible);
            front.map(|o| o.id)
        });
        let wanted = layer.map_or(Selected::None, |id| Selected::Overlay(self.part_at(id, self.time())));
        if wanted != self.selected {
            self.selected = wanted;
            self.keyed.clear();
        }
    }

    /// Adds a layer in front. Without drawings it goes on to the end of the timeline, and for at least two
    /// seconds, as one mostly plans what is still to come.
    pub(super) fn add_drawing_layer(&mut self, mut layer: Overlay) {
        self.edit("new overlay");
        let p = &mut self.project;
        if layer.sketch.is_none() {
            let rest = p.end_time() as i64 - layer.start;
            let frames = rest.max((p.fps * 2.0).ceil() as i64).clamp(1, sketch::MAX_FRAMES.into()) as u32;
            layer.sketch = Some(Sketch { frames, ..Default::default() });
        }
        if layer.center == HOME && layer.anchor == Default::default() && layer.parent.is_none() {
            // It turns around the middle of the picture, whatever shape that has.
            layer.center = pt(p.aspect() / 2.0, 0.5);
            layer.anchor = layer.center - HOME;
        }
        layer.parent = None;
        sanitize_overlay(&mut layer);
        let number = p.overlays.iter().filter(|o| o.is_drawing()).count() + 1;
        (layer.id, layer.angle) = (p.new_id(), p.view);
        if layer.name.is_empty() {
            layer.name = format!("Drawing {number}");
        }
        (self.selected, self.picked) = (Selected::Overlay(layer.id), None);
        self.keyed.clear();
        p.show_overlays = true;
        p.add_overlay(layer);
    }

    /// The drawing that is seen on a frame of the film: on which one it is.
    fn drawing_at(&self, id: u64, frame: i64) -> Result<i64, String> {
        let layer = self.project.overlay(id).ok_or("There is no such layer")?;
        let sketch = layer.sketch.as_ref().ok_or("It is not a drawing layer")?;
        // Also where the layer has ended, or in its gaps: the last one before.
        let i = sketch.drawings.partition_point(|d| d.at <= frame - layer.start).checked_sub(1);
        i.map(|i| layer.start + sketch.drawings[i].at).ok_or_else(|| format!("{} has no drawing on or before frame {}", layer.name, frame + 1))
    }

    fn own_drawing(&self, id: u64, frame: i64) -> Outcome {
        let layer = self.project.overlay(id).ok_or("There is no such layer")?;
        if layer.drawing_on(frame) { Ok(()) } else { Err(format!("{} has no drawing of its own on frame {}", layer.name, frame + 1)) }
    }

    fn change_drawings(&mut self, id: u64, frame: i64, key: &str, change: impl FnOnce(&mut Sketch, i64)) -> Outcome {
        // On a copy first, as it may not reach that far.
        let mut project = self.project.clone();
        project.sketch_on(id, frame, change)?;
        if project.overlays != self.project.overlays {
            self.edit(key);
            self.rearrange(|p| p.overlays = project.overlays);
        }
        Ok(())
    }

    pub(super) fn draw(&mut self, action: Action) -> Outcome {
        let here = self.time();
        let on = |frame: Option<i64>| match frame.unwrap_or(here) {
            frame if (0..i64::from(sketch::MAX_FRAMES)).contains(&frame) => Ok(frame),
            _ => Err("There is no such frame. They count from 0".to_owned()),
        };
        match action {
            Action::Draw { id, frame, mut strokes, replace } => {
                let frame = on(frame)?;
                // Of the chosen one, the part that is there.
                let id = self.drawing_layer(id)?.map(|found| if id.is_some() { found } else { self.part_at(found, frame) });
                sketch::tidy(&mut strokes);
                strokes.iter_mut().flat_map(|s| &mut s.points).for_each(|p| *p = sketch::rounded(*p));
                if strokes.is_empty() && !replace {
                    return Err("There are no strokes with points in it".into());
                }
                let put = |sketch: &mut Sketch, at: i64| {
                    sketch.change(at, |old| {
                        if replace {
                            old.clear();
                        }
                        old.extend(strokes);
                    });
                };
                let Some(id) = id else {
                    self.add_drawing_layer(Overlay { kind: Kind::Drawing, opacity: 1.0, start: frame, ..Default::default() });
                    let layer = self.project.overlays.iter_mut().find(|o| self.selected == Selected::Overlay(o.id));
                    if let Some(sketch) = layer.and_then(|o| o.sketch.as_mut()) {
                        put(sketch, 0);
                    }
                    return Ok(());
                };
                self.change_drawings(id, frame, "draw on overlay", put)?;
                if self.project.overlay(id).is_some_and(|o| self.project.shows(o)) {
                    (self.selected, self.picked) = (Selected::Overlay(id), None);
                }
            }
            Action::Erase { id, frame, points, width } => {
                let (frame, id) = (on(frame)?, self.that_layer(id)?);
                self.own_drawing(id, frame)?;
                if points.len() > 10_000 {
                    return Err("That is too long a line to erase along at once".into());
                }
                if points.is_empty() || !width.is_finite() || points.iter().any(|p| !(p.x.abs() < 100.0 && p.y.abs() < 100.0)) {
                    return Err("An eraser needs points and a width".into());
                }
                let radius = width.clamp(*sketch::STORED.start(), *sketch::STORED.end()) / 2.0;
                let erase = |sketch: &mut Sketch, at: i64| {
                    sketch.change(at, |strokes| {
                        if sketch::erase(strokes, &points, radius) {
                            strokes.iter_mut().flat_map(|s| &mut s.points).for_each(|p| *p = sketch::rounded(*p));
                        }
                    });
                };
                self.change_drawings(id, frame, &format!("overlay erase {id} {frame}"), erase)?;
            }
            Action::MoveDrawing { id, from, to, copy } => {
                let (to, id) = (on(Some(to))?, self.that_layer(id)?);
                if !(-i64::from(sketch::MAX_FRAMES)..i64::from(sketch::MAX_FRAMES)).contains(&from) {
                    return Err("There is no such frame. They count from 0".into());
                }
                let from = self.drawing_at(id, from)?;
                // The layer may have to begin earlier, which its drawings are counted from.
                self.change_drawings(id, to, "move overlay drawing", |sketch, at| {
                    sketch.place(at - to + from, at, copy);
                })?;
            }
            Action::DeleteDrawing { id, frame } => {
                let (frame, id) = (on(frame)?, self.that_layer(id)?);
                self.own_drawing(id, frame)?;
                self.change_drawings(id, frame, "delete overlay drawing", |sketch, at| sketch.drawings.retain(|d| d.at != at))?;
                self.offer_undo("drawing deleted", format!("Drawing on frame {} deleted", frame + 1));
            }
            Action::ExposeDrawings { id, frames } => {
                let id = self.that_layer(id)?;
                if !(1..=1000).contains(&frames) {
                    return Err("A drawing is shown for 1 to 1000 frames".into());
                }
                let start = self.project.overlay(id).map_or(0, |o| o.start);
                self.change_drawings(id, start, "expose overlay drawings", |sketch, _| sketch.expose(frames))?;
            }
            Action::SetBrush { mut brush } => {
                brush.sanitize();
                self.settings.brush = brush;
                self.settings_dirty = Some(Instant::now());
            }
            _ => {}
        }
        Ok(())
    }
}
