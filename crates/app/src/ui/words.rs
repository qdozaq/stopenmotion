//! Titles and other words: their part of the side panel, and painting them.

use super::theme::{ACCENT, WEAK, icon_button};
use super::{Actions, section};
use crate::action::{Action, Selected};
use crate::engine::Engine;
use crate::images::Images;
use eframe::egui::{
    self, Button, Color32, Id, Painter, Rect, Sense, Slider, Stroke, TextEdit, Ui, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;
use stopenmotion_core::words::{Font, Place};
use stopenmotion_core::{Overlay, Slot, Words};

/// Few, and good on each other and on most pictures.
const INKS: [([u8; 3], &str); 6] = [
    ([255, 255, 255], "White"),
    ([22, 22, 24], "Black"),
    ([255, 212, 84], "Yellow"),
    ([240, 96, 74], "Red"),
    ([112, 184, 255], "Blue"),
    ([140, 214, 140], "Green"),
];
const CARDS: [([u8; 3], &str); 6] = [
    ([18, 18, 20], "Black"),
    ([246, 242, 232], "Paper"),
    ([24, 38, 74], "Night blue"),
    ([164, 42, 36], "Red"),
    ([32, 78, 58], "Green"),
    ([242, 190, 70], "Yellow"),
];

/// Paints words, with their card if they have one, where the film is on screen.
pub fn paint(painter: &Painter, images: &mut Images, words: &Words, film: Rect) {
    if let Some([r, g, b]) = words.card {
        painter.rect_filled(film, 0.0, Color32::from_rgb(r, g, b));
    }
    let scale = painter.pixels_per_point();
    let size = [(film.width() * scale).round() as u32, (film.height() * scale).round() as u32];
    if let Some((texture, at)) = images.words(words, size) {
        let rect = Rect::from_min_size(film.min + at / scale, texture.resolution_vec2() / scale);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), rect, uv, Color32::WHITE);
    }
}

/// Where it is kept that words were added, and in which pass: the field to type them in is there
/// from the next one on.
fn focus_next() -> Id {
    Id::unique("focus the words")
}

pub fn show(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let project = &engine.project;
    section(ui, "Text", |ui| {
        let add = ui.menu_button(egui::RichText::new(icon::PLUS).size(17.0), |ui| {
            let mut added = true;
            let untitled = project.name.starts_with("Untitled");
            let title = Words {
                text: if untitled { "My film".into() } else { project.name.clone() },
                card: Some(CARDS[0].0),
                ..Default::default()
            };
            if ui.button("Title before the film").clicked() {
                out.push(Action::AddCard { at: Some(0), words: title, frames: None });
            } else if ui.button("Credits after the film").clicked() {
                let words = Words { text: "The end".into(), ..title };
                out.push(Action::AddCard { at: None, words, frames: None });
            } else if ui
                .add_enabled(!project.frames.is_empty(), Button::new("Words over the pictures"))
                .on_disabled_hover_text("Take a picture first")
                .clicked()
            {
                let words = Words { text: "Your words".into(), place: Place::Bottom, size: 0.08, ..Default::default() };
                out.push(Action::AddWords { words, start: None, frames: None });
            } else {
                added = false;
            }
            if added {
                let now = ui.ctx().cumulative_pass_nr();
                ui.data_mut(|d| d.insert_temp(focus_next(), now));
                ui.close();
            }
        });
        add.response.on_hover_text("Add a title or other words").accessible_name("Add text");
    });
    let here = match engine.slot() {
        Slot::Frame(i) => Some(project.held(i).0),
        _ => None,
    };
    let mut any = false;
    let mut next = 0;
    while next < project.frames.len() {
        let i = next;
        let Some(words) = &project.frames[i].words else {
            next += 1;
            continue;
        };
        next = project.held(i).1 + 1;
        any = true;
        let chosen = here == Some(i) && engine.selected == Selected::None;
        ui.push_id(("card", project.frames[i].id), |ui| {
            let symbol = if i == 0 { icon::TEXT_T } else { icon::ARTICLE };
            match line(ui, chosen, symbol, words) {
                Some(Line::Delete) => out.push(Action::DeleteFrames { from: i, to: project.held(i).1 }),
                Some(Line::Choose) => {
                    out.push(Action::Select { item: Selected::None });
                    out.push(Action::GotoFrame { frame: i });
                }
                None => {}
            }
            if chosen {
                let mut edited = words.clone();
                fields(ui, &mut edited, true);
                if edited != *words {
                    out.push(Action::SetCard { frame: i, words: edited });
                }
            }
        });
    }
    for clip in project.front_first().into_iter().filter(|o| o.is_text()) {
        let Some(words) = &clip.words else { continue };
        any = true;
        let chosen = engine.selected == Selected::Overlay(clip.id);
        ui.push_id(clip.id, |ui| {
            match line(ui, chosen, icon::CHAT_TEXT, words) {
                Some(Line::Delete) => out.push(Action::DeleteOverlay { id: clip.id }),
                Some(Line::Choose) => {
                    let last = project.frames.len().saturating_sub(1);
                    out.push(Action::GotoFrame { frame: (clip.start.max(0) as usize).min(last) });
                    out.push(Action::Select { item: Selected::Overlay(clip.id) });
                }
                None => {}
            }
            if chosen {
                let mut edited = words.clone();
                fields(ui, &mut edited, false);
                ui.weak("Drag it in the timeline to say when, and its ends to say for how long.");
                if edited != *words {
                    out.push(Action::PutOverlay { overlay: Overlay { words: Some(edited), ..clip.clone() } });
                }
            }
        });
    }
    if !any {
        ui.weak("Add a title, credits, or words over the pictures. They are part of the film.");
    }
}

