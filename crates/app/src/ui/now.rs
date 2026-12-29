//! The line under the picture: where the playhead is, in type that can be read from the set, and
//! what can be done there. Always the same height, so that the picture above never moves.

use super::theme::{self, ACCENT, LIVE, TEXT, WEAK};
use super::{Actions, delete_near};
use crate::action::{Action, Selected};
use crate::engine::recording::Listening;
use crate::engine::{Deed, Engine, count};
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
    /// Whether the picture before and this one take turns, and whether that is to end.
    pub blinking: bool,
    pub still: bool,
    /// Seconds typed for the timer.
    every: Option<f64>,
    /// The first frame of the pinned picture whose note is typed while the film plays, and whether
    /// that is still to begin.
    pub note: Option<(u64, bool)>,
}

impl Now {
    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        if let Some(recording) = engine.recording() {
            // In the big view too: a microphone that listens has to be seen.
            ui.horizontal_centered(|ui| record(ui, engine, recording, out));
            return;
        }
        if self.blinking {
            ui.horizontal_centered(|ui| self.blinks(ui, engine));
            return;
        }
        if engine.ui.big {
            self.flip = false;
            return big(ui, engine, out);
        }
        let look = match ui.available_width() {
            w if w > 880.0 => Look::Full,
            w if w > 700.0 => Look::Words,
            _ => Look::Stacked,
        };
        ui.horizontal_centered(|ui| {
            headline(ui, engine, 1.0, out);
            self.note(ui, engine, out);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = if look == Look::Stacked { 3.0 } else { 6.0 };
                let bar = Bar { look };
                self.flip = false;
                if engine.playing() {
                    bar.pin(ui, engine, &mut self.note, out);
                    return;
                }
                match engine.slot() {
                    Slot::Live => self.live(ui, &bar, engine, out),
                    Slot::Frame(i) => frame(ui, &bar, engine, i, &mut self.note, out),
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
        self.timer(ui, bar, engine, out);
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
        if !engine.retaking() {
            let name = delete_name(engine);
            let tip = if engine.selected == Selected::None {
                "Deletes the last picture you took. You can undo it."
            } else {
                "Deletes what is selected. You can undo it. Press Esc or L first to delete the last picture instead."
            };
            if bar.button(ui, icon::TRASH, name, "⌫", tip, last.is_some() || engine.selected != Selected::None) {
                out.extend(delete_near(engine));
            }
        }
        let tip = "Plays the last second and ends on the live view, to see whether the next move fits";
        let key = if engine.settings.last_second_key() == "Enter" { "⏎" } else { "Space" };
        if bar.button(ui, icon::CLOCK_COUNTER_CLOCKWISE, "Last second", key, tip, last.is_some()) {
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

/// While one speaks to the film.
fn record(ui: &mut Ui, engine: &Engine, recording: Listening, out: &mut Actions) {
    ui.ctx().request_repaint_after(Duration::from_millis(40));
    let opening = matches!(recording, Listening::Opening);
    if let Some(at) = engine.speak_at() {
        let left = at.saturating_duration_since(Instant::now()).as_secs_f64().ceil();
        ui.label(RichText::new(format!("Speak in {left}")).size(21.0).strong());
        ui.label(RichText::new("the film begins then").size(15.0).color(WEAK));
        return;
    }
    let (seconds, level) = match recording {
        Listening::Opening => {
            ui.label(RichText::new("Opening the microphone…").size(21.0));
            (None, 0.0)
        }
        Listening::Failed(why) => {
            ui.label(RichText::new(icon::WARNING).size(18.0).color(ACCENT));
            ui.add(egui::Label::new(RichText::new(why).size(15.0).color(ACCENT)).wrap());
            (None, 0.0)
        }
        Listening::Running { seconds, level } => (Some(seconds), level),
    };
    if let Some(seconds) = seconds {
        let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 5.5, LIVE);
        ui.label(RichText::new(format!("Recording  {seconds:.1} s")).size(21.0).strong());
        ui.add(egui::ProgressBar::new(level).desired_width(150.0).desired_height(10.0).fill(ACCENT)).on_hover_text("How loud you are");
        if !engine.playing() && engine.project.frames.len() > 1 {
            ui.add(egui::Label::new(RichText::new("the film is over").size(15.0).color(WEAK)).truncate());
        }
    }
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let throw = Button::new(RichText::new(format!("{}  Throw away", icon::TRASH)).size(13.5)).min_size(vec2(36.0, 30.0));
        if ui.add(throw).accessible_name("Throw away").clicked() {
            out.push(Action::StopRecording { keep: false });
        }
        let keep = Button::new(RichText::new(format!("{}  Stop and keep", icon::STOP)).size(13.5).color(theme::ON_ACCENT)).fill(ACCENT);
        if ui.add_enabled(!opening, keep.min_size(vec2(36.0, 30.0)).shortcut_text(RichText::new("Space").color(theme::ON_ACCENT))).accessible_name("Stop and keep").clicked() {
            out.push(Action::StopRecording { keep: true });
        }
    });
}

impl Now {
    /// A mode has to be seen, and seen how to leave.
    fn blinks(&mut self, ui: &mut Ui, engine: &Engine) {
        let size = if engine.ui.big { 48.0 } else { 21.0 };
        ui.label(RichText::new("Blinking").size(size).strong());
        ui.label(RichText::new("between the picture before and this one").size(size * 0.7).color(WEAK));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let stop = Button::new(RichText::new(format!("{}  Stop", icon::STOP)).size(13.5)).min_size(vec2(36.0, 30.0));
            if ui.add(stop.shortcut_text("F")).accessible_name("Stop blinking").clicked() {
                self.still = true;
            }
        });
    }

