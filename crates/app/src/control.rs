//! The control API: lets a script or an agent drive the app over HTTP on this computer. `stopenmotion do` and
//! `stopenmotion mcp` use it. It listens on a socket file that only the user can open, unless Settings turns
//! that off, and with `--control` on a port too. GET / describes it.

use crate::action::{Action, Simulated};
use crate::agent::catalog;
use crate::agent::picture::{self, Of, Source};
use crate::engine::Engine;
use eframe::egui::{self, Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, TouchPhase, accesskit, vec2};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, Server};

pub const HELP: &str = "\
stopenmotion control API

GET  /summary             the project, playhead, camera, layers, jobs and notices in short
GET  /state               everything the app knows. ?path=project.frames.0-9 = only that part
GET  /events?since=SEQ    the event log, from after event SEQ
GET  /screenshot          PNG of the window
GET  /picture?of=live     JPEG of what the camera sees. of=12: a frame; 0-23 or all: many on one sheet; viewer or
                          window: as on screen. &size=1024 longest side, &angle=0
GET  /ui                  what is on screen: role, label, value and rectangle of each element
GET  /actions             every action, with its JSON schema and examples. ?find=words = only those
POST /action              one action or a list of them, as JSON. They stop at the first that fails
POST /simulate            put the app in a state (scratch project): {\"frames\":24,\"pos\":5,...}
POST /input               one or a list of: {\"click\":\"Label\"} {\"click\":[x,y]} {\"double_click\":..} {\"right_click\":..}
                          {\"key\":\"Space\",\"modifiers\":[\"shift\"]} {\"text\":\"abc\"} {\"move\":[x,y]}
                          {\"drag\":{\"from\":[x,y],\"to\":[x,y],\"modifiers\":[\"alt\"]}} {\"scroll\":{\"at\":[x,y],\"by\":[0,-50]}}
                          {\"press\":[x,y]} then {\"move\":[x,y]} and {\"release\":[x,y]}: a drag in steps
                          {\"drop\":[\"/path/to/file\"]}
POST /quit                close the app

POSTs answer once the app has settled: work done, pictures loaded, input handled (at most 120 s).
Add ?wait=0 for an answer at once, or ?wait=600 to wait longer; ?brief=1 for the summary instead of the state.
Modifiers: shift, alt, ctrl, command. Frames count from 0.
";

const PATIENCE: Duration = Duration::from_secs(120);
/// How long nothing may be drawn before it says that the window is hidden.
const UNSEEN: Duration = Duration::from_secs(6);
const HIDDEN: &str = "The window is hidden or fully covered, so nothing is drawn. Bring it to the front, or use what \
                      works without it: actions, the state, and pictures of frames and of the live view";

enum Ask {
    State(Option<String>),
    Summary,
    Events(u64),
    Screenshot,
    Picture { of: Of, size: u32, angle: Option<u64> },
    Ui,
    /// Checked already; they are read again when it is known what they leave out.
    Actions(Vec<Value>),
    Input(Vec<Input>),
    Quit,
}

enum Reply {
    Json(u16, Value),
    /// Made into a file by the thread that answers.
    Picture(Source, u32),
    /// The window, or this part of it in pixels. Without a size it is a PNG, as large as it is.
    Shot { image: Arc<egui::ColorImage>, crop: Option<[usize; 4]>, size: Option<u32> },
}

#[derive(Clone, Copy)]
struct Patience {
    /// None = answer at once.
    wait: Option<Duration>,
    /// The caller has said how long. Then it is no failure if something still goes on.
    chosen: bool,
    brief: bool,
}

struct Command {
    ask: Ask,
    patience: Patience,
    reply: Sender<Reply>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
struct Drag {
    from: [f32; 2],
    to: [f32; 2],
    #[serde(default)]
    modifiers: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scroll {
    at: [f32; 2],
    by: [f32; 2],
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum Target {
    At([f32; 2]),
    Label(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Input {
    Click { click: Target, #[serde(default)] modifiers: Vec<String> },
    DoubleClick { double_click: Target },
    RightClick { right_click: Target },
    Key { key: String, #[serde(default)] modifiers: Vec<String> },
    Text { text: String },
    Move { r#move: [f32; 2] },
    Drag { drag: Drag },
    /// Holds the mouse button down there, until `release`.
    Press { press: [f32; 2] },
    Release { release: [f32; 2] },
    Scroll { scroll: Scroll },
    Drop { drop: Vec<std::path::PathBuf> },
}

/// What someone waits for.
enum Want {
    /// How many actions were done, if that was asked for.
    Done(Option<usize>),
    Shot { viewer: bool, size: Option<u32> },
    Ui,
}

impl Input {
    fn by_label(&self) -> bool {
        use Input::*;
        matches!(self, Click { click: Target::Label(_), .. } | DoubleClick { double_click: Target::Label(_) } | RightClick { right_click: Target::Label(_) })
    }
}

struct Waiting {
    id: u64,
    reply: Sender<Reply>,
    errors: Vec<String>,
    patience: Patience,
    since: Instant,
    want: Want,
}

impl Waiting {
    /// Whether it needs the window to be drawn.
    fn looks(&self) -> bool {
        !matches!(self.want, Want::Done(Some(_)))
    }
}

/// The app's end of the API.
pub struct Control {
    commands: Receiver<Command>,
    waiting: Vec<Waiting>,
    /// With the request each belongs to.
    inputs: VecDeque<(u64, Input)>,
    /// Events by UI frame.
    batches: VecDeque<Vec<Event>>,
    input_errors: Vec<(u64, String)>,
    /// Files to drop on the window.
    dropped: Vec<std::path::PathBuf>,
    requests: u64,
    /// Whether input was fed that no frame has been drawn with. A hidden window draws none.
    undrawn: bool,
    /// What the pointer looks like.
    cursor: egui::CursorIcon,
    tree: Option<accesskit::TreeUpdate>,
    settled: u32,
    /// When the window was drawn last.
    seen: Instant,
    /// Whether requests through the socket are answered.
    allowed: Arc<AtomicBool>,
    socket: Option<PathBuf>,
}

impl Drop for Control {
    fn drop(&mut self) {
        if let Some(socket) = &self.socket {
            let _ = std::fs::remove_file(socket);
        }
    }
}

/// Where the socket of an app is that keeps its settings in this folder.
pub fn socket_dir(data: &Path) -> PathBuf {
    data.join("run")
}

/// A socket that only this user can open.
#[cfg(unix)]
fn listen(folder: &Path) -> Result<(Server, PathBuf), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let file = folder.join(format!("{}.sock", std::process::id()));
    let made = || {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
        // From an app that had this number before and crashed.
        let _ = std::fs::remove_file(&file);
        let server = Server::http_unix(&file)?;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(server)
    };
    made().map(|server| (server, file.clone())).map_err(|e| format!("Agents and scripts cannot reach the app: {}: {e}", file.display()))
}

#[cfg(not(unix))]
fn listen(_: &Path) -> Result<(Server, PathBuf), String> {
    Err("Agents and scripts reach the app only with --control on this system".into())
}

/// Where the window is, in points of the screen, and whether someone is in the middle of something.
fn window(ctx: &egui::Context) -> Value {
    let zoom = ctx.zoom_factor();
    let typing = ctx.text_edit_focused();
    ctx.input(|i| {
        let window = i.viewport();
        json!({
            "at": window.outer_rect.map(|r| [r.min.x * zoom, r.min.y * zoom]),
            "size": window.inner_rect.map(|r| [r.width() * zoom, r.height() * zoom]),
            "focused": window.focused,
            "in_use": typing || i.pointer.any_down(),
        })
    })
}

impl Control {
    /// Listens on a port, and on a socket in this folder, where they are given. `agents`: whether the socket answers.
    /// Returns the address of the port.
    pub fn start(port: Option<u16>, folder: Option<&Path>, agents: bool, ctx: &egui::Context) -> Result<(Control, Option<SocketAddr>), String> {
        let (tx, commands) = channel();
        let allowed = Arc::new(AtomicBool::new(agents));
        let answer = |server: Server, port: Option<u16>| {
            let (tx, ctx, allowed) = (tx.clone(), ctx.clone(), allowed.clone());
            std::thread::spawn(move || {
                for request in server.incoming_requests() {
                    let (tx, ctx, allowed) = (tx.clone(), ctx.clone(), allowed.clone());
                    std::thread::spawn(move || serve(request, port, &allowed, &tx, &ctx));
                }
            });
        };
        let mut address = None;
        if let Some(port) = port {
            let server = Server::http((Ipv4Addr::LOCALHOST, port))
                .map_err(|e| format!("Could not start the control API on port {port}: {e}"))?;
            address = server.server_addr().to_ip();
            // From the start, so that tests need not wait for it.
            ctx.enable_accesskit();
            answer(server, address.map(|a| a.port()));
        }
        let mut socket = None;
        match folder.map(listen) {
            Some(Ok((server, file))) => {
                socket = Some(file);
                answer(server, None);
            }
            Some(Err(e)) => eprintln!("{e}"),
            None => {}
        }
        let control = Control {
            commands,
            waiting: Vec::new(),
            inputs: VecDeque::new(),
            batches: VecDeque::new(),
            input_errors: Vec::new(),
            dropped: Vec::new(),
            requests: 0,
            undrawn: false,
            cursor: Default::default(),
            tree: None,
            settled: 0,
            seen: Instant::now(),
            allowed,
            socket,
        };
        Ok((control, address))
    }

    /// Describes the window from now on. It costs a little, so not before someone asks.
    fn look(&mut self, ctx: &egui::Context) {
        ctx.enable_accesskit();
        self.undrawn = true;
        ctx.request_repaint();
    }

    /// Call once per UI frame. `busy` = pictures are still loading.
    pub fn poll(&mut self, engine: &mut Engine, busy: bool, ctx: &egui::Context) {
        self.allowed.store(engine.settings.agents, Ordering::Relaxed);
        while let Ok(Command { ask, patience, reply }) = self.commands.try_recv() {
            let mut errors = Vec::new();
            let mut want = Want::Done(None);
            self.requests += 1;
            let id = self.requests;
            let say = |status, value| drop(reply.send(Reply::Json(status, value)));
            match ask {
                Ask::State(path) => {
                    let mut state = engine.state();
                    state["window"] = window(ctx);
                    state["cursor"] = json!(format!("{:?}", self.cursor));
                    match pick(state, path.as_deref().unwrap_or_default()) {
                        Ok(value) => say(200, value),
                        Err(e) => say(404, json!({ "ok": false, "errors": [e] })),
                    }
                    continue;
                }
                Ask::Summary => {
                    say(200, engine.summary());
                    continue;
                }
                Ask::Events(since) => {
                    say(200, json!(engine.log.since(since).collect::<Vec<_>>()));
                    continue;
                }
                Ask::Picture { of: Of::Viewer, .. } if engine.ui.dialog.is_some() => {
                    let e = "A dialog lies over the viewer. Close it first: {\"type\":\"ui\",\"ui\":{\"dialog\":null}}";
                    say(422, json!({ "ok": false, "errors": [e] }));
                    continue;
                }
                Ask::Picture { of: of @ (Of::Viewer | Of::Window), size, .. } => {
                    self.look(ctx);
                    want = Want::Shot { viewer: of == Of::Viewer, size: Some(size) };
                }
                Ask::Picture { of, size, angle } => {
                    match source(engine, &of, angle.unwrap_or(engine.project.view)) {
                        Ok(source) => drop(reply.send(Reply::Picture(source, size))),
                        Err(e) => say(422, json!({ "ok": false, "errors": [e] })),
                    }
                    continue;
                }
                Ask::Quit => {
                    say(200, json!({ "ok": true }));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    continue;
                }
                Ask::Ui => {
                    self.look(ctx);
                    want = Want::Ui;
                }
                Ask::Screenshot => {
                    self.look(ctx);
                    want = Want::Shot { viewer: false, size: None };
                }
                Ask::Actions(actions) => {
                    let mut done = 0;
                    // Later actions often build on earlier ones, so stop at the first failure.
                    for mut action in actions {
                        complete(engine, &mut action);
                        if let Err(e) = catalog::read(&action).and_then(|action| engine.dispatch(action)) {
                            errors.push(e);
                            break;
                        }
                        done += 1;
                    }
                    want = Want::Done(Some(done));
                }
                Ask::Input(inputs) => {
                    self.look(ctx);
                    self.inputs.extend(inputs.into_iter().map(|input| (id, input)));
                }
            }
            if patience.wait.is_some() || !matches!(want, Want::Done(_)) {
                self.settled = 0;
                self.waiting.push(Waiting { id, reply, errors, patience, since: Instant::now(), want });
            } else {
                let done = if let Want::Done(done) = want { done } else { None };
                let _ = reply.send(answer(engine, errors, done, false, patience.brief));
            }
        }

        let quiet = engine.idle() && !busy && self.inputs.is_empty() && self.batches.is_empty() && !self.undrawn;
        self.settled = if quiet { self.settled + 1 } else { 0 };
        let settled = self.settled > 3;
        // What is on screen can be told while the app works.
        let drawn = !self.undrawn && self.tree.is_some();
        let (seen, now) = (self.seen, Instant::now());
        let hidden = |w: &Waiting| w.looks() && !settled && now.duration_since(seen.max(w.since)) > UNSEEN;
        let over = |w: &Waiting| now.duration_since(w.since) > w.patience.wait.unwrap_or(PATIENCE);
        // Or a picture would show a dialog half faded in.
        let fade = Duration::from_secs_f32(ctx.global_style().animation_time * 3.0);
        let calm = |w: &Waiting| settled && (!matches!(w.want, Want::Shot { .. }) || now.duration_since(w.since) > fade);
        let ready: Vec<Waiting> =
            self.waiting.extract_if(.., |w| calm(w) || drawn && matches!(w.want, Want::Ui) || hidden(w) || over(w)).collect();
        for Waiting { id, reply, mut errors, want, patience, since } in ready {
            errors.extend(self.input_errors.extract_if(.., |(of, _)| *of == id).map(|(_, e)| e));
            let unseen = !settled && !matches!(want, Want::Done(Some(_))) && now.duration_since(seen.max(since)) > UNSEEN;
            if unseen {
                errors.push(HIDDEN.into());
                self.inputs.retain(|(of, _)| *of != id);
                self.batches.clear();
            } else if !settled && !patience.chosen && !matches!(want, Want::Ui) {
                errors.push("Gave up waiting for the app to settle".into());
            }
            match want {
                Want::Done(done) => drop(reply.send(answer(engine, errors, done, settled, patience.brief))),
                _ if !errors.is_empty() => drop(reply.send(Reply::Json(422, json!({ "ok": false, "errors": errors })))),
                Want::Ui => drop(reply.send(Reply::Json(200, self.elements()))),
                Want::Shot { viewer, size } => {
                    let pixels = |v: f64| (v * f64::from(ctx.pixels_per_point())).max(0.0) as usize;
                    let rect = self.nodes().find(|n| viewer && n.label() == Some("Viewer")).and_then(|n| n.bounds());
                    let crop = rect.map(|b| [pixels(b.x0), pixels(b.y0), pixels(b.x1), pixels(b.y1)]);
                    if viewer && (crop.is_none() || engine.settings.panels.window_of(crate::panels::Pane::Viewer).is_some()) {
                        let e = "The viewer is in a window of its own, or not shown. Look at live, or at a frame, instead";
                        let _ = reply.send(Reply::Json(422, json!({ "ok": false, "errors": [e] })));
                        continue;
                    }
                    ctx.request_screenshot(move |image| drop(reply.send(Reply::Shot { image, crop, size })));
                }
            }
        }
        if self.waiting.is_empty() {
            // Left by requests that did not wait.
            self.input_errors.clear();
        }
        if !self.waiting.is_empty() || !self.inputs.is_empty() || !self.batches.is_empty() {
            ctx.request_repaint();
        }
    }

    /// Adds the events of simulated input that are due this frame.
    pub fn feed(&mut self, events: &mut Vec<Event>) {
        // Labels can only be found once the window has been described.
        if self.batches.is_empty()
            && (self.tree.is_some() || !self.inputs.front().is_some_and(|(_, i)| i.by_label()))
            && let Some((id, input)) = self.inputs.pop_front()
        {
            if let Input::Drop { drop } = &input {
                self.dropped.extend(drop.iter().cloned());
            }
            match self.expand(&input) {
                // The empty frames let menus open and dialogs find their size before the next step.
                Ok(batches) => self.batches.extend(batches.into_iter().chain(vec![vec![]; 5])),
                Err(e) => {
                    self.inputs.retain(|(of, _)| *of != id);
                    self.input_errors.push((id, e));
                }
            }
        }
        if let Some(batch) = self.batches.pop_front() {
            events.extend(batch);
            self.undrawn = true;
        }
    }

    pub fn take_dropped(&mut self) -> Vec<std::path::PathBuf> {
        std::mem::take(&mut self.dropped)
    }

    /// Keeps the description of what was just drawn.
    pub fn see(&mut self, output: &egui::FullOutput) {
        self.undrawn = false;
        self.seen = Instant::now();
        self.cursor = output.platform_output.cursor_icon;
        if let Some(tree) = &output.platform_output.accesskit_update {
            self.tree = Some(tree.clone());
        }
    }

    fn expand(&self, input: &Input) -> Result<Vec<Vec<Event>>, String> {
        let press = |pos: Pos2, button, pressed, modifiers| Event::PointerButton { pos, button, pressed, modifiers };
        let click = |target: &Target, button, times, modifiers: Modifiers| -> Result<_, String> {
            let pos = self.find(target)?;
            let mut batches = vec![vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(pos)]];
            for _ in 0..times {
                batches.push(vec![press(pos, button, true, modifiers)]);
                batches.push(vec![press(pos, button, false, modifiers)]);
            }
            batches.push(vec![Event::ModifiersChanged(Modifiers::NONE)]);
            Ok(batches)
        };
        match input {
            Input::Click { click: t, modifiers } => click(t, PointerButton::Primary, 1, parse_modifiers(modifiers)?),
            Input::DoubleClick { double_click: t } => click(t, PointerButton::Primary, 2, Modifiers::NONE),
            Input::RightClick { right_click: t } => click(t, PointerButton::Secondary, 1, Modifiers::NONE),
            Input::Key { key, modifiers } => {
                let (key, modifiers) =
                    (Key::from_name(key).ok_or(format!("Unknown key: {key}"))?, parse_modifiers(modifiers)?);
                let event =
                    |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
                Ok(vec![
                    vec![Event::ModifiersChanged(modifiers), event(true)],
                    vec![event(false), Event::ModifiersChanged(Modifiers::NONE)],
                ])
            }
            Input::Drop { .. } => Ok(vec![vec![]]),
            Input::Text { text } => Ok(vec![vec![Event::Text(text.clone())]]),
            Input::Move { r#move: p } => Ok(vec![vec![Event::PointerMoved((*p).into())]]),
            Input::Press { press: at } => {
                let at = Pos2::from(*at);
                // A little further, so that it is a drag.
                Ok(vec![vec![Event::PointerMoved(at)], vec![press(at, PointerButton::Primary, true, Modifiers::NONE)], vec![Event::PointerMoved(at + vec2(0.0, 8.0))]])
            }
            Input::Release { release } => {
                let at = Pos2::from(*release);
                Ok(vec![vec![Event::PointerMoved(at)], vec![press(at, PointerButton::Primary, false, Modifiers::NONE)]])
            }
            Input::Drag { drag } => {
                let (from, to) = (Pos2::from(drag.from), Pos2::from(drag.to));
                let modifiers = parse_modifiers(&drag.modifiers)?;
                let steps = 10;
                let mut batches = vec![
                    vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(from)],
                    vec![press(from, PointerButton::Primary, true, modifiers)],
                ];
                batches.extend(
                    (1..=steps).map(|i| vec![Event::PointerMoved(from.lerp(to, i as f32 / steps as f32))]),
                );
                batches.push(vec![press(to, PointerButton::Primary, false, modifiers)]);
                batches.push(vec![Event::ModifiersChanged(Modifiers::NONE)]);
                Ok(batches)
            }
            Input::Scroll { scroll } => Ok(vec![
                vec![Event::PointerMoved(scroll.at.into())],
                vec![Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(scroll.by[0], scroll.by[1]),
                    phase: TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: Modifiers::NONE,
                }],
            ]),
        }
    }

    fn nodes(&self) -> impl Iterator<Item = &accesskit::Node> {
        self.tree.iter().flat_map(|t| t.nodes.iter().map(|(_, node)| node))
    }

    fn find(&self, target: &Target) -> Result<Pos2, String> {
        let label = match target {
            Target::At(p) => return Ok((*p).into()),
            Target::Label(label) => label,
        };
        let named = |exact: bool| {
            self.nodes()
                .filter(|n| n.bounds().is_some() && !n.is_disabled())
                .filter(|n| {
                    [n.label(), n.value()].into_iter().flatten().any(|text| {
                        if exact { text == label } else { text.to_lowercase().contains(&label.to_lowercase()) }
                    })
                })
                .max_by_key(|n| n.supports_action(accesskit::Action::Click))
        };
        let node = named(true).or_else(|| named(false)).ok_or(format!("Nothing on screen is labelled {label:?}"))?;
        let b = node.bounds().unwrap_or_default();
        Ok(egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
    }

    fn elements(&self) -> Value {
        self.nodes()
            .filter(|n| n.label().is_some() || n.value().is_some())
            .map(|n| {
                let mut element = json!({ "role": format!("{:?}", n.role()) });
                let fields = [
                    ("label", n.label().map(Value::from)),
                    ("value", n.value().map(Value::from)),
                    ("number", n.numeric_value().map(Value::from)),
                    ("on", n.toggled().map(|t| json!(t == accesskit::Toggled::True))),
                    ("disabled", n.is_disabled().then_some(json!(true))),
                    ("rect", n.bounds().map(|b| json!([b.x0, b.y0, b.x1, b.y1].map(|v| v.round())))),
                ];
                for (key, value) in fields {
                    if let Some(value) = value {
                        element[key] = value;
                    }
                }
                element
            })
            .collect()
    }
}

/// `done`: how many of the actions were.
fn answer(engine: &Engine, errors: Vec<String>, done: Option<usize>, settled: bool, brief: bool) -> Reply {
    let status = if errors.is_empty() { 200 } else { 422 };
    let mut answer = json!({ "ok": errors.is_empty(), "errors": errors, "settled": settled });
    if let Some(done) = done {
        answer["done"] = done.into();
    }
    if brief {
        answer["summary"] = engine.summary();
    } else {
        answer["state"] = engine.state();
    }
    Reply::Json(status, answer)
}

/// Fills in what an action leaves out and means as it is, so that no one has to repeat all of it.
fn complete(engine: &Engine, action: &mut Value) {
    let (field, now) = match action["type"].as_str() {
        Some("ui") => ("ui", json!(engine.ui)),
        Some("set_brush") => ("brush", json!(engine.settings.brush)),
        Some("set_onion") => ("onion", json!(engine.project.onion)),
        Some("put_overlay") => {
            let known = action["overlay"]["id"].as_u64().and_then(|id| engine.project.overlay(id));
            let Some(overlay) = known else {
                // Others let the picture through. Lines do not hide it.
                if action["overlay"]["kind"] == "drawing" && action["overlay"]["opacity"].is_null() {
                    action["overlay"]["opacity"] = json!(1.0);
                }
                return;
            };
            ("overlay", json!(overlay))
        }
        _ => return,
    };
    let given = action[field].take();
    action[field] = merged(now, given);
}

fn merged(now: Value, given: Value) -> Value {
    match (now, given) {
        // Another mode has other fields.
        (Value::Object(now), Value::Object(given)) if given.contains_key("mode") && given.get("mode") != now.get("mode") => given.into(),
        (Value::Object(mut now), Value::Object(given)) => {
            for (key, value) in given {
                let old = now.remove(&key).unwrap_or_default();
                now.insert(key, merged(old, value));
            }
            now.into()
        }
        (_, given) => given,
    }
}

/// A part of the state, such as `project.frames.0-9` or `project.overlays`.
fn pick(mut value: Value, path: &str) -> Result<Value, String> {
    let mut at = String::new();
    for part in path.split('.').filter(|p| !p.is_empty()) {
        value = match value {
            Value::Object(mut fields) => match fields.remove(part) {
                Some(value) => value,
                None => return Err(format!("There is no {part} in {}. There are: {}", if at.is_empty() { "the state" } else { &at }, fields.keys().map(String::as_str).collect::<Vec<_>>().join(", "))),
            },
            Value::Array(mut items) => {
                let (from, to) = part.split_once('-').unwrap_or((part, part));
                let (Ok(from), Ok(to)) = (from.parse::<usize>(), to.parse::<usize>()) else {
                    return Err(format!("{at} is a list: use a number, or two such as 0-9"));
                };
                if from >= items.len() || to < from {
                    return Err(format!("{at} has {} items, counted from 0", items.len()));
                }
                items.truncate(to + 1);
                if part.contains('-') { items.split_off(from).into() } else { items.swap_remove(from) }
            }
            _ => return Err(format!("{at} has no parts")),
        };
        at = if at.is_empty() { part.to_owned() } else { format!("{at}.{part}") };
    }
    Ok(value)
}

fn source(engine: &Engine, of: &Of, angle: u64) -> Result<Source, String> {
    let count = engine.project.frames.len();
    let path = |i: usize| engine.frame_path_of(i, angle).map(|p| (i, p));
    match *of {
        Of::Live => engine.live_frame_of(angle).map(Source::Live).ok_or("The camera is off or not ready. See `camera` in the state".into()),
        Of::Frame(i) if i < count => path(i).map(|p| Source::Files(vec![p])).ok_or("That frame has no picture from this angle".into()),
        Of::Sheet(from, to) if from < count => Ok(Source::Files(picture::spread(from, to.min(count - 1)).into_iter().filter_map(path).collect())),
        _ if count == 0 => Err("There are no frames yet".into()),
        _ => Err(format!("There are {count} frames, counted from 0")),
    }
}

fn parse_modifiers(names: &[String]) -> Result<Modifiers, String> {
    names.iter().try_fold(Modifiers::NONE, |all, name| {
        Ok(all
            | match name.as_str() {
                "shift" => Modifiers::SHIFT,
                "alt" => Modifiers::ALT,
                "ctrl" => Modifiers::CTRL,
                "command" if cfg!(target_os = "macos") => Modifiers::MAC_CMD | Modifiers::COMMAND,
                "command" => Modifiers::CTRL | Modifiers::COMMAND,
                _ => return Err(format!("Unknown modifier: {name}")),
            })
    })
}

/// The window as a file, or a part of it.
fn encode(image: &egui::ColorImage, crop: Option<[usize; 4]>, size: Option<u32>) -> Result<(Vec<u8>, &'static str), String> {
    let [x0, y0, x1, y1] = crop.unwrap_or([0, 0, image.width(), image.height()]);
    let (x1, y1) = (x1.min(image.width()), y1.min(image.height()));
    let (width, height) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    let pixels = image.pixels();
    let rows = (y0..y1).flat_map(|y| &pixels[y * image.width() + x0..y * image.width() + x1]);
    let rgb: Vec<u8> = rows.flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    if let Some(size) = size {
        let picture = image::RgbImage::from_raw(width as u32, height as u32, rgb).ok_or("The window has no size")?;
        return Ok((picture::small(&picture.into(), size)?, "image/jpeg"));
    }
    let mut png = Vec::new();
    crate::files::write_png(&mut png, width as u32, height as u32, &rgb).map_err(|e| e.to_string())?;
    Ok((png, "image/png"))
}

/// `port` is that of the request, or None if it came through the socket.
fn serve(mut request: Request, port: Option<u16>, allowed: &AtomicBool, commands: &Sender<Command>, ctx: &egui::Context) {
    let reply = handle(&mut request, port, allowed, commands, ctx).and_then(|reply| {
        let failed = |e: String| (422, e);
        Ok(match reply {
            Reply::Picture(source, size) => (200, picture::make(source, size).map_err(failed)?, "image/jpeg"),
            Reply::Shot { image, crop, size } => {
                let (data, kind) = encode(&image, crop, size).map_err(failed)?;
                (200, data, kind)
            }
            Reply::Json(status, Value::String(text)) => (status, text.into_bytes(), "text/plain; charset=utf-8"),
            Reply::Json(status, value) => (status, serde_json::to_vec_pretty(&value).unwrap_or_default(), "application/json"),
        })
    });
    let (status, data, kind) =
        reply.unwrap_or_else(|(status, message)| (status, json!({ "ok": false, "errors": [message] }).to_string().into_bytes(), "application/json"));
    let _ = request.respond(Response::from_data(data).with_status_code(status).with_header(header(kind)));
}

fn header(content_type: &str) -> Header {
    Header::from_bytes("Content-Type", content_type).expect("a valid header")
}

fn handle(
    request: &mut Request, port: Option<u16>, allowed: &AtomicBool, commands: &Sender<Command>, ctx: &egui::Context,
) -> Result<Reply, (u16, String)> {
    // A web page open in the user's browser can reach this port too. Its requests carry an Origin,
    // or after DNS rebinding a foreign Host.
    let value = |name: &'static str| {
        request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_owned())
    };
    if let Some(port) = port {
        let host = value("Host").unwrap_or_default();
        if value("Origin").is_some() || ![format!("127.0.0.1:{port}"), format!("localhost:{port}")].contains(&host) {
            return Err((403, "Not allowed from web pages".into()));
        }
    } else if !allowed.load(Ordering::Relaxed) {
        return Err((403, "Agents and scripts are turned off in this app. The user can allow them in its Settings".into()));
    }
    let url = request.url().to_owned();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let param = |name: &str| query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')).map(decoded);
    let bad = |e: serde_json::Error| (400, format!("Bad JSON: {e}"));
    let mut body = String::new();
    if *request.method() == Method::Post {
        request.as_reader().take(16 << 20).read_to_string(&mut body).map_err(|e| (400, e.to_string()))?;
    }
    let ask = match (request.method(), path) {
        (Method::Get, "/") => return Ok(Reply::Json(200, HELP.into())),
        (Method::Get, "/actions") => {
            let all = param("find").map_or_else(|| catalog::all().iter().collect(), |words| catalog::search(&words));
            return Ok(Reply::Json(200, all.into_iter().map(catalog::Entry::full).collect()));
        }
        (Method::Get, "/state") => Ask::State(param("path")),
        (Method::Get, "/summary") => Ask::Summary,
        (Method::Get, "/picture") => Ask::Picture {
            of: param("of").unwrap_or("live".into()).parse().map_err(|e| (400, e))?,
            size: param("size").and_then(|s| s.parse().ok()).unwrap_or(1024),
            angle: param("angle").and_then(|a| a.parse().ok()),
        },
        (Method::Get, "/ui") => Ask::Ui,
        (Method::Get, "/screenshot") => Ask::Screenshot,
        (Method::Get, "/events") => Ask::Events(param("since").and_then(|s| s.parse().ok()).unwrap_or(0)),
        (Method::Post, "/action") => {
            let actions: Vec<Value> = one_or_many(&body).map_err(bad)?;
            // All of them first: none is done if one makes no sense.
            for (i, action) in actions.iter().enumerate() {
                catalog::read(action).map_err(|e| (400, if actions.len() > 1 { format!("Action {}: {e}", i + 1) } else { e }))?;
            }
            Ask::Actions(actions)
        }
        (Method::Post, "/input") => Ask::Input(one_or_many(&body).map_err(bad)?),
        (Method::Post, "/simulate") => {
            let state: Simulated = serde_json::from_str(&body).map_err(bad)?;
            Ask::Actions(vec![json!(Action::Simulate { state: Box::new(state) })])
        }
        (Method::Post, "/quit") => Ask::Quit,
        _ => return Err((404, format!("Nothing at {path}. GET / explains the API."))),
    };
    let (reply, answer) = channel();
    let seconds = param("wait").and_then(|w| w.parse::<f64>().ok()).filter(|s| (0.0..=1e6).contains(s));
    let wait = seconds.map_or(PATIENCE, Duration::from_secs_f64);
    let patience = Patience { wait: (!wait.is_zero()).then_some(wait), chosen: seconds.is_some(), brief: param("brief").is_some() };
    let command = Command { ask, patience, reply };
    let gone = |_| (503, "The app is closing".to_owned());
    commands.send(command).map_err(|_| gone(()))?;
    ctx.request_repaint();
    match answer.recv_timeout(wait.max(PATIENCE) + Duration::from_secs(10)) {
        Ok(reply) => Ok(reply),
        Err(_) => Err((504, "The app did not answer. Is its window hidden?".into())),
    }
}

/// %20 and the like in an address.
fn decoded(text: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        let hex = |b: Option<u8>| (b? as char).to_digit(16);
        match b {
            b'%' => {
                let (high, low) = (hex(bytes.next()), hex(bytes.next()));
                out.push(high.zip(low).map_or(b'?', |(h, l)| (h * 16 + l) as u8));
            }
            b'+' => out.push(b' '),
            _ => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn one_or_many<T: serde::de::DeserializeOwned>(body: &str) -> serde_json::Result<Vec<T>> {
    if body.trim_start().starts_with('[') {
        serde_json::from_str(body)
    } else {
        serde_json::from_str(body).map(|one| vec![one])
    }
}
