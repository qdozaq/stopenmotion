//! The layers in the timeline: videos, images, sounds and motion paths under the frames. At the left a
//! head for each, to choose, arrange, hide and lock it; at the right its clips, to move, trim and cut.

use super::Actions;
use super::canvas::toggled;
use super::dock;
use super::motion::{self, key_button, paint_key};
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
use stopenmotion_core::animate::Moving;
use stopenmotion_core::{KeyRef, Kind, MotionPath, Overlay, Project, Property};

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
/// Of an animated property, under its layer.
const LANE: f32 = 24.0;
/// Under the last layer, to drop one there.
const SPACE: f32 = 4.0;
const SKETCH: Color32 = Color32::from_rgb(178, 166, 255);
const EDGE: f32 = 7.0;
/// The middle of the grip at each end of a clip, from there.
const GRIP: f32 = 4.0;

#[derive(Default)]
pub struct Layers {
    drag: Option<Drag>,
    /// The layer whose head is being dragged to another place.
    arranging: Option<usize>,
    /// Where the context menu was opened: the clip, if there is one, the time, and the slot.
    menu: Option<(Option<u64>, usize, usize)>,
    /// What its menu is for, if that was opened on keyframes.
    on_keys: bool,
    /// How far down they are scrolled.
    scroll: f32,
    /// What was chosen last, to bring it into sight once.
    seen: Selected,
}

enum Drag {
    /// With how far into the clip it was grabbed, in frames.
    Move { id: u64, grip: i64 },
    Trim { id: u64, end: bool },
    /// Keyframes, from this frame, and how far they are. `grip`: how far beside its middle the one was grabbed.
    Keys { moving: Moving, from: i64, by: i64, grip: f32 },
    /// A sketch of a layer, from the frame it is on. `to` is where it would go.
    Sketch { id: u64, from: i64, to: i64, grip: f32 },
    /// The end of a sketch: for how many frames it is held. `hidden`: how many of them are before the film.
    Hold { id: u64, from: i64, frames: i64, hidden: i64 },
    /// Around keyframes, to select them. From here, as it is on the timeline and not on screen.
    Marquee { from: egui::Vec2 },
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

/// A layer in the timeline: from `top`, with its clips down to `clips`, and then a line for each property.
#[derive(Clone)]
struct Row {
    top: f32,
    clips: f32,
    bottom: f32,
    lanes: Vec<Property>,
}

impl Row {
    fn moved(self, by: f32) -> Row {
        Row { top: self.top + by, clips: self.clips + by, bottom: self.bottom + by, ..self }
    }
    fn lane(&self, i: usize) -> (f32, f32) {
        (self.clips + i as f32 * LANE, self.clips + (i + 1) as f32 * LANE)
    }
}

/// From the top of the first.
fn rows(engine: &Engine) -> Vec<Row> {
    let project = &engine.project;
    let mut top = 0.0;
    (0..project.rows())
        .map(|row| {
            let clips = || project.overlays.iter().filter(move |o| o.row == row);
            let tall = clips().any(|o| spoken(engine, o));
            let open = clips().any(|o| engine.expanded.contains(&o.id));
            let lanes: Vec<Property> = Property::ALL.into_iter().filter(|p| open && clips().any(|o| !o.keyframes[*p].is_empty())).collect();
            let below = top + if tall { SPOKEN_ROW } else { ROW };
            let row = Row { top, clips: below, bottom: below + lanes.len() as f32 * LANE, lanes };
            top = row.bottom;
            row
        })
        .collect()
}

/// The keyframes of a layer that are shown: those within its clips, and of the one in front also those beyond.
fn keys_of(engine: &Engine, row: usize) -> Vec<(KeyRef, bool)> {
    let project = &engine.project;
    let first = front(engine, row).map(|o| o.id);
    let clips: Vec<&Overlay> = project.overlays.iter().filter(|o| o.row == row).collect();
    let covers = |o: &Overlay, frame: i64| frame >= o.start && o.end(project.fps).is_none_or(|end| frame < end);
    let mut keys = Vec::new();
    for o in &clips {
        for (property, k) in o.keyframes.all() {
            let frame = o.start + k.at;
            let inside = covers(o, frame);
            if frame >= 0 && (inside || Some(o.id) == first && !clips.iter().any(|o| covers(o, frame))) {
                keys.push((KeyRef { layer: o.id, property, frame }, inside));
            }
        }
    }
    keys
}

/// What kind of layer it is, as the user calls it.
pub fn kind(o: &Overlay) -> (&'static str, &'static str) {
    match o.kind {
        Kind::Sound => (icon::WAVEFORM, "Audio"),
        Kind::Path => (icon::BEZIER_CURVE, "Motion path"),
        Kind::Sketch => (icon::SCRIBBLE, "Sketch"),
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
    /// The last slot.
    last: i64,
    /// Left edge of the first slot.
    left: f32,
    cell: f32,
    rows: Vec<Row>,
    /// All that are shown, with where they are and whether that is within their clip.
    keys: Vec<(KeyRef, Pos2, bool)>,
    /// The sketches that are shown somewhere.
    sketches: Vec<Block>,
}

/// A sketch in the timeline: of which layer, on which frames from the first to the one after the last, and where.
#[derive(Clone, Copy)]
struct Block {
    layer: u64,
    from: i64,
    to: i64,
    rect: Rect,
}

impl Block {
    fn holds(&self, frame: i64) -> bool {
        (self.from..self.to).contains(&frame)
    }
}

impl Layout<'_> {
    fn new(engine: &Engine, top: f32, left: f32, cell: f32) -> Layout<'_> {
        let rows: Vec<Row> = rows(engine).into_iter().map(|r| r.moved(top)).collect();
        let mut layout = Layout { project: &engine.project, last: engine.last_pos() as i64, left, cell, rows, keys: Vec::new(), sketches: Vec::new() };
        for (i, row) in layout.rows.iter().enumerate() {
            for (key, inside) in keys_of(engine, i) {
                let lane = row.lanes.iter().position(|p| *p == key.property).map(|i| row.lane(i));
                let y = lane.map_or(row.clips - 8.0, |(a, b)| (a + b) / 2.0);
                layout.keys.push((key, pos2(layout.start_x(key.frame), y), inside));
            }
        }
        for o in &engine.project.overlays {
            let Some(sketch) = &o.sketch else { continue };
            for i in sketch.visible() {
                let (from, to) = ((o.start + sketch.sketches[i].at.max(0)).max(0), o.start + sketch.end_of(i));
                if from < to {
                    let rect = layout.rect(from, Some(to), o.row);
                    layout.sketches.push(Block { layer: o.id, from, to, rect });
                }
            }
        }
        layout
    }

