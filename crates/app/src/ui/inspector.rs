//! What is in the panels for the chosen layer, onion skinning, the shot, and markers.

use super::theme::{self, ACCENT, WEAK, icon_button};
use super::Actions;
use super::flow::Flow;
use super::graph::interpolations;
use super::motion::{self, key_button};
use crate::action::{Action, BrushShape, Selected, Tool};
use crate::engine::{Engine, count};
use crate::panels::Pane;
use crate::shortcuts::Command;
use eframe::egui::{
    self, Align, Color32, CursorIcon, DragValue, Id, Layout, Rect, RichText, Sense, Slider, Stroke, StrokeKind, Ui, pos2,
    vec2,
};
use egui_phosphor::regular as icon;
use stopenmotion_core::guide::MAX_TICKS;
use stopenmotion_core::project::MAX_GRID;
use super::dialogs::{has_own_shape, own_shape, shape_box};
use stopenmotion_core::pt::pt;
use stopenmotion_speech as speech;
use stopenmotion_core::animate::{HOME, Moving};
use stopenmotion_core::sketch;
use stopenmotion_core::{Easing, KeyRef, Kind, Onion, Overlay, Property, Slot, Timing, Value};

const LABEL: f32 = 78.0;
/// The least width of a column, if there is more than one.
const COLUMN: f32 = 240.0;
/// A row that has less than this has its label above it.
const NARROW: f32 = 236.0;

/// What a panel is called: that of the layer goes by what is chosen.
pub fn title(engine: &Engine, pane: Pane) -> &'static str {
    match chosen(engine) {
        Some(overlay) if pane == Pane::Layer => super::layers::kind(overlay).1,
        _ => pane.title(),
    }
}

fn chosen(engine: &Engine) -> Option<&Overlay> {
    let Selected::Overlay(id) = engine.selected else { return None };
    engine.project.overlay(id)
}

/// Whether the panel is the one for a layer that was chosen only now. Opens it if it is closed.
pub fn just_chosen(ui: &Ui, engine: &Engine, pane: Pane, out: &mut Actions) -> bool {
    if pane != Pane::Layer {
        return false;
    }
    let last = Id::unique("last chosen");
    let new = ui.data(|d| d.get_temp::<Selected>(last)).unwrap_or_default() != engine.selected;
    ui.data_mut(|d| d.insert_temp(last, engine.selected));
    let new = new && engine.selected != Selected::None;
    if new && engine.settings.collapsed.contains("layer") {
        out.push(Action::CollapseSection { section: "layer".into(), on: false });
    }
    new
}

/// The rows of a panel, in as many columns as it has room for.
pub fn show(ui: &mut Ui, engine: &Engine, pane: Pane, out: &mut Actions) {
    Flow::show(ui, COLUMN, |f| match pane {
        Pane::Layer => layer(f, engine, out),
        Pane::Onion => {
            let mut o = engine.project.onion;
            onion_fields(f, &mut o);
            if o != engine.project.onion {
                out.push(Action::SetOnion { onion: o });
            }
        }
        Pane::Shot => picture(f, engine, out),
        Pane::Markers => pins(f, engine, out),
        Pane::Viewer | Pane::Timeline | Pane::Graph | Pane::Angles => {}
    });
}

pub fn has_buttons(engine: &Engine, pane: Pane) -> bool {
    pane == Pane::Onion || pane == Pane::Layer && chosen(engine).is_some()
}

/// Those in the title of a panel, from right to left. They work also while it is closed.
pub fn buttons(ui: &mut Ui, engine: &Engine, pane: Pane, out: &mut Actions) {
    match pane {
        Pane::Onion => {
            let mut o = engine.project.onion;
            if eye(ui, o.enabled, "onion skinning") {
                o.enabled = !o.enabled;
                out.push(Action::SetOnion { onion: o });
            }
        }
        Pane::Layer => {
            let Some(overlay) = chosen(engine) else { return };
            let mut edited = overlay.clone();
            if icon_button(ui, icon::TRASH, "Delete layer", false, !overlay.locked).clicked() {
                out.push(Action::DeleteOverlay { id: overlay.id });
            }
            let (symbol, verb) = if overlay.locked { (icon::LOCK_SIMPLE, "Unlock layer") } else { (icon::LOCK_SIMPLE_OPEN, "Lock layer") };
            if icon_button(ui, symbol, verb, overlay.locked, true).clicked() {
                edited.locked = !edited.locked;
            }
            let toggle = if overlay.is_sound() { speaker } else { eye };
            if toggle(ui, overlay.visible, "layer") {
                edited.visible = !edited.visible;
            }
            if edited != *overlay {
                out.push(Action::PutOverlay { overlay: edited });
            }
        }
        _ => {}
    }
}

/// The pictures to come back to, with what was said about them.
fn pins(f: &mut Flow, engine: &Engine, out: &mut Actions) {
    let project = &engine.project;
    let pinned: Vec<usize> = (0..project.frames.len()).filter(|i| project.frames[*i].pin.is_some()).collect();
    if pinned.is_empty() {
        let key = engine.key(Command::AddMarker);
        let text = if key.is_empty() { "No markers".to_owned() } else { format!("No markers. {key} adds one to the current frame.") };
        f.add(|ui| ui.weak(text));
    }
    for i in pinned {
        let note = project.frames[i].pin.as_deref().unwrap_or_default();
        f.add(|ui| ui.push_id(project.frames[i].id, |ui| {
            let size = vec2(ui.available_width(), 26.0);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, icon::X, "Remove marker", false, true).clicked() {
                    out.push(Action::Pin { frame: Some(i), note: None });
                }
                let seconds = i as f64 / project.fps;
                let what = if note.is_empty() { "–" } else { note };
                let text = format!("{seconds:.1} s   Frame {}   {what}", i + 1);
                let width = ui.available_width() - 4.0;
                if left_button(ui, &text, width).on_hover_text(what).clicked() {
                    out.push(Action::GotoFrame { frame: i });
                }
            });
        }));
    }
}

