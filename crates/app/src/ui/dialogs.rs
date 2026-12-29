//! Dialogs: export, adding a reference, settings, rename; and the system's file pickers.

use super::theme::{ACCENT, LIVE, WEAK, primary_button};
use super::cameras::Connect;
use super::films::{self, Wish};
use super::keys;
use crate::images::{Images, Size};
use super::inspector::{speech_download, speech_model};
use super::{Actions, reveal};
use crate::action::{Action, Dialog, UiState};
use crate::engine::{Engine, count, is_link};
use crate::files;
use crate::settings::{Start, home};
use eframe::egui::{self, Align, Context, DragValue, Event, Id, Key, Layout, Modal, ModalResponse, RichText, Ui, vec2};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};
use stopenmotion_core::{Project, Slot};
use stopenmotion_media::{Format, find_tool};

#[derive(Default)]
pub struct Dialogs {
    open: Option<Dialog>,
    export: Export,
    reference: Reference,
    cameras: Connect,
    /// The angle to rename, or None for the project, and the new name.
    rename: Option<(Option<u64>, String)>,
    /// Of the film about to be begun.
    new_name: Option<String>,
    /// Whether it gets the settings of this one.
    alike: bool,
    waiting_for_key: bool,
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
    sound: bool,
    times: usize,
    /// If another than the film has.
    shape: Option<[u32; 2]>,
    /// Whether the settings that few people need are open.
    more: bool,
}

