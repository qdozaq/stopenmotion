//! The interface. Parts of it read the engine and push [`Action`]s; those run once drawing is done.

mod angles;
mod cameras;
mod canvas;
mod layers;
mod dev;
mod dialogs;
mod dock;
mod encoding;
mod films;
mod flow;
mod graph;
mod inspector;
mod keys;
mod motion;
mod now;
mod simple;
mod theme;
mod timeline;
mod updates;
mod voice;

use crate::action::{Action, BrushShape, Dialog, Selected, Tool, UiState};
use crate::control::Control;
use crate::engine::{Engine, Options};
use crate::files;
use crate::images::Images;
use crate::log::Level;
use crate::panels::Pane;
use crate::share;
use crate::shortcuts::{Command, Shortcuts};
use eframe::egui::{self, Align, Button, Event, Frame, Key, Layout, Margin, Panel, RichText, Ui, vec2};
use eframe::egui::containers::menu::MenuButton;
use egui_phosphor::regular as icon;
use std::path::PathBuf;
use std::sync::Arc;
use stopenmotion_camera::{CameraInfo, Kind};
use stopenmotion_core::{Interpolation, LayerKeyframes, Onion, Property, Slot};
use theme::{ACCENT, LIVE, WEAK, icon_button};

/// What one UI frame wants done.
type Actions = Vec<Action>;

pub struct App {
    // Dropped first: it saves the project.
    pub engine: Engine,
    images: Images,
    control: Option<Control>,
    headless: bool,
    canvas: canvas::Canvas,
    angles: angles::Angles,
    timeline: timeline::Timeline,
    dialogs: dialogs::Dialogs,
    dev: dev::DevTools,
    title: String,
    now: now::Now,
    simple: simple::Simple,
    dock: dock::Dock,
    graph: graph::Graph,
    flip: Flip,
    /// When the key that takes pictures stopped the film.
    stopped: Option<std::time::Instant>,
    /// Whether the focus was moved with the keyboard, so that it has to be seen where it is.
    tabbed: bool,
}

/// Whoever hammers on the key to stop the film does not want pictures.
const AFTER_STOP: std::time::Duration = std::time::Duration::from_millis(500);

/// Looking at the picture before.
#[derive(Default)]
struct Flip {
    /// Since when the key or button is down.
    down: Option<f64>,
    /// Since when it blinks between the two by itself.
    blinking: Option<f64>,
    /// This press only ended the blinking.
    stop: bool,
    /// The key is down, or was tapped, in one of the other windows.
    elsewhere: (bool, bool),
    /// What the engine was told last.
    on: bool,
    /// How many frames there were; a new one ends the blinking, and so does going elsewhere.
    shots: usize,
    at: usize,
}

impl Flip {
    /// The key, in a window other than the main one.
    fn notice(&mut self, ctx: &egui::Context, keys: &Shortcuts) {
        if !ctx.text_edit_focused() {
            self.elsewhere.0 |= ctx.input(|i| keys.is_down(Command::Flip, i));
            self.elsewhere.1 |= ctx.input(|i| keys.is_pressed(Command::Flip, i));
        }
    }
}

impl App {
    pub fn new(ctx: &egui::Context, options: Options, control: Option<Control>, headless: bool) -> App {
        theme::apply(ctx);
        if headless {
            UNSEEN.store(true, std::sync::atomic::Ordering::Relaxed);
            // Nobody watches the fades, and screenshots should not catch them half way.
            ctx.all_styles_mut(|style| style.animation_time = 0.0);
        }
        let repaint = ctx.clone();
        let wake = Arc::new(move || repaint.request_repaint());
        App {
            engine: Engine::new(options, wake),
            images: Images::new(ctx),
            control,
            headless,
            canvas: Default::default(),
            angles: Default::default(),
            timeline: Default::default(),
            dialogs: Default::default(),
            dev: Default::default(),
            title: String::new(),
            now: Default::default(),
            simple: Default::default(),
            dock: Default::default(),
            graph: Default::default(),
            flip: Default::default(),
            stopped: None,
            tabbed: false,
        }
    }

    /// Before the pass: adds simulated input.
    pub fn feed(&mut self, input: &mut egui::RawInput) {
        if let Some(control) = &mut self.control {
            control.feed(&mut input.events);
        }
    }

    /// Everything that must go on even while the window is hidden.
    pub fn logic(&mut self, ctx: &egui::Context) {
        self.engine.tick();
        if let Some(control) = &mut self.control {
            control.poll(&mut self.engine, !self.images.idle(), ctx);
        }
        if self.engine.restarting() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if let Some(delay) = self.engine.next_frame_in() {
            ctx.request_repaint_after(delay);
        }
        // For autosave, notices and capture timeouts, which go by the clock.
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }

