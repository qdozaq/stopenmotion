//! The strip with every angle at the playhead, for films with several cameras.

use super::dock;
use super::theme::{self, ACCENT, LIVE, TEXT, WEAK};
use super::{Actions, camera_icon, shorten};
use crate::action::Action;
use crate::engine::Engine;
use crate::images::{Images, Size};
use crate::panels::Pane;
use crate::ui::canvas::{paint_fitted, upcoming};
use eframe::egui::{
    self, Align2, Button, Color32, FontId, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::HashMap;
use stopenmotion_camera::Status;
use stopenmotion_core::Slot;

/// The least width of a picture, if there is more than one in a row.
const TILE: f32 = 150.0;

#[derive(Default)]
pub struct Angles {
    epoch: u64,
    /// The last picture of each, to hold on to while the next one loads.
    held: HashMap<u64, TextureHandle>,
}

impl Angles {
    /// Returns the angle to rename, if that was asked for.
    pub fn show(&mut self, ui: &mut Ui, engine: &Engine, images: &mut Images, out: &mut Actions) -> Option<u64> {
        if self.epoch != engine.epoch {
            *self = Angles { epoch: engine.epoch, ..Default::default() };
        }
        let mut rename = None;
        // Beside each other where there is room.
        let (all, gap) = (ui.available_width(), ui.spacing().item_spacing.x);
        let columns = ((all + gap) / (TILE + gap)).floor().max(1.0);
        let width = ((all - gap * (columns - 1.0)) / columns).floor();
        let angles: Vec<u64> = engine.project.angle_ids().collect();
        for (row, some) in angles.chunks(columns as usize).enumerate() {
            ui.horizontal_top(|ui| {
                for (i, angle) in some.iter().enumerate() {
                    if self.tile(ui, row * columns as usize + i, *angle, width, engine, images, out) {
                        rename = Some(*angle);
                    }
                }
            });
        }
        ui.add_space(2.0);
        let add = ui.menu_button(format!("{}  Add an angle", icon::PLUS), |ui| add_menu(ui, engine, out));
        add.response.accessible_name("Add an angle");
        rename
    }

    #[allow(clippy::too_many_arguments)]
    fn tile(
        &mut self, ui: &mut Ui, number: usize, angle: u64, width: f32, engine: &Engine, images: &mut Images, out: &mut Actions,
    ) -> bool {
        let project = &engine.project;
        let (rect, r) = ui.allocate_exact_size(vec2(width, width * 9.0 / 16.0 + 40.0), Sense::click());
        let name = project.angle_name(angle);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, project.view == angle, name));
        let painter = ui.painter_at(rect.expand(1.0));
        let picture = Rect::from_min_size(rect.min, vec2(width, width * 9.0 / 16.0));
        painter.rect_filled(picture, 4.0, Color32::BLACK);

        let status = engine.camera_status_of(angle);
        let say = |text: &str, color| {
            painter.text(picture.center(), Align2::CENTER_CENTER, text, FontId::proportional(11.0), color);
        };
        match engine.slot() {
            Slot::Live => match (engine.live_frame_of(angle), &status) {
                (Some(frame), _) => paint_fitted(&painter, &images.live(angle, &frame), picture, Color32::WHITE),
                (None, None) => say("No camera", WEAK),
                (None, Some(Status::Failed(_))) => say("Not working", LIVE),
                (None, Some(_)) => say("Starting…", WEAK),
            },
            Slot::Frame(i) => {
                if engine.playing() {
                    for next in upcoming(engine, 6) {
                        if let Some(path) = engine.frame_path_of(next, angle) {
                            images.prefetch(&path, Size::Thumb, 1.0);
                        }
                    }
                }
                match engine.frame_path_of(i, angle) {
                    None => say("No frame", WEAK),
                    Some(path) => {
                        let now = images.get(&path, Size::Thumb, 1.0).or_else(|| images.any(&path, 1.0));
                        if let Some(texture) = now.or_else(|| self.held.get(&angle).cloned()) {
                            paint_fitted(&painter, &texture, picture, Color32::WHITE);
                            self.held.insert(angle, texture);
                        }
                    }
                }
            }
            Slot::Empty(_) => {}
        }

        let shown = project.view == angle;
        let border = match (shown, r.hovered()) {
            (true, _) => Stroke::new(2.0, ACCENT),
            (false, true) => Stroke::new(1.0, TEXT),
            _ => Stroke::new(1.0, theme::LINE),
        };
        painter.rect_stroke(picture, 4.0, border, StrokeKind::Inside);
        let dot = match status {
            Some(Status::Running) => ACCENT,
            Some(Status::Failed(_)) => LIVE,
            _ => WEAK,
        };
        let line = picture.left_bottom() + vec2(5.0, 12.0);
        painter.circle_filled(line, 3.5, dot);
        let title = shorten(name, 20);
        let color = if shown { ACCENT } else { TEXT };
        painter.text(line + vec2(9.0, 0.0), Align2::LEFT_CENTER, title, FontId::proportional(12.5), color);
        let camera = shorten(engine.camera_name_of(angle), 25);
        painter.text(line + vec2(9.0, 14.0), Align2::LEFT_CENTER, camera, FontId::proportional(10.5), WEAK);

        if r.clicked() {
            out.push(Action::ShowAngle { angle });
        }
        let mut rename = false;
        r.context_menu(|ui| {
            rename = ui.button("Rename…").clicked();
            let camera = engine.camera_status_of(angle).is_some();
            if ui.add_enabled(camera, Button::new("Turn camera off")).clicked() {
                out.extend([Action::ShowAngle { angle }, Action::SelectCamera { id: None }]);
            }
            if angle != 0 && ui.button("Remove this angle").on_hover_text("Also removes its frames. Can be undone.").clicked() {
                out.push(Action::RemoveAngle { angle });
            }
            dock::panel_entry(ui, engine, Pane::Angles, out);
        });
        let trouble = match engine.camera_status_of(angle) {
            Some(Status::Failed(e)) => format!("\n\n{e}"),
            _ => String::new(),
        };
        r.on_hover_text(format!("{name} ({}). Right-click to rename or remove it.{trouble}", number + 1));
        rename
    }
}

/// The cameras that a new angle can have.
pub fn add_menu(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    ui.set_min_width(220.0);
    ui.weak("Each capture takes a frame from every angle");
    for camera in engine.cameras.iter().filter(|c| engine.angle_with(&c.id).is_none()) {
        let text = format!("{}  {}", camera_icon(camera.kind), shorten(&camera.name, 40));
        if ui.button(text).accessible_name(format!("Add {}", camera.name)).clicked() {
            out.push(Action::AddAngle { camera: Some(camera.id.clone()), name: None });
        }
    }
    if ui.button(format!("{}  Choose camera later", icon::VIDEO_CAMERA_SLASH)).clicked() {
        out.push(Action::AddAngle { camera: None, name: None });
    }
}