    /// What is noted about the pinned picture, next to where one is: at the left, so that no button
    /// moves. While the film plays, about the one that was just pinned.
    fn note(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        let project = &engine.project;
        let at = match (self.note, engine.playing(), engine.slot()) {
            (Some((id, _)), true, _) => project.frames.iter().position(|f| f.id == id),
            // The film may end while one types, and that is no reason to stop.
            (Some((id, _)), ..) => project.frames.iter().position(|f| f.id == id),
            (None, false, Slot::Frame(i)) => Some(project.held(i).0),
            _ => None,
        };
        let Some((i, note)) = at.and_then(|i| Some((i, project.frames[i].pin.as_ref()?))) else {
            // Until the pin is there, which takes a moment.
            self.note = self.note.filter(|(_, new)| *new);
            return;
        };
        let mut text = note.clone();
        ui.label(RichText::new(icon::PUSH_PIN).size(16.0).color(ACCENT));
        let width = (ui.available_width() * 0.35).clamp(70.0, 230.0);
        let field = TextEdit::singleline(&mut text)
            // Whatever comes and goes beside it, it stays the one that is typed in.
            .id_salt("pin note")
            .hint_text("Type what is wrong, then Enter")
            .char_limit(200)
            .background_color(theme::SUNKEN)
            .desired_width(width);
        let r = ui.add(field).on_hover_text(note.as_str()).accessible_name("Note");
        if let Some((id, true)) = self.note {
            self.note = Some((id, false));
            r.request_focus();
        } else if r.lost_focus() {
            self.note = None;
        }
        if r.changed() {
            out.push(Action::Pin { frame: Some(i), note: Some(text) });
        }
    }

    /// Takes pictures by itself: for hands that are full, and for flowers that open.
    fn timer(&mut self, ui: &mut Ui, bar: &Bar, engine: &Engine, out: &mut Actions) {
        let text = match bar.look {
            Look::Stacked => stacked(ui, icon::TIMER, "Timer"),
            _ => RichText::new(icon::TIMER).size(17.0).into(),
        };
        let button = Button::new(text).min_size(vec2(36.0, 30.0));
        let r = ui.add(button);
        // Upwards: below is Take picture.
        let menu = egui::Popup::menu(&r).align(egui::RectAlign::TOP_END);
        menu.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(230.0);
            ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
            ui.strong("Timer");
            ui.weak("Takes a picture by itself again and again, so that your hands stay free. It counts down in the picture, which flashes and clicks each time.");
            let every = self.every.get_or_insert(engine.settings.timer);
            ui.horizontal(|ui| {
                ui.label("Every");
                let field = egui::DragValue::new(every).range(1.0..=86_400.0).speed(0.1).max_decimals(1).suffix(" seconds");
                ui.add(field).accessible_name("Seconds between pictures");
            });
            let start = ui.add_enabled_ui(engine.can_capture(), |ui| {
                let text = RichText::new("Start").color(theme::ON_ACCENT).strong();
                ui.add_sized([84.0, 28.0], Button::new(text).fill(ACCENT)).accessible_name("Start the timer")
            });
            if start.inner.clicked() {
                out.push(Action::SetTimer { seconds: Some(*every) });
                ui.close();
            }
            });
        });
        r.on_hover_text("Timer\nTakes a picture by itself every few seconds").accessible_name("Timer");
    }
}