/// How the pictures come out in the film.
fn picture(f: &mut Flow, engine: &Engine, out: &mut Actions) {
    let project = &engine.project;
    let (mut shape, mut at) = (project.shape, project.shape_at);
    let tip = "Frames per exposure for new captures. On 2s at 24 fps you shoot 12 exposures a second. \
               Single holds can be changed later.";
    tipped_row(f, "Shoot on", tip, |ui, tip| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().button_padding.x = 5.0;
        for frames in 1..=4 {
            let button = egui::Button::selectable(project.per_picture == frames, format!("{frames}s")).min_size(vec2(24.0, 24.0));
            let name = format!("Shoot on {frames}s");
            if ui.add(button).on_hover_text(tip).accessible_name(name).clicked() {
                out.push(Action::SetPerPicture { frames });
            }
        }
        // Always in its place, so that nothing below it moves.
        let differ = (0..project.frames.len())
            .any(|i| project.held(i).1 - project.held(i).0 + 1 != project.per_picture);
        let all = "Re-times every captured frame to this exposure. Existing holds are replaced.";
        ui.add_space(2.0);
        // The word, if there is room for it.
        let button = egui::Button::new(if ui.available_width() > 50.0 { "Apply" } else { icon::CHECK }).min_size(vec2(24.0, 24.0));
        if ui.add_enabled(differ, button).on_hover_text(all).accessible_name("Apply exposure to all frames").clicked() {
            out.push(Action::HoldAll { frames: project.per_picture });
        }
    });
    row(f, "Aspect ratio", |ui| shape_box(ui, "shot", &mut shape, project.size(), ui.available_width().min(420.0), true));
    if has_own_shape(f.ctx(), "shot", shape) {
        row(f, "", |ui| own_shape(ui, "shot", &mut shape));
    }
    if shape.is_some() {
        let tip = "Position of the crop. You can also drag it in the viewer.";
        tipped_row(f, "Crop", tip, |ui, tip| {
            // With room for the button after it.
            ui.spacing_mut().slider_width = (ui.available_width() - 68.0).clamp(56.0, 420.0);
            if project.shape_moves {
                // For the picture one is at, or the last one taken.
                let here = project.frame_near(engine.slot());
                let mut part = project.part_at(here.unwrap_or(0));
                let slider = Slider::new(&mut part, 0.0..=1.0).show_value(false);
                if ui.add_enabled(here.is_some(), slider).on_hover_text(tip).accessible_name("Crop position").changed()
                    && let Some(frame) = here
                {
                    out.push(Action::SetPart { frame, at: Some(part) });
                }
                let chosen = here.map(|i| project.held(i).0).filter(|i| project.frames[*i].part.is_some());
                if let Some(frame) = chosen
                    && ui.button(icon::X).on_hover_text("Remove the crop keyframe on this frame").accessible_name("Remove crop keyframe").clicked()
                {
                    out.push(Action::SetPart { frame, at: None });
                }
                return;
            }
            ui.add(Slider::new(&mut at, 0.0..=1.0).show_value(false)).on_hover_text(tip).accessible_name("Crop position");
            if at != 0.5 && ui.button("Center").clicked() {
                at = 0.5;
            }
        });
        let mut moves = project.shape_moves;
        let tip = "Keyframes the crop. Dragging it sets a keyframe on the current frame; positions in between \
                   are interpolated. Keyframes are marked in the timeline.";
        if f.add(|ui| ui.checkbox(&mut moves, "Animate crop").on_hover_text(tip).changed()) {
            out.push(Action::MoveShape { on: moves });
        }
        if moves && !project.frames.iter().any(|f| f.part.is_some()) {
            f.add(|ui| ui.weak("No keyframes. Drag the crop to set one."));
        }
    }
    if (shape, at) != (project.shape, project.shape_at) {
        out.push(Action::SetShape { shape, at });
    }
    f.add(|ui| ui.horizontal_wrapped(|ui| {
        let (mut on, mut lines) = (project.show_grid, project.grid);
        let size = vec2(LABEL, ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(LABEL);
            if ui.checkbox(&mut on, "Grid").on_hover_text(engine.hint("Composition grid. Not exported.", Command::Grid)).changed() {
                out.push(Action::ShowGrid { on });
            }
        });
        for (i, prefix, name, what) in [(0, "x ", "Grid lines x", "Vertical lines"), (1, "y ", "Grid lines y", "Horizontal lines")] {
            let tip = format!("{what}, 0 to {MAX_GRID}. 2 × 2 is the rule of thirds.");
            let field = DragValue::new(&mut lines[i]).range(0..=MAX_GRID).speed(0.1).prefix(prefix);
            if ui.add(field).on_hover_text(tip).accessible_name(name).changed() {
                out.push(Action::SetGrid { lines });
                if !on {
                    // Or one would not see what one sets.
                    out.push(Action::ShowGrid { on: true });
                }
            }
        }
    }));
    brightness(f, engine, out);
}

fn row(f: &mut Flow, label: &str, add: impl FnOnce(&mut Ui)) {
    tipped_row(f, label, "", |ui, _| add(ui));
}

/// A labelled row. Hovering the label shows `tip`, which `add` gets to put on the control as well.
fn tipped_row(f: &mut Flow, label: &str, tip: &str, add: impl FnOnce(&mut Ui, &str)) {
    marked_row(f, label, tip, |_, _| {}, add);
}

/// With something small at the end of the label.
fn marked_row(f: &mut Flow, label: &str, tip: &str, mark: impl FnOnce(&mut Ui, Rect), add: impl FnOnce(&mut Ui, &str)) {
    let above = f.width() < NARROW;
    let mut mark = Some(mark);
    let mut name = |ui: &mut Ui, height: f32| {
        let (rect, name) = ui.allocate_exact_size(vec2(LABEL, height), Sense::hover());
        if !tip.is_empty() {
            name.on_hover_text(tip);
        }
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, font, WEAK);
        if let Some(mark) = mark.take() {
            mark(ui, Rect::from_center_size(pos2(rect.right() - 9.0, rect.center().y), vec2(24.0, 24.0)));
        }
    };
    f.add(|ui| {
        if above && !label.is_empty() {
            ui.spacing_mut().item_spacing.y = 2.0;
            name(ui, 16.0);
        }
        let fields = |ui: &mut Ui| {
            if !above {
                name(ui, 22.0);
            }
            // As wide as the panel lets them be, with room for the number after a slider.
            ui.spacing_mut().slider_width = (ui.available_width() - 58.0).clamp(56.0, 420.0);
            add(ui, tip);
        };
        // What finds no room beside the others goes below them.
        if above { ui.horizontal_wrapped(fields).response } else { ui.horizontal(fields).response };
    });
}

fn percent<'a>(value: &'a mut f32) -> Slider<'a> {
    Slider::new(value, 0.0..=1.0)
        .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
        .custom_parser(|s| s.trim().trim_end_matches('%').parse::<f64>().ok().map(|v| v / 100.0))
}

fn speaker(ui: &mut Ui, on: bool, what: &str) -> bool {
    let (symbol, verb) = if on { (icon::SPEAKER_HIGH, "Mute") } else { (icon::SPEAKER_SLASH, "Unmute") };
    icon_button(ui, symbol, &format!("{verb} {what}"), false, true).clicked()
}

fn eye(ui: &mut Ui, on: bool, what: &str) -> bool {
    let (symbol, verb) = if on { (icon::EYE, "Hide") } else { (icon::EYE_SLASH, "Show") };
    icon_button(ui, symbol, &format!("{verb} {what}"), false, true).clicked()
}

