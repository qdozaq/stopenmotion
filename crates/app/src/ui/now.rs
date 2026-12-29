//! The line under the picture: where the playhead is, in type that can be read from the set, and
//! what can be done there. Always the same height, so that the picture above never moves.

use super::theme::{self, ACCENT, LIVE, TEXT, WEAK};
use super::{Actions, delete_near};
use crate::action::Action;
use crate::engine::{Engine, count};
use eframe::egui::{self, Align, Button, Layout, RichText, Sense, TextEdit, Ui, vec2};
use egui_phosphor::regular as icon;
use std::time::Duration;
use stopenmotion_core::Slot;

pub const HEIGHT: f32 = 46.0;
/// For how long it says that a picture was taken.
const TAKEN: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub struct Now {
    /// Whether the button that shows the picture before is held down.
    pub flip: bool,
}

impl Now {
    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        let wide = ui.available_width() > 820.0;
        ui.horizontal_centered(|ui| {
            headline(ui, engine);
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
            "Hold it down to see the picture you are replacing"
        } else {
            "Hold it down to see the last picture, let go to see the camera"
        };
        let r = bar.add(ui, icon::SWAP, "Flip", "F", tip, engine.can_flip());
        self.flip = r.is_pointer_button_down_on();
    }
}

fn headline(ui: &mut Ui, engine: &Engine) {
    let project = &engine.project;
    let (slot, n) = (engine.slot(), project.frames.len());
    let taken = engine.taken_at.is_some_and(|at| at.elapsed() < TAKEN);
    let mut dot = None;
    let (text, more) = match slot {
        _ if engine.flipped() => ("Picture before".to_owned(), String::new()),
        // The scene must not be touched before the camera is done.
        _ if engine.exposing() => {
            dot = Some(ACCENT);
            ("Keep still".to_owned(), "taking the picture".to_owned())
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
            ("Live".to_owned(), more)
        }
        Slot::Frame(i) => {
            let (first, last) = project.held(i);
            let held = if last > first { format!(", held for {} frames", last - first + 1) } else { String::new() };
            (format!("Frame {}", i + 1), format!("of {n}{held}"))
        }
        Slot::Empty(time) => (format!("Frame {}", time + 1), "no picture yet".to_owned()),
    };
    if let Some(color) = dot {
        let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 5.5, color);
    }
    ui.label(RichText::new(text).size(21.0).color(TEXT).strong());
    ui.add(egui::Label::new(RichText::new(more).size(15.0).color(WEAK)).truncate());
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