    /// Tells the engine what belongs to one drag, in whichever window.
    fn gesture(&mut self, ctx: &egui::Context) {
        let (pressed, down) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down() || i.pointer.primary_released()));
        self.engine.gesture.0 += u64::from(pressed);
        self.engine.gesture.1 |= down;
    }

    /// After the pass: keeps what the control API reports.
    pub fn see(&mut self, output: &egui::FullOutput) {
        if let Some(control) = &mut self.control {
            control.see(output);
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.images.begin(self.engine.epoch);
        let mut out = Actions::new();
        self.scale(&ctx);
        self.engine.gesture.1 = false;
        self.gesture(&ctx);
        // First, as the other one takes the keys away.
        if self.engine.ui.simple {
            self.control.iter_mut().for_each(|c| drop(c.take_dropped()));
            (self.flip.blinking, self.flip.down, self.flip.on) = (None, None, false);
            self.simple.keys(&ctx, &self.engine, &mut out);
        } else {
            self.flip(&ctx, &mut out);
            self.keys(&ctx, &mut out);
            self.dropped_files(&ctx, &mut out);
        }

        let panel = Frame::new().fill(theme::PANEL).inner_margin(Margin::symmetric(10, 6));
        if self.engine.ui.simple {
            self.simple.bar(ui, &self.engine, &mut out);
            egui::CentralPanel::default().frame(Frame::new().fill(theme::BACKDROP)).show(ui, |ui| {
                self.canvas.show(ui, &self.engine, &mut self.images, &mut out);
                // What concerns the camera, as someone has to help then. The rest is for grown-ups.
                self.troubles(ui);
            });
        } else if self.engine.ui.big {
            let line = panel.fill(now::big_color(&self.engine)).inner_margin(Margin::symmetric(24, 6));
            Panel::bottom("now").frame(line).exact_size(now::height(&self.engine, 1000.0)).resizable(false).show(ui, |ui| {
                self.now.show(ui, &self.engine, &mut out);
            });
            self.picture(ui, &mut out);
        } else {
            self.panels(ui, panel, &mut out);
        }
        self.dialogs.show(&ctx, &self.engine, &mut self.images, self.headless, &mut out);
        self.show_focus(&ctx);
        self.show_cursor(&ctx);

        for action in out {
            // Failures are shown to the user by the engine.
            let _ = self.engine.dispatch(action);
            ctx.request_repaint();
        }
        // The one from scripts/dev is easily taken for the real one.
        let app = if cfg!(debug_assertions) { "stopenmotion dev" } else { "stopenmotion" };
        let title = format!("{} — {app}", self.engine.project.name);
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    /// Makes everything larger if that is wished for, as far as the window has room for it.
    fn scale(&self, ctx: &egui::Context) {
        let now = ctx.zoom_factor();
        let points = ctx.content_rect().size() * now;
        let room = (points.x / 900.0).min(points.y / 560.0).max(0.5);
        let wanted = self.engine.settings.scale.min(room.max(1.0));
        if (wanted - now).abs() > 0.001 {
            ctx.set_zoom_factor(wanted);
        }
    }

    /// Draws a ring around what the keyboard is on.
    fn show_focus(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.tabbed = false;
        } else if ctx.input(|i| i.key_pressed(Key::Tab)) {
            self.tabbed = true;
        }
        let focused = ctx.memory(|m| m.focused()).filter(|_| self.tabbed && !ctx.text_edit_focused());
        if let Some(r) = focused.and_then(|id| ctx.read_response(id)) {
            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("focus"));
            let stroke = egui::Stroke::new(2.5, ACCENT);
            ctx.layer_painter(layer).rect_stroke(r.rect.expand(2.0), 6.0, stroke, egui::StrokeKind::Outside);
        }
    }

    /// Says with the pointer what can be done with what is under it, by the meanings that CSS gives the
    /// cursors. This is for all controls that have not said it themselves: those say more, as they know
    /// which part of them it is on.
    fn show_cursor(&self, ctx: &egui::Context) {
        if ctx.output(|o| o.cursor_icon) != egui::CursorIcon::Default {
            return;
        }
        let (hovered, under) = ctx.interaction_snapshot(|i| (i.hovered.clone(), i.contains_pointer.clone()));
        // What only catches clicks, such as the ground of a menu, cannot have the focus.
        let control = |id: &egui::Id| {
            ctx.read_response(*id).filter(|r| r.sense.is_focusable() && r.sense.interactive() && self.canvas.id != Some(*id))
        };
        if let Some(r) = hovered.iter().filter_map(control).find(egui::Response::enabled) {
            ctx.set_cursor_icon(match (r.sense.senses_click(), r.sense.senses_drag()) {
                (true, false) => egui::CursorIcon::PointingHand,
                // Sliders.
                (false, _) => egui::CursorIcon::ResizeHorizontal,
                // The fields of the colour picker.
                (true, true) => egui::CursorIcon::Crosshair,
            });
        } else if under.iter().filter_map(control).any(|r| !r.enabled()) {
            ctx.set_cursor_icon(egui::CursorIcon::NotAllowed);
        }
    }

    fn panels(&mut self, ui: &mut Ui, panel: Frame, out: &mut Actions) {
        Panel::top("top").frame(panel).exact_size(42.0).show(ui, |ui| self.top_bar(ui, out));
        if self.engine.ui.dev_tools {
            Panel::left("dev").frame(panel).default_size(330.0).size_range(260.0..=560.0).show(ui, |ui| {
                self.dev.show(ui, &self.engine, out);
            });
        }
        self.docks(ui, out);
    }

    fn picture(&mut self, ui: &mut Ui, out: &mut Actions) {
        egui::CentralPanel::default().frame(Frame::new().fill(theme::BACKDROP)).show(ui, |ui| {
            self.canvas.show(ui, &self.engine, &mut self.images, out);
            self.messages(ui, out);
        });
    }

    fn top_bar(&mut self, ui: &mut Ui, out: &mut Actions) {
        let engine = &self.engine;
        ui.horizontal_centered(|ui| {
            let films = Button::new(format!("{}  Projects", icon::SQUARES_FOUR));
            if ui.add(films).on_hover_text("All projects, and new ones").accessible_name("Projects").clicked() {
                out.push(Action::Ui { ui: UiState { dialog: Some(Dialog::Films), ..engine.ui.clone() } });
            }
            // Always as wide, so that a longer name moves nothing.
            let room = if ui.available_width() > 1000.0 { 24 } else { 12 };
            let name = format!("{}  {}", in_order(&shorten(&engine.project.name, room)), icon::CARET_DOWN);
            let name = Button::new(RichText::new(name).strong()).min_size(vec2(room as f32 * 7.0, 0.0));
            MenuButton::from_button(name)
                .ui(ui, |ui| project_menu(ui, engine, &mut self.dialogs, self.headless, out))
                .0
                .accessible_name("Project menu");
            ui.separator();
            if icon_button(ui, icon::ARROW_U_UP_LEFT, "Undo", false, engine.can_undo()).clicked() {
                out.push(Action::Undo);
            }
            if icon_button(ui, icon::ARROW_U_UP_RIGHT, "Redo", false, engine.can_redo()).clicked() {
                out.push(Action::Redo);
            }
            ui.separator();
            camera_menu(ui, engine, out);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let state = &engine.ui;
                let toggle = |f: &dyn Fn(&mut UiState)| {
                    let mut ui = state.clone();
                    f(&mut ui);
                    Action::Ui { ui }
                };
                dock::layout_menu(ui, engine, &mut self.dialogs, out);
                if icon_button(ui, icon::SIDEBAR_SIMPLE, &engine.hint("Show or hide the side panels", Command::SidePanels), state.inspector, true).clicked() {
                    out.push(toggle(&|s| s.inspector = !s.inspector));
                }
                if icon_button(ui, icon::KEYBOARD, &engine.hint("Keyboard shortcuts", Command::ShowShortcuts), false, true).clicked() {
                    out.push(toggle(&|s| s.dialog = Some(Dialog::Keys)));
                }
                if icon_button(ui, icon::ARROWS_OUT, &engine.hint("Monitor view: viewer only, with a large readout", Command::Monitor), false, true).clicked() {
                    out.push(toggle(&|s| s.big = true));
                }
                if icon_button(ui, icon::GEAR_SIX, "Settings", false, true).clicked() {
                    out.push(toggle(&|s| s.dialog = Some(Dialog::Settings)));
                }
                ui.separator();
                let export = Button::new(format!("{}  Export", icon::EXPORT));
                if ui.add_enabled(engine.has_film(), export).accessible_name("Export").clicked() {
                    out.push(toggle(&|s| s.dialog = Some(Dialog::Export)));
                }
                updates::button(ui, engine, out);
            });
        });
    }

    /// Problems, for the simple view.
    fn troubles(&self, ui: &mut Ui) {
        let worst = self.engine.notices.iter().rfind(|n| n.level == Level::Error);
        if let Some(notice) = worst {
            let at = ui.max_rect().center_top() + vec2(0.0, 20.0);
            egui::Area::new(egui::Id::unique("trouble")).pivot(egui::Align2::CENTER_TOP).fixed_pos(at).show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).inner_margin(16.0).show(ui, |ui| {
                    ui.set_max_width(520.0);
                    ui.label(RichText::new(&notice.text).size(18.0));
                });
            });
        }
    }

    /// Running jobs and notices, stacked in the corner of the picture.
    fn messages(&self, ui: &mut Ui, out: &mut Actions) {
        let engine = &self.engine;
        if engine.jobs.is_empty() && engine.notices.is_empty() {
            return;
        }
        // Above an open dialog, and clear of its buttons.
        let (corner, at, order) = if engine.ui.dialog.is_some() {
            (egui::Align2::CENTER_TOP, ui.ctx().content_rect().center_top() + vec2(0.0, 8.0), egui::Order::Tooltip)
        } else {
            let at = ui.max_rect().shrink(14.0).right_bottom();
            (egui::Align2::RIGHT_BOTTOM, at, egui::Order::Foreground)
        };
        let small = engine.ui.dialog.is_none() && ui.max_rect().height() < 260.0;
        let width = (ui.max_rect().width() - 28.0).min(340.0);
        // In a narrow viewer they are as narrow, or they would lie over the panel beside it.
        let card_width = if engine.ui.dialog.is_some() { 316.0 } else { (width - 24.0).max(150.0) };
        egui::Area::new(egui::Id::unique("messages"))
            .pivot(corner)
            .fixed_pos(at)
            .order(order)
            .show(ui.ctx(), |ui| {
                ui.set_max_width(340.0);
                let card = Frame::popup(ui.style()).inner_margin(Margin::symmetric(12, 9));
                for notice in &engine.notices {
                    if small && notice.path.is_none() {
                        // In one line if it can be, or it would hide the picture.
                        Frame::popup(ui.style()).inner_margin(Margin::symmetric(8, 3)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let undo = engine.can_take_back(notice);
                                let room = (width - if undo { 100.0 } else { 50.0 }).max(80.0);
                                ui.scope(|ui| {
                                    ui.set_max_width(room);
                                    ui.add(egui::Label::new(&notice.text).wrap());
                                });
                                if undo && ui.link("Undo").clicked() {
                                    out.push(Action::Undo);
                                }
                                if ui.add(Button::new(icon::X).frame(false)).accessible_name("Dismiss").clicked() {
                                    out.push(Action::Dismiss { id: notice.id });
                                }
                            });
                        });
                        continue;
                    }
                    card.show(ui, |ui| {
                        ui.set_width(card_width);
                        ui.horizontal_top(|ui| {
                            let (symbol, color) = match notice.level {
                                Level::Info => (icon::CHECK_CIRCLE, theme::TEXT),
                                Level::Warn => (icon::WARNING_CIRCLE, ACCENT),
                                Level::Error => (icon::WARNING_CIRCLE, LIVE),
                            };
                            ui.label(RichText::new(symbol).size(17.0).color(color));
                            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                let close = Button::new(icon::X).frame(false);
                                if ui.add(close).accessible_name("Dismiss").clicked() {
                                    out.push(Action::Dismiss { id: notice.id });
                                }
                                ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                                    ui.add(egui::Label::new(&notice.text).wrap());
                                    if engine.can_take_back(notice) && ui.link("Undo").clicked() {
                                        out.push(Action::Undo);
                                    }
                                    if let Some(path) = &notice.path {
                                        self.finished(ui, path);
                                    }
                                });
                            });
                        });
                    });
                }
                for job in &engine.jobs {
                    card.show(ui, |ui| {
                        ui.set_width(card_width);
                        ui.horizontal(|ui| {
                            ui.label(&job.label);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("Cancel").clicked() {
                                    out.push(Action::CancelJob { id: job.id });
                                }
                                ui.weak(format!("{:.0}%", job.progress.get() * 100.0));
                            });
                        });
                        ui.add(egui::ProgressBar::new(job.progress.get()).desired_height(5.0).fill(ACCENT));
                    });
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                }
            });
    }

    /// What to do with a film that was exported.
    fn finished(&self, ui: &mut Ui, path: &std::path::Path) {
        // Without a window there is nobody to show things to.
        let quiet = self.headless;
        ui.horizontal(|ui| {
            if path.is_file() && ui.button(format!("{}  Watch", icon::PLAY)).clicked() && !quiet {
                share::play(path);
            }
            if path.is_file() {
                let send = ui.menu_button(format!("{}  Share", icon::PAPER_PLANE_TILT), |ui| {
                    let ways = if quiet { share::Way::ALL.to_vec() } else { share::ways(path) };
                    for way in &ways {
                        if ui.button(way.name()).clicked() && !quiet {
                            share::send(*way, path);
                        }
                    }
                    if ways.is_empty() {
                        ui.weak("Show the file and share it from there.");
                    }
                });
                send.response.on_hover_text("Share the exported file");
            }
            if ui.button("Show the file").clicked() {
                reveal(path);
            }
        });
    }

    fn dropped_files(&mut self, ctx: &egui::Context, out: &mut Actions) {
        let mut paths: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect());
        paths.extend(self.control.iter_mut().flat_map(Control::take_dropped));
        // In the dialog for layers, pictures are meant to be some.
        let layers = self.engine.ui.dialog == Some(Dialog::ImportOverlay);
        let (videos, pictures): (Vec<_>, Vec<_>) =
            paths.into_iter().partition(|p| layers || files::is_video(p) || files::is_sound(p));
        if !pictures.is_empty() {
            out.push(Action::ImportFrames { paths: pictures });
        }
        // Through the dialog, because nobody wants all of an hour long video.
        if !videos.is_empty() {
            self.dialogs.offer(videos);
            out.push(Action::Ui { ui: UiState { dialog: Some(Dialog::ImportOverlay), ..self.engine.ui.clone() } });
        }
    }

    /// Keyboard shortcuts. Handled before any widget sees the keys, because a focused button
    /// would take the space bar for itself.
    fn keys(&mut self, ctx: &egui::Context, out: &mut Actions) {
        if self.cancel_drag(ctx) {
            return;
        }
        if self.dialogs.assign_key(ctx, &self.engine, out) || self.engine.ui.dialog.is_some() || self.dialogs.renaming() {
            return;
        }
        if ctx.text_edit_focused() || egui::Popup::is_any_open(ctx) {
            return;
        }
        let shortcuts = self.engine.settings.shortcuts.clone();
        let focused = ctx.memory(|m| m.focused().is_some());
        let mut pressed = Vec::new();
        let mut said = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|event| {
                let &Event::Key { key, pressed: true, repeat, modifiers, .. } = event else { return true };
                let command = shortcuts.command(key, modifiers);
                // A button that has the focus is pressed with Enter, or with Space where that does nothing else.
                let for_button = focused && (matches!(key, Key::Enter | Key::Escape) || key == Key::Space && command.is_none());
                let wanted = command == Some(Command::Capture) || key != Key::Tab && !for_button;
                if wanted {
                    pressed.push((key, repeat, command));
                }
                !wanted
            });
        });
        if !pressed.is_empty() {
            // Or the arrows would also walk from button to button.
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        for (key, repeat, command) in pressed {
            let capture = command == Some(Command::Capture);
            if self.engine.recording().is_some() {
                // Only its end matters now.
                // Esc keeps it, too. It can be deleted afterwards, but not said again.
                if !repeat && (capture || command == Some(Command::Play) || matches!(key, Key::Enter | Key::Escape)) {
                    out.push(Action::StopRecording { keep: true });
                }
                continue;
            }
            // Enter may take pictures, but first it finishes the path that is being drawn.
            if capture && !(self.canvas.drawing() && key == Key::Enter) {
                // Holding the key down must not fill the project with pictures.
                if !repeat && self.engine.playing() {
                    self.stopped = Some(std::time::Instant::now());
                    out.push(Action::Stop);
                } else if !repeat && self.stopped.is_none_or(|at| at.elapsed() > AFTER_STOP) {
                    out.push(Action::Capture);
                }
            } else if !self.canvas.key(key, command, &self.engine, out) {
                let first = out.len();
                match command {
                    _ if key == Key::Escape => self.escape(out),
                    Some(command) if !repeat || command.repeats() => self.run(command, out),
                    _ => {}
                }
                said.extend(out[first..].iter().filter_map(|a| switched(a, &shortcuts)));
            }
        }
        for text in said {
            self.engine.say(&text);
        }
    }

    /// Shows the picture before for as long as F is held down. A tap on it blinks between the two
    /// slowly, until the next tap: for putting something back where it was with both hands.
    fn flip(&mut self, ctx: &egui::Context, out: &mut Actions) {
        // Slower than what can harm anyone, which begins at three a second.
        const BLINK: f64 = 0.8;
        const TAP: f64 = 0.3;
        if self.engine.recording().is_some() {
            (self.flip.blinking, self.flip.down, self.now.blinking) = (None, None, false);
            if std::mem::take(&mut self.flip.on) {
                out.push(Action::Flip { on: false });
            }
            return;
        }
        let elsewhere = std::mem::take(&mut self.flip.elsewhere);
        let keys = &self.engine.settings.shortcuts;
        let now = ctx.input(|i| i.time);
        let quiet = self.engine.ui.dialog.is_none() && !self.dialogs.renaming() && !ctx.text_edit_focused();
        let down = quiet && (ctx.input(|i| keys.is_down(Command::Flip, i)) || self.now.flip || elsewhere.0);
        let tapped = ctx.input(|i| keys.is_pressed(Command::Flip, i)) || elsewhere.1;
        match (self.flip.down, down) {
            (None, true) => {
                self.flip.down = Some(now);
                self.flip.stop = self.flip.blinking.take().is_some();
            }
            (Some(since), false) => {
                self.flip.down = None;
                if now - since < TAP && !self.flip.stop {
                    self.flip.blinking = Some(now);
                }
            }
            // Pressed and let go within one UI frame.
            (None, false) if tapped && quiet => {
                self.flip.blinking = if self.flip.blinking.is_some() { None } else { Some(now) };
            }
            _ => {}
        }
        if std::mem::take(&mut self.now.still) || self.engine.ui.dialog.is_some() || self.flip.at != self.engine.pos {
            self.flip.blinking = None;
        }
        self.flip.at = self.engine.pos;
        if self.engine.playing() || !self.engine.can_flip() || self.flip.shots != self.engine.project.frames.len() {
            self.flip.blinking = None;
        }
        self.flip.shots = self.engine.project.frames.len();
        self.now.blinking = self.flip.blinking.is_some();
        let on = down || self.flip.blinking.is_some_and(|since| (((now - since) / BLINK) as u64).is_multiple_of(2));
        if self.flip.blinking.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if on != self.flip.on {
            self.flip.on = on;
            out.push(Action::Flip { on });
        }
    }

    /// Leaves whatever is the innermost thing one is in.
    fn escape(&mut self, out: &mut Actions) {
        let engine = &self.engine;
        if self.flip.blinking.is_some() {
            self.flip.blinking = None;
        } else if engine.timer_at.is_some() {
            out.push(Action::SetTimer { seconds: None });
        } else if engine.ui.big {
            out.push(Action::Ui { ui: UiState { big: false, ..engine.ui.clone() } });
        } else if engine.retaking() {
            out.push(Action::KeepOld);
        } else {
            out.extend(engine.notices.iter().filter(|n| n.path.is_some()).map(|n| Action::Dismiss { id: n.id }));
            out.push(Action::SelectFrames { range: None });
            out.push(Action::Select { item: Selected::None });
        }
    }

    /// What a key does that was given to this command.
    fn run(&mut self, command: Command, out: &mut Actions) {
        let engine = &self.engine;
        let project = &engine.project;
        let frame = match engine.slot() {
            Slot::Frame(i) => Some(i),
            Slot::Live | Slot::Empty(_) => None,
        };
        let open = |dialog| Action::Ui { ui: UiState { dialog: Some(dialog), ..engine.ui.clone() } };
        let filmed = engine.has_film();
        match command {
            // Where keys are read, and where they are held down.
            Command::Capture | Command::Flip => {}
            Command::PlayLastSecond => out.push(if engine.playing() { Action::Stop } else { Action::PlayEnd }),
            Command::Live => out.push(Action::GotoLive),
            Command::Retake => out.extend(frame.map(|frame| Action::RetakeFrame { frame })),
            Command::VoiceTrigger => out.push(Action::SetVoiceTrigger { on: engine.hearing().is_none(), word: None }),
            Command::Play => out.push(Action::TogglePlay),
            Command::StepBack => out.push(Action::Step { by: -1 }),
            Command::StepForward => out.push(Action::Step { by: 1 }),
            Command::JumpBack => out.push(Action::Step { by: -10 }),
            Command::JumpForward => out.push(Action::Step { by: 10 }),
            Command::First => out.push(Action::Goto { pos: 0 }),
            Command::Last => {
                // To the live view, or to where the film ends if that is later.
                let end = project.pos_at(project.film_length(project.view) as i64 - 1).max(0) as usize;
                out.push(Action::Goto { pos: end.max(project.frames.len()) });
            }
            Command::SetIn | Command::SetOut => {
                let time = project.time_of(engine.slot());
                let inside = engine.slot() != Slot::Live && time < project.film_length(project.view);
                if let Some((a, b)) = project.play_range().filter(|_| inside) {
                    let (first, last) = frame.map_or((time, time), |i| project.held(i));
                    let range = if command == Command::SetIn { [first, b.max(last)] } else { [a.min(first), last] };
                    out.push(Action::SetRange { range: Some(range) });
                }
            }
            Command::Slower | Command::Faster => {
                let speeds = [4.0, 6.0, 8.0, 10.0, 12.0, 15.0, 18.0, 24.0, 25.0, 30.0];
                let next = if command == Command::Faster {
                    speeds.into_iter().find(|s| *s > project.fps + 0.01)
                } else {
                    speeds.into_iter().rev().find(|s| *s < project.fps - 0.01)
                };
                out.extend(next.map(|fps| Action::SetFps { fps }));
            }
            Command::PlayAll => out.push(Action::SetPlayAll { on: !project.play_all }),
            // What flies past is not what one means.
            Command::Delete if engine.playing() => out.push(Action::Stop),
            Command::Delete => out.extend(delete_near(engine)),
            Command::Duplicate if engine.picked.is_none() && engine.chosen().is_some() => {
                out.extend(engine.chosen().map(|o| Action::DuplicateOverlay { id: o.id }));
            }
            Command::Duplicate => {
                if let Some((from, to)) = engine.picked.or(frame.map(|i| project.held(i))) {
                    out.push(Action::DuplicateFrames { from, to });
                }
            }
            Command::HoldLonger | Command::HoldShorter => {
                if let Some((first, length)) = engine.held_sketch() {
                    let frames = if command == Command::HoldShorter { length - 1 } else { length + 1 };
                    if frames > 0 {
                        out.push(Action::HoldSketch { id: None, frame: Some(first), frames: frames as u32 });
                    }
                } else if let Some((first, last)) = project.frame_near(engine.slot()).map(|i| project.held(i)) {
                    let frames = last - first + 1;
                    let frames = if command == Command::HoldShorter { frames - 1 } else { frames + 1 };
                    if frames > 0 {
                        out.push(Action::Hold { frame: Some(first), frames });
                    }
                }
            }
            Command::MoveEarlier => out.extend(moved(engine, false)),
            Command::MoveLater => out.extend(moved(engine, true)),
            Command::AddMarker => {
                if let Some(i) = frame {
                    let first = project.held(i).0;
                    let pinned = project.frames[first].pin.is_some();
                    if !engine.ui.big && (engine.playing() || !pinned) {
                        // What is wrong can be typed at once, also while the film goes on.
                        self.now.note = Some((project.frames[first].id, true));
                    }
                    if !engine.playing() || !pinned {
                        out.push(Action::Pin { frame: Some(i), note: (!pinned).then(String::new) });
                    }
                }
            }
            Command::NextMarker => out.push(Action::NextPin),
            Command::SelectTool => out.push(Action::SetTool { tool: Tool::Select }),
            Command::Pen => out.push(Action::SetTool { tool: Tool::Pen }),
            Command::Draw | Command::Eraser => {
                let (mut brush, drawing) = (engine.settings.brush, engine.tool == Tool::Draw);
                let erasing = brush.shape == BrushShape::Eraser;
                let wanted = command == Command::Eraser && !(drawing && erasing);
                if command == Command::Draw && drawing && !erasing {
                    return out.push(Action::SetTool { tool: Tool::Select });
                }
                if wanted != erasing {
                    brush.shape = if wanted { BrushShape::Eraser } else { BrushShape::Pencil };
                    out.push(Action::SetBrush { brush });
                }
                out.extend((!drawing).then_some(Action::SetTool { tool: Tool::Draw }));
            }
            Command::BrushSmaller | Command::BrushLarger => {
                let mut brush = engine.settings.brush;
                *brush.size() *= if command == Command::BrushLarger { 1.25 } else { 0.8 };
                brush.sanitize();
                out.push(Action::SetBrush { brush });
            }
            Command::RepeatSketch => {
                if let Some(o) = engine.chosen().filter(|o| o.is_sketch() && !o.sketched_on(engine.time())) {
                    out.push(Action::MoveSketch { id: Some(o.id), from: engine.time() - 1, to: engine.time(), copy: true });
                }
            }
            Command::BlankSketch => {
                if let Some(o) = engine.chosen().filter(|o| o.is_sketch()) {
                    out.push(Action::Draw { id: Some(o.id), frame: None, strokes: Vec::new(), replace: true });
                }
            }
            Command::Split => out.push(Action::CutOverlay { id: None, at: None }),
            Command::LayerForward | Command::LayerBackward => {
                if let Selected::Overlay(id) = engine.selected
                    && let Some(row) = project.overlay(id).map(|o| o.row)
                {
                    let to = if command == Command::LayerForward { row.checked_sub(1) } else { Some(row + 1).filter(|to| *to < project.rows()) };
                    out.extend(to.map(|to| Action::MoveLayer { row, to }));
                }
            }
            Command::AddKeyframe => {
                // For what moves already, or else for where it is and how.
                if let Some(o) = engine.chosen().filter(|o| !o.is_sound()) {
                    let animated: Vec<Property> = o.keyframes.animated().collect();
                    let properties = if animated.is_empty() { &o.properties()[..3] } else { &animated[..] };
                    // At once, to undo at once.
                    let mut keyframes = o.keyframes.clone();
                    properties.iter().for_each(|p| keyframes.set(*p, engine.time() - o.start, o.value(*p, engine.time() as f64)));
                    out.push(Action::PutKeyframes { layers: vec![LayerKeyframes { id: o.id, keyframes }], select: None });
                }
            }
            Command::EasyEase if engine.keyed.is_empty() => {}
            Command::EasyEase => out.push(Action::InterpolateKeyframes { keys: None, how: Interpolation::Ease }),
            Command::PreviousKeyframe | Command::NextKeyframe => out.push(Action::StepKeyframe { forward: command == Command::NextKeyframe }),
            Command::Graph => {
                let on = !dock::is_open(engine, Pane::Graph);
                out.push(Action::ShowPanel { panel: Pane::Graph, on });
            }
            Command::Onion => {
                let onion = Onion { enabled: !project.onion.enabled, ..project.onion };
                out.push(Action::SetOnion { onion });
            }
            Command::Grid => out.push(Action::ShowGrid { on: !project.show_grid }),
            Command::Layers => out.push(Action::ShowOverlays { on: !project.show_overlays }),
            Command::Deflicker => out.push(Action::SetEvenBrightness { on: !project.even_brightness }),
            Command::Monitor => out.push(Action::Ui { ui: UiState { big: !engine.ui.big, ..engine.ui.clone() } }),
            Command::Fit => self.timeline.fit(),
            Command::SidePanels => out.push(Action::Ui { ui: UiState { inspector: !engine.ui.inspector, ..engine.ui.clone() } }),
            Command::Undo => out.push(Action::Undo),
            Command::Redo => out.push(Action::Redo),
            Command::NewProject => out.push(open(Dialog::NewFilm)),
            Command::Projects => out.push(open(Dialog::Films)),
            Command::Import => self.dialogs.pick_pictures(self.headless, false, out),
            Command::Export => out.extend(filmed.then(|| open(Dialog::Export))),
            Command::Settings => out.push(open(Dialog::Settings)),
            Command::ShowShortcuts => out.push(open(Dialog::Keys)),
            Command::Angle1 | Command::Angle2 | Command::Angle3 | Command::Angle4 | Command::Angle5 | Command::Angle6 | Command::Angle7
            | Command::Angle8 | Command::Angle9 => {
                let angle = command.angle().and_then(|n| project.angle_ids().nth(n));
                out.extend(angle.map(|angle| Action::ShowAngle { angle }));
            }
        }
    }
}