/// Where one is, for someone who stands at the set, and nothing else.
fn big(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    ui.horizontal_centered(|ui| {
        headline(ui, engine, 4.0, out);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if engine.timer_at.is_some() {
                let stop = Button::new(RichText::new(format!("{}  Stop the timer", icon::STOP)).size(15.0)).shortcut_text("Esc");
                if ui.add(stop).accessible_name("Stop the timer").clicked() {
                    out.push(Action::SetTimer { seconds: None });
                }
            }
            let large = |text: String| Button::new(RichText::new(text).size(15.0)).min_size(vec2(0.0, 34.0));
            let (symbol, name) = if engine.playing() { (icon::STOP, "Stop") } else { (icon::PLAY, "Watch the film") };
            if ui.add_enabled(!engine.project.frames.is_empty(), large(format!("{symbol}  {name}")).shortcut_text("P")).accessible_name(name).clicked() {
                out.push(if engine.playing() { Action::Stop } else { Action::Watch });
            }
            let button = large(format!("{}  Leave", icon::ARROWS_IN)).shortcut_text("Z");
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
        // Green for done, and it says so in words too.
        _ if deed(engine).is_some_and(|d| d.good) => egui::Color32::from_rgb(20, 84, 48),
        _ if deed(engine).is_some() => egui::Color32::from_rgb(64, 64, 68),
        Slot::Live => egui::Color32::from_rgb(92, 22, 18),
        _ => egui::Color32::from_rgb(28, 44, 74),
    }
}

fn deed(engine: &Engine) -> Option<&Deed> {
    engine.deed.as_ref().filter(|d| d.at.elapsed() < TAKEN && !engine.playing())
}

/// The word that is said at the playhead and the one after it, to shape a mouth by.
fn said(engine: &Engine) -> Option<(String, String)> {
    let project = &engine.project;
    let time = project.time_of(engine.slot()) as f64;
    let sounds = project.overlays.iter().filter(|o| o.is_sound() && o.visible);
    sounds.filter_map(|clip| {
        let sound = engine.sound(clip)?;
        let said = sound.spoken(clip, project);
        let next = said.iter().find(|w| w.start >= time + 1.0 && w.start < time + 2.0 * project.fps);
        let now = said.iter().rfind(|w| w.start < time + 1.0 && w.end > time);
        (now.is_some() || next.is_some()).then(|| {
            (now.map_or("–", |w| w.text).to_owned(), next.map_or(String::new(), |w| w.text.to_owned()))
        })
    }).next()
}

/// This angle has none, but others do, and they will take a picture.
fn no_camera(ui: &mut Ui, engine: &Engine) {
    ui.label(RichText::new("No camera here").size(21.0).strong());
    let name = engine.project.angle_name(engine.project.view);
    let text = format!("pictures are taken without {name}");
    ui.add(egui::Label::new(RichText::new(text).size(15.0).color(WEAK)).truncate());
}

/// `scale` is 1 for the ordinary line.
pub fn headline(ui: &mut Ui, engine: &Engine, scale: f32, out: &mut Actions) {
    let project = &engine.project;
    let slot = engine.slot();
    let deed = deed(engine);
    let (mut dot, mut warning) = (None, false);
    let (text, more) = match slot {
        _ if engine.flipped() => ("Picture before".to_owned(), String::new()),
        // The scene must not be touched before the camera is done.
        _ if engine.exposing() => {
            dot = Some(ACCENT);
            ("Keep still".to_owned(), "taking the picture".to_owned())
        }
        _ if deed.is_some_and(|d| d.good || engine.ui.big || engine.ui.simple || !engine.notices.iter().any(|n| n.text == d.text)) => {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            let Deed { text, more, .. } = deed.expect("it was just there");
            let done = deed.is_some_and(|d| d.good);
            (if done { format!("{}  {text}", icon::CHECK) } else { text.clone() }, more.clone())
        }
        Slot::Live if engine.timer_at.is_some() => {
            let left = engine.timer_at.unwrap_or_else(Instant::now).saturating_duration_since(Instant::now()).as_secs_f64();
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            dot = Some(LIVE);
            (format!("{:.0}", left.ceil()), "seconds until the next picture".to_owned())
        }
        Slot::Live if engine.retaking() => {
            dot = Some(LIVE);
            let number = project.pictures_before(engine.retaken().unwrap_or(project.live_at) + 1);
            (format!("Picture {number} again"), "the old one shows through, to line it up".to_owned())
        }
        Slot::Live => {
            dot = engine.live_frame().is_some().then_some(LIVE);
            if engine.camera().is_none() && engine.can_capture() {
                return no_camera(ui, engine);
            }
            // Credits come after everything, so what is before them is the end.
            let more = if project.frames[project.live_at..].iter().any(|f| f.words.is_none()) {
                match project.pictures_before(project.live_at) {
                    0 => "the next picture goes first".to_owned(),
                    before => format!("the next picture goes after picture {before}"),
                }
            } else {
                match project.picture_count() {
                    0 if engine.live_frame().is_none() => String::new(),
                    0 => format!("press {} to take the first picture", engine.settings.capture_key),
                    taken => format!("{} so far", count(taken, "picture", "pictures")),
                }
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
            match &project.frames[i].words {
                Some(_) => ("Title".to_owned(), format!("frames {} to {}", first + 1, last + 1)),
                None => {
                    let number = project.pictures_before(first + 1);
                    (format!("Picture {number}"), format!("of {}{held}", project.picture_count()))
                }
            }
        }
        Slot::Empty(_) => ("No picture yet".to_owned(), String::new()),
    };
    if let Some(color) = dot {
        let side = 12.0 * scale.min(3.0);
        let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
        ui.painter().circle_filled(rect.center(), side * 0.46, color);
    }
    let size = 21.0 * scale;
    // The number of a picture can be typed, to go there.
    match slot {
        Slot::Frame(i) if deed.is_none() && !engine.flipped() && !engine.playing() && scale == 1.0 && project.frames[i].words.is_none() => {
            ui.label(RichText::new("Picture").size(size).color(TEXT).strong());
            let mut number = project.pictures_before(project.held(i).0 + 1);
            let n = project.picture_count();
            ui.scope(|ui| {
                ui.style_mut().override_font_id = Some(egui::FontId::proportional(size));
                let field = egui::DragValue::new(&mut number).range(1..=n).speed(0.1).update_while_editing(false);
                let tip = "Click and type a number to go to that picture";
                if ui.add(field).on_hover_text(tip).accessible_name("Picture number").changed() {
                    let begins = |i: &usize| project.pictures_before(*i + 1) == number.clamp(1, n) && project.frames[*i].words.is_none();
                    out.extend((0..project.frames.len()).find(begins).map(|frame| Action::GotoFrame { frame }));
                }
            });
        }
        _ => {
            ui.label(RichText::new(text).size(size).color(TEXT).strong());
        }
    }
    // A note needs the room more.
    let noted = matches!(slot, Slot::Frame(i) if scale == 1.0 && project.frames[project.held(i).0].pin.is_some());
    let on_title = matches!(slot, Slot::Frame(i) if project.frames[i].words.is_some());
    if let Some((now, next)) = said(engine).filter(|_| !warning && deed.is_none() && engine.timer_at.is_none() && !on_title && !noted) {
        ui.add_space(4.0);
        ui.label(RichText::new(icon::CHAT_CIRCLE_DOTS).size(size * 0.8).color(ACCENT)).on_hover_text("What is said now, and next");
        ui.label(RichText::new(now).size(size).color(ACCENT).strong());
        ui.label(RichText::new(next).size(size * 0.7).color(WEAK));
        return;
    }
    if warning {
        ui.label(RichText::new(icon::WARNING).size(if scale > 1.0 { 40.0 } else { 18.0 }).color(ACCENT));
    }
    let color = if warning { ACCENT } else if scale > 1.0 { TEXT } else { WEAK };
    let more = RichText::new(more).size(if scale > 1.0 { 34.0 } else { 15.0 }).color(color);
    ui.add(egui::Label::new(more).truncate());
}

fn frame(
    ui: &mut Ui, bar: &Bar, engine: &Engine, i: usize, note: &mut Option<(u64, bool)>, out: &mut Actions,
) {
    let project = &engine.project;
    bar.back(ui, out);
    bar.pin(ui, engine, note, out);
    let (first, last) = project.held(i);
    let frames = last - first + 1;
    let many = engine.picked.is_some_and(|picked| picked != (first, last));

    if !many {
        // From right to left.
        let small = |icon: &str| Button::new(RichText::new(icon).size(15.0)).min_size(vec2(28.0, 30.0));
        let tip = "How many frames this picture stays up. You can also drag its right end in the timeline.";
        let mut wanted = frames;
        if ui.add(small(icon::PLUS)).on_hover_text("Hold this picture one frame longer (+)").accessible_name("Hold longer").clicked() {
            wanted += 1;
        }
        ui.scope(|ui| {
            ui.style_mut().override_font_id = Some(egui::FontId::proportional(15.0));
            let field = egui::DragValue::new(&mut wanted).range(1..=stopenmotion_core::holds::MAX_HOLD).speed(0.1).update_while_editing(false);
            ui.add_sized([30.0, 28.0], field).on_hover_text(tip).accessible_name("Hold for");
        });
        if ui
            .add_enabled(frames > 1, small(icon::MINUS))
            .on_hover_text("Hold this picture one frame less (−)")
            .accessible_name("Hold shorter")
            .clicked()
        {
            wanted -= 1;
        }
        if bar.look != Look::Stacked || ui.available_width() > 330.0 {
            ui.label(RichText::new("Hold").color(WEAK)).on_hover_text(tip);
        }
        if wanted != frames {
            out.push(Action::Hold { frame: Some(first), frames: wanted });
        }
        ui.add_space(4.0);
    }
    if bar.button(ui, icon::TRASH, delete_name(engine), "⌫", "You can undo it.", true) {
        out.extend(delete_near(engine));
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

/// What Delete would delete now: the button says what the key does.
fn delete_name(engine: &Engine) -> &'static str {
    let project = &engine.project;
    match (engine.picked, engine.selected) {
        (None, Selected::Guide(_)) => return "Delete path",
        (None, Selected::Overlay(id)) => {
            return match project.overlay(id) {
                Some(o) if o.is_text() => "Delete words",
                Some(o) if o.is_sound() => "Delete sound",
                _ => "Delete reference",
            };
        }
        _ => {}
    }
    match engine.slot() {
        Slot::Frame(i) if engine.picked.is_some_and(|picked| picked != project.held(i)) => "Delete these",
        Slot::Frame(i) if project.frames[i].words.is_some() => "Delete title",
        Slot::Frame(_) => "Delete picture",
        _ => "Delete last",
    }
}

/// How much there is room for. The words are always there: larger type is for people who want to
/// read, not to guess.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    /// With the keys.
    Full,
    Words,
    /// Each word under its icon.
    Stacked,
}

struct Bar {
    look: Look,
}

/// An icon with its name under it.
fn stacked(ui: &Ui, icon: &str, name: &str) -> egui::WidgetText {
    let mut job = egui::text::LayoutJob { halign: Align::Center, ..Default::default() };
    let color = ui.visuals().widgets.inactive.text_color();
    let format = |size| egui::TextFormat { font_id: egui::FontId::proportional(size), color, ..Default::default() };
    job.append(&format!("{icon}\n"), 0.0, format(15.0));
    job.append(name, 0.0, format(10.5));
    job.into()
}

impl Bar {
    fn add(&self, ui: &mut Ui, icon: &str, name: &str, key: &str, tip: &str, enabled: bool) -> egui::Response {
        let text = match self.look {
            Look::Stacked => stacked(ui, icon, name),
            _ => RichText::new(format!("{icon}  {name}")).size(13.5).into(),
        };
        if self.look == Look::Stacked {
            ui.spacing_mut().button_padding = vec2(5.0, 1.0);
        }
        let mut button = Button::new(text).min_size(vec2(36.0, 30.0));
        if self.look == Look::Full && !key.is_empty() {
            button = button.shortcut_text(key);
        }
        let hint = if key.is_empty() { tip.to_owned() } else { format!("{name} ({key})\n{tip}") };
        let r = ui.add_enabled(enabled, button).accessible_name(name);
        // Upwards: below is Take picture, which nothing may cover.
        let mut above = egui::Tooltip::for_enabled(&r);
        above.popup = above.popup.align(egui::RectAlign::TOP_END);
        above.show(|ui| ui.label(hint));
        r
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
    fn pin(&self, ui: &mut Ui, engine: &Engine, note: &mut Option<(u64, bool)>, out: &mut Actions) {
        let Slot::Frame(i) = engine.slot() else { return };
        let frame = &engine.project.frames[engine.project.held(i).0];
        let tip = "Marks this picture to come back to later, also while the film plays. N goes to the next pin.";
        // The same width for both, so that nothing beside it moves.
        let name = if frame.pin.is_some() { "Unpin" } else { "  Pin  " };
        if self.button(ui, icon::PUSH_PIN, name, "M", tip, true) {
            let pinned = frame.pin.is_some();
            *note = (!pinned).then_some((frame.id, true));
            out.push(Action::Pin { frame: Some(i), note: (!pinned).then(String::new) });
        }
    }
}