const ONION: &str = "Overlays neighboring frames on the live view. Not exported.";

fn onion_fields(f: &mut Flow, o: &mut Onion) {
    let more = Id::unique("more onion");
    let mut open = f.ctx().data(|d| d.get_temp(more).unwrap_or(false));
    f.enabled = o.enabled;
    let tip = &format!("{ONION}\n\nNumber of previous exposures, 0 to 10.");
    tipped_row(f, "Frames before", tip, |ui, tip| {
        ui.add(Slider::new(&mut o.before, 0..=10)).on_hover_text(tip).accessible_name("Onion frames before");
    });
    let tip = "Number of following exposures, 0 to 10. Used when you retake or insert.";
    tipped_row(f, "Frames after", tip, |ui, tip| {
        ui.add(Slider::new(&mut o.after, 0..=10)).on_hover_text(tip).accessible_name("Onion frames after");
    });
    let tip = "Opacity of the nearest onion skin. Falloff sets how it drops from there.";
    tipped_row(f, "Opacity", tip, |ui, tip| {
        ui.add(percent(&mut o.opacity)).on_hover_text(tip).accessible_name("Onion opacity");
    });
    let arrow = if open { icon::CARET_DOWN } else { icon::CARET_RIGHT };
    let button = egui::Button::new(RichText::new(format!("{arrow}  More")).color(WEAK)).frame(false);
    if f.add(|ui| ui.add(button).accessible_name("More onion skinning settings").clicked()) {
        open = !open;
        f.ctx().data_mut(|d| d.insert_temp(more, open));
    }
    if !open {
        return;
    }
    let tip = falloff_tip(o);
    tipped_row(f, "Falloff", &tip, |ui, tip| {
        ui.add(percent(&mut o.falloff)).on_hover_text(tip).accessible_name("Onion falloff");
    });
    let tip = "Tints previous and following frames, to tell them apart.";
    tipped_row(f, "Tint", tip, |ui, tip| {
        ui.checkbox(&mut o.tint, "Orange / blue").on_hover_text(tip);
    });
    f.add(|ui| {
        ui.checkbox(&mut o.on_pictures, "Show on captured frames")
            .on_hover_text("Also onion skins captured frames when you scrub. Otherwise only the live view.")
    });
}

fn falloff_tip(o: &Onion) -> String {
    let mut tip = "Opacity drop per frame away from the current one. 0% keeps all equal, 100% shows only the \
                   nearest."
        .to_owned();
    let shown = o.before.max(o.after);
    if shown > 1 {
        let strengths: Vec<_> =
            (1..=shown.min(5)).map(|d| format!("{:.0}%", o.opacity_at(d) * 100.0)).collect();
        let more = if shown > 5 { ", …" } else { "" };
        tip += &format!("\n\nOpacity, nearest first: {}{more}", strengths.join(", "));
    }
    tip
}

/// Always one line high: it changes with every frame during playback.
fn brightness(f: &mut Flow, engine: &Engine, out: &mut Actions) {
    let mut on = engine.project.even_brightness;
    f.add(|ui| ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), Layout::left_to_right(Align::Center), |ui| {
        if ui
            .checkbox(&mut on, "Deflicker")
            .on_hover_text(engine.hint(
                "Evens out exposure flicker in playback and export. Keeps fades and cuts; source files are \
                 not changed.",
                Command::Deflicker,
            ))
            .changed()
        {
            out.push(Action::SetEvenBrightness { on });
        }
        let text = match (engine.project.even_brightness, engine.measuring(), engine.slot()) {
            (false, ..) | (true, 0, Slot::Live | Slot::Empty(_)) => return,
            (true, 0, Slot::Frame(i)) => match ((engine.frame_gain(i) - 1.0) * 100.0).round() as i32 {
                0 => "no correction".to_owned(),
                percent => format!("{percent:+}%"),
            },
            (true, n, _) => format!("analyzing {n}"),
        };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(text).color(WEAK)).truncate())
                .on_hover_text("Exposure correction on this frame");
        });
    }));
}

/// The chosen layer: what there is to set depends on what kind it is.
fn layer(f: &mut Flow, engine: &Engine, out: &mut Actions) {
    let Some(overlay) = chosen(engine) else {
        if engine.tool == Tool::Draw {
            f.add(|ui| ui.weak("Draw in the viewer to add a sketch layer."));
            brush_fields(f, engine, out);
            return;
        }
        f.add(|ui| ui.weak("No layer selected"));
        return;
    };
    let mut edited = overlay.clone();
    row(f, "Name", |ui| {
        let width = ui.available_width();
        ui.push_id(overlay.id, |ui| name_field(ui, &mut edited.name, width));
    });
    if !overlay.is_path() {
        row(f, "Use as", |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (on, name, tip) in [(false, "Reference", "To animate against. Not exported."), (true, "Export", "Part of the film. What is higher in the timeline is in front; the captured frames are behind all layers.")] {
                if ui.add(egui::Button::selectable(overlay.in_film() == on, name)).on_hover_text(tip).clicked() {
                    out.push(Action::SetLayer { row: overlay.row, visible: None, locked: None, export: Some(on) });
                }
            }
        });
    }
    f.enabled = !overlay.locked;
    if overlay.is_sketch() {
        // First, as it is what one comes here for.
        brush_fields(f, engine, out);
        sketch_fields(f, engine, overlay, &mut edited, out);
    }
    // What moves is shown as it is now, and a change to it is a keyframe here.
    let time = engine.time();
    let posed = overlay.posed(time);
    let mut now = posed.clone();
    if !overlay.is_sound() {
        transform_fields(f, engine, overlay, &mut now, out);
        key_fields(f, engine, out);
        f.enabled = !overlay.locked;
    }
    match overlay.kind {
        Kind::Path => path_fields(f, engine, &mut edited),
        Kind::Sketch => split(f, engine, overlay, out),
        Kind::Sound => {
            timing_fields(f, engine, &mut edited, out);
            sound_fields(f, engine, &mut edited, out);
            split(f, engine, overlay, out);
        }
        Kind::Picture => {
            timing_fields(f, engine, &mut edited, out);
            split(f, engine, overlay, out);
        }
    }
    edited.take_pose(&posed, &now, time);
    if edited != *overlay {
        out.push(Action::PutOverlay { overlay: edited });
    }
}

/// A name in a list, at the left as all text in the panel.
fn left_button(ui: &mut Ui, text: &str, width: f32) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 26.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    if r.hovered() || r.has_focus() {
        ui.painter().rect_filled(rect, 6.0, theme::RAISED);
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(super::in_order(text), font, theme::TEXT);
    let at = pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).galley(at, galley, theme::TEXT);
    r
}