    /// The keyframes here: in a summary there may be several on top of each other.
    fn keys_at(&self, p: Pos2) -> Vec<KeyRef> {
        let near = self.keys.iter().filter(|(_, at, _)| (at.x - p.x).abs() <= 8.0 && (at.y - p.y).abs() <= 10.0 && !self.trims(p, *at));
        let Some((_, at, _)) = near.min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p))) else { return Vec::new() };
        self.keys.iter().filter(|k| k.1 == *at).map(|k| k.0).collect()
    }

    /// The sketch that is here, and whether this is its end, which can be dragged.
    fn sketch_at(&self, p: Pos2) -> Option<(Block, bool)> {
        let block = self.sketches.iter().find(|b| b.rect.contains(p))?;
        Some((*block, p.x > block.rect.right() - EDGE.min(block.rect.width() / 3.0)))
    }

    /// Whether one is at the grip that trims a clip rather than at the mark beside it, as the first one has the
    /// same place as the edge.
    fn trims(&self, p: Pos2, mark: Pos2) -> bool {
        let Some((clip, part)) = self.at(p).filter(|(_, part)| *part != Part::Middle) else { return false };
        let rect = self.clip_rect(clip);
        let x = if part == Part::Start { rect.left() + GRIP } else { rect.right() - GRIP };
        pos2(x, rect.center().y).distance(p) < mark.distance(p)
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
        let last = end.map_or(self.last, |end| self.project.pos_at(end - 1));
        let (top, bottom) = self.rows.get(row).map_or((0.0, 0.0), |r| (r.top, r.clips));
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

    /// The frame whose beginning is nearest, for what is at the beginning of a frame.
    fn nearest(&self, x: f32) -> i64 {
        self.project.time_at(((x - self.left) / self.cell).round() as i64)
    }

    /// One past the last for a new row.
    fn row(&self, y: f32) -> usize {
        self.rows.iter().position(|r| y < r.bottom).unwrap_or(self.rows.len())
    }

    fn at(&self, p: Pos2) -> Option<(&Overlay, Part)> {
        let clips = self.project.front_first();
        let (o, rect) = clips.into_iter().map(|o| (o, self.clip_rect(o))).find(|(_, r)| r.contains(p))?;
        if o.is_sketch() {
            // Of these it is the sketches that have ends.
            return self.sketch_at(p).map(|_| (o, Part::Middle));
        }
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
        let all = rows.last().map_or(0.0, |r| r.bottom) + SPACE;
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
                && let Some(row) = engine.project.overlay(id).and_then(|o| rows.get(o.row))
            {
                // Its clips before all, if not all of it fits.
                self.scroll = self.scroll.max(row.bottom - area.height()).min(row.top);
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
            let tip = engine.hint(&format!("{verb} all references"), Command::Layers);
            if ui.add(all).on_hover_text(&tip).accessible_name(tip).clicked() {
                out.push(Action::ShowOverlays { on: !on });
            }
        });
    }

    /// The heads, one for each layer.
    pub fn heads(&mut self, ui: &mut Ui, area: Rect, engine: &Engine, out: &mut Actions) {
        let project = &engine.project;
        let rows: Vec<Row> = rows(engine).into_iter().map(|r| r.moved(area.top() - self.scroll)).collect();
        let sight = area.intersect(ui.clip_rect());
        // Under the heads. Only for its menu, so it is no control that one could go to.
        let ground = ui.interact(area, ui.scope_id().with("heads"), Sense::CLICK);
        ground.context_menu(|ui| {
            ui.set_min_width(190.0);
            ui.weak("Add layer");
            add_entries(ui, engine, None, out);
            dock::panel_entry(ui, engine, Pane::Timeline, out);
        });
        for (row, place) in rows.iter().enumerate() {
            lane_heads(ui, area, sight, engine, row, place, out);
            let rect = Rect::from_x_y_ranges(area.x_range(), place.top..=place.clips);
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
                out.push(Action::SetLayer { row, visible: None, locked: Some(!clip.locked), export: None });
            }
            let (symbol, verb) = match (clip.is_sound(), clip.visible) {
                (true, true) => (icon::SPEAKER_HIGH, "Mute"),
                (true, false) => (icon::SPEAKER_SLASH, "Unmute"),
                (false, true) => (icon::EYE, "Hide"),
                (false, false) => (icon::EYE_SLASH, "Show"),
            };
            if small(&mut head, symbol, format!("{verb} {}", clip.name), !clip.visible) {
                out.push(Action::SetLayer { row, visible: Some(!clip.visible), locked: None, export: None });
            }
            if !clip.is_path() && area.width() > HEAD - 4.0 && export_button(&mut head, clip) {
                out.push(Action::SetLayer { row, visible: None, locked: None, export: Some(!clip.in_film()) });
            }
            let shown = project.is_on(clip);
            let color = if shown { TEXT } else { WEAK.gamma_multiply(0.7) };
            let left = rect.left() + 25.0;
            if project.overlays.iter().any(|o| o.row == row && !o.keyframes.is_empty()) {
                let open = !place.lanes.is_empty();
                let caret = Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), vec2(24.0, 24.0));
                let mut ui = head.new_child(UiBuilder::new().id_salt("caret").max_rect(caret).layout(egui::Layout::left_to_right(Align::Center)));
                let (symbol, verb) = if open { (icon::CARET_DOWN, "Hide") } else { (icon::CARET_RIGHT, "Show") };
                let button = Button::new(RichText::new(symbol).size(12.0).color(WEAK)).fill(Color32::TRANSPARENT).min_size(vec2(24.0, 24.0));
                let name = format!("{verb} keyframes of {}", clip.name);
                if ui.add(button).on_hover_text(&name).accessible_name(name).clicked() {
                    // All of its clips, or it would stay open for another.
                    let clips = project.overlays.iter().filter(|o| o.row == row && (!open || engine.expanded.contains(&o.id)));
                    out.extend(clips.map(|o| Action::ExpandLayer { id: o.id, on: !open }));
                }
            }
            painter.text(pos2(left, rect.center().y), Align2::LEFT_CENTER, kind(clip).0, FontId::proportional(15.0), if shown { WEAK } else { color });
            let name = if engine.finding_words(clip) { "Transcribing…".to_owned() } else { super::in_order(&clip.name) };
            let room = Rect::from_x_y_ranges(left + 21.0..=head.cursor().right() - 4.0, rect.y_range());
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
                export_entry(ui, clip, out);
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

    fn arrange_by_drag(&mut self, ui: &Ui, rows: &[Row], sight: Rect, out: &mut Actions) {
        let Some(from) = self.arranging.filter(|from| *from < rows.len()) else {
            self.arranging = None;
            return;
        };
        let (at, released, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_released(), i.pointer.primary_down()));
        if let Some(at) = at {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            // The gap nearest the pointer, then what that makes of the layer's place.
            let gap = rows.iter().position(|r| at.y < (r.top + r.bottom) / 2.0).unwrap_or(rows.len());
            let to = if gap > from { gap - 1 } else { gap };
            let y = rows.get(gap).map_or(rows[rows.len() - 1].bottom, |r| r.top);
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
        for row in &layout.rows {
            let lanes = Rect::from_x_y_ranges(painter.clip_rect().x_range(), row.clips..=row.bottom);
            painter.rect_filled(lanes, 0.0, Color32::from_black_alpha(50));
            for y in (0..row.lanes.len()).map(|i| row.lane(i).0).chain([row.bottom]) {
                painter.hline(painter.clip_rect().x_range(), y, Stroke::new(1.0, theme::LINE.gamma_multiply(0.6)));
            }
        }
        for clip in project.front_first() {
            let rect = layout.clip_rect(clip);
            if !rect.intersects(painter.clip_rect()) {
                continue;
            }
            match &clip.path {
                Some(path) => paint_easing(&painter, &layout, rect, clip, path),
                None if clip.is_sketch() => paint_sketches(&painter, &layout, rect, clip, engine, images),
                None if clip.is_sound() => paint_sound(&painter, &layout, rect, clip, engine),
                None => paint_pictures(&painter, &layout, rect, clip, engine, images),
            }
            if !clip.is_sketch() {
                paint_frame(&painter, rect, clip, engine);
            }
        }
        painter.vline(here.left(), area.y_range(), Stroke::new(1.5, Color32::WHITE));
        // In front of the playhead, which is where those of its frame are.
        paint_marks(&painter, &layout, engine);
        paint_keys(&painter, &layout, engine);
        let all = layout.rows.last().map_or(0.0, |r| r.bottom) - layout.rows.first().map_or(0.0, |r| r.top) + SPACE;
        if all > area.height() {
            // How much there is, and where in it one is.
            let part = area.height() / all;
            let top = area.top() + self.scroll * part;
            let bar = Rect::from_min_size(pos2(painter.clip_rect().right() - 6.0, top), vec2(4.0, area.height() * part));
            painter.rect_filled(bar, 2.0, Color32::from_white_alpha(70));
        }

        self.drag(ui, &r, &layout, &painter, engine, out);
        if r.clicked()
            && let Some(p) = r.interact_pointer_pos()
        {
            let keys = layout.keys_at(p);
            if keys.is_empty()
                && let Some((block, _)) = layout.sketch_at(p)
            {
                // As a click on a frame does. First, as it forgets what was chosen.
                out.extend([Action::Goto { pos: layout.slot(p.x).max(0) as usize }, Action::Select { item: Selected::Overlay(block.layer) }]);
            } else {
            out.push(match layout.at(p) {
                _ if !keys.is_empty() => {
                    let keys = if ui.input(|i| i.modifiers.shift) { toggled(&engine.keyed, keys) } else { keys };
                    Action::SelectKeyframes { keys }
                }
                Some((clip, _)) => Action::Select { item: Selected::Overlay(clip.id) },
                None => Action::Goto { pos: layout.slot(p.x).max(0) as usize },
            });
            }
        }
        let on_keys = r.hover_pos().map(|p| layout.keys_at(p)).unwrap_or_default();
        if !on_keys.is_empty() && self.drag.is_none() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
            let tip = on_keys.iter().filter_map(|k| {
                let o = project.overlay(k.layer)?;
                let how = motion::how(o, *k).map_or("Custom", |how| how.name());
                Some(format!("{}  {}  ({how})", k.property.name(), motion::text(engine, o, k.property, o.key_at(*k)?.value)))
            });
            let tip = format!("Frame {}\n{}\n\nDrag to move. Shift-click to select several.", on_keys[0].frame + 1, tip.collect::<Vec<_>>().join("\n"));
            r.clone().on_hover_text_at_pointer(tip);
        } else if let Some((block, end)) = r.hover_pos().and_then(|p| layout.sketch_at(p))
            && let Some(layer) = project.overlay(block.layer).filter(|_| self.drag.is_none())
        {
            let holds = layer.sketch.as_ref().is_some_and(|s| s.hold);
            ui.ctx().set_cursor_icon(match () {
                _ if layer.locked => CursorIcon::PointingHand,
                _ if end && holds => CursorIcon::ResizeHorizontal,
                _ => CursorIcon::Grab,
            });
            let blank = layer.strokes_at(block.from).is_none_or(|s| s.is_empty());
            let what = if blank { "Blank sketch" } else { "Sketch" };
            let frames = if block.to - block.from > 1 { format!("frames {} to {}", block.from + 1, block.to) } else { format!("frame {}", block.from + 1) };
            let help = match () {
                _ if layer.locked => "Locked".to_owned(),
                _ if end && holds => "Drag to hold it longer or shorter. The ones after it move along.".to_owned(),
                _ => format!("Drag to another frame. Alt-drag copies it. {}-drag moves the whole layer.", if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }),
            };
            r.clone().on_hover_text_at_pointer(format!("{what}, {frames}\n\n{help}"));
        } else if let Some((clip, part)) = r.hover_pos().and_then(|p| layout.at(p))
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

    fn drag(&mut self, ui: &Ui, r: &Response, layout: &Layout, painter: &Painter, engine: &Engine, out: &mut Actions) {
        if r.drag_started_by(PointerButton::Primary)
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            let keys = layout.keys_at(p);
            if let Some(first) = keys.first() {
                // One of the selected ones takes all of them along.
                let known = keys.iter().all(|k| engine.is_keyed(*k));
                let keys = match () {
                    _ if known => engine.keyed.clone(),
                    _ if ui.input(|i| i.modifiers.shift) => toggled(&engine.keyed, keys.iter().copied().filter(|k| !engine.is_keyed(*k))),
                    _ => keys.clone(),
                };
                self.drag = Some(Drag::Keys { moving: Moving::new(layout.project, &keys), from: first.frame, by: 0, grip: p.x - layout.start_x(first.frame) });
                out.push(Action::SelectKeyframes { keys });
            } else if let Some((block, end)) = layout.sketch_at(p)
                && let Some(layer) = layout.project.overlay(block.layer).filter(|o| !o.locked)
            {
                let (id, from) = (block.layer, block.from);
                out.push(Action::Select { item: Selected::Overlay(id) });
                self.drag = Some(match () {
                    _ if ui.input(|i| i.modifiers.command) => Drag::Move { id, grip: layout.time(p.x) - layer.start },
                    _ if end && layer.sketch.as_ref().is_some_and(|s| s.hold) => Drag::Hold { id, from, frames: block.to - from, hidden: layer.sketch.as_ref().map_or(0, |s| s.length_at(from - layer.start)) - (block.to - from) },
                    _ => Drag::Sketch { id, from, to: from, grip: p.x - layout.start_x(from) },
                });
            } else if let Some((clip, part)) = layout.at(p) {
                out.push(Action::Select { item: Selected::Overlay(clip.id) });
                if clip.locked {
                    return;
                }
                self.drag = Some(match part {
                    Part::Middle => Drag::Move { id: clip.id, grip: layout.time(p.x) - clip.start },
                    part => Drag::Trim { id: clip.id, end: part == Part::End },
                });
            } else if !layout.keys.is_empty() {
                self.drag = Some(Drag::Marquee { from: p - pos2(layout.left, layout.rows[0].top) });
            }
        }
        let Some(drag) = &mut self.drag else { return };
        let project = layout.project;
        // Escape ends a drag too, but without letting go of the button.
        let dropped = r.drag_stopped() && ui.input(|i| i.pointer.primary_released());
        if let Some(p) = r.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos())) {
            match drag {
                Drag::Keys { moving, from, by, grip } => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    let now = layout.nearest(p.x - *grip) - *from;
                    if now != *by {
                        *by = now;
                        let (layers, keys) = moving.to(now, &|_, v| v);
                        out.push(Action::PutKeyframes { layers, select: Some(keys) });
                    }
                }
                Drag::Sketch { id, from, to, grip } => {
                    let copy = ui.input(|i| i.modifiers.alt);
                    ui.ctx().set_cursor_icon(if copy { CursorIcon::Copy } else { CursorIcon::Grabbing });
                    *to = layout.nearest(p.x - *grip).max(0);
                    if let Some(block) = layout.sketches.iter().find(|b| b.layer == *id && b.holds(*from)) {
                        let row = project.overlay(*id).map_or(0, |o| o.row);
                        paint_ghost(painter, layout.rect(*to, Some(*to + block.to - block.from), row), *to);
                    }
                    if dropped && to != from {
                        out.push(Action::MoveSketch { id: Some(*id), from: *from, to: *to, copy });
                    }
                }
                Drag::Hold { id, from, frames, hidden } => {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                    // The gap between slots nearest the pointer.
                    let gap = ((p.x - layout.left) / layout.cell).round() as i64;
                    let wanted = (project.time_at(gap - 1) + 1 - *from).clamp(1, 1000);
                    let row = project.overlay(*id).map_or(0, |o| o.row);
                    paint_ghost(painter, layout.rect(*from, Some(*from + wanted), row), *from);
                    if dropped && wanted != *frames {
                        out.push(Action::HoldSketch { id: Some(*id), frame: Some(*from), frames: (wanted + *hidden) as u32 });
                    }
                }
                Drag::Marquee { from } => {
                    let around = Rect::from_two_pos(pos2(layout.left, layout.rows[0].top) + *from, p);
                    painter.rect(around, 0.0, ACCENT.gamma_multiply(0.12), Stroke::new(1.0, ACCENT), StrokeKind::Inside);
                    if dropped {
                        let keys = layout.keys.iter().filter(|(_, at, _)| around.contains(*at)).map(|k| k.0);
                        let before = if ui.input(|i| i.modifiers.shift) { engine.keyed.clone() } else { Vec::new() };
                        out.push(Action::SelectKeyframes { keys: before.into_iter().chain(keys).collect() });
                    }
                }
                &mut Drag::Move { id, grip } => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    let (start, row) = (layout.time(p.x) - grip, layout.row(p.y));
                    // Nearly at the start is meant to be at the start.
                    let start = if (-2..=1).contains(&start) { 0 } else { start };
                    if let (Some(clip), Some(place)) = (project.overlay(id), project.place(id, start, row)) {
                        let length = clip.duration(project.fps);
                        let mut ghost = layout.rect(place.start, length.map(|l| place.start + l), place.row);
                        if place.new_row {
                            // Between two rows.
                            let below = layout.rows.last().map_or(0.0, |r| r.bottom);
                            let y = layout.rows.get(place.row).map_or(below, |r| r.top);
                            ghost = Rect::from_x_y_ranges(ghost.x_range(), y - 4.0..=y + 4.0);
                        }
                        paint_ghost(painter, ghost, place.start);
                        if dropped {
                            out.push(Action::MoveOverlay { id, start, row: Some(row) });
                        }
                    }
                }
                &mut Drag::Trim { id, end } => {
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
            let keys = r.interact_pointer_pos().map(|p| layout.keys_at(p)).unwrap_or_default();
            self.on_keys = !keys.is_empty();
            if keys.iter().any(|k| !engine.is_keyed(*k)) {
                out.push(Action::SelectKeyframes { keys });
            }
            self.menu = r.interact_pointer_pos().map(|p| {
                let pos = (layout.slot(p.x).max(0) as usize).min(layout.last as usize);
                (layout.at(p).map(|(clip, _)| clip.id), layout.time(p.x).max(0) as usize, pos)
            });
            if let Some((Some(id), ..)) = self.menu.filter(|_| !self.on_keys) {
                out.push(Action::Select { item: Selected::Overlay(id) });
            }
        }
        let project = &engine.project;
        let Some((clip, at, pos)) = self.menu else { return };
        if self.on_keys {
            r.context_menu(|ui| {
                ui.set_min_width(190.0);
                motion::key_entries(ui, engine, out);
                dock::panel_entry(ui, engine, Pane::Timeline, out);
            });
            return;
        }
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
            if clip.is_sketch() {
                sketch_entries(ui, engine, clip, at as i64, out);
                ui.separator();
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
            if !clip.is_sound() {
                ui.separator();
                ui.add_enabled_ui(!clip.locked, |ui| ui.menu_button("Parent", |ui| parents(ui, engine, clip, out)));
            }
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
            export_entry(ui, clip, out);
            if ui.button(if clip.locked { "Unlock" } else { "Lock" }).clicked() {
                out.push(Action::PutOverlay { overlay: Overlay { locked: !clip.locked, ..clip.clone() } });
            }
            if ui.button("Duplicate").clicked() {
                out.push(Action::DuplicateOverlay { id });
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
    let mut add = |actions: Vec<Action>| {
        out.extend(at.map(|pos| Action::Goto { pos }));
        out.extend(actions);
    };
    if ui.button(format!("{}  Video, image or audio…", icon::FILM_STRIP)).accessible_name("Video, image or audio…").clicked() {
        add(vec![Action::Ui { ui: UiState { dialog: Some(Dialog::ImportOverlay), ..engine.ui.clone() } }]);
    }
    let path = Button::new(format!("{}  Motion path", icon::BEZIER_CURVE)).shortcut_text(engine.key(Command::Pen));
    if ui.add(path).accessible_name("Motion path").clicked() {
        add(vec![Action::SetTool { tool: Tool::Pen }]);
    }
    let sketch = Button::new(format!("{}  Sketch", icon::SCRIBBLE)).shortcut_text(engine.key(Command::Draw));
    let tip = "Draw over the picture, frame by frame: notes, poses and timing. Not exported.";
    if ui.add(sketch).on_hover_text(tip).accessible_name("Sketch").clicked() {
        // There once the playhead is, if that moves.
        let start = at.map_or(engine.time(), |pos| engine.project.time_of(engine.project.slot(pos)) as i64);
        let overlay = Overlay { kind: Kind::Sketch, opacity: 1.0, start, ..Default::default() };
        add(vec![Action::PutOverlay { overlay }, Action::SetTool { tool: Tool::Draw }]);
    }
    let voice = Button::new(format!("{}  Voice-over", icon::MICROPHONE));
    let tip = "Records during playback, from the playhead or from the start, after a count of three";
    if ui.add_enabled(engine.recording().is_none(), voice).on_hover_text(tip).accessible_name("Record voice-over").clicked() {
        add(vec![Action::StartRecording]);
    }
}

pub const EXPORTED: &str = "Exported: part of the film";
pub const REFERENCE: &str = "Reference: not exported";

/// Whether a layer is in the film: a filled button if it is, and an outline if not. True if clicked.
fn export_button(ui: &mut Ui, clip: &Overlay) -> bool {
    let on = clip.in_film();
    let (text, fill, line) = if on { (Color32::BLACK, ACCENT, ACCENT) } else { (WEAK, Color32::TRANSPARENT, theme::HOVER) };
    let (rect, r) = ui.allocate_exact_size(vec2(25.0, 24.0), Sense::click());
    let name = format!("Export {}", clip.name);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &name));
    let badge = Rect::from_center_size(rect.center(), vec2(19.0, 17.0));
    let line = if r.hovered() || r.has_focus() { TEXT } else { line };
    ui.painter().rect(badge, 4.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    ui.painter().text(badge.center(), Align2::CENTER_CENTER, icon::EXPORT, FontId::proportional(12.0), text);
    let tip = if on { format!("{EXPORTED}. Click to make it a reference.") } else { format!("{REFERENCE}. Click to export it with the film.") };
    r.on_hover_text(tip).clicked()
}

