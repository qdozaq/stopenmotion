//! Dialogs: export, adding a reference, settings, rename; and the system's file pickers.

use super::theme::{ACCENT, LIVE, WEAK, primary_button};
use super::cameras::Connect;
use super::films::{self, Wish};
use super::keys::{self, Assign};
use super::encoding;
use crate::images::{Images, Size};
use super::inspector::{megabytes, speech_download, speech_model};
use super::{Actions, reveal};
use crate::action::{Action, Dialog, UiState};
use crate::engine::{Engine, count, is_link};
use crate::files;
use crate::settings::{Start, home};
use crate::shortcuts::Command;
use eframe::egui::{self, Align, Context, DragValue, Id, Key, Layout, Modal, ModalResponse, RichText, Ui, vec2};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};
use stopenmotion_core::project::{ratio, shape_of};
use stopenmotion_core::{Overlay, Project, Slot};
use stopenmotion_media::{Format, find_tool};

/// What gets a name.
enum Named {
    Project,
    Angle(u64),
    Layout,
}

#[derive(Default)]
pub struct Dialogs {
    open: Option<Dialog>,
    export: Export,
    reference: Reference,
    cameras: Connect,
    /// The angle to rename, or None for the project, and the new name.
    rename: Option<(Named, String)>,
    /// Of the film about to be begun.
    new_name: Option<String>,
    /// Whether it gets the settings of this one.
    alike: bool,
    /// The key that is being chosen.
    assign: Option<Assign>,
    /// Typed on the page of shortcuts to find some.
    find_key: String,
    /// Files dropped on the window, for the reference dialog about to open.
    offered: Vec<PathBuf>,
}

struct Export {
    format: Format,
    folder: PathBuf,
    name: String,
    /// First and last, counted from 1 as shown.
    range: [usize; 2],
    /// Of the shorter side; 0 = as the pictures are. None until it is chosen.
    size: Option<u32>,
    /// GIFs get large quickly, so they have one of their own.
    gif_size: Option<u32>,
    /// The film that the name and sizes are for.
    film: (u64, String),
    /// None for all of them, a file each.
    angle: Option<u64>,
    /// The film, with all that is in it.
    film_too: bool,
    /// What gets a file of its own as well: layers, by their first clip, and 0 for the captured frames.
    alone: std::collections::BTreeSet<u64>,
    /// See [`Action::Export`].
    background: Option<[u8; 3]>,
    sound: bool,
    times: usize,
    /// If another than the film has.
    shape: Option<[u32; 2]>,
    /// Whether the settings that few people need are open.
    more: bool,
}

impl Default for Export {
    fn default() -> Self {
        Export { format: Format::Mp4, folder: PathBuf::new(), name: String::new(), range: [1, 1], size: None, gif_size: None, film: (0, String::new()), angle: None, film_too: true, alone: Default::default(), background: None, sound: true, times: 1, shape: None, more: false }
    }
}

struct Reference {
    /// Files and folders picked or dropped.
    chosen: Vec<PathBuf>,
    typed: String,
    only_sound: bool,
    start: f64,
    limited: bool,
    duration: f64,
    /// Start with the film rather than at the playhead.
    from_first: bool,
    /// Whether to look for words; None until that is asked.
    words: Option<bool>,
}

impl Default for Reference {
    fn default() -> Self {
        Reference {
            chosen: Vec::new(),
            typed: String::new(),
            only_sound: false,
            start: 0.0,
            limited: true,
            duration: 60.0,
            from_first: false,
            words: None,
        }
    }
}

impl Reference {
    /// Behind the last picture is seldom where the first sound belongs.
    fn new(engine: &Engine) -> Reference {
        let first = engine.project.overlays.is_empty() && engine.slot() == Slot::Live;
        Reference { from_first: first, ..Default::default() }
    }

    fn add(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if !self.chosen.contains(&path) {
                self.chosen.push(path);
            }
        }
    }

    /// Everything to import: what was picked, and the path or links in the text field.
    fn sources(&self) -> Vec<String> {
        let typed = self.typed.trim();
        let links: Vec<&str> = typed.split_whitespace().collect();
        let typed = if links.iter().all(|l| is_link(l)) { links } else { vec![typed] };
        let chosen = self.chosen.iter().map(|p| p.to_string_lossy().into_owned());
        chosen.chain(typed.into_iter().map(str::to_owned)).collect()
    }
}

impl Export {
    /// Where an angle goes, which is part of the name where there are several. So is the layer, if it is only that.
    fn out(&self, project: &Project, angle: u64, layer: Option<&str>) -> PathBuf {
        let mut name = self.name.clone();
        if let Some([w, h]) = self.shape.map(ratio) {
            // Several shapes of one film are told apart by their names.
            name += &format!(" {w}x{h}");
        }
        if !project.angles.is_empty() {
            name += &format!(" - {}", project.angle_name(angle));
            // Angles can have the same name.
            let same = project.angle_ids().take_while(|a| *a != angle).filter(|a| project.angle_name(*a) == project.angle_name(angle));
            match same.count() {
                0 => {}
                n => name += &format!(" ({})", n + 1),
            }
        }
        if let Some(layer) = layer {
            name += &format!(" - {layer}");
        }
        let name = files::safe_name(&name);
        // Always a new file or folder: someone may be glad of the old one.
        let ending = if self.format.is_video() { format!(".{}", self.format.extension()) } else { String::new() };
        files::free_name(&self.folder, &name, &ending)
    }
}

/// The layers that are in the film from an angle, each by its first clip, from the front to the back.
fn layers_of(project: &Project, angle: u64) -> impl Iterator<Item = &Overlay> {
    let mut row = None;
    let layers = project.front_first().into_iter().filter(move |o| o.in_film() && o.visible && !o.is_sound() && o.angle == angle);
    layers.filter(move |o| row.replace(o.row) != Some(o.row))
}

/// How many frames the longest thing has that can be exported.
fn longest(engine: &Engine) -> usize {
    engine.project.angle_ids().map(|a| engine.export_length(None, a)).max().unwrap_or(0)
}

