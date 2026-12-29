//! The page with all shortcuts, where they can be changed too: click a key, press another.

use super::Actions;
use super::dialogs::done;
use super::theme::{ACCENT, WEAK};
use crate::action::Action;
use crate::engine::Engine;
use crate::shortcuts::{self, Command, Entry, Keys};
use eframe::egui::{self, Align, Button, Context, Event, Key, Layout, RichText, ScrollArea, TextEdit, Ui, vec2};
use egui_phosphor::regular as icon;

/// A key that is being chosen.
pub struct Assign {
    command: Command,
    /// Which of its keys is changed; one past the last = another one.
    at: usize,
    /// What was pressed, if another command has it.
    taken: Option<(Keys, Command)>,
    /// What was pressed, if it cannot be used, and why.
    refused: Option<String>,
}

/// The keys of a command when one of them is another.
fn with(engine: &Engine, assign: &Assign, new: Keys) -> Vec<Keys> {
    let mut keys = engine.settings.shortcuts.keys(assign.command);
    match keys.get_mut(assign.at) {
        Some(old) => *old = new,
        None => keys.push(new),
    }
    keys
}

/// While a key is being chosen, takes the next one pressed. True when it is in charge of the keys.
pub fn take(ctx: &Context, engine: &Engine, assign: &mut Option<Assign>, out: &mut Actions) -> bool {
    let Some(now) = assign else { return false };
    let mut pressed = None;
    ctx.input_mut(|i| {
        i.events.retain(|e| match e {
            Event::Key { key, pressed: true, repeat, modifiers, .. } => {
                let keys = Keys::new(*key, *modifiers);
                // Those held down with it come first.
                if !repeat && !keys.is_only_held() {
                    pressed.get_or_insert(keys);
                }
                false
            }
            _ => true,
        });
    });
    let Some(keys) = pressed else { return true };
    if keys.key == Key::Escape {
        *assign = None;
    } else if let Some(why) = keys.problem() {
        (now.taken, now.refused) = (None, Some(format!("{}: {why}", keys.label())));
    } else if let Some(other) = engine.settings.shortcuts.owner(keys).filter(|c| *c != now.command) {
        (now.taken, now.refused) = (Some((keys, other)), None);
    } else {
        out.push(Action::SetShortcut { command: now.command, keys: with(engine, now, keys), replace: false });
        *assign = None;
    }
    true
}

/// A key of a command. A click on it waits for another one.
pub fn binding(ui: &mut Ui, engine: &Engine, command: Command, at: usize, assign: &mut Option<Assign>) {
    let waiting = assign.as_ref().is_some_and(|a| a.command == command && a.at == at);
    let key = engine.settings.shortcuts.keys(command).get(at).map(|k| k.label());
    let title = command.title();
    let (text, tip, name) = match &key {
        _ if waiting => (RichText::new("Press a key").color(ACCENT), "Esc cancels", format!("Key for {title}")),
        Some(key) => (RichText::new(key).strong(), "Click, then press another key", format!("Key for {title}: {key}")),
        None if at == 0 => (RichText::new("None").color(WEAK), "Click, then press a key", format!("Key for {title}")),
        None => (RichText::new(icon::PLUS).color(WEAK), "Add another key", format!("Add key for {title}")),
    };
    let button = Button::new(text).selected(waiting).min_size(vec2(if at > 0 && key.is_none() { 24.0 } else { 34.0 }, 24.0));
    if ui.add(button).on_hover_text(tip).accessible_name(name).clicked() {
        *assign = (!waiting).then_some(Assign { command, at, taken: None, refused: None });
    }
}

/// Under the command whose key is being chosen: what can be done, and what is in the way.
pub fn question(ui: &mut Ui, engine: &Engine, command: Command, assign: &mut Option<Assign>, out: &mut Actions) {
    let Some(now) = assign.as_ref().filter(|a| a.command == command) else { return };
    let shortcuts = &engine.settings.shortcuts;
    let mut over = false;
    if let Some((keys, other)) = now.taken {
        let all = with(engine, now, keys);
        let instead = shortcuts.instead(command, &all, other);
        let had: Vec<Keys> = shortcuts.keys(other);
        let then = match instead.first() {
            Some(new) if !had.contains(new) => format!(", which gets {} instead", new.label()),
            None => ", which will have no key".to_owned(),
            _ => String::new(),
        };
        ui.add(egui::Label::new(RichText::new(format!("{} is used by “{}”{then}.", keys.label(), other.title())).color(ACCENT)).wrap());
        ui.horizontal(|ui| {
            if ui.button("Replace").accessible_name("Replace shortcut").clicked() {
                out.push(Action::SetShortcut { command, keys: all, replace: true });
                over = true;
            }
            over |= ui.button("Cancel").accessible_name("Cancel shortcut").clicked();
        });
    } else {
        if let Some(why) = &now.refused {
            ui.colored_label(ACCENT, why);
        }
        ui.horizontal(|ui| {
            let mut keys = shortcuts.keys(command);
            if now.at < keys.len() && ui.button("Remove key").clicked() {
                keys.remove(now.at);
                out.push(Action::SetShortcut { command, keys, replace: false });
                over = true;
            }
            over |= ui.button("Cancel").accessible_name("Cancel shortcut").clicked();
        });
    }
    if over {
        *assign = None;
    }
}

