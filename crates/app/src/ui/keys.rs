//! The page with all keys, in the order one needs them.

use super::dialogs::done;
use super::theme::ACCENT;
use crate::engine::Engine;
use eframe::egui::{Grid, RichText, ScrollArea, Ui, vec2};

/// Returns true to close.
pub fn show(ui: &mut Ui, engine: &Engine) -> bool {
    ui.heading("Keys");
    ui.weak("Nearly all work by themselves, without holding another one.");
    ui.add_space(6.0);
    let command = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl " };
    let capture = engine.settings.capture_key.as_str();
    let with = |key: &str| format!("{command}{key}");
    let left: [(&str, Vec<(String, &str)>); 3] = [
        ("Taking pictures", vec![
            (capture.into(), "Take a picture"),
            (engine.settings.last_second_key().into(), "Play the last second"),
            ("F".into(), "Keep down: the last picture. Tap: blink"),
            ("Delete".into(), "Delete the last picture"),
            ("+  −".into(), "Hold it longer, shorter"),
            ("L".into(), "Back to the camera"),
        ]),
        ("What you see", vec![
            ("Z".into(), "Big view"),
            ("W".into(), "The whole film in the timeline"),
            ("S".into(), "Onion skin"),
            ("D".into(), "Grid"),
            ("G".into(), "Motion paths"),
            ("R".into(), "References"),
            ("E".into(), "Even out brightness"),
            ("A".into(), "What plays: all, or the film"),
            ("1 to 9".into(), "Show an angle"),
        ]),
        ("Tools", vec![
            ("U".into(), "Undo"),
            ("B".into(), "Draw a motion path"),
            ("C".into(), "Cut a clip"),
            ("Shift-click".into(), "Pick several pictures"),
            ("K".into(), "This page"),
            (with("N"), "New film"),
            (with("O"), "Your films"),
            (with("D"), "Duplicate"),
        ]),
    ];
    let right: [(&str, Vec<(String, &str)>); 2] = [
        ("A picture you look at", vec![
            ("T".into(), "Take it again"),
            ("Delete".into(), "Delete it"),
            ("+  −".into(), "Hold it longer, shorter"),
            ("Comma".into(), "Move it earlier"),
            ("Period".into(), "Move it later"),
            ("M".into(), "Pin it"),
            ("N".into(), "Go to the next pin"),
        ]),
        ("The film", vec![
            ("P".into(), "Play or stop"),
            ("←  →".into(), "One frame back, on"),
            ("Shift ←  →".into(), "Ten frames back, on"),
            ("Home  End".into(), "To the start, the end"),
            ("[  ]".into(), "Slower, faster"),
            ("I  O".into(), "Play only from here, to here"),
            ("Y".into(), "Title"),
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
