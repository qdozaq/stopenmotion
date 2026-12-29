//! The command line and the MCP server, as agents and scripts use them: against an app without a window that is
//! found by its data folder, not by a port.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_stopenmotion");

struct App {
    child: Child,
    dir: tempfile::TempDir,
}

impl App {
    fn start() -> App {
        let dir = tempfile::tempdir().unwrap();
        let child = Command::new(PROGRAM).arg("--headless").arg("--data-dir").arg(dir.path()).stdout(Stdio::null()).spawn().unwrap();
        let app = App { child, dir };
        let give_up = Instant::now() + Duration::from_secs(30);
        while app.run(&["status"]).1["camera"]["status"] != "running" {
            assert!(Instant::now() < give_up, "it does not start");
            std::thread::sleep(Duration::from_millis(50));
        }
        app
    }

    /// Exit status, what it printed as JSON or else as text, and what it complained about.
    fn run(&self, args: &[&str]) -> (i32, Value, String) {
        let out = Command::new(PROGRAM).args(args).arg("--data-dir").arg(self.dir.path()).current_dir(self.dir.path()).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (out.status.code().unwrap(), value, String::from_utf8_lossy(&out.stderr).into_owned())
    }

    #[track_caller]
    fn ok(&self, args: &[&str]) -> Value {
        let (code, out, err) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {err}");
        out
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn decoded(base64: &str) -> image::RgbImage {
    let value = |c: u8| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|l| *l == c).unwrap_or(0) as u32;
    let bytes: Vec<u8> = base64.as_bytes().chunks(4).flat_map(|four| {
        let bits = four.iter().fold(0, |all, c| all << 6 | value(*c));
        [(bits >> 16) as u8, (bits >> 8) as u8, bits as u8]
    }).collect();
    image::load_from_memory(&bytes).unwrap().to_rgb8()
}

#[test]
fn a_script_makes_a_film() {
    let app = App::start();
    app.ok(&["do", "new_project", "name=2001"]);
    let answer = app.ok(&["do", r#"[{"type":"set_fps","fps":12},{"type":"capture"},{"type":"capture"},{"type":"capture"}]"#]);
    assert_eq!((&answer["done"], &answer["settled"], &answer["summary"]["project"]["frames"]), (&json!(4), &json!(true), &json!(3)));
    assert_eq!(answer["summary"]["project"]["name"], "2001");
    app.ok(&["do", "hold", "frame=1", "frames=4"]);
    // Relative to where the script runs, and done when the command is.
    app.ok(&["do", "export", "format=mp4", "out=film.mp4", "encoding.codec=h265"]);
    assert!(app.dir.path().join("film.mp4").metadata().unwrap().len() > 1000);
    assert_eq!(app.ok(&["state", "project.frames.1-2"]).as_array().unwrap().len(), 2);
    assert_eq!(app.ok(&["state", "project.fps"]), 12.0);
    let file = app.ok(&["look", "all", "-o", "sheet.jpg", "--size", "600"]);
    assert_eq!(file.as_str().unwrap().trim(), "sheet.jpg");
    assert_eq!(image::open(app.dir.path().join("sheet.jpg")).unwrap().width(), 600);
    // From a file, one action after the other.
    std::fs::write(app.dir.path().join("steps.jsonl"), "{\"type\":\"goto_frame\",\"frame\":0}\n{\"type\":\"pin\",\"note\":\"here\"}\n").unwrap();
    assert_eq!(app.ok(&["do", "@steps.jsonl"])["summary"]["markers"], json!([{ "frame": 0, "note": "here" }]));
    // Its buttons can be used too, and what is on screen can be read, also the first time.
    assert!(app.ok(&["screen"]).to_string().contains("Zoom to fit (W)"));
    assert_eq!(app.ok(&["input", r#"{"click":"Settings"}"#])["summary"]["dialog"], "settings");
    assert!(app.run(&["look", "viewer"]).2.contains("dialog lies over"));
    app.ok(&["do", "ui", "ui.dialog=null"]);
    app.ok(&["look", "viewer"]);
    let list = app.ok(&["actions"]);
    assert!(list.as_str().unwrap().contains("retake_frame"));
}

#[test]
fn a_script_is_told_what_is_wrong() {
    let app = App::start();
    let wrong = |args: &[&str], code: i32, text: &str| {
        let (status, _, err) = app.run(args);
        assert!(status == code && err.contains(text), "{args:?}: {status} {err}");
    };
    wrong(&["do", "goto_frame", "frame=5"], 1, "There is no frame 6");
    wrong(&["do", "set_fps", "speed=5"], 1, "no field speed. There are: fps");
    wrong(&["do", "set_speed"], 1, "There is no action set_speed");
    wrong(&["do", "set_fps", "12"], 2, "name=value");
    wrong(&["do"], 2, "Do what?");
    wrong(&["look", "7"], 1, "no frames yet");
    wrong(&["state", "project.cat"], 1, "There is no cat in project. There are:");
    // None is done if one makes no sense; and they stop at the first that fails.
    wrong(&["do", r#"[{"type":"capture"},{"type":"capure"}]"#], 1, "Action 2: There is no action capure");
    assert_eq!(app.ok(&["status"])["project"]["frames"], 0);
    let (_, answer, _) = app.run(&["do", r#"[{"type":"capture"},{"type":"goto_frame","frame":9},{"type":"capture"}]"#]);
    assert_eq!((&answer["done"], &answer["summary"]["project"]["frames"]), (&json!(1), &json!(1)));
    let nowhere = tempfile::tempdir().unwrap();
    let out = Command::new(PROGRAM).args(["status", "--data-dir"]).arg(nowhere.path()).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
}

#[test]
fn what_an_action_leaves_out_stays_as_it_is() {
    let app = App::start();
    let act = |action: Value| app.ok(&["do", &action.to_string()]);
    act(json!({ "type": "simulate", "state": { "frames": 4, "overlay_frames": 8 } }));
    let id = app.ok(&["state", "project.overlays.0.id"]);
    act(json!({ "type": "put_overlay", "overlay": { "id": id, "rotation": 30, "opacity": 0.8 } }));
    act(json!({ "type": "put_overlay", "overlay": { "id": id, "scale": [2, 1], "timing": { "mode": "per_frame", "step": 2 } } }));
    let o = app.ok(&["state", "project.overlays.0"]);
    assert_eq!((&o["rotation"], &o["scale"], &o["timing"]), (&json!(30.0), &json!([2.0, 1.0]), &json!({ "mode": "per_frame", "step": 2.0 })));
    act(json!({ "type": "set_onion", "onion": { "before": 5 } }));
    act(json!({ "type": "set_onion", "onion": { "tint": true } }));
    act(json!({ "type": "ui", "ui": { "inspector": false } }));
    act(json!({ "type": "ui", "ui": { "timeline_zoom": 50 } }));
    let onion = app.ok(&["state", "project.onion"]);
    assert_eq!((&onion["before"], &onion["tint"], app.ok(&["state", "ui.inspector"])), (&json!(5), &json!(true), json!(false)));
}

#[test]
#[cfg(unix)]
fn only_the_user_can_reach_it_and_can_turn_it_off() {
    use std::os::unix::fs::PermissionsExt;
    let app = App::start();
    let folder = app.dir.path().join("data/run");
    let mode = |p: &Path| p.metadata().unwrap().permissions().mode() & 0o777;
    let socket = std::fs::read_dir(&folder).unwrap().next().unwrap().unwrap().path();
    assert_eq!((mode(&folder), mode(&socket)), (0o700, 0o600));
    // One that crashed leaves its socket behind. It is not taken for a second app.
    drop(std::os::unix::net::UnixListener::bind(folder.join("999999.sock")).unwrap());
    assert_eq!(app.ok(&["apps"]).as_array().unwrap().len(), 1);
    app.run(&["do", "allow_agents", "on=false"]);
    let (code, _, err) = app.run(&["status"]);
    assert!(code == 1 && err.contains("turned off in this app"), "{code} {err}");
}

#[test]
#[cfg(unix)]
fn an_app_can_be_started_and_quit() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(PROGRAM).args(args).arg("--data-dir").arg(dir.path()).output().unwrap();
        (out.status.code(), serde_json::from_slice::<Value>(&out.stdout).unwrap_or_default())
    };
    let (code, first) = run(&["start", "--headless"]);
    assert_eq!(code, Some(0));
    // With two of them it has to be said which is meant.
    let (_, second) = run(&["start", "--headless"]);
    assert_eq!(run(&["status"]).0, Some(3));
    let pid = second["pid"].to_string();
    assert_eq!(run(&["status", "--app", &pid]).1["app"]["pid"], second["pid"]);
    assert_eq!(run(&["quit", "--app", &pid]).0, Some(0));
    let give_up = Instant::now() + Duration::from_secs(20);
    while run(&["apps"]).1.as_array().unwrap().len() > 1 {
        assert!(Instant::now() < give_up);
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(run(&["status"]).1["app"]["pid"], first["pid"]);
    assert_eq!(run(&["quit"]).0, Some(0));
}

/// An MCP client: one line of JSON for each message.
struct Client {
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
    id: u64,
    /// The version it speaks without a handshake; None = an older one, after it.
    version: Option<&'static str>,
    notes: Vec<Value>,
}

impl Client {
    fn new(app: &App, version: Option<&'static str>) -> Client {
        let mut child = Command::new(PROGRAM).arg("mcp").arg("--data-dir").arg(app.dir.path()).current_dir(app.dir.path())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (to, from) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        Client { child, to, from, id: 0, version, notes: Vec::new() }
    }

    fn send(&mut self, message: Value) {
        writeln!(self.to, "{message}").unwrap();
    }

    fn ask(&mut self, method: &str, mut params: Value) -> Value {
        self.id += 1;
        if let Some(version) = self.version {
            params["_meta"]["io.modelcontextprotocol/protocolVersion"] = version.into();
            params["_meta"]["io.modelcontextprotocol/clientCapabilities"] = json!({});
        }
        self.send(json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params }));
        loop {
            let mut line = String::new();
            assert!(self.from.read_line(&mut line).unwrap() > 0, "the server is gone");
            let answer: Value = serde_json::from_str(&line).unwrap();
            if answer["id"] == self.id {
                assert!(answer["error"].is_null(), "{method}: {answer}");
                return answer["result"].clone();
            }
            self.notes.push(answer);
        }
    }

    #[track_caller]
    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.ask("tools/call", json!({ "name": tool, "arguments": arguments }));
        assert_ne!(result["isError"], true, "{tool}: {}", result["content"]);
        result
    }

    fn fail(&mut self, tool: &str, arguments: Value) -> String {
        let result = self.ask("tools/call", json!({ "name": tool, "arguments": arguments }));
        assert_eq!(result["isError"], true, "{tool}: {result}");
        result["content"][0]["text"].as_str().unwrap().to_owned()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn an_agent_finds_its_way_from_a_few_tools() {
    let app = App::start();
    let mut c = Client::new(&app, Some("2026-07-28"));
    // The newest version has no handshake: one may ask at once.
    let found = c.ask("server/discover", json!({}));
    assert!(found["supportedVersions"].as_array().unwrap().contains(&json!("2026-07-28")), "{found}");
    assert!(found["instructions"].as_str().unwrap().contains("find_actions"));
    let tools = c.ask("tools/list", json!({}))["tools"].clone();
    let names: Vec<_> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["find_actions", "do_actions", "get_state", "look", "read_screen", "send_input", "get_events", "apps"]);
    assert_eq!((&tools[2]["annotations"]["readOnlyHint"], &tools[1]["annotations"]["readOnlyHint"]), (&json!(true), &json!(false)));

    let text = c.call("find_actions", json!({ "query": "aspect ratio" }))["content"][0]["text"].as_str().unwrap().to_owned();
    assert!(text.starts_with("set_shape(") && text.contains("[239, 100]"), "{text}");
    let done = c.call("do_actions", json!({ "actions": [{ "type": "capture" }, { "type": "capture" }, { "type": "set_shape", "shape": [239, 100] }] }));
    assert_eq!(done["structuredContent"]["summary"]["project"]["frames"], 2);
    assert_eq!(c.call("get_state", json!({}))["structuredContent"]["project"]["aspect_ratio"], json!([239, 100]));
    assert_eq!(c.call("get_state", json!({ "path": "project.shape" }))["structuredContent"], json!([239, 100]));

    // It can see.
    for (at, width) in [(json!("live"), 1024), (json!(1), 1024), (json!("all"), 1024), (json!("window"), 1024)] {
        let look = c.call("look", json!({ "at": at }));
        assert_eq!(look["content"][0]["mimeType"], "image/jpeg");
        assert_eq!(decoded(look["content"][0]["data"].as_str().unwrap()).width(), width, "{at}");
    }
    assert!(c.call("look", json!({ "at": "viewer", "size": 300 }))["content"][0]["data"].as_str().unwrap().len() > 1000);
    let found = c.call("read_screen", json!({ "contains": "capture" }));
    assert!(found["structuredContent"]["elements"].as_array().unwrap().iter().all(|e| e.to_string().to_lowercase().contains("capture")));
    c.call("send_input", json!({ "input": [{ "key": "Space" }] }));
    assert_eq!(c.call("apps", json!({ "do": "list" }))["structuredContent"]["apps"].as_array().unwrap().len(), 1);
    let events = c.call("get_events", json!({ "since": 0 }))["structuredContent"]["events"].to_string();
    assert!(events.contains("set_shape"));

    // Mistakes come back with what helps.
    assert!(c.fail("do_actions", json!({ "actions": [{ "type": "set_aspect" }] })).contains("set_shape"));
    assert!(c.fail("do_actions", json!({ "actions": [{ "type": "undo" }, { "type": "goto_frame", "frame": 99 }] })).contains("Actions done before that: 1"));
    assert!(c.fail("look", json!({ "at": 50 })).contains("counted from 0"));
    assert!(c.fail("get_state", json!({ "pat": "x" })).contains("unknown field `pat`"));
}

#[test]
fn older_clients_work_too_and_hear_how_far_an_export_is() {
    let app = App::start();
    let mut c = Client::new(&app, None);
    let hello = c.ask("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }));
    assert_eq!(hello["protocolVersion"], "2025-06-18");
    c.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    assert_eq!(c.ask("tools/list", json!({}))["tools"].as_array().unwrap().len(), 8);
    // Long enough to see it work.
    c.call("do_actions", json!({ "actions": [{ "type": "simulate", "state": { "frames": 150 } }] }));
    let export = json!([{ "type": "export", "format": "png", "out": "pictures", "encoding": { "png": "high" }, "times": 4 }]);
    let long = c.ask("tools/call", json!({
        "name": "do_actions", "arguments": { "actions": export, "timeout_seconds": 100 }, "_meta": { "progressToken": "p" }
    }));
    assert_ne!(long["isError"], true, "{long}");
    let progress: Vec<f64> = c.notes.iter().filter(|n| n["method"] == "notifications/progress").map(|n| n["params"]["progress"].as_f64().unwrap()).collect();
    assert!(!progress.is_empty() && progress.is_sorted(), "{progress:?}");
    assert_eq!(std::fs::read_dir(app.dir.path().join("pictures")).unwrap().count(), 600);
    // One that takes longer than one wants to wait goes on.
    let export = json!([{ "type": "export", "format": "png", "out": "again", "encoding": { "png": "high" }, "times": 4 }]);
    let short = c.call("do_actions", json!({ "actions": export, "timeout_seconds": 0.3 }));
    assert!(short["structuredContent"]["still_working"].is_string(), "{short}");
    let waited = c.call("do_actions", json!({ "actions": [], "timeout_seconds": 100 }));
    assert!(waited["structuredContent"]["still_working"].is_null() && app.dir.path().join("again").is_dir());
}
