//! The line under the picture: where the playhead is, in type that can be read from the set, and
//! what can be done there. Always the same height, so that the picture above never moves.

use super::theme::{self, ACCENT, LIVE, TEXT, WEAK};
use super::{Actions, delete_near};
use crate::action::{Action, Selected};
use crate::engine::recording::Listening;
use crate::engine::voice::Hearing;
use crate::engine::{Deed, Engine};
use crate::shortcuts::Command;
use eframe::egui::{self, Align, Button, Layout, Rect, RichText, Sense, TextEdit, Ui, UiBuilder, vec2};
use egui_phosphor::regular as icon;
use std::time::{Duration, Instant};
use stopenmotion_core::Slot;

const HEIGHT: f32 = 46.0;
const BIG: f32 = 128.0;

/// Below this the buttons have a line of their own. It goes by the width alone, so that nothing moves.
const TWO: f32 = 500.0;
const ROW: f32 = 34.0;

/// `width` is that of the panel.
pub fn height(engine: &Engine, width: f32) -> f32 {
    match () {
        _ if engine.ui.big => BIG,
        _ if width < TWO => HEIGHT + ROW,
        _ => HEIGHT,
    }
}

/// The room for the buttons, which are at the right: after what is there already, or in the line below.
fn buttons(ui: &mut Ui, below: Option<Rect>) -> Ui {
    let room = below.unwrap_or(ui.available_rect_before_wrap());
    ui.new_child(UiBuilder::new().id_salt("buttons").max_rect(room).layout(Layout::right_to_left(Align::Center)))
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
    /// The word that takes a picture, while it is typed.
    word: Option<String>,
    /// The first frame of the pinned picture whose note is typed while the film plays, and whether
    /// that is still to begin.
    pub note: Option<(u64, bool)>,
}

impl Now {
    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        let mut area = ui.max_rect();
        let below = (area.height() > HEIGHT && !engine.ui.big).then(|| {
            let line = area.with_min_y(area.bottom() - ROW);
            area.max.y = line.top();
            line
        });
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| self.lines(ui, below, engine, out));
    }

    fn lines(&mut self, ui: &mut Ui, below: Option<Rect>, engine: &Engine, out: &mut Actions) {
        if let Some(recording) = engine.recording() {
            // In the big view too: a microphone that listens has to be seen.
            ui.horizontal_centered(|ui| record(ui, below, engine, recording, out));
            return;
        }
        if self.blinking {
            ui.horizontal_centered(|ui| self.blinks(ui, below, engine));
            return;
        }
        if engine.ui.big {
            self.flip = false;
            return big(ui, engine, out);
        }
        let look = match ui.available_width() {
            w if w > 880.0 => Look::Full,
            w if w > 700.0 => Look::Words,
            w if w > 330.0 => Look::Stacked,
            _ => Look::Icons,
        };
        ui.horizontal_centered(|ui| {
            headline(ui, engine, 1.0, out);
            self.note(ui, below.is_some(), engine, out);
            let ui = &mut buttons(ui, below);
            ui.spacing_mut().item_spacing.x = if look.is_small() { 3.0 } else { 6.0 };
            let bar = Bar { look };
            self.flip = false;
            if engine.playing() {
                bar.pin(ui, engine, &mut self.note, out);
                return;
            }
            match engine.slot() {
                Slot::Live => self.live(ui, &bar, engine, out),
                Slot::Frame(i) => frame(ui, &bar, engine, i, &mut self.note, out),
                Slot::Empty(_) => bar.back(ui, engine, out),
            }
        });
    }

    fn live(&mut self, ui: &mut Ui, bar: &Bar, engine: &Engine, out: &mut Actions) {
        let project = &engine.project;
        let last = project.live_at.checked_sub(1);
        if engine.timer_at.is_some() {
            if bar.button(ui, icon::STOP, "Stop intervalometer", "Esc", "Stops automatic capture", true) {
                out.push(Action::SetTimer { seconds: None });
            }
            return;
        }
        self.voice(ui, bar, engine, out);
        self.timer(ui, bar, engine, out);
        if engine.retaking() {
            let tip = "Keeps the original frame";
            if bar.button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Cancel retake", "Esc", tip, true) {
                out.push(Action::KeepOld);
            }
        } else if project.live_at < project.frames.len() {
            let tip = "Moves the capture position back to the end of the timeline";
            if bar.button(ui, icon::ARROW_LINE_RIGHT, "Resume at end", "", tip, true) {
                out.push(Action::SetLivePosition { at: project.frames.len() });
            }
        }
        if !engine.retaking() {
            let name = delete_name(engine);
            let tip = if engine.selected == Selected::None {
                "Deletes the last captured frame"
            } else {
                "Deletes the selection. Press Esc first to delete the last captured frame instead."
            };
            if bar.button(ui, icon::TRASH, name, &engine.key(Command::Delete), tip, last.is_some() || engine.selected != Selected::None) {
                out.extend(delete_near(engine));
            }
        }
        let tip = "Plays the last second into the live view, to check the next increment";
        let key = engine.key(Command::PlayLastSecond);
        if bar.button(ui, icon::CLOCK_COUNTER_CLOCKWISE, "Play last second", &key, tip, last.is_some()) {
            out.push(Action::PlayEnd);
        }
        let tip = if engine.retaking() {
            "Hold to show the original frame. Tap to auto-flip between it and the live view."
        } else {
            "Hold to show the last captured frame. Tap to auto-flip between it and the live view."
        };
        let r = bar.add(ui, icon::SWAP, "Flip", &engine.key(Command::Flip), tip, engine.can_flip());
        self.flip = r.is_pointer_button_down_on();
    }
}

