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
        ui.data_mut(|d| {
            d.insert_temp(last, engine.selected);
            d.insert_temp(Id::unique("just chosen"), chosen.is_some());
        });
        onion(ui, engine, out);
        ui.separator();
        picture(ui, engine, out);
        ui.separator();
        sounds(ui, engine, out);
        ui.separator();
        super::words::show(ui, engine, out);
        ui.separator();
        guides(ui, engine, out);
        ui.separator();
        overlays(ui, engine, out);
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
    section(ui, "Pins", |_| {});
    for i in pinned {
        let note = project.frames[i].pin.as_deref().unwrap_or_default();
        ui.push_id(project.frames[i].id, |ui| {
            let size = vec2(ui.available_width(), 26.0);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, icon::CHECK, "Done, take this pin away", false, true).clicked() {
                    out.push(Action::Pin { frame: Some(i), note: None });
                }
                let seconds = i as f64 / project.fps;
                let what = if note.is_empty() { "–" } else { note };
                let text = format!("{seconds:.1} s   Picture {}   {what}", project.pictures_before(i + 1));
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
    section(ui, "Picture", |_| {});
    let (mut shape, mut at) = (project.shape, project.shape_at);
    let tip = "For how many frames each new picture is held. 2 is called filming on twos: at 24 frames a \
               second you then take 12 pictures. You can change it for single pictures later.";
    tipped_row(ui, "Hold new", tip, |ui, tip| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for frames in 1..=4 {
            let button = egui::Button::selectable(project.per_picture == frames, frames.to_string()).min_size(vec2(22.0, 24.0));
            let name = format!("Each picture for {}", count(frames, "frame", "frames"));
            if ui.add(button).on_hover_text(tip).accessible_name(name).clicked() {
                out.push(Action::SetPerPicture { frames });
            }
        }
        // Always in its place, so that nothing below it moves.
        let differ = (0..project.frames.len())
            .any(|i| project.frames[i].words.is_none() && project.held(i).1 - project.held(i).0 + 1 != project.per_picture);
        let all = "Holds every picture that is there for as long. Longer holds are lost, but you can undo it.";
        ui.add_space(2.0);
        let button = egui::Button::new("Change all").small();
        if ui.add_enabled(differ, button).on_hover_text(all).accessible_name("Hold all pictures as long").clicked() {
            out.push(Action::HoldAll { frames: project.per_picture });
        }
    });
    row(ui, "Shape", |ui| shape_box(ui, &mut shape, 158.0, true));
    if shape.is_some() {
        let tip = "Which part of the picture the film shows. You can also drag it in the picture.";
        tipped_row(ui, "Part shown", tip, |ui, tip| {
            if project.shape_moves {
                // For the picture one is at, or the last one taken.
                let here = project.frame_near(engine.slot());
                let mut part = project.part_at(here.unwrap_or(0));
                let slider = Slider::new(&mut part, 0.0..=1.0).show_value(false);
                if ui.add_enabled(here.is_some(), slider).on_hover_text(tip).accessible_name("Part of the picture").changed()
                    && let Some(frame) = here
                {
                    out.push(Action::SetPart { frame, at: Some(part) });
                }
                let chosen = here.map(|i| project.held(i).0).filter(|i| project.frames[*i].part.is_some());
                if let Some(frame) = chosen
                    && ui.small_button(icon::X).on_hover_text("No longer choose it at this picture; it glides past").accessible_name("Glide past").clicked()
                {
                    out.push(Action::SetPart { frame, at: None });
                }
                return;
            }
            ui.add(Slider::new(&mut at, 0.0..=1.0).show_value(false)).on_hover_text(tip).accessible_name("Part of the picture");
            if at != 0.5 && ui.small_button("Centre").clicked() {
                at = 0.5;
            }
        });
        let mut moves = project.shape_moves;
        let tip = "Go to a picture, drag the part to where the action is, go on to another picture and drag again. \
                   In between it glides. The pictures you chose it at are marked in the timeline.";
        if ui.checkbox(&mut moves, "Moves during the film").on_hover_text(tip).changed() {
            out.push(Action::MoveShape { on: moves });
        }
        if moves && !project.frames.iter().any(|f| f.part.is_some()) {
            ui.weak("Go to a picture and drag the bright part. Do that again at another one: in between it glides.");
        }
    }
    if (shape, at) != (project.shape, project.shape_at) {
        out.push(Action::SetShape { shape, at });
    }
    let mut grid = project.show_grid;
    if ui.checkbox(&mut grid, "Grid").on_hover_text("Lines at the thirds of the picture, to place things and see whether they are level. They are not in the film. (D)").changed() {
        out.push(Action::ShowGrid { on: grid });
    }
    brightness(ui, engine, out);
}

