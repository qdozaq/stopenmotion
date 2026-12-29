//! The control API: lets a script or an agent drive the app over HTTP on this computer.
//! Off unless started with `--control`. GET / describes it.

use crate::action::{Action, EXAMPLES, Simulated};
use crate::engine::Engine;
use eframe::egui::{self, Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, TouchPhase, accesskit, vec2};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, Server};

pub const HELP: &str = "\
stopenmotion control API

GET  /state               everything the app knows: project, playhead, camera, jobs, notices, settings
GET  /events?since=SEQ    the event log, from after event SEQ
GET  /screenshot          PNG of the window
GET  /ui                  what is on screen: role, label, value and rectangle of each element
GET  /actions             an example of every action
POST /action              one action or a list of them, as JSON
POST /simulate            put the app in a state (scratch project): {\"frames\":24,\"pos\":5,...}
POST /input               one or a list of: {\"click\":\"Label\"} {\"click\":[x,y]} {\"double_click\":..} {\"right_click\":..}
                          {\"key\":\"Space\",\"modifiers\":[\"shift\"]} {\"text\":\"abc\"} {\"move\":[x,y]}
                          {\"drag\":{\"from\":[x,y],\"to\":[x,y],\"modifiers\":[\"alt\"]}} {\"scroll\":{\"at\":[x,y],\"by\":[0,-50]}}
                          {\"drop\":[\"/path/to/file\"]}
POST /quit                close the app

POSTs answer once the app has settled: work done, pictures loaded, input handled (at most 120 s).
Add ?wait=0 for an answer at once. Modifiers: shift, alt, ctrl, command.
";

const PATIENCE: Duration = Duration::from_secs(120);

enum Ask {
    State,
    Events(u64),
    Screenshot,
    Ui,
    Actions(Vec<Action>),
    Input(Vec<Input>),
    Quit,
}

enum Reply {
    Json(u16, Value),
    Png(Vec<u8>),
}

struct Command {
    ask: Ask,
    wait: bool,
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
    Scroll { scroll: Scroll },
    Drop { drop: Vec<std::path::PathBuf> },
}

struct Waiting {
    id: u64,
    reply: Sender<Reply>,
    errors: Vec<String>,
    until: Instant,
    screenshot: bool,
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
    pub fn start(port: u16, ctx: &egui::Context) -> Result<(Control, SocketAddr), String> {
        let server = Server::http((Ipv4Addr::LOCALHOST, port))
            .map_err(|e| format!("Could not start the control API on port {port}: {e}"))?;
        let address = server.server_addr().to_ip().ok_or("no address")?;
        let (tx, commands) = channel();
        let ctx = ctx.clone();
        ctx.enable_accesskit();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let (tx, ctx) = (tx.clone(), ctx.clone());
                std::thread::spawn(move || serve(request, address.port(), &tx, &ctx));
            }
        });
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
        };
        Ok((control, address))
    }

    /// Call once per UI frame. `busy` = pictures are still loading.
    pub fn poll(&mut self, engine: &mut Engine, busy: bool, ctx: &egui::Context) {
        while let Ok(Command { ask, wait, reply }) = self.commands.try_recv() {
            let mut errors = Vec::new();
            let mut screenshot = false;
            self.requests += 1;
            let id = self.requests;
            match ask {
                Ask::State => {
                    let mut state = engine.state();
                    state["window"] = window(ctx);
                    state["cursor"] = json!(format!("{:?}", self.cursor));
                    let _ = reply.send(Reply::Json(200, state));
                    continue;
                }
                Ask::Events(since) => {
                    let _ = reply.send(Reply::Json(200, json!(engine.log.since(since).collect::<Vec<_>>())));
                    continue;
                }
                Ask::Ui => {
                    let _ = reply.send(Reply::Json(200, self.elements()));
                    continue;
                }
                Ask::Quit => {
                    let _ = reply.send(Reply::Json(200, json!({ "ok": true })));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    continue;
                }
                Ask::Screenshot => screenshot = true,
                Ask::Actions(actions) => {
                    // Later actions often build on earlier ones, so stop at the first failure.
                    for action in actions {
                        if let Err(e) = engine.dispatch(action) {
                            errors.push(e);
                            break;
                        }
                    }
                }
                Ask::Input(inputs) => self.inputs.extend(inputs.into_iter().map(|input| (id, input))),
            }
            if wait {
                self.settled = 0;
                self.waiting.push(Waiting { id, reply, errors, until: Instant::now() + PATIENCE, screenshot });
            } else {
                let _ = reply.send(answer(engine, errors));
            }
        }

        let quiet = engine.idle() && !busy && self.inputs.is_empty() && self.batches.is_empty() && !self.undrawn;
        self.settled = if quiet { self.settled + 1 } else { 0 };
        let settled = self.settled > 3;
        for Waiting { id, reply, mut errors, screenshot, .. } in
            self.waiting.extract_if(.., |w| settled || w.until < Instant::now())
        {
            if !settled {
                errors.push("Gave up waiting for the app to settle".into());
            }
            errors.extend(self.input_errors.extract_if(.., |(of, _)| *of == id).map(|(_, e)| e));
            if screenshot {
                ctx.request_screenshot(move |image| {
                    let _ = reply.send(Reply::Png(encode(&image)));
                });
            } else {
                let _ = reply.send(answer(engine, errors));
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
        if self.batches.is_empty()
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

fn answer(engine: &Engine, errors: Vec<String>) -> Reply {
    let status = if errors.is_empty() { 200 } else { 422 };
    Reply::Json(status, json!({ "ok": errors.is_empty(), "errors": errors, "state": engine.state() }))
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

fn encode(image: &egui::ColorImage) -> Vec<u8> {
    let rgb: Vec<u8> = image.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    let mut png = Vec::new();
    let _ = crate::files::write_png(&mut png, image.width() as u32, image.height() as u32, &rgb);
    png
}

fn serve(mut request: Request, port: u16, commands: &Sender<Command>, ctx: &egui::Context) {
    let response = match handle(&mut request, port, commands, ctx) {
        Ok(Reply::Png(png)) => Response::from_data(png).with_header(header("image/png")),
        Ok(Reply::Json(status, Value::String(text))) => {
            Response::from_data(text).with_status_code(status).with_header(header("text/plain; charset=utf-8"))
        }
        Ok(Reply::Json(status, value)) => Response::from_data(serde_json::to_vec_pretty(&value).unwrap_or_default())
            .with_status_code(status)
            .with_header(header("application/json")),
        Err((status, message)) => Response::from_data(json!({ "ok": false, "errors": [message] }).to_string())
            .with_status_code(status)
            .with_header(header("application/json")),
    };
    let _ = request.respond(response);
}

fn header(content_type: &str) -> Header {
    Header::from_bytes("Content-Type", content_type).expect("a valid header")
}

fn handle(
    request: &mut Request, port: u16, commands: &Sender<Command>, ctx: &egui::Context,
) -> Result<Reply, (u16, String)> {
    // A web page open in the user's browser can reach this port too. Its requests carry an Origin,
    // or after DNS rebinding a foreign Host.
    let value = |name: &'static str| {
        request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_owned())
    };
    let host = value("Host").unwrap_or_default();
    if value("Origin").is_some() || ![format!("127.0.0.1:{port}"), format!("localhost:{port}")].contains(&host) {
        return Err((403, "Not allowed from web pages".into()));
    }
    let url = request.url().to_owned();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let param = |name: &str| query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('='));
    let bad = |e: serde_json::Error| (400, format!("Bad JSON: {e}"));
    let mut body = String::new();
    if *request.method() == Method::Post {
        request.as_reader().take(16 << 20).read_to_string(&mut body).map_err(|e| (400, e.to_string()))?;
    }
    let ask = match (request.method(), path) {
        (Method::Get, "/") => return Ok(Reply::Json(200, HELP.into())),
        (Method::Get, "/actions") => return Ok(Reply::Json(200, EXAMPLES.into())),
        (Method::Get, "/state") => Ask::State,
        (Method::Get, "/ui") => Ask::Ui,
        (Method::Get, "/screenshot") => Ask::Screenshot,
        (Method::Get, "/events") => Ask::Events(param("since").and_then(|s| s.parse().ok()).unwrap_or(0)),
        (Method::Post, "/action") => Ask::Actions(one_or_many(&body).map_err(bad)?),
        (Method::Post, "/input") => Ask::Input(one_or_many(&body).map_err(bad)?),
        (Method::Post, "/simulate") => {
            let state: Simulated = serde_json::from_str(&body).map_err(bad)?;
            Ask::Actions(vec![Action::Simulate { state: Box::new(state) }])
        }
        (Method::Post, "/quit") => Ask::Quit,
        _ => return Err((404, format!("Nothing at {path}. GET / explains the API."))),
    };
    let (reply, answer) = channel();
    let command = Command { ask, wait: param("wait") != Some("0"), reply };
    let gone = |_| (503, "The app is closing".to_owned());
    commands.send(command).map_err(|_| gone(()))?;
    ctx.request_repaint();
    match answer.recv_timeout(PATIENCE + Duration::from_secs(10)) {
        Ok(reply) => Ok(reply),
        Err(_) => Err((504, "The app did not answer. Is its window hidden?".into())),
    }
}

fn one_or_many<T: serde::de::DeserializeOwned>(body: &str) -> serde_json::Result<Vec<T>> {
    if body.trim_start().starts_with('[') {
        serde_json::from_str(body)
    } else {
        serde_json::from_str(body).map(|one| vec![one])
    }
}