enum Line {
    Choose,
    Delete,
}

/// One entry in the list, and what was clicked in it.
fn line(ui: &mut Ui, chosen: bool, symbol: &str, words: &Words) -> Option<Line> {
    ui.horizontal(|ui| {
        let width = ui.available_width() - 40.0;
        let button = Button::selectable(chosen, format!("{symbol}  {}", words.title())).truncate().min_size(vec2(width, 26.0));
        let r = ui.add_sized([width, 26.0], button).accessible_name(format!("Text: {}", words.title()));
        let deleted = icon_button(ui, icon::TRASH, &format!("Delete “{}”", words.title()), false, true).clicked();
        deleted.then_some(Line::Delete).or((r.clicked() && !chosen).then_some(Line::Choose))
    })
    .inner
}

fn fields(ui: &mut Ui, words: &mut Words, card: bool) {
    let field = TextEdit::multiline(&mut words.text).desired_rows(2).desired_width(ui.available_width() - 4.0).char_limit(2000);
    let shown = field.font(egui::TextStyle::Heading).show(ui);
    let r = shown.response.response.accessible_name("The words");
    let now = ui.ctx().cumulative_pass_nr();
    if ui.data(|d| d.get_temp::<u64>(focus_next()).is_some_and(|since| since < now)) {
        ui.data_mut(|d| d.remove::<u64>(focus_next()));
        r.request_focus();
        // With all there is to choose for them.
        let room = r.rect.with_max_y(r.rect.bottom() + 170.0);
        ui.scroll_to_rect_animation(room, None, egui::style::ScrollAnimation::none());
        let mut state = shown.state;
        let end = egui::text::CCursor::new(words.text.chars().count());
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
        state.store(ui.ctx(), r.id);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (font, name) in
            [(Font::Plain, "Plain"), (Font::Book, "Book"), (Font::Typewriter, "Typewriter"), (Font::Hand, "Hand")]
        {
            if ui.add(Button::selectable(words.font == font, name)).clicked() {
                words.font = font;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (place, name) in [(Place::Top, "Top"), (Place::Middle, "Middle"), (Place::Bottom, "Bottom")] {
            if ui.add(Button::selectable(words.place == place, name)).clicked() {
                words.place = place;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.weak("Size");
        ui.spacing_mut().slider_width = 180.0;
        ui.add(Slider::new(&mut words.size, 0.03..=0.35).show_value(false)).accessible_name("Size of the words");
    });
    ui.horizontal(|ui| {
        ui.weak("Ink");
        colours(ui, &INKS, "Ink", &mut words.color);
    });
    if card {
        let mut colour = words.card.unwrap_or(CARDS[0].0);
        ui.horizontal(|ui| {
            ui.weak("Card");
            if colours(ui, &CARDS, "Card", &mut colour) {
                words.card = Some(colour);
                if contrast(colour, words.color) < 90.0 {
                    // Nobody wants white on paper.
                    words.color = if light(colour) > 128.0 { INKS[1].0 } else { INKS[0].0 };
                }
            }
        });
    }
    ui.add_space(4.0);
}

fn light([r, g, b]: [u8; 3]) -> f32 {
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    (light(a) - light(b)).abs()
}

fn colours(ui: &mut Ui, all: &[([u8; 3], &str)], what: &str, chosen: &mut [u8; 3]) -> bool {
    let mut changed = false;
    ui.spacing_mut().item_spacing.x = 5.0;
    for (colour, name) in all {
        let (rect, r) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
        let on = colour == chosen;
        r.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, on, format!("{what}: {name}")));
        let [red, green, blue] = *colour;
        ui.painter().circle(rect.center(), 10.0, Color32::from_rgb(red, green, blue), Stroke::new(1.0, WEAK));
        if on || r.hovered() || r.has_focus() {
            ui.painter().circle_stroke(rect.center(), 12.5, Stroke::new(2.0, if on { ACCENT } else { WEAK }));
        }
        if r.on_hover_text(*name).clicked() {
            (*chosen, changed) = (*colour, true);
        }
    }
    changed
}