impl Dialogs {
    pub fn show(&mut self, ctx: &Context, engine: &Engine, images: &mut Images, headless: bool, out: &mut Actions) {
        let open = engine.ui.dialog;
        if matches!(open, Some(Dialog::ImportOverlay)) && !self.offered.is_empty() {
            if self.open != open {
                self.reference = Reference::new(engine);
            }
            self.reference.add(std::mem::take(&mut self.offered));
            self.open = open;
        }
        if open != self.open {
            self.open = open;
            self.assign = None;
            self.find_key.clear();
            match open {
                Some(Dialog::Export) => self.prepare_export(engine),
                Some(Dialog::ImportOverlay) => self.reference = Reference::new(engine),
                Some(Dialog::Cameras) => self.cameras = Connect::default(),
                Some(Dialog::Films) => {
                    ctx.data_mut(|d| d.remove::<PathBuf>(films::to_trash()));
                    out.push(Action::ListFilms);
                }
                Some(Dialog::TakenOut) => out.push(Action::ListTakenOut),
                Some(Dialog::NewFilm) => {
                    self.alike = false;
                    let free = files::free_path(&engine.places.projects, "Untitled");
                    self.new_name = Some(free.file_name().unwrap_or_default().to_string_lossy().into_owned());
                }
                _ => {}
            }
        }
        let mut close = false;
        if let Some(dialog) = open {
            let shown = modal(ctx, ("dialog", dialog as u8), |ui| {
                let shelf = (ctx.content_rect().width() - 90.0).min(1050.0);
                ui.set_width(match dialog {
                    Dialog::Films | Dialog::TakenOut => shelf,
                    Dialog::Keys => 780.0_f32.min(ctx.content_rect().width() - 60.0),
                    _ => 430.0,
                });
                match dialog {
                    Dialog::Films => match films::show(ui, engine, images, out) {
                        None => false,
                        Some(Wish::Close) => true,
                        Some(Wish::New) => {
                            out.push(Action::Ui { ui: UiState { dialog: Some(Dialog::NewFilm), ..engine.ui.clone() } });
                            false
                        }
                        Some(Wish::Browse) => {
                            self.pick_project(headless, out);
                            true
                        }
                    },
                    Dialog::Keys => keys::show(ui, engine, &mut self.assign, &mut self.find_key, out),
                    Dialog::TakenOut => taken_out(ui, engine, images, out),
                    Dialog::NewFilm => self.new_film(ui, engine, out),
                    Dialog::Export => self.export(ui, engine, images, headless, out),
                    Dialog::ImportOverlay => self.reference(ui, engine, headless, out),
                    Dialog::Cameras => self.cameras.show(ui, engine, out),
                    Dialog::Settings => {
                        // Taller than the smallest window.
                        let most = ctx.content_rect().height() - 130.0;
                        let area = egui::ScrollArea::vertical().max_height(most).min_scrolled_height(most).auto_shrink([false, true]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
                        area.show(ui, |ui| self.settings(ui, engine, out));
                        done(ui)
                    }
                }
            });
            close = shown.inner || (shown.should_close() && self.assign.is_none());
        }
        if close {
            out.push(Action::Ui { ui: UiState { dialog: None, ..engine.ui.clone() } });
        }
        self.show_rename(ctx, out);
    }

    /// Asks for a name first: a shelf of films called Untitled helps nobody. Enter is enough.
    fn new_film(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) -> bool {
        let name = self.new_name.get_or_insert_default();
        ui.heading("New project");
        ui.weak(format!("{} is saved.", engine.project.name));
        ui.add_space(6.0);
        ui.label("Name");
        let entered = name_box(ui, name, "Project name");
        let (this, new) = (Start::like(&engine.project), engine.settings.start.clone());
        if this != new.unwrap_or_else(|| Start::like(&Project::default())) {
            ui.checkbox(&mut self.alike, format!("Copy settings from this project ({})", this.describe()));
        }
        let go = if entered { Some(true) } else { buttons(ui, "Create", !name.trim().is_empty()) };
        if go == Some(true) {
            out.push(Action::NewProject { path: None, name: Some(name.clone()), alike: self.alike });
        }
        go.is_some()
    }

    fn prepare_export(&mut self, engine: &Engine) {
        let e = &mut self.export;
        if e.folder.as_os_str().is_empty() {
            let movies = home().join(if cfg!(target_os = "macos") { "Movies" } else { "Videos" });
            e.folder = if movies.is_dir() { movies } else { home() };
        }
        // A name that was typed is kept until another film is open, or this one is called differently.
        let film = (engine.epoch, engine.project.name.clone());
        if e.film != film {
            e.name = film.1.clone();
            (e.film, e.size, e.gif_size, e.times, e.shape) = (film, None, None, 1, None);
            (e.film_too, e.background) = (true, None);
            e.alone.clear();
        }
        // Always the whole film: a range is easily set by accident, and easily forgotten.
        e.range = [1, longest(engine).max(1)];
    }

    /// Returns true to close.
    fn export(&mut self, ui: &mut Ui, engine: &Engine, images: &mut Images, headless: bool, out: &mut Actions) -> bool {
        let e = &mut self.export;
        // The film as it will be in this file.
        let mut project = engine.project.clone();
        project.shape = e.shape.or(project.shape);
        let project = &project;
        let n = longest(engine);
        e.range = e.range.map(|at| at.clamp(1, n.max(1)));
        // It may have been removed since.
        e.angle = e.angle.filter(|a| project.has_angle(*a));
        let angles: Vec<u64> =
            project.angle_ids().filter(|a| e.angle.unwrap_or(*a) == *a && (project.has_pictures(*a) || layers_of(project, *a).next().is_some())).collect();
        let layers: Vec<&Overlay> = angles.iter().flat_map(|a| layers_of(project, *a)).collect();
        // What is to be exported: a layer or the whole film, and from which angle.
        let outputs: Vec<(Option<u64>, u64)> = if layers.is_empty() {
            angles.iter().map(|a| (None, *a)).collect()
        } else {
            let film = angles.iter().filter(|_| e.film_too).map(|a| (None, *a));
            let frames = angles.iter().filter(|a| e.alone.contains(&0) && project.has_pictures(**a)).map(|a| (Some(0), *a));
            film.chain(frames).chain(layers.iter().filter(|o| e.alone.contains(&o.id)).map(|o| (Some(o.id), o.angle))).collect()
        };
        let gif = e.format == Format::Gif;
        let size = if gif { e.gif_size } else { e.size }.unwrap_or_else(|| default_size(project, &angles, gif));
        ui.heading("Export");
        ui.add_space(6.0);
        let was = engine.settings.encoding(e.format);
        let mut encoding = was.clone();
        let heard = e.sound && e.format.has_sound() && engine.has_sound();
        // What follows it has to stay in the window. How high that is, is known from the last time.
        let below = Id::unique("below the export settings");
        let rest = ui.data(|d| d.get_temp::<f32>(below)).unwrap_or(130.0);
        let most = (ui.ctx().content_rect().height() - rest - 110.0).max(150.0);
        let area = egui::ScrollArea::vertical().max_height(most).min_scrolled_height(most).auto_shrink([false, true]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
        area.show(ui, |ui| egui::Grid::new("export").num_columns(2).spacing(vec2(14.0, 10.0)).show(ui, |ui| {
            ui.label("Format");
            egui::ComboBox::from_id_salt("format").width(270.0).selected_text(describe(e.format)).show_ui(ui, |ui| {
                for format in [Format::Mp4, Format::Gif, Format::Mov] {
                    ui.selectable_value(&mut e.format, format, describe(format));
                }
                ui.separator();
                for format in Format::ALL.into_iter().filter(|f| !f.is_video()) {
                    ui.selectable_value(&mut e.format, format, describe(format));
                }
            }).response.accessible_name("Format");
            ui.end_row();
            encoding::main(ui, e.format, &mut encoding);

            if !project.angles.is_empty() {
                ui.label("Angle");
                let name = |angle: Option<u64>| angle.map_or("All, one file each", |a| project.angle_name(a));
                egui::ComboBox::from_id_salt("angle").width(270.0).selected_text(name(e.angle)).show_ui(ui, |ui| {
                    for angle in std::iter::once(None).chain(project.angle_ids().map(Some)) {
                        ui.selectable_value(&mut e.angle, angle, name(angle));
                    }
                }).response.accessible_name("Angle");
                ui.end_row();
            }

            if !layers.is_empty() {
                ui.label("Export");
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.checkbox(&mut e.film_too, "Film").on_hover_text("The captured frames with all exported layers over them, in the order of the timeline");
                    let mut alone = |ui: &mut Ui, id: u64, name: &str, tip: &str| {
                        let mut on = e.alone.contains(&id);
                        let short: String = if name.chars().count() > 38 { name.chars().take(36).chain(['…']).collect() } else { name.to_owned() };
                        if ui.checkbox(&mut on, short).on_hover_text(tip).changed() {
                            if on { e.alone.insert(id) } else { e.alone.remove(&id) };
                        }
                    };
                    if project.frames.iter().any(|f| !f.pictures().is_empty()) {
                        alone(ui, 0, "Captured frames only", "Without any layer, in a file of its own");
                    }
                    for layer in &layers {
                        alone(ui, layer.id, &format!("{} only", layer.name), "This layer alone, in a file of its own, as long as the film");
                    }
                });
                ui.end_row();
            }
            let bare = |(layer, angle): &(Option<u64>, u64)| layer.is_some_and(|id| id != 0) || layer.is_none() && (!project.has_pictures(*angle) || engine.export_length(None, *angle) > project.frames.len());
            if outputs.iter().any(bare) {
                ui.label("Background");
                let clear = encoding.can_be_transparent(e.format);
                let name = |color: Option<[u8; 3]>| match color {
                    None if clear => "Transparent",
                    Some([255, ..]) => "White",
                    _ => "Black",
                };
                let options = if clear { &[None, Some([0; 3]), Some([255; 3])][..] } else { &[None, Some([255; 3])][..] };
                if !clear && e.background == Some([0; 3]) {
                    e.background = None;
                }
                egui::ComboBox::from_id_salt("background").width(270.0).selected_text(name(e.background)).show_ui(ui, |ui| {
                    for option in options {
                        ui.selectable_value(&mut e.background, *option, name(*option));
                    }
                }).response.on_hover_text("Behind layers where there is no captured frame. It can be transparent in PNG, TIFF, WebP, and MOV with ProRes 4444.").accessible_name("Background");
                ui.end_row();
            }

            ui.label("Aspect ratio");
            // For this file: the film keeps its own.
            let mut shape = e.shape.or(project.shape);
            let source = project.size_of(angles.first().copied().unwrap_or(project.view));
            shape_box(ui, "export", &mut shape, source, 270.0, engine.project.shape.is_none());
            if has_own_shape(ui.ctx(), "export", shape) {
                ui.end_row();
                ui.label("");
                ui.horizontal(|ui| own_shape(ui, "export", &mut shape));
            }
            e.shape = shape.filter(|_| shape != engine.project.shape);
            ui.end_row();

            ui.label("Size");
            let mut chosen = size;
            egui::ComboBox::from_id_salt("size").width(270.0).selected_text(describe_size(project, &angles, size)).show_ui(ui, |ui| {
                for option in [0, 2160, 1080, 720, 480, 360] {
                    ui.selectable_value(&mut chosen, option, describe_size(project, &angles, option));
                }
            }).response.accessible_name("Size");
            if chosen != size {
                *(if gif { &mut e.gif_size } else { &mut e.size }) = Some(chosen);
            }
            ui.end_row();

            if engine.has_sound() {
                ui.label("Audio");
                let add = egui::Checkbox::new(&mut e.sound, "Include audio");
                ui.add_enabled(e.format.has_sound(), add).on_disabled_hover_text("Only MP4 and MOV carry audio");
                ui.end_row();
            }

            ui.label("Name");
            let shown = egui::TextEdit::singleline(&mut e.name).desired_width(270.0).show(ui);
            let field = shown.response.response.accessible_name("File name");
            if field.gained_focus() {
                select_all(ui, shown.state, field.id, &e.name);
            }
            ui.end_row();

            ui.label("Folder");
            ui.horizontal(|ui| {
                if ui.button("Choose…").clicked()
                    && let Some(folder) = pick(headless, |d| d.set_directory(&e.folder).pick_folder())
                {
                    e.folder = folder;
                }
                ui.add(egui::Label::new(RichText::new(short(&e.folder)).color(WEAK)).truncate());
            });
            ui.end_row();

            let arrow = if e.more { icon::CARET_DOWN } else { icon::CARET_RIGHT };
            let button = egui::Button::new(RichText::new(format!("{arrow}  Advanced")).color(WEAK)).frame(false);
            if ui.add(button).accessible_name("Advanced export settings").clicked() {
                e.more = !e.more;
                if e.more {
                    // With what has just come under it.
                    let room = egui::Rect::from_min_size(ui.cursor().min, vec2(1.0, 170.0));
                    ui.scroll_to_rect_animation(room, None, egui::style::ScrollAnimation::none());
                }
            }
            ui.end_row();
            if !e.more {
                return;
            }
            encoding::advanced(ui, e.format, heard, &mut encoding);

            ui.label("Frames");
            ui.horizontal(|ui| {
                let [a, b] = &mut e.range;
                ui.add(DragValue::new(a).range(1..=n.max(1)).speed(0.2)).accessible_name("First frame");
                ui.label("to");
                ui.add(DragValue::new(b).range(1..=n.max(1)).speed(0.2)).accessible_name("Last frame");
                if [*a, *b] != [1, n] {
                    if ui.button("All").clicked() {
                        e.range = [1, n];
                    }
                } else if let Some([a, b]) = project.range
                    && ui.button(format!("In to out: {} to {}", a + 1, b + 1)).on_hover_text("The in and out points of the timeline").clicked()
                {
                    e.range = [a + 1, b + 1];
                }
            });
            ui.end_row();

            if e.format.is_video() {
                ui.label("Loops");
                ui.horizontal(|ui| {
                    ui.add(DragValue::new(&mut e.times).range(1..=100).speed(0.05).suffix(" ×"))
                        .on_hover_text("Repeats the film within the file")
                        .accessible_name("Loops");
                });
                ui.end_row();
            }
        }));
        let end = ui.cursor().top();
        if encoding != was {
            out.push(Action::SetEncoding { format: e.format, encoding: encoding.clone() });
        }

        if project.shape.is_some() {
            glimpses(ui, engine, project, images);
        }
        let [a, b] = e.range;
        // Layers can have the same name.
        let name = |id: u64| project.overlay(id).map_or("Captured frames", |o| &o.name);
        let paths: Vec<PathBuf> = outputs.iter().enumerate().map(|(i, (layer, angle))| {
            let Some(id) = *layer else { return e.out(project, *angle, None) };
            let same = outputs[..i].iter().filter(|o| o.0.is_some_and(|other| other != id && name(other).to_lowercase() == name(id).to_lowercase()) && o.1 == *angle).count();
            let label = if same == 0 { name(id).to_owned() } else { format!("{} {}", name(id), same + 1) };
            e.out(project, *angle, Some(&label))
        }).collect();
        ui.add_space(4.0);
        let mut problem = None;
        if a > b {
            problem = Some("The first frame is after the last".to_owned());
        } else if angles.is_empty() {
            problem = Some("This angle has no frames".to_owned());
        } else if outputs.is_empty() {
            problem = Some("Nothing is selected to export".to_owned());
        } else if let Some((layer, _)) = outputs.iter().find(|(layer, angle)| engine.export_length(*layer, *angle) < a) {
            problem = Some(format!("{} ends before frame {a}", layer.map_or("The film", name)));
        } else if e.format.is_video() && find_tool("ffmpeg").is_none() {
            problem = Some("Video export needs ffmpeg. Install it with: brew install ffmpeg".to_owned());
        }
        if let Some(problem) = &problem {
            ui.colored_label(LIVE, problem);
        } else {
            let times = if e.format.is_video() { e.times } else { 1 };
            let frames = (b - a + 1) * times;
            let length = frames as f64 / engine.project.fps;
            let bytes: Option<f64> = outputs.iter().map(|(_, a)| {
                let [w, h] = sized(project, *a, size);
                encoding.bytes(e.format, (w, h), engine.project.fps, frames, heard)
            }).sum();
            let about = bytes.map_or(String::new(), |b| if b < 1e6 { ", under 1 MB".into() } else { format!(", about {}", megabytes(b as u64)) });
            ui.label(format!("{length:.1} seconds, {} at {} fps{about}", count(frames, "frame", "frames"), engine.project.fps));
            if b - a + 1 < n {
                ui.colored_label(ACCENT, format!("Partial export: the film has {n} frames"));
            }
            let over = engine.sound_cut_off();
            if e.sound && e.format.has_sound() && over > 0.25 && b == n {
                ui.colored_label(ACCENT, format!("Audio runs {over:.1} s past the last frame and is cut there."));
            }
            let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let into = match (e.format.is_video(), paths.len()) {
                (true, _) => "Saves as",
                (false, 1) => "Saves in a new folder,",
                (false, _) => "Saves in new folders:",
            };
            ui.weak(format!("{into} {}", paths.iter().map(name).collect::<Vec<_>>().join(", ")));
            if e.sound && e.format.has_sound() && engine.sound_unheard() {
                ui.colored_label(ACCENT, "An audio clip starts after the last frame and is not exported.");
            }
            let gap = |i: usize| angles.iter().any(|a| project.frames[i].picture(*a).is_none());
            let gaps = (a - 1..b.min(project.frames.len())).filter(|i| gap(*i)).count();
            if gaps > 0 {
                let missing = count(gaps, "frame lacks", "frames lack");
                ui.weak(format!("{missing} an angle. The previous frame is held there, so all angles stay in sync."));
            }
        }
        let go = buttons(ui, "Export", problem.is_none());
        let now = ui.cursor().top() - end;
        if (now - rest).abs() > 1.0 {
            ui.data_mut(|d| d.insert_temp(below, now));
            ui.ctx().request_repaint();
        }
        if go == Some(true) {
            for ((layer, angle), path) in outputs.iter().copied().zip(paths) {
                let size = (size > 0).then(|| sized(project, angle, size));
                let last = b.min(engine.export_length(layer, angle));
                let range = Some([a - 1, last - 1]);
                out.push(Action::Export { format: e.format, out: path, encoding: None, range, size, angle: Some(angle), sound: e.sound && layer.is_none(), shape: e.shape, layer, background: e.background, times: e.times });
            }
        }
        go.is_some()
    }

