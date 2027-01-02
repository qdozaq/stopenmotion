//! The picture, with onion skins and layers on it, and the tools to edit those.

use super::theme::{self, ACCENT, LIVE, WEAK};
use super::Actions;
use crate::action::{Action, Brush, BrushShape, Selected, Tool};
use crate::shortcuts::Command;
use crate::engine::Engine;
use crate::images::{Images, Size};
use eframe::egui::epaint::{Mesh, Vertex};
use eframe::egui::{
    Align2, Color32, CursorIcon, Event, FontId, Id, Key, Modifiers, Painter, PointerButton, Pos2, Rect, Response, RichText, Sense, Shape,
    Stroke, StrokeKind, TextureHandle, Ui, Vec2, pos2, vec2,
};
use std::sync::Arc;
use std::time::Duration;
use stopenmotion_camera::Status;
use stopenmotion_core::animate::{HOME, Matrix, Moving};
use stopenmotion_core::pt::pt;
use stopenmotion_core::sketch::{self, Stroke as Line};
use stopenmotion_core::{Anchor, KeyRef, Keyframe, Kind, LayerKeyframes, MotionPath, Overlay, Property, Pt, Slot, Value};

/// How near the pointer must be to grab something, in points.
const GRAB: f32 = 9.0;
const FLASH: Duration = Duration::from_millis(160);

#[derive(Default)]
pub struct Canvas {
    drag: Option<Drag>,
    /// The keyframes that go along with the one that is dragged.
    moving: Option<Moving>,
    /// The path being drawn with the pen.
    draft: Vec<Anchor>,
    /// What is being drawn with the brush, or erased.
    stroke: Option<Sketching>,
    /// Anchor last clicked: (id of the path, index).
    anchor: Option<(u64, usize)>,
    /// The last picture shown, to hold on to while the next one loads.
    held: Option<TextureHandle>,
    epoch: u64,
    /// Of all of it, as a control.
    pub id: Option<Id>,
    /// The angle that is shown.
    view: u64,
}

/// A stroke while the button is down: on which layer and frame, and where the pointer was, as that layer counts.
struct Sketching {
    layer: Option<u64>,
    /// The frame it was begun on, where it belongs also if a capture moves the playhead meanwhile.
    time: i64,
    on: View,
    brush: Brush,
    width: f32,
    /// How large a point of the screen is there.
    pixel: f32,
    points: Vec<Pt>,
    /// How many of them the eraser has been along.
    done: usize,
}

impl Sketching {
    fn line(&self, shift: bool) -> Line {
        let Brush { shape, color, .. } = self.brush;
        Line { color, width: self.width, arrow: shape == BrushShape::Arrow, points: shaped(shape, &self.points, self.pixel, shift) }
    }
}

/// What is being dragged, with how it was when the drag began.
enum Drag {
    Anchor { layer: Overlay, index: usize },
    Handle { layer: Overlay, index: usize, out: bool },
    Path { layer: Overlay, from: Pt },
    Move { pose: Pose, from: Pt },
    Scale { pose: Pose, from: Pt },
    /// Where it was last, and how far it has been turned.
    Rotate { pose: Pose, last: Pt, turned: f32 },
    /// A keyframe on the path of a layer's position.
    Key { layer: Overlay, index: usize },
    KeyHandle { layer: Overlay, index: usize, out: bool },
    /// Which part of the picture the film shows. With how it was, and the way there is to go.
    /// `frame` is the picture it is for, if the part moves during the film.
    Part { shape: [u32; 2], at: f32, frame: Option<usize>, from: Pt, room: Pt },
}

/// A layer, and how it is at the moment that is shown.
#[derive(Clone)]
struct Pose {
    layer: Overlay,
    now: Overlay,
    time: i64,
}

impl Pose {
    fn of(layer: &Overlay, time: i64) -> Pose {
        Pose { layer: layer.clone(), now: layer.posed(time), time }
    }
    /// With a keyframe where that is needed.
    fn changed(&self, change: impl FnOnce(&mut Overlay)) -> Action {
        let (mut overlay, mut now) = (self.layer.clone(), self.now.clone());
        change(&mut now);
        overlay.take_pose(&self.now, &now, self.time);
        Action::PutOverlay { overlay }
    }
}

/// Between canvas units and the screen.
#[derive(Clone, Copy)]
struct View {
    /// From what these are the units of to those of the picture: a layer, or what a layer follows.
    of: Matrix,
    /// The picture.
    rect: Rect,
    /// All there is to draw on.
    area: Rect,
}

impl View {
    fn to_screen(self, p: Pt) -> Pos2 {
        let p = self.of.apply(p);
        self.rect.min + vec2(p.x, p.y) * self.rect.height()
    }
    fn to_canvas(self, p: Pos2) -> Pt {
        let v = (p - self.rect.min) / self.rect.height();
        self.of.inverse().apply(pt(v.x, v.y))
    }
    fn within(self, of: Matrix) -> View {
        View { of, ..self }
    }
    /// How a layer is drawn, now.
    fn on(self, engine: &Engine, layer: &Overlay) -> View {
        self.within(engine.project.matrix_of(layer, engine.time() as f64))
    }
    /// Where its position counts, which is in what it follows.
    fn around(self, engine: &Engine, layer: &Overlay) -> View {
        self.within(engine.project.parent_matrix(layer, engine.time() as f64))
    }
    /// How large a point of the screen is here.
    fn point(self, at: Pos2) -> f32 {
        let side = |by: Vec2| (self.to_canvas(at + by) - self.to_canvas(at)).len();
        ((side(vec2(1.0, 0.0)) + side(vec2(0.0, 1.0))) / 2.0).max(1e-7)
    }
    fn near(self, a: Pt, b: Pos2) -> bool {
        self.to_screen(a).distance(b) <= GRAB
    }
}

