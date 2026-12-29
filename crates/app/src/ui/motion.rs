//! What the timeline, the panel of a layer and the graph editor share about keyframes: how they are drawn,
//! and how values are written.

use super::Actions;
use super::theme::{ACCENT, TEXT, WEAK};
use crate::action::Action;
use crate::engine::Engine;
use crate::shortcuts::Command;
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, UiBuilder, vec2};
use stopenmotion_core::animate::{HOME, interpolation};
use stopenmotion_core::{Interpolation, KeyRef, Overlay, Property, Value};

/// Half the size of a keyframe as it is drawn.
pub const SIZE: f32 = 5.5;

/// What is shown as 0, and how much one unit is: values are written in percent and degrees.
pub fn scale_of(engine: &Engine, layer: &Overlay, property: Property, axis: usize) -> (f32, f32) {
    match property {
        // From the middle of the frame, or of what it follows. A path has none: from where it was drawn.
        Property::Position if axis == 0 && layer.parent.is_none() && layer.is_picture() => (engine.project.aspect() / 2.0, 100.0),
        Property::Position if axis == 0 => (HOME.x, 100.0),
        Property::Position => (0.5, 100.0),
        Property::Scale | Property::Opacity => (0.0, 100.0),
        Property::Rotation => (0.0, 1.0),
    }
}

pub fn unit(property: Property) -> &'static str {
    if property == Property::Rotation { "°" } else { "%" }
}

/// Such as "12.5, −3%", in the units of the fields.
pub fn text(engine: &Engine, layer: &Overlay, property: Property, value: Value) -> String {
    let number = |axis: usize| {
        let (zero, unit) = scale_of(engine, layer, property, axis);
        let v = ((value.get(axis) - zero) * unit * 10.0).round() / 10.0;
        format!("{}", if v == 0.0 { 0.0 } else { v })
    };
    let same = property == Property::Scale && value.get(0) == value.get(1);
    let numbers = if property.axes() == 2 && !same { format!("{}, {}", number(0), number(1)) } else { number(0) };
    format!("{numbers}{}", unit(property))
}

/// How a keyframe goes in and out.
pub fn how(layer: &Overlay, key: KeyRef) -> Option<Interpolation> {
    let track = &layer.keyframes[key.property];
    interpolation(key.property, track, layer.keyframes.find(key.property, key.frame - layer.start)?)
}

/// A diamond for linear, an hourglass for ease, a circle for smooth and a square for hold, as is usual. What is
/// none of these is a diamond with a dot.
pub fn paint_key(painter: &Painter, at: Pos2, how: Option<Interpolation>, selected: bool, size: f32) {
    let fill = if selected { ACCENT } else { Color32::from_gray(205) };
    let edge = Stroke::new(1.0, Color32::from_black_alpha(220));
    let shape = |points: &[(f32, f32)]| {
        let points = points.iter().map(|(x, y)| at + vec2(*x, *y) * size).collect();
        painter.add(Shape::convex_polygon(points, fill, edge));
    };
    let diamond = [(0.0, -1.1), (1.1, 0.0), (0.0, 1.1), (-1.1, 0.0)];
    match how {
        Some(Interpolation::Linear) => shape(&diamond),
        Some(Interpolation::Ease) => {
            shape(&[(-0.9, -1.0), (0.9, -1.0), (0.0, 0.15)]);
            shape(&[(-0.9, 1.0), (0.0, -0.15), (0.9, 1.0)]);
        }
        Some(Interpolation::Smooth) => _ = painter.circle(at, size * 0.95, fill, edge),
        Some(Interpolation::Hold) => shape(&[(-0.85, -0.85), (0.85, -0.85), (0.85, 0.85), (-0.85, 0.85)]),
        None => {
            shape(&diamond);
            painter.circle_filled(at, size * 0.35, Color32::BLACK);
        }
    }
}

/// Adds a keyframe at the playhead, or removes the one that is there. `rect` is where it is put.
pub fn key_button(ui: &mut Ui, rect: Rect, engine: &Engine, layer: &Overlay, property: Property, out: &mut Actions) {
    let name = property.name().to_lowercase();
    let (moves, key) = (!layer.keyframes[property].is_empty(), KeyRef { layer: layer.id, property, frame: engine.time() });
    let here = layer.key_at(key).is_some();
    let (label, tip) = match (moves, here) {
        (false, _) => (format!("Animate {name}"), format!("Animates {name}: adds the first keyframe, at the playhead")),
        (true, false) => (format!("Add {name} keyframe"), "Adds a keyframe at the playhead".to_owned()),
        (true, true) => (format!("Remove {name} keyframe"), "Removes the keyframe at the playhead".to_owned()),
    };
    let ui = ui.new_child(UiBuilder::new().id_salt(("key button", layer.id, property)).max_rect(rect));
    let enabled = !layer.locked && !engine.playing();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let r = ui.interact(rect, ui.scope_id(), sense);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, here, &label));
    if r.hovered() && enabled {
        ui.painter().rect_filled(rect, 5.0, super::theme::RAISED);
    }
    let points = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)].map(|(x, y)| rect.center() + vec2(x, y) * 5.5).to_vec();
    let color = if !enabled { WEAK.gamma_multiply(0.5) } else if moves { ACCENT } else if r.hovered() { TEXT } else { WEAK };
    let fill = if here { color } else { Color32::TRANSPARENT };
    ui.painter().add(Shape::convex_polygon(points, fill, Stroke::new(1.5, color)));
    if r.on_hover_text(tip).clicked() {
        out.push(if here {
            Action::DeleteKeyframes { keys: Some(vec![key]) }
        } else {
            Action::SetKeyframe { id: layer.id, property, frame: None, value: None, easing: None }
        });
    }
}

/// The entries of a menu for the selected keyframes.
pub fn key_entries(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let now = engine.keyed_how();
    ui.weak("Interpolation");
    for how in Interpolation::ALL {
        let key = if how == Interpolation::Ease { engine.key(Command::EasyEase) } else { String::new() };
        if ui.add(egui::Button::selectable(now == Some(how), how.name()).shortcut_text(key)).accessible_name(how.name()).clicked() {
            out.push(Action::InterpolateKeyframes { keys: None, how });
        }
    }
    ui.separator();
    if ui.add(egui::Button::new("Graph editor").shortcut_text(engine.key(Command::Graph))).accessible_name("Open graph editor").clicked() {
        out.push(Action::ShowPanel { panel: crate::panels::Pane::Graph, on: true });
    }
    let delete = if engine.keyed.len() > 1 { "Delete keyframes" } else { "Delete keyframe" };
    if ui.add(egui::Button::new(delete).shortcut_text(engine.key(Command::Delete))).accessible_name(delete).clicked() {
        out.push(Action::DeleteKeyframes { keys: None });
    }
}
