//! The page with all keys, in the order one needs them.

use super::dialogs::done;
use super::theme::ACCENT;
use crate::engine::Engine;
use eframe::egui::{Grid, RichText, ScrollArea, Ui, vec2};

/// Returns true to close.
pub fn show(ui: &mut Ui, engine: &Engine) -> bool {
    ui.heading("Keyboard shortcuts");
    ui.add_space(6.0);
    let command = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl " };
    let capture = engine.settings.capture_key.as_str();
    let with = |key: &str| format!("{command}{key}");
    let left: [(&str, Vec<(String, &str)>); 3] = [
        ("Capture", vec![
            (capture.into(), "Capture frame"),
            (engine.settings.last_second_key().into(), "Play last second"),
            ("F".into(), "Flip to last frame (tap: auto)"),
            ("Delete".into(), "Delete last frame"),
            ("+  −".into(), "Hold longer / shorter"),
            ("L".into(), "Go to live view"),
        ]),
        ("View", vec![
            ("Z".into(), "Monitor view"),
            ("W".into(), "Zoom timeline to fit"),
            ("S".into(), "Onion skinning"),
            ("D".into(), "Thirds grid"),
            ("R".into(), "Visual layers"),
            ("E".into(), "Deflicker"),
            ("A".into(), "Play all layers / film only"),
            ("1 to 9".into(), "Switch angle"),
        ]),
        ("Tools", vec![
            ("U".into(), "Undo"),
            ("B".into(), "Pen: motion path"),
            ("C".into(), "Split layer at playhead"),
            (format!("{command}[  {command}]"), "Send layer backward / forward"),
            ("Shift-click".into(), "Select a range"),
            ("K".into(), "Keyboard shortcuts"),
            (with("N"), "New project"),
            (with("O"), "Projects"),
            (with("D"), "Duplicate frames"),
        ]),
    ];
    let right: [(&str, Vec<(String, &str)>); 2] = [
        ("Current frame", vec![
            ("T".into(), "Retake"),
            ("Delete".into(), "Delete"),
            ("+  −".into(), "Hold longer / shorter"),
            ("Comma".into(), "Move earlier"),
            ("Period".into(), "Move later"),
            ("M".into(), "Add marker"),
            ("N".into(), "Next marker"),
        ]),
        ("Playback and export", vec![
            ("P".into(), "Play / stop"),
            ("←  →".into(), "Step one frame"),
            ("Shift ←  →".into(), "Step ten frames"),
            ("Home  End".into(), "First / last frame"),
            ("[  ]".into(), "Frame rate down / up"),
            ("I  O".into(), "Set in / out point"),
            ("X".into(), "Export"),
        ]),
    ];
    let most = ui.ctx().content_rect().height() - 190.0;
    ScrollArea::vertical().max_height(most).min_scrolled_height(most).auto_shrink([false, true]).show(ui, |ui| {
        ui.columns(2, |columns| {
            group(&mut columns[0], &left);
            group(&mut columns[1], &right);
        });
    });
    done(ui)
}

fn group(ui: &mut Ui, groups: &[(&str, Vec<(String, &str)>)]) {
    for (title, keys) in groups {
        ui.strong(*title);
        Grid::new(title).num_columns(2).min_col_width(64.0).spacing(vec2(12.0, 5.0)).show(ui, |ui| {
            for (key, what) in keys {
                ui.label(RichText::new(key).color(ACCENT).strong());
                ui.label(*what);
                ui.end_row();
            }
        });
        ui.add_space(8.0);
    }
}
