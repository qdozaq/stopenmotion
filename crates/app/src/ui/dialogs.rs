//! Dialogs: export, adding a reference, settings, rename; and the system's file pickers.

use super::theme::{ACCENT, LIVE, WEAK, primary_button};
use super::cameras::Connect;
use super::inspector::{speech_download, speech_model};
use super::{Actions, reveal};
use crate::action::{Action, Dialog, UiState};
use crate::engine::{Engine, count, is_link};
use crate::files;
use crate::settings::home;
use eframe::egui::{self, Align, Context, DragValue, Event, Id, Key, Layout, Modal, ModalResponse, RichText, Ui, vec2};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};
use stopenmotion_core::Project;
use stopenmotion_media::{Format, find_tool};

#[derive(Default)]
pub struct Dialogs {
    open: Option<Dialog>,
    export: Export,
    reference: Reference,
    cameras: Connect,
    /// The angle to rename, or None for the project, and the new name.
    rename: Option<(Option<u64>, String)>,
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
    percent: u32,
    /// None for all of them, a file each.
    angle: Option<u64>,
}

impl Default for Export {
    fn default() -> Self {
        Export { format: Format::Mp4, folder: PathBuf::new(), name: String::new(), range: [1, 1], percent: 100, angle: None }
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
}

impl Default for Reference {
    fn default() -> Self {
        Reference { chosen: Vec::new(), typed: String::new(), only_sound: false, start: 0.0, limited: true, duration: 60.0 }
    }
}

impl Reference {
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
        if self.format.is_video() {
            self.folder.join(format!("{name}.{}", self.format.extension()))
        } else {
            // Always a new folder: pictures left from a longer export would end up in the film.
            files::free_path(&self.folder, &name)
        }
    }
}