pub fn export_entry(ui: &mut Ui, clip: &Overlay, out: &mut Actions) {
    if clip.is_path() {
        return;
    }
    let on = clip.in_film();
    if ui.button(if on { "Use as reference" } else { "Export with the film" }).clicked() {
        out.push(Action::SetLayer { row: clip.row, visible: None, locked: None, export: Some(!on) });
    }
}

/// What can be done with the sketch on a frame of a layer.
pub fn sketch_entries(ui: &mut Ui, engine: &Engine, layer: &Overlay, frame: i64, out: &mut Actions) {
    let id = Some(layer.id);
    let Some(sketch) = &layer.sketch else { return };
    ui.add_enabled_ui(!layer.locked, |ui| {
        let shown = sketch.shown(frame - layer.start).filter(|_| layer.strokes_at(frame).is_some());
        if let Some(i) = shown {
            let from = (layer.start + sketch.sketches[i].at).max(0);
            let button = Button::new(format!("Delete sketch on frame {}", from + 1)).shortcut_text(engine.key(Command::Delete));
            if ui.add(button).clicked() {
                out.push(Action::DeleteSketch { id, frame: Some(frame) });
            }
        }
        if !layer.sketched_on(frame) {
            let before = sketch.sketches.iter().rfind(|d| layer.start + d.at < frame);
            let copy = Button::new(format!("Copy previous sketch to frame {}", frame + 1)).shortcut_text(engine.key(Command::RepeatSketch));
            if ui.add_enabled(before.is_some(), copy).clicked()
                && let Some(before) = before
            {
                out.push(Action::MoveSketch { id, from: layer.start + before.at, to: frame, copy: true });
            }
            let blank = Button::new(format!("Blank sketch on frame {}", frame + 1)).shortcut_text(engine.key(Command::BlankSketch));
            if ui.add(blank).on_hover_text("Shows nothing until the next sketch").clicked() {
                out.push(Action::Draw { id, frame: Some(frame), strokes: Vec::new(), replace: true });
            }
        }
    });
}

