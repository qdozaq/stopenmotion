//! Titles and other words: their part of the side panel, and painting them.

use super::inspector::left_button;
use super::theme::{ACCENT, WEAK, icon_button};
use super::{Actions, section};
use crate::action::{Action, Selected};
use crate::engine::Engine;
use crate::images::Images;
use eframe::egui::{
    self, Align, Button, Color32, Id, Layout, Painter, Rect, Sense, Slider, Stroke, TextEdit, Ui, WidgetInfo, pos2, vec2,
};
use eframe::egui::containers::menu::MenuButton;
use egui_phosphor::regular as icon;
use stopenmotion_core::words::{Font, Place};
use stopenmotion_core::{Overlay, Slot, Words};

/// For labels in scripts that run from right to left: the letters come out right by themselves, but
/// the words would stand in the wrong order.
pub fn in_order(text: &str) -> String {
    let leftward = |c: char| matches!(c as u32, 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff);
    if !text.chars().any(leftward) {
        return text.to_owned();
    }
    let mut words: Vec<&str> = text.split(' ').collect();
    words.reverse();
    // Words of the other kind among them stay in their own order.
    let mut i = 0;
    while i < words.len() {
        let run = words[i..].iter().take_while(|w| !w.chars().any(leftward)).count();
        words[i..i + run].reverse();
        i += run.max(1);
    }
    words.join(" ")
}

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

/// Where a title in the middle would go: before the picture that is shown, or the next one taken.
fn here_for_title(engine: &Engine) -> Option<usize> {
    let project = &engine.project;
    let at = match engine.slot() {
        Slot::Frame(i) => project.held(i).0,
        _ => project.live_at,
    };
    (at > 0).then_some(at)
}

/// Asks the timeline to show the whole film, as a title takes much of the room.
pub fn fit_wanted() -> Id {
    Id::unique("fit the timeline")
}

fn to_be_typed(ctx: &egui::Context) {
    let now = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        d.insert_temp(focus_next(), now);
        d.insert_temp(fit_wanted(), now);
    });
}

fn first_title(engine: &Engine) -> Words {
    let name = &engine.project.name;
    let text = if name.starts_with("Untitled") { "My film".into() } else { name.clone() };
    Words { text, card: Some(CARDS[0].0), ..Default::default() }
}

/// Adds the title of the film, or where it has one, of the scene that begins where one is.
pub fn add_title(ctx: &egui::Context, engine: &Engine, out: &mut Actions) {
    let titled = engine.project.frames.first().is_some_and(|f| f.words.is_some());
    let (at, text) = match here_for_title(engine).filter(|_| titled) {
        Some(at) => (at, "Next scene".to_owned()),
        None if titled => return out.push(Action::GotoFrame { frame: 0 }),
        None => (0, first_title(engine).text),
    };
    out.push(Action::AddCard { at: Some(at), words: Words { text, ..first_title(engine) }, frames: None });
    out.push(Action::Ui { ui: crate::action::UiState { inspector: true, big: false, ..engine.ui.clone() } });
    out.push(Action::CollapseSection { section: "text".into(), on: false });
    to_be_typed(ctx);
}

pub fn show(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let project = &engine.project;
    let open = section(ui, engine, "text", "Titles and text", out, |ui, out| {
        let plus = Button::new(egui::RichText::new(icon::PLUS).size(17.0)).fill(Color32::TRANSPARENT).min_size(vec2(30.0, 28.0));
        let (add, _) = MenuButton::from_button(plus).ui(ui, |ui| {
            let mut added = true;
            let title = first_title(engine);
            if ui.button("Opening title").clicked() {
                out.push(Action::AddCard { at: Some(0), words: title, frames: None });
            } else if let Some(at) = here_for_title(engine).filter(|_| ui.button("Title card here").clicked()) {
                let words = Words { text: "Next scene".into(), ..title };
                out.push(Action::AddCard { at: Some(at), words, frames: None });
            } else if ui.button("End credits").clicked() {
                let words = Words { text: "The end".into(), ..title };
                out.push(Action::AddCard { at: None, words, frames: None });
            } else if ui
                .add_enabled(!project.frames.is_empty(), Button::new("Text overlay"))
                .on_disabled_hover_text("Capture a frame first")
                .clicked()
            {
                let words = Words { text: "Text".into(), place: Place::Bottom, size: 0.08, ..Default::default() };
                out.push(Action::AddWords { words, start: None, frames: None });
            } else {
                added = false;
            }
            if added {
                out.push(Action::CollapseSection { section: "text".into(), on: false });
                to_be_typed(ui.ctx());
                ui.close();
            }
        });
        add.on_hover_text("Add a title card, credits or text").accessible_name("Add text");
    });
    if !open {
        return;
    }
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
    any |= over_pictures(ui, engine, out);
    if !any {
        ui.weak("No titles or text");
    }
}