fn name_field(ui: &mut Ui, name: &mut String, width: f32) -> egui::Response {
    // Typed into a copy, because on the way to a new name it may be empty for a moment.
    let id = ui.scope_id().with("name");
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| name.clone());
    let field = egui::TextEdit::singleline(&mut text).desired_width(width - 10.0).char_limit(60);
    let r = ui.add(field).accessible_name("Name");
    if r.changed() && !text.trim().is_empty() {
        *name = text.trim().to_owned();
    }
    // Asked first: it needs the lock that `data_mut` holds.
    let focused = r.has_focus();
    ui.data_mut(|d| {
        if focused {
            d.insert_temp(id, text);
        } else {
            d.remove::<String>(id);
        }
    });
    r
}

fn start_field(f: &mut Flow, engine: &Engine, o: &mut Overlay) {
    let tip = "Timeline frame where the layer starts. Below 1, it starts before the film does.";
    tipped_row(f, "Start", tip, |ui, tip| {
        let mut frame = o.start + 1;
        let field = DragValue::new(&mut frame).speed(0.2).prefix("frame ");
        if ui.add(field).on_hover_text(tip).accessible_name("Start frame").changed() {
            o.start = frame - 1;
        }
        if ui.button("Playhead").on_hover_text("Start at the current frame").accessible_name("Start at playhead").clicked() {
            o.start = engine.project.time_of(engine.slot()) as i64;
        }
    });
}

/// Colors that show on most pictures and can be told apart.
const COLORS: [(&str, [u8; 3]); 6] = [
    ("Red", sketch::COLOR),
    ("Yellow", [255, 214, 51]),
    ("Green", [72, 214, 120]),
    ("Blue", [90, 170, 255]),
    ("White", [255, 255, 255]),
    ("Black", [20, 20, 20]),
];

/// What one draws with.
fn brush_fields(f: &mut Flow, engine: &Engine, out: &mut Actions) {
    let mut brush = engine.settings.brush;
    let drawing = engine.tool == Tool::Draw;
    row(f, "Draw", |ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        ui.spacing_mut().button_padding.x = 4.0;
        for (shape, symbol, name) in [
            (BrushShape::Pencil, icon::PENCIL_SIMPLE, "Pencil"),
            (BrushShape::Line, icon::LINE_SEGMENT, "Line. Shift snaps to 15°."),
            (BrushShape::Arrow, icon::ARROW_UP_RIGHT, "Arrow. Shift snaps to 15°."),
            (BrushShape::Rectangle, icon::RECTANGLE, "Rectangle. Shift makes a square."),
            (BrushShape::Ellipse, icon::CIRCLE, "Ellipse. Shift makes a circle."),
            (BrushShape::Eraser, icon::ERASER, "Eraser"),
        ] {
            let on = drawing && brush.shape == shape;
            let tip = match shape {
                BrushShape::Pencil => engine.hint(name, Command::Draw),
                BrushShape::Eraser => engine.hint(name, Command::Eraser),
                _ => name.to_owned(),
            };
            let button = egui::Button::selectable(on, RichText::new(symbol).size(16.0)).min_size(vec2(25.0, 26.0));
            let name = name.split('.').next().unwrap_or(name);
            if ui.add(button).on_hover_text(tip).accessible_name(name).clicked() {
                // Once more puts it away.
                out.push(Action::SetTool { tool: if on { Tool::Select } else { Tool::Draw } });
                brush.shape = shape;
            }
        }
    });
    let (undo, redo) = engine.sketch_history();
    row(f, "Lines", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (symbol, name, can, command, action) in [
            (icon::ARROW_U_UP_LEFT, "Undo line", undo, Command::Undo, Action::Undo),
            (icon::ARROW_U_UP_RIGHT, "Redo line", redo, Command::Redo, Action::Redo),
        ] {
            let button = egui::Button::new(RichText::new(symbol).size(17.0)).min_size(vec2(30.0, 26.0));
            let r = ui.add_enabled(can, button).accessible_name(name);
            if r.on_hover_text(engine.hint(name, command)).on_disabled_hover_text("No change to a sketch to take back or repeat here").clicked() {
                out.push(action);
            }
        }
    });
    row(f, "Color", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (name, color) in COLORS {
            let (rect, r) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            let chosen = brush.color == color;
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, name));
            let [red, green, blue] = color;
            ui.painter().circle(rect.center(), 7.5, Color32::from_rgb(red, green, blue), Stroke::new(1.0, theme::LINE));
            if chosen || r.hovered() || r.has_focus() {
                ui.painter().circle_stroke(rect.center(), 10.5, Stroke::new(1.5, if chosen { ACCENT } else { WEAK }));
            }
            if r.on_hover_text(name).clicked() {
                brush.color = color;
            }
        }
        ui.spacing_mut().interact_size.x = 24.0;
        ui.color_edit_button_srgb(&mut brush.color).on_hover_text("Any color");
    });
    let erasing = brush.shape == BrushShape::Eraser;
    let smaller = (engine.key(Command::BrushSmaller), engine.key(Command::BrushLarger));
    let tip = format!("{}, in percent of the frame height. {} and {} change it.", if erasing { "Size of the eraser" } else { "Thickness of the line" }, smaller.0, smaller.1);
    tipped_row(f, "Size", &tip, |ui, tip| {
        let slider = Slider::new(brush.size(), sketch::WIDTHS)
            .logarithmic(true)
            .custom_formatter(|v, _| format!("{:.1}%", v * 100.0))
            .custom_parser(|s| s.trim().trim_end_matches('%').parse::<f64>().ok().map(|v| v / 100.0));
        ui.add(slider).on_hover_text(tip).accessible_name("Brush size");
    });
    if brush != engine.settings.brush {
        out.push(Action::SetBrush { brush });
    }
}