const RECORD: &str = "Record your voice. After a count of three the film plays, from the picture you are at or from the start, so that you can speak to it.";

fn sounds(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    section(ui, "Sound", |ui| {
        if icon_button(ui, icon::PLUS, "Add a sound", false, true).clicked() {
            out.push(Action::Ui { ui: UiState { dialog: Some(Dialog::AddSound), ..engine.ui.clone() } });
        }
        let record = icon_button(ui, icon::MICROPHONE, "Record", engine.recording().is_some(), engine.recording().is_none());
        if record.on_hover_text(RECORD).clicked() {
            out.push(Action::StartRecording);
        }
    });
    if !clip_list(ui, engine, true, out) {
        // In words, until one knows the icons.
        ui.horizontal(|ui| {
            if ui.button(format!("{}  Record my voice", icon::MICROPHONE)).accessible_name("Record my voice").on_hover_text(RECORD).clicked() {
                out.push(Action::StartRecording);
            }
            if ui.button(format!("{}  Add a file", icon::MUSIC_NOTES)).accessible_name("Add a sound file").clicked() {
                out.push(Action::Ui { ui: UiState { dialog: Some(Dialog::AddSound), ..engine.ui.clone() } });
            }
        });
    }
}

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

const ONION: &str = "Faint copies of your last pictures, to see how far to move. They are not in your film.";

fn onion(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let mut o = engine.project.onion;
    section(ui, "Onion skin", |ui| {
        if eye(ui, o.enabled, "onion skin") {
            o.enabled = !o.enabled;
        }
    });
    // Until one has seen what it is.
    if engine.project.picture_count() < 6 {
        ui.weak(ONION);
    }
    let more = Id::unique("more onion");
    let mut open = ui.data(|d| d.get_temp(more).unwrap_or(false));
    ui.add_enabled_ui(o.enabled, |ui| {
        let tip = &format!("{ONION}\n\nHow many earlier pictures to show, up to 10. 0 shows none.");
        tipped_row(ui, "Pictures", tip, |ui, tip| {
            ui.add(Slider::new(&mut o.before, 0..=10)).on_hover_text(tip).accessible_name("Pictures before");
        });
        let tip = "How strongly the last picture shows through. At 0% you see none of it, at 100% \
                   it hides the camera. Earlier ones are fainter.";
        tipped_row(ui, "Strength", tip, |ui, tip| {
            ui.add(percent(&mut o.opacity)).on_hover_text(tip).accessible_name("Onion opacity");
        });
        let arrow = if open { icon::CARET_DOWN } else { icon::CARET_RIGHT };
        let button = egui::Button::new(RichText::new(format!("{arrow}  More")).color(WEAK)).frame(false);
        if ui.add(button).accessible_name("More onion skin settings").clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(more, open));
        }
        if !open {
            return;
        }
        let tip = "How many later pictures to show through, up to 10. There are later ones when you \
                   take a picture again, or take pictures in the middle of the film.";
        tipped_row(ui, "After", tip, |ui, tip| {
            ui.add(Slider::new(&mut o.after, 0..=10)).on_hover_text(tip).accessible_name("Pictures after");
        });
        let tip = falloff_tip(&o);
        tipped_row(ui, "Older ones", &tip, |ui, tip| {
            ui.add(percent(&mut o.falloff)).on_hover_text(tip).accessible_name("Onion falloff");
        });
        let tip = "Colours the frames that show through, so you can tell earlier ones from later ones.";
        tipped_row(ui, "Colour", tip, |ui, tip| {
            ui.checkbox(&mut o.tint, "Orange before, blue after").on_hover_text(tip);
        });
        ui.checkbox(&mut o.on_pictures, "Also when you look at a picture")
            .on_hover_text("Shows its neighbours through a picture you have taken, too. Otherwise only the live view has them.");
    });
    if o != engine.project.onion {
        out.push(Action::SetOnion { onion: o });
    }
}

