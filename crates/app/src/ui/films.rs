//! The shelf: every film with a picture of it, and a place to begin a new one.

use super::canvas::paint_cover;
use super::dialogs::button_row;
use super::theme::{self, ACCENT, WEAK, primary_button};
use super::{Actions, reveal};
use crate::action::Action;
use crate::engine::{Engine, count};
use crate::films::{Film, ago};
use crate::images::{Images, Size};
use eframe::egui::{
    Align, Align2, Button, Color32, FontId, Id, Label, Layout, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, Role, vec2,
};
use egui_phosphor::regular as icon;

const CARD: f32 = 196.0;
const PICTURE: f32 = 110.0;
const TEXT: f32 = 46.0;

/// Where it is kept which film is about to go to the Trash.
pub fn to_trash() -> Id {
    Id::unique("to the trash")
}

/// Asks before a film goes: it may be someone else's.
fn ask(ui: &mut Ui, film: &Film, out: &mut Actions) {
    ui.heading(format!("Move “{}” to the Trash?", film.name));
    ui.add_space(6.0);
    let texture = count(film.pictures, "exposure", "exposures");
    ui.label(format!("It has {texture} and was last changed {}. You can put it back from the Trash in the Finder.", ago(film.changed)));
    let answer = button_row(ui, |ui| {
        let keep = primary_button(ui, "Keep it", true).clicked();
        let go = ui.add(Button::new("Move to the Trash").min_size(vec2(0.0, 28.0))).clicked();
        if go { Some(true) } else { keep.then_some(false) }
    });
    if let Some(go) = answer {
        if go {
            out.push(Action::TrashFilm { path: film.path.clone() });
        }
        ui.data_mut(|d| d.remove::<std::path::PathBuf>(to_trash()));
    }
}

/// What the shelf wants that is not an action.
pub enum Wish {
    Close,
    /// Ask for the name of a new film.
    New,
    Browse,
}

pub fn show(ui: &mut Ui, engine: &Engine, images: &mut Images, out: &mut Actions) -> Option<Wish> {
    let mut wish = None;
    let asked = ui.data(|d| d.get_temp::<std::path::PathBuf>(to_trash()));
    if let Some(film) = asked.and_then(|path| engine.films.iter().find(|f| f.path == path)) {
        ask(ui, film, out);
        return None;
    }
    ui.heading("Projects");
    ui.add_space(8.0);
    let height = (ui.ctx().content_rect().height() - 190.0).clamp(220.0, 560.0);
    ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
            if new_card(ui) {
                wish = Some(Wish::New);
            }
            for film in &engine.films {
                if card(ui, film, film.path == engine.dir, engine, images, out) {
                    wish = Some(Wish::Close);
                }
            }
        });
    });
    let close = button_row(ui, |ui| {
        let close = ui.add(Button::new("Close").min_size(vec2(84.0, 28.0))).clicked();
        if ui.button("Open another folder…").on_hover_text("Open a project stored elsewhere").clicked() {
            wish = Some(Wish::Browse);
        }
        close
    });
    if close { Some(Wish::Close) } else { wish }
}

fn new_card(ui: &mut Ui) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(CARD, PICTURE + TEXT), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "New project"));
    let color = if r.hovered() || r.has_focus() { ACCENT } else { WEAK };
    let picture = Rect::from_min_size(rect.min, vec2(CARD, PICTURE));
    ui.painter().rect(picture, 8.0, theme::SUNKEN, Stroke::new(1.5, color), StrokeKind::Inside);
    ui.painter().text(picture.center(), Align2::CENTER_CENTER, icon::PLUS, FontId::proportional(34.0), color);
    ui.painter().text(picture.left_bottom() + vec2(2.0, 8.0), Align2::LEFT_TOP, "New project", FontId::proportional(15.0), theme::TEXT);
    r.clicked()
}

/// True when it was chosen.
fn card(ui: &mut Ui, film: &Film, open: bool, engine: &Engine, images: &mut Images, out: &mut Actions) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(CARD, PICTURE + TEXT), Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Open {}", film.name)));
    let picture = Rect::from_min_size(rect.min, vec2(CARD, PICTURE));
    let painter = ui.painter().with_clip_rect(rect.expand(2.0).intersect(ui.clip_rect()));
    painter.rect_filled(picture, 8.0, Color32::BLACK);
    let texture = film.cover.as_ref().and_then(|p| images.get(p, Size::Thumb, 1.0));
    match texture {
        Some(texture) => paint_cover(&painter, &texture, picture, 8.0),
        None => {
            painter.text(picture.center(), Align2::CENTER_CENTER, icon::FILM_STRIP, FontId::proportional(28.0), WEAK);
        }
    }
    let border = if r.hovered() || r.has_focus() { ACCENT } else if open { theme::TEXT } else { theme::LINE };
    painter.rect_stroke(picture, 8.0, Stroke::new(if open { 2.0 } else { 1.5 }, border), StrokeKind::Inside);
    let below = Rect::from_min_max(picture.left_bottom() + vec2(2.0, 6.0), rect.max);
    // Room at the right for the menu.
    let place = |rect| UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::LEFT));
    {
        let ui = &mut ui.new_child(place(below.with_max_x(below.right() - 30.0)));
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add(Label::new(RichText::new(super::words::in_order(&film.name)).size(15.0)).truncate());
        let about = if open { "open now".to_owned() } else { ago(film.changed) };
        ui.add(Label::new(RichText::new(format!("{}, {about}", count(film.pictures, "exposure", "exposures"))).color(WEAK)).truncate());
    }
    let corner = Rect::from_min_size(below.right_top() - vec2(28.0, 0.0), vec2(26.0, 24.0));
    {
        let ui = &mut ui.new_child(place(corner));
        let menu = ui.menu_button(icon::DOTS_THREE, |ui| {
            if ui.button("Show the folder").clicked() {
                reveal(&film.path);
            }
            let trash = ui.add_enabled(!open, Button::new(format!("{}  Move to the Trash…", icon::TRASH)));
            if trash.on_disabled_hover_text("Open another project first").clicked() {
                ui.data_mut(|d| d.insert_temp(to_trash(), film.path.clone()));
            }
        });
        menu.response.accessible_name(format!("More about {}", film.name));
    }
    let r = r.on_hover_text(format!("{}\n{:.1} seconds", film.name, film.seconds));
    if !r.clicked() {
        return false;
    }
    if film.path != engine.dir {
        out.push(Action::OpenProject { path: film.path.clone() });
    }
    true
}
