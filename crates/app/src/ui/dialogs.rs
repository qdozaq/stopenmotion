//! Dialogs: export, adding a reference, settings, rename; and the system's file pickers.

use super::theme::{ACCENT, LIVE, WEAK, primary_button};
use super::{Actions, reveal};
use crate::action::{Action, Dialog, UiState};
use crate::engine::{Engine, count, is_link};
use crate::files;
use crate::settings::home;
use eframe::egui::{self, Align, Context, DragValue, Event, Id, Key, Layout, Modal, ModalResponse, RichText, Ui, vec2};
use std::path::PathBuf;
use stopenmotion_media::{Format, find_tool};

#[derive(Default)]
pub struct Dialogs {
    open: Option<Dialog>,
    export: Export,
    reference: Reference,
    rename: Option<String>,
    waiting_for_key: bool,
    /// A file dropped on the window, for the reference dialog about to open.
    offered: Option<String>,
}

struct Export {
    format: Format,
    folder: PathBuf,
    name: String,
    /// First and last, counted from 1 as shown.
    range: [usize; 2],
    percent: u32,
}

impl Default for Export {
    fn default() -> Self {
        Export { format: Format::Mp4, folder: PathBuf::new(), name: String::new(), range: [1, 1], percent: 100 }
    }
}

struct Reference {
    source: String,
    start: f64,
    limited: bool,
    duration: f64,
}

impl Default for Reference {
    fn default() -> Self {
        Reference { source: String::new(), start: 0.0, limited: true, duration: 60.0 }
    }
}

