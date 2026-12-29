//! The side panel: onion skin, motion paths and references.

use super::theme::{self, ACCENT, WEAK, icon_button};
use super::{Actions, section};
use crate::action::{Action, Dialog, Selected, Tool, UiState};
use crate::engine::{Engine, count};
use eframe::egui::{
    self, Align, Color32, CursorIcon, DragValue, Id, Layout, Rect, RichText, ScrollArea, Sense, Slider, Stroke, StrokeKind, Ui, pos2,
    vec2,
};
use egui_phosphor::regular as icon;
use stopenmotion_core::guide::MAX_TICKS;
use super::dialogs::shape_box;
use stopenmotion_core::pt::pt;
use stopenmotion_speech as speech;
use stopenmotion_core::{Easing, Guide, Onion, Overlay, Slot, Timing};

const LABEL: f32 = 78.0;
/// Of what is in the panel.
const WIDTH: f32 = 262.0;

pub fn show(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        // Room for the scroll bar, whether it is there or not, or all would move when it comes.
        ui.set_width(WIDTH);
        // What was just chosen, in the picture or the timeline, is brought into sight below.
        let last = Id::unique("last chosen");
        let chosen = Some(engine.selected).filter(|s| ui.data(|d| d.get_temp::<Selected>(last)) != Some(*s));
        let home = match chosen {
            Some(Selected::Guide(_)) => Some("paths"),
            Some(Selected::Overlay(id)) => Some(if engine.project.overlay(id).is_some_and(|o| o.is_text()) { "text" } else { "references" }),
            _ => None,
        };
        if let Some(section) = home.filter(|s| engine.settings.collapsed.contains(*s)) {
            // Its settings are wanted. It is brought into sight once the section is open.
            out.push(Action::CollapseSection { section: section.into(), on: false });
        } else {
            ui.data_mut(|d| {
                d.insert_temp(last, engine.selected);
                d.insert_temp(Id::unique("just chosen"), chosen.is_some());
            });
        }
        onion(ui, engine, out);
        ui.separator();
        picture(ui, engine, out);
        ui.separator();
        overlays(ui, engine, out);
        ui.separator();
        super::words::show(ui, engine, out);
        ui.separator();
        guides(ui, engine, out);
        pins(ui, engine, out);
    });
}

/// The pictures to come back to, with what was said about them.
fn pins(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let project = &engine.project;
    let pinned: Vec<usize> = (0..project.frames.len()).filter(|i| project.frames[*i].pin.is_some()).collect();
    if pinned.is_empty() {
        return;
    }
    ui.separator();
    if !section(ui, engine, "markers", "Markers", out, |_, _| {}) {
        return;
    }
    for i in pinned {
        let note = project.frames[i].pin.as_deref().unwrap_or_default();
        ui.push_id(project.frames[i].id, |ui| {
            let size = vec2(ui.available_width(), 26.0);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, icon::CHECK, "Remove marker", false, true).clicked() {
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
        });
    }
}