/// While one speaks to the film.
fn record(ui: &mut Ui, below: Option<Rect>, engine: &Engine, recording: Listening, out: &mut Actions) {
    ui.ctx().request_repaint_after(Duration::from_millis(40));
    let opening = matches!(recording, Listening::Opening);
    if let Some(at) = engine.speak_at() {
        let left = at.saturating_duration_since(Instant::now()).as_secs_f64().ceil();
        ui.label(RichText::new(format!("Recording in {left}")).size(21.0).strong());
        ui.label(RichText::new("playback starts with it").size(15.0).color(WEAK));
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
        ui.add(egui::ProgressBar::new(level).desired_width(150.0).desired_height(10.0).fill(ACCENT)).on_hover_text("Input level");
        if !engine.playing() && engine.project.frames.len() > 1 {
            ui.add(egui::Label::new(RichText::new("past the last frame").size(15.0).color(WEAK)).truncate());
        }
    }
    let ui = &mut buttons(ui, below);
    let throw = Button::new(RichText::new(format!("{}  Discard", icon::TRASH)).size(13.5)).min_size(vec2(36.0, 30.0));
    if ui.add(throw).accessible_name("Discard").clicked() {
        out.push(Action::StopRecording { keep: false });
    }
    let keep = Button::new(RichText::new(format!("{}  Stop recording", icon::STOP)).size(13.5).color(theme::ON_ACCENT)).fill(ACCENT);
    if ui.add_enabled(!opening, keep.min_size(vec2(36.0, 30.0)).shortcut_text(RichText::new(engine.key(Command::Capture)).color(theme::ON_ACCENT))).accessible_name("Stop recording").clicked() {
        out.push(Action::StopRecording { keep: true });
    }
}

impl Now {
    /// A mode has to be seen, and seen how to leave.
    fn blinks(&mut self, ui: &mut Ui, below: Option<Rect>, engine: &Engine) {
        let size = if engine.ui.big { 48.0 } else { 21.0 };
        ui.label(RichText::new("Auto-flip").size(size).strong());
        ui.add(egui::Label::new(RichText::new("previous frame / current").size(size * 0.7).color(WEAK)).truncate());
        let stop = Button::new(RichText::new(format!("{}  Stop", icon::STOP)).size(13.5)).min_size(vec2(36.0, 30.0));
        if buttons(ui, below).add(stop.shortcut_text(engine.key(Command::Flip))).accessible_name("Stop auto-flip").clicked() {
            self.still = true;
        }
    }

