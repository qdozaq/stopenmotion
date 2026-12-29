//! The line under the picture: where the playhead is, in type that can be read from the set, and
//! what can be done there. Always the same height, so that the picture above never moves.

use super::theme::{self, ACCENT, LIVE, TEXT, WEAK};
use super::{Actions, delete_near};
use crate::action::Action;
use crate::engine::{Engine, count};
use eframe::egui::{self, Align, Button, Layout, RichText, Sense, TextEdit, Ui, vec2};
use egui_phosphor::regular as icon;
use std::time::{Duration, Instant};
use stopenmotion_core::Slot;

const HEIGHT: f32 = 46.0;
const BIG: f32 = 128.0;

pub fn height(engine: &Engine) -> f32 {
    if engine.ui.big { BIG } else { HEIGHT }
}

/// For how long it says that a picture was taken.
const TAKEN: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub struct Now {
    /// Whether the button that shows the picture before is held down.
    pub flip: bool,
    /// Seconds typed for the timer.
    every: Option<f64>,
}

impl Now {
    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        if engine.ui.big {
            self.flip = false;
            return big(ui, engine, out);
        }
        let wide = ui.available_width() > 860.0;
        ui.horizontal_centered(|ui| {
            headline(ui, engine, 1.0, out);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let bar = Bar { wide };
                self.flip = false;
                if engine.playing() {
                    bar.pin(ui, engine, out);
                    return;
                }
                match engine.slot() {
                    Slot::Live => self.live(ui, &bar, engine, out),
                    Slot::Frame(i) => frame(ui, &bar, engine, i, out),
                    Slot::Empty(_) => bar.back(ui, out),
                }
            });
        });
    }

    fn live(&mut self, ui: &mut Ui, bar: &Bar, engine: &Engine, out: &mut Actions) {
        let project = &engine.project;
        let last = project.live_at.checked_sub(1);
        if engine.timer_at.is_some() {
            if bar.button(ui, icon::STOP, "Stop the timer", "Esc", "Ends taking pictures by itself", true) {
                out.push(Action::SetTimer { seconds: None });
            }
            return;
        }
        self.timer(ui, engine, out);
        if engine.retaking() {
            let tip = "Puts back the picture you were going to replace";
            if bar.button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Keep the old one", "Esc", tip, true) {
                out.push(Action::KeepOld);
            }
        } else if project.live_at < project.frames.len() {
            let tip = "The next pictures go after the last one again";
            if bar.button(ui, icon::ARROW_LINE_RIGHT, "Go on at the end", "", tip, true) {
                out.push(Action::SetLivePosition { at: project.frames.len() });
            }
        }
        let tip = "Deletes the last picture you took. You can undo it.";
        if bar.button(ui, icon::TRASH, "Delete last", "⌫", tip, last.is_some()) {
            out.extend(delete_near(engine));
        }
        let tip = "Plays the last second and ends on the live view, to see whether the next move fits";
        if bar.button(ui, icon::CLOCK_COUNTER_CLOCKWISE, "Last second", "⏎", tip, last.is_some()) {
            out.push(Action::PlayEnd);
        }
        let tip = if engine.retaking() {
            "Hold it down to see the picture you are replacing. Tap it to blink between the two."
        } else {
            "Hold it down to see the last picture instead of the camera. Tap it to blink between the two, until you tap again."
        };
        let r = bar.add(ui, icon::SWAP, "Flip", "F", tip, engine.can_flip());
        self.flip = r.is_pointer_button_down_on();
    }
}

impl Now {
    /// Takes pictures by itself: for hands that are full, and for flowers that open.
    fn timer(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        let button = Button::new(RichText::new(icon::TIMER).size(17.0)).min_size(vec2(36.0, 30.0));
        let menu = egui::containers::menu::MenuButton::from_button(button)
            .config(egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside));
        let (r, _) = menu.ui(ui, |ui| {
            ui.set_width(230.0);
            ui.strong("Timer");
            ui.weak("Takes a picture by itself again and again, so that your hands stay free. You hear a click for each.");
            let every = self.every.get_or_insert(engine.settings.timer);
            ui.horizontal(|ui| {
                ui.label("Every");
                let field = egui::DragValue::new(every).range(1.0..=86_400.0).speed(0.1).max_decimals(1).suffix(" seconds");
                ui.add(field).accessible_name("Seconds between pictures");
            });
            let start = Button::new(format!("{}  Start", icon::PLAY)).min_size(vec2(90.0, 28.0));
            if ui.add_enabled(engine.can_capture(), start).accessible_name("Start the timer").clicked() {
                out.push(Action::SetTimer { seconds: Some(*every) });
                ui.close();
            }
        });
        r.on_hover_text("Timer\nTakes a picture by itself every few seconds").accessible_name("Timer");
    }
}

