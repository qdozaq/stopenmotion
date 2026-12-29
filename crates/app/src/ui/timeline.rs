//! The bottom of the window: transport, scrubber and the strip of frames.

use super::Actions;
use super::canvas::paint_fitted;
use super::dock;
use super::layers::{self, Layers, head_width};
use super::theme::{self, ACCENT, LIVE, TEXT, WEAK, icon_button};
use crate::action::{Action, UiState};
use crate::engine::{Engine, count};
use crate::images::{Images, Size};
use crate::panels::Pane;
use crate::shortcuts::Command;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, DragValue, FontId, Layout, Pos2, Rect, Response,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2,
};
use egui_phosphor::regular as icon;
use stopenmotion_core::Slot;
use stopenmotion_core::project::{MAX_FPS, MIN_FPS};

const BAR: f32 = 48.0;
const RULER: f32 = 24.0;
const CELL: f32 = 66.0;
pub const GAP: f32 = 2.0;

/// The buttons go in two rows where there is no room for one.
fn bar_height(width: f32) -> f32 {
    if width < 860.0 { 2.0 * BAR - 12.0 } else { BAR }
}

#[derive(Default)]
pub struct Timeline {
    /// Playhead and zoom last scrolled to.
    shown: Option<(u64, usize, u32)>,
    drag: Option<Drag>,
    /// Frame a context menu was opened on.
    menu: usize,
    layers: Layers,
    /// The whole film is to be made to fit.
    fit: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Scrub,
    /// With how far from the edge it was grabbed, so that a click alone moves nothing.
    RangeStart(f32),
    RangeEnd(f32),
    /// By id: pictures may arrive while it is being dragged.
    Frame(u64),
    /// The end of the picture this frame belongs to, to hold it longer or shorter.
    Hold(u64),
}