impl Dialogs {
    pub fn show(&mut self, ctx: &Context, engine: &Engine, headless: bool, out: &mut Actions) {
        let open = engine.ui.dialog;
        if open == Some(Dialog::ImportOverlay) && !self.offered.is_empty() {
            if self.open != open {
                self.reference = Reference::default();
            }
            self.reference.add(std::mem::take(&mut self.offered));
            self.open = open;
        }
        if open != self.open {
            self.open = open;
            self.waiting_for_key = false;
            match open {
                Some(Dialog::Export) => self.prepare_export(engine),
                Some(Dialog::ImportOverlay) => self.reference = Reference::default(),
                Some(Dialog::Cameras) => self.cameras = Connect::default(),
                _ => {}
            }
        }
        let mut close = false;
        if let Some(dialog) = open {
            let shown = modal(ctx, ("dialog", dialog as u8), |ui| {
                ui.set_width(430.0);
                match dialog {
                    Dialog::Export => self.export(ui, engine, headless, out),
                    Dialog::ImportOverlay => self.reference(ui, engine, headless, out),
                    Dialog::Cameras => self.cameras.show(ui, engine, out),
                    Dialog::Settings => {
                        // Taller than the smallest window.
                        let most = ctx.content_rect().height() - 130.0;
                        let area = egui::ScrollArea::vertical().max_height(most).auto_shrink([false, true]);
                        area.show(ui, |ui| self.settings(ui, engine, out));
                        button_row(ui, |ui| primary_button(ui, "Done", true).clicked())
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

    fn prepare_export(&mut self, engine: &Engine) {
        let e = &mut self.export;
        if e.folder.as_os_str().is_empty() {
            let movies = home().join(if cfg!(target_os = "macos") { "Movies" } else { "Videos" });
            e.folder = if movies.is_dir() { movies } else { home() };
        }
        e.name = engine.project.name.clone();
        // Photos can be larger than most players and editors take as a video.
        let sizes = engine.project.angle_ids().map(|a| engine.project.size_of(a));
        let side = sizes.map(|(w, h)| w.max(h)).max().unwrap_or_default();
        e.percent = [100, 75, 50, 25].into_iter().find(|p| side * p / 100 <= 4096).unwrap_or(25);
        let (a, b) = engine.project.play_range().unwrap_or((0, 0));
        e.range = [a + 1, b + 1];
    }

    /// Returns true to close.
    fn export(&mut self, ui: &mut Ui, engine: &Engine, headless: bool, out: &mut Actions) -> bool {
        let e = &mut self.export;
        let project = &engine.project;
        let n = project.frames.len();
        // It may have been removed since.
        e.angle = e.angle.filter(|a| project.has_angle(*a));
        let angles: Vec<u64> =
            project.angle_ids().filter(|a| e.angle.unwrap_or(*a) == *a && project.has_pictures(*a)).collect();
        let sized = |percent| match angles[..] {
            [angle] => sized(project, angle, percent),
            _ => format!("{percent}% of the size of each angle"),
        };
        ui.heading("Export");
        ui.add_space(6.0);
        egui::Grid::new("export").num_columns(2).spacing(vec2(14.0, 10.0)).show(ui, |ui| {
            ui.label("Format");
            egui::ComboBox::from_id_salt("format").width(270.0).selected_text(describe(e.format)).show_ui(ui, |ui| {
                for format in [Format::Mp4, Format::Mov] {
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

            ui.label("Frames");
            ui.horizontal(|ui| {
                let [a, b] = &mut e.range;
                ui.add(DragValue::new(a).range(1..=n.max(1)).speed(0.2)).accessible_name("First frame");
                ui.label("to");
                ui.add(DragValue::new(b).range(1..=n.max(1)).speed(0.2)).accessible_name("Last frame");
                if [*a, *b] != [1, n] && ui.button("All").clicked() {
                    e.range = [1, n];
                }
            });
            ui.end_row();

            ui.label("Size");
            egui::ComboBox::from_id_salt("size").width(270.0).selected_text(sized(e.percent)).show_ui(ui, |ui| {
                for percent in [100, 75, 50, 25] {
                    ui.selectable_value(&mut e.percent, percent, sized(percent));
                }
            }).response.accessible_name("Size");
            ui.end_row();

            ui.label("Brightness");
            let mut on = engine.project.even_brightness;
            if ui.checkbox(&mut on, "Even out").changed() {
                out.push(Action::SetEvenBrightness { on });
            }
            ui.end_row();

            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(262.0)).accessible_name("File name");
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
        });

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
            let frames = b - a + 1;
            let length = frames as f64 / engine.project.fps;
            ui.weak(format!("{} at {} fps, {length:.2} seconds", count(frames, "frame", "frames"), engine.project.fps));
            let there = paths.iter().filter(|p| p.exists()).count();
            let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if there > 0 {
                let text = if paths.len() > 1 { "Files with these names exist and will be replaced" } else { "This file exists and will be replaced" };
                ui.colored_label(ACCENT, text);
            } else if !e.format.is_video() || !project.angles.is_empty() {
                let into = if e.format.is_video() { "As" } else { "Into a new folder," };
                let into = if !e.format.is_video() && paths.len() > 1 { "Into new folders:" } else { into };
                ui.weak(format!("{into} {}", paths.iter().map(name).collect::<Vec<_>>().join(", ")));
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
            let scale = |side: u32| ((side * e.percent + 50) / 100).max(16);
            for (angle, path) in angles.into_iter().zip(paths) {
                let (width, height) = project.size_of(angle);
                let size = (e.percent != 100).then(|| [scale(width), scale(height)]);
                let range = Some([a - 1, b - 1]);
                out.push(Action::Export { format: e.format, out: path, range, size, angle: Some(angle) });
            }
        }
        go.is_some()
    }

    fn reference(&mut self, ui: &mut Ui, engine: &Engine, headless: bool, out: &mut Actions) -> bool {
        let r = &mut self.reference;
        ui.heading("Add references");
        ui.weak("Videos, sounds or pictures to animate along with. You can add several at once.");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Videos, sounds or pictures…").clicked() {
                let types: Vec<&str> =
                    files::VIDEOS.iter().chain(files::SOUNDS).chain(files::IMAGES).copied().collect();
                r.add(pick(headless, |d| d.add_filter("Videos, sounds and pictures", &types).pick_files()).unwrap_or_default());
            }
            if ui.button("Folders of pictures…").clicked() {
                r.add(pick(headless, |d| d.pick_folders()).unwrap_or_default());
            }
        });
        if !r.chosen.is_empty() {
            let mut unwanted = None;
            egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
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
            .hint_text("or paste YouTube links here, with a space between them")
            .desired_width(f32::INFINITY);
        let field = ui.add(field).accessible_name("File or link");
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

        let sources = r.sources();
        let still = |source: &String| files::is_image(Path::new(source)) || Path::new(source).is_dir();
        let sound = |source: &String| files::is_sound(Path::new(source)) && !is_link(source);
        let any_video = sources.is_empty() || !sources.iter().all(|s| still(s) || sound(s));
        if any_video {
            ui.horizontal(|ui| {
                ui.label("Start at");
                ui.add(DragValue::new(&mut r.start).range(0.0..=86_400.0).speed(0.1).max_decimals(2).suffix(" s"))
                    .on_hover_text("How far into the video to begin. The same for each one you add.")
                    .accessible_name("Clip start");
                ui.add_space(10.0);
                ui.checkbox(&mut r.limited, "Use only");
                let length = DragValue::new(&mut r.duration).range(0.1..=86_400.0).speed(0.1).max_decimals(2).suffix(" s");
                ui.add_enabled(r.limited, length)
                    .on_hover_text("How much of the video to use. You can cut it further in the timeline.")
                    .accessible_name("Clip length");
            });
            ui.weak("Long clips take up space in the project, so use just the part you need.");
            ui.checkbox(&mut r.only_sound, "Only the sound of the video")
                .on_hover_text("Adds what is heard in the video as a sound, without its pictures.");
        }
        if sources.iter().any(sound) || (any_video && r.only_sound) {
            ui.horizontal(|ui| {
                ui.label("Find words with");
                speech_model(ui, engine, 250.0, out);
            });
            ui.weak(match (engine.settings.speech_model.as_str(), speech_download(engine)) {
                ("none", _) => "You see the waveform, without marks for words.".to_owned(),
                (_, Some(download)) => format!("Marks where each word starts. {download}"),
                (_, None) => "Marks where each word starts. The sound stays on this computer.".to_owned(),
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
            let each = if sources.len() > 1 { "Each will start" } else { "It will start" };
            ui.weak(format!("{each} at frame {}.", engine.project.time_of(engine.slot()) + 1));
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
                out.push(Action::ImportOverlay { source, sound, words: true, start, duration });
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
        ui.add_space(8.0);
        ui.strong("Other keys");
        let command = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl " };
        egui::Grid::new("keys").num_columns(4).spacing(vec2(14.0, 5.0)).show(ui, |ui| {
            let keys = [
                ("← →", "Step a frame"),
                ("Shift ← →", "Step ten frames"),
                ("P or Enter", "Play or stop"),
                ("L", "Live camera"),
                ("S", "Onion skin"),
                ("E", "Even brightness"),
                ("A", "Play all or pictures"),
                ("C", "Cut reference"),
                ("G", "Motion paths"),
                ("R", "References"),
                ("V, B", "Select, draw a path"),
                ("I, O", "Play range start, end"),
                ("Delete", "Delete what is selected"),
                (&format!("{command}Z"), "Undo"),
                (&format!("{command}D"), "Duplicate frame"),
                ("1 to 9", "Show an angle"),
            ];
            for pair in keys.chunks(2) {
                for (key, what) in pair {
                    ui.label(RichText::new(*key).color(ACCENT));
                    ui.label(*what);
                }
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.strong("Words in sounds");
        speech_model(ui, engine, 300.0, out);
        ui.weak(speech_download(engine).unwrap_or_else(|| "Runs on this computer. Your sounds are not sent anywhere.".into()));
        ui.add_space(8.0);
        ui.strong("Folders");
        for (name, path) in [("New projects", &engine.places.projects), ("Settings and logs", &engine.places.data)] {
            ui.horizontal(|ui| {
                ui.label(name);
                ui.weak(short(path));
                if path.exists() && ui.small_button("Show").clicked() {
                    reveal(path);
                }
            });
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
            None => ("Rename project", "Project name"),
        };
        let shown = modal(ctx, "rename", |ui| {
            ui.set_width(320.0);
            ui.heading(title);
            let field = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).accessible_name(label);
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !name.trim().is_empty();
            if !field.has_focus() && !entered {
                field.request_focus();
            }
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

/// Runs a system dialog, except without a window, where it would wait for nobody.
fn pick<T>(headless: bool, run: impl FnOnce(rfd::FileDialog) -> Option<T>) -> Option<T> {
    if headless {
        eprintln!("file dialogs are not available in --headless; use an action with a path");
        return None;
    }
    run(rfd::FileDialog::new())
}

/// Cancel and the main button. Some(true) = go, Some(false) = cancel.
fn buttons(ui: &mut Ui, go: &str, enabled: bool) -> Option<bool> {
    button_row(ui, |ui| {
        let went = primary_button(ui, go, enabled).clicked();
        let cancelled = ui.add(egui::Button::new("Cancel").min_size(vec2(72.0, 28.0))).clicked();
        went.then_some(true).or(cancelled.then_some(false))
    })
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

fn describe(format: Format) -> &'static str {
    match format {
        Format::Mp4 => "MP4 video (H.264), for sharing",
        Format::Mov => "MOV video (ProRes), for editing",
        Format::Jpg => "JPG pictures",
        Format::Png => "PNG pictures",
        Format::Tiff => "TIFF pictures",
        Format::Bmp => "BMP pictures",
        Format::Webp => "WebP pictures",
    }
}

fn sized(project: &Project, angle: u64, percent: u32) -> String {
    let side = |v: u32| (v * percent + 50) / 100;
    let (width, height) = project.size_of(angle);
    format!("{} × {} ({percent}%)", side(width), side(height))
}

fn short(path: &std::path::Path) -> String {
    match path.strip_prefix(home()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}