/// What to say when a key has switched something that is easy to miss.
fn switched(action: &Action, keys: &Shortcuts) -> Option<String> {
    let onoff = |what: &str, on: bool, command| Some(keys.hint(&format!("{what} {}", if on { "on" } else { "off" }), command));
    match action {
        Action::SetOnion { onion } => onoff("Onion skinning", onion.enabled, Command::Onion),
        Action::SetEvenBrightness { on } => onoff("Deflicker", *on, Command::Deflicker),
        Action::ShowGrid { on } => onoff("Grid", *on, Command::Grid),
        Action::ShowOverlays { on } => onoff("Layers", *on, Command::Layers),
        Action::SetPlayAll { on } => Some(keys.hint(if *on { "Playing all layers" } else { "Playing film only" }, Command::PlayAll)),
        Action::SetFps { fps } => Some(format!("{fps} fps")),
        Action::SetBrush { brush } => {
            let mut brush = *brush;
            let what = if brush.shape == BrushShape::Eraser { "Eraser" } else { "Brush" };
            Some(format!("{what} {:.1}%", *brush.size() * 100.0))
        }
        Action::SetRange { range: Some([a, b]) } => Some(format!("In {}, out {}", a + 1, b + 1)),
        _ => None,
    }
}

/// Moves the picture that is shown, or those that are picked, past the one before or after.
fn moved(engine: &Engine, later: bool) -> Option<Action> {
    let project = &engine.project;
    let Slot::Frame(i) = engine.slot() else { return None };
    let (from, to) = engine.picked.unwrap_or(project.held(i));
    let pos = if later {
        let next = Some(to + 1).filter(|n| *n < project.frames.len())?;
        project.pos_of(Slot::Frame(project.held(next).1)) + 1
    } else {
        project.pos_of(Slot::Frame(project.held(from.checked_sub(1)?).0))
    };
    Some(Action::MoveFrames { from, to, pos })
}