impl Timeline {
    /// Makes the whole film fit, or as much of it as is still worth seeing.
    pub fn fit(&mut self) {
        self.fit = true;
    }

    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, images: &mut Images, out: &mut Actions) {
        let area = ui.max_rect();
        if std::mem::take(&mut self.fit) {
            let slots = (engine.project.frames.len() + 1).max(1) as f32;
            let zoom = ((area.width() - head_width(area.width()) - 24.0) / slots).clamp(12.0, 108.0);
            out.push(Action::Ui { ui: UiState { timeline_zoom: zoom, ..engine.ui.clone() } });
        }
        let bar = Rect::from_min_size(area.min, vec2(area.width(), bar_height(area.width())));
        ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(vec2(12.0, 0.0))), |ui| {
            if transport(ui, engine, out) {
                self.fit = true;
            }
        });
        let strip = Rect::from_min_max(pos2(area.left(), bar.bottom()), area.max);
        ui.painter().rect_filled(strip, 0.0, theme::SUNKEN);
        let head = head_width(area.width());
        let heads = Rect::from_min_max(strip.min, pos2(strip.left() + head, strip.bottom()));
        // Without the scroll bar under the frames.
        let layers = Rect::from_min_max(strip.min + vec2(0.0, RULER + CELL), strip.max - vec2(0.0, 14.0));
        self.layers.scroll(ui, layers, engine);
        ui.scope_builder(UiBuilder::new().max_rect(strip.with_min_x(heads.right())), |ui| {
            ui.set_clip_rect(strip.with_min_x(heads.right()));
            self.strip(ui, layers.height(), engine, images, out);
        });
        ui.painter().rect_filled(heads, 0.0, theme::PANEL);
        ui.painter().vline(heads.right(), heads.y_range(), Stroke::new(1.0, theme::LINE));
        let title = Rect::from_min_size(heads.min, vec2(head, RULER)).shrink2(vec2(8.0, 0.0));
        ui.scope_builder(UiBuilder::new().max_rect(title).layout(Layout::left_to_right(Align::Center)), |ui| {
            self.layers.title(ui, engine, out);
        });
        let frames = Rect::from_min_size(heads.min + vec2(0.0, RULER), vec2(head, CELL));
        let at = frames.left_center() + vec2(10.0, -3.0);
        ui.painter().text(at, Align2::LEFT_CENTER, icon::CAMERA, FontId::proportional(15.0), WEAK);
        if head > 100.0 {
            ui.painter().text(at + vec2(24.0, 0.0), Align2::LEFT_CENTER, "Frames", FontId::proportional(13.0), TEXT);
        }
        ui.painter().hline(heads.x_range(), layers.top(), Stroke::new(1.0, theme::LINE));
        self.layers.heads(ui, layers.with_max_x(heads.right() - 1.0), engine, out);
    }

    fn strip(&mut self, ui: &mut Ui, rows: f32, engine: &Engine, images: &mut Images, out: &mut Actions) {
        let project = &engine.project;
        let slots = project.last_pos() + 1;
        let cell = engine.ui.timeline_zoom;
        const PAD: f32 = 12.0;
        let mut width = slots as f32 * cell + 2.0 * PAD;
        if !project.overlays.is_empty() {
            // Room to drag a clip to past the end.
            width += ui.available_width() * 0.4;
        }
        ScrollArea::horizontal().auto_shrink(false).id_salt(engine.epoch).show_viewport(ui, |ui, visible| {
            let (rect, _) = ui.allocate_exact_size(vec2(width.max(ui.available_width()), RULER + CELL + rows), Sense::hover());
            let left = rect.left() + PAD;
            let x_of = |pos: usize| left + pos as f32 * cell;
            let pos_at = |x: f32| (((x - left) / cell).floor().max(0.0) as usize).min(slots - 1);
            let ruler = Rect::from_min_size(rect.min, vec2(rect.width(), RULER));
            let cells = Rect::from_min_size(rect.min + vec2(0.0, RULER), vec2(rect.width(), CELL));

            let first = ((visible.min.x - PAD) / cell).floor().max(0.0) as usize;
            let last = (((visible.max.x - PAD) / cell).ceil().max(0.0) as usize).min(slots);
            let painter = ui.painter().clone();

            // Ruler: numbers where there is room, and the play range.
            let every = [1, 2, 5, 10, 20, 50, 100, 200, 500].into_iter().find(|n| *n as f32 * cell >= 34.0).unwrap_or(1000);
            if let Some([a, b]) = project.range {
                let band = Rect::from_min_max(
                    pos2(x_of(project.pos_of(Slot::Frame(a))), ruler.top()),
                    pos2(x_of(project.pos_of(Slot::Frame(b)) + 1) - GAP, ruler.bottom()),
                );
                painter.rect_filled(band, 0.0, Color32::from_rgb(58, 44, 18));
                for x in [band.left(), band.right()] {
                    painter.vline(x, band.y_range(), Stroke::new(3.0, ACCENT));
                }
            }
            for pos in first..last {
                if let Slot::Frame(i) | Slot::Empty(i) = project.slot(pos)
                    && (i == 0 || (i + 1).is_multiple_of(every))
                {
                    let at = pos2(x_of(pos) + (cell - GAP) / 2.0, ruler.center().y - 3.0);
                    let color = if pos == engine.pos { TEXT } else { WEAK };
                    painter.text(at, Align2::CENTER_CENTER, i + 1, FontId::proportional(11.0), color);
                }
            }

            let grouped = cell > 20.0;
            for pos in first..last {
                let cell_rect = Rect::from_min_size(pos2(x_of(pos), cells.top()), vec2((cell - GAP).max(1.0), CELL - 6.0));
                let radius = CornerRadius::same(if cell > 20.0 { 4 } else { 0 });
                match project.slot(pos) {
                    Slot::Live => paint_live(ui, cell_rect, radius, engine),
                    Slot::Empty(_) => {
                        painter.rect_stroke(cell_rect, radius, Stroke::new(1.0, theme::LINE), StrokeKind::Inside);
                    }
                    // The rest of a held picture is painted with its first frame.
                    Slot::Frame(i) if grouped && project.held(i).0 < i && pos > first => {}
                    Slot::Frame(i) => {
                        let held = if grouped { project.held(i) } else { (i, i) };
                        let whole = Rect::from_min_max(
                            pos2(x_of(pos) - (i - held.0) as f32 * cell, cell_rect.top()),
                            pos2(x_of(pos) + (held.1 - i + 1) as f32 * cell - GAP, cell_rect.bottom()),
                        );
                        let cell_rect = Rect::from_min_size(whole.min, cell_rect.size());
                        if held.1 > held.0 {
                            paint_hold(&painter, whole, cell, radius);
                        }
                        painter.rect_filled(cell_rect, radius, Color32::BLACK);
                        if engine.frame_path(i).is_none() && cell > 20.0 {
                            let font = FontId::proportional(14.0);
                            painter.text(cell_rect.center(), Align2::CENTER_CENTER, icon::CAMERA_SLASH, font, WEAK);
                        }
                        if let Some(texture) =
                            engine.frame_path(i).and_then(|p| images.get(&p, Size::Thumb, 1.0).or_else(|| images.any(&p, 1.0)))
                        {
                            paint_film_thumb(&painter, &texture, cell_rect, project, project.part_at(i));
                        }
                        let outside = project.range.is_some_and(|[a, b]| i < a || i > b);
                        if outside {
                            painter.rect_filled(whole, radius, Color32::from_black_alpha(150));
                        }
                        let picked = engine.picked.filter(|(a, b)| (*a..=*b).contains(&i));
                        if picked.is_some_and(|(a, _)| project.held(a) != picked.unwrap_or_default()) {
                            painter.rect_filled(whole, radius, ACCENT.gamma_multiply(0.3));
                        }
                        if project.shape.is_some() && project.shape_moves && project.frames[held.0].part.is_some() {
                            let at = whole.left_bottom() + vec2(9.0_f32.min(whole.width() / 2.0), -9.0);
                            painter.circle_filled(at, 8.0, Color32::from_black_alpha(170));
                            painter.text(at, Align2::CENTER_CENTER, icon::CROP, FontId::proportional(12.0), TEXT);
                        }
                        if project.frames[held.0].pin.is_some() {
                            // Never wider than its picture, or one clicks on the one after.
                            let radius = 9.0_f32.min(whole.width() / 2.0);
                            let at = whole.left_top() + vec2(radius + 1.0, radius + 1.0);
                            painter.circle_filled(at, radius, ACCENT);
                            if radius > 7.0 {
                                painter.text(at, Align2::CENTER_CENTER, icon::PUSH_PIN, FontId::proportional(12.0), theme::ON_ACCENT);
                            }
                        }
                        if picked.is_some() {
                            painter.rect_stroke(whole, radius, Stroke::new(1.5, ACCENT), StrokeKind::Inside);
                        }
                    }
                }
                if pos == engine.pos {
                    let color = match project.slot(pos) {
                        Slot::Live => LIVE,
                        Slot::Frame(_) => ACCENT,
                        Slot::Empty(_) => Color32::WHITE,
                    };
                    painter.rect_stroke(cell_rect, radius, Stroke::new(2.0, color), StrokeKind::Inside);
                }
            }
            // Playhead
            let x = x_of(engine.pos) + (cell - GAP) / 2.0;
            painter.add(egui::Shape::convex_polygon(
                vec![pos2(x - 5.0, cells.top() - 6.0), pos2(x + 5.0, cells.top() - 6.0), pos2(x, cells.top())],
                Color32::WHITE,
                Stroke::NONE,
            ));

            let named = |r: Response, name: &str| {
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, name));
                r
            };
            let on_ruler = named(ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag()), "Scrubber");
            let on_cells = named(ui.interact(cells, ui.scope_id().with("cells"), Sense::click_and_drag()), "Frames");
            self.scrub(ui, &on_ruler, engine, &x_of, &pos_at, out);
            if on_ruler.secondary_clicked()
                && let Some(p) = on_ruler.interact_pointer_pos()
            {
                self.menu = pos_at(p.x);
            }
            on_ruler.context_menu(|ui| {
                ui.weak(add_here(project, self.menu));
                layers::add_entries(ui, engine, Some(self.menu), out);
                dock::panel_entry(ui, engine, Pane::Timeline, out);
            });
            self.frames(ui, &on_cells, engine, cells, &x_of, &pos_at, out);
            let below = Rect::from_min_max(cells.left_bottom(), rect.max);
            self.layers.show(ui, below, left, cell, engine, images, out);
            let dragging = self.drag.is_some() || self.layers.dragging();

            // Keep the playhead in sight when it moves, but let the user scroll away from it.
            let now = Some((engine.epoch, engine.pos, cell.to_bits() ^ ui.pixels_per_point().to_bits()));
            // Not from under the pointer while it plays: one could not hit a picture.
            let aimed = engine.playing() && ui.rect_contains_pointer(ui.clip_rect());
            if self.shown != now && !dragging && !aimed {
                let zoomed = self.shown.is_some_and(|s| Some(s.2) != now.map(|n| n.2));
                // With some of what is around it, on both sides.
                let margin = (cell * if engine.playing() { 2.0 } else { 3.0 }).min(ui.clip_rect().width() * 0.3);
                let around = Rect::from_x_y_ranges(x_of(engine.pos) - margin..=x_of(engine.pos) + cell + margin, cells.y_range());
                let align = zoomed.then_some(Align::Center);
                ui.scroll_to_rect_animation(around, align, egui::style::ScrollAnimation::none());
            }
            // Dragging against an end of the strip goes on past it.
            if dragging
                && let Some(p) = ui.input(|i| i.pointer.latest_pos())
            {
                let sight = ui.clip_rect();
                let push = (sight.left() + 30.0 - p.x).max(0.0) - (p.x - sight.right() + 30.0).max(0.0);
                if push != 0.0 {
                    let by = vec2(push.clamp(-40.0, 40.0) * 0.5, 0.0);
                    ui.scroll_with_delta_animation(by, egui::style::ScrollAnimation::none());
                    ui.ctx().request_repaint();
                }
            }
            self.shown = now;
        });
    }

    fn scrub(
        &mut self, ui: &Ui, r: &Response, engine: &Engine, x_of: &dyn Fn(usize) -> f32,
        pos_at: &dyn Fn(f32) -> usize, out: &mut Actions,
    ) {
        let project = &engine.project;
        // The edges of the range, where they can be grabbed.
        let edges = project.range.map(|[a, b]| {
            (x_of(project.pos_of(Slot::Frame(a))), x_of(project.pos_of(Slot::Frame(b)) + 1) - GAP)
        });
        let edge_at = |p: Pos2| {
            let (a, b) = edges?;
            let (near_a, near_b) = ((p.x - a).abs(), (p.x - b).abs());
            if near_a.min(near_b) > 6.0 {
                None
            } else if near_a <= near_b {
                Some(Drag::RangeStart(p.x - a))
            } else {
                Some(Drag::RangeEnd(p.x - b))
            }
        };
        if r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
            self.drag = r.interact_pointer_pos().map(|p| edge_at(p).unwrap_or(Drag::Scrub));
        }
        if let (Some(drag), Some(p)) = (self.drag, r.interact_pointer_pos()) {
            let pos = pos_at(p.x);
            let half = engine.ui.timeline_zoom / 2.0;
            let x = match drag {
                Drag::RangeStart(grip) => p.x - grip + half,
                Drag::RangeEnd(grip) => p.x - grip + GAP - half,
                _ => p.x,
            };
            let frame = match project.slot(pos_at(x)) {
                Slot::Frame(i) => i,
                Slot::Live => project.live_at.saturating_sub(1),
                Slot::Empty(_) => project.frames.len().saturating_sub(1),
            };
            match (drag, project.range) {
                (Drag::Scrub, _) if pos != engine.pos => out.push(Action::Goto { pos }),
                (Drag::RangeStart(_), Some([a, b])) if frame != a && frame <= b => {
                    out.push(Action::SetRange { range: Some([frame, b]) });
                }
                (Drag::RangeEnd(_), Some([a, b])) if frame != b && frame >= a => {
                    out.push(Action::SetRange { range: Some([a, frame]) });
                }
                _ => {}
            }
        }
        // A tap so quick that it was over within one UI frame.
        if r.clicked()
            && self.drag.is_none()
            && let Some(p) = r.interact_pointer_pos()
        {
            out.push(Action::Goto { pos: pos_at(p.x) });
        }
        if !matches!(self.drag, Some(Drag::Frame(_) | Drag::Hold(_))) && !ui.input(|i| i.pointer.primary_down()) {
            self.drag = None;
        }
        if matches!(self.drag, Some(Drag::Scrub | Drag::RangeStart(_) | Drag::RangeEnd(_)))
            || r.hover_pos().is_some_and(|p| edge_at(p).is_some())
        {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        } else if r.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn frames(
        &mut self, ui: &Ui, r: &Response, engine: &Engine, cells: Rect, x_of: &dyn Fn(usize) -> f32,
        pos_at: &dyn Fn(f32) -> usize, out: &mut Actions,
    ) {
        let project = &engine.project;
        let n = project.frames.len();
        // The frame whose picture ends here, where that end can be taken hold of. Only of the one
        // that is chosen or held already, so that moving a picture does not become a guessing game.
        let end_at = |p: Pos2| {
            let near = |i: usize| {
                let (first, last) = project.held(i);
                let end = x_of(project.pos_of(Slot::Frame(last)) + 1) - GAP;
                let chosen = engine.picked == Some((first, last)) || last > first;
                (chosen && engine.ui.timeline_zoom > 20.0 && (end - 9.0..=end + 3.0).contains(&p.x)).then_some(last)
            };
            let here = pos_at(p.x);
            [here, here.saturating_sub(1)].into_iter().find_map(|pos| match project.slot(pos) {
                Slot::Frame(i) => near(i),
                _ => None,
            })
        };
        if r.clicked()
            && let Some(p) = r.interact_pointer_pos()
        {
            let pos = pos_at(p.x);
            let anchor = match engine.slot() {
                Slot::Frame(i) => i,
                Slot::Live => project.live_at.min(n.saturating_sub(1)),
                Slot::Empty(_) => n.saturating_sub(1),
            };
            match project.slot(pos) {
                Slot::Frame(i) if ui.input(|i| i.modifiers.shift) => {
                    out.push(Action::SelectFrames { range: Some([anchor, i]) });
                }
                _ => {
                    // One thing at a time: Delete must not find a sound after the picture.
                    out.push(Action::Select { item: crate::action::Selected::None });
                    out.push(Action::Goto { pos });
                }
            }
        }
        if r.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            self.drag = match (end_at(p), project.slot(pos_at(p.x))) {
                // By its first frame, as the others may go.
                (Some(i), _) => Some(Drag::Hold(project.frames[project.held(i).0].id)),
                (None, Slot::Frame(i)) => Some(Drag::Frame(project.frames[i].id)),
                _ => None,
            };
        }
        if self.drag.is_none()
            && let Some(p) = r.hover_pos()
        {
            ui.ctx().set_cursor_icon(match project.slot(pos_at(p.x)) {
                _ if end_at(p).is_some() => CursorIcon::ResizeHorizontal,
                Slot::Frame(_) => CursorIcon::Grab,
                Slot::Live | Slot::Empty(_) => CursorIcon::PointingHand,
            });
        }
        if let Some(Drag::Hold(id)) = self.drag {
            let first = project.frames.iter().position(|f| f.id == id).map(|i| project.held(i).0);
            if let (Some(first), Some(p)) = (first, r.interact_pointer_pos()) {
                let start = x_of(project.pos_of(Slot::Frame(first)));
                let frames = ((p.x + GAP - start) / engine.ui.timeline_zoom).round().max(1.0) as usize;
                let (_, last) = project.held(first);
                if frames != last - first + 1 {
                    out.push(Action::Hold { frame: Some(first), frames });
                }
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
            if r.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
                self.drag = None;
            }
        }
        if let Some(Drag::Frame(id)) = self.drag {
            let from = project.frames.iter().position(|f| f.id == id);
            // Dragging one of several picked frames takes them all.
            let block = from.map(|i| engine.picked.filter(|(a, b)| (*a..=*b).contains(&i)).unwrap_or(project.held(i)));
            let pointer = r.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos()));
            if let (Some(p), Some((from, to))) = (pointer, block) {
                // The gap between slots nearest the pointer.
                let pos = ((p.x - x_of(0)) / engine.ui.timeline_zoom).round().max(0.0) as usize;
                // Not into a held picture, which would take it apart.
                let pos = match project.slot(pos) {
                    Slot::Frame(i) if pos <= n => {
                        let (a, b) = project.held(i);
                        let start = project.pos_of(Slot::Frame(a));
                        if 2 * (pos - start) > b - a + 1 { start + (b - a + 1) } else { start }
                    }
                    _ => pos.min(n + 1),
                };
                ui.painter().vline(x_of(pos) - GAP / 2.0, cells.y_range(), Stroke::new(3.0, ACCENT));
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                // Escape ends a drag too, but without letting go of the button.
                let dropped = r.drag_stopped() && ui.input(|i| i.pointer.primary_released());
                let (first, last) = (project.pos_of(Slot::Frame(from)), project.pos_of(Slot::Frame(to)));
                if dropped && !(first..=last + 1).contains(&pos) {
                    out.push(Action::MoveFrames { from, to, pos });
                }
            }
            if r.drag_stopped() {
                self.drag = None;
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                self.drag = None;
            }
        }

        if r.secondary_clicked()
            && let Some(p) = r.interact_pointer_pos()
        {
            self.menu = pos_at(p.x);
        }
        let slot = project.slot(self.menu);
        r.context_menu(|ui| {
            ui.set_min_width(210.0);
            let Slot::Frame(i) = slot else {
                let end = project.live_at == n;
                if ui.add_enabled(!end, egui::Button::new("Resume capture at end")).clicked() {
                    out.push(Action::SetLivePosition { at: n });
                }
                ui.separator();
                ui.menu_button(add_here(project, self.menu), |ui| layers::add_entries(ui, engine, Some(self.menu), out));
                dock::panel_entry(ui, engine, Pane::Timeline, out);
                return;
            };
            let (from, to) = engine.picked.filter(|(a, b)| (*a..=*b).contains(&i)).unwrap_or((i, i));
            let (first, last) = project.held(i);
            let many = (from, to) != (i, i) && (from, to) != (first, last);
            let (from, to) = if many { (from, to) } else { (first, last) };
            let frames = to - from + 1;
            ui.weak(if many { format!("Frames {} to {}", from + 1, to + 1) } else { format!("Frame {}", first + 1) });
            if !many {
                ui.horizontal(|ui| {
                    ui.label("Hold");
                    let mut wanted = frames;
                    if ui.add_enabled(frames > 1, egui::Button::new(icon::MINUS)).accessible_name("Decrease hold").clicked() {
                        wanted -= 1;
                    }
                    ui.label(count(frames, "frame", "frames"));
                    if ui.button(icon::PLUS).accessible_name("Increase hold").clicked() {
                        wanted += 1;
                    }
                    if wanted != frames {
                        out.push(Action::Hold { frame: Some(first), frames: wanted });
                    }
                });
            }
            let earlier = from.checked_sub(1).map(|before| project.pos_of(Slot::Frame(project.held(before).0)));
            if ui.add_enabled(earlier.is_some(), egui::Button::new("Move earlier").shortcut_text(engine.key(Command::MoveEarlier))).clicked()
                && let Some(pos) = earlier
            {
                out.push(Action::MoveFrames { from, to, pos });
            }
            let later = Some(to + 1).filter(|after| *after < n).map(|after| project.pos_of(Slot::Frame(project.held(after).1)) + 1);
            if ui.add_enabled(later.is_some(), egui::Button::new("Move later").shortcut_text(engine.key(Command::MoveLater))).clicked()
                && let Some(pos) = later
            {
                out.push(Action::MoveFrames { from, to, pos });
            }
            ui.separator();
            if ui.add(egui::Button::new("Duplicate").shortcut_text(engine.key(Command::Duplicate))).clicked() {
                out.push(Action::DuplicateFrames { from, to });
            }
            if ui.button("Delete").clicked() {
                out.push(Action::DeleteFrames { from, to });
            }
            if !many && ui.button("Retake").on_hover_text("The next capture replaces this frame").clicked() {
                out.push(Action::RetakeFrame { frame: i });
            }
            ui.separator();
            if ui.button("Insert capture after this frame").clicked() {
                out.push(Action::SetLivePosition { at: to + 1 });
            }
            if project.live_at != n && ui.button("Capture at end").clicked() {
                out.push(Action::SetLivePosition { at: n });
            }
            ui.separator();
            let (a, b) = project.play_range().unwrap_or((0, 0));
            if many {
                if ui.button("Set in and out around these").clicked() {
                    out.push(Action::SetRange { range: Some([from, to]) });
                }
            } else {
                if ui.add(egui::Button::new("Set in point").shortcut_text(engine.key(Command::SetIn))).clicked() {
                    out.push(Action::SetRange { range: Some([first, b.max(last)]) });
                }
                if ui.add(egui::Button::new("Set out point").shortcut_text(engine.key(Command::SetOut))).clicked() {
                    out.push(Action::SetRange { range: Some([a.min(first), last]) });
                }
            }
            if project.range.is_some() && ui.button("Clear in and out points").clicked() {
                out.push(Action::SetRange { range: None });
            }
            ui.separator();
            ui.menu_button(add_here(project, self.menu), |ui| layers::add_entries(ui, engine, Some(self.menu), out));
            dock::panel_entry(ui, engine, Pane::Timeline, out);
        });
    }
}