fn falloff_tip(o: &Onion) -> String {
    let mut tip = "How much fainter each frame is than the one before it, going away from the current \
                   frame. At 0% all are equally strong, at 100% only the nearest one shows."
        .to_owned();
    let shown = o.before.max(o.after);
    if shown > 1 {
        let strengths: Vec<_> =
            (1..=shown.min(5)).map(|d| format!("{:.0}%", o.opacity_at(d) * 100.0)).collect();
        let more = if shown > 5 { ", …" } else { "" };
        tip += &format!("\n\nNow, from the nearest: {}{more}", strengths.join(", "));
    }
    tip
}

/// Always one line high: it changes with every frame during playback.
fn brightness(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let mut on = engine.project.even_brightness;
    let size = vec2(ui.available_width(), 26.0);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        if ui
            .checkbox(&mut on, "Even out brightness")
            .on_hover_text(
                "Smooths out flicker when you play and export. Fades and cuts stay as they are, \
                 and so do your pictures. (E)",
            )
            .changed()
        {
            out.push(Action::SetEvenBrightness { on });
        }
        let text = match (engine.project.even_brightness, engine.measuring(), engine.slot()) {
            (false, ..) | (true, 0, Slot::Live | Slot::Empty(_)) => return,
            (true, 0, Slot::Frame(i)) => match ((engine.frame_gain(i) - 1.0) * 100.0).round() as i32 {
                0 => "as it was taken".to_owned(),
                percent => format!("{percent:+}%"),
            },
            (true, n, _) => format!("{n} to measure"),
        };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(text).color(WEAK)).truncate())
                .on_hover_text("How much brighter or darker this frame is shown than it was taken");
        });
    });
}