/// What it can follow, to choose from.
pub fn parents(ui: &mut Ui, engine: &Engine, clip: &Overlay, out: &mut Actions) {
    let mut entry = |ui: &mut Ui, name: String, parent: Option<u64>| {
        if ui.add(Button::selectable(clip.parent == parent, name)).clicked() {
            out.push(Action::SetParent { id: clip.id, parent });
            ui.close();
        }
    };
    entry(ui, "None".into(), None);
    let project = &engine.project;
    for o in project.front_first().into_iter().filter(|o| project.cannot_follow(clip.id, o.id).is_none()) {
        entry(ui, super::in_order(&o.name), Some(o.id));
    }
}

/// The heads of the animated properties under one: name, value, and whether there is a keyframe here.
fn lane_heads(ui: &mut Ui, area: Rect, sight: Rect, engine: &Engine, row: usize, place: &Row, out: &mut Actions) {
    for (i, property) in place.lanes.iter().copied().enumerate() {
        let (top, bottom) = place.lane(i);
        let rect = Rect::from_x_y_ranges(area.x_range(), top..=bottom);
        // The clip in front may be one that does not move this.
        let clips = || engine.project.overlays.iter().filter(move |o| o.row == row && !o.keyframes[property].is_empty());
        let shown = front(engine, row).filter(|o| !o.keyframes[property].is_empty()).or_else(|| clips().next());
        let Some(clip) = shown.filter(|_| rect.intersects(sight)) else { continue };
        let mut ui = ui.new_child(UiBuilder::new().id_salt(("lane", clip.id, property)).max_rect(rect));
        ui.set_clip_rect(sight);
        let button = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(24.0, 24.0));
        let all: Vec<KeyRef> = clips().flat_map(|o| o.keyframes[property].iter().map(move |k| KeyRef { layer: o.id, property, frame: o.start + k.at })).collect();
        let chosen = all.iter().all(|k| engine.is_keyed(*k));
        let r = ui.interact(rect.with_max_x(button.left()), ui.scope_id().with("name"), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, format!("{} keyframes of {}", property.name(), clip.name)));
        let painter = ui.painter().clone();
        painter.rect_filled(rect.shrink2(vec2(0.0, 0.5)), 0.0, if chosen { theme::CHOSEN } else if r.hovered() { theme::RAISED } else { theme::SUNKEN });
        painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, theme::LINE));
        let left = rect.left() + if area.width() > 100.0 { 46.0 } else { 8.0 };
        let name = painter.text(pos2(left, rect.center().y), Align2::LEFT_CENTER, property.name(), FontId::proportional(12.0), TEXT);
        let value = motion::text(engine, clip, property, clip.value(property, engine.time() as f64));
        let value = painter.layout_no_wrap(value, FontId::proportional(12.0), WEAK);
        let at = pos2(button.left() - 4.0 - value.size().x, rect.center().y - value.size().y / 2.0);
        if at.x > name.right() + 6.0 {
            painter.galley(at, value, WEAK);
        }
        if r.on_hover_text("Selects all keyframes of this property").clicked() {
            out.push(Action::SelectKeyframes { keys: all });
        }
        if area.width() > 100.0 {
            key_button(&mut ui, button, engine, clip, property, out);
        }
    }
}

