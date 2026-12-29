//! The layers in the timeline: videos, images, sounds and motion paths under the frames. At the left a
//! head for each, to choose, arrange, hide and lock it; at the right its clips, to move, trim and cut.

use super::Actions;
use super::dock;
use super::theme::{self, ACCENT, TEXT, WEAK};
use super::timeline::{GAP, paint_thumb};
use crate::action::{Action, Dialog, Selected, Tool, UiState};
use crate::engine::{Engine, count};
use crate::images::{Images, Size};
use crate::panels::Pane;
use crate::shortcuts::Command;
use eframe::egui::epaint::Mesh;
use eframe::egui::{
    self, Align, Align2, Button, Color32, CursorIcon, FontId, Painter, PointerButton, Pos2, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, pos2, vec2,
};
use egui_phosphor::regular as icon;
use stopenmotion_core::{Kind, MotionPath, Overlay, Project};

/// Width of the heads in a timeline that is as wide as this.
pub fn head_width(timeline: f32) -> f32 {
    match timeline {
        w if w > 560.0 => 196.0,
        w if w > 420.0 => 132.0,
        _ => 74.0,
    }
}
/// Below this there is no room for a lock, or for words on the button that adds layers.
const HEAD: f32 = 196.0;
const ROW: f32 = 30.0;
/// With room for the words above the waveform.
const SPOKEN_ROW: f32 = 50.0;
const WORDS: f32 = 17.0;
/// Under the last layer, to drop one there.
const SPACE: f32 = 4.0;
const EDGE: f32 = 7.0;

#[derive(Default)]
pub struct Layers {
    drag: Option<Drag>,
    /// The layer whose head is being dragged to another place.
    arranging: Option<usize>,
    /// Where the context menu was opened: the clip, if there is one, the time, and the slot.
    menu: Option<(Option<u64>, usize, usize)>,
    /// How far down they are scrolled.
    scroll: f32,
    /// What was chosen last, to bring it into sight once.
    seen: Selected,
}

#[derive(Clone, Copy)]
enum Drag {
    /// With how far into the clip it was grabbed, in frames.
    Move { id: u64, grip: i64 },
    Trim { id: u64, end: bool },
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Start,
    Middle,
    End,
}

fn spoken(engine: &Engine, o: &Overlay) -> bool {
    engine.sound(o).and_then(|s| s.words.as_ref()).is_some_and(|w| !w.words.is_empty())
}

/// Top and bottom of each layer, from the top of the first.
fn rows(engine: &Engine) -> Vec<(f32, f32)> {
    let project = &engine.project;
    let mut top = 0.0;
    (0..project.rows())
        .map(|row| {
            let tall = project.overlays.iter().any(|o| o.row == row && spoken(engine, o));
            top += if tall { SPOKEN_ROW } else { ROW };
            (top - if tall { SPOKEN_ROW } else { ROW }, top)
        })
        .collect()
}

/// What kind of layer it is, as the user calls it.
pub fn kind(o: &Overlay) -> (&'static str, &'static str) {
    match o.kind {
        Kind::Sound => (icon::WAVEFORM, "Audio"),
        Kind::Path => (icon::BEZIER_CURVE, "Motion path"),
        Kind::Picture if o.count > 1 => (icon::FILM_STRIP, "Video"),
        Kind::Picture => (icon::IMAGE, "Image"),
    }
}

/// The clip that stands for its layer: the chosen one, the one at the playhead, or the first.
fn front(engine: &Engine, row: usize) -> Option<&Overlay> {
    let project = &engine.project;
    let time = project.time_of(engine.slot()) as i64;
    let clips = || project.front_first().into_iter().filter(move |o| o.row == row);
    clips()
        .find(|o| engine.selected == Selected::Overlay(o.id))
        .or_else(|| clips().find(|o| o.start <= time && o.end(project.fps).is_none_or(|end| time < end)))
        .or_else(|| clips().next())
}

/// Where things are on screen.
struct Layout<'a> {
    project: &'a Project,
    /// Left edge of the first slot.
    left: f32,
    cell: f32,
    /// Top and bottom of each row.
    rows: Vec<(f32, f32)>,
}