/// How the pictures come out in the film.
fn picture(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let project = &engine.project;
    if !section(ui, engine, "shot", "Shot", out, |_, _| {}) {
        return;
    }
    let (mut shape, mut at) = (project.shape, project.shape_at);
    let tip = "Frames per exposure for new captures. On 2s at 24 fps you shoot 12 exposures a second. \
               Single holds can be changed later.";
    tipped_row(ui, "Shoot on", tip, |ui, tip| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().button_padding.x = 5.0;
        for frames in 1..=4 {
            let button = egui::Button::selectable(project.per_picture == frames, format!("{frames}s")).min_size(vec2(22.0, 24.0));
            let name = format!("Shoot on {frames}s");
            if ui.add(button).on_hover_text(tip).accessible_name(name).clicked() {
                out.push(Action::SetPerPicture { frames });
            }
        }
        // Always in its place, so that nothing below it moves.
        let differ = (0..project.frames.len())
            .any(|i| project.frames[i].words.is_none() && project.held(i).1 - project.held(i).0 + 1 != project.per_picture);
        let all = "Re-times every captured frame to this exposure. Existing holds are replaced.";
        ui.add_space(2.0);
        let button = egui::Button::new("Apply").small();
        if ui.add_enabled(differ, button).on_hover_text(all).accessible_name("Apply exposure to all frames").clicked() {
            out.push(Action::HoldAll { frames: project.per_picture });
        }
    });
    row(ui, "Aspect ratio", |ui| shape_box(ui, &mut shape, 158.0, true));
    if shape.is_some() {
        let tip = "Position of the crop. You can also drag it in the viewer.";
        tipped_row(ui, "Crop", tip, |ui, tip| {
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
                    && ui.small_button(icon::X).on_hover_text("Remove the crop keyframe on this frame").accessible_name("Remove crop keyframe").clicked()
                {
                    out.push(Action::SetPart { frame, at: None });
                }
                return;
            }
            ui.add(Slider::new(&mut at, 0.0..=1.0).show_value(false)).on_hover_text(tip).accessible_name("Crop position");
            if at != 0.5 && ui.small_button("Center").clicked() {
                at = 0.5;
            }
        });
        let mut moves = project.shape_moves;
        let tip = "Keyframes the crop. Dragging it sets a keyframe on the current frame; positions in between \
                   are interpolated. Keyframes are marked in the timeline.";
        if ui.checkbox(&mut moves, "Animate crop").on_hover_text(tip).changed() {
            out.push(Action::MoveShape { on: moves });
        }
        if moves && !project.frames.iter().any(|f| f.part.is_some()) {
            ui.weak("No keyframes. Drag the crop to set one.");
        }
    }
    if (shape, at) != (project.shape, project.shape_at) {
        out.push(Action::SetShape { shape, at });
    }
    let mut grid = project.show_grid;
    if ui.checkbox(&mut grid, "Thirds grid").on_hover_text("Rule of thirds overlay. Not exported. (D)").changed() {
        out.push(Action::ShowGrid { on: grid });
    }
    brightness(ui, engine, out);
}

const RECORD: &str = "Records a voice-over during playback, from the playhead or from the start, after a count of three";

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    tipped_row(ui, label, "", |ui, _| add(ui));
}