/// Returns true to close.
pub fn show(ui: &mut Ui, engine: &Engine, assign: &mut Option<Assign>, find: &mut String, out: &mut Actions) -> bool {
    let shortcuts = &engine.settings.shortcuts;
    ui.horizontal(|ui| {
        ui.heading("Keyboard shortcuts");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let reset = ui.add_enabled(shortcuts.any_changed(), Button::new("Reset all"));
            if reset.on_hover_text("Back to the keys the app comes with").accessible_name("Reset all shortcuts").clicked() {
                *assign = None;
                out.push(Action::ResetShortcuts { command: None });
            }
            ui.add(TextEdit::singleline(find).hint_text("Search").desired_width(150.0)).accessible_name("Search shortcuts");
        });
    });
    ui.weak("Click a key to change it.");
    ui.add_space(4.0);
    let words = find.trim().to_lowercase();
    let fits = |e: &&Entry| {
        let has_key = shortcuts.keys(e.command).iter().any(|k| k.label().to_lowercase() == words || k.to_string().to_lowercase() == words);
        words.is_empty() || has_key || e.title.to_lowercase().contains(&words) || e.group.to_lowercase().contains(&words)
    };
    // The nine angles matter only to who has several.
    let angles = !engine.project.angles.is_empty() || !words.is_empty();
    let entries: Vec<&Entry> = shortcuts::all().iter().filter(|e| angles || e.group != "Angles").filter(fits).collect();
    let most = ui.ctx().content_rect().height() - 190.0;
    ScrollArea::vertical().max_height(most).min_scrolled_height(most).auto_shrink([false, true]).show(ui, |ui| {
        ui.set_width(ui.available_width() - 12.0);
        if entries.is_empty() {
            ui.weak("Nothing found");
        }
        // Groups stay whole. The first ones that make up half are at the left.
        let half = entries.get(entries.len() / 2).map_or("", |e| e.group);
        let first = entries.iter().rposition(|e| e.group == half).map_or(0, |i| i + 1);
        let (left, right) = if words.is_empty() { entries.split_at(first) } else { (entries.as_slice(), [].as_slice()) };
        ui.columns(if right.is_empty() { 1 } else { 2 }, |columns| {
            for (ui, entries) in columns.iter_mut().zip([left, right]) {
                ui.spacing_mut().item_spacing.y = 2.0;
                let mut group = "";
                for entry in entries {
                    if entry.group != group {
                        if !group.is_empty() {
                            ui.add_space(8.0);
                        }
                        ui.strong(entry.group);
                        group = entry.group;
                    }
                    row(ui, engine, entry, assign, out);
                }
            }
        });
        if words.is_empty() {
            ui.add_space(8.0);
            ui.weak("Always the same: Esc cancels, Tab goes to the next control, Enter finishes a path, Shift-click selects a range of frames.");
        }
    });
    done(ui)
}

fn row(ui: &mut Ui, engine: &Engine, entry: &Entry, assign: &mut Option<Assign>, out: &mut Actions) {
    let shortcuts = &engine.settings.shortcuts;
    let command = entry.command;
    let count = shortcuts.keys(command).len();
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 24.0), Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        // In its place also when there is nothing to reset, so that the keys stand below each other.
        let changed = shortcuts.is_changed(command);
        ui.scope(|ui| {
            if !changed {
                ui.set_invisible();
            }
            let reset = Button::new(RichText::new(icon::ARROW_COUNTER_CLOCKWISE).color(WEAK)).frame(false).min_size(vec2(24.0, 24.0));
            let name = format!("Reset {}", entry.title);
            if ui.add_enabled(changed, reset).on_hover_text("Back to the key it came with").accessible_name(name).clicked() {
                *assign = None;
                out.push(Action::ResetShortcuts { command: Some(command) });
            }
        });
        if count > 0 {
            binding(ui, engine, command, count, assign);
        }
        for at in (0..count.max(1)).rev() {
            binding(ui, engine, command, at, assign);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(entry.title).truncate());
        });
    });
    question(ui, engine, command, assign, out);
}