/// The words over the pictures, in the order they come. Each is typed in place, as one goes through
/// them one after the other; how they look is below, where it moves nothing.
fn over_pictures(ui: &mut Ui, engine: &Engine, out: &mut Actions) -> bool {
    let project = &engine.project;
    let mut clips: Vec<&Overlay> = project.overlays.iter().filter(|o| o.is_text()).collect();
    clips.sort_by_key(|o| (o.start, o.row));
    if clips.is_empty() {
        return false;
    }
    ui.add_space(2.0);
    ui.weak("Text overlay");
    for clip in &clips {
        let Some(words) = &clip.words else { continue };
        let chosen = engine.selected == Selected::Overlay(clip.id);
        ui.push_id(clip.id, |ui| {
            let mut text = words.text.clone();
            let lines = if words.text.contains('\n') || words.text.chars().count() > 27 { 2 } else { 1 };
            let size = vec2(ui.available_width(), 8.0 + 17.0 * lines as f32);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, icon::TRASH, &format!("Delete “{}”", words.title()), false, true).clicked() {
                    out.push(Action::DeleteOverlay { id: clip.id });
                }
                let field = TextEdit::multiline(&mut text).desired_rows(lines).desired_width(ui.available_width() - 48.0).char_limit(2000);
                let field = if chosen { field.background_color(super::theme::RAISED) } else { field };
                let shown = field.show(ui);
                let r = shown.response.response.accessible_name(format!("Text: {}", words.title()));
                focus(ui, &r, shown.state, &text, chosen);
                let time = clip.start.max(0) as f64 / project.fps;
                let from = Button::new(egui::RichText::new(format!("{time:.1}")).size(11.5).color(if chosen { ACCENT } else { WEAK }));
                let go = ui.add_sized([32.0, 24.0], from.frame(false)).on_hover_text("Start time in seconds. Click to go there.").clicked();
                if (r.gained_focus() || go) && !chosen {
                    out.push(Action::Goto { pos: project.pos_at(clip.start.max(0)) as usize });
                    out.push(Action::Select { item: Selected::Overlay(clip.id) });
                }
            });
            if text != words.text {
                let words = Some(Words { text, ..words.clone() });
                out.push(Action::PutOverlay { overlay: Overlay { words, ..(*clip).clone() } });
            }
        });
    }
    let chosen = clips.iter().find(|c| engine.selected == Selected::Overlay(c.id));
    if let Some((clip, words)) = chosen.and_then(|c| Some((c, c.words.as_ref()?))) {
        let mut edited = words.clone();
        look(ui, &mut edited, false);
        if edited != *words {
            out.push(Action::PutOverlay { overlay: Overlay { words: Some(edited), ..(*clip).clone() } });
        }
        let alike = |w: &Words| Words { text: w.text.clone(), ..words.clone() };
        let differ = clips.iter().filter_map(|c| c.words.as_ref()).any(|w| alike(w) != *w);
        if differ && ui.button("Apply style to all").clicked() {
            out.push(Action::StyleWords { like: clip.id });
        }
        ui.weak("Move and trim it on the timeline.");
    }
    true
}

/// Puts the cursor in a field for words that were just added, with all of them selected.
fn focus(ui: &Ui, r: &egui::Response, mut state: egui::text_edit::TextEditState, text: &str, chosen: bool) {
    let now = ui.ctx().cumulative_pass_nr();
    if !chosen || !ui.data(|d| d.get_temp::<u64>(focus_next()).is_some_and(|since| since < now)) {
        return;
    }
    ui.data_mut(|d| d.remove::<u64>(focus_next()));
    r.request_focus();
    // With all there is to choose for them.
    let room = r.rect.with_max_y(r.rect.bottom() + 170.0);
    ui.scroll_to_rect_animation(room, None, egui::style::ScrollAnimation::none());
    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ui.ctx(), r.id);
}

enum Line {
    Choose,
    Delete,
}

/// One entry in the list, and what was clicked in it. The words of the chosen one are in the field
/// below.
fn line(ui: &mut Ui, chosen: bool, symbol: &str, words: &Words) -> Option<Line> {
    let size = vec2(ui.available_width(), 26.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let deleted = icon_button(ui, icon::TRASH, &format!("Delete “{}”", words.title()), false, true).clicked();
        let width = ui.available_width() - 4.0;
        if chosen {
            let (rect, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
            ui.painter().rect_filled(rect, 6.0, super::theme::CHOSEN);
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)));
            left_button(&mut inside, &format!("{symbol}  {}", words.title()), width);
            return deleted.then_some(Line::Delete);
        }
        let r = left_button(ui, &format!("{symbol}  {}", words.title()), width);
        let r = r.accessible_name(format!("Text: {}", words.title()));
        deleted.then_some(Line::Delete).or(r.clicked().then_some(Line::Choose))
    })
    .inner
}

fn fields(ui: &mut Ui, words: &mut Words, card: bool) {
    let field = TextEdit::multiline(&mut words.text).desired_rows(2).desired_width(ui.available_width() - 12.0).char_limit(2000);
    let shown = field.font(egui::TextStyle::Heading).show(ui);
    let r = shown.response.response.accessible_name("Text");
    focus(ui, &r, shown.state, &words.text, true);
    look(ui, words, card);
}

/// How words look.
fn look(ui: &mut Ui, words: &mut Words, card: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (font, name) in
            [(Font::Plain, "Sans serif"), (Font::Book, "Serif"), (Font::Typewriter, "Monospace"), (Font::Hand, "Handwritten")]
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
        ui.add(Slider::new(&mut words.size, 0.03..=0.35).show_value(false)).accessible_name("Text size");
    });
    ui.horizontal(|ui| {
        ui.weak("Text color");
        colours(ui, &INKS, "Text color", &mut words.color);
    });
    if card {
        let mut colour = words.card.unwrap_or(CARDS[0].0);
        ui.horizontal(|ui| {
            ui.weak("Background");
            if colours(ui, &CARDS, "Background", &mut colour) {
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


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_that_run_left_stand_in_their_order() {
        assert_eq!(in_order("Theo's fox"), "Theo's fox");
        assert_eq!(in_order("الثعلب والقمر"), "والقمر الثعلب");
        assert_eq!(in_order("فيلم by Amina K"), "by Amina K فيلم");
    }
}