/// A labelled row. Hovering the label shows `tip`, which `add` gets to put on the control as well.
fn tipped_row(ui: &mut Ui, label: &str, tip: &str, add: impl FnOnce(&mut Ui, &str)) {
    ui.horizontal(|ui| {
        let (rect, name) = ui.allocate_exact_size(vec2(LABEL, 22.0), Sense::hover());
        if !tip.is_empty() {
            name.on_hover_text(tip);
        }
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            egui::TextStyle::Body.resolve(ui.style()),
            WEAK,
        );
        add(ui, tip);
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

fn onion(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let mut o = engine.project.onion;
    let shown = section(ui, engine, "onion", "Onion skinning", out, |ui, _| {
        if eye(ui, o.enabled, "onion skinning") {
            o.enabled = !o.enabled;
        }
    });
    if shown {
        onion_fields(ui, &mut o);
    }
    if o != engine.project.onion {
        out.push(Action::SetOnion { onion: o });
    }
}

fn onion_fields(ui: &mut Ui, o: &mut Onion) {
    let more = Id::unique("more onion");
    let mut open = ui.data(|d| d.get_temp(more).unwrap_or(false));
    ui.add_enabled_ui(o.enabled, |ui| {
        let tip = &format!("{ONION}\n\nNumber of previous exposures, 0 to 10.");
        tipped_row(ui, "Frames before", tip, |ui, tip| {
            ui.add(Slider::new(&mut o.before, 0..=10)).on_hover_text(tip).accessible_name("Onion frames before");
        });
        let tip = "Number of following exposures, 0 to 10. Used when you retake or insert.";
        tipped_row(ui, "Frames after", tip, |ui, tip| {
            ui.add(Slider::new(&mut o.after, 0..=10)).on_hover_text(tip).accessible_name("Onion frames after");
        });
        let tip = "Opacity of the nearest onion skin. Falloff sets how it drops from there.";
        tipped_row(ui, "Opacity", tip, |ui, tip| {
            ui.add(percent(&mut o.opacity)).on_hover_text(tip).accessible_name("Onion opacity");
        });
        let arrow = if open { icon::CARET_DOWN } else { icon::CARET_RIGHT };
        let button = egui::Button::new(RichText::new(format!("{arrow}  More")).color(WEAK)).frame(false);
        if ui.add(button).accessible_name("More onion skinning settings").clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(more, open));
        }
        if !open {
            return;
        }
        let tip = falloff_tip(o);
        tipped_row(ui, "Falloff", &tip, |ui, tip| {
            ui.add(percent(&mut o.falloff)).on_hover_text(tip).accessible_name("Onion falloff");
        });
        let tip = "Tints previous and following frames, to tell them apart.";
        tipped_row(ui, "Tint", tip, |ui, tip| {
            ui.checkbox(&mut o.tint, "Orange / blue").on_hover_text(tip);
        });
        ui.checkbox(&mut o.on_pictures, "Show on captured frames")
            .on_hover_text("Also onion skins captured frames when you scrub. Otherwise only the live view.");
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
fn brightness(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let mut on = engine.project.even_brightness;
    let size = vec2(ui.available_width(), 26.0);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        if ui
            .checkbox(&mut on, "Deflicker")
            .on_hover_text(
                "Evens out exposure flicker in playback and export. Keeps fades and cuts; source files are \
                 not changed. (E)",
            )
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
    });
}

fn guides(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let project = &engine.project;
    let open = section(ui, engine, "paths", "Motion paths", out, |ui, out| {
        if eye(ui, project.show_guides, "motion paths") {
            out.push(Action::ShowGuides { on: !project.show_guides });
        }
        if icon_button(ui, icon::PLUS, "Draw a new path", engine.tool == Tool::Pen, true).clicked() {
            out.push(Action::SetTool { tool: Tool::Pen });
        }
    });
    if !open {
        return;
    }
    let mut here = project.guides.iter().filter(|g| g.angle == project.view).peekable();
    if here.peek().is_none() {
        ui.weak("Press B to draw a path.");
        return;
    }
    for guide in here {
        let chosen = engine.selected == Selected::Guide(guide.id);
        let mut edited = guide.clone();
        ui.push_id(guide.id, |ui| {
            item(ui, chosen, &mut edited.name, eye, &mut edited.visible, &mut edited.locked, |clicked, delete| {
                if clicked {
                    out.push(Action::Select { item: toggled(chosen, Selected::Guide(guide.id)) });
                }
                if delete {
                    out.push(Action::DeleteGuide { id: guide.id });
                }
            });
            if chosen {
                guide_fields(ui, engine, &mut edited);
            }
        });
        if edited != *guide {
            out.push(Action::PutGuide { guide: edited });
        }
    }
}

fn toggled(chosen: bool, item: Selected) -> Selected {
    if chosen { Selected::None } else { item }
}

/// One line in a list of paths, sounds or references. The name of the chosen one can be typed there.
#[allow(clippy::too_many_arguments)]
fn item(
    ui: &mut Ui, chosen: bool, name: &mut String, toggle: fn(&mut Ui, bool, &str) -> bool, visible: &mut bool,
    locked: &mut bool, mut act: impl FnMut(bool, bool),
) {
    let shown = name.clone();
    // Kept flush right, so that the icons of all sections stand below each other.
    let size = vec2(ui.available_width(), 26.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let delete = icon_button(ui, icon::TRASH, &format!("Delete {shown}"), false, true).clicked();
        let (symbol, verb) = if *locked { (icon::LOCK_SIMPLE, "Unlock") } else { (icon::LOCK_SIMPLE_OPEN, "Lock") };
        if icon_button(ui, symbol, &format!("{verb} {shown}"), *locked, true).clicked() {
            *locked = !*locked;
        }
        if toggle(ui, *visible, &shown) {
            *visible = !*visible;
        }
        let width = ui.available_width() - 4.0;
        if chosen {
            let r = name_field(ui, name, width);
            if ui.data(|d| d.get_temp(Id::unique("just chosen")).unwrap_or(false)) {
                // With room for its settings.
                let room = r.rect.with_max_y(r.rect.bottom() + 340.0);
                ui.scroll_to_rect_animation(room, None, egui::style::ScrollAnimation::none());
            }
            act(false, delete);
        } else {
            let r = left_button(ui, &shown, width);
            act(r.clicked(), delete);
        }
    });
}