fn paint_keys(painter: &Painter, layout: &Layout, engine: &Engine) {
    let sight = painter.clip_rect().expand(10.0);
    let row_of = |id: u64| engine.project.overlay(id).and_then(|o| layout.rows.get(o.row));
    // Between those that differ, a line: there it moves.
    for o in &engine.project.overlays {
        let Some(row) = row_of(o.id) else { continue };
        for (i, property) in row.lanes.iter().enumerate() {
            let y = (row.lane(i).0 + row.lane(i).1) / 2.0;
            for pair in o.keyframes[*property].windows(2).filter(|p| p[0].value != p[1].value) {
                let [a, b] = [pair[0].at, pair[1].at].map(|at| layout.start_x((o.start + at).max(0)));
                painter.hline(a..=b, y, Stroke::new(1.0, WEAK.gamma_multiply(0.6)));
            }
        }
    }
    for (key, at, inside) in layout.keys.iter().filter(|k| sight.contains(k.1)) {
        let Some(o) = engine.project.overlay(key.layer) else { continue };
        let mut painter = painter.clone();
        painter.multiply_opacity(if *inside && o.visible { 1.0 } else { 0.45 });
        let open = row_of(o.id).is_some_and(|r| !r.lanes.is_empty());
        // In a summary there may be different ones in one place.
        let how = if open { motion::how(o, *key) } else { Some(stopenmotion_core::Interpolation::Linear) };
        paint_key(&painter, *at, how, engine.is_keyed(*key), if open { motion::SIZE } else { 4.0 });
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
    } else if clip.is_sketch() {
        "Drag to move, or a dot to move that sketch. Drag an end to change how long it lasts. C splits at the playhead."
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

/// Each sketch as a frame of its own, for as long as it is held. A blank one is only an outline.
fn paint_sketches(painter: &Painter, layout: &Layout, rect: Rect, clip: &Overlay, engine: &Engine, images: &mut Images) {
    let Some(layer) = &clip.sketch else { return };
    let (sight, aspect) = (painter.clip_rect(), engine.project.aspect());
    let mut painter = painter.clone();
    painter.multiply_opacity(if is_shown(engine, clip) { 1.0 } else { 0.35 });
    if layer.sketches.is_empty() && rect.intersects(sight) {
        let text = pos2(rect.left() + 8.0, rect.center().y);
        painter.rect_stroke(rect, 4.0, Stroke::new(1.0, SKETCH.gamma_multiply(0.5)), StrokeKind::Inside);
        painter.text(text, Align2::LEFT_CENTER, "Draw in the viewer", FontId::proportional(12.0), WEAK);
    }
    let chosen = engine.selected == Selected::Overlay(clip.id);
    for block in layout.sketches.iter().filter(|b| b.layer == clip.id && b.rect.intersects(sight)) {
        let Some(i) = layer.shown(block.from - clip.start) else { continue };
        let sketch = &layer.sketches[i];
        let blank = sketch.strokes.is_empty();
        let cell = block.rect;
        let round = 4.0_f32.min(cell.width() / 3.0);
        painter.rect_filled(cell, round, if blank { Color32::from_rgb(30, 29, 38) } else { Color32::from_rgb(58, 54, 82) });
        let small = (cell.height() - 4.0).min((layout.cell - GAP - 4.0) / aspect);
        let picture = Rect::from_min_size(pos2(cell.left() + 2.0, cell.center().y - small / 2.0), vec2(small * aspect, small));
        if small > 8.0
            && let Some((texture, from, to)) = images.sheet((clip.id, sketch.at), &sketch.strokes, small * painter.ctx().pixels_per_point(), None)
        {
            let at = |p: stopenmotion_core::Pt| picture.min + vec2(p.x, p.y) * small;
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.with_clip_rect(picture.intersect(sight)).image(texture.id(), Rect::from_min_max(at(from), at(to)), uv, Color32::WHITE);
        }
        // For how long it is held.
        let (from, to) = (cell.left() + layout.cell - GAP, cell.right() - 9.0);
        if to > from + 4.0 && !blank {
            let line = Stroke::new(1.5, SKETCH.gamma_multiply(0.5));
            painter.hline(from..=to, cell.center().y, line);
            painter.vline(to, cell.center().y - 4.0..=cell.center().y + 4.0, line);
        }
        // The one at the playhead is the one that Delete and the keys for holds are about.
        let here = chosen && block.holds(engine.time()) && engine.sketch_comes_first();
        let border = match () {
            _ if here => Stroke::new(2.0, ACCENT),
            _ if chosen => Stroke::new(1.0, ACCENT.gamma_multiply(0.6)),
            _ => Stroke::new(1.0, SKETCH.gamma_multiply(0.45)),
        };
        painter.rect_stroke(cell, round, border, StrokeKind::Inside);
        if here && !clip.locked && layer.hold && cell.width() > 24.0 {
            let grip = Rect::from_center_size(pos2(cell.right() - GRIP, cell.center().y), vec2(3.0, cell.height() * 0.45));
            painter.rect_filled(grip, 1.5, ACCENT);
        }
    }
}

/// A dot for each tick of a motion path.
fn paint_marks(painter: &Painter, layout: &Layout, engine: &Engine) {
    let sight = painter.clip_rect().expand(6.0);
    for clip in engine.project.overlays.iter().filter(|_| layout.cell > 7.0) {
        let Some(path) = &clip.path else { continue };
        let mut painter = painter.clone();
        painter.multiply_opacity(if is_shown(engine, clip) { 1.0 } else { 0.35 });
        let points = along(layout, layout.clip_rect(clip), clip, path);
        points.into_iter().filter(|p| sight.contains(*p)).for_each(|p| _ = painter.circle_filled(p, 2.5, color_of(path)));
    }
}

fn color_of(path: &MotionPath) -> Color32 {
    let [r, g, b] = path.color;
    Color32::from_rgb(r, g, b)
}

/// How far along the path one is where each frame begins.
fn along(layout: &Layout, rect: Rect, clip: &Overlay, path: &MotionPath) -> Vec<Pos2> {
    let room = rect.shrink2(vec2(0.0, 6.0));
    let at = |i: u32| path.easing.at(i as f32 / (path.ticks - 1).max(1) as f32).clamp(0.0, 1.0);
    (0..path.ticks).map(|i| pos2(layout.start_x(clip.start + i as i64), room.bottom() - at(i) * room.height())).collect()
}

/// The easing of a path.
fn paint_easing(painter: &Painter, layout: &Layout, rect: Rect, clip: &Overlay, path: &MotionPath) {
    painter.rect_filled(rect, 4.0, Color32::from_rgb(44, 38, 28));
    let inside = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    inside.line(along(layout, rect, clip, path), Stroke::new(1.5, color_of(path).gamma_multiply(0.7)));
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
fn is_shown(engine: &Engine, clip: &Overlay) -> bool {
    engine.project.is_on(clip)
}

fn paint_frame(painter: &Painter, rect: Rect, clip: &Overlay, engine: &Engine) {
    let sight = painter.clip_rect();
    let inside = painter.with_clip_rect(rect.intersect(sight));
    if !is_shown(engine, clip) {
        painter.rect_filled(rect, 4.0, Color32::from_black_alpha(170));
    }

    let chosen = engine.selected == Selected::Overlay(clip.id);
    let border = if chosen { Stroke::new(2.0, ACCENT) } else { Stroke::new(1.0, theme::LATER.gamma_multiply(0.7)) };
    painter.rect_stroke(rect, 4.0, border, StrokeKind::Inside);
    if chosen && !clip.locked && rect.width() > 24.0 {
        for x in [rect.left() + GRIP, rect.right() - GRIP] {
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