/// The sketch on this frame, and how they all are shown.
fn sketch_fields(f: &mut Flow, engine: &Engine, layer: &Overlay, edited: &mut Overlay, out: &mut Actions) {
    let (Some(old), Some(sketch)) = (&layer.sketch, &mut edited.sketch) else { return };
    let (id, time) = (Some(layer.id), engine.time());
    let at = time - layer.start;
    let own = layer.sketched_on(time);
    let shown = old.shown(at).filter(|_| layer.strokes_at(time).is_some());
    let before = old.sketches.iter().rfind(|d| d.at < at).map(|d| layer.start + d.at);
    // One line, whatever it says, as it changes with every frame.
    f.add(|ui| ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if icon_button(ui, icon::TRASH, "Delete sketch", false, shown.is_some()).clicked() {
            out.push(Action::DeleteSketch { id, frame: Some(time) });
        }
        if icon_button(ui, icon::FILE_DASHED, &engine.hint("Blank sketch: shows nothing until the next one", Command::BlankSketch), false, !own).clicked() {
            out.push(Action::Draw { id, frame: Some(time), strokes: Vec::new(), replace: true });
        }
        if icon_button(ui, icon::COPY, &engine.hint("Copy previous sketch to this frame", Command::RepeatSketch), false, !own && before.is_some()).clicked()
            && let Some(from) = before
        {
            out.push(Action::MoveSketch { id, from, to: time, copy: true });
        }
        if icon_button(ui, icon::CARET_RIGHT, &engine.hint("Next sketch", Command::NextKeyframe), false, old.sketches.iter().any(|d| d.at > at && layer.sketched_on(layer.start + d.at))).clicked() {
            out.push(Action::StepKeyframe { forward: true });
        }
        if icon_button(ui, icon::CARET_LEFT, &engine.hint("Previous sketch", Command::PreviousKeyframe), false, before.is_some()).clicked() {
            out.push(Action::StepKeyframe { forward: false });
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let visible = old.visible();
            let count = visible.len();
            let text = match shown {
                Some(i) if old.sketches[i].strokes.is_empty() => format!("Blank, {} of {count}", i + 1 - visible.start),
                Some(i) => format!("Sketch {} of {count}", i + 1 - visible.start),
                None => "No sketch here".to_owned(),
            };
            ui.add(egui::Label::new(text).truncate());
        });
    }));
    f.add(|ui| {
        ui.checkbox(&mut sketch.hold, "Hold each sketch until the next")
            .on_hover_text("For poses and timing. Off: each sketch shows on its own frame only, like a note.")
    });
    let length = shown.map(|_| old.length_at(at));
    let tip = engine.hint("For how many frames this sketch is shown. Those after it move along. You can also drag its right edge in the timeline.", Command::HoldLonger);
    tipped_row(f, "Hold", &tip, |ui, tip| {
        let mut frames = length.unwrap_or(1);
        let unit = if frames == 1 { " frame" } else { " frames" };
        let field = DragValue::new(&mut frames).range(1..=1000).speed(0.1).suffix(unit).update_while_editing(false);
        if ui.add_enabled(length.is_some() && old.hold, field).on_hover_text(tip).accessible_name("Hold sketch").changed() {
            out.push(Action::HoldSketch { id, frame: Some(time), frames: frames as u32 });
        }
    });
    let tip = "Re-times all sketches of this layer, from the first one: each is shown for this many frames.";
    let visible = &old.sketches[old.visible()];
    tipped_row(f, "Expose on", tip, |ui, tip| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().button_padding.x = 5.0;
        for frames in 1..=4u32 {
            let even = visible.len() > 1 && visible.windows(2).all(|d| d[1].at - d[0].at == i64::from(frames));
            let button = egui::Button::selectable(even, format!("{frames}s")).min_size(vec2(24.0, 24.0));
            if ui.add_enabled(visible.len() > 1, button).on_hover_text(tip).accessible_name(format!("Expose sketches on {frames}s")).clicked() {
                out.push(Action::ExposeSketches { id, frames });
            }
        }
    });
    let tip = "Sketches that shine through while you draw: how many before this frame, and how many after.";
    tipped_row(f, "Onion skin", tip, |ui, tip| {
        for (n, prefix, name) in [(0, "before ", "Sketches before"), (1, "after ", "Sketches after")] {
            let field = DragValue::new(&mut sketch.onion[n]).range(0..=sketch::MAX_ONION).speed(0.05).prefix(prefix);
            ui.add(field).on_hover_text(tip).accessible_name(name);
        }
    });
    start_field(f, engine, edited);
    f.add(|ui| ui.separator());
}

fn path_fields(f: &mut Flow, engine: &Engine, o: &mut Overlay) {
    start_field(f, engine, o);
    let Some(path) = &mut o.path else { return };
    let tip = "Length of the move in frames, one tick per frame, both ends included. You can also drag its ends in the timeline.";
    tipped_row(f, "Duration", tip, |ui, tip| {
        ui.add(DragValue::new(&mut path.ticks).range(2..=MAX_TICKS).speed(0.2).suffix(" frames"))
            .on_hover_text(tip)
            .accessible_name("Duration");
        let seconds = path.ticks as f64 / engine.project.fps;
        ui.weak(format!("{seconds:.2} s"));
    });
    let every = engine.project.per_picture;
    if every > 1 {
        f.add(|ui| ui.weak(format!("Shooting on {every}s: the long ticks are your exposures.")));
    }
    row(f, "Easing", |ui| _ = easing_box(ui, &mut path.easing, false, false));
    curve_editor(f, &mut path.easing, false);
    let tip = format!("Length of the ticks, {:.0}% of the frame height. Display only.", path.tick_length * 100.0);
    tipped_row(f, "Tick size", &tip, |ui, tip| {
        ui.add(Slider::new(&mut path.tick_length, 0.01..=0.3).show_value(false)).on_hover_text(tip).accessible_name("Tick size");
    });
    row(f, "Color", |ui| {
        ui.color_edit_button_srgb(&mut path.color);
        if ui.button("Reverse path").on_hover_text("Swaps the start and the end").clicked() {
            path.anchors.reverse();
            for a in &mut path.anchors {
                std::mem::swap(&mut a.h_in, &mut a.h_out);
            }
        }
    });
    f.add(|ui| ui.weak("Double-click: add point. Alt-click: corner / smooth."));
}

/// Distance against time, with two handles to shape it.
/// `beyond`: whether it may overshoot, which there is no path for.
fn curve_editor(f: &mut Flow, easing: &mut Easing, beyond: bool) {
    f.add(|ui| curve(ui, easing, beyond));
}