/// A name in a list, at the left as all text in the panel.
pub fn left_button(ui: &mut Ui, text: &str, width: f32) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 26.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    if r.hovered() || r.has_focus() {
        ui.painter().rect_filled(rect, 6.0, theme::RAISED);
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(super::words::in_order(text), font, theme::TEXT);
    let at = pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).galley(at, galley, theme::TEXT);
    r
}

fn name_field(ui: &mut Ui, name: &mut String, width: f32) -> egui::Response {
    // Typed into a copy, because on the way to a new name it may be empty for a moment.
    let id = ui.scope_id().with("name");
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| name.clone());
    let field = egui::TextEdit::singleline(&mut text).desired_width(width - 10.0).char_limit(60).background_color(theme::CHOSEN);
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

fn guide_fields(ui: &mut Ui, engine: &Engine, g: &mut Guide) {
    let tip = "Length of the move in frames, one tick per frame, both ends included.";
    tipped_row(ui, "Frames", tip, |ui, tip| {
        ui.add(DragValue::new(&mut g.ticks).range(2..=MAX_TICKS).speed(0.2))
            .on_hover_text(tip)
            .accessible_name("Frames on path");
        let seconds = g.ticks as f64 / engine.project.fps;
        ui.weak(format!("{seconds:.2} s"));
    });
    let every = engine.project.per_picture;
    if every > 1 {
        ui.weak(format!("Shooting on {every}s: the long ticks are your exposures."));
    }
    row(ui, "Easing", |ui| {
        egui::ComboBox::from_id_salt("easing").width(158.0).selected_text(g.easing.name()).show_ui(ui, |ui| {
            for preset in Easing::PRESETS {
                ui.selectable_value(&mut g.easing, preset, preset.name());
            }
            let custom = matches!(g.easing, Easing::Custom(_));
            if ui.selectable_label(custom, "Custom Bézier").clicked() && !custom {
                g.easing = Easing::Custom(g.easing.as_custom());
            }
        });
    });
    curve_editor(ui, &mut g.easing);
    let tip = "Frame of the first tick. The tick for the current frame is highlighted.";
    tipped_row(ui, "Start frame", tip, |ui, tip| {
        let mut frame = g.start + 1;
        if ui
            .add(DragValue::new(&mut frame).speed(0.2).prefix("frame "))
            .on_hover_text(tip)
            .accessible_name("Start frame")
            .changed()
        {
            g.start = frame - 1;
        }
        if ui.small_button("Now").on_hover_text("Start at the current frame").clicked() {
            g.start = engine.project.time_of(engine.slot()) as i64;
        }
    });
    let tip = format!(
        "Length of the ticks, {:.0}% of the frame height. Display only.",
        g.tick_length * 100.0
    );
    tipped_row(ui, "Tick size", &tip, |ui, tip| {
        ui.add(Slider::new(&mut g.tick_length, 0.01..=0.3).show_value(false))
            .on_hover_text(tip)
            .accessible_name("Tick size");
    });
    row(ui, "Color", |ui| {
        ui.color_edit_button_srgb(&mut g.color);
        if ui.button("Reverse path").on_hover_text("Swaps the start and the end").clicked() {
            g.anchors.reverse();
            for a in &mut g.anchors {
                std::mem::swap(&mut a.h_in, &mut a.h_out);
            }
        }
    });
    ui.weak("Double-click: add point. Alt-click: corner / smooth.");
    ui.add_space(6.0);
}