fn guides(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let project = &engine.project;
    section(ui, "Motion paths", |ui| {
        if eye(ui, project.show_guides, "motion paths") {
            out.push(Action::ShowGuides { on: !project.show_guides });
        }
        if icon_button(ui, icon::PLUS, "Draw a new path", engine.tool == Tool::Pen, true).clicked() {
            out.push(Action::SetTool { tool: Tool::Pen });
        }
    });
    let mut here = project.guides.iter().filter(|g| g.angle == project.view).peekable();
    if here.peek().is_none() {
        ui.weak("Draw a path, and marks along it show how far to move your object for each picture.");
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
                let room = r.rect.with_max_y(r.rect.bottom() + 200.0);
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
    let tip = "How many frames the movement takes: one mark for each, both ends included. More \
               marks make it slower. The time next to it is at the current speed.";
    tipped_row(ui, "Marks", tip, |ui, tip| {
        ui.add(DragValue::new(&mut g.ticks).range(2..=MAX_TICKS).speed(0.2))
            .on_hover_text(tip)
            .accessible_name("Marks");
        let seconds = g.ticks as f64 / engine.project.fps;
        ui.weak(format!("{seconds:.2} s"));
    });
    let every = engine.project.per_picture;
    if every > 1 {
        ui.weak(format!("Each picture is up for {every} frames, so go by the long marks."));
    }
    row(ui, "Spacing", |ui| {
        egui::ComboBox::from_id_salt("easing").width(158.0).selected_text(g.easing.name()).show_ui(ui, |ui| {
            for preset in Easing::PRESETS {
                ui.selectable_value(&mut g.easing, preset, preset.name());
            }
            let custom = matches!(g.easing, Easing::Custom(_));
            if ui.selectable_label(custom, "Your own curve").clicked() && !custom {
                g.easing = Easing::Custom(g.easing.as_custom());
            }
        });
    });
    curve_editor(ui, &mut g.easing);
    let tip = "The frame the first mark belongs to; each later mark is one frame on. The mark for \
               the frame you are on is highlighted.";
    tipped_row(ui, "First mark", tip, |ui, tip| {
        let mut frame = g.start + 1;
        if ui
            .add(DragValue::new(&mut frame).speed(0.2).prefix("frame "))
            .on_hover_text(tip)
            .accessible_name("First mark")
            .changed()
        {
            g.start = frame - 1;
        }
        if ui.small_button("Now").on_hover_text("Start at the current frame").clicked() {
            g.start = engine.project.time_of(engine.slot()) as i64;
        }
    });
    let tip = format!(
        "How long the marks across the path are, now {:.0}% of the height of the picture. This only \
         changes how they look, not where they are.",
        g.tick_length * 100.0
    );
    tipped_row(ui, "Mark size", &tip, |ui, tip| {
        ui.add(Slider::new(&mut g.tick_length, 0.01..=0.3).show_value(false))
            .on_hover_text(tip)
            .accessible_name("Mark size");
    });
    row(ui, "Colour", |ui| {
        ui.color_edit_button_srgb(&mut g.color);
        if ui.button("Reverse path").on_hover_text("Start from the other end").clicked() {
            g.anchors.reverse();
            for a in &mut g.anchors {
                std::mem::swap(&mut a.h_in, &mut a.h_out);
            }
        }
    });
    ui.weak("Double-click the path to add a point. Alt-click a point for a corner or a curve.");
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
    painter.text(plot.left_top() + vec2(4.0, 2.0), egui::Align2::LEFT_TOP, "distance", font, WEAK);
}

fn overlays(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let project = &engine.project;
    section(ui, "References", |ui| {
        if eye(ui, project.show_overlays, "references") {
            out.push(Action::ShowOverlays { on: !project.show_overlays });
        }
        if icon_button(ui, icon::PLUS, "Add references", false, true).clicked() {
            out.push(Action::Ui { ui: UiState { dialog: Some(Dialog::ImportOverlay), ..engine.ui.clone() } });
        }
    });
    if !clip_list(ui, engine, false, out) {
        ui.weak("Lay a video or a drawing over the picture and animate along with it. It is not in the film.");
    }
}

/// The sounds, or what is laid over the picture. False if there are none.
fn clip_list(ui: &mut Ui, engine: &Engine, sounds: bool, out: &mut Actions) -> bool {
    let project = &engine.project;
    let mut here = project.front_first().into_iter().filter(|o| project.shows(o) && !o.is_text() && o.is_sound() == sounds).peekable();
    if here.peek().is_none() {
        return false;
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
    true
}

fn overlay_fields(ui: &mut Ui, engine: &Engine, o: &mut Overlay, out: &mut Actions) {
    let fps = engine.project.fps;
    if o.is_sound() {
        sound_fields(ui, engine, o, out);
    } else {
        placement_fields(ui, engine, o);
    }
    let tip = "The frame of your film that shows the start of the clip. Below 1, the clip is already \
               under way when your film begins.";
    tipped_row(ui, "Starts at", tip, |ui, tip| {
        let mut frame = o.start + 1;
        let field = DragValue::new(&mut frame).speed(0.2).prefix("frame ");
        if ui.add(field).on_hover_text(tip).accessible_name("Starts at").changed() {
            o.start = frame - 1;
        }
        if ui.small_button("Now").on_hover_text("Start at the current frame").clicked() {
            o.start = engine.project.time_of(engine.slot()) as i64;
        }
    });
    // Few people need the rest.
    let open = Id::unique("more about references");
    let mut more = ui.data(|d| d.get_temp(open).unwrap_or(false));
    if !o.is_sound() {
        let arrow = if more { icon::CARET_DOWN } else { icon::CARET_RIGHT };
        let button = egui::Button::new(RichText::new(format!("{arrow}  More")).color(WEAK)).frame(false);
        if ui.add(button).accessible_name("More about this reference").clicked() {
            more = !more;
            ui.data_mut(|d| d.insert_temp(open, more));
        }
        if more {
            exact_placement(ui, engine, o);
        }
    }
    if o.count > 1 {
        let sound = o.is_sound();
        let timing = |ui: &mut Ui, o: &mut Overlay| {
            let real = matches!(o.timing, Timing::RealTime { .. });
            if ui
                .selectable_label(real, "Real time")
                .on_hover_text("Plays at its own speed, skipping or repeating its frames to match your frame rate")
                .clicked()
                && !real
            {
                o.timing = Timing::RealTime { speed: 1.0 };
            }
            if ui
                .selectable_label(!real, "By frame")
                .on_hover_text("Moves on by a fixed number of its frames for each of yours")
                .clicked()
                && real
            {
                o.timing = Timing::PerFrame { step: 1.0 };
            }
        };
        if !sound && more {
            row(ui, "Timing", |ui| timing(ui, o));
        }
        let tip = match o.timing {
            _ if sound => {
                "How fast the sound plays. 100% is as it was recorded. Slower also sounds lower, and faster higher."
            }
            Timing::RealTime { .. } => "How fast the clip plays. 100% is its own speed, 50% is half as fast, 200% twice.",
            Timing::PerFrame { .. } => {
                "How many frames the clip moves on for each frame of yours. 1 shows every frame, 2 every \
                 other one, and 0.5 shows each one twice."
            }
        };
        let rate = |ui: &mut Ui, o: &mut Overlay| tipped_row(ui, "Rate", tip, |ui, tip| match &mut o.timing {
            Timing::RealTime { speed } => {
                let field = DragValue::new(speed)
                    .range(0.001..=1000.0)
                    .speed(0.005)
                    .update_while_editing(false)
                    .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                    .custom_parser(|s| s.trim().trim_end_matches('%').parse::<f64>().ok().map(|v| v / 100.0));
                ui.add(field).on_hover_text(tip).accessible_name("Playback rate");
                ui.weak("of its speed");
            }
            Timing::PerFrame { step } => {
                let field = DragValue::new(step)
                    .range(0.001..=1000.0)
                    .speed(0.02)
                    .max_decimals(2)
                    .update_while_editing(false);
                ui.add(field).on_hover_text(tip).accessible_name("Playback rate");
                ui.weak("of its frames each");
            }
        });
        if sound || more {
            rate(ui, o);
        }
        let (label, tip) = if sound {
            ("Lasts", "For how many frames of your film it is heard. You can also drag its ends in the timeline.")
        } else if o.looped {
            (
                "One loop",
                "How many frames of your film the clip takes before it starts over. Change it to stretch \
                 or squeeze the clip; the rate above follows.",
            )
        } else {
            (
                "Lasts",
                "How many frames of your film the clip lasts. Change it to stretch or squeeze the clip; \
                 the rate above follows. To show less of it, drag its ends in the timeline.",
            )
        };
        tipped_row(ui, label, tip, |ui, tip| {
            let mut frames = if sound { o.duration(fps).map_or(o.pass(fps), |d| d.max(1)) } else { o.pass(fps) };
            if ui
                .add(DragValue::new(&mut frames).range(1..=100_000).speed(0.3).suffix(" frames").update_while_editing(false))
                .on_hover_text(tip)
                .accessible_name("Lasts")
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
        if sound || more {
            row(ui, "Loop", |ui| {
                ui.checkbox(&mut o.looped, "Start over at the end");
            });
        }
        let tip = "How many frames per second the clip was made at, read from the file. Change it only \
                   if that is wrong. Real time goes by it to work out the clip's own speed.";
        if !sound && more {
            tipped_row(ui, "Clip fps", tip, |ui, tip| {
            ui.add(DragValue::new(&mut o.fps).range(0.1..=240.0).speed(0.1).max_decimals(3))
                .on_hover_text(tip)
                .accessible_name("Clip fps");
            ui.weak(format!("{} frames", o.count));
            });
        }
    }
    let time = engine.project.time_of(engine.slot());
    let inside = o.end(fps).is_none_or(|end| (time as i64) < end) && time as i64 > o.start && !o.locked;
    let cut = egui::Button::new(format!("{}  Cut at frame {}", icon::SCISSORS, time + 1)).shortcut_text("C");
    if ui
        .add_enabled(inside, cut)
        .on_hover_text("Cuts it in two in front of this frame. Then move, stretch or delete either part.")
        .on_disabled_hover_text("Go to a frame inside the reference to cut it there.")
        .accessible_name("Cut reference")
        .clicked()
    {
        out.push(Action::CutOverlay { id: Some(o.id), at: Some(time) });
    }
    ui.add_space(6.0);
}

fn placement_fields(ui: &mut Ui, engine: &Engine, o: &mut Overlay) {
    let tip = "How strongly the reference shows over the picture. At 0% you see none of it, at 100% \
               it hides the picture. It is never part of an export.";
    tipped_row(ui, "Strength", tip, |ui, tip| {
        ui.add(percent(&mut o.opacity)).on_hover_text(tip).accessible_name("Reference opacity");
    });
    ui.horizontal(|ui| {
        ui.add_space(LABEL + 8.0);
        if ui.button("Reset placement").on_hover_text("In the middle, as large as fits, not turned").clicked() {
            (o.center, o.scale, o.rotation) = (pt(engine.project.aspect() / 2.0, 0.5), pt(1.0, 1.0), 0.0);
        }
    });
}

/// In numbers, what can also be dragged in the picture.
fn exact_placement(ui: &mut Ui, engine: &Engine, o: &mut Overlay) {
    let middle = engine.project.aspect() / 2.0;
    let tip = "How far the middle of the reference is from the middle of the picture, in percent of the \
               picture's height. You can also drag it in the picture.";
    tipped_row(ui, "Position", tip, |ui, tip| {
        for (value, zero, prefix, name) in [(&mut o.center.x, middle, "x ", "Position x"), (&mut o.center.y, 0.5, "y ", "Position y")] {
            let mut percent = (*value - zero) * 100.0;
            let field = DragValue::new(&mut percent).speed(0.2).max_decimals(1).prefix(prefix).suffix("%");
            if ui.add(field).on_hover_text(tip).accessible_name(name).changed() {
                *value = zero + percent / 100.0;
            }
        }
    });
    let tip = "Width (x) and height (y) of the reference. At 100% it just fits inside the picture. \
               You can also drag a corner in the picture; hold Alt to scale x and y separately.";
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
    let tip = "How far the reference is turned clockwise, in degrees. You can also drag the round \
               handle in the picture; hold Shift to turn in steps of 15°.";
    tipped_row(ui, "Rotation", tip, |ui, tip| {
        ui.add(DragValue::new(&mut o.rotation).speed(0.5).max_decimals(1).suffix("°"))
            .on_hover_text(tip)
            .accessible_name("Rotation");
    });
}

fn sound_fields(ui: &mut Ui, engine: &Engine, o: &mut Overlay, out: &mut Actions) {
    let tip = "How loud the sound is, also in the film. 100% is as it was recorded.";
    tipped_row(ui, "Volume", tip, |ui, tip| {
        ui.add(percent(&mut o.volume)).on_hover_text(tip).accessible_name("Volume");
    });
    let tip = "Speech recognition marks where each word starts in the timeline. It runs on this computer; \
               the sound is not sent anywhere.";
    tipped_row(ui, "Words", tip, |ui, tip| {
        let found = engine.sound(o).and_then(|s| s.words.as_ref()).map(|w| w.words.len());
        if engine.finding_words(o) {
            ui.weak("Looking for them…");
            return;
        }
        let text = if found.is_some() { "Find again" } else { "Find words" };
        let on = engine.settings.speech_model != "none";
        if ui
            .add_enabled(on, egui::Button::new(text))
            .on_hover_text(tip)
            .on_disabled_hover_text("Choose in the settings what finds words first.")
            .clicked()
        {
            out.push(Action::FindWords { id: o.id });
        }
        match found {
            Some(0) => drop(ui.weak("None in it")),
            Some(n) => drop(ui.weak(format!("{n} found"))),
            None => {}
        }
    });
    let known = engine.sound(o).and_then(|s| s.words.as_ref()).is_some_and(|w| !w.words.is_empty());
    if known
        && ui
            .button(format!("{}  Put the words on the pictures", icon::SUBTITLES))
            .on_hover_text("Subtitles: what is said, over the pictures, as it is said. You can change every line, also into another language.")
            .accessible_name("Put the words on the pictures")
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
    let name = models.iter().find(|m| m.id == chosen).map_or("Don’t look for words", |m| m.name);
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
        if ui.selectable_label(chosen == "none", "Don’t look for words").clicked() {
            out.push(Action::SetSpeechModel { id: "none".into() });
        }
    });
    menu.response.on_hover_text("What finds the words in your sounds.").accessible_name("Speech model");
}

/// What choosing the current model means before words can be found; None when it is ready.
pub fn speech_download(engine: &Engine) -> Option<String> {
    let model = speech::models().iter().find(|m| m.id == engine.settings.speech_model)?;
    let missing = speech::find(model.id, &engine.models_dir()).is_none();
    missing.then(|| format!("The model is downloaded first, once: {}.", megabytes(model.bytes)))
}

fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 1000.0 { format!("{mb:.0} MB") } else { format!("{:.1} GB", mb / 1000.0) }
}
