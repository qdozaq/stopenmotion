//! The button that takes pictures, with the microphone that takes them at a word: for hands that hold the
//! puppet.

use super::Actions;
use super::theme::{self, ACCENT, LIVE, WEAK};
use crate::action::Action;
use crate::engine::Engine;
use crate::engine::voice::Hearing;
use crate::shortcuts::Command;
use eframe::egui::{self, Align, Button, Color32, CornerRadius, Layout, Rect, RichText, Sense, TextEdit, Ui, vec2};
use egui_phosphor::regular as icon;
use std::time::Duration;

const RED: Color32 = Color32::from_rgb(196, 48, 40);
const HEIGHT: f32 = 34.0;
const MICROPHONE: f32 = 32.0;
const RADIUS: u8 = 6;
/// Of the line at its bottom that shows how loud it is.
const LEVEL: f32 = 4.0;

/// Both halves of the button, `width` wide in all. `word` is the one that is typed.
pub fn capture(ui: &mut Ui, engine: &Engine, word: &mut Option<String>, width: f32, out: &mut Actions) {
    ui.spacing_mut().item_spacing.x = 0.0;
    let ready = engine.can_capture();
    let text = if width > 100.0 { format!("{}  Capture", icon::CAMERA) } else { icon::CAMERA.to_owned() };
    let left = CornerRadius { nw: RADIUS, sw: RADIUS, ne: 0, se: 0 };
    let button = Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(RED).corner_radius(left);
    let r = ui.add_enabled(ready, button.min_size(vec2(width - MICROPHONE, HEIGHT)));
    let tip = if engine.project.angles.is_empty() { "Capture a frame" } else { "Capture a frame from every angle" };
    if r.clone().on_hover_text(engine.hint(tip, Command::Capture)).accessible_name("Capture").clicked() {
        out.push(Action::Capture);
    }

    let hearing = engine.hearing();
    let symbol = if matches!(hearing, Some(Hearing::Failed(_))) { icon::MICROPHONE_SLASH } else { icon::MICROPHONE };
    let color = if hearing.is_some() { ACCENT } else { Color32::WHITE };
    let right = CornerRadius { nw: 0, sw: 0, ne: RADIUS, se: RADIUS };
    // As faint as the other half where there is no camera, though it can still be set up.
    let fill = if ready { RED } else { ui.visuals().disable(RED) };
    let button = Button::new(RichText::new(symbol).size(17.0).color(color)).fill(fill).corner_radius(right);
    ui.spacing_mut().button_padding.x = 4.0;
    let microphone = ui.add(button.min_size(vec2(MICROPHONE, HEIGHT)));
    let whole = r.rect.union(microphone.rect);
    let painter = ui.painter().clone();
    for (half, radius) in [(&r, left), (&microphone, right)] {
        if half.hovered() && half.enabled() {
            painter.rect_filled(half.rect, radius, Color32::from_white_alpha(22));
        }
    }
    painter.vline(microphone.rect.left(), whole.shrink(1.0).y_range(), egui::Stroke::new(1.0, Color32::from_black_alpha(90)));
    if let Some(hearing) = &hearing {
        let line = whole.with_min_y(whole.bottom() - LEVEL);
        // All of the button is painted and only the line of it seen, so that it has its round corners.
        let paint = |part: Rect, color: Color32| painter.with_clip_rect(part.intersect(painter.clip_rect())).rect_filled(whole, RADIUS, color);
        paint(line, Color32::from_rgb(60, 14, 12));
        if let Hearing::Listening(level) = hearing && !engine.playing() {
            paint(line.with_max_x(line.left() + line.width() * level.clamp(0.0, 1.0)), ACCENT);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(60));
    }

    let menu = egui::Popup::menu(&microphone).id(egui::Id::unique("voice trigger")).align(egui::RectAlign::TOP_END);
    if !menu.is_open() {
        *word = None;
    }
    menu.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_width(270.0);
        // Not that of the button.
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.spacing_mut().button_padding.x = 9.0;
        ui.with_layout(Layout::top_down(Align::LEFT), |ui| voice_fields(ui, engine, word, out));
    });
    let more = hearing.as_ref().map_or("Captures when you say a word".to_owned(), |hearing| said(engine, hearing));
    let tip = format!("{}\n{more}", engine.hint("Voice trigger", Command::VoiceTrigger));
    microphone.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, hearing.is_some(), "Voice trigger"));
    microphone.on_hover_text(tip);
}

/// How it is doing.
fn said(engine: &Engine, hearing: &Hearing) -> String {
    match hearing {
        Hearing::Listening(_) if engine.playing() => "The voice trigger pauses during playback".to_owned(),
        Hearing::Listening(_) => format!("Listening. Say “{}” to capture.", engine.settings.voice_word),
        Hearing::Starting(what) => format!("{what}…"),
        Hearing::Failed(why) => why.clone(),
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
        Some(Hearing::Listening(_)) => {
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
pub fn light(ui: &mut Ui, engine: &Engine, scale: f32) {
    let Some(hearing) = engine.hearing() else { return };
    let tip = said(engine, &hearing);
    let color = match &hearing {
        Hearing::Listening(_) if !engine.playing() => ACCENT,
        Hearing::Failed(_) => LIVE,
        _ => WEAK,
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