/// Distance against time, with two handles to shape it.
fn curve_editor(ui: &mut Ui, easing: &mut Easing) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 128.0), Sense::hover());
    let plot = rect.shrink2(vec2(26.0, 14.0));
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, theme::SUNKEN);
    painter.rect_stroke(plot, 0.0, Stroke::new(1.0, theme::LINE), StrokeKind::Middle);
    let at = |x: f32, y: f32| pos2(plot.left() + x * plot.width(), plot.bottom() - y * plot.height());
    let curve: Vec<_> = (0..=48).map(|i| i as f32 / 48.0).map(|t| at(t, easing.at(t))).collect();
    let mut points = easing.as_custom();
    let custom = matches!(easing, Easing::Custom(_));
    let color = if custom { Color32::WHITE } else { WEAK };
    for (i, end) in [at(0.0, 0.0), at(1.0, 1.0)].into_iter().enumerate() {
        let handle = at(points[2 * i], points[2 * i + 1]);
        painter.line_segment([end, handle], Stroke::new(1.0, WEAK));
        let r = ui
            .interact(Rect::from_center_size(handle, vec2(20.0, 20.0)), ui.scope_id().with(("curve", i)), Sense::drag())
            .on_hover_cursor(CursorIcon::Grab);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, format!("Curve handle {}", i + 1)));
        painter.circle(handle, 5.0, if r.hovered() || r.dragged() { ACCENT } else { color }, Stroke::new(1.0, Color32::BLACK));
        if r.dragged()
            && let Some(p) = r.interact_pointer_pos()
        {
            points[2 * i] = ((p.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
            points[2 * i + 1] = ((plot.bottom() - p.y) / plot.height()).clamp(0.0, 1.0);
            *easing = Easing::Custom(points);
        }
    }
    painter.line(curve, Stroke::new(2.0, ACCENT));
    let font = egui::FontId::proportional(10.0);
    painter.text(plot.center_bottom() + vec2(0.0, 2.0), egui::Align2::CENTER_TOP, "time", font.clone(), WEAK);
    painter.text(plot.left_top() + vec2(4.0, 2.0), egui::Align2::LEFT_TOP, "progress", font, WEAK);
}

fn overlays(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let project = &engine.project;
    let open = section(ui, engine, "references", "References", out, |ui, out| {
        if eye(ui, project.show_overlays, "references") {
            out.push(Action::ShowOverlays { on: !project.show_overlays });
        }
        if icon_button(ui, icon::PLUS, "Add references", false, true).clicked() {
            out.push(Action::Ui { ui: UiState { dialog: Some(Dialog::ImportOverlay), ..engine.ui.clone() } });
        }
        let record = icon_button(ui, icon::MICROPHONE, "Record voice-over", engine.recording().is_some(), engine.recording().is_none());
        if record.on_hover_text(RECORD).clicked() {
            out.push(Action::StartRecording);
        }
    });
    if !open {
        return;
    }
    let mut here = project.front_first().into_iter().filter(|o| project.shows(o) && !o.is_text()).peekable();
    if here.peek().is_none() {
        ui.weak("Video, images or audio to animate against.");
    }
    for overlay in here {
        let chosen = engine.selected == Selected::Overlay(overlay.id);
        let mut edited = overlay.clone();
        ui.push_id(overlay.id, |ui| {
            let toggle = if overlay.is_sound() { speaker } else { eye };
            item(ui, chosen, &mut edited.name, toggle, &mut edited.visible, &mut edited.locked, |clicked, delete| {
                if clicked {
                    out.push(Action::Select { item: toggled(chosen, Selected::Overlay(overlay.id)) });
                }
                if delete {
                    out.push(Action::DeleteOverlay { id: overlay.id });
                }
            });
            if chosen {
                overlay_fields(ui, engine, &mut edited, out);
            }
        });
        if edited != *overlay {
            out.push(Action::PutOverlay { overlay: edited });
        }
    }
}