impl Layout<'_> {
    fn new(engine: &Engine, top: f32, left: f32, cell: f32) -> Layout<'_> {
        let rows = rows(engine).into_iter().map(|(from, to)| (top + from, top + to)).collect();
        Layout { project: &engine.project, left, cell, rows }
    }

    fn x(&self, pos: i64) -> f32 {
        self.left + pos.max(0) as f32 * self.cell
    }

    /// The left edge of what starts at `time`. The live slot counts to the clip that covers it.
    fn start_x(&self, time: i64) -> f32 {
        let live = time == self.project.live_at as i64;
        self.x(if live { time } else { self.project.pos_at(time) })
    }

    /// Where a moment within a frame is.
    fn moment_x(&self, time: f64) -> f32 {
        self.start_x(time.floor() as i64) + time.rem_euclid(1.0) as f32 * self.cell
    }

    fn moment(&self, x: f32) -> f64 {
        let slots = ((x - self.left) / self.cell) as f64;
        self.project.time_at(slots.floor() as i64) as f64 + slots.rem_euclid(1.0)
    }

    fn rect(&self, start: i64, end: Option<i64>, row: usize) -> Rect {
        let last = end.map_or(self.project.last_pos() as i64, |end| self.project.pos_at(end - 1));
        let (top, bottom) = self.rows.get(row).copied().unwrap_or_default();
        let left = self.start_x(start);
        Rect::from_min_max(pos2(left, top + 1.0), pos2((self.x(last + 1) - GAP).max(left + 1.0), bottom - 1.0))
    }

    fn clip_rect(&self, o: &Overlay) -> Rect {
        self.rect(o.start, o.end(self.project.fps), o.row)
    }

    fn slot(&self, x: f32) -> i64 {
        ((x - self.left) / self.cell).floor() as i64
    }

    fn time(&self, x: f32) -> i64 {
        self.project.time_at(self.slot(x))
    }

    /// One past the last for a new row.
    fn row(&self, y: f32) -> usize {
        self.rows.iter().position(|(_, bottom)| y < *bottom).unwrap_or(self.rows.len())
    }

    fn at(&self, p: Pos2) -> Option<(&Overlay, Part)> {
        let clips = self.project.front_first();
        let (o, rect) = clips.into_iter().map(|o| (o, self.clip_rect(o))).find(|(_, r)| r.contains(p))?;
        let edge = EDGE.min(rect.width() / 3.0);
        let part = if o.locked {
            Part::Middle
        } else if p.x < rect.left() + edge {
            Part::Start
        } else if p.x > rect.right() - edge {
            Part::End
        } else {
            Part::Middle
        };
        Some((o, part))
    }
}

impl Layers {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Call before the rest: scrolls when the wheel turns over `area`, and to what was just chosen.
    pub fn scroll(&mut self, ui: &mut Ui, area: Rect, engine: &Engine) {
        let rows = rows(engine);
        let all = rows.last().map_or(0.0, |r| r.1) + SPACE;
        let most = (all - area.height()).max(0.0);
        if most > 0.0 && ui.rect_contains_pointer(area) {
            ui.input_mut(|i| {
                let by = i.smooth_scroll_delta;
                if by.y.abs() > by.x.abs() {
                    self.scroll -= by.y;
                    // Or the frames would go sideways as well.
                    i.smooth_scroll_delta.y = 0.0;
                }
            });
        }
        if self.seen != engine.selected {
            self.seen = engine.selected;
            if let Selected::Overlay(id) = engine.selected
                && let Some((top, bottom)) = engine.project.overlay(id).and_then(|o| rows.get(o.row))
            {
                self.scroll = self.scroll.min(*top).max(bottom - area.height());
            }
        }
        self.scroll = self.scroll.clamp(0.0, most);
    }