impl Canvas {
    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, images: &mut Images, out: &mut Actions) {
        if self.epoch != engine.epoch {
            *self = Canvas { epoch: engine.epoch, ..Default::default() };
        }
        if self.view != engine.project.view {
            self.view = engine.project.view;
            (self.drag, self.held) = (None, None);
            // Without a layer it would make one for the other angle.
            self.stroke = self.stroke.take().filter(|s| s.layer.is_some());
            self.finish_stroke(engine, false, out);
            self.draft.clear();
        }
        if engine.tool != Tool::Pen {
            self.draft.clear();
        }
        if engine.tool != Tool::Draw || engine.playing() {
            self.finish_stroke(engine, false, out);
        }
        if engine.playing() {
            self.drag = None;
        }
        let area = ui.max_rect();
        let response = ui.allocate_rect(area, Sense::click_and_drag());
        self.id = Some(response.id);
        response.widget_info(|| {
            eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Canvas, true, "Viewer")
        });
        let aspect = engine.project.aspect();
        let room = area.shrink2(vec2(18.0, 18.0));
        let size = if room.width() / room.height() > aspect {
            vec2(room.height() * aspect, room.height())
        } else {
            vec2(room.width(), room.width() / aspect)
        };
        let view = View { of: Matrix::IDENTITY, rect: Rect::from_center_size(area.center(), size), area };
        let painter = ui.painter_at(area);

        painter.rect_filled(view.rect, 0.0, Color32::BLACK);
        let picture = painter.with_clip_rect(view.rect.intersect(area));
        let empty = !self.paint_base(&picture, view.rect, engine, images);
        if !engine.playing() && !engine.flipped() {
            paint_skins(&picture, view.rect, engine, images);
        }
        {
            let time = engine.project.time_of(engine.slot());
            for layer in engine.project.front_first().into_iter().rev().filter(|o| laid_over(engine, o)) {
                match &layer.path {
                    Some(path) => {
                        // Others are about other moments.
                        let now = layer.tick_for(time);
                        let faint = now.is_none() && engine.selected != Selected::Overlay(layer.id);
                        let mut painter = painter.clone();
                        painter.multiply_opacity(if faint { 0.4 } else { 1.0 });
                        paint_ticks(&painter, view.on(engine, layer), path, now, engine.project.per_picture);
                    }
                    None if layer.is_sketch() => paint_sketch(&picture, view, engine, images, layer),
                    None => paint_overlay(&picture, view, engine, images, layer),
                }
            }
        }
        if let Some(gone) = engine.shutter_at.map(|at| at.elapsed()).filter(|g| *g < FLASH) {
            let strength = 1.0 - gone.as_secs_f32() / FLASH.as_secs_f32();
            picture.rect_filled(view.rect, 0.0, Color32::from_white_alpha((strength * 130.0) as u8));
            ui.ctx().request_repaint();
        }

        paint_shape(&picture, view.rect, engine);
        if engine.project.show_grid && !engine.playing() && !empty {
            paint_grid(&picture, film_rect(view.rect, engine), engine.project.grid);
        }

        let playing = engine.playing();
        if let Some(at) = engine.timer_at.filter(|_| engine.slot() == Slot::Live).or(engine.speak_at()) {
            countdown(&painter, view.rect, at);
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        if !playing && !engine.ui.simple && !engine.ui.big {
            self.paint_selection(&painter, view, engine);
            match engine.tool {
                Tool::Pen => self.pen(ui, &painter, view, &response, engine, out),
                Tool::Select => self.select(ui, view, &response, engine, out),
                Tool::Draw => self.sketch(ui, &painter, view, &response, engine, out),
            }
        }
        if empty {
            self.explain(ui, view, engine, out);
        }
    }

    /// The camera or the current frame. False when there is nothing to show.
    fn paint_base(&mut self, painter: &Painter, rect: Rect, engine: &Engine, images: &mut Images) -> bool {
        let project = &engine.project;
        if engine.playing() {
            // Have the next few ready in time.
            for next in upcoming(engine, 12) {
                if let Some(path) = engine.frame_path(next) {
                    images.prefetch(&path, Size::View, engine.frame_gain(next));
                }
            }
        }
        if let Some(old) = engine.flipped_to_old() {
            if let Some(texture) = images.get(&old, Size::View, 1.0).or_else(|| images.any(&old, 1.0)) {
                paint_fitted(painter, &texture, rect, Color32::WHITE);
            }
            return true;
        }
        let texture = match engine.seen() {
            Slot::Empty(time) => {
                self.held = None;
                // What is planned there is about the set as it was last. Darker, as it is not this frame.
                let planned = |o: &Overlay| laid_over(engine, o) && o.strokes_at(time as i64).is_some();
                let drawing = engine.tool == Tool::Draw && !engine.playing();
                if !drawing && time < project.film_length(project.view) {
                    // The film goes on with what is exported, and there is nothing behind it.
                    return true;
                }
                if drawing || project.overlays.iter().any(planned) {
                    let last = project.frames.len().checked_sub(1).and_then(|i| Some((engine.frame_path(i)?, engine.frame_gain(i))));
                    let texture = match last {
                        Some((path, gain)) => images.get(&path, Size::View, gain).or_else(|| images.any(&path, gain)),
                        None => engine.live_frame().filter(|_| !engine.playing()).map(|f| images.live(project.view, &f)),
                    };
                    if let Some(texture) = texture {
                        paint_fitted(painter, &texture, rect, Color32::from_gray(140));
                        return true;
                    }
                }
                let shows = |o: &Overlay| laid_over(engine, o) && o.is_seen(time, project.fps);
                if !project.overlays.iter().any(shows) {
                    let font = FontId::proportional(15.0);
                    painter.text(rect.center(), Align2::CENTER_CENTER, "No frame", font, WEAK);
                }
                return true;
            }
            Slot::Live => engine.live_frame().map(|f| images.live(project.view, &f)),
            Slot::Frame(i) => {
                let Some(path) = engine.frame_path(i) else {
                    let text = format!("No image from {} in this frame", project.angle_name(project.view));
                    say(painter, rect, text, WEAK);
                    self.held = None;
                    return true;
                };
                let gain = engine.frame_gain(i);
                let view = images.get(&path, Size::View, gain);
                let best = if engine.playing() {
                    view.or_else(|| images.any(&path, gain))
                } else {
                    images.get(&path, Size::Full, gain).or(view).or_else(|| images.any(&path, gain))
                };
                if best.is_none() && images.failed(&path, Size::View, gain) {
                    say(painter, rect, "This frame's file could not be read".into(), LIVE);
                    return true;
                }
                best.or_else(|| self.held.clone())
            }
        };
        let Some(texture) = texture else { return false };
        paint_fitted(painter, &texture, rect, Color32::WHITE);
        self.held = (engine.seen() != Slot::Live).then_some(texture);
        true
    }

    /// What to say when there is no picture.
    fn explain(&self, ui: &mut Ui, view: View, engine: &Engine, out: &mut Actions) {
        if engine.slot() != Slot::Live {
            return;
        }
        let (title, detail, retry) = match engine.camera_status() {
            None => ("No camera", "Choose one above, or import images.".to_owned(), false),
            Some(Status::Failed(e)) => ("The camera is not working", e, true),
            Some(_) => (
                "Starting the camera…",
                "If your computer asks whether stopenmotion may use the camera, allow it.".to_owned(),
                false,
            ),
        };
        let rect = Rect::from_center_size(view.rect.center(), vec2(420.0_f32.min(view.rect.width() - 20.0), 130.0));
        ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.vertical_centered(|ui| {
                ui.heading(title);
                ui.label(RichText::new(detail).color(WEAK));
                if retry && ui.button("Try again").clicked() {
                    out.push(Action::RefreshCameras);
                    out.push(Action::SelectCamera { id: engine.camera().map(str::to_owned) });
                }
            });
        });
    }

    fn paint_selection(&self, painter: &Painter, view: View, engine: &Engine) {
        match engine.selected {
            Selected::Overlay(id) if engine.tool != Tool::Draw => {
                if let Some(layer) = moving(engine) {
                    paint_trail(painter, view.around(engine, layer), engine, layer);
                }
                if let Some((layer, path)) = editable_path(engine, id) {
                    let current = self.anchor.filter(|(of, _)| *of == layer.id).map(|(_, i)| i);
                    paint_anchors(painter, view.on(engine, layer), &path.anchors, current, false);
                    return;
                }
                // Around nothing they would only be in the way.
                let time = engine.project.time_of(engine.slot());
                let shown = |o: &&Overlay| laid_over(engine, o) && o.is_seen(time, engine.project.fps);
                let Some(overlay) = engine.project.overlay(id).filter(shown) else { return };
                let view = view.on(engine, overlay);
                let corners = overlay.corners(engine.project.aspect()).map(|c| view.to_screen(c));
                let color = if overlay.locked { WEAK } else { ACCENT };
                painter.add(Shape::closed_line(corners.to_vec(), Stroke::new(1.5, color)));
                if !overlay.locked {
                    let knob = rotate_knob(view, overlay, engine.project.aspect());
                    painter.line_segment([corners[0].lerp(corners[1], 0.5), knob], Stroke::new(1.5, color));
                    painter.circle(knob, 5.0, Color32::WHITE, Stroke::new(1.5, color));
                    for corner in corners {
                        let square = Rect::from_center_size(corner, Vec2::splat(9.0));
                        painter.rect(square, 1.0, Color32::WHITE, Stroke::new(1.5, color), StrokeKind::Middle);
                    }
                    if overlay.is_animated() {
                        // What it turns around.
                        let at = view.to_screen(HOME + overlay.anchor);
                        for (width, color) in [(3.0, Color32::from_black_alpha(130)), (1.5, color)] {
                            painter.circle_stroke(at, 5.0, Stroke::new(width, color));
                            painter.line_segment([at - vec2(9.0, 0.0), at + vec2(9.0, 0.0)], Stroke::new(width, color));
                            painter.line_segment([at - vec2(0.0, 9.0), at + vec2(0.0, 9.0)], Stroke::new(width, color));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // ---- Pen ----

    fn pen(
        &mut self, ui: &mut Ui, painter: &Painter, view: View, response: &Response, engine: &Engine,
        out: &mut Actions,
    ) {
        response.clone().on_hover_cursor(CursorIcon::Crosshair);
        let pointer = response.hover_pos().or(response.interact_pointer_pos());
        // Not inside `input`: both take the same lock.
        let double = response.double_clicked();
        let (pressed, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
        if let Some(at) = pointer.map(|p| view.to_canvas(p)) {
            let last = self.draft.last().map(|a| view.to_screen(a.p));
            let again = last.is_some_and(|l| l.distance(view.to_screen(at)) < GRAB);
            // The second press of a double click ends the path instead of adding to it.
            if pressed && (response.is_pointer_button_down_on() || response.clicked()) && !again {
                self.draft.push(Anchor::corner(at));
            } else if down
                && response.is_pointer_button_down_on()
                && let Some(anchor) = self.draft.last_mut()
            {
                let pull = at - anchor.p;
                if pull.len() * view.rect.height() > 8.0 {
                    *anchor = Anchor::smooth(anchor.p, pull);
                }
            }
        }
        if double {
            return self.finish_path(engine, out);
        }
        if !self.draft.is_empty() {
            let mut anchors = self.draft.clone();
            if let Some(p) = pointer.filter(|_| !down) {
                anchors.push(Anchor::corner(view.to_canvas(p)));
            }
            paint_path(painter, view, &MotionPath { anchors, ..Default::default() });
            paint_anchors(painter, view, &self.draft, self.draft.len().checked_sub(1), true);
        }
        let hint = match self.draft.len() {
            0 => "Click to place the start point. Drag to pull out Bézier handles.",
            1 => "Click to add points.",
            _ => "Enter or double-click to finish. Esc to cancel.",
        };
        caption(painter, view.rect.center_bottom() - vec2(0.0, 22.0), hint);
    }

    fn finish_path(&mut self, engine: &Engine, out: &mut Actions) {
        let anchors = std::mem::take(&mut self.draft);
        if anchors.len() < 2 {
            return;
        }
        let start = engine.project.time_of(engine.slot()) as i64;
        let path = Some(MotionPath { anchors, ..Default::default() });
        out.push(Action::PutOverlay { overlay: Overlay { kind: Kind::Path, start, path, ..Default::default() } });
        out.push(Action::SetTool { tool: Tool::Select });
    }

    // ---- Brush ----

    fn sketch(&mut self, ui: &mut Ui, painter: &Painter, view: View, response: &Response, engine: &Engine, out: &mut Actions) {
        let brush = engine.settings.brush;
        let layer = engine.chosen().filter(|o| o.is_sketch());
        let time = engine.time();
        let on = layer.map_or(view, |o| view.on(engine, o));
        let problem = layer.and_then(|o| match () {
            _ if o.locked => Some(format!("{} is locked", o.name)),
            _ if !laid_over(engine, o) => Some(format!("{} is hidden", o.name)),
            _ if !engine.project.can_draw_on(o.id, time) => Some(format!("{} cannot reach frame {}: another clip is there", o.name, time + 1)),
            _ => None,
        });
        response.clone().on_hover_cursor(if problem.is_some() { CursorIcon::NotAllowed } else { CursorIcon::Crosshair });
        let erasing = brush.shape == BrushShape::Eraser;
        // In the units of the layer, which may be drawn larger or smaller than the picture.
        let pixel = on.point(view.rect.center());
        let width = if erasing { brush.eraser } else { brush.width } * view.rect.height() * pixel;

        // Every place where the pointer was, not only where it is now: a fast curve would have corners.
        let ours = response.is_pointer_button_down_on() || response.clicked() || response.drag_stopped();
        let (events, shift, down) = ui.input(|i| (i.events.clone(), i.modifiers.shift, i.pointer.primary_down()));
        let mut ended = false;
        for event in events {
            match event {
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } if ours && problem.is_none() && !ended => {
                    self.stroke = Some(Sketching { layer: layer.map(|o| o.id), time, on, brush, width, pixel, points: vec![on.to_canvas(pos)], done: 0 });
                }
                Event::PointerMoved(pos) if !ended => {
                    self.stroke.iter_mut().for_each(|s| s.points.push(s.on.to_canvas(pos)));
                }
                Event::PointerButton { button: PointerButton::Primary, pressed: false, .. } | Event::PointerGone => ended = self.stroke.is_some(),
                _ => {}
            }
        }
        if let Some(stroke) = &mut self.stroke {
            if stroke.brush.shape != BrushShape::Eraser {
                paint_stroke(painter, stroke.on, &stroke.line(shift));
            } else if stroke.time != time {
                // What it was to take away is out of sight.
                self.stroke = None;
            } else if stroke.points.len() > stroke.done && layer.is_some_and(|o| o.sketched_on(time)) {
                let points = stroke.points[stroke.done.saturating_sub(1)..].to_vec();
                stroke.done = stroke.points.len();
                out.push(Action::Erase { id: stroke.layer, frame: Some(time), points, width: stroke.width });
            }
        }
        // Or it was let go where nobody saw it.
        if ended || !down {
            self.finish_stroke(engine, shift, out);
        }

        let pointer = response.hover_pos();
        if let Some(at) = pointer.filter(|_| problem.is_none()) {
            let radius = width / pixel / 2.0;
            // As large as what it leaves, or takes away.
            if erasing || radius > 3.0 {
                for (width, color) in [(3.0, Color32::from_black_alpha(120)), (1.0, Color32::WHITE)] {
                    painter.circle_stroke(at, radius, Stroke::new(width, color));
                }
            }
        }
        let text = match (problem, layer) {
            (Some(problem), _) => problem,
            (_, None) if erasing => "No sketch layer".to_owned(),
            (_, None) => format!("Frame {}: starts a new sketch layer", time + 1),
            (_, Some(o)) if o.sketched_on(time) => format!("{}, frame {}", o.name, time + 1),
            (_, Some(o)) if erasing => format!("{}: no sketch on frame {}", o.name, time + 1),
            (_, Some(o)) => format!("{}, frame {}: new sketch", o.name, time + 1),
        };
        // Out of the way of the hand.
        let at = view.rect.center_bottom() - vec2(0.0, 22.0);
        if self.stroke.is_none() && pointer.is_none_or(|p| !Rect::from_center_size(at, vec2(420.0, 90.0)).contains(p)) {
            caption(painter, at, &text);
        }
    }

    /// Keeps what has been drawn so far.
    fn finish_stroke(&mut self, engine: &Engine, shift: bool, out: &mut Actions) {
        let Some(stroke) = self.stroke.take() else { return };
        let line = stroke.line(shift);
        if !line.points.is_empty() && stroke.layer.is_none_or(|id| engine.project.overlay(id).is_some()) {
            out.push(Action::Draw { id: stroke.layer, frame: Some(stroke.time), strokes: vec![line], replace: false });
        }
    }

    /// Whether a path has been begun with the pen, or a stroke with the brush.
    pub fn drawing(&self) -> bool {
        !self.draft.is_empty() || self.stroke.is_some()
    }

    /// Keys that mean something here. True when used.
    pub fn key(&mut self, key: Key, command: Option<Command>, engine: &Engine, out: &mut Actions) -> bool {
        // Undo takes back the last point, not something from before the path was begun.
        if command == Some(Command::Undo) {
            return self.draft.pop().is_some() || self.stroke.take().is_some();
        }
        if engine.tool == Tool::Draw && key == Key::Escape {
            if self.stroke.take().is_none() {
                out.push(Action::SetTool { tool: Tool::Select });
            }
            return true;
        }
        if engine.tool == Tool::Pen {
            match key {
                Key::Enter if self.draft.len() < 2 => {}
                Key::Enter => self.finish_path(engine, out),
                Key::Escape if self.draft.is_empty() => out.push(Action::SetTool { tool: Tool::Select }),
                Key::Escape => self.draft.clear(),
                _ if command == Some(Command::Delete) => drop(self.draft.pop()),
                _ => return false,
            }
            return true;
        }
        // With one point of a path picked, Delete removes that point.
        if let (Some(Command::Delete), Selected::Overlay(id), Some((of, index))) = (command, engine.selected, self.anchor)
            && of == id
            && engine.picked.is_none()
            && engine.keyed.is_empty()
            && let Some((layer, path)) = editable_path(engine, id)
            && path.anchors.len() > 2
            && index < path.anchors.len()
        {
            self.anchor = None;
            out.push(changed(layer, |path| _ = path.anchors.remove(index)));
            return true;
        }
        false
    }

    // ---- Select ----

    fn select(&mut self, ui: &mut Ui, view: View, response: &Response, engine: &Engine, out: &mut Actions) {
        let primary = PointerButton::Primary;
        let modifiers = ui.input(|i| i.modifiers);
        if response.drag_started_by(primary)
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.drag = grab(view, origin, engine);
            match &self.drag {
                Some(drag) if drag.key().is_some() => {
                    // One of those that are selected takes the others along.
                    let new = drag.key().filter(|k| !engine.is_keyed(*k)).map(|k| vec![k]);
                    self.moving = Some(Moving::new(&engine.project, new.as_ref().unwrap_or(&engine.keyed)));
                    out.extend(new.map(|keys| Action::SelectKeyframes { keys }));
                }
                Some(drag) => self.take(drag.item(), drag.anchor(), engine, out),
                None => {}
            }
        }
        if response.dragged_by(primary)
            && let (Some(drag), Some(pointer)) = (&mut self.drag, response.interact_pointer_pos())
        {
            let to = drag.view(view, engine).to_canvas(pointer);
            out.push(match (&drag, &self.moving) {
                (Drag::Key { layer, index }, Some(moving)) => {
                    let by = Value::Two(to - layer.keyframes.position[*index].value.pt());
                    let (layers, _) = moving.to(0, &|p, v| if p == Property::Position { v.plus(by) } else { v });
                    Action::PutKeyframes { layers, select: None }
                }
                _ => drag.moved_to(to, modifiers),
            });
            ui.ctx().set_cursor_icon(drag.cursor(drag.view(view, engine), pointer, true));
        }
        if response.drag_stopped() {
            self.drag = None;
        }
        let Some(pointer) = response.hover_pos() else { return };
        let under = grab(view, pointer, engine);
        if self.drag.is_none() {
            let cursor = under.as_ref().map_or(CursorIcon::Default, |under| under.cursor(under.view(view, engine), pointer, false));
            ui.ctx().set_cursor_icon(cursor);
        }
        if !response.clicked() {
            return;
        }
        match under {
            // On the line itself; on a point there is one already.
            Some(Drag::Path { layer, .. }) if response.double_clicked() => {
                if let Some((segment, t)) = near_path(view, pointer, engine, &layer) {
                    self.anchor = Some((layer.id, segment + 1));
                    out.push(changed(&layer, |path| path.insert_anchor(segment, t)));
                }
            }
            Some(Drag::Key { layer, index }) if modifiers.alt => out.push(rounded(&layer, index)),
            Some(drag) if drag.key().is_some() => {
                let key = drag.key().into_iter();
                let keys = if modifiers.shift { toggled(&engine.keyed, key) } else { key.collect() };
                out.push(Action::SelectKeyframes { keys });
            }
            Some(Drag::Move { pose, .. }) if response.double_clicked() && pose.layer.is_sketch() => {
                out.push(Action::SetTool { tool: Tool::Draw });
            }
            // Alt-click switches a point between a corner and a curve.
            Some(Drag::Anchor { layer, index }) if modifiers.alt => {
                out.push(changed(&layer, |path| toggle_corner(path, index)));
            }
            Some(Drag::Part { .. }) => {
                let time = engine.project.time_of(engine.slot());
                let on = |o: &&Overlay| laid_over(engine, o) && !o.locked && o.is_seen(time, engine.project.fps) && hits(view, engine, o, pointer);
                let item = engine.project.front_first().into_iter().find(on).map_or(Selected::None, |o| Selected::Overlay(o.id));
                self.anchor = None;
                out.push(Action::Select { item });
            }
            Some(drag) => self.take(drag.item(), drag.anchor(), engine, out),
            None => {
                self.anchor = None;
                out.push(Action::Select { item: Selected::None });
            }
        }
    }

    /// Selects what was clicked or grabbed.
    fn take(&mut self, item: Selected, anchor: Option<(u64, usize)>, engine: &Engine, out: &mut Actions) {
        self.anchor = anchor;
        if engine.selected != item || engine.picked.is_some() || !engine.keyed.is_empty() && self.drag.is_none() {
            out.push(Action::Select { item });
        }
    }
}

/// Whether a layer is to be seen over the angle that is shown. When only the film plays, references are not.
fn laid_over(engine: &Engine, overlay: &Overlay) -> bool {
    !overlay.is_sound() && engine.project.is_on(overlay) && (overlay.in_film() || !engine.pictures_only())
}

/// Whether a point of the screen is on a layer: in its picture, or near one of its strokes.
fn hits(view: View, engine: &Engine, layer: &Overlay, at: Pos2) -> bool {
    let on = view.on(engine, layer);
    let p = on.to_canvas(at);
    if !layer.is_sketch() {
        return layer.contains(p, engine.project.aspect());
    }
    let near = GRAB * 0.8 * on.point(at);
    layer.strokes_at(engine.time()).is_some_and(|strokes| strokes.iter().any(|s| s.is_near(p, near)))
}

/// The chosen layer, if its position has keyframes that can be seen and changed.
fn moving(engine: &Engine) -> Option<&Overlay> {
    engine.chosen().filter(|o| !o.locked && laid_over(engine, o) && !o.keyframes.position.is_empty())
}

/// What the brush makes of where the pointer was. Shift keeps lines at steps of 15°, and boxes square.
fn shaped(shape: BrushShape, points: &[Pt], pixel: f32, shift: bool) -> Vec<Pt> {
    let (Some(&from), Some(&to)) = (points.first(), points.last()) else { return Vec::new() };
    let by = to - from;
    let straight = || {
        let turn = (by.y.atan2(by.x).to_degrees() / 15.0).round() * 15.0;
        from + if shift { pt(by.len(), 0.0).rotated(turn.to_radians()) } else { by }
    };
    let corner = || {
        let side = by.x.abs().max(by.y.abs());
        from + if shift { pt(side.copysign(by.x), side.copysign(by.y)) } else { by }
    };
    match shape {
        BrushShape::Pencil => sketch::smooth(points, pixel),
        // A click makes none of the others.
        _ if by.len() < 3.0 * pixel => Vec::new(),
        BrushShape::Line | BrushShape::Arrow => vec![from, straight()],
        BrushShape::Rectangle => sketch::rectangle(from, corner()),
        BrushShape::Ellipse => sketch::ellipse(from, corner()),
        BrushShape::Eraser => Vec::new(),
    }
}

/// The selection with these added, or without them if they are in it.
pub fn toggled(selected: &[KeyRef], keys: impl IntoIterator<Item = KeyRef>) -> Vec<KeyRef> {
    let keys: Vec<KeyRef> = keys.into_iter().collect();
    let gone = keys.iter().all(|k| selected.contains(k));
    selected.iter().copied().filter(|k| !gone || !keys.contains(k)).chain(keys.iter().copied().filter(|k| !gone && !selected.contains(k))).collect()
}

/// The keyframes of the position, as the points of a path.
fn stops(layer: &Overlay) -> Vec<Anchor> {
    layer.keyframes.position.iter().map(|k| Anchor { p: k.value.pt(), h_in: k.h_in, h_out: k.h_out }).collect()
}

fn with_stop(layer: &Overlay, index: usize, change: impl FnOnce(&mut Keyframe)) -> Action {
    let mut keyframes = layer.keyframes.clone();
    keyframes.position.get_mut(index).map(change);
    Action::PutKeyframes { layers: vec![LayerKeyframes { id: layer.id, keyframes }], select: None }
}

/// Switches the path at a keyframe between a corner and a curve.
fn rounded(layer: &Overlay, index: usize) -> Action {
    let mut path = MotionPath { anchors: stops(layer), ..Default::default() };
    toggle_corner(&mut path, index);
    with_stop(layer, index, |k| (k.h_in, k.h_out) = (path.anchors[index].h_in, path.anchors[index].h_out))
}

/// What a press at `at` would take hold of.
fn grab(view: View, at: Pos2, engine: &Engine) -> Option<Drag> {
    let p = &engine.project;
    let here = view.to_canvas(at);
    let nearest = |mut near: Vec<(f32, Drag)>| {
        // A point wins a tie: a handle may be very short.
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.into_iter().next().filter(|(distance, _)| *distance <= GRAB).map(|(_, drag)| drag)
    };
    let points = |view: View, anchors: &[Anchor], point: &dyn Fn(usize) -> Drag, handle: &dyn Fn(usize, bool) -> Drag| {
        let mut near = Vec::new();
        for (index, a) in anchors.iter().enumerate() {
            near.push((view.to_screen(a.p).distance(at), point(index)));
            for (out, h, used) in [(true, a.h_out, index + 1 < anchors.len()), (false, a.h_in, index > 0)] {
                if used && h != Pt::default() {
                    near.push((view.to_screen(a.p + h).distance(at), handle(index, out)));
                }
            }
        }
        nearest(near)
    };
    if let Selected::Overlay(id) = engine.selected
        && let Some((layer, path)) = editable_path(engine, id)
    {
        let on = view.on(engine, layer);
        let point = |index| Drag::Anchor { layer: layer.clone(), index };
        if let Some(drag) = points(on, &path.anchors, &point, &|index, out| Drag::Handle { layer: layer.clone(), index, out }) {
            return Some(drag);
        }
        // The line of the chosen one, whatever is in front of it.
        if near_path(view, at, engine, layer).is_some() {
            return Some(Drag::Path { layer: layer.clone(), from: on.to_canvas(at) });
        }
    }
    let usable = |o: &&Overlay| !o.locked && laid_over(engine, o);
    let time = engine.time();
    let shown = |o: &Overlay| o.is_seen(time as usize, p.fps);
    let pose = |o: &Overlay| (Pose::of(o, time), view.around(engine, o).to_canvas(at));
    if let Some(o) = engine.chosen().filter(usable).filter(|o| shown(o)) {
        let on = view.on(engine, o);
        if rotate_knob(on, o, p.aspect()).distance(at) <= GRAB {
            let (pose, from) = pose(o);
            return Some(Drag::Rotate { pose, last: from, turned: 0.0 });
        }
        if o.corners(p.aspect()).iter().any(|c| on.near(*c, at)) {
            let (pose, from) = pose(o);
            return Some(Drag::Scale { pose, from });
        }
    }
    if let Some(o) = moving(engine) {
        let point = |index| Drag::Key { layer: o.clone(), index };
        let around = view.around(engine, o);
        let drag = points(around, &stops(o), &point, &|index, out| Drag::KeyHandle { layer: o.clone(), index, out });
        // Where the layer itself is now, one means that, and not a keyframe of another moment that is there too.
        let here = shown(o) && around.near(o.value(Property::Position, time as f64).pt(), at);
        let other = |d: &Drag| d.key().is_some_and(|k| k.frame != time && !engine.is_keyed(k));
        if let Some(drag) = drag.filter(|d| !(here && matches!(d, Drag::Key { .. }) && other(d))) {
            return Some(drag);
        }
    }
    // Paths are thin, so they are found through a picture that lies on them.
    let layers: Vec<&Overlay> = p.front_first().into_iter().filter(usable).collect();
    let points = |o: &&Overlay| o.path.as_ref()?.anchors.iter().position(|a| view.on(engine, o).near(a.p, at));
    if let Some((layer, index)) = layers.iter().find_map(|o| Some((*o, points(o)?))) {
        return Some(Drag::Anchor { layer: layer.clone(), index });
    }
    if let Some(layer) = layers.iter().find(|o| near_path(view, at, engine, o).is_some()) {
        return Some(Drag::Path { layer: (*layer).clone(), from: view.on(engine, layer).to_canvas(at) });
    }
    let overlay = layers.into_iter().find(|o| shown(o) && hits(view, engine, o, at));
    // The bright part is what one takes hold of, unless a reference was chosen before.
    let chosen = |o: &Overlay| engine.selected == Selected::Overlay(o.id);
    if let Some(overlay) = overlay.filter(|o| p.shape.is_none() || chosen(o)) {
        let (pose, from) = pose(overlay);
        return Some(Drag::Move { pose, from });
    }
    let shape = p.shape?;
    let ((w, h), (width, height)) = (p.film_size(p.view), p.size_of(p.view));
    let room = pt((width - w) as f32 / height as f32, (height - h) as f32 / height as f32);
    (room.len() > 0.01 && view.rect.contains(at)).then_some(Drag::Part {
        shape,
        at: p.part_at(time as usize),
        frame: p.shape_moves.then(|| p.frame_near(engine.slot())).flatten(),
        from: here,
        room,
    })
}

impl Drag {
    /// `held`: while it is dragged, rather than before.
    fn cursor(&self, view: View, pointer: Pos2, held: bool) -> CursorIcon {
        match self {
            Drag::Anchor { .. } | Drag::Handle { .. } | Drag::Key { .. } | Drag::KeyHandle { .. } => CursorIcon::Crosshair,
            Drag::Path { .. } | Drag::Move { .. } => CursorIcon::Move,
            Drag::Scale { pose, .. } => {
                let d = pointer - view.to_screen(pose.now.center);
                if d.x * d.y > 0.0 { CursorIcon::ResizeNwSe } else { CursorIcon::ResizeNeSw }
            }
            Drag::Rotate { .. } | Drag::Part { .. } if held => CursorIcon::Grabbing,
            Drag::Rotate { .. } | Drag::Part { .. } => CursorIcon::Grab,
        }
    }

    fn item(&self) -> Selected {
        match self {
            Drag::Part { .. } => Selected::None,
            Drag::Anchor { layer, .. } | Drag::Handle { layer, .. } | Drag::Path { layer, .. } | Drag::Key { layer, .. } | Drag::KeyHandle { layer, .. } => {
                Selected::Overlay(layer.id)
            }
            Drag::Move { pose, .. } | Drag::Scale { pose, .. } | Drag::Rotate { pose, .. } => Selected::Overlay(pose.layer.id),
        }
    }

    /// The view in whose units it is dragged.
    fn view(&self, view: View, engine: &Engine) -> View {
        match self {
            Drag::Part { .. } => view,
            Drag::Anchor { layer, .. } | Drag::Handle { layer, .. } | Drag::Path { layer, .. } => view.on(engine, layer),
            Drag::Key { layer, .. } | Drag::KeyHandle { layer, .. } => view.around(engine, layer),
            Drag::Move { pose, .. } | Drag::Scale { pose, .. } | Drag::Rotate { pose, .. } => view.around(engine, &pose.layer),
        }
    }

    /// The keyframe it is about, if any.
    fn key(&self) -> Option<KeyRef> {
        let (Drag::Key { layer, index } | Drag::KeyHandle { layer, index, .. }) = self else { return None };
        Some(KeyRef { layer: layer.id, property: Property::Position, frame: layer.start + layer.keyframes.position.get(*index)?.at })
    }

    /// The point of a path it is about, if any.
    fn anchor(&self) -> Option<(u64, usize)> {
        match self {
            Drag::Anchor { layer, index } | Drag::Handle { layer, index, .. } => Some((layer.id, *index)),
            _ => None,
        }
    }

    fn moved_to(&mut self, to: Pt, modifiers: Modifiers) -> Action {
        match self {
            Drag::Part { shape, at, frame, from, room } => {
                let by = to - *from;
                let moved = if room.x > room.y { by.x / room.x } else { by.y / room.y };
                let to = (*at + moved).clamp(0.0, 1.0);
                if let Some(frame) = *frame {
                    return Action::SetPart { frame, at: Some(to) };
                }
                // The middle is what most people want, so it holds on a little.
                Action::SetShape { shape: Some(*shape), at: if (to - 0.5).abs() < 0.03 { 0.5 } else { to } }
            }
            Drag::Anchor { layer, index } => changed(layer, |path| path.anchors[*index].p = to),
            Drag::Handle { layer, index, out } => changed(layer, |path| {
                let Anchor { p, h_in, h_out } = &mut path.anchors[*index];
                pull(to - *p, *out, modifiers.alt, h_in, h_out);
            }),
            Drag::Key { layer, index } => with_stop(layer, *index, |k| k.value = Value::Two(to)),
            Drag::KeyHandle { layer, index, out } => with_stop(layer, *index, |k| pull(to - k.value.pt(), *out, modifiers.alt, &mut k.h_in, &mut k.h_out)),
            Drag::Path { layer, from } => changed(layer, |path| {
                for a in &mut path.anchors {
                    a.p = a.p + (to - *from);
                }
            }),
            Drag::Move { pose, from } => pose.changed(|o| o.center = o.center + (to - *from)),
            Drag::Scale { pose, from } => pose.changed(|o| o.scale = o.scale_by_drag(*from, to, modifiers.alt)),
            Drag::Rotate { pose, last, turned } => {
                let angle = |p: Pt| {
                    let d = p - pose.now.center;
                    d.y.atan2(d.x).to_degrees()
                };
                // A little at a time, as with keyframes it matters how many turns it has made.
                *turned += (angle(to) - angle(*last) + 180.0).rem_euclid(360.0) - 180.0;
                *last = to;
                pose.changed(|o| {
                let mut rotation = o.rotation + *turned;
                if modifiers.shift {
                    rotation = (rotation / 15.0).round() * 15.0;
                }
                if pose.layer.keyframes.rotation.is_empty() {
                    // Into -180..=180, which reads better than 350.
                    rotation = (rotation + 180.0).rem_euclid(360.0) - 180.0;
                }
                o.rotation = rotation;
                })
            }
        }
    }
}

/// Sets one handle of a point, and turns the other one with it unless there is to be a `corner`.
fn pull(handle: Pt, out: bool, corner: bool, h_in: &mut Pt, h_out: &mut Pt) {
    let (this, other) = if out { (h_out, h_in) } else { (h_in, h_out) };
    *this = handle;
    if !corner && let Some(direction) = handle.unit() {
        *other = -direction * other.len();
    }
}

/// The path on a layer that is to be seen and may be changed.
fn editable_path(engine: &Engine, id: u64) -> Option<(&Overlay, &MotionPath)> {
    let layer = engine.project.overlay(id).filter(|o| !o.locked && laid_over(engine, o))?;
    Some((layer, layer.path.as_ref()?))
}

/// The layer with a change to its path.
fn changed(layer: &Overlay, change: impl FnOnce(&mut MotionPath)) -> Action {
    let mut overlay = layer.clone();
    overlay.path.as_mut().map(change);
    Action::PutOverlay { overlay }
}

fn toggle_corner(path: &mut MotionPath, index: usize) {
    let anchors = &path.anchors;
    let here = anchors[index];
    let flat = here.h_in == Pt::default() && here.h_out == Pt::default();
    path.anchors[index] = if flat {
        let before = anchors[index.saturating_sub(1)].p;
        let after = anchors[(index + 1).min(anchors.len() - 1)].p;
        Anchor::smooth(here.p, (after - before) * 0.25)
    } else {
        Anchor::corner(here.p)
    };
}

/// Which segment of the layer's path is right here, and where on it.
fn near_path(view: View, at: Pos2, engine: &Engine, layer: &Overlay) -> Option<(usize, f32)> {
    let (_, path) = editable_path(engine, layer.id)?;
    let on = view.on(engine, layer);
    let (segment, t, _) = path.path().nearest(on.to_canvas(at))?;
    let a = &path.anchors[segment..segment + 2];
    let near = MotionPath { anchors: a.to_vec(), ..Default::default() }.path().point(t);
    (on.to_screen(near).distance(at) <= GRAB * 0.8).then_some((segment, t))
}

fn rotate_knob(view: View, overlay: &Overlay, aspect: f32) -> Pos2 {
    let c = overlay.corners(aspect).map(|c| view.to_screen(c));
    let top = c[0].lerp(c[1], 0.5);
    let up = (top - c[2].lerp(c[3], 0.5)).normalized() * 26.0;
    // Inside the clip where there is no room outside it.
    let inside = view.area.shrink(8.0);
    // And always in sight, however large it is.
    if inside.contains(top + up) { top + up } else { inside.clamp(top - up) }
}

// ---- Painting ----

/// Words where the picture would be, in as many lines as it takes.
fn say(painter: &Painter, rect: Rect, text: String, color: Color32) {
    let size = if rect.width() < 300.0 { 12.0 } else { 15.0 };
    let mut job = eframe::egui::text::LayoutJob::simple(text, FontId::proportional(size), color, (rect.width() - 16.0).max(40.0));
    job.halign = eframe::egui::Align::Center;
    let lines = painter.layout_job(job);
    painter.galley(rect.center() - vec2(0.0, lines.size().y / 2.0), lines, color);
}

/// Paints a picture as large as fits in `rect`, keeping its shape.
pub fn paint_fitted(painter: &Painter, texture: &TextureHandle, rect: Rect, tint: Color32) {
    let aspect = texture.aspect_ratio();
    let size = if rect.width() / rect.height() > aspect {
        vec2(rect.height() * aspect, rect.height())
    } else {
        vec2(rect.width(), rect.width() / aspect)
    };
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(texture.id(), Rect::from_center_size(rect.center(), size), uv, tint);
}

/// Paints the middle of a picture so that it fills `rect`.
pub fn paint_cover(painter: &Painter, texture: &TextureHandle, rect: Rect, radius: f32) {
    let part = rect.aspect_ratio() / texture.aspect_ratio();
    let size = if part < 1.0 { vec2(part, 1.0) } else { vec2(1.0, 1.0 / part) };
    let uv = Rect::from_center_size(pos2(0.5, 0.5), size);
    painter.add(eframe::egui::epaint::RectShape::filled(rect, radius, Color32::WHITE).with_texture(texture.id(), uv));
}

fn paint_skins(painter: &Painter, rect: Rect, engine: &Engine, images: &mut Images) {
    let p = &engine.project;
    // While a picture is taken again, the old one is what to line up with, and only that.
    if engine.slot() == Slot::Live
        && p.onion.enabled
        && let Some(old) = engine.old_picture()
    {
        if let Some(texture) = images.get(&old, Size::View, 1.0).or_else(|| images.any(&old, 1.0)) {
            paint_fitted(painter, &texture, rect, Color32::WHITE.gamma_multiply(p.onion.opacity));
        }
        return;
    }
    for skin in p.onion.skins(p, engine.slot()) {
        let Some(path) = engine.frame_path(skin.frame) else { continue };
        let gain = engine.frame_gain(skin.frame);
        let texture = images.get(&path, Size::View, gain).or_else(|| images.any(&path, gain));
        let Some(texture) = texture else { continue };
        let color = match (p.onion.tint, skin.earlier) {
            (false, _) => Color32::WHITE,
            (true, true) => theme::EARLIER,
            (true, false) => theme::LATER,
        };
        paint_fitted(painter, &texture, rect, color.gamma_multiply(skin.opacity));
    }
}

/// The last seconds before the timer takes a picture, large enough to see from the set: not everyone
/// can hear a click, and hands have to be out of the picture.
fn countdown(painter: &Painter, rect: Rect, at: std::time::Instant) {
    let left = at.saturating_duration_since(std::time::Instant::now()).as_secs_f32();
    if left > 3.0 || left <= 0.0 {
        return;
    }
    let size = rect.height() * 0.45;
    let font = FontId::proportional(size);
    let text = format!("{}", left.ceil());
    let shade = Color32::from_black_alpha(150);
    painter.circle_filled(rect.center(), size * 0.62, shade);
    painter.text(rect.center(), Align2::CENTER_CENTER, text, font, Color32::WHITE);
}

/// The part of the picture that the film shows.
fn film_rect(rect: Rect, engine: &Engine) -> Rect {
    let (p, view) = (&engine.project, engine.project.view);
    let ((w, h), (width, height)) = (p.film_size(view), p.size_of(view));
    let size = rect.size() * vec2(w as f32 / width as f32, h as f32 / height as f32);
    let part = p.part_at(p.time_of(engine.seen()));
    Rect::from_min_size(rect.min + (rect.size() - size) * part, size)
}

/// Covers what the film leaves out: all but when it plays, as one still wants to see a hand there.
fn paint_shape(painter: &Painter, rect: Rect, engine: &Engine) {
    if engine.project.shape.is_none() {
        return;
    }
    let film = film_rect(rect, engine);
    let cover = if engine.playing() { theme::BACKDROP } else { Color32::from_black_alpha(165) };
    let (top, bottom) = (Rect::everything_above(film.top()), Rect::everything_below(film.bottom()));
    let (left, right) = (Rect::everything_left_of(film.left()), Rect::everything_right_of(film.right()));
    for outside in [top, bottom, left.intersect(Rect::everything_below(film.top())), right.intersect(Rect::everything_below(film.top()))] {
        let part = outside.intersect(rect);
        if part.is_positive() {
            painter.rect_filled(part, 0.0, cover);
        }
    }
    if !engine.playing() {
        painter.rect_stroke(film, 0.0, Stroke::new(1.0, Color32::from_white_alpha(120)), StrokeKind::Middle);
    }
}

/// So many upright and level lines, with the same room between all of them.
fn paint_grid(painter: &Painter, rect: Rect, [upright, level]: [u32; 2]) {
    let parts = |lines: u32| (1..=lines).map(move |i| i as f32 / (lines + 1) as f32);
    let upright = parts(upright).map(|part| rect.left() + rect.width() * part).map(|x| [pos2(x, rect.top()), pos2(x, rect.bottom())]);
    let level = parts(level).map(|part| rect.top() + rect.height() * part).map(|y| [pos2(rect.left(), y), pos2(rect.right(), y)]);
    let lines: Vec<_> = upright.chain(level).collect();
    // All dark ones first, or they would cut the light ones where they cross.
    for (width, color) in [(2.0, Color32::from_black_alpha(70)), (1.0, Color32::from_white_alpha(130))] {
        for line in &lines {
            painter.line_segment(*line, Stroke::new(width, color));
        }
    }
}

/// The times that playback comes to next.
pub fn upcoming(engine: &Engine, count: usize) -> impl Iterator<Item = usize> + use<> {
    let (first, last) = engine.playing_span().unwrap_or((0, 0));
    let from = engine.project.time_of(engine.slot()).saturating_sub(first);
    (1..=count.min(last - first)).map(move |ahead| first + (from + ahead) % (last - first + 1))
}

fn paint_overlay(painter: &Painter, view: View, engine: &Engine, images: &mut Images, overlay: &Overlay) {
    let time = engine.project.time_of(engine.slot());
    if engine.playing() {
        for next in upcoming(engine, 8) {
            if let Some(next) = overlay.source_index(next, engine.project.fps) {
                images.prefetch(&engine.overlay_path(overlay, next), Size::View, 1.0);
            }
        }
    }
    let Some(index) = overlay.source_index(time, engine.project.fps) else { return };
    let path = engine.overlay_path(overlay, index);
    let Some(texture) = images.get(&path, Size::View, 1.0) else { return };
    let view = view.on(engine, overlay);
    let color = Color32::WHITE.gamma_multiply(overlay.value(Property::Opacity, time as f64).get(0));
    paint_mesh(painter, &texture, overlay.corners(engine.project.aspect()).map(|c| view.to_screen(c)), color);
}

/// The strokes on this frame. While one draws on the layer: only its own, with those before and after it
/// shining through, as on a light table.
fn paint_sketch(painter: &Painter, view: View, engine: &Engine, images: &mut Images, layer: &Overlay) {
    let time = engine.time();
    let on = view.on(engine, layer);
    let opacity = layer.value(Property::Opacity, time as f64).get(0);
    let Some(sketch) = &layer.sketch else { return };
    let mut paint = |place: i64, strokes: &Arc<Vec<Line>>, tint: Option<Color32>, opacity: f32| {
        let size = painter.ctx().pixels_per_point() / on.point(on.rect.center());
        let Some((texture, from, to)) = images.sheet((layer.id, place), strokes, size, tint.map(|c| [c.r(), c.g(), c.b()])) else { return };
        let corners = [from, pt(to.x, from.y), to, pt(from.x, to.y)].map(|c| on.to_screen(c));
        paint_mesh(painter, &texture, corners, Color32::WHITE.gamma_multiply(opacity));
    };
    let away = engine.playing() || engine.ui.big || engine.ui.simple;
    if engine.tool != Tool::Draw || away || engine.selected != Selected::Overlay(layer.id) {
        let shown = sketch.shown(time - layer.start).map(|i| sketch.sketches[i].at);
        return layer.strokes_at(time).into_iter().for_each(|strokes| paint(shown.unwrap_or(0), strokes, None, opacity));
    }
    let at = time - layer.start;
    for (i, away) in sketch.skins(at) {
        let tint = if away < 0 { theme::EARLIER } else { theme::LATER };
        paint(sketch.sketches[i].at, &sketch.sketches[i].strokes, Some(tint), opacity * 0.6 * 0.65f32.powi(away.abs() - 1));
    }
    if let Some(i) = sketch.own(at) {
        paint(at, &sketch.sketches[i].strokes, None, opacity);
    }
}

/// A picture with its corners at these places, clockwise from top left.
fn paint_mesh(painter: &Painter, texture: &TextureHandle, corners: [Pos2; 4], color: Color32) {
    let mut mesh = Mesh::with_texture(texture.id());
    for (pos, uv) in corners.into_iter().zip([pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)]) {
        mesh.vertices.push(Vertex { pos, uv, color });
    }
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    painter.add(mesh);
}

/// A stroke that is still being drawn.
fn paint_stroke(painter: &Painter, on: View, stroke: &Line) {
    let [r, g, b] = stroke.color;
    let color = Color32::from_rgb(r, g, b);
    let width = (stroke.width / on.point(on.rect.center())).max(1.0);
    for line in stroke.outline() {
        let points: Vec<Pos2> = line.into_iter().map(|p| on.to_screen(p)).collect();
        for end in [points.first(), points.last()].into_iter().flatten() {
            painter.circle_filled(*end, width / 2.0, color);
        }
        painter.line(points, Stroke::new(width, color));
    }
}

/// A line that shows on light and dark pictures alike.
fn outlined(painter: &Painter, points: Vec<Pos2>, width: f32, color: Color32) {
    painter.line(points.clone(), Stroke::new(width + 2.0, Color32::from_black_alpha(130)));
    painter.line(points, Stroke::new(width, color));
}

fn paint_path(painter: &Painter, view: View, path: &MotionPath) {
    let [r, g, b] = path.color;
    let points: Vec<Pos2> = path.path().points().map(|p| view.to_screen(p)).collect();
    if points.len() > 1 {
        outlined(painter, points, 1.5, Color32::from_rgb(r, g, b));
    }
}

/// `every`: for how many frames a picture is up. The marks between two pictures are shorter.
fn paint_ticks(painter: &Painter, view: View, path: &MotionPath, current: Option<usize>, every: usize) {
    let [r, g, b] = path.color;
    let color = Color32::from_rgb(r, g, b);
    paint_path(painter, view, path);
    let marks = path.tick_marks();
    for (i, mark) in marks.iter().enumerate() {
        let now = current == Some(i);
        let long = if now { 1.5 } else if i % every.max(1) == 0 { 1.0 } else { 0.35 };
        let half = mark.normal * (path.tick_length / 2.0 * long);
        let ends = vec![view.to_screen(mark.p - half), view.to_screen(mark.p + half)];
        outlined(painter, ends, if now { 3.0 } else { 1.5 }, if now { Color32::WHITE } else { color });
    }
    if let Some(mark) = current.and_then(|i| marks.get(i)) {
        let at = view.to_screen(mark.p);
        painter.circle(at, 5.0, color, Stroke::new(2.0, Color32::WHITE));
        let label = format!("{}", current.unwrap_or(0) + 1);
        let side = mark.normal * (path.tick_length * 0.75) * if mark.normal.y > 0.0 { -1.0 } else { 1.0 };
        let text_at = view.to_screen(mark.p + side) + vec2(0.0, -9.0);
        let font = FontId::proportional(12.0);
        painter.text(text_at + vec2(1.0, 1.0), Align2::CENTER_CENTER, &label, font.clone(), Color32::BLACK);
        painter.text(text_at, Align2::CENTER_CENTER, &label, font, Color32::WHITE);
    }
}

/// The way of a layer whose position is animated: a dot for each frame, and its keyframes as points.
fn paint_trail(painter: &Painter, view: View, engine: &Engine, layer: &Overlay) {
    let keys = &layer.keyframes.position;
    let (first, last) = (keys[0].at, keys[keys.len() - 1].at.min(keys[0].at + 1000));
    let at = |t: f64| view.to_screen(layer.value(Property::Position, layer.start as f64 + t).pt());
    if last > first {
        let steps = ((last - first) * 4).clamp(24, 1500);
        // Where it jumps there is no way to show.
        let points: Vec<Pos2> = (0..=steps).map(|i| at(first as f64 + (last - first) as f64 * i as f64 / steps as f64)).collect();
        outlined(painter, points, 1.5, ACCENT);
        let now = engine.time() - layer.start;
        for t in first..=last {
            let (radius, color) = if t == now { (4.5, Color32::WHITE) } else { (2.2, ACCENT) };
            painter.circle(at(t as f64), radius, color, Stroke::new(1.0, Color32::from_black_alpha(160)));
        }
    }
    paint_anchors(painter, view, &stops(layer), None, false);
    for (key, stop) in keys.iter().zip(stops(layer)) {
        if engine.is_keyed(KeyRef { layer: layer.id, property: Property::Position, frame: layer.start + key.at }) {
            let square = Rect::from_center_size(view.to_screen(stop.p), Vec2::splat(9.0));
            painter.rect(square, 1.0, ACCENT, Stroke::new(1.0, Color32::BLACK), StrokeKind::Middle);
        }
    }
}

/// `growing`: more points will follow, so the last one's outer handle matters too.
fn paint_anchors(painter: &Painter, view: View, anchors: &[Anchor], current: Option<usize>, growing: bool) {
    let line = Stroke::new(1.0, Color32::from_white_alpha(170));
    for (i, a) in anchors.iter().enumerate() {
        let at = view.to_screen(a.p);
        for (handle, used) in [(a.h_in, i > 0), (a.h_out, i + 1 < anchors.len() || growing)] {
            if used && handle != Pt::default() {
                let end = view.to_screen(a.p + handle);
                painter.line_segment([at, end], line);
                painter.circle(end, 4.0, Color32::WHITE, Stroke::new(1.0, Color32::BLACK));
            }
        }
        let fill = if current == Some(i) { ACCENT } else { Color32::WHITE };
        let square = Rect::from_center_size(at, Vec2::splat(9.0));
        painter.rect(square, 1.0, fill, Stroke::new(1.0, Color32::BLACK), StrokeKind::Middle);
    }
}

fn caption(painter: &Painter, at: Pos2, text: &str) -> Rect {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(13.0), theme::TEXT);
    let rect = Rect::from_center_size(at, galley.size() + vec2(20.0, 10.0));
    painter.rect_filled(rect, 7.0, Color32::from_black_alpha(190));
    painter.galley(rect.min + vec2(10.0, 5.0), galley, theme::TEXT);
    rect
}