fn add_here(project: &stopenmotion_core::Project, pos: usize) -> String {
    format!("Add layer at frame {}", project.time_of(project.slot(pos)) + 1)
}

/// A picture as the film shows it.
pub fn paint_film_thumb(painter: &egui::Painter, texture: &egui::TextureHandle, rect: Rect, project: &stopenmotion_core::Project, at: f32) {
    let ((w, h), (width, height)) = (project.film_size(project.view), project.size_of(project.view));
    if (w, h) == (width, height) {
        // Whole, however small: from the middle alone one cannot tell what is in it.
        return if rect.width() > 24.0 { paint_fitted(painter, texture, rect, Color32::WHITE) } else { paint_thumb(painter, texture, rect) };
    }
    // The part of the picture, and of that the middle where the cell is too narrow.
    let part = vec2(w as f32 / width as f32, h as f32 / height as f32);
    let from = (vec2(1.0, 1.0) - part) * at;
    let aspect = w as f32 / h as f32;
    let (size, uv) = if rect.aspect_ratio() >= aspect {
        (vec2(rect.height() * aspect, rect.height()), Rect::from_min_size(from.to_pos2(), part))
    } else {
        let shown = rect.aspect_ratio() / aspect;
        (rect.size(), Rect::from_center_size(from.to_pos2() + part / 2.0, vec2(part.x * shown, part.y)))
    };
    painter.image(texture.id(), Rect::from_center_size(rect.center(), size), uv, Color32::WHITE);
}