    /// Adds something to animate along with: videos, pictures or sounds.
    fn reference(&mut self, ui: &mut Ui, engine: &Engine, headless: bool, out: &mut Actions) -> bool {
        let r = &mut self.reference;
        ui.heading("Add layers");
        ui.weak("Video, images or audio. Audio is exported with the film; the others are references until you export them.");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Choose files…").clicked() {
                let types: Vec<&str> = files::VIDEOS.iter().chain(files::IMAGES).chain(files::SOUNDS).copied().collect();
                r.add(pick(headless, |d| d.add_filter("Video, images and audio", &types).pick_files()).unwrap_or_default());
            }
            if ui.button("Image sequence folders…").clicked() {
                r.add(pick(headless, |d| d.pick_folders()).unwrap_or_default());
            }
        });
        if !r.chosen.is_empty() {
            let mut unwanted = None;
            egui::ScrollArea::vertical().max_height(150.0).min_scrolled_height(150.0).show(ui, |ui| {
                for (i, path) in r.chosen.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        let close = egui::Button::new(icon::X).frame(false);
                        if ui.add(close).accessible_name(format!("Remove {name}")).clicked() {
                            unwanted = Some(i);
                        }
                        ui.add(egui::Label::new(name).truncate()).on_hover_text(short(path));
                    });
                }
            });
            if let Some(i) = unwanted {
                r.chosen.remove(i);
            }
        }
        let field = egui::TextEdit::singleline(&mut r.typed)
            .hint_text("or paste YouTube links, separated by spaces")
            .desired_width(f32::INFINITY);
        let field = ui.add(field).accessible_name("File or link");
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

        let sources = r.sources();
        let still = |source: &String| files::is_image(Path::new(source)) || Path::new(source).is_dir();
        let sound = |source: &String| files::is_sound(Path::new(source)) && !is_link(source);
        let any_video = !sources.is_empty() && !sources.iter().all(|s| still(s) || sound(s));
        if any_video {
            ui.horizontal(|ui| {
                ui.label("In point");
                ui.add(DragValue::new(&mut r.start).range(0.0..=86_400.0).speed(0.1).max_decimals(2).suffix(" s"))
                    .on_hover_text("Where to start in the source. Applies to every clip added.")
                    .accessible_name("Clip start");
                ui.add_space(10.0);
                ui.checkbox(&mut r.limited, "max. length");
                let length = DragValue::new(&mut r.duration).range(0.1..=86_400.0).speed(0.1).max_decimals(2).suffix(" s");
                ui.add_enabled(r.limited, length)
                    .on_hover_text("Length to import. You can trim it further on the timeline.")
                    .accessible_name("Clip length");
            });
            ui.weak("Clips are stored in the project as frames, so import only what you need.");
            ui.checkbox(&mut r.only_sound, "Audio only").on_hover_text("Imports the audio track without the video");
        }
        if (sources.iter().any(sound) || (any_video && r.only_sound)) && engine.settings.speech_model != "none" {
            let download = speech_download(engine);
            // Nobody should start a large download without meaning to.
            let words = r.words.get_or_insert(download.is_none());
            ui.checkbox(words, "Transcribe for lip sync");
            ui.weak(match download {
                Some(download) => format!("Runs locally. {download}"),
                None => "Runs locally.".to_owned(),
            });
        }
        let missing = if sources.iter().any(|s| is_link(s)) && find_tool("yt-dlp").is_none() {
            Some("Links need yt-dlp. Install it with: brew install yt-dlp")
        } else if !sources.iter().all(still) && find_tool("ffmpeg").is_none() {
            Some("Video and audio need ffmpeg. Install it with: brew install ffmpeg")
        } else {
            None
        };
        if let Some(missing) = missing {
            ui.colored_label(LIVE, missing);
        } else {
            let here = engine.project.time_of(engine.slot());
            ui.horizontal(|ui| {
                ui.label("Start at");
                ui.radio_value(&mut r.from_first, true, "frame 1");
                let there = match engine.slot() {
                    Slot::Live => "capture position".to_owned(),
                    _ => format!("playhead, frame {}", here + 1),
                };
                ui.radio_value(&mut r.from_first, false, there);
            });
        }
        let ready = missing.is_none() && !sources.is_empty();
        let add = if sources.len() > 1 { format!("Add {}", sources.len()) } else { "Add".into() };
        let go = buttons(ui, &add, ready).or((entered && ready).then_some(true));
        if go == Some(true) {
            for source in sources {
                let whole = still(&source) || sound(&source);
                let duration = (r.limited && !whole).then_some(r.duration);
                let start = if whole { 0.0 } else { r.start };
                let sound = !still(&source) && (r.only_sound || sound(&source));
                let at = r.from_first.then_some(0);
                let words = r.words.unwrap_or(false);
                out.push(Action::ImportOverlay { source, sound, words, start, duration, at });
            }
        }
        go.is_some()
    }

    fn settings(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) {
        ui.heading("Settings");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Capture key");
            keys::binding(ui, engine, Command::Capture, 0, &mut self.assign);
        });
        keys::question(ui, engine, Command::Capture, &mut self.assign, out);
        let mut click = engine.settings.click;
        if ui.checkbox(&mut click, "Capture sound").on_hover_text("A click on capture, two low tones if it failed").changed() {
            out.push(Action::SetClick { on: click });
        }
        let mut watch = engine.settings.watch;
        let tip = "Compares the live view with the last captured frame";
        if ui.checkbox(&mut watch, "Warn about camera movement and light changes").on_hover_text(tip).changed() {
            out.push(Action::SetWatch { on: watch });
        }
        if ui.button(format!("{}  Keyboard shortcuts…", icon::KEYBOARD)).accessible_name("Keyboard shortcuts").clicked() {
            out.push(Action::Ui { ui: UiState { dialog: Some(Dialog::Keys), ..engine.ui.clone() } });
        }
        ui.add_space(8.0);
        ui.strong("Kiosk mode");
        ui.weak("Viewer and four large buttons, for exhibits and workshops. Hold the lock for two seconds to exit.");
        let simple = Action::Ui { ui: UiState { simple: true, big: false, dialog: None, ..engine.ui.clone() } };
        ui.horizontal(|ui| {
            if ui.button("Start with a new project").accessible_name("Start kiosk mode with a new project").clicked() {
                out.extend([Action::NewProject { path: None, name: Some("Film 1".into()), alike: false }, simple.clone()]);
            }
            if engine.project.picture_count() > 0 && ui.button("Start with this project").accessible_name("Start kiosk mode with this project").clicked() {
                out.push(simple);
            }
        });
        ui.add_space(8.0);
        ui.strong("Interface scale");
        ui.horizontal(|ui| {
            for (scale, name) in [(1.0, "100%"), (1.2, "120%"), (1.4, "140%"), (1.7, "170%")] {
                let chosen = (engine.settings.scale - scale).abs() < 0.01;
                if ui.add(egui::Button::selectable(chosen, name).min_size(vec2(70.0, 26.0))).clicked() {
                    out.push(Action::SetScale { scale });
                }
            }
        });
        ui.add_space(8.0);
        ui.strong("Transcription");
        speech_model(ui, engine, 300.0, out);
        ui.weak(speech_download(engine).unwrap_or_else(|| "Runs locally.".into()));
        ui.add_space(8.0);
        ui.strong("Folders");
        for (name, path) in [("Projects", &engine.places.projects), ("Settings and logs", &engine.places.data)] {
            ui.horizontal(|ui| {
                ui.label(name);
                ui.weak(short(path));
                if path.exists() && ui.button("Show").clicked() {
                    reveal(path);
                }
            });
        }
        ui.add_space(8.0);
        ui.strong("Project defaults");
        ui.horizontal(|ui| {
            let now = engine.settings.start.clone().unwrap_or_else(|| Start::like(&Project::default()));
            ui.label(now.describe());
            if now != Start::like(&engine.project) && ui.button("Use this project's").on_hover_text("Frame rate, exposure, aspect ratio and onion skinning").clicked() {
                out.push(Action::SetStart { like_this: true });
            }
            if engine.settings.start.is_some() && ui.button("Reset").clicked() {
                out.push(Action::SetStart { like_this: false });
            }
        });
        ui.add_space(8.0);
        ui.strong("Agents and scripts");
        let mut agents = engine.settings.agents;
        let tip = "Lets AI agents (MCP) and the stopenmotion command do everything in this app, look through the camera and read and write \
                   files. Only programs of your user account can reach it.";
        if ui.checkbox(&mut agents, "Allow control by agents and scripts").on_hover_text(tip).changed() {
            out.push(Action::AllowAgents { on: agents });
        }
        if agents && let Ok(program) = std::env::current_exe() {
            ui.horizontal(|ui| {
                ui.label("Copy");
                let program = format!("\"{}\"", program.display());
                for (name, text) in [("Claude Code setup", format!("claude mcp add --scope user stopenmotion -- {program} mcp")), ("Command line", format!("{program} help"))] {
                    if ui.button(name).on_hover_text(&text).accessible_name(format!("Copy {name}")).clicked() {
                        ui.ctx().copy_text(text);
                    }
                }
            });
        }
        ui.add_space(8.0);
        super::updates::settings(ui, engine, out);
        ui.add_space(8.0);
        let mut tools = engine.ui.dev_tools;
        if ui.checkbox(&mut tools, "Developer tools").on_hover_text("Event log, state and simulated projects").changed() {
            out.push(Action::Ui { ui: UiState { dev_tools: tools, ..engine.ui.clone() } });
        }
    }

    pub fn offer(&mut self, files: Vec<PathBuf>) {
        self.offered = files;
    }

    /// While a key is being chosen, takes the next one pressed. True when it is in charge of the keys.
    pub fn assign_key(&mut self, ctx: &Context, engine: &Engine, out: &mut Actions) -> bool {
        keys::take(ctx, engine, &mut self.assign, out)
    }

    // ---- Rename ----

    pub fn rename(&mut self, name: &str) {
        self.rename = Some((Named::Project, name.to_owned()));
    }
    pub fn rename_angle(&mut self, angle: u64, name: &str) {
        self.rename = Some((Named::Angle(angle), name.to_owned()));
    }
    pub fn name_layout(&mut self, name: &str) {
        self.rename = Some((Named::Layout, name.to_owned()));
    }
    pub fn renaming(&self) -> bool {
        self.rename.is_some()
    }

    fn show_rename(&mut self, ctx: &Context, out: &mut Actions) {
        let Some((what, name)) = &mut self.rename else { return };
        let (title, label, go) = match what {
            Named::Angle(_) => ("Rename angle", "Angle name", "Rename"),
            Named::Project => ("Rename project", "Project name", "Rename"),
            Named::Layout => ("Save layout", "Layout name", "Save"),
        };
        let shown = modal(ctx, "rename", |ui| {
            ui.set_width(320.0);
            ui.heading(title);
            let entered = name_box(ui, name, label);
            if entered { Some(true) } else { buttons(ui, go, !name.trim().is_empty()) }
        });
        match shown.inner {
            Some(true) => out.push(match what {
                Named::Angle(angle) => Action::RenameAngle { angle: *angle, name: name.clone() },
                Named::Project => Action::Rename { name: name.clone() },
                Named::Layout => Action::SaveLayout { name: name.clone() },
            }),
            None if !shown.should_close() => return,
            _ => {}
        }
        self.rename = None;
    }

    // ---- File pickers ----

    pub fn pick_pictures(&self, headless: bool, folder: bool, out: &mut Actions) {
        let paths = if folder {
            pick(headless, |d| d.pick_folder()).map(|p| vec![p])
        } else {
            pick(headless, |d| d.add_filter("Images", files::IMAGES).pick_files())
        };
        if let Some(paths) = paths {
            out.push(Action::ImportFrames { paths });
        }
    }

    pub fn pick_project(&self, headless: bool, out: &mut Actions) {
        if let Some(path) = pick(headless, |d| d.set_title("Open a project folder").pick_folder()) {
            out.push(Action::OpenProject { path });
        }
    }

    pub fn save_as(&self, headless: bool, name: &str, out: &mut Actions) {
        if let Some(path) = pick(headless, |d| d.set_file_name(format!("{name} copy")).save_file()) {
            out.push(Action::SaveAs { path });
        }
    }
}

