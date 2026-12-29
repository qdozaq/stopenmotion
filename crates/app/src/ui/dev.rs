//! Developer tools: the event log, the state as the control API reports it, and simulated states.

use super::theme::{ACCENT, LIVE, TEXT, WEAK};
use super::Actions;
use crate::action::{Action, Simulated};
use crate::engine::Engine;
use crate::log::Level;
use eframe::egui::{self, RichText, ScrollArea, Ui};

#[derive(Default, Clone, Copy, PartialEq)]
enum Tab {
    #[default]
    Events,
    State,
    Simulate,
}

#[derive(Default)]
pub struct DevTools {
    tab: Tab,
    filter: String,
    problems_only: bool,
}

impl DevTools {
    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        ui.horizontal(|ui| {
            for (tab, name) in [(Tab::Events, "Events"), (Tab::State, "State"), (Tab::Simulate, "Simulate")] {
                ui.selectable_value(&mut self.tab, tab, name);
            }
        });
        ui.separator();
        match self.tab {
            Tab::Events => self.events(ui, engine),
            Tab::State => state(ui, engine),
            Tab::Simulate => simulate(ui, engine, out),
        }
    }

    fn events(&mut self, ui: &mut Ui, engine: &Engine) {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter").desired_width(130.0));
            ui.checkbox(&mut self.problems_only, "Problems only");
            if ui.button("Copy").clicked() {
                let lines: Vec<String> = engine.log.iter().filter_map(|e| serde_json::to_string(e).ok()).collect();
                ui.ctx().copy_text(lines.join("\n"));
            }
        });
        let wanted = self.filter.to_lowercase();
        let shown: Vec<_> = engine
            .log
            .iter()
            .filter(|e| !self.problems_only || e.level != Level::Info)
            .filter(|e| wanted.is_empty() || format!("{} {} {}", e.kind, e.message, e.data).to_lowercase().contains(&wanted))
            .collect();
        ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show_rows(ui, 16.0, shown.len(), |ui, rows| {
            for e in &shown[rows] {
                let color = match e.level {
                    Level::Info => TEXT,
                    Level::Warn => ACCENT,
                    Level::Error => LIVE,
                };
                let data = if e.data.is_null() { String::new() } else { e.data.to_string() };
                let times = if e.count > 1 { format!(" ×{}", e.count) } else { String::new() };
                ui.horizontal(|ui| {
                    ui.set_height(16.0);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(format!("{:7.2}", e.at)).monospace().color(WEAK));
                    ui.label(RichText::new(format!("{}{times}", e.message)).color(color));
                    ui.add(egui::Label::new(RichText::new(&data).color(WEAK).small()).truncate())
                        .on_hover_text(format!("{} {data}", e.kind));
                });
            }
        });
    }
}

fn state(ui: &mut Ui, engine: &Engine) {
    let text = serde_json::to_string_pretty(&engine.state()).unwrap_or_default();
    if ui.button("Copy").clicked() {
        ui.ctx().copy_text(text.clone());
    }
    let lines: Vec<&str> = text.lines().collect();
    ScrollArea::both().auto_shrink(false).show_rows(ui, 14.0, lines.len(), |ui, rows| {
        for line in &lines[rows] {
            ui.add(egui::Label::new(RichText::new(*line).monospace()).extend());
        }
    });
}

fn simulate(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    ui.weak("Each opens a scratch project. Yours is saved first; get back to it from the project menu.");
    ui.add_space(4.0);
    let mut open = |state: Simulated| out.push(Action::Simulate { state: Box::new(state) });
    let keep = Some(crate::action::UiState { dialog: None, ..engine.ui.clone() });
    let camera = Some("sim".to_owned());
    if ui.button("Empty project").clicked() {
        open(Simulated { camera: camera.clone(), ui: keep.clone(), ..Default::default() });
    }
    if ui.button("24 frames").clicked() {
        open(Simulated { frames: 24, camera: camera.clone(), ui: keep.clone(), ..Default::default() });
    }
    if ui.button("24 frames and a reference clip").clicked() {
        open(Simulated { frames: 24, overlay_frames: 48, pos: Some(6), camera: camera.clone(), ui: keep.clone(), ..Default::default() });
    }
    if ui.button("24 frames and a voice").clicked() {
        let words = "This is what a voice looks like".split(' ').map(str::to_owned).collect();
        open(Simulated { frames: 24, words, pos: Some(6), camera: camera.clone(), ui: keep.clone(), ..Default::default() });
    }
    if ui.button("24 frames that flicker").clicked() {
        open(Simulated { frames: 24, flicker: 0.2, camera: camera.clone(), ui: keep.clone(), ..Default::default() });
    }
    if ui.button("1000 frames").clicked() {
        open(Simulated { frames: 1000, camera: camera.clone(), ui: keep.clone(), ..Default::default() });
    }
    ui.separator();
    if ui.button("Simulated DSLR").clicked() {
        out.push(Action::SelectCamera { id: Some(stopenmotion_camera::SIM_DSLR_ID.into()) });
    }
    if ui.button("Camera unplugged").clicked() {
        out.push(Action::SimulateCameraError { message: Some("The camera was unplugged".into()) });
    }
    if ui.button("Camera back to normal").clicked() {
        out.push(Action::SimulateCameraError { message: None });
    }
    ui.separator();
    ui.weak("To drive the app from a script or an agent, start it with --control PORT.");
    if let Some(path) = &engine.log.path {
        ui.weak(format!("Log file: {}", path.display()));
    }
}