/// Shows the middle of the picture where the cell is too narrow for all of it.
pub fn paint_thumb(painter: &egui::Painter, texture: &egui::TextureHandle, rect: Rect) {
    let part = rect.aspect_ratio() / texture.aspect_ratio();
    if part >= 1.0 {
        return paint_fitted(painter, texture, rect, Color32::WHITE);
    }
    let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(part, 1.0));
    painter.image(texture.id(), rect, uv, Color32::WHITE);
}

/// The time a picture stays up after its first frame, as one piece with it.
fn paint_hold(painter: &egui::Painter, whole: Rect, cell: f32, radius: CornerRadius) {
    painter.rect_filled(whole, radius, theme::RAISED);
    let y = whole.center().y;
    let line = Stroke::new(2.0, WEAK);
    painter.line_segment([pos2(whole.left() + cell + 4.0, y), pos2(whole.right() - 10.0, y)], line);
    painter.line_segment([pos2(whole.right() - 10.0, y - 7.0), pos2(whole.right() - 10.0, y + 7.0)], line);
}

fn paint_live(ui: &Ui, rect: Rect, radius: CornerRadius, engine: &Engine) {
    let painter = ui.painter();
    painter.rect_filled(rect, radius, Color32::from_rgb(44, 26, 26));
    if engine.pos != engine.project.live_at {
        painter.rect_stroke(rect, radius, Stroke::new(1.0, LIVE.gamma_multiply(0.5)), StrokeKind::Inside);
    }
    if rect.width() > 30.0 {
        painter.text(rect.center() - vec2(0.0, 7.0), Align2::CENTER_CENTER, icon::CAMERA, FontId::proportional(20.0), LIVE);
        painter.text(rect.center() + vec2(0.0, 14.0), Align2::CENTER_CENTER, "Live", FontId::proportional(11.0), LIVE);
    }
}