impl Default for Export {
    fn default() -> Self {
        Export { format: Format::Mp4, folder: PathBuf::new(), name: String::new(), range: [1, 1], size: None, gif_size: None, film: (0, String::new()), angle: None, sound: true, times: 1, shape: None, more: false }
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
        let first = !engine.project.overlays.iter().any(|o| !o.is_text());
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
    /// Where an angle goes, which is part of the name where there are several.
    fn out(&self, project: &Project, angle: u64) -> PathBuf {
        let mut name = self.name.clone();
        if let Some([w, h]) = self.shape {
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
        let name = files::safe_name(&name);
        // Always a new file or folder: someone may be glad of the old one.
        let ending = if self.format.is_video() { format!(".{}", self.format.extension()) } else { String::new() };
        files::free_name(&self.folder, &name, &ending)
    }
}

impl Dialogs {
    pub fn show(&mut self, ctx: &Context, engine: &Engine, images: &mut Images, headless: bool, out: &mut Actions) {
        let open = engine.ui.dialog;
        if matches!(open, Some(Dialog::ImportOverlay | Dialog::AddSound)) && !self.offered.is_empty() {
            if self.open != open {
                self.reference = Reference::new(engine);
            }
            self.reference.add(std::mem::take(&mut self.offered));
            self.open = open;
        }
        if open != self.open {
            self.open = open;
            self.waiting_for_key = false;
            match open {
                Some(Dialog::Export) => self.prepare_export(engine),
                Some(Dialog::ImportOverlay | Dialog::AddSound) => self.reference = Reference::new(engine),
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
                    Dialog::Keys => 640.0,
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
                    Dialog::Keys => keys::show(ui, engine),
                    Dialog::TakenOut => taken_out(ui, engine, images, out),
                    Dialog::NewFilm => self.new_film(ui, engine, out),
                    Dialog::Export => self.export(ui, engine, images, headless, out),
                    Dialog::ImportOverlay => self.reference(ui, engine, headless, false, out),
                    Dialog::AddSound => self.reference(ui, engine, headless, true, out),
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
            close = shown.inner || (shown.should_close() && !self.waiting_for_key);
        }
        if close {
            out.push(Action::Ui { ui: UiState { dialog: None, ..engine.ui.clone() } });
        }
        self.show_rename(ctx, out);
    }

    /// Asks for a name first: a shelf of films called Untitled helps nobody. Enter is enough.
    fn new_film(&mut self, ui: &mut Ui, engine: &Engine, out: &mut Actions) -> bool {
        let name = self.new_name.get_or_insert_default();
        ui.heading("New film");
        ui.weak(format!("{} is saved. You find it under Films.", engine.project.shown_name()));
        ui.add_space(6.0);
        ui.label("What is it called?");
        let entered = name_box(ui, name, "Film name");
        let (this, new) = (Start::like(&engine.project), engine.settings.start.clone());
        if this != new.unwrap_or_else(|| Start::like(&Project::default())) {
            ui.checkbox(&mut self.alike, format!("Same settings as this film ({})", this.describe()));
        }
        let go = if entered { Some(true) } else { buttons(ui, "Start", !name.trim().is_empty()) };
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
        let film = (engine.epoch, engine.project.shown_name().to_owned());
        if e.film != film {
            e.name = film.1.clone();
            (e.film, e.size, e.gif_size, e.times, e.shape) = (film, None, None, 1, None);
        }
        // Always the whole film: a range is easily set by accident, and easily forgotten.
        e.range = [1, engine.project.frames.len().max(1)];
    }

    /// Returns true to close.
    fn export(&mut self, ui: &mut Ui, engine: &Engine, images: &mut Images, headless: bool, out: &mut Actions) -> bool {
        let e = &mut self.export;
        // The film as it will be in this file.
        let mut project = engine.project.clone();
        project.shape = e.shape.or(project.shape);
        let project = &project;
        let n = project.frames.len();
        e.range = e.range.map(|at| at.clamp(1, n.max(1)));
        // It may have been removed since.
        e.angle = e.angle.filter(|a| project.has_angle(*a));
        let angles: Vec<u64> =
            project.angle_ids().filter(|a| e.angle.unwrap_or(*a) == *a && project.has_pictures(*a)).collect();
        let gif = e.format == Format::Gif;
        let size = if gif { e.gif_size } else { e.size }.unwrap_or_else(|| default_size(project, &angles, gif));
        ui.heading("Export");
        ui.add_space(6.0);
        egui::Grid::new("export").num_columns(2).spacing(vec2(14.0, 10.0)).show(ui, |ui| {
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

            if !project.angles.is_empty() {
                ui.label("Angle");
                let name = |angle: Option<u64>| angle.map_or("All, each in its own file", |a| project.angle_name(a));
                egui::ComboBox::from_id_salt("angle").width(270.0).selected_text(name(e.angle)).show_ui(ui, |ui| {
                    for angle in std::iter::once(None).chain(project.angle_ids().map(Some)) {
                        ui.selectable_value(&mut e.angle, angle, name(angle));
                    }
                }).response.accessible_name("Angle");
                ui.end_row();
            }

            ui.label("Shape");
            // For this file: the film keeps its own.
            let mut shape = e.shape.or(project.shape);
            shape_box(ui, &mut shape, 270.0, engine.project.shape.is_none());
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
                ui.label("Sound");
                let add = egui::Checkbox::new(&mut e.sound, "Put the sounds in the film");
                ui.add_enabled(e.format.has_sound(), add).on_disabled_hover_text("Only MP4 and MOV videos have sound");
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
            let button = egui::Button::new(RichText::new(format!("{arrow}  More")).color(WEAK)).frame(false);
            if ui.add(button).accessible_name("More export settings").clicked() {
                e.more = !e.more;
            }
            ui.end_row();
            if !e.more {
                return;
            }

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
                    && ui.button(format!("Only {} to {}", a + 1, b + 1)).on_hover_text("The part that is set to play").clicked()
                {
                    e.range = [a + 1, b + 1];
                }
            });
            ui.end_row();

            if e.format.is_video() {
                ui.label("Repeat");
                ui.horizontal(|ui| {
                    ui.add(DragValue::new(&mut e.times).range(1..=100).speed(0.05).suffix(" ×"))
                        .on_hover_text("Goes through the film several times in one file, for places that do not loop it themselves")
                        .accessible_name("Repeat");
                });
                ui.end_row();
            }
        });

        if project.shape.is_some() {
            glimpses(ui, engine, project, images);
        }
        let [a, b] = e.range;
        let paths: Vec<PathBuf> = angles.iter().map(|a| e.out(project, *a)).collect();
        ui.add_space(4.0);
        let mut problem = None;
        if a > b {
            problem = Some("The first frame comes after the last".to_owned());
        } else if angles.is_empty() {
            problem = Some("There are no pictures from this angle yet".to_owned());
        } else if e.format.is_video() && find_tool("ffmpeg").is_none() {
            problem = Some("Videos need ffmpeg. Install it with: brew install ffmpeg".to_owned());
        }
        if let Some(problem) = &problem {
            ui.colored_label(LIVE, problem);
        } else {
            let times = if e.format.is_video() { e.times } else { 1 };
            let frames = (b - a + 1) * times;
            let length = frames as f64 / engine.project.fps;
            ui.label(format!("{length:.1} seconds, {} at {} fps", count(frames, "frame", "frames"), engine.project.fps));
            if b - a + 1 < n {
                ui.colored_label(ACCENT, format!("Only part of the film, which has {n} frames"));
            }
            let over = engine.sound_cut_off();
            if e.sound && e.format.has_sound() && over > 0.25 && b == n {
                ui.colored_label(ACCENT, format!("Your sound is {over:.1} seconds longer than your pictures. The film ends with the pictures."));
            }
            let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let into = match (e.format.is_video(), paths.len()) {
                (true, _) => "Will be saved as",
                (false, 1) => "Will be saved in a new folder,",
                (false, _) => "Will be saved in new folders:",
            };
            ui.weak(format!("{into} {}", paths.iter().map(name).collect::<Vec<_>>().join(", ")));
            if e.sound && e.format.has_sound() && engine.sound_unheard() {
                ui.colored_label(ACCENT, "A sound starts after your last picture, so it is not heard. Drag it further left in the timeline.");
            }
            let gap = |i: usize| angles.iter().any(|a| project.frames[i].picture(*a).is_none());
            let gaps = (a - 1..b).filter(|i| gap(*i)).count();
            if gaps > 0 {
                let missing = count(gaps, "frame lacks", "frames lack");
                ui.weak(format!("{missing} an angle. The picture before stays up there, so that all angles stay in step."));
            }
        }
        let go = buttons(ui, "Export", problem.is_none());
        if go == Some(true) {
            for (angle, path) in angles.into_iter().zip(paths) {
                let size = (size > 0).then(|| sized(project, angle, size));
                let range = Some([a - 1, b - 1]);
                out.push(Action::Export { format: e.format, out: path, range, size, angle: Some(angle), sound: e.sound, shape: e.shape, times: e.times });
            }
        }
        go.is_some()
    }

    /// Adds something to animate along with, or with `for_sound` something to hear.
    fn reference(&mut self, ui: &mut Ui, engine: &Engine, headless: bool, for_sound: bool, out: &mut Actions) -> bool {
        let r = &mut self.reference;
        ui.heading(if for_sound { "Add a sound" } else { "Add references" });
        ui.weak(if for_sound {
            "Music, a voice or a noise. It plays along with your pictures and goes into the film."
        } else {
            "Videos or pictures to animate along with. They never go into the film."
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button(if for_sound { "Choose sounds…" } else { "Videos or pictures…" }).clicked() {
                let types: Vec<&str> = if for_sound {
                    files::SOUNDS.iter().chain(files::VIDEOS).copied().collect()
                } else {
                    files::VIDEOS.iter().chain(files::IMAGES).copied().collect()
                };
                let name = if for_sound { "Sounds, and videos with sound" } else { "Videos and pictures" };
                r.add(pick(headless, |d| d.add_filter(name, &types).pick_files()).unwrap_or_default());
            }
            if !for_sound && ui.button("Folders of pictures…").clicked() {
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
                        if ui.add(close).accessible_name(format!("Leave out {name}")).clicked() {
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
            .hint_text(if for_sound { "or paste a YouTube link here, for its sound" } else { "or paste YouTube links here, with a space between them" })
            .desired_width(f32::INFINITY);
        let field = ui.add(field).accessible_name("File or link");
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

        let sources = r.sources();
        let still = |source: &String| files::is_image(Path::new(source)) || Path::new(source).is_dir();
        let sound = |source: &String| files::is_sound(Path::new(source)) && !is_link(source);
        let any_video = !sources.is_empty() && !sources.iter().all(|s| still(s) || sound(s));
        if any_video {
            ui.horizontal(|ui| {
                ui.label("Use from");
                ui.add(DragValue::new(&mut r.start).range(0.0..=86_400.0).speed(0.1).max_decimals(2).suffix(" s"))
                    .on_hover_text("How far into the video to begin. The same for each one you add.")
                    .accessible_name("Clip start");
                ui.add_space(10.0);
                ui.checkbox(&mut r.limited, "at most");
                let length = DragValue::new(&mut r.duration).range(0.1..=86_400.0).speed(0.1).max_decimals(2).suffix(" s");
                ui.add_enabled(r.limited, length)
                    .on_hover_text("How much of the video to use. You can cut it further in the timeline.")
                    .accessible_name("Clip length");
            });
            ui.weak("Long clips take up space in the project, so use just the part you need.");
            if !for_sound {
                ui.checkbox(&mut r.only_sound, "Only the sound of the video")
                    .on_hover_text("Adds what is heard in the video as a sound, without its pictures.");
            }
        }
        r.only_sound |= for_sound;
        if (sources.iter().any(sound) || (any_video && r.only_sound)) && engine.settings.speech_model != "none" {
            let download = speech_download(engine);
            // Nobody should start a large download without meaning to.
            let words = r.words.get_or_insert(download.is_none());
            ui.checkbox(words, "Mark where each word starts, for a voice");
            ui.weak(match download {
                Some(download) => format!("Your computer listens to it. {download}"),
                None => "Your computer listens to it. The sound is not sent anywhere.".to_owned(),
            });
        }
        let missing = if sources.iter().any(|s| is_link(s)) && find_tool("yt-dlp").is_none() {
            Some("Links need yt-dlp. Install it with: brew install yt-dlp")
        } else if !sources.iter().all(still) && find_tool("ffmpeg").is_none() {
            Some("Videos and sounds need ffmpeg. Install it with: brew install ffmpeg")
        } else {
            None
        };
        if let Some(missing) = missing {
            ui.colored_label(LIVE, missing);
        } else {
            let here = engine.project.time_of(engine.slot());
            ui.horizontal(|ui| {
                ui.label("Begins");
                ui.radio_value(&mut r.from_first, true, "with the film");
                let there = match engine.slot() {
                    Slot::Live => "at the next picture".to_owned(),
                    _ => format!("where you are, at frame {}", here + 1),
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
            ui.label("Key that takes a picture");
            let text = if self.waiting_for_key { "Press a key…" } else { &engine.settings.capture_key };
            let button = egui::Button::new(text).selected(self.waiting_for_key).min_size(vec2(110.0, 26.0));
            if ui.add(button).accessible_name("Capture key").clicked() {
                self.waiting_for_key = !self.waiting_for_key;
            }
        });
        let mut click = engine.settings.click;
        if ui.checkbox(&mut click, "Click when a picture is taken").on_hover_text("And two low notes when it was not").changed() {
            out.push(Action::SetClick { on: click });
        }
        let mut watch = engine.settings.watch;
        let tip = "Compares the live view with your last picture. It stays quiet when it is not sure.";
        if ui.checkbox(&mut watch, "Tell me when the camera has moved or the light has changed").on_hover_text(tip).changed() {
            out.push(Action::SetWatch { on: watch });
        }
        if ui.button(format!("{}  All keys…", icon::KEYBOARD)).accessible_name("All keys").clicked() {
            out.push(Action::Ui { ui: UiState { dialog: Some(Dialog::Keys), ..engine.ui.clone() } });
        }
        ui.add_space(8.0);
        ui.strong("Simple view");
        ui.weak("Only the picture and four large buttons, for small children or for visitors at a table. Nothing can be broken there. To get out, hold the lock for two seconds.");
        let simple = Action::Ui { ui: UiState { simple: true, big: false, dialog: None, ..engine.ui.clone() } };
        ui.horizontal(|ui| {
            if ui.button("Start with a new film").accessible_name("Start the simple view with a new film").clicked() {
                out.extend([Action::NewProject { path: None, name: Some("Film 1".into()), alike: false }, simple.clone()]);
            }
            if engine.project.picture_count() > 0 && ui.button("Go on with this film").accessible_name("Start the simple view with this film").clicked() {
                out.push(simple);
            }
        });
        ui.add_space(8.0);
        ui.strong("Size of text and buttons");
        ui.horizontal(|ui| {
            for (scale, name) in [(1.0, "Normal"), (1.2, "Large"), (1.4, "Larger"), (1.7, "Largest")] {
                let chosen = (engine.settings.scale - scale).abs() < 0.01;
                if ui.add(egui::Button::selectable(chosen, name).min_size(vec2(70.0, 26.0))).clicked() {
                    out.push(Action::SetScale { scale });
                }
            }
        });
        ui.add_space(8.0);
        ui.strong("Words in sounds");
        speech_model(ui, engine, 300.0, out);
        ui.weak(speech_download(engine).unwrap_or_else(|| "Runs on this computer. Your sounds are not sent anywhere.".into()));
        ui.add_space(8.0);
        ui.strong("Folders");
        for (name, path) in [("Your films", &engine.places.projects), ("Settings and logs", &engine.places.data)] {
            ui.horizontal(|ui| {
                ui.label(name);
                ui.weak(short(path));
                if path.exists() && ui.small_button("Show").clicked() {
                    reveal(path);
                }
            });
        }
        ui.add_space(8.0);
        ui.strong("New films");
        ui.horizontal(|ui| {
            let now = engine.settings.start.clone().unwrap_or_else(|| Start::like(&Project::default()));
            ui.label(format!("Begin with {}", now.describe()));
            if now != Start::like(&engine.project) && ui.small_button("Like this film").on_hover_text("The speed, how long pictures are up, the shape and the onion skin").clicked() {
                out.push(Action::SetStart { like_this: true });
            }
            if engine.settings.start.is_some() && ui.small_button("Reset").clicked() {
                out.push(Action::SetStart { like_this: false });
            }
        });
        ui.add_space(8.0);
        let mut tools = engine.ui.dev_tools;
        if ui.checkbox(&mut tools, "Developer tools").on_hover_text("The event log, the state, and made-up films for testing").changed() {
            out.push(Action::Ui { ui: UiState { dev_tools: tools, ..engine.ui.clone() } });
        }
    }

    pub fn offer(&mut self, files: Vec<PathBuf>) {
        self.offered = files;
    }

    /// While a key is being chosen, takes the next one pressed. True when it is in charge of the keys.
    pub fn assign_key(&mut self, ctx: &Context, out: &mut Actions) -> bool {
        if !self.waiting_for_key {
            return false;
        }
        let pressed = ctx.input_mut(|i| {
            let mut found = None;
            i.events.retain(|e| match e {
                Event::Key { key, pressed: true, .. } => {
                    found.get_or_insert(*key);
                    false
                }
                _ => true,
            });
            found
        });
        if let Some(key) = pressed {
            self.waiting_for_key = false;
            if key != Key::Escape {
                out.push(Action::SetCaptureKey { key: key.name().into() });
            }
        }
        true
    }

    // ---- Rename ----

    pub fn rename(&mut self, name: &str) {
        self.rename = Some((None, name.to_owned()));
    }
    pub fn rename_angle(&mut self, angle: u64, name: &str) {
        self.rename = Some((Some(angle), name.to_owned()));
    }
    pub fn renaming(&self) -> bool {
        self.rename.is_some()
    }

    fn show_rename(&mut self, ctx: &Context, out: &mut Actions) {
        let Some((angle, name)) = &mut self.rename else { return };
        let (title, label) = match angle {
            Some(_) => ("Rename angle", "Angle name"),
            None => ("Rename film", "Film name"),
        };
        let shown = modal(ctx, "rename", |ui| {
            ui.set_width(320.0);
            ui.heading(title);
            let entered = name_box(ui, name, label);
            if entered { Some(true) } else { buttons(ui, "Rename", !name.trim().is_empty()) }
        });
        match shown.inner {
            Some(true) => out.push(match angle {
                Some(angle) => Action::RenameAngle { angle: *angle, name: name.clone() },
                None => Action::Rename { name: name.clone() },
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
            pick(headless, |d| d.add_filter("Pictures", files::IMAGES).pick_files())
        };
        if let Some(paths) = paths {
            out.push(Action::ImportFrames { paths });
        }
    }

    pub fn pick_project(&self, headless: bool, out: &mut Actions) {
        if let Some(path) = pick(headless, |d| d.set_title("Open the folder of a film").pick_folder()) {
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
    let filmed: Vec<usize> = (0..film.frames.len()).filter(|i| film.frames[*i].words.is_none()).collect();
    let Some(last) = filmed.len().checked_sub(1) else { return };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for part in 0..5 {
            let i = filmed[last * part / 4];
            let (rect, _) = ui.allocate_exact_size(vec2(80.0, 80.0), egui::Sense::hover());
            if let Some(texture) = engine.frame_path(i).and_then(|p| images.get(&p, Size::Thumb, 1.0)) {
                super::timeline::paint_film_thumb(ui.painter(), &texture, rect, film, film.part_at(i));
            }
        }
    });
    ui.weak("From the start to the end. To choose which part is shown, close this and drag the bright part in the picture.");
}

/// The tin of offcuts: what was deleted or taken again is still there, also after closing the app.
fn taken_out(ui: &mut Ui, engine: &Engine, images: &mut Images, out: &mut Actions) -> bool {
    let mut chosen = false;
    ui.heading("Pictures taken out");
    ui.weak("Deleted pictures, and those you have taken again, are kept with the film. Click one to put it back where it was.");
    ui.add_space(8.0);
    let height = (ui.ctx().content_rect().height() - 210.0).clamp(160.0, 520.0);
    egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show(ui, |ui| {
        if engine.taken_out.is_empty() {
            ui.label("There are none.");
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            for path in &engine.taken_out {
                let (rect, r) = ui.allocate_exact_size(vec2(150.0, 84.0), egui::Sense::click());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Put back {file}")));
                ui.painter().rect_filled(rect, 6.0, egui::Color32::BLACK);
                if let Some(texture) = images.get(path, Size::Thumb, 1.0) {
                    super::canvas::paint_fitted(ui.painter(), &texture, rect, egui::Color32::WHITE);
                }
                if r.hovered() || r.has_focus() {
                    ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
                }
                let r = match path.metadata().and_then(|m| m.modified()) {
                    Ok(at) => r.on_hover_text(format!("Taken {}. Click to put it back.", crate::films::ago(at))),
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
    ([16, 9], "16:9, wide, for screens"),
    ([9, 16], "9:16, upright, for phones"),
    ([1, 1], "1:1, square"),
    ([4, 5], "4:5, for posts"),
    ([4, 3], "4:3, old television"),
    ([239, 100], "2.39:1, cinema"),
];

/// Chooses the shape of the film.
/// `whole`: offer all of the picture, too.
pub fn shape_box(ui: &mut Ui, shape: &mut Option<[u32; 2]>, width: f32, whole: bool) {
    let name = |shape: Option<[u32; 2]>| match shape {
        None => "All of the picture".to_owned(),
        Some(s) => SHAPES.iter().find(|(known, _)| *known == s).map_or(format!("{}:{}", s[0], s[1]), |(_, n)| (*n).to_owned()),
    };
    egui::ComboBox::from_id_salt("shape").width(width).selected_text(name(*shape)).show_ui(ui, |ui| {
        for option in whole.then_some(None).into_iter().chain(SHAPES.map(|(s, _)| Some(s))) {
            ui.selectable_value(shape, option, name(option));
        }
    }).response.accessible_name("Shape").on_hover_text(
        "What part of the picture the film shows. The rest is left out when it plays and is exported; \
         your pictures stay whole, so you can change it at any time.",
    );
}

fn describe(format: Format) -> &'static str {
    match format {
        Format::Mp4 => "MP4 video (H.264), for sharing",
        Format::Gif => "GIF, plays by itself, no sound",
        Format::Mov => "MOV video (ProRes), for editing",
        Format::Jpg => "JPG pictures",
        Format::Png => "PNG pictures",
        Format::Tiff => "TIFF pictures",
        Format::Bmp => "BMP pictures",
        Format::Webp => "WebP pictures",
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
        return if short == 0 { "As the pictures are".into() } else { format!("{short} pixels on the shorter side") };
    };
    let [width, height] = sized(project, angle, short);
    let (own_width, _) = project.film_size(angle);
    let note = match short {
        0 => ", as the pictures are",
        _ if width > own_width => ", enlarged",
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