/// A few pictures as they will be in the file, or someone sends a film of an empty table.
fn glimpses(ui: &mut Ui, engine: &Engine, film: &Project, images: &mut Images) {
    let Some(last) = film.frames.len().checked_sub(1) else { return };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for part in 0..5 {
            let i = last * part / 4;
            // In the shape of the film, or the ends of wide ones would be missing.
            let (w, h) = film.film_size(film.view);
            let size = vec2(w as f32, h as f32) * (80.0 / w.max(h) as f32);
            let (rect, _) = ui.allocate_exact_size(vec2(80.0, size.y), egui::Sense::hover());
            let rect = egui::Rect::from_center_size(rect.center(), size);
            if let Some(texture) = engine.frame_path(i).and_then(|p| images.get(&p, Size::Thumb, 1.0)) {
                super::timeline::paint_film_thumb(ui.painter(), &texture, rect, film, film.part_at(i));
            }
        }
    });
    ui.weak("Crop preview, first to last frame. Drag the crop in the viewer to change it.");
}

/// The tin of offcuts: what was deleted or taken again is still there, also after closing the app.
fn taken_out(ui: &mut Ui, engine: &Engine, images: &mut Images, out: &mut Actions) -> bool {
    let mut chosen = false;
    ui.heading("Deleted frames");
    ui.weak("Deleted and retaken frames stay in the project. Click one to restore it at its original position.");
    ui.add_space(8.0);
    let height = (ui.ctx().content_rect().height() - 210.0).clamp(160.0, 520.0);
    egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show(ui, |ui| {
        if engine.taken_out.is_empty() {
            ui.label("None");
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            for path in &engine.taken_out {
                let (rect, r) = ui.allocate_exact_size(vec2(150.0, 84.0), egui::Sense::click());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Restore {file}")));
                ui.painter().rect_filled(rect, 6.0, egui::Color32::BLACK);
                if let Some(texture) = images.get(path, Size::Thumb, 1.0) {
                    super::canvas::paint_fitted(ui.painter(), &texture, rect, egui::Color32::WHITE);
                }
                if r.hovered() || r.has_focus() {
                    ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
                }
                let r = match path.metadata().and_then(|m| m.modified()) {
                    Ok(at) => r.on_hover_text(format!("Captured {}. Click to restore.", crate::films::ago(at))),
                    Err(_) => r,
                };
                if r.clicked() {
                    out.push(Action::PutBack { file });
                    chosen = true;
                }
            }
        });
    });
    // It goes back to where it was, and there one is taken.
    done(ui) || chosen
}