    /// The line above the heads: adds layers, and shows or hides all of them.
    pub fn title(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        ui.spacing_mut().button_padding = vec2(7.0, 1.0);
        ui.spacing_mut().interact_size.y = 24.0;
        let text = if ui.available_width() > 130.0 { format!("{}  Add layer", icon::PLUS) } else { icon::PLUS.to_owned() };
        let add = ui.menu_button(text, |ui| {
            ui.set_min_width(190.0);
            add_entries(ui, engine, None, out);
        });
        add.response.on_hover_text("Add layer").accessible_name("Add layer");
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            let on = engine.project.show_overlays;
            let (symbol, verb) = if on { (icon::EYE, "Hide") } else { (icon::EYE_SLASH, "Show") };
            let all = Button::new(RichText::new(symbol).size(15.0).color(if on { TEXT } else { ACCENT })).fill(Color32::TRANSPARENT).min_size(vec2(25.0, 24.0));
            let tip = engine.hint(&format!("{verb} all visual layers"), Command::Layers);
            if ui.add(all).on_hover_text(&tip).accessible_name(tip).clicked() {
                out.push(Action::ShowOverlays { on: !on });
            }
        });
    }

    /// The heads, one for each layer.
    pub fn heads(&mut self, ui: &mut Ui, area: Rect, engine: &Engine, out: &mut Actions) {
        let project = &engine.project;
        let rows: Vec<(f32, f32)> = rows(engine).into_iter().map(|(a, b)| (area.top() - self.scroll + a, area.top() - self.scroll + b)).collect();
        let sight = area.intersect(ui.clip_rect());
        // Under the heads. Only for its menu, so it is no control that one could go to.
        let ground = ui.interact(area, ui.scope_id().with("heads"), Sense::CLICK);
        ground.context_menu(|ui| {
            ui.set_min_width(190.0);
            ui.weak("Add layer");
            add_entries(ui, engine, None, out);
            dock::panel_entry(ui, engine, Pane::Timeline, out);
        });
        for (row, (top, bottom)) in rows.iter().copied().enumerate() {
            let rect = Rect::from_x_y_ranges(area.x_range(), top..=bottom);
            let Some(clip) = front(engine, row).filter(|_| rect.intersects(sight)) else { continue };
            let chosen = engine.selected == Selected::Overlay(clip.id);
            let mut head = ui.new_child(UiBuilder::new().id_salt(("head", clip.id)).max_rect(rect.shrink2(vec2(6.0, 0.0))).layout(egui::Layout::right_to_left(Align::Center)));
            head.set_clip_rect(sight);
            let r = head.interact(rect, head.scope_id().with("layer"), Sense::click_and_drag());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, format!("Layer {}", clip.name)));
            // Before its buttons, which are on top of it and have their own.
            if r.hovered() {
                head.ctx().set_cursor_icon(if rows.len() > 1 { CursorIcon::Grab } else { CursorIcon::PointingHand });
            }
            let painter = head.painter().clone();
            let fill = if chosen { theme::CHOSEN } else if r.hovered() { theme::RAISED } else { theme::PANEL };
            painter.rect_filled(rect.shrink2(vec2(0.0, 0.5)), 0.0, fill);
            painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, theme::LINE));

            head.spacing_mut().item_spacing.x = 0.0;
            head.spacing_mut().button_padding = vec2(4.0, 2.0);
            let small = |ui: &mut Ui, symbol: &str, name: String, lit: bool| {
                let text = RichText::new(symbol).size(15.0).color(if lit { ACCENT } else { TEXT });
                ui.add(Button::new(text).fill(Color32::TRANSPARENT).min_size(vec2(25.0, 24.0))).on_hover_text(&name).accessible_name(name).clicked()
            };
            let (symbol, verb) = if clip.locked { (icon::LOCK_SIMPLE, "Unlock") } else { (icon::LOCK_SIMPLE_OPEN, "Lock") };
            // Also one that is narrow says that it is locked.
            let room = area.width() > HEAD - 4.0 || clip.locked && area.width() > 100.0;
            if room && small(&mut head, symbol, format!("{verb} {}", clip.name), clip.locked) {
                out.push(Action::SetLayer { row, visible: None, locked: Some(!clip.locked) });
            }
            let (symbol, verb) = match (clip.is_sound(), clip.visible) {
                (true, true) => (icon::SPEAKER_HIGH, "Mute"),
                (true, false) => (icon::SPEAKER_SLASH, "Unmute"),
                (false, true) => (icon::EYE, "Hide"),
                (false, false) => (icon::EYE_SLASH, "Show"),
            };
            if small(&mut head, symbol, format!("{verb} {}", clip.name), !clip.visible) {
                out.push(Action::SetLayer { row, visible: Some(!clip.visible), locked: None });
            }
            let shown = clip.visible && project.shows(clip) && (clip.is_sound() || project.show_overlays);
            let color = if shown { TEXT } else { WEAK.gamma_multiply(0.7) };
            let left = rect.left() + 10.0;
            painter.text(pos2(left, rect.center().y), Align2::LEFT_CENTER, kind(clip).0, FontId::proportional(15.0), if shown { WEAK } else { color });
            let name = if engine.finding_words(clip) { "Transcribing…".to_owned() } else { super::in_order(&clip.name) };
            let room = Rect::from_x_y_ranges(left + 24.0..=head.cursor().right() - 4.0, rect.y_range());
            if area.width() > 100.0 {
                painter.with_clip_rect(room.intersect(sight)).text(room.left_center(), Align2::LEFT_CENTER, name, FontId::proportional(13.0), color);
            }

            if r.clicked() || r.drag_started_by(PointerButton::Primary) || r.secondary_clicked() {
                out.push(Action::Select { item: Selected::Overlay(clip.id) });
            }
            if r.drag_started_by(PointerButton::Primary) {
                self.arranging = Some(row);
            }
            r.context_menu(|ui| {
                ui.set_min_width(190.0);
                ui.weak(&clip.name);
                arrange(ui, engine, row, out);
                ui.separator();
                if ui.add_enabled(!clip.locked, Button::new("Delete")).clicked() {
                    out.push(Action::DeleteOverlay { id: clip.id });
                }
                ui.separator();
                ui.menu_button("Add layer", |ui| add_entries(ui, engine, None, out));
                dock::panel_entry(ui, engine, Pane::Timeline, out);
            });
            r.on_hover_text(format!("{}: {}\nDrag to reorder. The top layer is in front.", kind(clip).1, clip.name));
        }
        self.arrange_by_drag(ui, &rows, sight, out);
    }

    fn arrange_by_drag(&mut self, ui: &Ui, rows: &[(f32, f32)], sight: Rect, out: &mut Actions) {
        let Some(from) = self.arranging.filter(|from| *from < rows.len()) else {
            self.arranging = None;
            return;
        };
        let (at, released, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_released(), i.pointer.primary_down()));
        if let Some(at) = at {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            // The gap nearest the pointer, then what that makes of the layer's place.
            let gap = rows.iter().position(|(a, b)| at.y < (a + b) / 2.0).unwrap_or(rows.len());
            let to = if gap > from { gap - 1 } else { gap };
            let y = rows.get(gap).map_or(rows[rows.len() - 1].1, |r| r.0);
            ui.painter().with_clip_rect(sight.expand(2.0)).hline(sight.x_range(), y, Stroke::new(3.0, ACCENT));
            if released && to != from {
                out.push(Action::MoveLayer { row: from, to });
            }
        }
        if !down {
            self.arranging = None;
        }
    }

    /// `left` is where the first slot begins, `cell` how wide one is.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self, ui: &Ui, area: Rect, left: f32, cell: f32, engine: &Engine, images: &mut Images, out: &mut Actions,
    ) {
        let project = &engine.project;
        let layout = Layout::new(engine, area.top() - self.scroll, left, cell);
        let r = ui.interact(area, ui.scope_id().with("clips"), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Layer clips"));
        if r.hovered() {
            // Beside the clips a click goes to that frame.
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if project.overlays.is_empty() {
            self.drag = None;
            let place = Rect::from_x_y_ranges(ui.clip_rect().x_range(), area.y_range()).shrink2(vec2(12.0, 6.0));
            ui.painter().rect_stroke(place, 6.0, Stroke::new(1.0, theme::LINE), StrokeKind::Inside);
            let text = "No layers. Right-click to add one, or drop video or audio here.";
            ui.painter().text(place.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), WEAK.gamma_multiply(0.8));
            if r.clicked()
                && let Some(p) = r.interact_pointer_pos()
            {
                out.push(Action::Goto { pos: layout.slot(p.x).max(0) as usize });
            }
            return self.menu(&r, &layout, engine, out);
        }

        let painter = ui.painter_at(area.intersect(ui.clip_rect()));
        let here = Rect::from_x_y_ranges(
            layout.x(engine.pos as i64)..=layout.x(engine.pos as i64 + 1) - GAP,
            area.y_range(),
        );
        painter.rect_filled(here, 0.0, Color32::from_white_alpha(14));
        for (_, bottom) in &layout.rows {
            painter.hline(painter.clip_rect().x_range(), *bottom, Stroke::new(1.0, theme::LINE.gamma_multiply(0.6)));
        }
        for clip in project.front_first() {
            let rect = layout.clip_rect(clip);
            if !rect.intersects(painter.clip_rect()) {
                continue;
            }
            match &clip.path {
                Some(path) => paint_easing(&painter, &layout, rect, clip, path),
                None if clip.is_sound() => paint_sound(&painter, &layout, rect, clip, engine),
                None => paint_pictures(&painter, &layout, rect, clip, engine, images),
            }
            paint_frame(&painter, rect, clip, engine);
        }
        painter.vline(here.left(), area.y_range(), Stroke::new(1.5, Color32::WHITE));
        let all = layout.rows.last().map_or(0.0, |r| r.1) - layout.rows.first().map_or(0.0, |r| r.0) + SPACE;
        if all > area.height() {
            // How much there is, and where in it one is.
            let part = area.height() / all;
            let top = area.top() + self.scroll * part;
            let bar = Rect::from_min_size(pos2(painter.clip_rect().right() - 6.0, top), vec2(4.0, area.height() * part));
            painter.rect_filled(bar, 2.0, Color32::from_white_alpha(70));
        }

        self.drag(ui, &r, &layout, &painter, out);
        if r.clicked()
            && let Some(p) = r.interact_pointer_pos()
        {
            out.push(match layout.at(p) {
                Some((clip, _)) => Action::Select { item: Selected::Overlay(clip.id) },
                None => Action::Goto { pos: layout.slot(p.x).max(0) as usize },
            });
        }
        if let Some((clip, part)) = r.hover_pos().and_then(|p| layout.at(p))
            && self.drag.is_none()
        {
            ui.ctx().set_cursor_icon(match part {
                Part::Start | Part::End => CursorIcon::ResizeHorizontal,
                Part::Middle if clip.locked => CursorIcon::PointingHand,
                Part::Middle => CursorIcon::Grab,
            });
            let said = r.hover_pos().and_then(|p| word_at(engine, clip, layout.moment(p.x)));
            let mut tip = describe(clip, project.fps, said);
            if !project.shows(clip) {
                tip += &format!("\n\nIt belongs to {}.", project.angle_name(clip.angle));
            }
            r.clone().on_hover_text_at_pointer(tip);
        }
        self.menu(&r, &layout, engine, out);
    }

    fn drag(&mut self, ui: &Ui, r: &Response, layout: &Layout, painter: &Painter, out: &mut Actions) {
        if r.drag_started_by(PointerButton::Primary)
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
            && let Some((clip, part)) = layout.at(p)
        {
            out.push(Action::Select { item: Selected::Overlay(clip.id) });
            if !clip.locked {
                self.drag = Some(match part {
                    Part::Middle => Drag::Move { id: clip.id, grip: layout.time(p.x) - clip.start },
                    part => Drag::Trim { id: clip.id, end: part == Part::End },
                });
            }
        }
        let Some(drag) = self.drag else { return };
        let project = layout.project;
        // Escape ends a drag too, but without letting go of the button.
        let dropped = r.drag_stopped() && ui.input(|i| i.pointer.primary_released());
        if let Some(p) = r.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos())) {
            match drag {
                Drag::Move { id, grip } => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    let (start, row) = (layout.time(p.x) - grip, layout.row(p.y));
                    // Nearly at the start is meant to be at the start.
                    let start = if (-2..=1).contains(&start) { 0 } else { start };
                    if let (Some(clip), Some(place)) = (project.overlay(id), project.place(id, start, row)) {
                        let length = clip.duration(project.fps);
                        let mut ghost = layout.rect(place.start, length.map(|l| place.start + l), place.row);
                        if place.new_row {
                            // Between two rows.
                            let below = layout.rows.last().map_or(0.0, |r| r.1);
                            let y = layout.rows.get(place.row).map_or(below, |r| r.0);
                            ghost = Rect::from_x_y_ranges(ghost.x_range(), y - 4.0..=y + 4.0);
                        }
                        paint_ghost(painter, ghost, place.start);
                        if dropped {
                            out.push(Action::MoveOverlay { id, start, row: Some(row) });
                        }
                    }
                }
                Drag::Trim { id, end } => {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                    // The gap between slots nearest the pointer.
                    let gap = ((p.x - layout.left) / layout.cell).round() as i64;
                    let (start, end) = if end {
                        (None, Some(project.time_at(gap - 1) + 1))
                    } else {
                        (Some(project.time_at(gap).max(0)), None)
                    };
                    if let Some(clip) = project.trimmed(id, start, end) {
                        paint_ghost(painter, layout.clip_rect(&clip), clip.start);
                        if dropped {
                            out.push(Action::TrimOverlay { id, start, end });
                        }
                    }
                }
            }
        }
        if r.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
            self.drag = None;
        }
    }

    fn menu(&mut self, r: &Response, layout: &Layout, engine: &Engine, out: &mut Actions) {
        if r.secondary_clicked() {
            self.menu = r.interact_pointer_pos().map(|p| {
                let pos = (layout.slot(p.x).max(0) as usize).min(layout.project.last_pos());
                (layout.at(p).map(|(clip, _)| clip.id), layout.time(p.x).max(0) as usize, pos)
            });
            if let Some((Some(id), ..)) = self.menu {
                out.push(Action::Select { item: Selected::Overlay(id) });
            }
        }
        let project = &engine.project;
        let Some((clip, at, pos)) = self.menu else { return };
        let add = format!("Add layer at frame {}", project.time_of(project.slot(pos)) + 1);
        let Some(clip) = clip else {
            r.context_menu(|ui| {
                ui.set_min_width(210.0);
                ui.weak(add);
                add_entries(ui, engine, Some(pos), out);
                dock::panel_entry(ui, engine, Pane::Timeline, out);
            });
            return;
        };
        let Some(clip) = project.overlay(clip) else { return };
        let id = clip.id;
        let inside = |at: usize| {
            !clip.locked && at as i64 > clip.start && clip.end(project.fps).is_none_or(|end| (at as i64) < end)
        };
        r.context_menu(|ui| {
            ui.set_min_width(210.0);
            ui.weak(&clip.name);
            if let Some((word, start)) = word_at(engine, clip, at as f64 + 0.5) {
                let start = start.floor() as usize;
                if ui.button(format!("Go to “{word}”, frame {}", start + 1)).clicked() {
                    out.push(Action::Goto { pos: project.pos_at(start as i64) as usize });
                }
            }
            let cut = |ui: &mut Ui, text: String, at: usize| {
                ui.add_enabled(inside(at), egui::Button::new(format!("{}  {text}", icon::SCISSORS))).clicked()
            };
            if !clip.is_path() && cut(ui, format!("Split at frame {}", at + 1), at) {
                out.push(Action::CutOverlay { id: Some(id), at: Some(at) });
            }
            let playhead = project.time_of(engine.slot());
            if !clip.is_path() && playhead != at && cut(ui, format!("Split at playhead, frame {}", playhead + 1), playhead) {
                out.push(Action::CutOverlay { id: Some(id), at: Some(playhead) });
            }
            let start = egui::Button::new(format!("Move its start to frame {}", playhead + 1));
            if ui.add_enabled(!clip.locked && clip.start != playhead as i64, start).clicked() {
                out.push(Action::MoveOverlay { id, start: playhead as i64, row: None });
            }
            arrange(ui, engine, clip.row, out);
            ui.separator();
            let hide = match (clip.is_sound(), clip.visible) {
                (true, true) => "Mute",
                (true, false) => "Unmute",
                (false, true) => "Hide",
                (false, false) => "Show",
            };
            if ui.button(hide).clicked() {
                out.push(Action::PutOverlay { overlay: Overlay { visible: !clip.visible, ..clip.clone() } });
            }
            if ui.button(if clip.locked { "Unlock" } else { "Lock" }).clicked() {
                out.push(Action::PutOverlay { overlay: Overlay { locked: !clip.locked, ..clip.clone() } });
            }
            if ui.add_enabled(!clip.locked, egui::Button::new("Delete")).clicked() {
                out.push(Action::DeleteOverlay { id });
            }
            ui.separator();
            ui.menu_button(add, |ui| add_entries(ui, engine, Some(pos), out));
            dock::panel_entry(ui, engine, Pane::Timeline, out);
        });
    }
}

