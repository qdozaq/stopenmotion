//! For small children, and for a table where strangers film: the picture, four large buttons, and
//! nothing that could be broken. Keys that mean nothing here do nothing.

use super::now::{big_color, headline};
use super::theme::{self, ACCENT};
use super::Actions;
use crate::action::{Action, UiState};
use crate::engine::Engine;
use crate::shortcuts::Command;
use eframe::egui::{self, Align, Button, Color32, Frame, Key, Layout, Margin, Panel, ProgressBar, RichText, Ui, vec2};
use egui_phosphor::regular as icon;
use std::time::{Duration, Instant};

const HEIGHT: f32 = 170.0;
/// The shortest time between two pictures: a key that is hammered on takes one, not ten.
const PAUSE: Duration = Duration::from_millis(600);
/// How long the button to leave has to be held.
const HOLD: f64 = 2.0;

#[derive(Default)]
pub struct Simple {
    pressed: Option<Instant>,
    /// Since when the button to leave is held.
    leaving: Option<f64>,
    /// When it was only tapped, to show how it is done.
    tapped: Option<f64>,
}

impl Simple {
    /// The keys: that for pictures, and P or Enter to watch.
    pub fn keys(&mut self, ctx: &egui::Context, engine: &Engine, out: &mut Actions) {
        let pressed = ctx.input_mut(|i| {
            let mut pressed = Vec::new();
            i.events.retain(|event| match event {
                egui::Event::Key { key, pressed: true, repeat, modifiers, .. } => {
                    if !repeat {
                        pressed.push((*key, engine.settings.shortcuts.command(*key, *modifiers)));
                    }
                    false
                }
                _ => true,
            });
            pressed
        });
        for (key, command) in pressed {
            match command {
                Some(Command::Capture) => self.take(engine, out),
                Some(Command::Play) => watch(engine, out),
                _ if key == Key::Enter => watch(engine, out),
                _ => {}
            }
        }
    }

    fn take(&mut self, engine: &Engine, out: &mut Actions) {
        // Whatever is pressed while the film plays, it is to be seen to its end.
        if engine.playing() || self.pressed.is_some_and(|at| at.elapsed() < PAUSE) {
            return;
        }
        self.pressed = Some(Instant::now());
        out.push(Action::Capture);
    }

    pub fn bar(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        let line = Frame::new().fill(big_color(engine)).inner_margin(Margin::symmetric(20, 10));
        Panel::bottom("simple").frame(line).exact_size(HEIGHT).resizable(false).show(ui, |ui| {
            let line = vec2(ui.available_width(), 46.0);
            ui.allocate_ui_with_layout(line, Layout::left_to_right(Align::Center), |ui| {
                if engine.project.picture_count() == 0 && engine.deed.is_none() {
                    ui.label(RichText::new("Press the red button").size(34.0).strong());
                } else {
                    headline(ui, engine, 1.7, out);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.leave(ui, engine, out);
                    ui.label(RichText::new(super::in_order(&engine.project.name)).size(26.0).strong());
                });
            });
            ui.add_space(6.0);
            let width = (ui.available_width() - 3.0 * 12.0) / 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let has = engine.project.picture_count() > 0;
                if large(ui, width * 3.0, icon::CAMERA, "Take picture", Color32::from_rgb(196, 48, 40), engine.can_capture()) {
                    self.take(engine, out);
                }
                let (symbol, name) = if engine.playing() { (icon::STOP, "Stop") } else { (icon::PLAY, "Watch") };
                if large(ui, width, symbol, name, theme::HOVER, has) {
                    watch(engine, out);
                }
                if large(ui, width, icon::ARROW_COUNTER_CLOCKWISE, "Oops", theme::HOVER, has && !engine.playing())
                    && self.pressed.is_none_or(|at| at.elapsed() > PAUSE)
                {
                    self.pressed = Some(Instant::now());
                    out.push(Action::GotoLive);
                    let project = &engine.project;
                    let last = project.live_at.checked_sub(1);
                    if let Some((from, to)) = last.map(|i| project.held(i)) {
                        out.push(Action::DeleteFrames { from, to });
                    }
                }
                if large(ui, width, icon::PLUS, "New film", theme::HOVER, has) {
                    out.push(Action::NewProject { path: None, name: Some("Film 1".into()), alike: false });
                }
            });
        });
    }

    /// Has to be held, which small hands do not do by accident.
    fn leave(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        let r = ui.add(Button::new(RichText::new(icon::LOCK_SIMPLE).size(20.0)).min_size(vec2(44.0, 34.0)));
        let r = r.on_hover_text("For grown-ups: hold this for two seconds to get everything else back");
        let now = ui.input(|i| i.time);
        if !r.is_pointer_button_down_on() {
            if self.leaving.take().is_some() || r.clicked() {
                self.tapped = Some(now);
            }
            if let Some(gone) = self.tapped.map(|at| now - at).filter(|gone| *gone < 5.0) {
                // The bar fills by itself, as it does when the lock is held.
                let part = (gone / HOLD).fract() as f32;
                ui.add(ProgressBar::new(part).desired_width(90.0).desired_height(8.0).fill(ACCENT));
                ui.label(RichText::new(format!("{}  Keep it pressed", icon::HAND_POINTING)).size(20.0));
                ui.ctx().request_repaint();
            }
        } else {
            let since = *self.leaving.get_or_insert(now);
            ui.add(ProgressBar::new(((now - since) / HOLD) as f32).desired_width(90.0).desired_height(8.0).fill(ACCENT));
            ui.ctx().request_repaint();
            if now - since > HOLD {
                self.leaving = None;
                out.push(Action::Ui { ui: UiState { simple: false, ..engine.ui.clone() } });
            }
        }
        r.accessible_name("Exit kiosk mode");
    }
}

fn watch(engine: &Engine, out: &mut Actions) {
    if engine.playing() {
        out.push(Action::Stop);
    } else if engine.project.picture_count() > 0 {
        out.push(Action::Watch);
    }
}

fn large(ui: &mut Ui, width: f32, symbol: &str, name: &str, fill: Color32, enabled: bool) -> bool {
    let text = RichText::new(format!("{symbol}  {name}")).size(24.0).strong().color(if enabled { Color32::WHITE } else { theme::WEAK });
    ui.add_enabled(enabled, Button::new(text).fill(fill).corner_radius(12.0).min_size(vec2(width, 84.0))).accessible_name(name).clicked()
}