impl Export {
    fn out(&self) -> PathBuf {
        let name = files::safe_name(&self.name);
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
        if open == Some(Dialog::ImportOverlay)
            && let Some(source) = self.offered.take()
        {
            self.reference = Reference { source, ..Default::default() };
            self.open = open;
        }
        if open != self.open {
            self.open = open;
            self.waiting_for_key = false;
            match open {
                Some(Dialog::Export) => self.prepare_export(engine),
                Some(Dialog::ImportOverlay) => self.reference = Reference::default(),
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
                    Dialog::Settings => self.settings(ui, engine),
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
        let (a, b) = engine.project.play_range().unwrap_or((0, 0));
        e.range = [a + 1, b + 1];
    }

    /// Returns true to close.
    fn export(&mut self, ui: &mut Ui, engine: &Engine, headless: bool, out: &mut Actions) -> bool {
        let e = &mut self.export;
        let n = engine.project.frames.len();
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
            egui::ComboBox::from_id_salt("size").width(270.0).selected_text(sized(engine, e.percent)).show_ui(ui, |ui| {
                for percent in [100, 75, 50, 25] {
                    ui.selectable_value(&mut e.percent, percent, sized(engine, percent));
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
        let path = e.out();
        ui.add_space(4.0);
        let mut problem = None;
        if a > b {
            problem = Some("The first frame comes after the last".to_owned());
        } else if e.format.is_video() && find_tool("ffmpeg").is_none() {
            problem = Some("Videos need ffmpeg. Install it with: brew install ffmpeg".to_owned());
        }
        if let Some(problem) = &problem {
            ui.colored_label(LIVE, problem);
        } else {
            let frames = b - a + 1;
            let length = frames as f64 / engine.project.fps;
            ui.weak(format!("{} at {} fps, {length:.2} seconds", count(frames, "frame", "frames"), engine.project.fps));
            if path.exists() {
                ui.colored_label(ACCENT, "This file exists and will be replaced");
            } else if !e.format.is_video() {
                ui.weak(format!("Into a new folder, {}", path.file_name().unwrap_or_default().to_string_lossy()));
            }
        }
        let go = buttons(ui, "Export", problem.is_none());
        if go == Some(true) {
            let scale = |side: u32| ((side * e.percent + 50) / 100).max(16);
            let size = (e.percent != 100).then(|| [scale(engine.project.width), scale(engine.project.height)]);
            out.push(Action::Export { format: e.format, out: path, range: Some([a - 1, b - 1]), size });
        }
        go.is_some()
    }

    fn reference(&mut self, ui: &mut Ui, engine: &Engine, headless: bool, out: &mut Actions) -> bool {
        let r = &mut self.reference;
        ui.heading("Add a reference");
        ui.weak("A video or pictures to animate along with");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let picked = if ui.button("Video or picture…").clicked() {
                let types: Vec<&str> = files::VIDEOS.iter().chain(files::IMAGES).copied().collect();
                pick(headless, |d| d.add_filter("Videos and pictures", &types).pick_file())
            } else if ui.button("Folder of pictures…").clicked() {
                pick(headless, |d| d.pick_folder())
            } else {
                None
            };
            if let Some(path) = picked {
                r.source = path.to_string_lossy().into_owned();
            }
        });
        let field = egui::TextEdit::singleline(&mut r.source)
            .hint_text("or paste a YouTube link here")
            .desired_width(f32::INFINITY);
        let field = ui.add(field).accessible_name("File or link");
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

        let is_url = is_link(&r.source);
        let path = PathBuf::from(r.source.trim());
        let still = files::is_image(&path) || path.is_dir();
        if !still {
            ui.horizontal(|ui| {
                ui.label("Start at");
                ui.add(DragValue::new(&mut r.start).range(0.0..=86_400.0).speed(0.1).max_decimals(2).suffix(" s"))
                    .accessible_name("Clip start");
                ui.add_space(10.0);
                ui.checkbox(&mut r.limited, "Use only");
                let length = DragValue::new(&mut r.duration).range(0.1..=86_400.0).speed(0.1).max_decimals(2).suffix(" s");
                ui.add_enabled(r.limited, length).accessible_name("Clip length");
            });
            ui.weak("Long clips take up space in the project, so use just the part you need.");
        }
        let missing = if is_url && find_tool("yt-dlp").is_none() {
            Some("Links need yt-dlp. Install it with: brew install yt-dlp")
        } else if !still && find_tool("ffmpeg").is_none() {
            Some("Videos need ffmpeg. Install it with: brew install ffmpeg")
        } else {
            None
        };
        if let Some(missing) = missing {
            ui.colored_label(LIVE, missing);
        } else {
            ui.weak(format!("It will start at frame {}.", engine.project.time_of(engine.slot()) + 1));
        }
        let ready = missing.is_none() && !r.source.trim().is_empty();
        let go = buttons(ui, "Add", ready).or((entered && ready).then_some(true));
        if go == Some(true) {
            let duration = (r.limited && !still).then_some(r.duration);
            let start = if still { 0.0 } else { r.start };
            out.push(Action::ImportOverlay { source: r.source.clone(), start, duration });
        }
        go.is_some()
    }

    fn settings(&mut self, ui: &mut Ui, engine: &Engine) -> bool {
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
                ("G", "Motion paths"),
                ("R", "References"),
                ("V, B", "Select, draw a path"),
                ("I, O", "Play range start, end"),
                ("Delete", "Delete what is selected"),
                (&format!("{command}Z"), "Undo"),
                (&format!("{command}D"), "Duplicate frame"),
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
        button_row(ui, |ui| primary_button(ui, "Done", true).clicked())
    }

    pub fn offer(&mut self, source: String) {
        self.offered = Some(source);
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
        self.rename = Some(name.to_owned());
    }
    pub fn renaming(&self) -> bool {
        self.rename.is_some()
    }

    fn show_rename(&mut self, ctx: &Context, out: &mut Actions) {
        let Some(name) = &mut self.rename else { return };
        let shown = modal(ctx, "rename", |ui| {
            ui.set_width(320.0);
            ui.heading("Rename project");
            let field = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).accessible_name("Project name");
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !name.trim().is_empty();
            if !field.has_focus() && !entered {
                field.request_focus();
            }
            if entered { Some(true) } else { buttons(ui, "Rename", !name.trim().is_empty()) }
        });
        match shown.inner {
            Some(true) => out.push(Action::Rename { name: name.clone() }),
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

fn button_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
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

fn sized(engine: &Engine, percent: u32) -> String {
    let side = |v: u32| (v * percent + 50) / 100;
    format!("{} × {} ({percent}%)", side(engine.project.width), side(engine.project.height))
}

fn short(path: &std::path::Path) -> String {
    match path.strip_prefix(home()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}