/// The entries of a menu that add a layer: at the playhead, or at slot `at`, where the playhead then goes.
pub fn add_entries(ui: &mut Ui, engine: &Engine, at: Option<usize>, out: &mut Actions) {
    ui.set_min_width(190.0);
    let mut add = |action| {
        out.extend(at.map(|pos| Action::Goto { pos }));
        out.push(action);
    };
    if ui.button(format!("{}  Video, image or audio…", icon::FILM_STRIP)).accessible_name("Video, image or audio…").clicked() {
        add(Action::Ui { ui: UiState { dialog: Some(Dialog::ImportOverlay), ..engine.ui.clone() } });
    }
    let path = Button::new(format!("{}  Motion path", icon::BEZIER_CURVE)).shortcut_text(engine.key(Command::Pen));
    if ui.add(path).accessible_name("Motion path").clicked() {
        add(Action::SetTool { tool: Tool::Pen });
    }
    let voice = Button::new(format!("{}  Voice-over", icon::MICROPHONE));
    let tip = "Records during playback, from the playhead or from the start, after a count of three";
    if ui.add_enabled(engine.recording().is_none(), voice).on_hover_text(tip).accessible_name("Record voice-over").clicked() {
        add(Action::StartRecording);
    }
}

/// The entries of a menu that move a layer in front of others or behind them.
fn arrange(ui: &mut Ui, engine: &Engine, row: usize, out: &mut Actions) {
    let last = engine.project.rows() - 1;
    if last == 0 {
        return;
    }
    ui.separator();
    for (name, key, to) in [
        ("Bring to front", None, 0),
        ("Bring forward", Some(Command::LayerForward), row.saturating_sub(1)),
        ("Send backward", Some(Command::LayerBackward), (row + 1).min(last)),
        ("Send to back", None, last),
    ] {
        if ui.add_enabled(to != row, Button::new(name).shortcut_text(key.map(|c| engine.key(c)).unwrap_or_default())).clicked() {
            out.push(Action::MoveLayer { row, to });
        }
    }
}