fn curve(ui: &mut Ui, easing: &mut Easing, beyond: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 128.0), Sense::hover());
    let plot = rect.shrink2(vec2(26.0, 14.0));
    let painter = &ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, theme::SUNKEN);
    // With all of it in sight, and as it was while something is dragged.
    let c = easing.as_custom();
    let all = if beyond { (c[1].min(c[3]).min(0.0), c[1].max(c[3]).max(1.0)) } else { (0.0, 1.0) };
    let id = ui.scope_id().with("curve range");
    let (low, high) = ui.data(|d| d.get_temp(id)).filter(|_| ui.input(|i| i.pointer.primary_down())).unwrap_or(all);
    ui.data_mut(|d| d.insert_temp(id, (low, high)));
    let at = |x: f32, y: f32| pos2(plot.left() + x * plot.width(), plot.bottom() - (y - low) / (high - low) * plot.height());
    painter.rect_stroke(Rect::from_two_pos(at(0.0, 0.0), at(1.0, 1.0)), 0.0, Stroke::new(1.0, theme::LINE), StrokeKind::Middle);
    let curve: Vec<_> = (0..=48).map(|i| i as f32 / 48.0).map(|t| at(t, easing.at(t))).collect();
    let mut points = easing.as_custom();
    let custom = matches!(easing, Easing::Custom(_));
    let color = if custom { Color32::WHITE } else { WEAK };
    for (i, end) in [at(0.0, 0.0), at(1.0, 1.0)].into_iter().enumerate() {
        let handle = at(points[2 * i], points[2 * i + 1]);
        painter.line_segment([end, handle], Stroke::new(1.0, WEAK));
        let r = ui
            .interact(Rect::from_center_size(handle, vec2(20.0, 20.0)), ui.scope_id().with(("curve", i)), Sense::drag())
            .on_hover_cursor(if ui.input(|i| i.pointer.primary_down()) { CursorIcon::Grabbing } else { CursorIcon::Grab });
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, format!("Curve handle {}", i + 1)));
        painter.circle(handle, 5.0, if r.hovered() || r.dragged() { ACCENT } else { color }, Stroke::new(1.0, Color32::BLACK));
        if r.dragged()
            && let Some(p) = r.interact_pointer_pos()
        {
            points[2 * i] = ((p.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
            let y = low + (plot.bottom() - p.y) / plot.height() * (high - low);
            points[2 * i + 1] = if beyond { y.clamp(-3.0, 4.0) } else { y.clamp(0.0, 1.0) };
            *easing = Easing::Custom(points);
        }
    }
    painter.line(curve, Stroke::new(2.0, ACCENT));
    let font = egui::FontId::proportional(10.0);
    painter.text(plot.center_bottom() + vec2(0.0, 2.0), egui::Align2::CENTER_TOP, "time", font.clone(), WEAK);
    painter.text(plot.left_top() + vec2(4.0, 2.0), egui::Align2::LEFT_TOP, "progress", font, WEAK);
}

/// When it plays, and how fast.
fn timing_fields(f: &mut Flow, engine: &Engine, o: &mut Overlay, out: &mut Actions) {
    let fps = engine.project.fps;
    start_field(f, engine, o);
    let sound = o.is_sound();
    if o.count > 1 {
        let tip = match o.timing {
            _ if sound => {
                "Playback speed. Pitch changes with it."
            }
            Timing::RealTime { .. } => "Playback speed. 100% is native speed.",
            Timing::PerFrame { .. } => {
                "Clip frames per timeline frame. 1 shows every frame, 2 every other one, 0.5 holds each on 2s."
            }
        };
        let rate = |f: &mut Flow, o: &mut Overlay| tipped_row(f, "Speed", tip, |ui, tip| match &mut o.timing {
            Timing::RealTime { speed } => {
                let field = DragValue::new(speed)
                    .range(0.001..=1000.0)
                    .speed(0.005)
                    .update_while_editing(false)
                    .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                    .custom_parser(|s| s.trim().trim_end_matches('%').parse::<f64>().ok().map(|v| v / 100.0));
                ui.add(field).on_hover_text(tip).accessible_name("Playback rate");
                ui.weak("native speed");
            }
            Timing::PerFrame { step } => {
                let field = DragValue::new(step)
                    .range(0.001..=1000.0)
                    .speed(0.02)
                    .max_decimals(2)
                    .update_while_editing(false);
                ui.add(field).on_hover_text(tip).accessible_name("Playback rate");
                ui.weak("clip frames / frame");
            }
        });
        rate(f, o);
        let (label, tip) = if sound {
            ("Duration", "Length on the timeline. You can also trim it by dragging its ends.")
        } else if o.looped {
            (
                "Loop length",
                "Timeline frames per loop. Changing it retimes the clip.",
            )
        } else {
            (
                "Duration",
                "Length on the timeline. Changing it retimes the clip; drag its ends to trim instead.",
            )
        };
        tipped_row(f, label, tip, |ui, tip| {
            let mut frames = if sound { o.duration(fps).map_or(o.pass(fps), |d| d.max(1)) } else { o.pass(fps) };
            if ui
                .add(DragValue::new(&mut frames).range(1..=100_000).speed(0.3).suffix(" frames").update_while_editing(false))
                .on_hover_text(tip)
                .accessible_name("Duration")
                .changed()
            {
                if sound {
                    // Cut rather than sped up, which is what one means with music.
                    out.push(Action::TrimOverlay { id: o.id, start: None, end: Some(o.start + frames) });
                } else {
                    o.fit_pass(frames, fps);
                }
            }
        });
        row(f, "Loop", |ui| {
            ui.checkbox(&mut o.looped, "Repeat at the end");
        });
    }
    if sound || o.count < 2 {
        return;
    }
    row(f, "Timing", |ui| {
            let real = matches!(o.timing, Timing::RealTime { .. });
            if ui
                .selectable_label(real, "Real time")
                .on_hover_text("Plays at the clip's native speed, dropping or repeating frames to match the timeline")
                .clicked()
                && !real
            {
                o.timing = Timing::RealTime { speed: 1.0 };
            }
            if ui
                .selectable_label(!real, "Frame step")
                .on_hover_text("Advances a fixed number of clip frames per timeline frame")
                .clicked()
                && real
            {
                o.timing = Timing::PerFrame { step: 1.0 };
            }
    });
    let tip = "Native frame rate, read from the file. Override it only if it is wrong.";
    tipped_row(f, "Clip fps", tip, |ui, tip| {
        ui.add(DragValue::new(&mut o.fps).range(0.1..=240.0).speed(0.1).max_decimals(3))
            .on_hover_text(tip)
            .accessible_name("Clip fps");
        ui.weak(format!("{} frames", o.count));
    });
}

fn split(f: &mut Flow, engine: &Engine, o: &Overlay, out: &mut Actions) {
    let time = engine.project.time_of(engine.slot());
    let inside = o.end(engine.project.fps).is_none_or(|end| (time as i64) < end) && time as i64 > o.start;
    let cut = egui::Button::new(format!("{}  Split at frame {}", icon::SCISSORS, time + 1)).shortcut_text(engine.key(Command::Split));
    let clicked = f.add(|ui| {
        ui.add_enabled(inside, cut)
        .on_hover_text("Splits the clip before the current frame")
        .on_disabled_hover_text("Move the playhead inside the clip to split it")
        .accessible_name("Split clip")
        .clicked()
    });
    if clicked {
        out.push(Action::CutOverlay { id: Some(o.id), at: Some(time) });
    }
}

