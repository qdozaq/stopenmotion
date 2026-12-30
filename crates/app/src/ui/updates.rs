//! That there is a new version of the app: a button at the top once there is one, and a part of the settings.

use super::Actions;
use super::theme::{self, ACCENT, WEAK};
use crate::action::Action;
use crate::engine::Engine;
use crate::engine::updating::Update;
use eframe::egui::containers::menu::MenuButton;
use eframe::egui::{Button, RichText, Ui, vec2};
use egui_phosphor::regular as icon;

/// Only there when there is something to do, and where it moves nothing else.
pub fn button(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let (text, name) = match engine.update() {
        Some(Update::Available(_)) => ("Update", "Update available"),
        Some(Update::Installing(_)) => ("Updating…", "Update is being installed"),
        Some(Update::Installed(_)) => ("Restart to update", "Restart to update"),
        _ => return,
    };
    let button = Button::new(RichText::new(format!("{}  {text}", icon::ARROW_CIRCLE_UP)).color(ACCENT));
    let shown = MenuButton::from_button(button).ui(ui, |ui| {
        ui.set_width(250.0);
        state(ui, engine, out);
    });
    shown.0.accessible_name(name);
}

/// What there is, and what one can do.
fn state(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let main = |text: &str| Button::new(RichText::new(text).color(theme::ON_ACCENT).strong()).fill(ACCENT).min_size(vec2(84.0, 26.0));
    match engine.update() {
        None | Some(Update::Unknown | Update::Failed(_) | Update::Newest | Update::Looking) => {}
        Some(Update::Available(newer)) => {
            ui.label(format!("Version {} is available ({}).", newer.version, super::inspector::megabytes(newer.bytes)));
            ui.horizontal(|ui| {
                if ui.add(main("Install")).accessible_name("Install update").clicked() {
                    out.push(Action::InstallUpdate);
                }
                if !newer.page.is_empty() {
                    ui.hyperlink_to("What’s new", &newer.page);
                }
            });
        }
        Some(Update::Installing(newer)) => _ = ui.label(format!("Installing version {}…", newer.version)),
        Some(Update::Installed(version)) => {
            ui.label(format!("Version {version} is installed. Restart to use it; your project is saved and reopened."));
            if ui.add(main("Restart")).accessible_name("Restart the app").clicked() {
                out.push(Action::Restart);
            }
        }
    }
}

pub fn settings(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    ui.strong("Updates");
    let version = format!("Version {}", env!("CARGO_PKG_VERSION"));
    let Some(update) = engine.update() else {
        ui.weak(format!("{version}, built from source"));
        return;
    };
    ui.horizontal(|ui| {
        ui.label(version);
        match update {
            Update::Looking => _ = ui.weak("Checking…"),
            Update::Unknown | Update::Newest | Update::Failed(_) => {
                if ui.button("Check now").accessible_name("Check for updates").clicked() {
                    out.push(Action::CheckForUpdates);
                }
                if *update == Update::Newest {
                    ui.label(RichText::new("Up to date").color(WEAK));
                }
            }
            Update::Available(_) | Update::Installing(_) | Update::Installed(_) => {}
        }
    });
    if let Update::Failed(why) = update {
        ui.colored_label(ACCENT, why);
    }
    state(ui, engine, out);
    let mut on = engine.settings.updates;
    let tip = "Asks github.com at the start and once a day. Nothing is installed until you choose to.";
    if ui.checkbox(&mut on, "Check for updates automatically").on_hover_text(tip).changed() {
        out.push(Action::SetUpdateChecks { on });
    }
}