fn overlay_fields(ui: &mut Ui, engine: &Engine, o: &mut Overlay, out: &mut Actions) {
    let fps = engine.project.fps;
    if o.is_sound() {
        sound_fields(ui, engine, o, out);
    } else {
        placement_fields(ui, engine, o);
    }
    let tip = "Timeline frame where the clip starts. Below 1, it starts before the film does.";
    tipped_row(ui, "Start frame", tip, |ui, tip| {
        let mut frame = o.start + 1;
        let field = DragValue::new(&mut frame).speed(0.2).prefix("frame ");
        if ui.add(field).on_hover_text(tip).accessible_name("Start frame").changed() {
            o.start = frame - 1;
        }
        if ui.small_button("Now").on_hover_text("Start at the current frame").clicked() {
            o.start = engine.project.time_of(engine.slot()) as i64;
        }
    });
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
        let rate = |ui: &mut Ui, o: &mut Overlay| tipped_row(ui, "Speed", tip, |ui, tip| match &mut o.timing {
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
        rate(ui, o);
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
        tipped_row(ui, label, tip, |ui, tip| {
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
        row(ui, "Loop", |ui| {
            ui.checkbox(&mut o.looped, "Repeat at the end");
        });
    }
    let time = engine.project.time_of(engine.slot());
    let inside = o.end(fps).is_none_or(|end| (time as i64) < end) && time as i64 > o.start && !o.locked;
    let cut = egui::Button::new(format!("{}  Split at frame {}", icon::SCISSORS, time + 1)).shortcut_text("C");
    if ui
        .add_enabled(inside, cut)
        .on_hover_text("Splits the clip before the current frame")
        .on_disabled_hover_text("Move the playhead inside the clip to split it")
        .accessible_name("Split clip")
        .clicked()
    {
        out.push(Action::CutOverlay { id: Some(o.id), at: Some(time) });
    }
    if !sound {
        more_fields(ui, engine, o);
    }
    ui.add_space(6.0);
}

/// What is seldom needed of a video or picture.
fn more_fields(ui: &mut Ui, engine: &Engine, o: &mut Overlay) {
    let open = Id::unique("more about references");
    let mut more = ui.data(|d| d.get_temp(open).unwrap_or(false));
    let arrow = if more { icon::CARET_DOWN } else { icon::CARET_RIGHT };
    let button = egui::Button::new(RichText::new(format!("{arrow}  More")).color(WEAK)).frame(false);
    if ui.add(button).accessible_name("More about this reference").clicked() {
        more = !more;
        ui.data_mut(|d| d.insert_temp(open, more));
    }
    if !more {
        return;
    }
    exact_placement(ui, engine, o);
    if o.count < 2 {
        return;
    }
    row(ui, "Timing", |ui| {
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
    tipped_row(ui, "Clip fps", tip, |ui, tip| {
        ui.add(DragValue::new(&mut o.fps).range(0.1..=240.0).speed(0.1).max_decimals(3))
            .on_hover_text(tip)
            .accessible_name("Clip fps");
        ui.weak(format!("{} frames", o.count));
    });
}

fn placement_fields(ui: &mut Ui, engine: &Engine, o: &mut Overlay) {
    let tip = "Opacity of the reference. Not exported.";
    tipped_row(ui, "Opacity", tip, |ui, tip| {
        ui.add(percent(&mut o.opacity)).on_hover_text(tip).accessible_name("Reference opacity");
    });
    ui.horizontal(|ui| {
        ui.add_space(LABEL + 8.0);
        if ui.button("Reset transform").on_hover_text("Centered, scaled to fit, no rotation").clicked() {
            (o.center, o.scale, o.rotation) = (pt(engine.project.aspect() / 2.0, 0.5), pt(1.0, 1.0), 0.0);
        }
    });
}

/// In numbers, what can also be dragged in the picture.
fn exact_placement(ui: &mut Ui, engine: &Engine, o: &mut Overlay) {
    let middle = engine.project.aspect() / 2.0;
    let tip = "Offset from the center, in percent of the frame height. You can also drag it in the viewer.";
    tipped_row(ui, "Position", tip, |ui, tip| {
        for (value, zero, prefix, name) in [(&mut o.center.x, middle, "x ", "Position x"), (&mut o.center.y, 0.5, "y ", "Position y")] {
            let mut percent = (*value - zero) * 100.0;
            let field = DragValue::new(&mut percent).speed(0.2).max_decimals(1).prefix(prefix).suffix("%");
            if ui.add(field).on_hover_text(tip).accessible_name(name).changed() {
                *value = zero + percent / 100.0;
            }
        }
    });
    let tip = "100% fits the frame. You can also drag a corner in the viewer; Alt scales x and y separately.";
    tipped_row(ui, "Scale", tip, |ui, tip| {
        for (value, prefix, name) in [(&mut o.scale.x, "x ", "Scale x"), (&mut o.scale.y, "y ", "Scale y")] {
            let field = DragValue::new(value)
                .range(0.02..=50.0)
                .speed(0.005)
                .prefix(prefix)
                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                .custom_parser(|s| s.trim().trim_end_matches('%').parse::<f64>().ok().map(|v| v / 100.0));
            ui.add(field)
                .on_hover_text(tip)
                .accessible_name(name);
        }
    });
    let tip = "Clockwise, in degrees. You can also drag the round handle in the viewer; Shift snaps to 15°.";
    tipped_row(ui, "Rotation", tip, |ui, tip| {
        ui.add(DragValue::new(&mut o.rotation).speed(0.5).max_decimals(1).suffix("°"))
            .on_hover_text(tip)
            .accessible_name("Rotation");
    });
}

fn sound_fields(ui: &mut Ui, engine: &Engine, o: &mut Overlay, out: &mut Actions) {
    let tip = "Level in playback and export. 100% is the original level.";
    tipped_row(ui, "Volume", tip, |ui, tip| {
        ui.add(percent(&mut o.volume)).on_hover_text(tip).accessible_name("Volume");
    });
    let tip = "Marks each word on the timeline for lip sync. Runs locally.";
    tipped_row(ui, "Transcript", tip, |ui, tip| {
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
    let known = engine.sound(o).and_then(|s| s.words.as_ref()).is_some_and(|w| !w.words.is_empty());
    if known
        && ui
            .button(format!("{}  Create subtitles", icon::SUBTITLES))
            .on_hover_text("Creates editable subtitle clips from the transcript")
            .accessible_name("Create subtitles")
            .clicked()
    {
        out.push(Action::AddSubtitles { id: o.id });
    }
    if let Some(download) = speech_download(engine) {
        ui.weak(download);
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
    menu.response.on_hover_text("Local speech recognition, for lip sync and subtitles").accessible_name("Transcription model");
}

/// What choosing the current model means before words can be found; None when it is ready.
pub fn speech_download(engine: &Engine) -> Option<String> {
    let model = speech::models().iter().find(|m| m.id == engine.settings.speech_model)?;
    let missing = speech::find(model.id, &engine.models_dir()).is_none();
    missing.then(|| format!("The model is downloaded once: {}.", megabytes(model.bytes)))
}

fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 1000.0 { format!("{mb:.0} MB") } else { format!("{:.1} GB", mb / 1000.0) }
}