/// In numbers, what can also be dragged in the picture. `now` is the layer as it is at this frame.
fn transform_fields(f: &mut Flow, engine: &Engine, layer: &Overlay, now: &mut Overlay, out: &mut Actions) {
    let mut keyed = |f: &mut Flow, property: Property, tip: &str, now: &mut Overlay| {
        let mark = |ui: &mut Ui, rect: Rect| key_button(ui, rect, engine, layer, property, out);
        marked_row(f, property.name(), tip, mark, |ui, tip| match property {
            Property::Opacity => _ = ui.add(percent(&mut now.opacity)).on_hover_text(tip).accessible_name("Layer opacity"),
            _ => {
                let mut value = now.value_of(property);
                if value_fields(ui, engine, layer, property, &mut value, tip, false) {
                    now.fix(property, value);
                }
                if property == Property::Rotation {
                    let reset = ui.button("Reset").on_hover_text("Resets position, scale and rotation: centered, scaled to fit");
                    if reset.accessible_name("Reset transform").clicked() {
                        let middle = if layer.parent.is_some() || !layer.is_picture() { HOME } else { pt(engine.project.aspect() / 2.0, 0.5) };
                        // Its middle, wherever the anchor is.
                        (now.center, now.scale, now.rotation) = (middle + layer.anchor, pt(1.0, 1.0), 0.0);
                    }
                }
            }
        });
    };
    if !layer.is_path() {
        keyed(f, Property::Opacity, "Opacity over the frame. Not exported.", now);
    }
    let from = match layer.parent {
        Some(_) => "the middle of the parent",
        None if !layer.is_picture() => "where it was drawn",
        None => "the center",
    };
    keyed(f, Property::Position, &format!("Offset from {from}, in percent of the frame height. You can also drag it in the viewer."), now);
    keyed(f, Property::Scale, "100% fits the frame. You can also drag a corner in the viewer; Alt scales x and y separately.", now);
    keyed(f, Property::Rotation, "Clockwise, in degrees. You can also drag the round handle in the viewer; Shift snaps to 15°.", now);
    let tip = "The point it turns and scales around, from the middle of the layer, in percent of the frame height.";
    tipped_row(f, "Anchor", tip, |ui, tip| {
        let mut at = [layer.anchor.x * 100.0, layer.anchor.y * 100.0];
        let mut changed = false;
        for (value, prefix, name) in at.iter_mut().zip([("x ", "Anchor x"), ("y ", "Anchor y")]).map(|(v, (p, n))| (v, p, n)) {
            let field = DragValue::new(value).speed(0.2).max_decimals(1).prefix(prefix).suffix("%");
            changed |= ui.add(field).on_hover_text(tip).accessible_name(name).changed();
        }
        if changed {
            out.push(Action::SetAnchorPoint { id: layer.id, anchor: pt(at[0] / 100.0, at[1] / 100.0) });
        }
    });
    let tip = "The layer it follows. It moves, scales and turns along with it, and its own values are relative to it. \
               Following a motion path carries it along the path.";
    tipped_row(f, "Parent", tip, |ui, tip| {
        let parent = layer.parent.and_then(|id| engine.project.overlay(id));
        let name = parent.map_or("None".to_owned(), |p| super::in_order(&p.name));
        let combo = egui::ComboBox::from_id_salt("parent").width(ui.available_width().clamp(80.0, 420.0)).truncate().selected_text(name);
        let menu = combo.show_ui(ui, |ui| super::layers::parents(ui, engine, layer, out));
        menu.response.on_hover_text(tip).accessible_name("Parent");
    });
}

/// Fields for a value, in percent or degrees. Whether it was changed.
fn value_fields(ui: &mut Ui, engine: &Engine, layer: &Overlay, property: Property, value: &mut Value, tip: &str, of_keyframes: bool) -> bool {
    let names: &[(&str, &str)] = match property {
        Property::Position => &[("x ", "Position x"), ("y ", "Position y")],
        Property::Scale => &[("x ", "Scale x"), ("y ", "Scale y")],
        Property::Rotation => &[("", "Rotation")],
        Property::Opacity => &[("", "Opacity")],
    };
    let mut changed = false;
    for (axis, (prefix, name)) in names.iter().enumerate() {
        let (zero, unit) = motion::scale_of(engine, layer, property, axis);
        let mut shown = (value.get(axis) - zero) * unit;
        let field = DragValue::new(&mut shown).speed(if property == Property::Rotation { 0.5 } else { 0.2 }).max_decimals(1);
        // Of several keyframes, half a number would already move the others.
        let field = field.update_while_editing(!of_keyframes);
        if ui.add(field.prefix(*prefix).suffix(motion::unit(property))).on_hover_text(tip).accessible_name(*name).changed() {
            *value = value.with(axis, zero + shown / unit).fit(property);
            changed = true;
        }
    }
    changed
}