    /// What is noted about the pinned picture, next to where one is: at the left, so that no button
    /// moves. While the film plays, about the one that was just pinned.
    fn note(&mut self, ui: &mut Ui, alone: bool, engine: &Engine, out: &mut Actions) {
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
        // With the buttons below it has the line for itself.
        let part = if alone { 1.0 } else { 0.35 };
        let width = (ui.available_width() * part - 14.0).clamp(60.0, 230.0);
        let field = TextEdit::singleline(&mut text)
            // Whatever comes and goes beside it, it stays the one that is typed in.
            .id_salt("pin note")
            .hint_text("Marker note, then Enter")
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

    /// Takes pictures at a word: for hands that hold the puppet.
    fn voice(&mut self, ui: &mut Ui, bar: &Bar, engine: &Engine, out: &mut Actions) {
        let on = engine.hearing().is_some();
        let text = match bar.look {
            Look::Stacked => stacked(ui, icon::MICROPHONE, "Voice"),
            _ => RichText::new(icon::MICROPHONE).size(17.0).into(),
        };
        let r = ui.add(Button::selectable(on, text).min_size(vec2(36.0, 30.0)).fill(if on { theme::CHOSEN } else { theme::RAISED }));
        // The light that says that it listens comes before it, and must not make it another one.
        let menu = egui::Popup::menu(&r).id(egui::Id::unique("voice trigger")).align(egui::RectAlign::TOP_END);
        let open = menu.is_open();
        menu.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(270.0);
            ui.with_layout(Layout::top_down(Align::LEFT), |ui| voice_fields(ui, engine, &mut self.word, out));
        });
        if !open {
            self.word = None;
        }
        r.on_hover_text(engine.hint("Voice trigger", Command::VoiceTrigger) + "\nCaptures when you say a word").accessible_name("Voice trigger");
    }

    /// Takes pictures by itself: for hands that are full, and for flowers that open.
    fn timer(&mut self, ui: &mut Ui, bar: &Bar, engine: &Engine, out: &mut Actions) {
        let text = match bar.look {
            Look::Stacked => stacked(ui, icon::TIMER, "Interval"),
            _ => RichText::new(icon::TIMER).size(17.0).into(),
        };
        let button = Button::new(text).min_size(vec2(36.0, 30.0));
        let r = ui.add(button);
        // Upwards: below is Take picture.
        let menu = egui::Popup::menu(&r).align(egui::RectAlign::TOP_END);
        menu.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(230.0);
            ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
            ui.strong("Intervalometer");
            ui.weak("Captures automatically at a fixed interval, with a countdown in the viewer.");
            let every = self.every.get_or_insert(engine.settings.timer);
            ui.horizontal(|ui| {
                ui.label("Every");
                let field = egui::DragValue::new(every).range(1.0..=86_400.0).speed(0.1).max_decimals(1).suffix(" seconds");
                ui.add(field).accessible_name("Interval in seconds");
            });
            let start = ui.add_enabled_ui(engine.can_capture(), |ui| {
                let text = RichText::new("Start").color(theme::ON_ACCENT).strong();
                ui.add_sized([84.0, 28.0], Button::new(text).fill(ACCENT)).accessible_name("Start intervalometer")
            });
            if start.inner.clicked() {
                out.push(Action::SetTimer { seconds: Some(*every) });
                ui.close();
            }
            });
        });
        r.on_hover_text("Intervalometer\nCaptures automatically at a fixed interval").accessible_name("Intervalometer");
    }
}