/// Where one is, for someone who stands at the set, and nothing else.
fn big(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    ui.horizontal_centered(|ui| {
        headline(ui, engine, 4.0, out);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let button = Button::new(RichText::new(format!("{}  Leave", icon::ARROWS_IN)).size(15.0)).shortcut_text("Z");
            if ui.add(button).on_hover_text("Back to everything else").accessible_name("Leave the big view").clicked() {
                out.push(Action::Ui { ui: crate::action::UiState { big: false, ..engine.ui.clone() } });
            }
        });
    });
}

/// How the line is coloured in the big view, so that one sees at a glance whether it is live.
pub fn big_color(engine: &Engine) -> egui::Color32 {
    match engine.slot() {
        Slot::Live if engine.flipped() => egui::Color32::from_rgb(28, 44, 74),
        Slot::Live => egui::Color32::from_rgb(92, 22, 18),
        _ => egui::Color32::from_rgb(28, 44, 74),
    }
}

/// `scale` is 1 for the ordinary line.
fn headline(ui: &mut Ui, engine: &Engine, scale: f32, out: &mut Actions) {
    let project = &engine.project;
    let (slot, n) = (engine.slot(), project.frames.len());
    let taken = engine.taken_at.is_some_and(|at| at.elapsed() < TAKEN);
    let (mut dot, mut warning) = (None, false);
    let (text, more) = match slot {
        _ if engine.flipped() => ("Picture before".to_owned(), String::new()),
        // The scene must not be touched before the camera is done.
        _ if engine.exposing() => {
            dot = Some(ACCENT);
            ("Keep still".to_owned(), "taking the picture".to_owned())
        }
        Slot::Live if engine.timer_at.is_some() && !taken => {
            let left = engine.timer_at.unwrap_or_else(Instant::now).saturating_duration_since(Instant::now()).as_secs_f64();
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            dot = Some(LIVE);
            (format!("{:.0}", left.ceil()), "seconds until the next picture".to_owned())
        }
        Slot::Live if engine.retaking() => {
            dot = Some(LIVE);
            (format!("Frame {} again", project.live_at + 1), "line it up with the old one".to_owned())
        }
        Slot::Live if taken => {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            (format!("{}  Taken", icon::CHECK), format!("{} so far", count(project.picture_count(), "picture", "pictures")))
        }
        Slot::Live => {
            let next = project.live_at + 1;
            dot = engine.live_frame().is_some().then_some(LIVE);
            let more = if project.live_at < n {
                match project.live_at {
                    0 => "the next picture goes first".to_owned(),
                    at => format!("the next picture goes between {at} and {next}"),
                }
            } else {
                format!("frame {next} is next")
            };
            if let Some(noticed) = engine.noticed() {
                warning = true;
                ("Live".to_owned(), noticed.to_owned())
            } else {
                ("Live".to_owned(), more)
            }
        }
        Slot::Frame(i) => {
            let (first, last) = project.held(i);
            let held = if last > first { format!(", held for {} frames", last - first + 1) } else { String::new() };
            let what = if project.frames[i].words.is_some() { ", a title" } else { "" };
            (format!("Frame {}", i + 1), format!("of {n}{held}{what}"))
        }
        Slot::Empty(time) => (format!("Frame {}", time + 1), "no picture yet".to_owned()),
    };
    if let Some(color) = dot {
        let side = 12.0 * scale.min(3.0);
        let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
        ui.painter().circle_filled(rect.center(), side * 0.46, color);
    }
    let size = 21.0 * scale;
    // The number of a frame can be typed, to go there.
    match slot {
        Slot::Frame(i) if !engine.flipped() && !engine.playing() && scale == 1.0 => {
            ui.label(RichText::new("Frame").size(size).color(TEXT).strong());
            let mut number = i + 1;
            ui.scope(|ui| {
                ui.style_mut().override_font_id = Some(egui::FontId::proportional(size));
                let field = egui::DragValue::new(&mut number).range(1..=n).speed(0.1).update_while_editing(false);
                let tip = "Click and type a number to go to that frame";
                if ui.add(field).on_hover_text(tip).accessible_name("Frame number").changed() {
                    out.push(Action::GotoFrame { frame: number.clamp(1, n) - 1 });
                }
            });
        }
        _ => {
            ui.label(RichText::new(text).size(size).color(TEXT).strong());
        }
    }
    if warning {
        ui.label(RichText::new(icon::WARNING).size(if scale > 1.0 { 40.0 } else { 18.0 }).color(ACCENT));
    }
    let color = if warning { ACCENT } else if scale > 1.0 { TEXT } else { WEAK };
    let more = RichText::new(more).size(if scale > 1.0 { 34.0 } else { 15.0 }).color(color);
    ui.add(egui::Label::new(more).truncate());
}