/// The selected keyframes: when, what, and how it goes on from there.
fn key_fields(f: &mut Flow, engine: &Engine, out: &mut Actions) {
    let keys = &engine.keyed;
    // The earliest one, which the numbers are of.
    let Some((first, layer)) = keys.iter().min_by_key(|k| k.frame).and_then(|k| Some((*k, engine.project.overlay(k.layer)?))) else { return };
    let Some(key) = layer.key_at(first) else { return };
    let same = keys.iter().all(|k| k.property == first.property);
    f.enabled = !keys.iter().all(|k| engine.project.overlay(k.layer).is_some_and(|o| o.locked));
    // How they were before a number was dragged: they pass over others, and values stop at their ends.
    let before = Id::unique("keyframes before a drag");
    let (down, pressed) = f.ctx().input(|i| (i.pointer.primary_down(), i.pointer.primary_pressed()));
    let known = f.ctx().data(|d| d.get_temp::<Moving>(before)).filter(|m| down && !pressed && m.first().is_some_and(|(k, _)| (k.layer, k.property) == (first.layer, first.property)));
    let moving = known.unwrap_or_else(|| Moving::new(&engine.project, keys));
    f.ctx().data_mut(|d| d.insert_temp(before, moving.clone()));
    let put = |by: i64, add: Value| {
        let (layers, keys) = moving.to(by, &|p, v| if same && p == first.property { v.plus(add) } else { v });
        Action::PutKeyframes { layers, select: Some(keys) }
    };
    let nothing = Value::Two(pt(0.0, 0.0));
    let Some((was, was_value)) = moving.first() else { return };
    f.add(|ui| {
        ui.separator();
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), Layout::right_to_left(Align::Center), |ui| {
            if icon_button(ui, icon::TRASH, "Delete keyframes", false, true).clicked() {
                out.push(Action::DeleteKeyframes { keys: None });
            }
            if icon_button(ui, icon::BEZIER_CURVE, &engine.hint("Graph editor", Command::Graph), false, true).clicked() {
                out.push(Action::ShowPanel { panel: Pane::Graph, on: true });
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let what = match (keys.len(), same) {
                    (1, _) => format!("{} keyframe", first.property.name()),
                    (n, true) => format!("{n} {} keyframes", first.property.name().to_lowercase()),
                    (n, false) => format!("{n} keyframes"),
                };
                ui.add(egui::Label::new(RichText::new(what).strong()).truncate());
            });
        });
    });
    let several = keys.len() > 1;
    let tip = if several { "Frame of the first one. The others move along." } else { "Frame of the film. You can also drag it in the timeline." };
    tipped_row(f, "Frame", tip, |ui, tip| {
        let earliest = keys.iter().map(|k| k.frame).min().unwrap_or(first.frame);
        let mut frame = earliest + 1;
        let field = DragValue::new(&mut frame).speed(0.1).update_while_editing(false);
        if ui.add(field).on_hover_text(tip).accessible_name("Keyframe frame").changed() && frame != earliest + 1 {
            out.push(put(frame - 1 - was.frame, nothing));
        }
        if ui.button("Playhead").on_hover_text("Moves it to the current frame").accessible_name("Move keyframe to playhead").clicked() && engine.time() != earliest {
            out.push(put(engine.time() - was.frame, nothing));
        }
    });
    if same {
        let tip = if several { "Value of the first one. The others change by as much." } else { "Value at this keyframe" };
        tipped_row(f, "Value", tip, |ui, tip| {
            let mut value = key.value;
            // Two fields of one name would be in the panel otherwise.
            ui.push_id("keyframe", |ui| {
                if value_fields(ui, engine, layer, first.property, &mut value, tip, true) {
                    // From where it began, so that what was stopped at an end comes back.
                    let by = |axis: usize| value.get(axis) - was_value.get(axis);
                    out.push(put(0, Value::Two(pt(by(0), by(1)))));
                }
            });
        });
    }
    tipped_row(f, "Easing", "How it goes into and out of the keyframe", |ui, _| {
        ui.spacing_mut().item_spacing.x = 2.0;
        interpolations(ui, engine, out);
    });
    let leads = |k: &KeyRef| engine.leads_on(k);
    if keys.iter().any(leads) {
        let common = engine.keyed_easing();
        let mut easing = common.unwrap_or(key.easing);
        let mut chosen = false;
        tipped_row(f, "To next", "Easing from here to the next keyframe", |ui, _| {
            chosen = easing_box(ui, &mut easing, true, common.is_none());
        });
        if easing != Easing::Hold {
            curve_editor(f, &mut easing, true);
        }
        if chosen || easing != common.unwrap_or(key.easing) {
            let keys = Some(keys.iter().copied().filter(leads).collect());
            out.push(Action::EaseKeyframes { keys, easing });
        }
    }
    f.add(|ui| ui.separator());
}

/// `mixed`: those it is for do not have the same. Whether one was chosen.
fn easing_box(ui: &mut Ui, easing: &mut Easing, hold: bool, mixed: bool) -> bool {
    let mut chosen = false;
    let name = if mixed { "Mixed" } else { easing.name() };
    egui::ComboBox::from_id_salt("easing").width(ui.available_width().min(420.0)).selected_text(name).show_ui(ui, |ui| {
        for preset in Easing::PRESETS.into_iter().chain(hold.then_some(Easing::Hold)) {
            if ui.selectable_label(!mixed && *easing == preset, preset.name()).clicked() {
                (*easing, chosen) = (preset, true);
            }
        }
        let custom = !mixed && matches!(easing, Easing::Custom(_));
        if ui.selectable_label(custom, "Custom Bézier").clicked() && !custom {
            (*easing, chosen) = (Easing::Custom(easing.as_custom()), true);
        }
    }).response.accessible_name("Easing");
    chosen
}

fn sound_fields(f: &mut Flow, engine: &Engine, o: &mut Overlay, out: &mut Actions) {
    let tip = "Level in playback and export. 100% is the original level.";
    tipped_row(f, "Volume", tip, |ui, tip| {
        ui.add(percent(&mut o.volume)).on_hover_text(tip).accessible_name("Volume");
    });
    let tip = "Marks each word on the timeline for lip sync. Runs locally.";
    tipped_row(f, "Transcript", tip, |ui, tip| {
        let found = engine.sound(o).and_then(|s| s.words.as_ref()).map(|w| w.words.len());
        if engine.finding_words(o) {
            ui.weak("Transcribing…");
            return;
        }
        let text = if found.is_some() { "Transcribe again" } else { "Transcribe" };
        let on = engine.settings.speech_model != "none";
        if ui
            .add_enabled(on, egui::Button::new(text))
            .on_hover_text(tip)
            .on_disabled_hover_text("Choose a transcription model in Settings first")
            .clicked()
        {
            out.push(Action::FindWords { id: o.id });
        }
        match found {
            Some(0) => drop(ui.weak("No speech found")),
            Some(n) => drop(ui.weak(count(n, "word", "words"))),
            None => {}
        }
    });
    if let Some(download) = speech_download(engine) {
        f.add(|ui| ui.weak(download));
    }
}

/// The choice of what finds the words. Used in the settings and when adding a sound too.
pub fn speech_model(ui: &mut Ui, engine: &Engine, width: f32, out: &mut Actions) {
    let chosen = &engine.settings.speech_model;
    let models = speech::models();
    let name = models.iter().find(|m| m.id == chosen).map_or("Off", |m| m.name);
    let folder = engine.models_dir();
    let combo = egui::ComboBox::from_id_salt("speech model").width(width).truncate().selected_text(name);
    let menu = combo.show_ui(ui, |ui| {
        ui.set_min_width(330.0);
        for (i, model) in models.iter().enumerate() {
            let here = if speech::find(model.id, &folder).is_some() {
                "on this computer".to_owned()
            } else {
                format!("{} download", megabytes(model.bytes))
            };
            let best = if i == 0 { ", recommended" } else { "" };
            let text = format!("{}{best}\n{}\n{here}", model.name, model.detail);
            if ui.selectable_label(model.id == chosen, text).clicked() {
                out.push(Action::SetSpeechModel { id: model.id.into() });
            }
        }
        if ui.selectable_label(chosen == "none", "Off").clicked() {
            out.push(Action::SetSpeechModel { id: "none".into() });
        }
    });
    menu.response.on_hover_text("Local speech recognition, for lip sync").accessible_name("Transcription model");
}

/// What choosing the current model means before words can be found; None when it is ready.
pub fn speech_download(engine: &Engine) -> Option<String> {
    let model = speech::models().iter().find(|m| m.id == engine.settings.speech_model)?;
    let missing = speech::find(model.id, &engine.models_dir()).is_none();
    missing.then(|| format!("The model is downloaded once: {}.", megabytes(model.bytes)))
}

pub fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 1000.0 { format!("{mb:.0} MB") } else { format!("{:.1} GB", mb / 1000.0) }
}