/// Runs a system dialog, except without a window, where it would wait for nobody.
fn pick<T>(headless: bool, run: impl FnOnce(rfd::FileDialog) -> Option<T>) -> Option<T> {
    if headless {
        eprintln!("file dialogs are not available in --headless; use an action with a path");
        return None;
    }
    run(rfd::FileDialog::new())
}

/// A field for a name, with all of it selected so that typing replaces it. True on Enter.
fn name_box(ui: &mut Ui, name: &mut String, label: &str) -> bool {
    let shown = egui::TextEdit::singleline(name).desired_width(f32::INFINITY).char_limit(80).show(ui);
    let field = shown.response.response.accessible_name(label);
    let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !name.trim().is_empty();
    if !field.has_focus() && !entered {
        field.request_focus();
        select_all(ui, shown.state, field.id, name);
    }
    entered
}

/// So that typing replaces what is there.
fn select_all(ui: &Ui, mut state: egui::text_edit::TextEditState, id: Id, text: &str) {
    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ui.ctx(), id);
}

/// Whether Enter was pressed and nothing else has a use for it.
fn enter(ui: &Ui) -> bool {
    // Also not when it has only just ended the typing of a number.
    let last = Id::unique("focused before");
    let focused = ui.memory(|m| m.focused().is_some());
    let before = ui.data(|d| d.get_temp::<bool>(last).unwrap_or(false));
    ui.data_mut(|d| d.insert_temp(last, focused));
    let busy = focused || before || eframe::egui::Popup::is_any_open(ui.ctx());
    !busy && ui.input(|i| i.key_pressed(Key::Enter))
}