/// Turns it on, sets the word, and says what it hears.
fn voice_fields(ui: &mut Ui, engine: &Engine, typed: &mut Option<String>, out: &mut Actions) {
    ui.strong("Voice trigger");
    ui.weak("Captures when you say this on its own. Runs locally; nothing is recorded.");
    let hearing = engine.hearing();
    ui.horizontal(|ui| {
        ui.label("Say");
        let mut text = typed.clone().unwrap_or_else(|| engine.settings.voice_word.clone());
        let r = ui.add(TextEdit::singleline(&mut text).desired_width(120.0).char_limit(40).align(egui::Align2::LEFT_CENTER)).accessible_name("Trigger word");
        if r.changed() {
            *typed = Some(text.clone());
        }
        if r.lost_focus() && let Some(word) = typed.take().filter(|w| !w.trim().is_empty()) {
            out.push(Action::SetVoiceTrigger { on: hearing.is_some(), word: Some(word) });
        }
        let word = typed.take_if(|w| !w.trim().is_empty() && !r.has_focus());
        let text = RichText::new(if hearing.is_some() { "Stop" } else { "Start" });
        let button = if hearing.is_some() { Button::new(text).fill(theme::RAISED) } else { Button::new(text.color(theme::ON_ACCENT).strong()).fill(ACCENT) };
        let name = if hearing.is_some() { "Stop voice trigger" } else { "Start voice trigger" };
        if ui.add(button.min_size(vec2(64.0, 26.0))).accessible_name(name).clicked() {
            out.push(Action::SetVoiceTrigger { on: hearing.is_none(), word });
        }
    });
    match hearing {
        None => {
            if let Some(bytes) = engine.voice_download() {
                ui.weak(format!("Downloads a speech model once: {}.", super::inspector::megabytes(bytes)));
            }
        }
        Some(Hearing::Starting(what)) => _ = ui.weak(format!("{what}…")),
        Some(Hearing::Failed(why)) => _ = ui.colored_label(ACCENT, why),
        Some(Hearing::Listening(level)) => {
            ui.ctx().request_repaint_after(Duration::from_millis(60));
            ui.add(egui::ProgressBar::new(level).desired_width(ui.available_width()).desired_height(8.0).fill(ACCENT)).on_hover_text("Input level");
            match engine.last_heard() {
                None => _ = ui.weak("Listening…"),
                Some((text, true)) => _ = ui.label(RichText::new(format!("{}  “{text}”", icon::CHECK)).color(ACCENT)),
                Some((text, false)) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("Heard “{text}”"));
                        // How a word is understood is what counts, not how it is spelled.
                        if text.chars().count() <= 40 && ui.add(Button::new("Use this").fill(theme::RAISED)).on_hover_text("Makes this the word that captures").clicked() {
                            out.push(Action::SetVoiceTrigger { on: true, word: Some(text.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()) });
                        }
                    });
                }
            }
        }
    }
}

/// A microphone that listens has to be seen, wherever one is, and what for.
fn listening(ui: &mut Ui, engine: &Engine, scale: f32) {
    let Some(hearing) = engine.hearing() else { return };
    let (color, tip) = match &hearing {
        Hearing::Listening(_) if engine.playing() => (WEAK, "The voice trigger pauses during playback".to_owned()),
        Hearing::Listening(_) => (ACCENT, format!("Listening. Say “{}” to capture.", engine.settings.voice_word)),
        Hearing::Starting(what) => (WEAK, format!("{what}…")),
        Hearing::Failed(why) => (LIVE, why.clone()),
    };
    let level = if let Hearing::Listening(level) = hearing { level } else { 0.0 };
    let side = 24.0 * scale.min(2.0);
    let (rect, r) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    ui.painter().circle_filled(rect.center(), side * 0.5 * (0.5 + level * 0.5), color.gamma_multiply(0.25));
    let symbol = if matches!(hearing, Hearing::Failed(_)) { icon::MICROPHONE_SLASH } else { icon::MICROPHONE };
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, symbol, egui::FontId::proportional(side * 0.62), color);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &tip));
    r.on_hover_text(&tip);
    ui.ctx().request_repaint_after(Duration::from_millis(100));
}