/// Returns true when the whole film is to fit in the timeline.
fn transport(ui: &mut Ui, engine: &Engine, out: &mut Actions) -> bool {
    let mut fit = false;
    let project = &engine.project;
    let n = project.frames.len();
    let area = ui.max_rect();
    // Three groups: speed at the left, the playback buttons in the very middle, zoom at the right. Where
    // it is narrow the playback buttons have a row of their own.
    let split = area.height() > BAR;
    let upper = if split { area.with_max_y(area.top() + BAR - 4.0) } else { area };
    let lower = if split { area.with_min_y(upper.bottom() - 4.0) } else { area };
    let tight = area.width() < 580.0;
    // Only what one needs all the time.
    let tiny = area.width() < 420.0;
    ui.scope_builder(UiBuilder::new().max_rect(lower).layout(Layout::left_to_right(Align::Center)), |ui| {
        if !tiny {
            ui.label("Rate");
        }
        let mut fps = project.fps;
        let field = DragValue::new(&mut fps).range(MIN_FPS..=MAX_FPS).speed(0.1).max_decimals(3).suffix(" fps").update_while_editing(false);
        if ui.add_sized([68.0, 24.0], field).on_hover_text(
            "Frame rate of the project, 1 to 60 fps. Drag, or click to type.",
        ).accessible_name("Frame rate").changed() {
            out.push(Action::SetFps { fps });
        }
        for preset in [8.0, 12.0, 15.0, 24.0].into_iter().filter(|_| !tight) {
            let button = egui::Button::selectable(project.fps == preset, format!("{preset}"));
            if ui.add(button).accessible_name(format!("{preset} fps")).clicked() {
                out.push(Action::SetFps { fps: preset });
            }
        }
    });

    let wide = area.width() > 960.0;
    let choice = !project.overlays.is_empty();
    // The button is in its place even when there is no choice, or Take picture would move.
    let middle = Rect::from_center_size(upper.center(), vec2(if wide { 424.0 } else if tiny { 264.0 } else { 336.0 }, upper.height()));
    ui.scope_builder(UiBuilder::new().max_rect(middle).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = if tiny { 4.0 } else { 6.0 };
        if choice {
            play_all_button(ui, engine, wide, out);
        } else {
            ui.add_space(if wide { 128.0 } else if tiny { 38.0 } else { 40.0 });
        }
        let loops = if project.looped { "Loop is on" } else { "Loop is off" };
        if icon_button(ui, icon::REPEAT, loops, project.looped, true).clicked() {
            out.push(Action::SetLoop { on: !project.looped });
        }
        if icon_button(ui, icon::CARET_LEFT, &engine.hint("Previous frame", Command::StepBack), false, engine.pos > 0).clicked() {
            out.push(Action::Step { by: -1 });
        }
        let (symbol, name) = if engine.playing() { (icon::PAUSE, "Stop") } else { (icon::PLAY, "Play") };
        let name = &engine.hint(name, Command::Play);
        let play = egui::Button::new(RichText::new(symbol).size(20.0)).min_size(vec2(44.0, 34.0));
        if ui.add_enabled(project.play_span().is_some(), play).on_hover_text(name).accessible_name(name).clicked() {
            out.push(Action::TogglePlay);
        }
        if icon_button(ui, icon::CARET_RIGHT, &engine.hint("Next frame", Command::StepForward), false, engine.pos < project.last_pos()).clicked() {
            out.push(Action::Step { by: 1 });
        }
        ui.add_space(4.0);
        let text = if tiny { icon::CAMERA.to_owned() } else { format!("{}  Capture", icon::CAMERA) };
        let text = RichText::new(text).color(Color32::WHITE).strong();
        let button = egui::Button::new(text).fill(Color32::from_rgb(196, 48, 40)).min_size(vec2(if tiny { 52.0 } else { 112.0 }, 34.0));
        if ui
            .add_enabled(engine.can_capture(), button)
            .on_hover_text(match project.angles.len() {
                0 => engine.hint("Capture a frame", Command::Capture),
                _ => engine.hint("Capture a frame from every angle", Command::Capture),
            })
            .accessible_name("Capture")
            .clicked()
        {
            out.push(Action::Capture);
        }
    });

    ui.scope_builder(UiBuilder::new().max_rect(lower).layout(Layout::right_to_left(Align::Center)), |ui| {
        let mut zoom = engine.ui.timeline_zoom;
        ui.spacing_mut().item_spacing.x = 5.0;
        let tip = &engine.hint("Zoom to fit", Command::Fit);
        if icon_button(ui, icon::ARROWS_OUT_LINE_HORIZONTAL, tip, false, !project.frames.is_empty()).clicked() {
            fit = true;
        }
        if !tight {
            ui.label(RichText::new(icon::IMAGE).size(19.0).color(WEAK));
        }
        ui.spacing_mut().slider_width = if tiny { 48.0 } else { 80.0 };
        let slider = egui::Slider::new(&mut zoom, 6.0..=240.0).logarithmic(true).show_value(false);
        let tip = "Timeline zoom";
        if ui.add(slider).on_hover_text(tip).accessible_name("Timeline zoom").changed() {
            out.push(Action::Ui { ui: UiState { timeline_zoom: zoom, ..engine.ui.clone() } });
        }
        if !tight {
            ui.label(RichText::new(icon::IMAGE).size(12.0).color(WEAK));
        }
        if !tiny {
            ui.separator();
        }
        // Of the film, whatever goes on after it.
        let total = n;
        let seconds = |frames: usize| {
            let s = frames as f64 / project.fps;
            format!("{}:{:05.2}", (s / 60.0) as u64, s % 60.0)
        };
        let (now, total) = (seconds(project.time_of(engine.slot())), seconds(total));
        let tip = format!("Playhead / duration\n{now} / {total}");
        // Where it is narrow, the clear button of the range is of more use.
        let text = if tiny && project.range.is_some() { String::new() } else if tiny { now } else { format!("{now} / {total}") };
        ui.label(RichText::new(text).color(WEAK)).on_hover_text(tip);
        // Or someone wonders where the rest of the film has gone.
        if let Some([a, b]) = project.range {
            let text = if area.width() > 1300.0 {
                format!("In {}  Out {}  {}", a + 1, b + 1, icon::X)
            } else {
                format!("{}–{}  {}", a + 1, b + 1, icon::X)
            };
            let text = RichText::new(text).color(ACCENT);
            let tip = "Playback is limited to the in and out points. Click to clear them.";
            if ui.add(egui::Button::new(text)).on_hover_text(tip).accessible_name("Clear in and out points").clicked() {
                out.push(Action::SetRange { range: None });
            }
        }
    });
    fit
}

/// Whether playback is of everything in the timeline or only the pictures.
fn play_all_button(ui: &mut Ui, engine: &Engine, wide: bool, out: &mut Actions) {
    let all = engine.project.play_all;
    let (symbol, name) = if all { (icon::STACK, "All layers") } else { (icon::FILM_STRIP, "Film only") };
    let text = if wide { format!("{symbol}  {name}") } else { symbol.to_owned() };
    let tip = engine.hint("All layers: includes references, to the end of the longest clip. Film only: what is exported.", Command::PlayAll);
    // The same width for both, so that nothing beside it moves.
    let button = egui::Button::new(text).min_size(vec2(if wide { 122.0 } else { 34.0 }, 28.0));
    if ui.add(button).on_hover_text(tip).accessible_name(format!("Play: {name}")).clicked() {
        out.push(Action::SetPlayAll { on: !all });
    }
}