/// Cancel and the main button. Some(true) = go, Some(false) = cancel.
fn buttons(ui: &mut Ui, go: &str, enabled: bool) -> Option<bool> {
    button_row(ui, |ui| {
        let went = primary_button(ui, go, enabled).clicked() || enabled && enter(ui);
        let cancelled = ui.add(egui::Button::new("Cancel").min_size(vec2(72.0, 28.0))).clicked();
        went.then_some(true).or(cancelled.then_some(false))
    })
}

/// The only button of a dialog that just shows something. True to close it.
pub fn done(ui: &mut Ui) -> bool {
    // Grey: leaving is not doing something.
    button_row(ui, |ui| ui.add(egui::Button::new("Close").min_size(vec2(84.0, 28.0))).clicked() || enter(ui))
}

pub fn button_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(10.0);
    let size = vec2(ui.available_width(), 30.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add).inner
}

fn modal<R>(ctx: &Context, id: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut Ui) -> R) -> ModalResponse<R> {
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(20.0);
    Modal::new(Id::unique(format!("{id:?}"))).frame(frame).show(ctx, add)
}

const SHAPES: [([u32; 2], &str); 6] = [
    ([16, 9], "16:9 widescreen"),
    ([9, 16], "9:16 vertical"),
    ([1, 1], "1:1 square"),
    ([4, 5], "4:5 portrait"),
    ([4, 3], "4:3 Academy / SD"),
    ([239, 100], "2.39:1 anamorphic scope"),
];