/// The word being said at a moment, with when it starts. A pause belongs to the word before it.
fn word_at(engine: &Engine, clip: &Overlay, time: f64) -> Option<(String, f64)> {
    let sound = engine.sound(clip).filter(|_| clip.is_sound())?;
    let said = sound.spoken(clip, &engine.project);
    // Half a second is a long pause.
    let word = said.iter().rfind(|w| w.start <= time && time < w.end + engine.project.fps * 0.5)?;
    Some((word.text.to_owned(), word.start))
}

fn describe(clip: &Overlay, fps: f64, said: Option<(String, f64)>) -> String {
    let from = clip.start + 1;
    let span = match clip.end(fps) {
        Some(end) => format!("Frames {from} to {end}, {}", count((end - clip.start) as usize, "frame", "frames")),
        None => format!("From frame {from} on"),
    };
    let help = if clip.locked {
        "Locked"
    } else if clip.is_path() {
        "Drag to move. Drag an end to change how many frames the move takes."
    } else {
        "Drag to move, also to another layer. Drag an end to trim. C splits at the playhead."
    };
    let said = said.map_or(String::new(), |(word, start)| {
        format!("“{word}” starts at frame {}\n\n", start.floor() as i64 + 1)
    });
    format!("{said}{}\n{span}\n\n{help}", clip.name)
}