/// Where one is, for someone who stands at the set, and nothing else.
fn big(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    ui.horizontal_centered(|ui| {
        headline(ui, engine, 4.0, out);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if engine.timer_at.is_some() {
                let stop = Button::new(RichText::new(format!("{}  Stop intervalometer", icon::STOP)).size(15.0)).shortcut_text("Esc");
                if ui.add(stop).accessible_name("Stop intervalometer").clicked() {
                    out.push(Action::SetTimer { seconds: None });
                }
            }
            let large = |text: String| Button::new(RichText::new(text).size(15.0)).min_size(vec2(0.0, 34.0));
            let (symbol, name) = if engine.playing() { (icon::STOP, "Stop") } else { (icon::PLAY, "Play") };
            if ui.add_enabled(!engine.project.frames.is_empty(), large(format!("{symbol}  {name}")).shortcut_text(engine.key(Command::Play))).accessible_name(name).clicked() {
                out.push(if engine.playing() { Action::Stop } else { Action::Watch });
            }
            let button = large(format!("{}  Exit", icon::ARROWS_IN)).shortcut_text(engine.key(Command::Monitor));
            if ui.add(button).on_hover_text("Back to the full interface").accessible_name("Exit monitor view").clicked() {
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
    ui.label(RichText::new("No camera").size(21.0).strong());
    let name = engine.project.angle_name(engine.project.view);
    let text = format!("capturing without {name}");
    ui.add(egui::Label::new(RichText::new(text).size(15.0).color(WEAK)).truncate());
}

/// `scale` is 1 for the ordinary line.
pub fn headline(ui: &mut Ui, engine: &Engine, scale: f32, out: &mut Actions) {
    let project = &engine.project;
    let slot = engine.slot();
    let deed = deed(engine);
    let (mut dot, mut warning) = (None, false);
    let (text, more) = match slot {
        _ if engine.flipped() => ("Previous frame".to_owned(), String::new()),
        // The scene must not be touched before the camera is done.
        _ if engine.exposing() => {
            dot = Some(ACCENT);
            ("Exposing".to_owned(), "don’t touch the set".to_owned())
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
            (format!("{:.0}", left.ceil()), "seconds to next capture".to_owned())
        }
        Slot::Live if engine.retaking() => {
            dot = Some(LIVE);
            let frame = project.held(engine.retaken().unwrap_or(project.live_at)).0 + 1;
            (format!("Retake frame {frame}"), "onion skin: original".to_owned())
        }
        Slot::Live => {
            dot = engine.live_frame().is_some().then_some(LIVE);
            if engine.camera().is_none() && engine.can_capture() {
                return no_camera(ui, engine);
            }
            let more = if project.live_at < project.frames.len() {
                format!("inserting at frame {}", project.live_at + 1)
            } else {
                match project.picture_count() {
                    0 if engine.live_frame().is_none() => String::new(),
                    0 => match engine.key(Command::Capture) {
                        key if key.is_empty() => String::new(),
                        key => format!("{key} to capture"),
                    },
                    _ => format!("next: frame {}", project.live_at + 1),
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
            let mut more = format!("of {}", project.frames.len());
            // On ones the two numbers are the same.
            if project.frames.len() != project.picture_count() {
                more += &format!("  ·  exposure {}/{}", project.pictures_before(i + 1), project.picture_count());
            }
            (format!("Frame {}", i + 1), more)
        }
        Slot::Empty(_) => ("No frame".to_owned(), String::new()),
    };
    if let Some(color) = dot {
        let side = 12.0 * scale.min(3.0);
        let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
        ui.painter().circle_filled(rect.center(), side * 0.46, color);
    }
    let size = 21.0 * scale;
    // The number of a frame can be typed, to go there.
    match slot {
        Slot::Frame(i) if deed.is_none() && !engine.flipped() && !engine.playing() && scale == 1.0 => {
            ui.label(RichText::new("Frame").size(size).color(TEXT).strong());
            let mut number = i + 1;
            let n = project.frames.len();
            ui.scope(|ui| {
                ui.style_mut().override_font_id = Some(egui::FontId::proportional(size));
                let field = egui::DragValue::new(&mut number).range(1..=n).speed(0.1).update_while_editing(false);
                let tip = "Drag, or click and type a frame number";
                if ui.add(field).on_hover_text(tip).accessible_name("Frame number").changed() {
                    out.push(Action::GotoFrame { frame: number.clamp(1, n) - 1 });
                }
            });
        }
        _ => {
            ui.label(RichText::new(text).size(size).color(TEXT).strong());
        }
    }
    listening(ui, engine, scale);
    // A note needs the room more.
    let noted = matches!(slot, Slot::Frame(i) if scale == 1.0 && project.frames[project.held(i).0].pin.is_some());
    if let Some((now, next)) = said(engine).filter(|_| !warning && deed.is_none() && engine.timer_at.is_none() && !noted) {
        ui.add_space(4.0);
        ui.label(RichText::new(icon::CHAT_CIRCLE_DOTS).size(size * 0.8).color(ACCENT)).on_hover_text("Current and next word of the dialogue");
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
    bar.back(ui, engine, out);
    bar.pin(ui, engine, note, out);
    let (first, last) = project.held(i);
    let frames = last - first + 1;
    let many = engine.picked.is_some_and(|picked| picked != (first, last));

    if !many {
        // From right to left.
        let tiny = bar.look == Look::Icons;
        let small = |icon: &str| Button::new(RichText::new(icon).size(15.0)).min_size(vec2(if tiny { 24.0 } else { 28.0 }, 30.0));
        let tip = "Exposure length in frames. You can also drag the right edge of the frame in the timeline.";
        let mut wanted = frames;
        if ui.add(small(icon::PLUS)).on_hover_text(engine.hint("Hold one frame longer", Command::HoldLonger)).accessible_name("Increase hold").clicked() {
            wanted += 1;
        }
        ui.scope(|ui| {
            ui.style_mut().override_font_id = Some(egui::FontId::proportional(15.0));
            let field = egui::DragValue::new(&mut wanted).range(1..=stopenmotion_core::holds::MAX_HOLD).speed(0.1).update_while_editing(false);
            ui.add_sized([30.0, 28.0], field).on_hover_text(tip).accessible_name("Hold");
        });
        if ui
            .add_enabled(frames > 1, small(icon::MINUS))
            .on_hover_text(engine.hint("Hold one frame shorter", Command::HoldShorter))
            .accessible_name("Decrease hold")
            .clicked()
        {
            wanted -= 1;
        }
        if !bar.look.is_small() || ui.available_width() > 330.0 {
            ui.label(RichText::new("Hold").color(WEAK)).on_hover_text(tip);
        }
        if wanted != frames {
            out.push(Action::Hold { frame: Some(first), frames: wanted });
        }
        ui.add_space(4.0);
    }
    if bar.button(ui, icon::TRASH, delete_name(engine), &engine.key(Command::Delete), "Deletes it from the timeline. The file stays in the project.", true) {
        out.extend(delete_near(engine));
    }
    let tip = "The next capture replaces this frame. The original is onion skinned over the live view until then.";
    if !many && bar.button(ui, icon::CAMERA_ROTATE, "Retake", &engine.key(Command::Retake), tip, true) {
        out.push(Action::RetakeFrame { frame: i });
    }
}

/// What Delete would delete now: the button says what the key does.
fn delete_name(engine: &Engine) -> &'static str {
    let project = &engine.project;
    if engine.keys_come_first() {
        return if engine.keyed.len() > 1 { "Delete keyframes" } else { "Delete keyframe" };
    }
    if let (None, Selected::Overlay(_)) = (engine.picked, engine.selected) {
        return "Delete layer";
    }
    match engine.slot() {
        Slot::Frame(i) if engine.picked.is_some_and(|picked| picked != project.held(i)) => "Delete frames",
        Slot::Frame(_) => "Delete frame",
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
    /// In a very narrow panel.
    Icons,
}

impl Look {
    fn is_small(self) -> bool {
        matches!(self, Look::Stacked | Look::Icons)
    }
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
            Look::Icons => RichText::new(icon).size(16.0).into(),
            _ => RichText::new(format!("{icon}  {name}")).size(13.5).into(),
        };
        if self.look.is_small() {
            ui.spacing_mut().button_padding = vec2(5.0, 1.0);
        }
        let mut button = Button::new(text).min_size(vec2(if self.look == Look::Icons { 28.0 } else { 36.0 }, 30.0));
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

    fn back(&self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        let tip = "Go to the live view, at the capture position";
        if self.button(ui, icon::VIDEO_CAMERA, "Live", &engine.key(Command::Live), tip, true) {
            out.push(Action::GotoLive);
        }
    }

    /// Marks a picture to come back to, with a few words if need be.
    fn pin(&self, ui: &mut Ui, engine: &Engine, note: &mut Option<(u64, bool)>, out: &mut Actions) {
        let Slot::Frame(i) = engine.slot() else { return };
        let frame = &engine.project.frames[engine.project.held(i).0];
        let tip = &match engine.key(Command::NextMarker) {
            key if key.is_empty() => "Adds a marker, also during playback".to_owned(),
            key => format!("Adds a marker, also during playback. {key} goes to the next one."),
        };
        // The same width for both, so that nothing beside it moves.
        let name = if frame.pin.is_some() { "Unmark" } else { "Marker" };
        if self.button(ui, icon::PUSH_PIN, name, &engine.key(Command::AddMarker), tip, true) {
            let pinned = frame.pin.is_some();
            *note = (!pinned).then_some((frame.id, true));
            out.push(Action::Pin { frame: Some(i), note: (!pinned).then(String::new) });
        }
    }
}