/// Chooses the shape of the film. For one of the user's own, `own_shape` has the fields.
/// `whole`: offer all of the picture, too. `source`: how large that is.
pub fn shape_box(ui: &mut Ui, place: &str, shape: &mut Option<[u32; 2]>, source: (u32, u32), width: f32, whole: bool) {
    let name = |shape: Option<[u32; 2]>| match shape {
        None => "Full frame".to_owned(),
        Some(s) => {
            let [w, h] = ratio(s);
            SHAPES.iter().find(|(known, _)| *known == s).map_or(format!("{w}:{h} custom"), |(_, n)| (*n).to_owned())
        }
    };
    let id = own_shape_id(place);
    let custom = own_ratio(ui.ctx(), place, *shape);
    let shown = if custom.is_some() { "Custom".to_owned() } else { name(*shape) };
    egui::ComboBox::from_id_salt("shape").width(width).selected_text(shown).show_ui(ui, |ui| {
        for option in whole.then_some(None).into_iter().chain(SHAPES.map(|(s, _)| Some(s))) {
            if ui.selectable_label(custom.is_none() && *shape == option, name(option)).clicked() {
                *shape = option;
                ui.data_mut(|d| d.remove::<Own>(id));
            }
        }
        ui.separator();
        if ui.selectable_label(custom.is_some(), "Custom…").clicked() && custom.is_none() {
            // From what there is, so that nothing jumps until something is typed.
            let start = shape.unwrap_or_else(|| {
                let (mut a, mut b) = source;
                while b > 0 {
                    (a, b) = (b, a % b);
                }
                [source.0 / a.max(1), source.1 / a.max(1)]
            });
            *shape = Some(start);
            ui.data_mut(|d| d.insert_temp(id, Own { typed: ratio(start), shape: start }));
        }
    }).response.accessible_name("Aspect ratio").on_hover_text(
        "Crops playback and export. Source frames are not changed.",
    );
}