fn paint_ghost(painter: &Painter, rect: Rect, start: i64) {
    painter.rect(rect, 4.0, ACCENT.gamma_multiply(0.25), Stroke::new(2.0, ACCENT), StrokeKind::Inside);
    if rect.height() > 14.0 {
        let at = rect.left_center() + vec2(8.0, 0.0);
        label(painter, at, &format!("Frame {}", start + 1), Color32::WHITE);
    }
}

fn label(painter: &Painter, at: Pos2, text: &str, color: Color32) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(11.0), color);
    let rect = Align2::LEFT_CENTER.anchor_size(at, galley.size());
    painter.rect_filled(rect.expand2(vec2(4.0, 1.0)), 3.0, Color32::from_black_alpha(170));
    painter.galley(rect.min, galley, color);
}

fn paint_pictures(
    painter: &Painter, layout: &Layout, rect: Rect, clip: &Overlay, engine: &Engine, images: &mut Images,
) {
    let inside = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    painter.rect_filled(rect, 4.0, Color32::from_rgb(36, 50, 66));

    // A strip of its pictures, each as many frames wide as it needs.
    let first = clip.start.max(0);
    let width = rect.height() * clip.width.max(1) as f32 / clip.height.max(1) as f32;
    let every = (width / layout.cell).ceil().max(1.0) as i64;
    let sight = inside.clip_rect();
    let skip = ((sight.left() - layout.start_x(first)) / (every as f32 * layout.cell)).floor().max(1.0) as i64 - 1;
    let mut time = first + skip * every;
    while layout.start_x(time) < sight.right() {
        let part = Rect::from_x_y_ranges(layout.start_x(time)..=layout.start_x(time + every), rect.y_range());
        if let Some(index) = clip.source_index(time as usize, engine.project.fps) {
            let path = engine.overlay_path(clip, index);
            if let Some(texture) = images.get(&path, Size::Thumb, 1.0).or_else(|| images.any(&path, 1.0)) {
                paint_thumb(&inside, &texture, part);
            }
        }
        time += every;
    }
}