/// What Delete does here, which the button for it names: what was chosen last, the picture that is
/// shown, or on the live view the last one taken, as a hand in the shot is noticed after the click.
fn delete_near(engine: &Engine) -> Option<Action> {
    let project = &engine.project;
    if engine.retaking() && engine.slot() == Slot::Live {
        // This try, not a picture that happens to be near.
        return Some(Action::KeepOld);
    }
    if engine.keys_come_first() {
        return Some(Action::DeleteKeyframes { keys: None });
    }
    if engine.sketch_comes_first() {
        // While one draws, never the whole layer.
        return engine.shown_sketch().map(|(frame, _)| Action::DeleteSketch { id: None, frame: Some(frame) });
    }
    if let (None, Selected::Overlay(id)) = (engine.picked, engine.selected) {
        return Some(Action::DeleteOverlay { id });
    }
    let (from, to) = match (engine.picked, engine.slot()) {
        (Some(picked), _) => picked,
        (None, Slot::Live | Slot::Frame(_)) => project.held(project.frame_near(engine.slot())?),
        (None, Slot::Empty(_)) => return None,
    };
    Some(Action::DeleteFrames { from, to })
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        App::logic(self, ctx);
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }
    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        self.feed(input);
    }
    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        self.see(output);
    }
}

fn project_menu(ui: &mut Ui, engine: &Engine, dialogs: &mut dialogs::Dialogs, headless: bool, out: &mut Actions) {
    ui.set_min_width(230.0);
    let item = |ui: &mut Ui, text: &str, command: Option<Command>| {
        let key = command.map(|c| engine.key(c)).unwrap_or_default();
        let button = Button::new(text);
        let button = if key.is_empty() { button } else { button.shortcut_text(key) };
        ui.add(button).clicked()
    };
    let open = |dialog| Action::Ui { ui: UiState { dialog: Some(dialog), ..engine.ui.clone() } };
    if item(ui, "New project…", Some(Command::NewProject)) {
        out.push(open(Dialog::NewFilm));
    }
    if item(ui, "Projects…", Some(Command::Projects)) {
        out.push(open(Dialog::Films));
    }
    ui.separator();
    if item(ui, "Rename…", None) {
        dialogs.rename(&engine.project.name);
    }
    if item(ui, "Duplicate project…", None) {
        dialogs.save_as(headless, &engine.project.name, out);
    }
    if engine.dir.exists() && item(ui, "Show project folder", None) {
        reveal(&engine.dir);
    }
    ui.separator();
    if item(ui, "Import images…", Some(Command::Import)) {
        dialogs.pick_pictures(headless, false, out);
    }
    if item(ui, "Import image sequence folder…", None) {
        dialogs.pick_pictures(headless, true, out);
    }
    if engine.dir.exists() && item(ui, "Deleted frames…", None) {
        out.push(open(Dialog::TakenOut));
    }
    if ui.add_enabled_ui(engine.has_film(), |ui| item(ui, "Export…", Some(Command::Export))).inner {
        out.push(open(Dialog::Export));
    }
    ui.separator();
    ui.weak("Saved automatically");
}