/// What is in the fields for the user's own shape, and the last shape that could be made of it.
#[derive(Clone, Copy)]
struct Own {
    typed: [f64; 2],
    shape: [u32; 2],
}

fn own_shape_id(place: &str) -> Id {
    Id::unique(("own shape", place))
}

/// The ratio in the fields. None if the shape is one of those in the list.
fn own_ratio(ctx: &Context, place: &str, shape: Option<[u32; 2]>) -> Option<[f64; 2]> {
    let shape = shape?;
    let kept = ctx.data(|d| d.get_temp::<Own>(own_shape_id(place))).filter(|own| own.shape == shape);
    kept.map(|own| own.typed).or_else(|| (!SHAPES.iter().any(|(known, _)| *known == shape)).then(|| ratio(shape)))
}

/// Whether there are to be fields for the shape.
pub fn has_own_shape(ctx: &Context, place: &str, shape: Option<[u32; 2]>) -> bool {
    own_ratio(ctx, place, shape).is_some()
}

pub fn own_shape(ui: &mut Ui, place: &str, shape: &mut Option<[u32; 2]>) {
    let (Some(mut typed), Some(now)) = (own_ratio(ui.ctx(), place, *shape), *shape) else { return };
    let mut changed = false;
    for (i, name) in [(0, "Aspect ratio width"), (1, "Aspect ratio height")] {
        if i == 1 {
            ui.label(":");
        }
        let field = DragValue::new(&mut typed[i]).range(0.01..=99_999.0).speed(0.02).update_while_editing(false).custom_formatter(|v, _| ((v * 100.0).round() / 100.0).to_string());
        let tip = "Any ratio up to 10:1, such as 2.35 : 1, 3 : 2 or 1920 : 1080";
        changed |= ui.add(field).on_hover_text(tip).accessible_name(name).changed();
    }
    typed = typed.map(|side| (side * 100.0).round() / 100.0);
    let made = shape_of(typed);
    if made.is_none() {
        // One side may be typed before the other: the shape stays until they fit.
        ui.colored_label(ACCENT, "Max 10:1");
    }
    if changed {
        ui.data_mut(|d| d.insert_temp(own_shape_id(place), Own { typed, shape: made.unwrap_or(now) }));
        *shape = made.or(*shape);
    }
}

fn describe(format: Format) -> &'static str {
    match format {
        Format::Mp4 => "MP4",
        Format::Gif => "Animated GIF",
        Format::Mov => "MOV (QuickTime)",
        Format::Jpg => "JPEG sequence",
        Format::Png => "PNG sequence",
        Format::Tiff => "TIFF sequence",
        Format::Bmp => "BMP sequence",
        Format::Webp => "WebP sequence",
    }
}

/// The size of the film with its shorter side this long; 0 = as the pictures are.
fn sized(project: &Project, angle: u64, short: u32) -> [u32; 2] {
    let (width, height) = project.film_size(angle);
    if short == 0 {
        return [width, height];
    }
    let to = |side: u32| ((side as f64 * short as f64 / width.min(height) as f64 / 2.0).round() as u32 * 2).clamp(16, 8192);
    [to(width), to(height)]
}

fn describe_size(project: &Project, angles: &[u64], short: u32) -> String {
    let &[angle] = angles else {
        return if short == 0 { "Source size".into() } else { format!("{short} px short side") };
    };
    let [width, height] = sized(project, angle, short);
    let (own_width, _) = project.film_size(angle);
    let note = match short {
        0 => ", source size",
        _ if width > own_width => ", upscaled",
        _ => "",
    };
    format!("{width} × {height}{note}")
}

/// What suits most: as the pictures are, but not too large for players, nor too small for where
/// films of a shape are posted.
fn default_size(project: &Project, angles: &[u64], gif: bool) -> u32 {
    let sizes = || angles.iter().map(|a| project.film_size(*a));
    let short = sizes().map(|(w, h)| w.min(h)).max().unwrap_or(1080);
    let long = sizes().map(|(w, h)| w.max(h)).max().unwrap_or(1920);
    match (gif, project.shape) {
        (true, _) if short > 480 => 480,
        (true, _) => 0,
        (_, Some([w, h])) if w <= h && short < 1080 => 1080,
        _ if long > 4096 => 2160,
        _ => 0,
    }
}

fn short(path: &std::path::Path) -> String {
    match path.strip_prefix(home()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}