/// How far along the path one is at each frame: the easing, with a dot for each tick, where its
/// frame begins.
fn paint_easing(painter: &Painter, layout: &Layout, rect: Rect, clip: &Overlay, path: &MotionPath) {
    let [r, g, b] = path.color;
    let color = Color32::from_rgb(r, g, b);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(44, 38, 28));
    let inside = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let room = rect.shrink2(vec2(0.0, 6.0));
    let points: Vec<Pos2> = (0..path.ticks)
        .map(|i| {
            let along = path.easing.at(i as f32 / (path.ticks - 1).max(1) as f32).clamp(0.0, 1.0);
            pos2(layout.start_x(clip.start + i as i64), room.bottom() - along * room.height())
        })
        .collect();
    if layout.cell > 7.0 {
        points.iter().for_each(|p| _ = painter.circle_filled(*p, 2.5, color));
    }
    inside.line(points, Stroke::new(1.5, color.gamma_multiply(0.7)));
}

/// The waveform, and above it the words, each with a mark where it starts.
fn paint_sound(painter: &Painter, layout: &Layout, rect: Rect, clip: &Overlay, engine: &Engine) {
    let inside = painter.with_clip_rect(rect.shrink(1.0).intersect(painter.clip_rect()));
    painter.rect_filled(rect, 4.0, Color32::from_rgb(28, 44, 38));
    let Some(sound) = engine.sound(clip) else { return };
    let (project, sight) = (&engine.project, inside.clip_rect());
    let words = if rect.height() > 2.0 * WORDS { WORDS } else { 0.0 };

    let (middle, half) = ((rect.top() + words + rect.bottom()) / 2.0, (rect.height() - words) / 2.0 - 2.0);
    let mut wave = Mesh::default();
    let mut x = sight.left().floor();
    while x < sight.right() {
        let (from, to) = (layout.moment(x), layout.moment(x + 1.0));
        if let Some(at) = clip.source_at(from, project.fps) {
            let units = (to - from).max(0.0) * clip.step(project.fps);
            // Quiet speech should be seen too.
            let height = (sound.peak(at, at + units).sqrt() * half * clip.volume.max(0.15)).max(0.5);
            let bar = Rect::from_x_y_ranges(x..=x + 1.0, middle - height..=middle + height);
            wave.add_colored_rect(bar, Color32::from_rgb(98, 178, 140));
        }
        x += 1.0;
    }
    inside.add(wave);

    let said = sound.spoken(clip, project);
    let now = project.time_of(engine.slot()) as f64;
    for (i, word) in said.iter().enumerate() {
        let x = layout.moment_x(word.start);
        let next = said.get(i + 1).map_or(rect.right(), |next| layout.moment_x(next.start));
        if next < sight.left() || x > sight.right() {
            continue;
        }
        let current = word.start < now + 1.0 && word.end > now;
        let color = if current { ACCENT } else { Color32::from_gray(225) };
        inside.vline(x, rect.y_range(), Stroke::new(1.0, color.gamma_multiply(if current { 1.0 } else { 0.55 })));
        if words > 0.0 && next - x > 12.0 {
            let room = Rect::from_x_y_ranges(x + 3.0..=next - 1.0, rect.top()..=rect.top() + words);
            let text = inside.with_clip_rect(room.intersect(sight));
            text.text(room.left_center(), Align2::LEFT_CENTER, word.text, FontId::proportional(11.5), color);
        }
    }
}