fn frame(ui: &mut Ui, bar: &Bar, engine: &Engine, i: usize, out: &mut Actions) {
    let project = &engine.project;
    bar.back(ui, out);
    bar.pin(ui, engine, out);
    let (first, last) = project.held(i);
    let frames = last - first + 1;
    let (a, b) = engine.picked.unwrap_or((first, last));
    let many = (a, b) != (first, last);

    if !many {
        // From right to left.
        let small = |icon: &str| Button::new(RichText::new(icon).size(15.0)).min_size(vec2(28.0, 30.0));
        let tip = "How many frames this picture stays up. You can also drag its right end in the timeline.";
        let mut wanted = frames;
        if ui.add(small(icon::PLUS)).on_hover_text("Hold this picture one frame longer (+)").accessible_name("Hold longer").clicked() {
            wanted += 1;
        }
        ui.add_sized([18.0, 30.0], egui::Label::new(RichText::new(frames.to_string()).size(15.0))).on_hover_text(tip);
        if ui
            .add_enabled(frames > 1, small(icon::MINUS))
            .on_hover_text("Hold this picture one frame less (−)")
            .accessible_name("Hold shorter")
            .clicked()
        {
            wanted -= 1;
        }
        if bar.wide {
            ui.label(RichText::new("Hold").color(WEAK)).on_hover_text(tip);
        }
        if wanted != frames {
            out.push(Action::Hold { frame: Some(first), frames: wanted });
        }
        ui.add_space(4.0);
    }
    let pictures = if many { "Delete these" } else { "Delete" };
    if bar.button(ui, icon::TRASH, pictures, "⌫", "Deletes this picture. You can undo it.", true) {
        out.push(Action::DeleteFrames { from: a, to: b });
    }
    if project.frames[i].words.is_some() {
        // Its words are changed in the side panel.
        return;
    }
    let tip = "The next picture you take replaces this one. You see the old one through the live view, to line things up.";
    if !many && bar.button(ui, icon::CAMERA_ROTATE, "Take again", "T", tip, true) {
        out.push(Action::RetakeFrame { frame: i });
    }
}

struct Bar {
    /// Whether there is room for words.
    wide: bool,
}

impl Bar {
    fn add(&self, ui: &mut Ui, icon: &str, name: &str, key: &str, tip: &str, enabled: bool) -> egui::Response {
        let text = if self.wide { format!("{icon}  {name}") } else { icon.to_owned() };
        let mut button = Button::new(RichText::new(text).size(if self.wide { 13.5 } else { 17.0 })).min_size(vec2(36.0, 30.0));
        if self.wide && !key.is_empty() {
            button = button.shortcut_text(key);
        }
        let hint = if key.is_empty() { tip.to_owned() } else { format!("{name} ({key})\n{tip}") };
        ui.add_enabled(enabled, button).on_hover_text(hint).accessible_name(name)
    }

    fn button(&self, ui: &mut Ui, icon: &str, name: &str, key: &str, tip: &str, enabled: bool) -> bool {
        self.add(ui, icon, name, key, tip, enabled).clicked()
    }

    fn back(&self, ui: &mut Ui, out: &mut Actions) {
        let tip = "Back to the camera, where the next picture goes";
        if self.button(ui, icon::VIDEO_CAMERA, "Live", "L", tip, true) {
            out.push(Action::GotoLive);
        }
    }

    /// Marks a picture to come back to, with a few words if need be.
    fn pin(&self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        let Slot::Frame(i) = engine.slot() else { return };
        let frame = &engine.project.frames[engine.project.held(i).0];
        let tip = "Marks this picture to come back to later, also while the film plays. N goes to the next pin.";
        let name = if frame.pin.is_some() { "Unpin" } else { "Pin" };
        if self.button(ui, icon::PUSH_PIN, name, "M", tip, true) {
            let note = if frame.pin.is_some() { None } else { Some(String::new()) };
            out.push(Action::Pin { frame: Some(i), note });
        }
        if let Some(note) = &frame.pin
            && !engine.playing()
        {
            let mut text = note.clone();
            let field = TextEdit::singleline(&mut text)
                .hint_text("What about it?")
                .char_limit(200)
                .background_color(theme::SUNKEN)
                .desired_width(if self.wide { 150.0 } else { 90.0 });
            if ui.add(field).on_hover_text(note.as_str()).accessible_name("Note").changed() {
                out.push(Action::Pin { frame: Some(i), note: Some(text) });
            }
        }
    }
}