fn camera_menu(ui: &mut Ui, engine: &Engine, out: &mut Actions) {
    let on = engine.camera().is_some();
    let symbol = if on { icon::VIDEO_CAMERA } else { icon::VIDEO_CAMERA_SLASH };
    let roomy = ui.available_width() > 560.0;
    let menu = ui.menu_button(format!("{symbol}  {}", shorten(engine.camera_name(), if roomy { 22 } else { 10 })), |ui| {
        ui.set_min_width(240.0);
        for camera in &engine.cameras {
            let chosen = engine.camera() == Some(&camera.id);
            let (text, free) = camera_line(engine, camera);
            if ui.add_enabled(free, Button::selectable(chosen, text)).accessible_name(&camera.name).clicked() {
                out.push(Action::SelectCamera { id: Some(camera.id.clone()) });
            }
        }
        if ui.add(Button::selectable(!on, format!("{}  No camera", icon::VIDEO_CAMERA_SLASH))).accessible_name("No camera").clicked() {
            out.push(Action::SelectCamera { id: None });
        }
        ui.separator();
        ui.menu_button("Add another angle", |ui| angles::add_menu(ui, engine, out));
        if ui.button("Connect a camera or phone…").clicked() {
            out.push(Action::Ui { ui: UiState { dialog: Some(Dialog::Cameras), ..engine.ui.clone() } });
        }
    });
    // Look for newly plugged in ones whenever the menu opens.
    if menu.response.clicked() {
        out.push(Action::RefreshCameras);
    }
    menu.response.accessible_name("Camera menu");
    if let Some(frame) = engine.live_frame().filter(|_| roomy) {
        let label = ui.label(RichText::new(format!("{} × {}", frame.width, frame.height)).color(WEAK).small());
        if engine.takes_photos() {
            label.on_hover_text("Live view resolution. Frames are captured at the camera's full resolution.");
        }
    }
}