/// What all clips have: a border, and their name if there are several.
fn paint_frame(painter: &Painter, rect: Rect, clip: &Overlay, engine: &Engine) {
    let sight = painter.clip_rect();
    let inside = painter.with_clip_rect(rect.intersect(sight));
    let shown = clip.visible && (clip.in_film() || engine.project.show_overlays);
    if !shown || !engine.project.shows(clip) {
        painter.rect_filled(rect, 4.0, Color32::from_black_alpha(170));
    }

    let chosen = engine.selected == Selected::Overlay(clip.id);
    let border = if chosen { Stroke::new(2.0, ACCENT) } else { Stroke::new(1.0, theme::LATER.gamma_multiply(0.7)) };
    painter.rect_stroke(rect, 4.0, border, StrokeKind::Inside);
    if chosen && !clip.locked && rect.width() > 24.0 {
        for x in [rect.left() + 4.0, rect.right() - 4.0] {
            let grip = Rect::from_center_size(pos2(x, rect.center().y), vec2(3.0, rect.height() * 0.45));
            painter.rect_filled(grip, 1.5, ACCENT);
        }
    }
    // The head has the name of its layer. Where that was cut, each part has its own.
    if rect.width() > 40.0 && engine.project.overlays.iter().any(|o| o.row == clip.row && o.id != clip.id) {
        // Stays in sight while part of the clip does.
        let y = if clip.is_sound() { rect.bottom() - 10.0 } else { rect.center().y };
        label(&inside, pos2(rect.left().max(sight.left()) + 12.0, y), &clip.name, TEXT);
    }
}