/// A camera in a list, and whether it can be chosen for the angle that is shown.
fn camera_line(engine: &Engine, camera: &CameraInfo) -> (String, bool) {
    let text = format!("{}  {}", camera_icon(camera.kind), shorten(&camera.name, 40));
    match engine.angle_with(&camera.id).filter(|user| *user != engine.project.view) {
        Some(user) => (format!("{text}  ({})", shorten(engine.project.angle_name(user), 18)), false),
        None => (text, true),
    }
}

fn camera_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Webcam => icon::WEBCAM,
        Kind::Continuity | Kind::Phone => icon::DEVICE_MOBILE_CAMERA,
        Kind::Dslr => icon::CAMERA,
        Kind::Network => icon::BROADCAST,
        Kind::Simulated => icon::FLASK,
    }
}

fn shorten(text: &str, most: usize) -> String {
    if text.chars().count() <= most { text.into() } else { text.chars().take(most - 1).chain(['…']).collect() }
}

/// Set when there is no window: then nobody is there to show anything to.
static UNSEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Shows a file in the file manager.
fn reveal(path: &std::path::Path) {
    if UNSEEN.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut command = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(path);
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("explorer");
        let mut select = std::ffi::OsString::from("/select,");
        select.push(path);
        c.arg(select);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(if path.is_dir() { path } else { path.parent().unwrap_or(path) });
        c
    };
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || child.wait());
    }
}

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

/// The panels that can be sections of a stack, as they are called in the settings and in actions.
pub const SECTIONS: [(Pane, &str); 5] =
    [(Pane::Layer, "layer"), (Pane::Onion, "onion"), (Pane::Shot, "shot"), (Pane::Markers, "markers"), (Pane::Angles, "angles")];

#[cfg(test)]
mod tests {
    use super::in_order;

    #[test]
    fn names_from_right_to_left_keep_their_order() {
        assert_eq!(in_order("Theo's fox"), "Theo's fox");
        assert_eq!(in_order("الثعلب والقمر"), "والقمر الثعلب");
        assert_eq!(in_order("فيلم by Amina K"), "by Amina K فيلم");
    }
}
