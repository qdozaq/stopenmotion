//! Drives the real app, headless, through its control API: the same way an agent would.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct App {
    child: Child,
    address: String,
    dir: tempfile::TempDir,
}

impl App {
    fn start() -> App {
        App::start_in(tempfile::tempdir().unwrap())
    }

    fn start_in(dir: tempfile::TempDir) -> App {
        let path = dir.path().to_owned();
        App::start_at(&path, dir)
    }

    /// `dir` is only kept to be removed at the end.
    fn start_at(path: &Path, dir: tempfile::TempDir) -> App {
        let mut child = Command::new(env!("CARGO_BIN_EXE_stopenmotion"))
            .args(["--headless", "--control", "0", "--camera", "sim", "--data-dir"])
            .arg(path)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let address = line.trim().rsplit("http://").next().unwrap().to_owned();
        let app = App { child, address, dir };
        app.until("the camera runs", |s| s["camera"]["status"] == "running" && !s["camera"]["size"].is_null());
        app
    }

    fn http(&self, method: &str, path: &str, body: &str, extra: &str) -> (u16, Vec<u8>) {
        let mut s = TcpStream::connect(&self.address).unwrap();
        let host = &self.address;
        let length = body.len();
        write!(s, "{method} {path} HTTP/1.0\r\nHost: {host}\r\n{extra}Content-Length: {length}\r\n\r\n{body}").unwrap();
        let mut answer = Vec::new();
        s.read_to_end(&mut answer).unwrap();
        let split = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let status = std::str::from_utf8(&answer[9..12]).unwrap().parse().unwrap();
        (status, answer[split + 4..].to_vec())
    }

    fn get(&self, path: &str) -> Value {
        serde_json::from_slice(&self.http("GET", path, "", "").1).unwrap()
    }
    fn state(&self) -> Value {
        self.get("/state")
    }

    /// Posts, expects success, and returns the state afterwards.
    #[track_caller]
    fn post(&self, path: &str, body: Value) -> Value {
        let (status, answer) = self.http("POST", path, &body.to_string(), "");
        let mut answer: Value = serde_json::from_slice(&answer).unwrap();
        assert_eq!(status, 200, "{body} -> {}", answer["errors"]);
        answer["state"].take()
    }
    #[track_caller]
    fn act(&self, action: Value) -> Value {
        self.post("/action", action)
    }
    #[track_caller]
    fn input(&self, input: Value) -> Value {
        self.post("/input", input)
    }
    #[track_caller]
    fn fail(&self, action: Value) -> String {
        let (status, answer) = self.http("POST", "/action", &action.to_string(), "");
        assert_ne!(status, 200, "{action} should fail");
        String::from_utf8(answer).unwrap()
    }

    #[track_caller]
    fn until(&self, what: &str, mut done: impl FnMut(&Value) -> bool) -> Value {
        let give_up = Instant::now() + Duration::from_secs(20);
        loop {
            let state = self.state();
            if done(&state) {
                return state;
            }
            assert!(Instant::now() < give_up, "waited too long until {what}: {state:#}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn screenshot(&self) -> image::RgbImage {
        let (status, png) = self.http("GET", "/screenshot", "", "");
        assert_eq!(status, 200);
        image::load_from_memory(&png).unwrap().to_rgb8()
    }

    /// Where the picture is on screen: at the middle of the canvas, as large as fits.
    fn canvas(&self) -> impl Fn(f64, f64) -> [f64; 2] + use<> {
        let ui = self.get("/ui");
        let rect = ui.as_array().unwrap().iter().find(|e| e["label"] == "Viewer").unwrap()["rect"].clone();
        let r: Vec<f64> = serde_json::from_value(rect).unwrap();
        let p = &self.state()["project"];
        let aspect = p["width"].as_f64().unwrap() / p["height"].as_f64().unwrap();
        let (w, h) = (r[2] - r[0] - 36.0, r[3] - r[1] - 36.0);
        let height = if w / h > aspect { h } else { w / aspect };
        let left = (r[0] + r[2]) / 2.0 - height * aspect / 2.0;
        let top = (r[1] + r[3]) / 2.0 - height / 2.0;
        move |x, y| [left + x * height, top + y * height]
    }

    fn quit(mut self) -> tempfile::TempDir {
        self.http("POST", "/quit", "", "");
        assert!(self.child.wait().unwrap().success());
        std::mem::replace(&mut self.dir, tempfile::tempdir().unwrap())
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn frames(state: &Value) -> usize {
    state["project"]["frames"].as_array().unwrap().len()
}
fn files(state: &Value) -> Vec<String> {
    state["project"]["frames"].as_array().unwrap().iter().map(|f| f["file"].as_str().unwrap().into()).collect()
}
fn frame_file(state: &Value, i: usize) -> PathBuf {
    Path::new(state["dir"].as_str().unwrap()).join("frames").join(&files(state)[i])
}
fn close(a: &Value, b: f64, tolerance: f64) -> bool {
    (a.as_f64().unwrap() - b).abs() < tolerance
}
fn ffmpeg(args: &[&str]) {
    assert!(Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).status().unwrap().success());
}
fn ffprobe(file: &Path) -> String {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-count_frames", "-select_streams", "v:0", "-of", "csv=p=0"])
        .args(["-show_entries", "stream=codec_name,width,height,r_frame_rate,nb_read_frames"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn space_takes_distinct_pictures_that_survive_a_restart() {
    let app = App::start();
    let state = app.input(json!([{ "key": "Space" }, { "key": "Space" }, { "key": "Space" }]));
    assert_eq!(frames(&state), 3);
    assert_eq!(state["playhead"]["slot"], "live");
    assert_eq!((&state["project"]["width"], &state["project"]["height"]), (&json!(1280), &json!(720)));
    let pictures: Vec<_> = (0..3).map(|i| image::open(frame_file(&state, i)).unwrap().to_rgb8()).collect();
    assert_eq!(pictures[0].dimensions(), (1280, 720));
    assert!(pictures[0] != pictures[1] && pictures[1] != pictures[2], "each picture is a new one");

    let dir = app.quit();
    let app = App::start_in(dir);
    let again = app.state();
    assert_eq!(files(&again), files(&state));
    assert_eq!(again["dir"], state["dir"]);
}

#[test]
fn the_capture_key_can_be_changed() {
    let app = App::start();
    app.input(json!([{ "click": "Settings" }, { "click": "Key for Capture frame: Space" }, { "key": "F5" }, { "click": "Close" }]));
    let state = app.input(json!([{ "key": "Space" }, { "key": "F5" }]));
    assert_eq!(state["shortcuts"]["capture"], json!(["F5"]));
    assert!(app.fail(json!({ "type": "set_shortcut", "command": "capture", "keys": ["P"] })).contains("Play / stop"));
    assert_eq!(frames(&state), 1, "only F5 takes pictures now");
}

#[test]
fn every_shortcut_can_be_changed() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6, "pos": 2 }));
    let shows = |app: &App, label: &str| app.get("/ui").to_string().contains(&format!("\"{label}\""));
    let keys = |state: &Value, command: &str| state["shortcuts"][command].clone();
    let grid = |state: &Value| state["project"]["show_grid"].clone();
    // One that is free, also with others held down.
    let state = app.input(json!([{ "key": "K" }, { "click": "Key for Grid: D" }, { "key": "G", "modifiers": ["shift"] }]));
    assert_eq!((keys(&state, "grid"), &state["ui"]["dialog"]), (json!(["Shift+G"]), &json!("keys")), "nothing was done with it yet");
    app.input(json!({ "click": "Close" }));
    assert_eq!(grid(&app.input(json!({ "key": "D" }))), false);
    assert_eq!(grid(&app.input(json!({ "key": "G", "modifiers": ["shift"] }))), true);
    // One that is taken: it says by what, and only takes it when told to.
    app.input(json!([{ "key": "K" }, { "click": "Key for Onion skinning: S" }, { "key": "T" }]));
    assert!(app.get("/ui").to_string().contains("is used by “Retake frame”, which gets S instead"));
    assert_eq!(keys(&app.state(), "retake"), json!(["T"]));
    let state = app.input(json!({ "click": "Replace shortcut" }));
    assert_eq!((keys(&state, "onion"), keys(&state, "retake")), (json!(["T"]), json!(["S"])));
    // Another key for the same, and one that cannot be used. Esc only leaves the choice.
    let state = app.input(json!([{ "click": "Add key for Play / stop" }, { "key": "Tab" }]));
    assert!(app.get("/ui").to_string().contains("Tab always goes to the next control") && keys(&state, "play") == json!(["P"]));
    let state = app.input(json!({ "key": "F7" }));
    assert_eq!(keys(&state, "play"), json!(["P", "F7"]));
    app.input(json!([{ "click": "Search shortcuts" }, { "text": "marker" }]));
    let state = app.input(json!([{ "click": "Key for Next marker: N" }, { "key": "Escape" }]));
    assert_eq!((keys(&state, "next_marker"), &state["ui"]["dialog"]), (json!(["N"]), &json!("keys")));
    let state = app.input(json!([{ "click": "Key for Next marker: N" }, { "click": "Remove key" }]));
    assert_eq!(keys(&state, "next_marker"), json!([]));
    // By name or by key.
    app.input(json!([{ "click": "Search shortcuts" }, { "key": "A", "modifiers": ["command"] }, { "text": "defl" }]));
    assert!(shows(&app, "Key for Deflicker: E") && !shows(&app, "Key for Undo: ⌘Z"));
    app.input(json!({ "click": "Close" }));

    // The hints say the new ones, after a restart too.
    let app = App::start_in(app.quit());
    app.post("/simulate", json!({ "frames": 6, "pos": 2 }));
    assert_eq!(app.input(json!({ "key": "S" }))["retaking"], true);
    let state = app.input(json!([{ "key": "Escape" }, { "key": "T" }]));
    assert!(state["project"]["onion"]["enabled"] == false && state["notices"].to_string().contains("Onion skinning off (T)"), "{}", state["notices"]);
    assert_eq!(app.input(json!({ "key": "F7" }))["playing"], true);
    let state = app.input(json!([{ "key": "F7" }, { "key": "K" }, { "click": "Search shortcuts" }, { "text": "grid" }, { "click": "Reset Grid" }]));
    assert_eq!(keys(&state, "grid"), json!(["D"]));
    let state = app.input(json!([{ "click": "Reset all shortcuts" }, { "click": "Close" }, { "key": "D" }]));
    assert_eq!((grid(&state), &state["settings"]["shortcuts"]), (json!(true), &json!({})));
}

#[test]
fn the_flip_key_is_held_wherever_it_is() {
    let app = App::start();
    app.input(json!([{ "key": "Space" }, { "key": "Space" }]));
    app.act(json!({ "type": "set_shortcut", "command": "flip", "keys": ["F6"] }));
    app.input(json!({ "key": "F" }));
    assert!(app.state()["flipped"].is_null());
    app.input(json!({ "key": "F6" }));
    app.until("it flips", |s| !s["flipped"].is_null());
    app.input(json!({ "key": "F6" }));
    app.until("it stops", |s| s["flipped"].is_null());
}

#[test]
fn an_older_capture_key_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    std::fs::write(dir.path().join("data/settings.json"), r#"{"capture_key":"Enter"}"#).unwrap();
    let app = App::start_in(dir);
    let state = app.input(json!({ "key": "Enter" }));
    assert_eq!((frames(&state), &state["shortcuts"]["play_last_second"]), (1, &json!(["Space"])));
}

#[test]
fn typing_never_takes_pictures() {
    let app = App::start();
    app.input(json!({ "key": "Space" }));
    app.input(json!([{ "click": "Project menu" }, { "click": "Rename…" }]));
    let state = app.input(json!([
        { "key": "A", "modifiers": ["command"] }, { "text": "My" }, { "key": "Space" }, { "text": " film" }, { "key": "Enter" }
    ]));
    assert_eq!(state["project"]["name"], "My film");
    assert!(state["dir"].as_str().unwrap().ends_with("/My film"));
    assert_eq!(frames(&state), 1);
    assert!(frame_file(&state, 0).exists());
}

#[test]
fn arrows_scrubber_and_buttons_move_the_playhead() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 10 }));
    let pos = |s: &Value| s["playhead"]["pos"].as_u64().unwrap();
    assert_eq!(pos(&app.input(json!([{ "key": "ArrowLeft" }, { "key": "ArrowLeft" }]))), 8);
    assert_eq!(pos(&app.input(json!({ "key": "ArrowRight" }))), 9);
    assert_eq!(pos(&app.input(json!({ "key": "Home" }))), 0);
    assert_eq!(pos(&app.input(json!({ "click": "Next frame (→)" }))), 1);
    let cell = app.state()["ui"]["timeline_zoom"].as_f64().unwrap();
    let ui = app.get("/ui");
    let rect = |name: &str| ui.as_array().unwrap().iter().find(|e| e["label"] == name).unwrap()["rect"].clone();
    let y = rect("Scrubber")[1].as_f64().unwrap() + 8.0;
    let x = |slot: f64| 208.0 + (slot + 0.5) * cell;
    assert_eq!(pos(&app.input(json!({ "drag": { "from": [x(1.0), y], "to": [x(6.0), y] } }))), 6);
    let y = rect("Frames")[1].as_f64().unwrap() + 30.0;
    assert_eq!(pos(&app.input(json!({ "click": [x(3.0), y] }))), 3);

    // Dragging a frame along the strip moves it; so does undo, back.
    let before = files(&app.state());
    let after = files(&app.input(json!({ "drag": { "from": [x(1.0), y], "to": [x(4.0) + cell * 0.4, y] } })));
    let mut wanted = before.clone();
    let moved = wanted.remove(1);
    wanted.insert(4, moved);
    assert_eq!(after, wanted);
    assert_eq!(files(&app.input(json!({ "key": "Z", "modifiers": ["command"] }))), before);
}

#[test]
fn playback_keeps_time_loops_and_stops() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6, "project": { "fps": 10, "looped": true } }));
    app.input(json!({ "key": "P" }));
    let mut seen = std::collections::BTreeSet::new();
    let began = Instant::now();
    // A slow computer may miss some the first time around, and sees them the next.
    while began.elapsed() < Duration::from_millis(1400) || seen.len() < 6 && began.elapsed() < Duration::from_secs(20) {
        let state = app.state();
        assert_eq!(state["playing"], true);
        seen.insert(state["playhead"]["pos"].as_u64().unwrap());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(seen, (0..6).collect(), "every frame, and never the live slot");
    let state = app.input(json!({ "key": "P" }));
    assert_eq!((&state["playing"], &state["playhead"]["slot"]), (&json!(false), &json!("live")));

    app.act(json!([{ "type": "set_loop", "on": false }, { "type": "goto_frame", "frame": 0 }, { "type": "play" }]));
    let state = app.until("playback ends", |s| s["playing"] == false);
    assert_eq!(state["playhead"]["pos"], 5);

    // With a range, only that plays. 3 frames at 60 fps are over at once.
    app.act(json!([{ "type": "set_range", "range": [1, 3] }, { "type": "set_fps", "fps": 60 }, { "type": "goto_frame", "frame": 5 }, { "type": "play" }]));
    let state = app.until("playback ends", |s| s["playing"] == false);
    assert_eq!(state["playhead"]["pos"], 3);

    // The capture key while playing stops, rather than taking a picture nobody lined up.
    app.act(json!([{ "type": "set_loop", "on": true }, { "type": "play" }]));
    let state = app.input(json!({ "key": "Space" }));
    assert_eq!((&state["playing"], frames(&state)), (&json!(false), 6));
}

#[test]
fn editing_frames_and_undo() {
    let app = App::start();
    let start = files(&app.post("/simulate", json!({ "frames": 5 })));
    let state = app.act(json!({ "type": "delete_frames", "from": 1, "to": 2 }));
    assert_eq!(files(&state), [&start[0], &start[3], &start[4]].map(String::clone));
    let state = app.act(json!({ "type": "duplicate_frames", "from": 0, "to": 0 }));
    // A picture of its own that looks the same.
    let copy = files(&state)[1].clone();
    assert!(files(&state)[0] == start[0] && !start.contains(&copy), "{copy}");
    assert_eq!(std::fs::read(frame_file(&state, 0)).unwrap(), std::fs::read(frame_file(&state, 1)).unwrap());
    assert_eq!(state["playhead"]["pos"], 1);
    // It moves by itself, and changing it leaves the first one alone.
    let state = app.input(json!({ "key": "Period" }));
    assert_eq!(files(&state), [&start[0], &start[3], &copy, &start[4]].map(String::clone));
    let state = app.act(json!({ "type": "hold", "frame": 2, "frames": 3 }));
    assert_eq!(files(&state).iter().filter(|f| **f == copy).count(), 3);
    // With the key, a hold is copied as one.
    let state = app.input(json!({ "key": "D", "modifiers": ["command"] }));
    assert_eq!((frames(&state), &state["playhead"]["pos"]), (9, &json!(5)));
    let now = files(&state);
    assert!(now[5] != copy && now[5] == now[7] && now[8] == start[4], "{now:?}");
    app.act(json!([{ "type": "undo" }, { "type": "undo" }, { "type": "undo" }]));
    app.act(json!([{ "type": "undo" }, { "type": "undo" }]));
    assert_eq!(files(&app.state()), start);
    assert_eq!(frames(&app.act(json!({ "type": "redo" }))), 3);
    app.act(json!({ "type": "undo" }));

    // Taking pictures in the middle.
    app.act(json!({ "type": "set_live_position", "at": 2 }));
    let state = app.input(json!([{ "key": "Space" }, { "key": "Space" }]));
    let now = files(&state);
    assert_eq!((now.len(), &now[..2], &now[4..]), (7, &start[..2], &start[2..]));
    assert_eq!(state["playhead"], json!({ "pos": 4, "slot": "live" }));
}

#[test]
fn imported_pictures_become_frames() {
    let app = App::start();
    let from = tempfile::tempdir().unwrap();
    for (n, shade) in [(1, 40), (2, 80), (10, 120)] {
        image::RgbImage::from_pixel(640, 480, image::Rgb([shade; 3])).save(from.path().join(format!("p{n}.png"))).unwrap();
    }
    let state = app.act(json!({ "type": "import_frames", "paths": [from.path()] }));
    assert_eq!(frames(&state), 3);
    assert_eq!((&state["project"]["width"], &state["project"]["height"]), (&json!(640), &json!(480)));
    let shades: Vec<u8> = (0..3).map(|i| image::open(frame_file(&state, i)).unwrap().to_rgb8()[(5, 5)].0[0]).collect();
    assert_eq!(shades, [40, 80, 120]);
    let state = app.input(json!({ "key": "Space" }));
    assert_eq!((frames(&state), state["playhead"]["pos"].as_u64()), (4, Some(4)));

    app.act(json!({ "type": "import_frames", "paths": ["/nowhere/x.png"] }));
    let state = app.state();
    assert_eq!(frames(&state), 4);
    assert!(state["notices"].to_string().contains("/nowhere/x.png"), "{}", state["notices"]);
}

#[test]
fn exports_every_format_and_a_range() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 10, "project": { "fps": 12, "name": "Ball" } }));
    let out = tempfile::tempdir().unwrap();
    let film = out.path().join("my film.mp4");
    app.act(json!({ "type": "export", "format": "mp4", "out": film }));
    assert_eq!(ffprobe(&film), "h264,960,540,12/1,10");
    let film = out.path().join("part.mov");
    app.act(json!({ "type": "export", "format": "mov", "out": film, "range": [2, 5], "size": [480, 270] }));
    assert_eq!(ffprobe(&film), "prores,480,270,12/1,4");
    for format in ["jpg", "png", "tiff", "bmp", "webp"] {
        let folder = out.path().join(format);
        app.act(json!({ "type": "export", "format": format, "out": folder, "range": [1, 3] }));
        let mut names: Vec<_> =
            std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, [1, 2, 3].map(|n| format!("Ball_{n:04}.{format}")));
        assert_eq!(image::image_dimensions(folder.join(&names[0])).unwrap(), (960, 540));
    }
    // It is all of the film whatever plays, because a range is easily set and forgotten.
    app.act(json!({ "type": "set_range", "range": [0, 6] }));
    let film = out.path().join("range.mp4");
    app.act(json!({ "type": "export", "format": "mp4", "out": film }));
    assert_eq!(ffprobe(&film), "h264,960,540,12/1,10");
    // For a loop: twice, as a GIF, in the shape of a phone.
    app.act(json!({ "type": "set_shape", "shape": [9, 16] }));
    let film = out.path().join("loop.gif");
    app.act(json!({ "type": "export", "format": "gif", "out": film, "range": [0, 2], "times": 2 }));
    let probed = ffprobe(&film);
    assert!(probed.starts_with("gif,304,540,") && probed.ends_with(",6"), "{probed}");
    app.act(json!({ "type": "set_shape", "shape": null }));

    assert!(app.fail(json!({ "type": "export", "format": "mp4", "out": film, "range": [4, 40] })).contains("no such frames"));
}

#[test]
fn export_through_the_dialog() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 3 }));
    app.input(json!({ "key": "E", "modifiers": ["command"] }));
    let labels = app.get("/ui").to_string();
    for wanted in ["Format", "Aspect ratio", "Size", "File name"] {
        assert!(labels.contains(wanted), "no {wanted}");
    }
    assert!(!labels.contains("Last frame"));
    app.input(json!({ "click": "Advanced export settings" }));
    let labels = app.get("/ui").to_string();
    for wanted in ["First frame", "Last frame", "Loops"] {
        assert!(labels.contains(wanted), "no {wanted}");
    }
    let state = app.input(json!({ "click": "Cancel" }));
    assert_eq!(state["ui"]["dialog"], Value::Null);
}

#[test]
fn pictures_are_held_and_taken_on_twos() {
    let app = App::start();
    app.input(json!([{ "key": "Space" }, { "key": "Space" }]));
    // On the live view it is the last picture that is held.
    let state = app.input(json!([{ "key": "Plus" }, { "key": "Plus" }, { "key": "Plus" }, { "key": "Minus" }]));
    let f = files(&state);
    assert_eq!((f.len(), &f[1], &f[3], state["playhead"]["slot"].as_str()), (4, &f[3], &f[1], Some("live")));
    // New ones for two frames each.
    let state = app.input(json!([{ "click": "Shoot on 2s" }, { "key": "Space" }]));
    let f = files(&state);
    assert_eq!((f.len(), &f[4]), (6, &f[5]));
    // A held picture is taken again and deleted as a whole.
    let state = app.input(json!([{ "key": "Home" }, { "key": "ArrowRight" }, { "key": "ArrowRight" }, { "key": "T" }]));
    assert_eq!((frames(&state), &state["retaking"], state["playhead"]["pos"].as_u64()), (6, &json!(true), Some(1)));
    let state = app.input(json!({ "key": "Space" }));
    let g = files(&state);
    assert_eq!((g.len(), &g[1], &g[3], g[1] == f[1]), (6, &g[3], &g[1], false));
    let state = app.input(json!([{ "key": "ArrowLeft" }, { "key": "ArrowLeft" }, { "key": "ArrowLeft" }, { "key": "Delete" }]));
    assert_eq!(files(&state), [&g[0], &g[4], &g[5]].map(String::clone));
}

#[test]
fn the_old_picture_can_be_kept_after_all() {
    let app = App::start();
    let before = files(&app.post("/simulate", json!({ "frames": 5, "camera": "sim" })));
    app.act(json!({ "type": "goto_frame", "frame": 2 }));
    let state = app.input(json!({ "click": "Retake" }));
    assert_eq!((frames(&state), &state["retaking"]), (5, &json!(true)));
    let state = app.input(json!({ "key": "Escape" }));
    assert_eq!((files(&state), &state["playhead"]), (before, &json!({ "pos": 2, "slot": { "frame": 2 } })));
    assert_eq!(state["project"]["live_at"], 5);
}

#[test]
fn the_last_second_ends_on_the_live_view() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 40, "project": { "fps": 20, "looped": true, "range": [0, 3] }, "camera": "sim" }));
    let mut seen = std::collections::BTreeSet::new();
    app.input(json!({ "key": "Enter" }));
    let state = app.until("it is over", |s| {
        seen.insert(s["playhead"]["pos"].as_u64().unwrap());
        s["playing"] == false
    });
    assert_eq!(state["playhead"]["slot"], "live");
    assert!(seen.iter().all(|pos| (20..=40).contains(pos)) && seen.len() > 2, "{seen:?}");
}

#[test]
fn flipping_shows_the_picture_before() {
    let app = App::start();
    let state = app.input(json!([{ "key": "Space" }, { "key": "Space" }]));
    assert_eq!(state["flipped"], Value::Null);
    let live = app.screenshot();
    let state = app.act(json!({ "type": "flip", "on": true }));
    assert_eq!(state["flipped"], 1);
    let flipped = app.screenshot();
    let at = app.canvas();
    let differ = (0..40).any(|i| {
        let p = at(0.1 + i as f64 * 0.04, 0.6);
        look(&live, p) != look(&flipped, p)
    });
    assert!(differ);
    app.act(json!([{ "type": "flip", "on": false }, { "type": "goto_frame", "frame": 1 }, { "type": "flip", "on": true }]));
    assert_eq!(app.state()["flipped"], 0);
}

#[test]
fn deleting_on_the_live_view_takes_the_last_picture() {
    let app = App::start();
    let taken = files(&app.input(json!([{ "key": "Space" }, { "key": "Space" }, { "key": "Space" }])));
    let state = app.input(json!({ "key": "Backspace" }));
    assert_eq!((files(&state), &state["playhead"]["slot"]), (taken[..2].to_vec(), &json!("live")));
    assert!(state["notices"].to_string().contains("Frame deleted"));
    let state = app.input(json!({ "click": "Undo" }));
    assert_eq!(files(&state), taken);
    app.input(json!([{ "key": "Backspace" }, { "key": "Backspace" }, { "key": "Backspace" }, { "key": "Backspace" }]));
    assert_eq!(frames(&app.state()), 0);
}

#[test]
fn pins_mark_pictures_to_come_back_to() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 8 }));
    app.act(json!([{ "type": "goto_frame", "frame": 5 }]));
    app.input(json!([{ "key": "M" }, { "key": "Enter" }, { "key": "Home" }, { "key": "ArrowRight" }, { "key": "M" }, { "text": "tail 2" }, { "key": "Space" }, { "key": "Enter" }]));
    let state = app.state();
    assert_eq!(state["project"]["frames"][1]["pin"], "tail 2", "typing neither takes pictures nor shows angles");
    let state = app.input(json!([{ "click": "Live" }, { "key": "N" }]));
    assert_eq!(state["playhead"]["pos"], 1);
    assert_eq!(app.input(json!({ "key": "N" }))["playhead"]["pos"], 5);
    let state = app.input(json!({ "key": "M" }));
    assert!(state["project"]["frames"][5].get("pin").is_none());
}

#[test]
fn the_shape_keeps_a_part_of_each_picture() {
    let app = App::start();
    let (from, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // Red, green and blue thirds.
    let picture = image::RgbImage::from_fn(300, 100, |x, _| image::Rgb(match x / 100 { 0 => [200, 0, 0], 1 => [0, 200, 0], _ => [0, 0, 200] }));
    picture.save(from.path().join("a.png")).unwrap();
    app.act(json!({ "type": "import_frames", "paths": [from.path()] }));
    for (at, colour) in [(0.0, [200, 0, 0]), (0.5, [0, 200, 0]), (1.0, [0, 0, 200])] {
        let folder = out.path().join(format!("{at}"));
        app.act(json!([{ "type": "set_shape", "shape": [1, 1], "at": at }, { "type": "export", "format": "png", "out": folder, "size": [200, 200] }]));
        let file = std::fs::read_dir(&folder).unwrap().next().unwrap().unwrap().path();
        let image = image::open(file).unwrap().to_rgb8();
        assert_eq!((image.dimensions(), image[(20, 100)].0, image[(180, 100)].0), ((200, 200), colour, colour));
    }
}

#[test]
fn the_part_that_is_shown_can_follow_the_action() {
    let app = App::start();
    let (from, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // A ramp, so that the brightness of a column says where it is.
    let picture = image::RgbImage::from_fn(400, 100, |x, _| image::Rgb([(x / 2) as u8; 3]));
    picture.save(from.path().join("a.png")).unwrap();
    app.act(json!([{ "type": "import_frames", "paths": [from.path()] }]));
    app.act(json!([{ "type": "duplicate_frames", "from": 0, "to": 0 }, { "type": "hold", "frame": 0, "frames": 5 }]));
    app.act(json!([{ "type": "set_shape", "shape": [1, 1], "at": 0.5 }, { "type": "move_shape", "on": true }]));
    // By dragging the bright part in the picture, all the way to the left.
    app.act(json!({ "type": "goto_frame", "frame": 0 }));
    let at = app.canvas();
    let state = app.input(json!({ "drag": { "from": at(2.0, 0.5), "to": at(0.1, 0.5) } }));
    assert_eq!(state["project"]["frames"][0]["part"], 0.0);
    // Different pictures, so that there are two to choose it at.
    let state = app.act(json!({ "type": "import_frames", "paths": [from.path()] }));
    let last = frames(&state) - 1;
    app.act(json!({ "type": "set_part", "frame": last, "at": 1.0 }));
    app.act(json!({ "type": "export", "format": "png", "out": out.path().join("p") }));
    let mut files: Vec<_> = std::fs::read_dir(out.path().join("p")).unwrap().map(|f| f.unwrap().path()).collect();
    files.sort();
    let left: Vec<i32> = files.iter().map(|f| image::open(f).unwrap().to_rgb8()[(0, 50)].0[0] as i32).collect();
    let steps: Vec<i32> = left.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(left[0] == 0 && *left.last().unwrap() == 150 && steps.iter().all(|s| (s - steps[0]).abs() <= 1), "{left:?}");
    assert!(app.act(json!({ "type": "undo" }))["project"]["frames"][last].get("part").is_none());
}

#[test]
fn sounds_go_into_the_film() {
    let app = App::start();
    let out = tempfile::tempdir().unwrap();
    let state = app.post("/simulate", json!({ "frames": 12, "project": { "fps": 12 }, "words": ["one", "two", "three", "four"] }));
    assert!(state["project"]["overlays"].as_array().unwrap().len() == 1);
    let loudness = |film: &Path, from: f64| -> f64 {
        let out = Command::new("ffmpeg")
            .args(["-hide_banner", "-ss", &from.to_string(), "-t", "0.2", "-i"]).arg(film)
            .args(["-af", "volumedetect", "-f", "null", "-"])
            .output().unwrap();
        let text = String::from_utf8(out.stderr).unwrap();
        text.split("mean_volume: ").nth(1).unwrap_or_else(|| panic!("no sound: {text}")).split(' ').next().unwrap().parse().unwrap()
    };
    for format in ["mp4", "mov"] {
        let film = out.path().join(format!("a.{format}"));
        app.act(json!({ "type": "export", "format": format, "out": film, "sound": true, "times": 2 }));
        // Words begin after 0.25 s and every half second; the second time round is alike.
        assert!(loudness(&film, 0.27) > loudness(&film, 0.02) + 20.0, "{format}");
        assert!(loudness(&film, 1.27) > loudness(&film, 1.02) + 20.0, "{format}");
        let seconds = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=duration", "-of", "csv=p=0"]).arg(&film)
            .output().unwrap();
        let seconds: f64 = String::from_utf8(seconds.stdout).unwrap().trim().parse().unwrap();
        assert!((seconds - 2.0).abs() < 0.05, "{format} {seconds}");
    }
    let film = out.path().join("silent.mp4");
    app.act(json!({ "type": "export", "format": "mp4", "out": film }));
    let kinds = Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0"]).arg(&film).output().unwrap();
    assert_eq!(String::from_utf8(kinds.stdout).unwrap().trim(), "video");
}

#[test]
fn enter_finishes_a_path_even_when_it_takes_pictures() {
    let app = App::start();
    app.act(json!({ "type": "set_shortcut", "command": "capture", "keys": ["Enter"], "replace": true }));
    let at = app.canvas();
    let state = app.input(json!([{ "key": "B" }, { "click": at(0.3, 0.5) }, { "click": at(1.2, 0.5) }, { "key": "Enter" }]));
    assert_eq!((state["project"]["overlays"].as_array().unwrap().len(), frames(&state)), (1, 0));
    assert_eq!(frames(&app.input(json!({ "key": "Enter" }))), 1);
}

#[test]
fn films_never_share_a_name() {
    let app = App::start();
    app.input(json!({ "key": "Space" }));
    app.act(json!([{ "type": "rename", "name": "Lions" }, { "type": "new_project" }]));
    app.input(json!({ "key": "Space" }));
    let state = app.act(json!({ "type": "rename", "name": "Lions" }));
    assert_eq!(state["project"]["name"], "Lions 2");
    // It is still kept from other windows.
    let dir = PathBuf::from(state["dir"].as_str().unwrap());
    assert!(stopenmotion_core::store::lock(&dir).is_err());
}

#[test]
fn the_shelf_shows_films_and_begins_new_ones() {
    let app = App::start();
    app.input(json!({ "key": "Space" }));
    // Typing replaces the suggested name, and Enter is enough.
    app.input(json!([{ "key": "N", "modifiers": ["command"] }, { "text": "Red goat" }, { "key": "Enter" }]));
    let state = app.input(json!([{ "key": "Space" }, { "key": "Space" }]));
    assert_eq!((state["project"]["name"].as_str(), frames(&state)), (Some("Red goat"), 2));
    app.input(json!([{ "key": "N", "modifiers": ["command"] }, { "key": "Enter" }]));
    app.input(json!({ "click": "Projects" }));
    app.until("the films are listed", |_| app.get("/ui").to_string().contains("Open Red goat"));
    let state = app.input(json!({ "click": "Open Red goat" }));
    assert_eq!((state["project"]["name"].as_str(), frames(&state), &state["ui"]["dialog"]), (Some("Red goat"), 2, &Value::Null));
    assert!(app.fail(json!({ "type": "trash_film", "path": state["dir"] })).contains("Open another project first"));
    assert!(app.fail(json!({ "type": "trash_film", "path": "/usr" })).contains("not a project"));
}

#[test]
fn the_timer_takes_pictures_by_itself() {
    let app = App::start();
    let state = app.act(json!({ "type": "set_timer", "seconds": 1 }));
    assert!(state["timer"].as_f64().unwrap() > 0.0);
    app.until("it took some", |s| frames(s) >= 2);
    let state = app.input(json!({ "key": "Escape" }));
    assert_eq!(state["timer"], Value::Null);
    let n = frames(&state);
    std::thread::sleep(Duration::from_millis(1300));
    assert_eq!(frames(&app.state()), n);
    assert!(app.fail(json!({ "type": "set_timer", "seconds": 0 })).contains("1 second"));
    // One that cannot take anything stops instead of complaining for ever.
    app.act(json!([{ "type": "set_timer", "seconds": 1 }, { "type": "simulate_camera_error", "message": "Gone" }]));
    app.until("it gave up", |s| s["timer"].is_null());
}

#[test]
fn the_big_view_shows_only_the_picture() {
    let app = App::start();
    app.input(json!([{ "key": "Space" }, { "key": "Z" }]));
    let labels = app.get("/ui").to_string();
    assert!(labels.contains("Exit monitor view") && !labels.contains("Scrubber"));
    // The keys go on working.
    let state = app.input(json!([{ "key": "Space" }, { "key": "ArrowLeft" }]));
    assert_eq!((frames(&state), state["playhead"]["pos"].as_u64()), (2, Some(1)));
    assert_eq!(app.input(json!({ "key": "Escape" }))["ui"]["big"], false);
}

#[test]
fn a_tap_on_f_blinks_until_the_next_one() {
    let app = App::start();
    app.input(json!([{ "key": "Space" }, { "key": "F" }]));
    let mut seen = std::collections::BTreeSet::new();
    let began = Instant::now();
    while began.elapsed() < Duration::from_millis(2200) {
        seen.insert(app.state()["flipped"].is_null());
        std::thread::sleep(Duration::from_millis(40));
    }
    assert_eq!(seen.len(), 2, "it shows both in turn");
    app.input(json!({ "key": "F" }));
    let began = Instant::now();
    while began.elapsed() < Duration::from_millis(1200) {
        assert!(app.state()["flipped"].is_null());
        std::thread::sleep(Duration::from_millis(40));
    }
}



#[test]
fn it_notices_a_bump_new_light_and_a_hand() {
    let app = App::start();
    // A ball that moves is no reason to say anything.
    app.input(json!([{ "key": "Space" }, { "key": "Space" }, { "key": "Space" }]));
    let began = Instant::now();
    while began.elapsed() < Duration::from_millis(2500) {
        let state = app.state();
        assert_eq!(state["noticed"], Value::Null);
        std::thread::sleep(Duration::from_millis(100));
    }
    app.act(json!({ "type": "simulate_trouble", "shift": [14, -6] }));
    let state = app.until("the bump is noticed", |s| s["noticed"]["note"] == "moved");
    let moved = &state["noticed"]["moved"];
    assert!(close(&moved[0], 14.0 / 1280.0, 0.001) && close(&moved[1], -6.0 / 1280.0, 0.001), "{moved}");
    assert!(app.get("/ui").to_string().contains("Camera moved"));
    // Put back, all is well.
    app.act(json!({ "type": "simulate_trouble" }));
    app.until("it is quiet again", |s| s["noticed"].is_null());
    app.act(json!({ "type": "simulate_trouble", "light": 0.75 }));
    app.until("the light is noticed", |s| s["noticed"]["note"] == "light");
    // A new picture is what counts from then on.
    app.input(json!({ "key": "Space" }));
    app.until("the light is as in the last picture", |s| s["noticed"].is_null());
    app.act(json!({ "type": "simulate_trouble", "light": 0.75, "hand": true }));
    app.input(json!({ "key": "Space" }));
    app.until("the hand is noticed", |s| s["notices"].to_string().contains("Possible hand"));

    // After a break it goes by the last picture there is.
    app.act(json!([{ "type": "delete_frames", "from": 4, "to": 4 }, { "type": "simulate_trouble" }]));
    app.until("the light is noticed", |s| s["noticed"]["note"] == "light");
    app.act(json!({ "type": "set_watch", "on": false }));
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(app.state()["noticed"], Value::Null);
}

#[test]
fn everything_can_be_done_with_single_keys() {
    let app = App::start();
    let start = files(&app.post("/simulate", json!({ "frames": 4, "project": { "fps": 12 } })));
    // Move a picture without dragging: past a held one as a whole.
    app.act(json!([{ "type": "hold", "frame": 1, "frames": 3 }, { "type": "goto_frame", "frame": 0 }]));
    let state = app.input(json!({ "key": "Period" }));
    assert_eq!(files(&state)[..4], [&start[1], &start[1], &start[1], &start[0]].map(String::clone));
    assert_eq!(state["playhead"]["pos"], 3);
    let state = app.input(json!([{ "key": "Comma" }, { "key": "Comma" }]));
    assert_eq!((&files(&state)[0], state["playhead"]["pos"].as_u64()), (&start[0], Some(0)));
    let state = app.input(json!([{ "key": "U" }, { "key": "U" }, { "key": "U" }]));
    assert_eq!(files(&state).len(), 4, "undone");
    let state = app.input(json!([{ "key": "CloseBracket" }]));
    assert_eq!(state["project"]["fps"], 15.0);
    assert!(state["notices"].to_string().contains("15 fps"));
    assert_eq!(app.input(json!([{ "key": "OpenBracket" }, { "key": "OpenBracket" }]))["project"]["fps"], 10.0);
    // The page of keys, and out of it again.
    assert_eq!(app.input(json!({ "key": "K" }))["ui"]["dialog"], "keys");
    assert_eq!(app.input(json!({ "key": "Enter" }))["ui"]["dialog"], Value::Null);
    // Tab walks from button to button, and Enter presses them.
    app.input(json!([{ "key": "Tab" }, { "key": "Enter" }]));
    assert_eq!(app.state()["ui"]["dialog"], "films");
}

#[test]
fn text_and_buttons_can_be_larger() {
    let app = App::start();
    let width = |label: &str| {
        let ui = app.get("/ui");
        let r = ui.as_array().unwrap().iter().find(|e| e["label"] == "Viewer").unwrap_or_else(|| panic!("no {label}"))["rect"].clone();
        r[2].as_f64().unwrap() - r[0].as_f64().unwrap()
    };
    let before = width("Picture");
    app.act(json!({ "type": "set_scale", "scale": 1.4 }));
    // There are fewer points for everything, so the picture gets less of them.
    assert!(width("Picture") < before * 0.8);
    assert_eq!(app.input(json!({ "click": "Capture" }))["project"]["frames"].as_array().unwrap().len(), 1);
    assert!(app.fail(json!({ "type": "set_scale", "scale": 9 })).contains("0.8 to 2"));
}

#[test]
fn nothing_can_come_between_a_picture_and_its_replacement() {
    let app = App::start();
    let taken = files(&app.input(json!([{ "key": "Space" }, { "key": "Space" }, { "key": "Space" }, { "key": "Space" }, { "key": "Space" }])));
    app.act(json!([{ "type": "pin", "frame": 2, "note": "thumb" }, { "type": "set_range", "range": [2, 2] }]));
    let again = |frame: usize| {
        app.act(json!({ "type": "goto_frame", "frame": frame }));
        let state = app.input(json!({ "key": "T" }));
        assert_eq!((files(&state), &state["retaking"], state["playhead"]["pos"].as_u64()), (taken.clone(), &json!(true), Some(frame as u64)));
    };
    let as_before = |state: &Value| {
        assert_eq!((files(state), &state["retaking"], state["project"]["live_at"].as_u64()), (taken.clone(), &json!(false), Some(5)));
        assert_eq!((&state["project"]["frames"][2]["pin"], &state["project"]["range"]), (&json!("thumb"), &json!([2, 2])));
    };
    // Delete means this try, not a neighbour. Undo and Esc keep the old one too.
    for key in ["Delete", "U", "Escape"] {
        again(2);
        as_before(&app.input(json!({ "key": key })));
    }
    // Another one, or going to the end, forgets the first try.
    again(2);
    again(4);
    as_before(&app.input(json!({ "key": "Escape" })));
    again(1);
    as_before(&app.act(json!({ "type": "set_live_position", "at": 5 })));
    // The new picture takes the place of the old one, with its pin, and undo brings that back.
    again(2);
    let state = app.input(json!({ "key": "Space" }));
    let now = files(&state);
    assert_eq!((&now[..2], &now[3..], now.len(), now[2] == taken[2]), (&taken[..2], &taken[3..], 5, false));
    assert_eq!((state["playhead"]["pos"].as_u64(), &state["project"]["frames"][2]["pin"]), (Some(5), &json!("thumb")));
    as_before(&app.input(json!({ "key": "U" })));
    // Not even closing the app.
    again(2);
    let dir = app.quit();
    let app = App::start_in(dir);
    as_before(&app.state());
}

#[test]
fn a_late_photo_goes_where_it_was_meant_for() {
    let app = App::start();
    app.act(json!({ "type": "select_camera", "id": "sim-dslr" }));
    app.until("the camera runs", |s| s["camera"]["status"] == "running" && !s["camera"]["size"].is_null());
    let taken = files(&app.input(json!([{ "key": "Space" }, { "key": "Space" }])));
    // While the camera is busy with one for the end, one asks to take another again.
    let quick = |action: Value| drop(app.http("POST", "/action?wait=0", &action.to_string(), ""));
    quick(json!([{ "type": "capture" }, { "type": "retake_frame", "frame": 0 }]));
    let state = app.until("it arrived", |s| frames(s) == 3);
    assert_eq!((&files(&state)[..2], &state["retaking"], &state["playhead"]["slot"]), (&taken[..], &json!(true), &json!("live")));
    app.input(json!({ "key": "Space" }));
    let state = app.until("it was replaced", |s| s["captures_pending"] == 0);
    let now = files(&state);
    assert_eq!((now.len(), &now[1], now[0] == taken[0], state["project"]["live_at"].as_u64()), (3, &taken[1], false, Some(3)));
}

#[test]
fn several_deleted_at_once_come_back_at_once() {
    let app = App::start();
    let start = files(&app.post("/simulate", json!({ "frames": 12 })));
    let state = app.input(json!(vec![json!({ "key": "Delete" }); 7]));
    assert_eq!(frames(&state), 5);
    assert!(state["notices"].to_string().contains("7 frames deleted"), "{}", state["notices"]);
    assert_eq!(files(&app.input(json!({ "click": "Undo" }))), start);
}


#[test]
fn two_exports_at_once_do_not_overwrite_each_other() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 30 }));
    let out = tempfile::tempdir().unwrap();
    let film = out.path().join("film.mp4");
    let export = |size: Value| json!({ "type": "export", "format": "mp4", "out": film, "size": size });
    app.act(json!([export(json!([960, 540])), export(json!([480, 270]))]));
    assert_eq!(ffprobe(&film).split(',').nth(1), Some("960"));
    assert_eq!(ffprobe(&out.path().join("film 2.mp4")).split(',').nth(1), Some("480"));
}

#[test]
fn the_simple_view_cannot_be_broken() {
    let app = App::start();
    app.input(json!([{ "click": "Settings" }, { "click": "Start kiosk mode with a new project" }]));
    // Everything a small child may press.
    let mash = ["Space", "Space", "Space", "Delete", "Z", "K", "X", "T", "U", "S", "E", "Escape", "Tab", "Backspace", "A", "G"];
    let began = Instant::now();
    let state = app.input(json!(mash.iter().map(|k| json!({ "key": k })).collect::<Vec<_>>()));
    // On a slow computer there is time for a second one, which is then meant.
    let taken = frames(&state);
    assert!((1..=1 + began.elapsed().as_millis() / 600).contains(&(taken as u128)), "one picture for all of it, not {taken}");
    assert_eq!((&state["ui"]["dialog"], &state["ui"]["simple"]), (&Value::Null, &json!(true)));
    assert_eq!((&state["project"]["onion"]["enabled"], &state["project"]["even_brightness"]), (&json!(true), &json!(false)));
    std::thread::sleep(Duration::from_millis(650));
    assert_eq!(frames(&app.input(json!({ "click": "Take picture" }))), taken + 1);
    // Pictures are not taken while the film plays, and it ends on the live view.
    app.act(json!({ "type": "set_fps", "fps": 1 }));
    std::thread::sleep(Duration::from_millis(650));
    let state = app.input(json!([{ "click": "Watch" }, { "key": "Space" }]));
    assert_eq!((&state["playing"], frames(&state)), (&json!(true), taken + 1));
    let state = app.until("it is over", |s| s["playing"] == false);
    assert_eq!(state["playhead"]["slot"], "live");
    assert_eq!(frames(&app.input(json!({ "click": "Oops" }))), taken);
    // The next family. The first film is kept, and quitting does not lead out.
    let first = app.state()["dir"].clone();
    let state = app.input(json!([{ "click": "New film" }]));
    assert_eq!((frames(&state), state["dir"] == first), (0, false));
    let dir = app.quit();
    let app = App::start_in(dir);
    assert_eq!(app.state()["ui"]["simple"], true);
    app.input(json!({ "click": "Exit kiosk mode" }));
    assert_eq!(app.state()["ui"]["simple"], true, "a click is not enough");
}

#[test]
fn new_films_begin_afresh_or_alike() {
    let app = App::start();
    app.input(json!({ "key": "Space" }));
    app.act(json!([{ "type": "set_fps", "fps": 24 }, { "type": "set_per_picture", "frames": 2 }, { "type": "set_shape", "shape": [9, 16] }]));
    let settings = |s: &Value| (s["project"]["fps"].as_f64().unwrap(), s["project"]["per_picture"].as_u64().unwrap(), s["project"]["shape"].clone());
    let mine = (24.0, 2, json!([9, 16]));
    assert_eq!(settings(&app.act(json!({ "type": "new_project" }))), (12.0, 1, Value::Null));
    app.act(json!([{ "type": "set_fps", "fps": 24 }, { "type": "set_per_picture", "frames": 2 }, { "type": "set_shape", "shape": [9, 16] }]));
    let state = app.act(json!({ "type": "new_project", "alike": true }));
    assert_eq!(settings(&state), mine);
    app.act(json!([{ "type": "set_start", "like_this": true }, { "type": "set_fps", "fps": 6 }]));
    assert_eq!(settings(&app.act(json!({ "type": "new_project" }))), mine);
}

#[test]
fn files_dropped_on_the_dialog_go_into_it() {
    let app = App::start();
    let dir = tempfile::tempdir().unwrap();
    let voice = dir.path().join("Voice.m4a");
    ffmpeg(&["-f", "lavfi", "-i", "sine=300:d=2", "-c:a", "aac", voice.to_str().unwrap()]);
    app.input(json!([{ "key": "Space" }, { "key": "Space" }, { "click": "Add layer" }, { "click": "Video, image or audio…" }, { "drop": [voice] }]));
    assert_eq!(app.state()["project"]["overlays"], json!([]), "not behind its back");
    let state = app.input(json!({ "click": "Add" }));
    // It starts with the film, although one was on the live view after the last picture.
    assert_eq!((&state["project"]["overlays"][0]["start"], &state["ui"]["dialog"]), (&json!(0), &Value::Null));
}

#[test]
fn an_export_is_offered_in_the_size_that_suits() {
    let app = App::start();
    let out = tempfile::tempdir().unwrap();
    app.input(json!([{ "key": "Space" }, { "key": "Space" }]));
    app.act(json!({ "type": "set_shape", "shape": [9, 16] }));
    app.input(json!({ "key": "X" }));
    assert!(app.get("/ui").to_string().contains("1080 × 1920"), "{}", app.get("/ui"));
    // A click on the name and typing replaces it.
    app.input(json!([{ "click": "File name" }, { "text": "Mug" }]));
    assert!(app.get("/ui").to_string().contains("Mug.mp4"));
    app.input(json!({ "click": "Cancel" }));
    let gif = out.path().join("a.gif");
    app.act(json!({ "type": "export", "format": "gif", "out": gif, "size": [270, 480] }));
    assert!(ffprobe(&gif).starts_with("gif,270,480"));
}

#[test]
fn edits_while_a_picture_is_taken_again_leave_the_end_where_it_is() {
    let app = App::start();
    let start = files(&app.post("/simulate", json!({ "frames": 10, "camera": "sim" })));
    let live = |s: &Value| s["project"]["live_at"].as_u64();
    let again = || app.act(json!([{ "type": "goto_frame", "frame": 2 }, { "type": "retake_frame", "frame": 2 }]));
    again();
    app.act(json!({ "type": "set_fps", "fps": 6 }));
    let state = app.input(json!([{ "key": "U" }, { "key": "U" }]));
    assert_eq!((live(&state), state["project"]["fps"].as_f64()), (Some(10), Some(12.0)));
    // Pictures that arrive meanwhile go to the end.
    let from = tempfile::tempdir().unwrap();
    image::RgbImage::new(64, 36).save(from.path().join("a.png")).unwrap();
    again();
    let state = app.act(json!({ "type": "import_frames", "paths": [from.path()] }));
    assert_eq!((&files(&state)[..10], live(&state)), (&start[..], Some(11)));
    app.act(json!({ "type": "undo" }));
    // A move is by what one sees, one place.
    again();
    app.act(json!({ "type": "goto_frame", "frame": 5 }));
    let state = app.input(json!({ "key": "Period" }));
    assert_eq!((&files(&state)[5], &files(&state)[6], live(&state)), (&start[6], &start[5], Some(10)));
    app.act(json!({ "type": "undo" }));
    // A copy goes on with it.
    again();
    let state = app.act(json!({ "type": "save_as", "path": app.dir.path().join("copy") }));
    assert_eq!((&state["retaking"], live(&state), files(&state).len()), (&json!(true), Some(2), 10));
    let state = app.input(json!({ "key": "Space" }));
    assert_eq!((live(&state), files(&state).len(), files(&state)[2] == start[2]), (Some(10), 10, false));
}

#[test]
fn the_simple_view_starts_clean() {
    let app = App::start();
    let mine = app.input(json!([{ "key": "Space" }, { "key": "Space" }, { "key": "F" }]));
    app.act(json!([{ "type": "set_timer", "seconds": 60 }, { "type": "new_project" }, { "type": "ui", "ui": { "simple": true } }]));
    let state = app.state();
    assert!(state["dir"] != mine["dir"] && state["timer"].is_null() && state["flipped"].is_null() && frames(&state) == 0);
    std::thread::sleep(Duration::from_millis(900));
    assert!(app.state()["flipped"].is_null());
    // A film of one picture is played often enough to be seen.
    app.input(json!({ "key": "Space" }));
    let began = Instant::now();
    app.input(json!({ "click": "Watch" }));
    app.until("it is over", |s| s["playing"] == false);
    assert!(began.elapsed() > Duration::from_millis(400));
    assert_eq!(app.state()["project"]["looped"], true);
}

#[test]
fn a_voice_is_recorded_to_the_film() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 30, "project": { "fps": 20 }, "camera": "sim" }));
    app.act(json!({ "type": "goto_frame", "frame": 10 }));
    app.input(json!([{ "click": "Add layer" }, { "click": "Record voice-over" }]));
    let state = app.until("the film plays along", |s| s["recording"]["seconds"].as_f64() > Some(1.0));
    assert_eq!(state["playing"], true);
    // Space ends it, and takes no picture.
    let state = app.input(json!({ "key": "Space" }));
    let sound = &state["project"]["overlays"][0];
    assert_eq!((&state["recording"], frames(&state), &sound["name"], &sound["kind"]), (&Value::Null, 30, &json!("Recording 1"), &json!("sound")));
    let (start, count) = (sound["start"].as_i64().unwrap(), sound["count"].as_i64().unwrap());
    assert!((10..=11).contains(&start) && (25..150).contains(&count), "{start} {count}");
    assert!(Path::new(state["dir"].as_str().unwrap()).join("overlays").join(sound["dir"].as_str().unwrap()).join("sound.wav").exists());
    // Or it is thrown away.
    app.act(json!({ "type": "start_recording" }));
    assert!(app.fail(json!({ "type": "capture" })).contains("Stop the recording"));
    // After the count-in.
    app.until("it records", |s| s["recording"]["seconds"].as_f64() > Some(0.6));
    let state = app.input(json!({ "click": "Discard" }));
    assert_eq!(state["project"]["overlays"].as_array().unwrap().len(), 1);
}

#[test]
fn a_held_picture_is_dragged_whole() {
    let app = App::start();
    let start = files(&app.post("/simulate", json!({ "frames": 4 })));
    app.act(json!([{ "type": "hold_all", "frames": 3 }, { "type": "ui", "ui": { "timeline_zoom": 60 } }, { "type": "goto_live" }]));
    let ui = app.get("/ui");
    let y = ui.as_array().unwrap().iter().find(|e| e["label"] == "Frames").unwrap()["rect"][1].as_f64().unwrap() + 30.0;
    let x = |slot: f64| 208.0 + slot * 60.0;
    // By its middle, past the third one.
    let state = app.input(json!({ "drag": { "from": [x(4.5), y], "to": [x(9.1), y] } }));
    let now = files(&state);
    let wanted: Vec<_> = [0, 2, 1, 3].iter().flat_map(|i| vec![start[*i].clone(); 3]).collect();
    assert_eq!(now, wanted);
}

#[test]
fn a_pin_can_be_described_while_the_film_plays() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 60, "project": { "fps": 10, "looped": true }, "pos": 20 }));
    app.input(json!([{ "key": "P" }, { "key": "M" }, { "text": "left arm" }, { "key": "Enter" }]));
    let state = app.state();
    assert_eq!(state["playing"], true);
    let pins: Vec<_> = state["project"]["frames"].as_array().unwrap().iter().filter_map(|f| f["pin"].as_str()).collect();
    assert_eq!(pins, ["left arm"]);
    app.input(json!({ "key": "P" }));
    assert!(app.get("/ui").to_string().contains("left arm"), "the pins are listed");
}

#[test]
fn another_shape_is_for_that_file_only() {
    let app = App::start();
    let out = tempfile::tempdir().unwrap();
    app.post("/simulate", json!({ "frames": 3 }));
    let film = out.path().join("tall.mp4");
    let state = app.act(json!({ "type": "export", "format": "mp4", "out": film, "shape": [9, 16], "size": [540, 960] }));
    assert!(ffprobe(&film).starts_with("h264,540,960"));
    assert_eq!(state["project"].get("shape"), None);
}


#[test]
fn a_recording_is_kept_whatever_comes_next() {
    let app = App::start();
    app.input(json!([{ "key": "Space" }, { "key": "Space" }]));
    app.act(json!({ "type": "start_recording" }));
    let first = app.until("it runs", |s| s["recording"]["seconds"].as_f64() > Some(0.7))["dir"].clone();
    app.act(json!({ "type": "new_project" }));
    let state = app.act(json!({ "type": "open_project", "path": first }));
    assert_eq!(state["project"]["overlays"][0]["name"], "Recording 1");
    // Pausing ends it too: the film would no longer run along with the voice. Esc does not lose it.
    for key in ["P", "Escape"] {
        app.act(json!({ "type": "start_recording" }));
        app.until("it runs", |s| s["recording"]["seconds"].as_f64() > Some(0.7));
        let state = app.input(json!({ "key": key }));
        assert_eq!((&state["recording"], &state["playing"]), (&Value::Null, &json!(false)));
    }
    assert_eq!(app.state()["project"]["overlays"].as_array().unwrap().len(), 3);
}

#[test]
fn what_was_taken_out_can_be_put_back_even_later() {
    let app = App::start();
    let taken = files(&app.input(json!([{ "key": "Space" }, { "key": "Space" }, { "key": "Space" }])));
    app.act(json!({ "type": "delete_frames", "from": 0, "to": 1 }));
    let dir = app.quit();
    let app = App::start_in(dir);
    assert!(!app.state()["can_undo"].as_bool().unwrap());
    app.input(json!([{ "click": "Project menu" }, { "click": "Deleted frames…" }]));
    app.act(json!({ "type": "list_taken_out" }));
    let state = app.input(json!({ "click": format!("Restore {}", taken[1]) }));
    assert_eq!((files(&state), &state["ui"]["dialog"]), (vec![taken[1].clone(), taken[2].clone()], &Value::Null));
    assert!(app.fail(json!({ "type": "put_back", "file": "../project.json" })).contains("not there"));
    assert_eq!(frames(&app.input(json!({ "key": "U" }))), 1);
}

#[test]
fn undo_says_what_and_shows_where() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 10, "camera": "sim" }));
    app.act(json!([{ "type": "goto_frame", "frame": 2 }, { "type": "retake_frame", "frame": 2 }]));
    app.input(json!({ "key": "Space" }));
    app.act(json!({ "type": "goto_frame", "frame": 7 }));
    let state = app.input(json!({ "key": "U" }));
    assert_eq!(state["playhead"]["pos"], 2);
    assert!(app.get("/ui").to_string().contains("Undone: capture"));
}


#[test]
fn the_picture_keeps_its_place_whatever_is_added() {
    let app = App::start();
    let place = |app: &App| {
        let ui = app.get("/ui");
        ui.as_array().unwrap().iter().find(|e| e["label"] == "Capture").unwrap()["rect"].clone()
    };
    app.post("/simulate", json!({ "frames": 5, "words": ["one"] }));
    let one = place(&app);
    app.post("/simulate", json!({ "frames": 5, "words": ["one"], "overlay_frames": 10, "overlay_clips": 3 }));
    assert_eq!(place(&app), one);
}

#[test]
fn moving_to_the_live_slot_puts_it_before_that() {
    let app = App::start();
    let f = files(&app.post("/simulate", json!({ "frames": 3 })));
    app.act(json!([{ "type": "set_live_position", "at": 2 }, { "type": "goto_frame", "frame": 0 }]));
    let state = app.input(json!({ "key": "Period" }));
    assert_eq!((files(&state), state["project"]["live_at"].as_u64()), (vec![f[1].clone(), f[0].clone(), f[2].clone()], Some(2)));
}


#[test]
fn a_picture_goes_back_where_it_was() {
    let app = App::start();
    let start = files(&app.post("/simulate", json!({ "frames": 8, "camera": "sim" })));
    app.act(json!([{ "type": "hold", "frame": 3, "frames": 2 }, { "type": "delete_frames", "from": 3, "to": 4 }, { "type": "goto_live" }]));
    let state = app.act(json!({ "type": "put_back", "file": start[3] }));
    let now = files(&state);
    assert_eq!((&now[3], &now[4], &now[5], state["playhead"]["pos"].as_u64()), (&start[3], &start[3], &start[4], Some(3)));
    // One that was taken again goes next to the new one.
    app.act(json!([{ "type": "goto_frame", "frame": 6 }, { "type": "retake_frame", "frame": 6 }]));
    app.input(json!({ "key": "Space" }));
    let state = app.act(json!({ "type": "put_back", "file": start[5] }));
    assert_eq!((&files(&state)[5], &files(&state)[6]), (&start[4], &start[5]));
}

#[test]
fn deleting_twice_deletes_two_pictures() {
    let app = App::start();
    let state = app.post("/simulate", json!({ "frames": 6, "words": ["one"], "ui": { "timeline_zoom": 60 } }));
    app.act(json!({ "type": "select", "item": { "overlay": state["project"]["overlays"][0]["id"] } }));
    app.act(json!({ "type": "goto_frame", "frame": 2 }));
    let state = app.input(json!([{ "key": "Delete" }, { "key": "Delete" }]));
    assert_eq!((frames(&state), state["project"]["overlays"].as_array().unwrap().len()), (4, 1));
}


#[test]
fn recordings_share_a_row_and_the_shutter_stays() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 40, "project": { "fps": 10 }, "camera": "sim" }));
    let shutter = |app: &App| app.get("/ui").to_string().split("Capture").nth(1).unwrap().split(']').next().unwrap().to_owned();
    let mut rows = Vec::new();
    let before = shutter(&app);
    for from in [0, 20, 0] {
        app.act(json!([{ "type": "goto_frame", "frame": from }, { "type": "start_recording" }]));
        app.until("something is said", |s| s["recording"]["seconds"].as_f64() > Some(1.0));
        let state = app.act(json!({ "type": "stop_recording", "keep": true }));
        rows.push(state["project"]["overlays"].as_array().unwrap().last().unwrap()["row"].clone());
    }
    assert_eq!(rows, [0, 0, 1], "the third is said over the first");
    app.act(json!({ "type": "goto_live" }));
    assert_eq!(shutter(&app), before);
}


/// Mean brightness of a square of the screenshot around a canvas point.
fn look(image: &image::RgbImage, at: [f64; 2]) -> [f64; 3] {
    let mut sum = [0.0; 3];
    for dy in 0..7 {
        for dx in 0..7 {
            let p = image[(at[0] as u32 + dx - 3, at[1] as u32 + dy - 3)].0;
            (0..3).for_each(|c| sum[c] += p[c] as f64 / 49.0);
        }
    }
    sum
}

#[test]
fn onion_skins_blend_by_opacity_and_falloff() {
    let app = App::start();
    let from = tempfile::tempdir().unwrap();
    for (i, colour) in [[200, 0, 0], [0, 200, 0], [0, 0, 200], [0, 0, 0]].into_iter().enumerate() {
        image::RgbImage::from_pixel(320, 180, image::Rgb(colour)).save(from.path().join(format!("{i}.png"))).unwrap();
    }
    app.act(json!({ "type": "import_frames", "paths": [from.path()] }));
    let onion = |before: u32, after: u32, opacity: f64, falloff: f64| {
        json!({ "type": "set_onion", "onion": { "enabled": true, "before": before, "after": after, "opacity": opacity, "falloff": falloff, "tint": false, "on_pictures": true } })
    };
    let see = |action: Value| {
        app.act(action);
        let at = app.canvas()(0.6, 0.6);
        look(&app.screenshot(), at)
    };
    app.act(json!({ "type": "goto_frame", "frame": 3 }));
    let near = |got: [f64; 3], want: [f64; 3]| {
        assert!((0..3).all(|c| (got[c] - want[c]).abs() < 6.0), "{got:?}, wanted {want:?}");
    };
    // Black, then blue at 50%.
    near(see(onion(1, 0, 0.5, 0.5)), [0.0, 0.0, 100.0]);
    // Green at 25% first, then blue at 50% over it.
    near(see(onion(2, 0, 0.5, 0.5)), [0.0, 25.0, 100.0]);
    // No falloff: green as strong as blue before blue covers half of it.
    near(see(onion(2, 0, 0.5, 0.0)), [0.0, 50.0, 100.0]);
    // Frames after.
    app.act(json!({ "type": "goto_frame", "frame": 0 }));
    near(see(onion(0, 1, 0.5, 0.5)), [100.0, 100.0, 0.0]);
    near(see(json!({ "type": "set_onion", "onion": { "enabled": false } })), [200.0, 0.0, 0.0]);
}

#[test]
fn a_path_is_drawn_with_the_pen_and_edited() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 4 }));
    let at = app.canvas();
    app.input(json!([
        { "key": "B" },
        { "drag": { "from": at(0.3, 0.7), "to": at(0.5, 0.3) } },
        { "drag": { "from": at(1.3, 0.7), "to": at(1.5, 0.9) } },
        { "key": "Enter" }
    ]));
    let state = app.state();
    let layer = &state["project"]["overlays"][0];
    let anchors = &layer["path"]["anchors"];
    assert_eq!((anchors.as_array().unwrap().len(), &layer["kind"]), (2, &json!("path")), "{layer:#}");
    for (value, wanted) in [(&anchors[0]["p"][0], 0.3), (&anchors[0]["h_out"][1], -0.4), (&anchors[1]["h_in"][0], -0.2)] {
        assert!(close(value, wanted, 0.01), "{value} {wanted}");
    }
    assert_eq!(state["tool"], "select");
    assert_eq!(layer["start"], 4, "starts at the frame about to be taken");

    // Move its end, then a handle.
    let state = app.input(json!({ "drag": { "from": at(1.3, 0.7), "to": at(1.4, 0.5) } }));
    assert!(close(&state["project"]["overlays"][0]["path"]["anchors"][1]["p"][1], 0.5, 0.01));
    let state = app.input(json!({ "drag": { "from": at(0.5, 0.3), "to": at(0.3, 0.2) } }));
    assert!(close(&state["project"]["overlays"][0]["path"]["anchors"][0]["h_out"][0], 0.0, 0.01), "{}", state["project"]["overlays"][0]);

    let mut layer = state["project"]["overlays"][0].clone();
    (layer["path"]["easing"], layer["path"]["ticks"]) = (json!("cubic_in"), json!(20));
    let state = app.act(json!({ "type": "put_overlay", "overlay": layer }));
    assert_eq!(state["project"]["overlays"][0]["path"]["easing"], "cubic_in");
    let state = app.input(json!({ "key": "Delete" }));
    assert_eq!((state["project"]["overlays"].as_array().unwrap().len(), frames(&state)), (0, 4), "the path, not a frame");
}

#[test]
fn a_video_overlay_is_placed_timed_and_shown() {
    let app = App::start();
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("ref clip.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=640x360:rate=24:duration=2", "-pix_fmt", "yuv420p", clip.to_str().unwrap()]);
    app.post("/simulate", json!({ "frames": 12, "project": { "fps": 12 } }));
    app.act(json!({ "type": "goto_frame", "frame": 2 }));
    let state = app.act(json!({ "type": "import_overlay", "source": clip, "start": 0.5, "duration": 1.0 }));
    let overlay = &state["project"]["overlays"][0];
    assert_eq!((&overlay["count"], &overlay["fps"], &overlay["start"]), (&json!(24), &json!(24.0), &json!(2)));
    assert_eq!(overlay["timing"], json!({ "mode": "real_time", "speed": 1.0 }));
    assert_eq!(state["selected"], json!({ "overlay": overlay["id"] }));

    // Drag the middle to move, a corner to scale evenly, and with Alt each way on its own.
    let at = app.canvas();
    let middle = 960.0 / 540.0 / 2.0;
    let mut put = overlay.clone();
    put["scale"] = json!([0.5, 0.5]);
    app.act(json!({ "type": "put_overlay", "overlay": put }));
    let state = app.input(json!({ "drag": { "from": at(middle, 0.5), "to": at(middle + 0.1, 0.4) } }));
    let center = &state["project"]["overlays"][0]["center"];
    assert!(close(&center[0], middle + 0.1, 0.01) && close(&center[1], 0.4, 0.01), "{center}");
    let (cx, cy, half) = (middle + 0.1, 0.4, (middle / 2.0, 0.25));
    let corner = at(cx + half.0, cy + half.1);
    let state = app.input(json!({ "drag": { "from": corner, "to": at(cx + half.0 * 1.2, cy + half.1 * 1.2) } }));
    let scale = &state["project"]["overlays"][0]["scale"];
    assert!(close(&scale[0], 0.6, 0.01) && close(&scale[1], 0.6, 0.01), "{scale}");
    let corner = at(cx + half.0 * 1.2, cy + half.1 * 1.2);
    let to = at(cx + half.0 * 0.8, cy + half.1 * 1.2);
    let state = app.input(json!({ "drag": { "from": corner, "to": to, "modifiers": ["alt"] } }));
    let scale = &state["project"]["overlays"][0]["scale"];
    assert!(close(&scale[0], 0.4, 0.01) && close(&scale[1], 0.6, 0.01), "{scale}");

    // It shows on frames from 2 on, and not before.
    let with = |frame: u32, on: bool| {
        app.act(json!([{ "type": "goto_frame", "frame": frame }, { "type": "show_overlays", "on": on }]));
        app.screenshot()
    };
    let differ = |frame| {
        let (a, b) = (with(frame, true), with(frame, false));
        let [x, y] = at(cx, cy);
        (0..40).any(|d| look(&a, [x + d as f64, y]) != look(&b, [x + d as f64, y]))
    };
    assert!(differ(3));
    assert!(!differ(1));
}

#[test]
fn camera_trouble_is_explained_and_does_not_lose_pictures() {
    let app = App::start();
    app.input(json!({ "key": "Space" }));
    app.act(json!({ "type": "simulate_camera_error", "message": "The camera was unplugged" }));
    assert!(app.fail(json!({ "type": "capture" })).contains("unplugged"));
    assert!(app.get("/ui").to_string().contains("The camera is not working"));
    app.act(json!({ "type": "simulate_camera_error", "message": null }));
    assert_eq!(frames(&app.input(json!({ "key": "Space" }))), 2);
    let events = app.get("/events?since=0").to_string();
    assert!(events.contains("camera failed") && events.contains("picture taken"), "{events}");
    app.act(json!({ "type": "select_camera", "id": null }));
    assert!(app.fail(json!({ "type": "capture" })).contains("Choose a camera"));
}

#[test]
fn projects_are_kept_apart_and_never_overwritten() {
    let app = App::start();
    let first = app.input(json!({ "key": "Space" }));
    let second = app.input(json!([{ "key": "N", "modifiers": ["command"] }, { "key": "Enter" }, { "key": "Space" }, { "key": "Space" }]));
    assert_ne!(first["dir"], second["dir"]);
    assert_eq!(frames(&second), 2);
    let copy = app.dir.path().join("copy");
    let state = app.act(json!({ "type": "save_as", "path": copy }));
    assert_eq!((frames(&state), state["dir"].as_str()), (2, copy.to_str()));
    assert!(app.fail(json!({ "type": "save_as", "path": first["dir"] })).contains("already exists"));
    let state = app.act(json!({ "type": "open_project", "path": first["dir"] }));
    assert_eq!(files(&state), files(&first));
    // A simulated state is a scratch project; the user's stays as it was.
    app.post("/simulate", json!({ "frames": 3 }));
    assert_eq!(files(&app.act(json!({ "type": "open_project", "path": first["dir"] }))), files(&first));
}

#[test]
fn two_windows_cannot_overwrite_each_other() {
    let first = App::start();
    let taken = first.input(json!([{ "key": "Space" }, { "key": "Space" }]));
    // The second one starts on the same settings, whose last project is in use.
    let second = App::start_at(first.dir.path(), tempfile::tempdir().unwrap());
    let state = second.state();
    assert_ne!(state["dir"], taken["dir"]);
    assert!(state["notices"].to_string().contains("already open"), "{}", state["notices"]);
    assert!(second.fail(json!({ "type": "open_project", "path": taken["dir"] })).contains("already open"));
    first.input(json!({ "key": "Space" }));
    second.quit();
    let dir = first.quit();
    let again = App::start_in(dir);
    assert_eq!(frames(&again.state()), 3);
}

#[test]
fn missing_pictures_keep_their_place() {
    let app = App::start();
    let state = app.input(json!([{ "key": "Space" }, { "key": "Space" }, { "key": "Space" }]));
    let (file, aside) = (frame_file(&state, 1), app.dir.path().join("aside.png"));
    app.act(json!({ "type": "new_project" }));
    std::fs::rename(&file, &aside).unwrap();
    let opened = app.act(json!({ "type": "open_project", "path": state["dir"] }));
    assert_eq!(files(&opened), files(&state));
    assert!(opened["notices"].to_string().contains("missing"));
    app.act(json!([{ "type": "set_fps", "fps": 20 }, { "type": "new_project" }]));
    std::fs::rename(&aside, &file).unwrap();
    let opened = app.act(json!({ "type": "open_project", "path": state["dir"] }));
    assert_eq!(files(&opened), files(&state));
}

#[test]
fn a_project_folder_that_moves_away_is_not_recreated() {
    let app = App::start();
    let state = app.input(json!({ "key": "Space" }));
    let (dir, moved) = (PathBuf::from(state["dir"].as_str().unwrap()), app.dir.path().join("moved"));
    std::fs::rename(&dir, &moved).unwrap();
    assert!(app.fail(json!({ "type": "capture" })).contains("moved or deleted"));
    assert!(!dir.exists());
    let state = app.act(json!({ "type": "open_project", "path": moved }));
    assert_eq!(frames(&state), 1);
}

#[test]
fn a_new_project_never_takes_over_the_last_one() {
    let app = App::start();
    let line = json!({ "kind": "path", "path": { "anchors": [{ "p": [0.2, 0.5] }, { "p": [1.0, 0.5] }] } });
    let first = app.state()["dir"].clone();
    let second = app.act(json!([{ "type": "put_overlay", "overlay": line }, { "type": "new_project" }, { "type": "put_overlay", "overlay": line }, { "type": "put_overlay", "overlay": line }]));
    assert_ne!(second["dir"], first);
    let state = app.act(json!({ "type": "open_project", "path": first }));
    assert_eq!(state["project"]["overlays"].as_array().unwrap().len(), 1);
}

#[test]
fn undo_brings_back_the_picture_size() {
    let app = App::start();
    let from = tempfile::tempdir().unwrap();
    image::RgbImage::new(400, 300).save(from.path().join("a.png")).unwrap();
    app.act(json!({ "type": "import_frames", "paths": [from.path()] }));
    app.act(json!({ "type": "delete_frames", "from": 0, "to": 0 }));
    app.until("the project takes the camera's shape", |s| s["project"]["width"] == 1280);
    assert_eq!(app.act(json!({ "type": "undo" }))["project"]["width"], 400);
}

#[test]
fn delete_means_what_was_clicked_last() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 10, "overlay_frames": 24, "pos": 2 }));
    let at = app.canvas();
    let cell = app.state()["ui"]["timeline_zoom"].as_f64().unwrap();
    // Asked for each time: the strip moves when the last reference goes.
    let frame = |i: f64| {
        let ui = app.get("/ui");
        let strip = ui.as_array().unwrap().iter().find(|e| e["label"] == "Frames").unwrap()["rect"].clone();
        [208.0 + (i + 0.5) * cell, strip[1].as_f64().unwrap() + 30.0]
    };
    let count = |s: &Value| (frames(s), s["project"]["overlays"].as_array().unwrap().len());
    let state = app.input(json!([{ "click": at(0.8, 0.5) }, { "click": frame(4.0) }, { "key": "Delete" }]));
    assert_eq!(count(&state), (9, 1));
    let state = app.input(json!([{ "click": frame(4.0) }, { "click": at(0.8, 0.5) }, { "key": "Delete" }]));
    assert_eq!(count(&state), (9, 0));

    // Shift-click measures from the frame clicked first, both ways.
    let shift = |i| json!({ "click": frame(i), "modifiers": ["shift"] });
    let state = app.input(json!([{ "click": frame(7.0) }, shift(5.0), shift(3.0)]));
    assert_eq!(state["picked"], json!([3, 7]));
    let state = app.input(shift(8.0));
    assert_eq!(state["picked"], json!([7, 8]));
}

#[test]
fn stepping_to_a_frame_makes_delete_mean_it() {
    let app = App::start();
    app.act(json!({ "type": "put_overlay", "overlay": { "kind": "path", "path": { "anchors": [{ "p": [0.2, 0.5] }, { "p": [1.0, 0.5] }] } } }));
    let state = app.input(json!([{ "key": "Space" }, { "key": "Space" }, { "key": "ArrowLeft" }, { "key": "Delete" }]));
    assert_eq!((frames(&state), state["project"]["overlays"].as_array().unwrap().len()), (1, 1));
}

#[test]
fn taking_a_frame_again_replaces_just_that_one() {
    let app = App::start();
    let before = files(&app.post("/simulate", json!({ "frames": 5 })));
    let state = app.act(json!({ "type": "retake_frame", "frame": 2 }));
    assert_eq!((frames(&state), &state["playhead"]), (5, &json!({ "pos": 2, "slot": "live" })));
    assert_eq!(files(&app.input(json!({ "key": "Z", "modifiers": ["command"] }))), before, "one undo is enough");
    app.act(json!({ "type": "retake_frame", "frame": 2 }));
    let state = app.input(json!([{ "key": "Space" }, { "key": "Space" }]));
    let after = files(&state);
    assert_eq!((after.len(), &after[..2], &after[3..5]), (6, &before[..2], &before[3..5]));
    assert_ne!(after[2], before[2]);
    assert_eq!(state["playhead"], json!({ "pos": 6, "slot": "live" }));
}

#[test]
fn saving_a_copy_goes_on_in_the_copy() {
    let app = App::start();
    let old = app.input(json!([{ "key": "Space" }, { "key": "Space" }]));
    let copy = app.dir.path().join("Second cut");
    app.act(json!({ "type": "save_as", "path": copy }));
    let state = app.input(json!([{ "key": "Space" }, { "key": "Z", "modifiers": ["command"] }, { "key": "Z", "modifiers": ["command"] }]));
    assert_eq!((state["dir"].as_str(), frames(&state)), (copy.to_str(), 1), "history comes along");
    assert_eq!(frames(&app.act(json!({ "type": "open_project", "path": old["dir"] }))), 2, "the old one is as it was");
}

/// Mean brightness of a corner of the set where nothing moves.
fn corner(image: &image::RgbImage) -> f64 {
    let (w, h) = (image.width() / 10, image.height() / 10);
    let sum: u64 = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| image[(x, y)].0[1] as u64).sum();
    sum as f64 / (w * h) as f64
}
/// Largest change from one to the next, as a fraction.
fn worst(levels: &[f64]) -> f64 {
    levels.windows(2).map(|w| (w[1] / w[0] - 1.0).abs()).fold(0.0, f64::max)
}

#[test]
fn even_brightness_stops_flicker_in_view_and_export_only_when_on() {
    let app = App::start();
    let state = app.post("/simulate", json!({ "frames": 16, "flicker": 0.2 }));
    assert_eq!(state["project"]["even_brightness"], false, "off until asked for");
    let originals: Vec<_> = (0..16).map(|i| std::fs::read(frame_file(&state, i)).unwrap()).collect();
    let out = tempfile::tempdir().unwrap();
    let export = |name: &str, range: Value| -> Vec<f64> {
        let folder = out.path().join(name);
        app.act(json!({ "type": "export", "format": "png", "out": folder, "range": range }));
        let mut files: Vec<_> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        files.iter().map(|f| corner(&image::open(f).unwrap().to_rgb8())).collect()
    };
    let at = app.canvas();
    let seen = || -> Vec<f64> {
        (3..7)
            .map(|i| {
                app.act(json!([{ "type": "set_onion", "onion": { "enabled": false } }, { "type": "goto_frame", "frame": i }]));
                look(&app.screenshot(), at(0.4, 0.1))[1]
            })
            .collect()
    };
    let (raw, raw_seen) = (export("raw", Value::Null), seen());
    assert!(worst(&raw) > 0.2 && worst(&raw_seen) > 0.1, "{raw:?} {raw_seen:?}");

    let state = app.input(json!({ "key": "E" }));
    assert_eq!(state["project"]["even_brightness"], true);
    let (even, even_seen) = (export("even", Value::Null), seen());
    assert!(worst(&even) < 0.03 && worst(&even_seen) < 0.03, "{even:?} {even_seen:?}");
    // A part of the film comes out as it does in the whole.
    assert_eq!(export("part", json!([4, 9])), even[4..=9]);

    // A new picture joins in by itself, and the originals are never touched.
    let state = app.input(json!([{ "key": "L" }, { "key": "Space" }]));
    assert_eq!(state["brightness_gains"].as_array().unwrap().len(), 17);
    assert!((0..16).all(|i| std::fs::read(frame_file(&state, i)).unwrap() == originals[i]));

    app.input(json!({ "click": "Deflicker" }));
    assert_eq!(export("off", json!([0, 15])), raw);
}

#[test]
fn the_brightness_number_never_moves_the_panel() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 12, "flicker": 0.2 }));
    // Where the section below starts.
    let below = || {
        let ui = app.get("/ui");
        ui.as_array().unwrap().iter().find(|e| e["label"] == "Deflicker").unwrap()["rect"].clone()
    };
    let off = below();
    app.act(json!({ "type": "set_even_brightness", "on": true }));
    assert_eq!(below(), off, "live");
    let mut numbers = std::collections::BTreeSet::new();
    for i in 0..12 {
        let state = app.act(json!({ "type": "goto_frame", "frame": i }));
        assert_eq!(below(), off, "frame {i}");
        numbers.insert((state["brightness_gains"][i].as_f64().unwrap() * 100.0).round() as i64);
    }
    assert!(numbers.len() > 4 && numbers.iter().any(|n| *n < 100) && numbers.iter().any(|n| *n > 100));
}

#[test]
fn every_slider_explains_itself() {
    let app = App::start();
    let line = json!({ "kind": "path", "path": { "anchors": [{ "p": [0.2, 0.5] }, { "p": [1.0, 0.5] }] } });
    let state = app.post("/simulate", json!({ "frames": 4, "overlay_frames": 24, "pos": 3 }));
    let overlay = state["project"]["overlays"][0]["id"].clone();
    let explains = |name: &str, words: &str| {
        app.input(json!([{ "move": [5, 5] }]));
        let ui = app.get("/ui");
        let r = ui.as_array().unwrap().iter().find(|e| e["label"] == name).unwrap_or_else(|| panic!("no {name}"));
        let r: [f64; 4] = serde_json::from_value(r["rect"].clone()).unwrap();
        app.input(json!({ "move": [r[0] + 10.0, (r[1] + r[3]) / 2.0] }));
        let give_up = Instant::now() + Duration::from_secs(5);
        while !app.get("/ui").to_string().contains(words) {
            assert!(Instant::now() < give_up, "{name} does not say {words:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    app.act(json!({ "type": "set_onion", "onion": { "before": 2, "opacity": 0.4, "falloff": 0.5 } }));
    explains("Onion frames before", "Number of previous exposures");
    explains("Onion opacity", "Opacity of the nearest");
    app.input(json!({ "click": "More onion skinning settings" }));
    explains("Onion frames after", "Number of following exposures");
    explains("Onion falloff", "nearest first: 40%, 20%");
    explains("Timeline zoom", "Timeline zoom");
    app.act(json!({ "type": "select", "item": { "overlay": overlay } }));
    explains("Layer opacity", "Opacity over the frame");
    app.act(json!({ "type": "put_overlay", "overlay": line }));
    explains("Tick size", "5% of the frame height");
}

impl App {
    /// Where a frame of a row of clips is on screen, `part` of the way across the frame.
    fn clips(&self) -> impl Fn(f64, usize) -> [f64; 2] + use<> {
        let ui = self.get("/ui");
        let area = ui.as_array().unwrap().iter().find(|e| e["label"] == "Layer clips").unwrap()["rect"].clone();
        let area: [f64; 4] = serde_json::from_value(area).unwrap();
        let state = self.state();
        let cell = state["ui"]["timeline_zoom"].as_f64().unwrap();
        // Those with words are higher.
        let spoken: Vec<String> = state["words"].as_object().unwrap().keys().cloned().collect();
        let layers: Vec<(usize, f64)> = state["project"]["overlays"].as_array().unwrap().iter()
            .map(|o| (o["row"].as_u64().unwrap() as usize, if spoken.contains(&o["id"].to_string()) { 50.0 } else { 30.0 })).collect();
        let height = move |row: usize| layers.iter().filter(|l| l.0 == row).map(|l| l.1).fold(30.0, f64::max);
        move |frame, row| [area[0] + 12.0 + frame * cell, area[1] + (0..row).map(&height).sum::<f64>() + height(row) / 2.0]
    }
}

/// `(name, row, first frame, frames)` of each clip, by row and start. Frames of 24 fps clips at 12.
fn clips(state: &Value) -> Vec<(String, u64, i64, i64)> {
    let mut all: Vec<_> = state["project"]["overlays"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            let to = o["source_out"].as_f64().filter(|v| *v > 0.0).unwrap_or(o["count"].as_f64().unwrap());
            let length = ((to - o["source_in"].as_f64().unwrap()) / 2.0).round() as i64;
            (o["name"].as_str().unwrap().to_owned(), o["row"].as_u64().unwrap(), o["start"].as_i64().unwrap(), length)
        })
        .collect();
    all.sort_by_key(|c| (c.1, c.2));
    all
}
fn clip(name: &str, row: u64, start: i64, length: i64) -> (String, u64, i64, i64) {
    (name.to_owned(), row, start, length)
}

#[test]
fn a_reference_is_cut_dragged_and_trimmed_in_the_timeline() {
    let app = App::start();
    // 24 source frames at 24 fps last 12 frames here.
    app.post("/simulate", json!({ "frames": 6, "overlay_frames": 24, "pos": 0, "ui": { "timeline_zoom": 40 } }));
    let at = app.clips();
    let state = app.input(json!([{ "key": "ArrowRight" }, { "key": "ArrowRight" }, { "key": "ArrowRight" }, { "key": "C" }]));
    assert_eq!(clips(&state), [clip("Test clip", 0, 0, 3), clip("Test clip 2", 0, 3, 9)]);
    // The menu cuts where it was opened.
    app.input(json!({ "right_click": at(8.5, 0) }));
    let state = app.input(json!({ "click": "Split at frame 9" }));
    let cut = [clip("Test clip", 0, 0, 3), clip("Test clip 2", 0, 3, 5), clip("Test clip 3", 0, 8, 4)];
    assert_eq!(clips(&state), cut);

    // The last part moves on, and the middle one then has room to show more again.
    let state = app.input(json!({ "drag": { "from": at(9.5, 0), "to": at(15.5, 0) } }));
    assert_eq!(clips(&state)[2], clip("Test clip 3", 0, 14, 4));
    let state = app.input(json!({ "drag": { "from": at(7.95, 0), "to": at(10.95, 0) } }));
    assert_eq!(clips(&state)[1], clip("Test clip 2", 0, 3, 8));
    let state = app.input(json!({ "drag": { "from": at(3.03, 0), "to": at(5.0, 0) } }));
    assert_eq!(clips(&state)[1], clip("Test clip 2", 0, 5, 6));
    // Never on top of a neighbour.
    let state = app.input(json!({ "drag": { "from": at(7.5, 0), "to": at(12.5, 0) } }));
    assert_eq!(clips(&state)[1], clip("Test clip 2", 0, 8, 6));

    // Under the last row is a new one.
    let below = [at(15.5, 0)[0], at(15.5, 0)[1] + 56.0];
    let state = app.input(json!({ "drag": { "from": at(15.5, 0), "to": below } }));
    assert_eq!(clips(&state)[2], clip("Test clip 3", 1, 14, 4));

    // Clicked, Delete means the clip. Everything can be undone.
    let state = app.input(json!([{ "click": app.clips()(1.5, 0) }, { "key": "Delete" }]));
    assert_eq!((clips(&state).len(), frames(&state)), (2, 6));
    let undo = json!({ "key": "Z", "modifiers": ["command"] });
    let state = app.input(json!(vec![undo; 6]));
    assert_eq!(clips(&state), cut);
}

#[test]
fn locked_clips_stay_put_and_bad_cuts_are_explained() {
    let app = App::start();
    let state = app.post("/simulate", json!({ "frames": 6, "overlay_frames": 24, "pos": 3, "ui": { "timeline_zoom": 40 } }));
    let id = state["project"]["overlays"][0]["id"].clone();
    let before = clips(&state);
    let at = app.clips();
    app.input(json!({ "right_click": at(5.5, 0) }));
    app.input(json!({ "click": "Lock" }));
    let state = app.input(json!({ "drag": { "from": at(5.5, 0), "to": at(9.5, 0) } }));
    assert_eq!(clips(&state), before);
    assert!(app.fail(json!({ "type": "cut_overlay", "id": id })).contains("locked"));
    assert!(app.fail(json!({ "type": "delete_overlay", "id": id })).contains("locked"));
    app.act(json!([{ "type": "select", "item": "none" }, { "type": "goto_frame", "frame": 0 }]));
    assert!(app.fail(json!({ "type": "cut_overlay" })).contains("no clip to split"));
}

#[test]
fn playing_everything_goes_to_the_end_of_the_longest_reference() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 4, "overlay_frames": 20, "project": { "fps": 12, "looped": false } }));
    app.act(json!({ "type": "set_onion", "onion": { "enabled": false } }));
    assert_eq!(app.state()["plays"], json!([0, 9]));
    // The live slot is played over without showing the camera.
    app.act(json!([{ "type": "goto_frame", "frame": 0 }, { "type": "play" }]));
    let mut seen = std::collections::BTreeSet::new();
    let state = loop {
        let state = app.state();
        if state["playing"] == false {
            break state;
        }
        seen.insert(state["playhead"]["slot"].to_string());
        std::thread::sleep(Duration::from_millis(15));
    };
    // A slow computer does not see all of them.
    assert!(!seen.contains("\"live\"") && seen.iter().any(|slot| slot.contains("empty")), "{seen:?}");
    assert_eq!(state["playhead"]["pos"], 9);

    let state = app.input(json!({ "click": "Play: All layers" }));
    assert_eq!((&state["project"]["play_all"], &state["plays"]), (&json!(false), &json!([0, 3])));
    app.act(json!([{ "type": "goto_frame", "frame": 0 }, { "type": "play" }]));
    let state = app.until("playback ends", |s| s["playing"] == false);
    assert_eq!(state["playhead"]["slot"], json!({ "frame": 3 }));
}

#[test]
fn pictures_only_hides_references_while_playing() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 3, "overlay_frames": 6, "project": { "fps": 1 } }));
    app.act(json!({ "type": "set_onion", "onion": { "enabled": false } }));
    let at = app.canvas()(0.02, 0.5);
    let edge = |action: Value| {
        app.act(action);
        // The clip has a green border; the picture has none there.
        let [r, g, b] = look(&app.screenshot(), [at[0] - 8.0, at[1]]);
        g > r + 20.0 && g > b + 20.0
    };
    assert!(edge(json!([{ "type": "goto_frame", "frame": 0 }, { "type": "play" }])));
    assert!(!edge(json!([{ "type": "set_play_all", "on": false }, { "type": "goto_frame", "frame": 0 }, { "type": "play" }])));
    assert!(edge(json!({ "type": "stop" })), "they are only hidden while playing");
}

#[test]
fn speed_changes_keep_cut_clips_together_and_undo() {
    let app = App::start();
    let state = app.post("/simulate", json!({ "frames": 4, "overlay_frames": 24, "project": { "fps": 12 } }));
    let id = state["project"]["overlays"][0]["id"].clone();
    app.act(json!({ "type": "cut_overlay", "id": id, "at": 5 }));
    let state = app.act(json!({ "type": "set_fps", "fps": 24 }));
    assert_eq!((clips(&state)[0].2, clips(&state)[1].2), (0, 10));
    let state = app.act(json!({ "type": "undo" }));
    assert_eq!((state["project"]["fps"].as_f64(), clips(&state)[1].2), (Some(12.0), 5));
}

#[test]
fn several_references_are_added_at_once() {
    let app = App::start();
    let dir = tempfile::tempdir().unwrap();
    let mut actions = Vec::new();
    for name in ["one", "two", "three"] {
        let clip = dir.path().join(format!("{name}.mp4"));
        ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=320x180:rate=24:duration=1", "-pix_fmt", "yuv420p", clip.to_str().unwrap()]);
        actions.push(json!({ "type": "import_overlay", "source": clip }));
    }
    let state = app.act(json!(actions));
    let mut names: Vec<_> = clips(&state).into_iter().map(|c| c.0).collect();
    let rows: Vec<_> = clips(&state).into_iter().map(|c| c.1).collect();
    names.sort();
    assert_eq!((names, rows), (["one", "three", "two"].map(String::from).to_vec(), vec![0, 1, 2]));
    // In the dialog, links go together in one field.
    app.input(json!([{ "click": "Add layer" }, { "click": "Video, image or audio…" }, { "click": "File or link" }, { "text": "https://a.example/1 https://a.example/2" }]));
    assert!(app.get("/ui").to_string().contains("\"Add 2\""));
}

fn row_of(state: &Value, name: &str) -> usize {
    let all = state["project"]["overlays"].as_array().unwrap();
    all.iter().find(|o| o["name"] == name).unwrap()["row"].as_u64().unwrap() as usize
}

#[test]
fn a_voice_shows_its_words_at_the_right_frames() {
    let app = App::start();
    // Said at 0.25, 0.75 and 1.25 s: at 12 fps in frames 3, 9 and 15, counted from 0.
    let state = app.post("/simulate", json!({ "frames": 6, "words": ["Hello", "there,", "you."], "pos": 0 }));
    let id = state["project"]["overlays"][0]["id"].to_string();
    let words = |s: &Value, id: &str| -> Vec<(String, i64)> {
        let said = s["words"][id].as_array().unwrap();
        said.iter().map(|w| (w["text"].as_str().unwrap().into(), w["frame"].as_f64().unwrap() as i64)).collect()
    };
    let hello = |a, b, c| vec![("Hello".to_owned(), a), ("there,".to_owned(), b), ("you.".to_owned(), c)];
    assert_eq!(words(&state, &id), hello(3, 9, 15));
    assert_eq!(state["plays"], json!([0, 23]));
    // At another speed they are at other frames, and at the same time.
    assert_eq!(words(&app.act(json!({ "type": "set_fps", "fps": 24 })), &id), hello(6, 18, 30));
    app.act(json!({ "type": "undo" }));
    // Cut between two words, each part has its own, and they move with it.
    app.act(json!([{ "type": "goto", "pos": 7 }, { "type": "select", "item": "none" }]));
    let state = app.input(json!({ "key": "C" }));
    let rest = state["selected"]["overlay"].to_string();
    assert_eq!((words(&state, &id), words(&state, &rest)), (hello(3, 9, 15)[..1].to_vec(), hello(3, 9, 15)[1..].to_vec()));
    let state = app.act(json!({ "type": "move_overlay", "id": state["selected"]["overlay"], "start": 17 }));
    assert_eq!(words(&state, &rest), hello(3, 19, 25)[1..]);
    // From the word under the pointer to its frame.
    app.act(json!({ "type": "ui", "ui": { "timeline_zoom": 40 } }));
    let row = row_of(&state, "Test voice");
    app.input(json!({ "right_click": app.clips()(3.6, row) }));
    let state = app.input(json!({ "click": "Go to “Hello”, frame 4" }));
    assert_eq!(state["playhead"]["pos"], 3);
}

#[test]
fn a_sound_plays_unless_muted() {
    let app = App::start();
    let state = app.post("/simulate", json!({ "frames": 6, "words": ["one", "two"], "pos": 0 }));
    let clip = state["project"]["overlays"][0].clone();
    let sounding = |action: Value| app.act(action)["sounding"].clone();
    assert_eq!(sounding(json!({ "type": "play" })), 1);
    assert_eq!(sounding(json!({ "type": "set_play_all", "on": false })), 1, "it is part of the film");
    assert_eq!(sounding(json!({ "type": "set_play_all", "on": true })), 1);
    app.input(json!({ "click": "Mute Test voice" }));
    assert_eq!(app.state()["sounding"], Value::Null);
    assert_eq!(sounding(json!({ "type": "put_overlay", "overlay": clip })), 1);
    assert_eq!(sounding(json!({ "type": "stop" })), Value::Null);
    // It cannot be seen in the picture, nor taken hold of there.
    let state = app.input(json!([{ "key": "Escape" }, { "click": app.canvas()(0.9, 0.5) }]));
    assert_eq!(state["selected"], "none");
}

#[test]
fn a_recording_is_added_as_a_sound_and_kept() {
    let app = App::start();
    let dir = tempfile::tempdir().unwrap();
    let voice = dir.path().join("My voice.m4a");
    ffmpeg(&["-f", "lavfi", "-i", "sine=300:d=2", "-c:a", "aac", voice.to_str().unwrap()]);
    let film = dir.path().join("film.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=64x64:d=1", "-f", "lavfi", "-i", "sine=300:d=1", film.to_str().unwrap()]);
    app.input(json!({ "key": "Space" }));
    let state = app.act(json!([
        { "type": "import_overlay", "source": voice, "words": false },
        { "type": "import_overlay", "source": film, "sound": true, "words": false }
    ]));
    let sounds = state["project"]["overlays"].as_array().unwrap();
    assert!(sounds.iter().all(|o| o["kind"] == "sound"), "{sounds:?} {}", state["notices"]);
    let long = sounds.iter().find(|o| o["name"] == "My voice").unwrap();
    assert!((195..=206).contains(&long["count"].as_i64().unwrap()), "{long}");
    let path = Path::new(state["dir"].as_str().unwrap()).join("overlays").join(long["dir"].as_str().unwrap());
    assert!(path.join("sound.wav").exists());
    // A video without sound says so.
    let silent = dir.path().join("silent.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=64x64:d=1", silent.to_str().unwrap()]);
    let state = app.act(json!({ "type": "import_overlay", "source": silent, "sound": true, "words": false }));
    assert!(state["notices"].to_string().contains("no sound in it"), "{}", state["notices"]);

    let app = App::start_in(app.quit());
    let state = app.state();
    assert_eq!(state["project"]["overlays"].as_array().unwrap().len(), 2);
    app.act(json!([{ "type": "goto_frame", "frame": 0 }, { "type": "play" }]));
    assert_eq!(app.state()["sounding"], 2);
}

/// Needs the recommended speech model on this computer and macOS's `say`.
#[test]
#[ignore]
fn words_are_found_in_real_speech() {
    let app = App::start();
    let dir = tempfile::tempdir().unwrap();
    let voice = dir.path().join("voice.aiff");
    let text = "[[slnc 1000]] Hello puppet. [[slnc 1500]] Wave your hand.";
    assert!(Command::new("say").arg("-o").arg(&voice).arg(text).status().unwrap().success());
    let state = app.act(json!({ "type": "import_overlay", "source": voice }));
    let id = state["project"]["overlays"][0]["id"].to_string();
    let said = state["words"][&id].as_array().unwrap_or_else(|| panic!("{}", state["notices"]));
    let words: Vec<_> = said.iter()
        .map(|w| w["text"].as_str().unwrap().to_lowercase().trim_matches(|c: char| !c.is_alphanumeric()).to_owned())
        .collect();
    assert_eq!(words, ["hello", "puppet", "wave", "your", "hand"], "{said:?}");
    // A second of silence is twelve frames.
    let first = said[0]["frame"].as_f64().unwrap();
    assert!((9.0..=15.0).contains(&first), "{said:?}");
}

#[test]
fn passing_over_a_point_does_not_pick_it() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 2 }));
    let at = app.canvas();
    let state = app.input(json!([
        { "key": "B" }, { "click": at(0.3, 0.6) }, { "click": at(0.8, 0.3) }, { "key": "Backspace" }, { "click": at(0.8, 0.4) },
        { "click": at(1.3, 0.6) }, { "key": "Enter" }, { "move": at(0.8, 0.4) }, { "key": "Delete" }
    ]));
    assert_eq!((state["project"]["overlays"].as_array().unwrap().len(), frames(&state)), (0, 2));
    // Half drawn, nothing else hears the keys.
    let state = app.input(json!([
        { "key": "B" }, { "key": "Backspace" }, { "click": at(0.3, 0.6) }, { "key": "Enter" }, { "key": "Z", "modifiers": ["command"] }
    ]));
    assert_eq!((frames(&state), &state["playing"], &state["tool"]), (2, &json!(false), &json!("pen")));
}

#[test]
fn typing_a_length_stretches_the_clip_to_it() {
    let app = App::start();
    let state = app.post("/simulate", json!({ "frames": 4, "overlay_frames": 240, "project": { "fps": 12 } }));
    let id = &state["project"]["overlays"][0]["id"];
    app.act(json!({ "type": "select", "item": { "overlay": id } }));
    let panel = [1300, 400];
    app.input(json!({ "scroll": { "at": panel, "by": [0, -150] } }));
    let state = app.input(json!([{ "click": "Duration" }, { "text": "3" }, { "text": "0" }, { "text": "0" }, { "key": "Enter" }]));
    let speed = &state["project"]["overlays"][0]["timing"]["speed"];
    // 240 frames of a 24 fps clip over 300 frames at 12 fps.
    assert!(close(speed, 0.4, 0.001), "{speed}");
}

#[test]
fn web_pages_cannot_use_the_control_api() {
    let app = App::start();
    assert_eq!(app.http("GET", "/state", "", "Origin: http://evil.example\r\n").0, 403);
    assert_eq!(app.http("POST", "/action", "{\"type\":\"nope\"}", "").0, 400);
    assert_eq!(app.http("GET", "/nope", "", "").0, 404);
}

/// Needs the network and yt-dlp: `cargo test -- --ignored youtube`.
#[test]
#[ignore]
fn youtube_link_becomes_an_overlay() {
    let app = App::start();
    let state = app.act(json!({ "type": "import_overlay", "source": "https://www.youtube.com/watch?v=jNQXAC9IVRw", "start": 2, "duration": 3 }));
    let overlay = &state["project"]["overlays"][0];
    assert_eq!(overlay["count"], 45, "{}", state["notices"]);
    assert!(overlay["name"].as_str().unwrap().contains("zoo"));
}

#[test]
fn a_dslr_gives_full_size_photos() {
    let app = App::start();
    app.act(json!({"type": "select_camera", "id": "sim-dslr"}));
    let s = app.until("it runs", |s| s["camera"]["status"] == "running" && !s["camera"]["size"].is_null());
    assert_eq!((&s["camera"]["takes_photos"], &s["camera"]["name"]), (&json!(true), &json!("Simulated DSLR")));
    assert_eq!(s["project"]["width"], 1280);
    app.input(json!([{"key": "Space"}, {"key": "Space"}, {"key": "Space"}]));
    let s = app.until("three photos", |s| s["project"]["frames"].as_array().unwrap().len() == 3);
    assert_eq!((&s["project"]["width"], &s["project"]["height"]), (&json!(3840), &json!(2160)));
    let dir = PathBuf::from(s["dir"].as_str().unwrap()).join("frames");
    let mut seen = Vec::new();
    for frame in s["project"]["frames"].as_array().unwrap() {
        let file = frame["file"].as_str().unwrap();
        assert!(file.ends_with(".jpg"), "{file}");
        assert_eq!(image::image_dimensions(dir.join(file)).unwrap(), (3840, 2160));
        seen.push(std::fs::read(dir.join(file)).unwrap());
    }
    assert!(seen[0] != seen[1] && seen[1] != seen[2]);

    // Closing the camera in the middle of a photo is no reason to hang or to count wrong.
    app.http("POST", "/action?wait=0", &json!([{"type": "capture"}, {"type": "select_camera", "id": "sim"}]).to_string(), "");
    let s = app.until("nothing pending", |s| s["captures_pending"] == 0 && s["camera"]["status"] == "running");
    let n = s["project"]["frames"].as_array().unwrap().len();
    assert!(n == 3 || n == 4);
    let s = app.act(json!({"type": "capture"}));
    assert_eq!(s["project"]["width"], 3840, "a smaller picture does not change the film");
}

#[test]
fn network_cameras_are_remembered_and_their_passwords_kept_out_of_sight() {
    let app = App::start();
    assert!(app.fail(json!({"type": "add_network_camera", "address": "file:///etc/hosts"})).contains("rtsp://"));
    app.input(json!([{"click": "Camera menu"}]));
    app.input(json!([{"click": "Connect a camera or phone…"}, {"click": "Network"}, {"click": "Address"},
        {"text": "http://ann:sesame@127.0.0.1:9/video"}]));
    let s = app.input(json!([{"key": "Enter"}]));
    assert_eq!(s["camera"]["name"], "127.0.0.1:9/video");
    let s = app.until("it fails", |s| !s["camera"]["status"]["failed"].is_null());
    assert!(s["camera"]["status"]["failed"].as_str().unwrap().contains("cannot be reached"));
    assert!(!app.get("/events").to_string().contains("sesame"));
    assert!(!app.get("/ui").to_string().contains("sesame"));
    let s = app.act(json!({"type": "refresh_cameras"}));
    let kinds: Vec<_> = s["camera"]["available"].as_array().unwrap().iter().map(|c| c["kind"].as_str().unwrap()).collect();
    assert_eq!((kinds.iter().filter(|k| **k == "network").count(), *kinds.last().unwrap()), (1, "simulated"));

    app.until("settings are saved", |s| s["settings"]["network_cameras"][0].is_string());
    std::thread::sleep(Duration::from_millis(900));
    let app = App::start_in(app.quit());
    assert_eq!(app.state()["settings"]["network_cameras"].as_array().unwrap().len(), 1);
    // Agents and scripts have it without the password, and that is enough.
    assert!(!app.get("/state").to_string().contains("sesame") && !app.get("/summary").to_string().contains("sesame"));
    app.act(json!([{"type": "select_camera", "id": "sim"}, {"type": "select_camera", "id": "http://127.0.0.1:9/video"}]));
    let saved = || std::fs::read_to_string(app.dir.path().join("data/settings.json")).unwrap();
    app.until("the whole address is saved", |_| saved().matches("sesame").count() == 2);
    let s = app.act(json!({"type": "remove_network_camera", "address": "http://127.0.0.1:9/video"}));
    assert!(s["settings"]["network_cameras"].as_array().unwrap().is_empty());
}

#[test]
fn a_project_from_someone_else_calls_no_address() {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let address = format!("http://{}/video", server.local_addr().unwrap());
    let app = App::start();
    let dir = app.dir.path().join("theirs");
    std::fs::create_dir(&dir).unwrap();
    for camera in [address.as_str(), "file:///etc/hosts", "file://127.0.0.1/share/x.mp4"] {
        let film = json!({ "version": 2, "angles": [{ "id": 1, "name": "Above", "camera": camera }] });
        std::fs::write(dir.join("project.json"), film.to_string()).unwrap();
        app.act(json!([{ "type": "new_project" }, { "type": "open_project", "path": dir }]));
        let s = app.until("it is refused", |s| !s["angles"][1]["camera"]["status"]["failed"].is_null());
        assert!(s["angles"][1]["camera"]["status"].to_string().contains("not one of yours"), "{}", s["angles"][1]);
        assert!(app.fail(json!({ "type": "select_camera", "id": camera })).contains("not one of yours"));
    }
    std::thread::sleep(Duration::from_millis(1500));
    assert!(server.accept().is_err(), "it was called");
}

#[test]
fn an_export_never_replaces_anything() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 2 }));
    let out = tempfile::tempdir().unwrap();
    let mine = |name: &str| out.path().join(name);
    std::fs::write(mine("film.gif"), "mine").unwrap();
    std::fs::create_dir_all(mine("pictures")).unwrap();
    std::fs::write(mine("pictures/Untitled_0001.png"), "mine").unwrap();
    std::fs::create_dir(mine("empty")).unwrap();
    for (format, name) in [("gif", "film.gif"), ("png", "pictures"), ("png", "empty")] {
        app.act(json!({ "type": "export", "format": format, "out": mine(name) }));
    }
    assert_eq!(std::fs::read(mine("film.gif")).unwrap(), b"mine");
    assert_eq!(std::fs::read_dir(mine("pictures")).unwrap().count(), 1);
    assert!(mine("film 2.gif").is_file());
    assert_eq!((std::fs::read_dir(mine("pictures 2")).unwrap().count(), std::fs::read_dir(mine("empty")).unwrap().count()), (2, 2));
}

/// Adds the simulated DSLR as a second angle. Returns its id.
fn second_angle(app: &App) -> u64 {
    let s = app.act(json!({"type": "add_angle", "camera": "sim-dslr", "name": "Above"}));
    let id = s["project"]["view"].as_u64().unwrap();
    app.until("both cameras run", |s| {
        let angles = s["angles"].as_array().unwrap();
        angles.len() == 2 && angles.iter().all(|a| a["camera"]["status"] == "running" && !a["camera"]["size"].is_null())
    });
    id
}

fn shots(s: &Value) -> &Vec<Value> {
    s["project"]["frames"].as_array().unwrap()
}

#[test]
fn one_press_takes_a_picture_from_every_angle() {
    let app = App::start();
    let above = second_angle(&app);
    let key = above.to_string();
    app.input(json!([{"key": "Space"}, {"key": "Space"}, {"key": "Space"}]));
    let s = app.until("three frames", |s| shots(s).len() == 3 && s["captures_pending"] == 0);
    let dir = PathBuf::from(s["dir"].as_str().unwrap()).join("frames");
    let mut files = std::collections::BTreeSet::new();
    for frame in shots(&s) {
        let (front, above) = (frame["file"].as_str().unwrap(), frame["angles"][&key].as_str().unwrap());
        assert_eq!(image::image_dimensions(dir.join(front)).unwrap(), (1280, 720));
        assert_eq!(image::image_dimensions(dir.join(above)).unwrap(), (3840, 2160));
        files.extend([front.to_owned(), above.to_owned()]);
    }
    assert_eq!(files.len(), 6);
    assert_eq!((&s["project"]["width"], &s["project"]["angles"][0]["width"]), (&json!(1280), &json!(3840)));

    // Editing frames keeps the angles together.
    let before = shots(&s).clone();
    let s = app.act(json!({"type": "move_frames", "from": 0, "to": 0, "pos": 3}));
    assert_eq!(shots(&s)[2], before[0]);
    app.act(json!({"type": "delete_frames", "from": 0, "to": 0}));
    app.act(json!({"type": "undo"}));
    let s = app.act(json!({"type": "undo"}));
    assert_eq!(*shots(&s), before);

    // The number keys and the tiles change the angle.
    assert_eq!(app.input(json!([{"key": "1"}]))["camera"]["name"], "Simulated camera");
    assert_eq!(app.input(json!([{"click": "Above"}]))["camera"]["name"], "Simulated DSLR");
    assert!(app.fail(json!({"type": "select_camera", "id": "sim"})).contains("Angle 1 uses this camera already"));

    // Each angle is exported at its own size.
    let out = app.dir.path().join("out");
    for (angle, size) in [(0, (1280, 720)), (above, (3840, 2160))] {
        let out = out.join(angle.to_string());
        app.act(json!({"type": "export", "format": "png", "out": out, "angle": angle}));
        let first = std::fs::read_dir(&out).unwrap().map(|f| f.unwrap().path()).min().unwrap();
        assert_eq!(image::image_dimensions(first).unwrap(), size);
    }

    // The film is as it was after opening it again, cameras included.
    let app = App::start_in(app.quit());
    let s = app.until("both cameras run", |s| s["angles"].as_array().unwrap().iter().all(|a| a["camera"]["status"] == "running"));
    assert_eq!((shots(&s), &s["project"]["version"]), (&before, &json!(2)));
    assert_eq!(s["angles"][1]["camera"]["name"], "Simulated DSLR");
}

#[test]
fn no_angle_is_left_out_by_accident() {
    let app = App::start();
    let above = second_angle(&app);
    let key = above.to_string();
    app.act(json!({"type": "capture"}));
    let s = app.until("a frame", |s| shots(s).len() == 1 && s["captures_pending"] == 0);
    let first = shots(&s)[0].clone();

    // One camera has trouble: nothing is taken, and it says which.
    app.act(json!({"type": "simulate_camera_error", "message": "The camera was unplugged."}));
    let why = app.fail(json!({"type": "capture"}));
    assert!(why.contains("Above is not ready. The camera was unplugged."), "{why}");
    assert_eq!(shots(&app.state()).len(), 1);

    // Turned off on purpose, the others go on without it.
    app.act(json!({"type": "select_camera", "id": null}));
    app.act(json!({"type": "capture"}));
    let s = app.until("another frame", |s| shots(s).len() == 2);
    assert!(shots(&s)[1]["angles"].is_null());

    // Taking a frame again keeps what the camera that is off had taken.
    app.act(json!({"type": "retake_frame", "frame": 0}));
    app.act(json!({"type": "capture"}));
    let s = app.until("it is taken", |s| shots(s).len() == 2 && s["captures_pending"] == 0);
    assert_eq!(shots(&s)[0]["angles"][&key], first["angles"][&key]);
    assert_ne!(shots(&s)[0]["file"], first["file"]);

    // Paths belong to the angle they were drawn over.
    let s = app.act(json!({"type": "put_overlay", "overlay": {"kind": "path", "path": {"anchors": [{"p": [0.2, 0.5]}, {"p": [1.5, 0.5]}]}}}));
    let path = s["project"]["overlays"][0]["id"].clone();
    assert_eq!(s["project"]["overlays"][0]["angle"], above);
    assert_eq!(app.act(json!({"type": "show_angle", "angle": 0}))["selected"], "none");
    assert_eq!(app.act(json!({"type": "select", "item": {"overlay": path}}))["project"]["view"], above);

    // An angle can go and come back.
    let s = app.act(json!({"type": "remove_angle", "angle": above}));
    assert_eq!((s["angles"].as_array().unwrap().len(), s["project"]["overlays"].as_array().unwrap().len()), (1, 0));
    assert_eq!(shots(&s).len(), 2);
    let s = app.act(json!({"type": "undo"}));
    assert_eq!(shots(&s)[0]["angles"][&key], first["angles"][&key]);
    assert!(app.fail(json!({"type": "remove_angle", "angle": 0})).contains("Only angles you have added"));
}

#[test]
fn sections_of_the_inspector_can_be_closed() {
    let app = App::start();
    let state = app.post("/simulate", json!({ "frames": 6, "overlay_frames": 6 }));
    let overlay = state["project"]["overlays"][0]["id"].clone();
    let shows = |label: &str| app.get("/ui").to_string().contains(label);
    assert!(shows("Onion opacity") && shows("Shoot on 2s"));
    // A row that is too wide would push all of the panel out of sight.
    let ui = app.get("/ui");
    let left = |label: &str| ui.as_array().unwrap().iter().find(|e| e["label"] == label).unwrap()["rect"][0].as_f64().unwrap();
    let right = ui.as_array().unwrap().iter().find(|e| e["label"] == "Apply exposure to all frames").unwrap()["rect"][2].as_f64().unwrap();
    assert!(right - left("Collapse Shot") <= 262.0, "{right}");
    app.input(json!({ "click": "Collapse Onion skinning" }));
    assert!(!shows("Onion opacity") && shows("Shoot on 2s"), "only that one");
    // The switch in its title still works.
    assert_eq!(app.input(json!({ "click": "Hide onion skinning" }))["project"]["onion"]["enabled"], false);
    for section in ["shot", "layer", "markers"] {
        app.act(json!({ "type": "collapse_section", "section": section, "on": true }));
    }
    assert!(!shows("Shoot on 2s"));
    assert!(app.fail(json!({ "type": "collapse_section", "section": "nope", "on": true })).contains("no section"));
    // Choosing something opens the section with its settings, which can be closed again.
    app.act(json!({ "type": "select", "item": { "overlay": overlay } }));
    app.until("its settings are open", |_| shows("Layer opacity"));
    app.input(json!({ "click": "Collapse Video" }));
    assert!(!shows("Layer opacity"));
    // The app remembers it.
    let app = App::start_in(app.quit());
    let labels = app.get("/ui").to_string();
    assert!(labels.contains("Expand Onion skinning") && labels.contains("Expand Shot"), "{labels}");
    app.input(json!({ "click": "Expand Onion skinning" }));
    assert!(app.get("/ui").to_string().contains("Onion opacity"));
}

#[test]
fn a_project_from_when_there_were_titles_is_left_alone() {
    let app = App::start();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("project.json");
    let text = r#"{"version":3,"overlays":[{"id":1,"kind":"text","words":{"text":"Bear"}}]}"#;
    std::fs::write(&file, text).unwrap();
    assert!(app.fail(json!({ "type": "open_project", "path": dir.path() })).contains("another version"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
}

/// The names of the layers, the one in front first.
fn layers(state: &Value) -> Vec<String> {
    let mut all: Vec<_> = state["project"]["overlays"].as_array().unwrap().iter()
        .map(|o| (o["row"].as_u64().unwrap(), o["start"].as_i64().unwrap(), o["name"].as_str().unwrap().to_owned())).collect();
    all.sort();
    all.into_iter().map(|o| o.2).collect()
}

#[test]
fn layers_are_arranged_hidden_and_locked_by_their_heads() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6, "overlay_frames": 12, "overlay_clips": 2, "words": ["one"], "pos": 0 }));
    let arc = json!({ "kind": "path", "name": "Arc", "path": { "anchors": [{ "p": [0.2, 0.5] }, { "p": [1.0, 0.5] }] } });
    let state = app.act(json!([{ "type": "put_overlay", "overlay": arc }, { "type": "size_panels", "path": [], "sizes": [480, 380] }]));
    assert_eq!(layers(&state), ["Arc", "Test clip 2", "Test clip 1", "Test voice"]);
    let head = |name: &str| {
        let ui = app.get("/ui");
        let r = ui.as_array().unwrap().iter().find(|e| e["label"] == format!("Layer {name}")).unwrap_or_else(|| panic!("no {name}"))["rect"].clone();
        let r: [f64; 4] = serde_json::from_value(r).unwrap();
        [r[0] + 60.0, (r[1] + r[3]) / 2.0]
    };
    // A path goes behind a video, and a sound to the front, as any other.
    let below = |[x, y]: [f64; 2], by: f64| [x, y + by];
    let state = app.input(json!({ "drag": { "from": head("Arc"), "to": below(head("Test clip 1"), 9.0) } }));
    assert_eq!(layers(&state), ["Test clip 2", "Test clip 1", "Arc", "Test voice"]);
    let state = app.input(json!({ "drag": { "from": head("Test voice"), "to": below(head("Test clip 2"), -9.0) } }));
    assert_eq!(layers(&state), ["Test voice", "Test clip 2", "Test clip 1", "Arc"]);
    // With the keys, and back with undo.
    let forward = json!({ "key": "CloseBracket", "modifiers": ["command"] });
    let state = app.input(json!([{ "click": head("Arc") }, forward, forward]));
    assert_eq!(layers(&state), ["Test voice", "Arc", "Test clip 2", "Test clip 1"]);
    assert_eq!(layers(&app.input(json!([{ "key": "U" }, { "key": "U" }]))), ["Test voice", "Test clip 2", "Test clip 1", "Arc"]);

    // The panel is about the one that is chosen, and nothing else.
    let shows = |label: &str| app.get("/ui").to_string().contains(&format!("\"{label}\""));
    app.input(json!({ "click": head("Arc") }));
    assert!(shows("Collapse Motion path") && shows("Easing") && !shows("Layer opacity") && !shows("Volume"));
    app.input(json!({ "click": head("Test voice") }));
    assert!(shows("Collapse Audio") && shows("Volume") && !shows("Easing") && !shows("Layer opacity"));
    app.input(json!({ "click": head("Test clip 1") }));
    assert!(shows("Collapse Video") && shows("Layer opacity") && !shows("Volume"));
    app.input(json!({ "key": "Escape" }));
    assert!(!shows("Collapse Video") && !shows("Layer opacity"));

    // Hiding and locking are for all parts of a layer that was cut.
    let state = app.act(json!([{ "type": "goto_frame", "frame": 2 }, { "type": "cut_overlay", "id": 9 }]));
    let _ = state;
    let parts = |state: &Value, key: &str| state["project"]["overlays"].as_array().unwrap().iter().filter(|o| o["name"].as_str().unwrap().starts_with("Test clip 2")).map(|o| o[key].clone()).collect::<Vec<_>>();
    let state = app.input(json!({ "click": "Hide Test clip 2" }));
    assert!(parts(&state, "visible").iter().all(|v| v == false), "{:?}", parts(&state, "visible"));
    let state = app.input(json!({ "click": "Lock Test clip 2" }));
    assert!(parts(&state, "locked").iter().all(|v| v == true));
}

#[test]
fn a_path_is_a_clip_that_can_be_moved_and_stretched() {
    let app = App::start();
    let arc = json!({ "kind": "path", "start": 2, "path": { "ticks": 6, "anchors": [{ "p": [0.2, 0.5] }, { "p": [1.0, 0.5] }] } });
    app.post("/simulate", json!({ "frames": 20, "pos": 0, "ui": { "timeline_zoom": 40 } }));
    app.act(json!([{ "type": "put_overlay", "overlay": arc }, { "type": "goto_frame", "frame": 0 }]));
    let at = app.clips();
    let span = |state: &Value| {
        let o = &state["project"]["overlays"][0];
        (o["start"].as_i64().unwrap(), o["path"]["ticks"].as_i64().unwrap())
    };
    let state = app.input(json!({ "drag": { "from": at(4.5, 0), "to": at(7.5, 0) } }));
    assert_eq!(span(&state), (5, 6));
    let state = app.input(json!({ "drag": { "from": at(10.92, 0), "to": at(13.0, 0) } }));
    assert_eq!(span(&state), (5, 8), "more frames for the same way");
    let state = app.input(json!({ "drag": { "from": at(5.03, 0), "to": at(9.0, 0) } }));
    assert_eq!(span(&state), (9, 4));
    assert!(app.fail(json!({ "type": "cut_overlay", "at": 10 })).contains("cannot be split"));
    // Hidden with the other layers that are seen.
    assert_eq!(app.input(json!({ "key": "R" }))["project"]["show_overlays"], false);
}

#[test]
fn the_timeline_can_be_made_higher_and_its_layers_scroll() {
    let app = App::start();
    let state = app.post("/simulate", json!({ "frames": 6, "overlay_frames": 12, "overlay_clips": 9, "pos": 0 }));
    let rect = |label: &str| -> Option<[f64; 4]> {
        let ui = app.get("/ui");
        ui.as_array().unwrap().iter().find(|e| e["label"] == label).map(|e| serde_json::from_value(e["rect"].clone()).unwrap())
    };
    let last = state["project"]["overlays"].as_array().unwrap().iter().find(|o| o["row"] == 8).unwrap().clone();
    let name = format!("Layer {}", last["name"].as_str().unwrap());
    let sight = rect("Layer clips").unwrap();
    assert!(rect(&name).is_none_or(|r| r[1] > sight[3]), "it does not fit");
    // Choosing it brings it into sight.
    app.act(json!({ "type": "select", "item": { "overlay": last["id"] } }));
    app.until("it is in sight", |_| rect(&name).is_some_and(|r| r[3] <= sight[3] + 1.0));

    let edge = rect("Resize Timeline").unwrap();
    let (x, y) = (600.0, (edge[1] + edge[3]) / 2.0);
    app.input(json!({ "drag": { "from": [x, y], "to": [x, y - 80.0] } }));
    let higher = rect("Layer clips").unwrap();
    assert!((higher[3] - higher[1] - (sight[3] - sight[1]) - 80.0).abs() < 8.0, "{sight:?} {higher:?}");
}

#[test]
fn the_pointer_says_what_can_be_done() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 8, "overlay_frames": 12, "overlay_clips": 2, "pos": 3, "ui": { "timeline_zoom": 60 } }));
    let over = |at: [f64; 2]| {
        app.input(json!([{ "move": [5, 5] }, { "move": at }]));
        app.state()["cursor"].clone()
    };
    let on = |label: &str| {
        let ui = app.get("/ui");
        let r = ui.as_array().unwrap().iter().find(|e| e["label"] == label).unwrap_or_else(|| panic!("no {label}"))["rect"].clone();
        let r: [f64; 4] = serde_json::from_value(r).unwrap();
        over([(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0])
    };
    for (label, cursor) in [
        ("Export", "PointingHand"), ("Grid", "PointingHand"), ("Grid lines x", "ResizeHorizontal"), ("Shoot on 2s", "PointingHand"), ("Aspect ratio", "PointingHand"),
        ("Collapse Shot", "PointingHand"), ("Viewer panel", "Grab"), ("Hide Test clip 1", "PointingHand"), ("Layer Test clip 1", "Grab"), ("Timeline zoom", "ResizeHorizontal"),
        ("Onion opacity", "ResizeHorizontal"), ("Frame rate", "ResizeHorizontal"), ("Resize Timeline", "ResizeVertical"), ("Redo", "NotAllowed"),
    ] {
        assert_eq!(on(label), cursor, "{label}");
    }
    let clip = app.clips();
    assert_eq!([clip(2.5, 0), clip(0.05, 0), clip(7.5, 0)].map(over), ["Grab", "ResizeHorizontal", "PointingHand"]);
    let ui = app.get("/ui");
    let y = |label: &str| ui.as_array().unwrap().iter().find(|e| e["label"] == label).unwrap()["rect"][1].as_f64().unwrap() + 9.0;
    assert_eq!(over([208.0 + 90.0, y("Frames")]), "Grab");
    assert_eq!(over([208.0 + 8.5 * 60.0, y("Frames")]), "PointingHand", "the live slot");
    assert_eq!(over([208.0 + 90.0, y("Scrubber")]), "PointingHand");

    // In the viewer, by what is there.
    let at = app.canvas();
    let layer = app.state()["project"]["overlays"][0]["id"].clone();
    app.act(json!({ "type": "select", "item": { "overlay": layer } }));
    assert_eq!([at(0.8, 0.5), at(0.0, 0.0)].map(over), ["Move", "ResizeNwSe"]);
    assert_eq!(on("Name"), "Text");
    app.act(json!({ "type": "set_layer", "row": 0, "locked": true }));
    app.act(json!({ "type": "set_layer", "row": 1, "locked": true }));
    assert_eq!([at(0.8, 0.5), clip(2.5, 0)].map(over), ["Default", "PointingHand"]);
    assert_eq!(on("Layer opacity"), "NotAllowed");
    app.input(json!({ "key": "B" }));
    assert_eq!(over(at(0.8, 0.5)), "Crosshair");
    // The ground of a menu is no button.
    app.input(json!([{ "key": "Escape" }, { "click": "Settings" }]));
    assert_eq!(on("Capture sound"), "PointingHand");
}

#[test]
fn the_grid_has_as_many_lines_as_one_likes() {
    let app = App::start();
    let from = tempfile::tempdir().unwrap();
    image::RgbImage::new(1200, 600).save(from.path().join("a.png")).unwrap();
    app.act(json!({ "type": "import_frames", "paths": [from.path()] }));
    app.act(json!({ "type": "goto_frame", "frame": 0 }));
    let at = app.canvas();
    // Light lines on black, counted along a level and an upright cut through the picture.
    let lines = || {
        let shot = app.screenshot();
        let bright = |p: [f64; 2]| shot.get_pixel(p[0].round() as u32, p[1].round() as u32).0[0] > 60;
        let count = |cut: &dyn Fn(f64) -> [f64; 2]| {
            let seen: Vec<bool> = (5..1996).map(|i| bright(cut(i as f64 / 2000.0))).collect();
            seen.windows(2).filter(|w| !w[0] && w[1]).count()
        };
        (count(&|t| at(2.0 * t, 0.03)), count(&|t| at(0.03, t)))
    };
    assert_eq!(lines(), (0, 0));
    assert_eq!(app.act(json!({ "type": "show_grid", "on": true }))["project"]["grid"], json!([2, 2]));
    assert_eq!(lines(), (2, 2));
    app.act(json!({ "type": "set_grid", "lines": [5, 0] }));
    assert_eq!(lines(), (5, 0));
    // Typed in the panel, which also shows the grid if it was off.
    app.act(json!({ "type": "show_grid", "on": false }));
    let state = app.input(json!([{ "click": "Grid lines y" }, { "key": "A", "modifiers": ["command"] }, { "text": "3" }, { "key": "Enter" }]));
    assert_eq!((&state["project"]["grid"], &state["project"]["show_grid"]), (&json!([5, 3]), &json!(true)));
    app.input(json!({ "move": [5, 5] }));
    assert_eq!(lines(), (5, 3));
    let state = app.act(json!({ "type": "set_grid", "lines": [900, 1] }));
    assert_eq!(state["project"]["grid"], json!([50, 1]));
}

#[test]
fn controls_are_large_enough_to_hit() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 8, "overlay_frames": 12, "words": ["one"], "pos": 3 }));
    let layers = app.state()["project"]["overlays"].clone();
    for layer in layers.as_array().unwrap() {
        app.act(json!({ "type": "select", "item": { "overlay": layer["id"] } }));
        let ui = app.get("/ui");
        for e in ui.as_array().unwrap().iter().filter(|e| ["Button", "SpinButton", "ComboBox"].contains(&e["role"].as_str().unwrap())) {
            let r: [f64; 4] = serde_json::from_value(e["rect"].clone()).unwrap();
            // WCAG 2.2, 2.5.8.
            assert!(r[2] - r[0] > 23.5 && r[3] - r[1] > 23.5, "{e}");
        }
    }
}

#[test]
fn layers_are_added_where_the_timeline_is_right_clicked() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 12, "ui": { "timeline_zoom": 40 } }));
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("Pose.png");
    image::RgbImage::new(64, 36).save(&picture).unwrap();
    let starts = |state: &Value| {
        let mut all: Vec<_> = state["project"]["overlays"].as_array().unwrap().iter().map(|o| (o["kind"].as_str().unwrap().to_owned(), o["start"].as_i64().unwrap())).collect();
        all.sort();
        all
    };
    let is = |all: &[(&str, i64)]| all.iter().map(|(kind, at)| ((*kind).to_owned(), *at)).collect::<Vec<_>>();
    let draw = || {
        let at = app.canvas();
        app.input(json!([{ "click": at(0.3, 0.5) }, { "click": at(1.2, 0.5) }, { "key": "Enter" }]))
    };
    let on = |label: &str| {
        let ui = app.get("/ui");
        let r = ui.as_array().unwrap().iter().find(|e| e["label"] == label).unwrap_or_else(|| panic!("no {label}"))["rect"].clone();
        serde_json::from_value::<[f64; 4]>(r).unwrap()
    };

    // Where there are no layers yet. The first one starts there too, not with the film.
    app.input(json!([{ "right_click": app.clips()(4.5, 0) }, { "click": "Video, image or audio…" }, { "drop": [picture] }]));
    let state = app.input(json!({ "click": "Add" }));
    assert_eq!(starts(&state), is(&[("picture", 4)]));
    // Below the layers there are.
    app.input(json!([{ "right_click": app.clips()(7.5, 2) }, { "click": "Motion path" }]));
    assert_eq!(starts(&draw()), is(&[("path", 7), ("picture", 4)]));
    // On a clip and on a frame, among what else can be done with those.
    let row = app.state()["project"]["overlays"].as_array().unwrap().iter().find(|o| o["kind"] == "path").unwrap()["row"].as_u64().unwrap();
    app.input(json!([{ "right_click": app.clips()(9.5, row as usize) }, { "click": "Add layer at frame 10" }, { "click": "Motion path" }]));
    assert_eq!(starts(&draw()), is(&[("path", 7), ("path", 9), ("picture", 4)]));
    let frames = on("Frames")[1] + 30.0;
    app.input(json!([{ "right_click": [208.0 + 2.5 * 40.0, frames] }, { "click": "Add layer at frame 3" }, { "click": "Motion path" }]));
    assert_eq!(starts(&draw()), is(&[("path", 2), ("path", 7), ("path", 9), ("picture", 4)]));
    app.input(json!([{ "right_click": [208.0 + 5.5 * 40.0, on("Scrubber")[1] + 8.0] }, { "click": "Motion path" }]));
    assert_eq!(starts(&draw()).len(), 5);
    assert_eq!(app.state()["playhead"]["pos"], 5);

    // Beside the names of the layers there is no time, so it is the playhead.
    app.act(json!([{ "type": "size_panels", "path": [], "sizes": [300, 480] }, { "type": "ui", "ui": { "timeline_zoom": 40 } }, { "type": "goto", "pos": 1 }]));
    let area = on("Layer clips");
    app.input(json!([{ "right_click": [60.0, area[3] - 10.0] }, { "click": "Motion path" }]));
    assert_eq!(starts(&draw())[0], ("path".to_owned(), 1));
    // And only looking at the menu changes nothing.
    let state = app.input(json!([{ "right_click": app.clips()(8.5, 7) }, { "key": "Escape" }]));
    assert_eq!((state["playhead"]["pos"].as_u64(), starts(&state).len()), (Some(1), 6));
}

#[test]
fn each_format_has_its_own_compression_settings() {
    let app = App::start();
    let dir = tempfile::tempdir().unwrap();
    app.post("/simulate", json!({ "frames": 12, "words": ["one"], "project": { "fps": 12 } }));
    let labels = || app.get("/ui").to_string();
    let has = |label: &str| labels().contains(&format!("\"label\":\"{label}\"")) || labels().contains(&format!("\"label\": \"{label}\""));
    let pick = |menu: &str, option: &str| app.input(json!([{ "click": menu }, { "click": option }]));
    let stream = |file: &Path, entry: &str| ffprobe_of(file, entry);

    app.input(json!([{ "key": "X" }, { "click": "Advanced export settings" }]));
    for (format, wanted, unwanted) in [
        ("MOV (QuickTime)", vec!["Codec", "Audio codec"], vec!["Rate control", "Encoder preset", "Quality"]),
        ("Animated GIF", vec!["Colors", "Dithering", "Playback"], vec!["Codec", "Audio codec"]),
        ("JPEG sequence", vec!["Quality"], vec!["Codec", "Compression"]),
        ("PNG sequence", vec!["Compression"], vec!["Quality"]),
        ("TIFF sequence", vec!["Compression"], vec!["Quality"]),
        ("WebP sequence", vec!["Compression"], vec!["Quality", "Codec"]),
        ("MP4", vec!["Codec", "Rate control", "CRF", "Encoder preset", "Keyframes", "Audio bitrate"], vec!["Bit depth", "Colors"]),
    ] {
        pick("Format", format);
        for label in wanted {
            assert!(has(label), "{format} has no {label}");
        }
        for label in unwanted {
            assert!(!has(label), "{format} has {label}");
        }
    }
    // Chosen in the dialog, kept for the next time and the next start, and used.
    pick("Codec", "H.265 (HEVC), smaller files");
    pick("Bit depth", "10-bit");
    pick("Rate control", "Target bitrate");
    let state = app.input(json!([{ "click": "Bitrate" }, { "key": "A", "modifiers": ["command"] }, { "text": "3" }, { "key": "Enter" }]));
    let mp4 = &state["settings"]["encoding"]["mp4"];
    assert_eq!((&mp4["codec"], &mp4["ten_bit"], &mp4["bitrate"]), (&json!("h265"), &json!(true), &json!(3.0)));
    // One second at 3 Mb/s and 192 kb/s is less than half a megabyte.
    assert!(labels().contains("under 1 MB"));
    app.input(json!({ "key": "Escape" }));
    let app = App::start_in(app.quit());
    assert_eq!(app.state()["settings"]["encoding"]["mp4"]["codec"], "h265");
    app.post("/simulate", json!({ "frames": 12, "words": ["one"], "project": { "fps": 12 } }));
    let film = dir.path().join("a.mp4");
    app.act(json!({ "type": "export", "format": "mp4", "out": film, "sound": true }));
    assert_eq!((stream(&film, "codec_name").as_str(), stream(&film, "profile").as_str()), ("hevc", "Main 10"));
    // One export may have its own, and leaves the others alone.
    let other = dir.path().join("b.mov");
    app.act(json!({ "type": "export", "format": "mov", "out": other, "encoding": { "codec": "prores_lt" } }));
    assert_eq!(stream(&other, "profile"), "LT");
    assert!(app.state()["settings"]["encoding"].get("mov").is_none());
    // And back to how it comes.
    app.input(json!([{ "key": "X" }, { "click": "Advanced export settings" }]));
    let state = app.input(json!({ "click": "Reset encoding" }));
    assert_eq!(state["settings"]["encoding"], json!({}));
}

fn ffprobe_of(file: &Path, entry: &str) -> String {
    let out = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", &format!("stream={entry}"), "-of", "csv=p=0"]).arg(file).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn the_film_can_have_an_aspect_ratio_of_its_own() {
    let app = App::start();
    let dir = tempfile::tempdir().unwrap();
    app.post("/simulate", json!({ "frames": 3 }));
    let shape = |state: &Value| state["project"]["shape"].clone();
    let typed = |field: &str, text: &str| app.input(json!([{ "click": field }, { "key": "A", "modifiers": ["command"] }, { "text": text }, { "key": "Enter" }]));
    let shows = |label: &str| app.get("/ui").to_string().contains(label);
    assert!(!shows("Aspect ratio width"));
    // It begins with the shape of the frames, so nothing is cut off yet.
    let state = app.input(json!([{ "click": "Aspect ratio" }, { "click": "Custom…" }]));
    assert_eq!(shape(&state), json!([16, 9]));
    assert_eq!(shape(&typed("Aspect ratio height", "10")), json!([16, 10]));
    // Large numbers one after the other: the first alone would be no shape for a film.
    assert_eq!(shape(&typed("Aspect ratio width", "1920")), json!([16, 10]));
    assert!(shows("Max 10:1"));
    assert_eq!(shape(&typed("Aspect ratio height", "1080")), json!([1920, 1080]));
    assert!(!shows("Max 10:1"));
    typed("Aspect ratio height", "1");
    assert_eq!(shape(&typed("Aspect ratio width", "2.35")), json!([235, 100]));
    // One of the list takes the fields away.
    let state = app.input(json!([{ "click": "Aspect ratio" }, { "click": "1:1 square" }]));
    assert_eq!(shape(&state), json!([1, 1]));
    assert!(!shows("Aspect ratio width"));

    // For one export only, and in its name.
    app.act(json!({ "type": "set_shape", "shape": null }));
    app.input(json!({ "key": "X" }));
    app.act(json!({ "type": "collapse_section", "section": "shot", "on": true }));
    app.input(json!([{ "click": "Aspect ratio" }, { "click": "Custom…" }]));
    typed("Aspect ratio width", "2");
    typed("Aspect ratio height", "1");
    typed("Aspect ratio width", "2.5");
    assert!(shows("2.5x1.mp4"));
    assert_eq!(shape(&app.state()), Value::Null);
    let film = dir.path().join("a.mp4");
    app.act(json!({ "type": "export", "format": "mp4", "out": film, "shape": [250, 100] }));
    let (w, h) = ffprobe_of(&film, "width,height").split_once(',').map(|(w, h)| (w.parse::<f64>().unwrap(), h.parse::<f64>().unwrap())).unwrap();
    assert!((w / h - 2.5).abs() < 0.02, "{w} {h}");
}

/// The rectangle of what is called this on screen: left, top, right, bottom.
fn rect_of(app: &App, label: &str) -> [f64; 4] {
    let ui = app.get("/ui");
    let found = ui.as_array().unwrap().iter().find(|e| e["label"] == label).unwrap_or_else(|| panic!("no {label}"));
    serde_json::from_value(found["rect"].clone()).unwrap()
}
fn middle(r: [f64; 4]) -> [f64; 2] {
    [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0]
}

#[test]
fn panels_can_be_resized_and_what_is_in_them_follows() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6 }));
    let edge = middle(rect_of(&app, "Resize Layer"));
    let drag = |by: [f64; 2]| {
        let from = middle(rect_of(&app, if by[0] != 0.0 { "Resize Layer" } else { "Resize Timeline" }));
        app.input(json!({ "drag": { "from": from, "to": [from[0] + by[0], from[1] + by[1]] } }));
    };
    let (menu, viewer) = (rect_of(&app, "Aspect ratio"), rect_of(&app, "Viewer"));
    drag([-120.0, 0.0]);
    assert!((middle(rect_of(&app, "Resize Layer"))[0] - (edge[0] - 120.0)).abs() < 3.0);
    let (menu2, viewer2) = (rect_of(&app, "Aspect ratio"), rect_of(&app, "Viewer"));
    assert!((menu2[2] - menu2[0] - (menu[2] - menu[0]) - 120.0).abs() < 4.0, "{menu:?} {menu2:?}");
    assert!((viewer[2] - viewer2[2] - 120.0).abs() < 4.0);
    // Never so far that the picture or the panel is of no use, and back as soon as the pointer is.
    drag([-3000.0, 0.0]);
    let viewer = rect_of(&app, "Viewer");
    assert!(viewer[2] - viewer[0] >= 249.0, "{viewer:?}");
    drag([3000.0, 0.0]);
    let panel = rect_of(&app, "Resize Layer");
    assert!(1440.0 - middle(panel)[0] >= 179.0 && rect_of(&app, "Apply exposure to all frames")[2] <= 1440.0, "{panel:?}");
    drag([0.0, -100.0]);
    // It is still so after a restart.
    let before = [rect_of(&app, "Resize Layer"), rect_of(&app, "Resize Timeline")];
    let app = App::start_in(app.quit());
    assert_eq!([rect_of(&app, "Resize Layer"), rect_of(&app, "Resize Timeline")], before);
}

#[test]
fn panels_are_dragged_to_where_they_are_wanted() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6 }));
    let drag = |from: [f64; 2], to: [f64; 2]| app.input(json!({ "drag": { "from": from, "to": to } }))["settings"]["panels"].clone();
    let title = |name: &str| middle(rect_of(&app, name));
    let group = |panels: &Value, with: &str| -> Vec<String> {
        fn find(node: &Value, with: &str) -> Option<Vec<String>> {
            if let Some(g) = node.get("group") {
                let all: Vec<String> = serde_json::from_value(g["panels"].clone()).unwrap();
                return all.iter().any(|p| p == with).then_some(all);
            }
            node.get("row").or(node.get("column"))?.as_array()?.iter().find_map(|p| find(&p["node"], with))
        }
        find(panels, with).unwrap()
    };
    // To another place in the stack.
    let onion = title("Collapse Onion skinning");
    let p = drag(title("Collapse Shot"), [onion[0], onion[1] - 8.0]);
    assert_eq!(group(&p["main"], "shot"), ["layer", "shot", "onion", "markers"]);
    // To the left of the viewer, then as a tab with that one, and in front of it.
    let viewer = rect_of(&app, "Viewer");
    drag(title("Collapse Shot"), [viewer[0] + 30.0, 300.0]);
    let shot = rect_of(&app, "Shot panel");
    assert!(shot[0] < 5.0 && rect_of(&app, "Viewer")[0] > 250.0, "{shot:?}");
    let p = drag(title("Collapse Onion skinning"), [130.0, 300.0]);
    assert_eq!(group(&p["main"], "onion"), ["shot", "onion"]);
    let shows = |label: &str| app.get("/ui").to_string().contains(&format!("\"{label}\""));
    assert!(shows("Onion opacity") && !shows("Shoot on 2s"));
    app.input(json!({ "click": "Shot panel" }));
    assert!(!shows("Onion opacity") && shows("Shoot on 2s"));
    // One below the other, by the menu.
    app.input(json!([{ "click": "Shot panel menu" }, { "click": "Stack" }]));
    assert!(shows("Onion opacity") && shows("Shoot on 2s"));
    // The timeline cannot be in a stack, and nothing happens. The viewer cannot be closed.
    let before = app.state()["settings"]["panels"].clone();
    assert_eq!(drag(title("Timeline panel"), [130.0, 300.0]), before);
    assert!(app.fail(json!({ "type": "show_panel", "panel": "viewer", "on": false })).contains("cannot be closed"));
    // The project is not touched by any of this.
    assert_eq!(app.state()["can_undo"], false);
    app.input(json!([{ "click": "Layout" }, { "click": "Default" }]));
    assert!(!shows("Shot panel") && shows("Collapse Shot"));
}

#[test]
fn panels_can_have_a_window_and_layouts_are_kept_by_name() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6 }));
    let shows = |label: &str| app.get("/ui").to_string().contains(&format!("\"{label}\""));
    // Dropped with ⌘ held down, a panel gets a window. (Without a screen, that is drawn inside the main one.)
    let viewer = middle(rect_of(&app, "Viewer"));
    let state = app.input(json!({ "drag": { "from": middle(rect_of(&app, "Collapse Onion skinning")), "to": viewer, "modifiers": ["command"] } }));
    assert_eq!(state["settings"]["panels"]["windows"][0]["node"]["group"]["panels"], json!(["onion"]));
    assert!(shows("Onion skinning panel") && shows("Onion opacity") && !shows("Collapse Onion skinning"));
    app.input(json!([{ "click": "Layout" }, { "click": "Save layout as…" }, { "text": "Animating" }, { "key": "Enter" }]));

    // From its window it can be dragged to any place in the main one, and out again.
    let viewer = rect_of(&app, "Viewer");
    let state = app.input(json!({ "drag": { "from": middle(rect_of(&app, "Onion skinning panel")), "to": [viewer[2] - 30.0, middle(viewer)[1]] } }));
    assert_eq!(state["settings"]["panels"]["windows"], json!([]));
    assert!(rect_of(&app, "Onion skinning panel")[0] > viewer[2] - 310.0);
    app.act(json!({ "type": "use_layout", "name": "Animating" }));

    app.input(json!([{ "click": "Onion skinning panel menu" }, { "click": "Return to main window" }]));
    assert!(shows("Collapse Onion skinning") && !shows("Onion skinning panel"));
    app.input(json!([{ "click": "Layout" }, { "click": "Show Markers" }, { "key": "Escape" }]));
    assert!(!shows("Collapse Markers"));
    app.act(json!({ "type": "save_layout", "name": "Editing" }));

    // Both are there after a restart, with the one that was used last.
    let app = App::start_in(app.quit());
    let shows = |label: &str| app.get("/ui").to_string().contains(&format!("\"{label}\""));
    assert_eq!(app.state()["settings"]["layout"], "Editing");
    assert!(!shows("Collapse Markers"));
    app.input(json!([{ "click": "Layout" }, { "click": "Animating" }]));
    assert!(shows("Onion skinning panel") && shows("Collapse Markers"));
    // A change is not saved by itself.
    app.act(json!({ "type": "show_panel", "panel": "shot", "on": false }));
    app.act(json!({ "type": "use_layout", "name": "Animating" }));
    assert!(shows("Collapse Shot"));
    let state = app.act(json!([{ "type": "delete_layout", "name": "Animating" }, { "type": "use_layout", "name": null }]));
    assert_eq!((state["settings"]["layouts"].as_array().unwrap().len(), &state["settings"]["layout"]), (1, &Value::Null));
    assert!(app.fail(json!({ "type": "use_layout", "name": "Animating" })).contains("no layout"));
    assert!(app.fail(json!({ "type": "save_layout", "name": "Default" })).contains("another name"));
}

#[test]
fn a_group_is_dragged_by_its_bar() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6 }));
    let bar = rect_of(&app, "Layer group");
    let viewer = rect_of(&app, "Viewer");
    // In steps, as a hand does it: nothing moves before it is let go of, and Esc leaves all as it was.
    let to = [viewer[0] + 40.0, middle(viewer)[1]];
    let before = app.state()["settings"]["panels"].clone();
    app.input(json!([{ "press": middle(bar) }, { "move": to }]));
    assert_eq!(app.state()["settings"]["panels"], before);
    app.input(json!([{ "key": "Escape" }, { "release": to }]));
    assert_eq!(app.state()["settings"]["panels"], before);
    app.input(json!({ "drag": { "from": middle(bar), "to": to } }));
    // All of it is at the left now, as the stack it was, and as wide.
    let moved = rect_of(&app, "Layer group");
    assert!(moved[0] < 2.0 && (moved[2] - moved[0] - (bar[2] - bar[0])).abs() < 2.0, "{moved:?}");
    for title in ["Collapse Layer", "Collapse Onion skinning", "Collapse Shot", "Collapse Markers"] {
        assert!(rect_of(&app, title)[2] < 300.0);
    }
    // Along the bottom its sections are beside each other.
    app.input(json!({ "drag": { "from": middle(moved), "to": [700.0, 896.0] } }));
    let tops: Vec<f64> = ["Collapse Layer", "Collapse Shot", "Collapse Markers"].map(|t| rect_of(&app, t)[1]).to_vec();
    assert!(tops.iter().all(|top| (top - tops[0]).abs() < 1.0 && *top > 650.0), "{tops:?}");
    assert_eq!(app.state()["can_undo"], false);
}

#[test]
fn wherever_panels_are_dropped_all_of_them_stay_usable() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6, "overlay_frames": 6 }));
    app.act(json!([{ "type": "add_angle", "camera": null, "name": "Above" }, { "type": "goto_frame", "frame": 2 }]));
    let mut seed = 7u64;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % below
    };
    let mut layouts = std::collections::BTreeSet::new();
    for step in 0..60 {
        let ui = app.get("/ui");
        let handles: Vec<[f64; 4]> = ui.as_array().unwrap().iter()
            .filter(|e| e["label"].as_str().is_some_and(|l| l.ends_with(" panel") || l.ends_with(" group") || l.starts_with("Collapse ")))
            .map(|e| serde_json::from_value(e["rect"].clone()).unwrap())
            .filter(|r: &[f64; 4]| r[1] >= 42.0 && r[3] <= 900.0)
            .collect();
        let from = handles[random(handles.len())];
        let to = [random(1440) as f64, 44.0 + random(855) as f64];
        // At the left of a title, where no button is.
        app.input(json!({ "drag": { "from": [from[0] + 6.0, middle(from)[1]], "to": to } }));
        let state = app.state();
        assert_eq!(state["notices"], json!([]), "step {step}");
        layouts.insert(state["settings"]["panels"]["main"].to_string());
        assert_eq!(state["settings"]["panels"]["windows"], json!([]), "step {step}: only outside of the window, or with a key");
        for (label, width, height) in [("Viewer", 240.0, 90.0), ("Frames", 200.0, 50.0)] {
            // In a group of tabs another one may be in front.
            let ui = app.get("/ui");
            let Some(found) = ui.as_array().unwrap().iter().find(|e| e["label"] == label && e["role"] != "Button") else { continue };
            let r: [f64; 4] = serde_json::from_value(found["rect"].clone()).unwrap();
            assert!(r[0] >= -1.0 && r[1] >= 40.0 && r[2].min(1440.0) - r[0].max(0.0) >= width && r[3].min(900.0) - r[1] >= height, "step {step}: {label} {r:?}");
        }
    }
    assert!(layouts.len() > 40, "{}", layouts.len());
}

#[test]
fn panels_collapse_to_their_titles_and_others_take_the_room() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6 }));
    let shows = |app: &App, label: &str| app.get("/ui").to_string().contains(&format!("\"{label}\""));
    let near = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.5);
    let viewer = rect_of(&app, "Viewer");
    // The side panels become a strip, and the viewer goes up to it.
    app.input(json!({ "click": "Layer group: collapse" }));
    let wide = rect_of(&app, "Viewer");
    assert!((wide[2] - 1414.0).abs() < 2.0 && !shows(&app, "Onion opacity") && shows(&app, "Shot panel"), "{wide:?}");
    // The timeline becomes a bar, with a double click.
    // Or with the click before it, it is a triple one.
    std::thread::sleep(Duration::from_millis(900));
    app.input(json!({ "double_click": "Timeline panel" }));
    let large = rect_of(&app, "Viewer");
    assert!(large[3] > viewer[3] + 200.0 && !shows(&app, "Scrubber"), "{large:?}");
    // Capturing goes on as before, and so it is after a restart.
    assert_eq!(frames(&app.input(json!({ "key": "Space" }))), 7);
    let app = App::start_in(app.quit());
    assert!(near(rect_of(&app, "Viewer"), large));
    // A title opens the group, and that section of it too.
    app.act(json!({ "type": "collapse_section", "section": "shot", "on": true }));
    app.input(json!({ "click": "Shot panel" }));
    assert!(shows(&app, "Shoot on 2s") && shows(&app, "Onion opacity"));
    // A double click there opens it as well, and does not close it again.
    // Or with the click before it, it is a triple one.
    std::thread::sleep(Duration::from_millis(900));
    app.input(json!({ "double_click": "Timeline panel" }));
    assert!(shows(&app, "Scrubber"));
    assert!(near(rect_of(&app, "Viewer"), viewer), "as large as before");

    // Something can be dropped on a collapsed one, which opens it.
    app.act(json!([{ "type": "move_panel", "panel": "shot", "to": { "edge": { "side": "left" } } }, { "type": "collapse_panels", "panel": "layer", "on": true }]));
    let at = middle(rect_of(&app, "Markers panel"));
    let state = app.input(json!({ "drag": { "from": middle(rect_of(&app, "Shot panel")), "to": [at[0] - 5.0, at[1] - 10.0] } }));
    assert!(state["settings"]["panels"]["main"].to_string().contains(r#"["layer","onion","shot","markers"]"#));
    assert!(shows(&app, "Collapse Shot"));
    // With the viewer collapsed, what the app has to say is still seen.
    app.act(json!({ "type": "collapse_panels", "panel": "viewer", "on": true }));
    assert!(!shows(&app, "Frame number") && !shows(&app, "Viewer"));
    app.fail(json!({ "type": "goto_frame", "frame": 99 }));
    assert!(shows(&app, "Dismiss"));
    for panel in ["timeline", "layer"] {
        app.act(json!({ "type": "collapse_panels", "panel": panel, "on": true }));
    }
    app.input(json!({ "click": "Viewer panel" }));
    assert!(shows(&app, "Viewer"));
}

#[test]
fn a_group_is_a_stack_or_tabs_and_collapses_from_either() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6 }));
    let shows = |label: &str| app.get("/ui").to_string().contains(&format!("\"{label}\""));
    let group = || app.state()["settings"]["panels"]["main"]["column"][0]["node"]["row"][2]["node"]["group"].clone();
    // To tabs, from the menu of the group, and with the one in front from whose title it was chosen.
    app.input(json!([{ "right_click": "Collapse Shot" }, { "click": "Tabs" }]));
    assert_eq!((&group()["stacked"], &group()["front"]), (&json!(false), &json!("shot")));
    assert!(shows("Shoot on 2s") && !shows("Onion opacity"));
    // Collapsed and back it is still tabs.
    app.input(json!([{ "click": "Shot panel menu" }, { "click": "Collapse group" }]));
    assert!(!shows("Shoot on 2s") && shows("Onion skinning panel"));
    app.input(json!({ "click": "Layer group: expand" }));
    assert!(shows("Shoot on 2s") && group()["stacked"] == false);
    // From collapsed straight to a stack. What was in front is open there.
    app.act(json!([{ "type": "collapse_section", "section": "shot", "on": true }, { "type": "collapse_panels", "panel": "shot", "on": true }]));
    app.input(json!([{ "click": "Shot panel menu" }, { "click": "Stack" }]));
    assert!(shows("Shoot on 2s") && shows("Onion opacity") && shows("Collapse Markers"));
    // With the timeline among them it can only be tabs.
    app.act(json!({ "type": "move_panel", "panel": "markers", "to": { "with": { "panel": "timeline", "before": null } } }));
    app.input(json!({ "click": "Markers panel menu" }));
    let ui = app.get("/ui");
    let stack = ui.as_array().unwrap().iter().find(|e| e["label"] == "Stack").unwrap();
    assert_eq!(stack["disabled"], true);
}

#[test]
fn a_right_click_anywhere_in_a_panel_has_its_options() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6, "overlay_frames": 6 }));
    let shows = |label: &str| app.get("/ui").to_string().contains(&format!("\"{label}\""));
    // In the picture, on a control, on a label and on empty ground of the stack.
    app.input(json!({ "right_click": middle(rect_of(&app, "Viewer")) }));
    assert!(shows("Collapse panel") && !shows("Stack"));
    app.input(json!({ "key": "Escape" }));
    assert!(!shows("Collapse panel"));
    for place in ["Shoot on 2s", "Onion opacity"] {
        app.input(json!({ "right_click": place }));
        assert!(shows("Collapse group") && shows("Tabs"), "{place}");
        app.input(json!({ "key": "Escape" }));
    }
    let bottom = rect_of(&app, "Resize Timeline")[1];
    app.input(json!([{ "right_click": [1300.0, bottom - 15.0] }, { "click": "Tabs" }]));
    assert!(shows("Layer panel") && shows("Shot panel"));
    // It is about the panel that was clicked.
    app.input(json!([{ "click": "Shot panel" }, { "right_click": "Aspect ratio" }, { "click": "Close panel" }]));
    assert_eq!(app.state()["settings"]["panels"]["hidden"], json!(["graph", "shot"]));
    // Where the timeline has a menu of its own, they are in that. Beside it they are as elsewhere.
    for place in ["Scrubber", "Frames", "Layer clips", "Layer Test clip"] {
        let at = middle(rect_of(&app, place));
        app.input(json!({ "right_click": [at[0].min(260.0), at[1]] }));
        assert!(shows("Timeline panel ⏵") || app.get("/ui").to_string().matches("Timeline panel").count() > 1, "{place}");
        assert!(!shows("Collapse panel"), "{place}: only one menu");
        app.input(json!({ "key": "Escape" }));
    }
    app.input(json!([{ "right_click": "Frame rate" }, { "click": "Collapse panel" }]));
    assert!(!shows("Scrubber"));
}

/// A layer, scaled down, with a keyframe for its rotation on frames 2 and 10.
fn animated(app: &App) -> u64 {
    let state = app.post("/simulate", json!({ "frames": 16, "pos": 2, "overlay_frames": 48, "project": { "fps": 12 }, "ui": { "timeline_zoom": 40.0 } }));
    let id = state["project"]["overlays"][0]["id"].as_u64().unwrap();
    app.act(json!([{ "type": "put_overlay", "overlay": { "id": id, "scale": [0.4, 0.4] } }, { "type": "select", "item": { "overlay": id } }]));
    app.input(json!({ "click": "Animate rotation" }));
    app.act(json!({ "type": "goto_frame", "frame": 10 }));
    app.act(json!({ "type": "set_keyframe", "id": id, "property": "rotation", "value": 80 }));
    app.act(json!({ "type": "select", "item": { "overlay": id } }));
    id
}

fn keyframes(state: &Value, property: &str) -> Vec<(i64, f64)> {
    let keys = state["project"]["overlays"][0]["keyframes"][property].as_array().cloned().unwrap_or_default();
    let number = |v: &Value| (v.as_f64().or(v[0].as_f64()).unwrap() * 100.0).round() / 100.0;
    keys.iter().map(|k| (k["at"].as_i64().unwrap(), number(&k["value"]))).collect()
}

#[test]
fn a_change_to_what_moves_is_a_keyframe() {
    let app = App::start();
    let id = animated(&app);
    let ui = || app.get("/ui").to_string();
    assert_eq!(keyframes(&app.state(), "rotation"), [(2, 0.0), (10, 80.0)]);
    // On the way it is between them, in the panel too, and still has a keyframe only where one was made.
    app.act(json!({ "type": "goto_frame", "frame": 6 }));
    assert!(ui().contains("40.0°") && ui().contains("Add rotation keyframe"));
    // What does not move is changed for good.
    let grab = app.canvas()(0.889, 0.5);
    let state = app.input(json!({ "drag": [grab, [grab[0] + 60.0, grab[1]]] }));
    assert!(keyframes(&state, "position").is_empty() && state["project"]["overlays"][0]["center"][0].as_f64().unwrap() > 0.95);
    // One in between changes nothing, until it is given a value.
    let state = app.input(json!({ "click": "Add rotation keyframe" }));
    assert_eq!(keyframes(&state, "rotation"), [(2, 0.0), (6, 40.0), (10, 80.0)]);
    let state = app.input(json!({ "click": "Remove rotation keyframe" }));
    assert_eq!(keyframes(&state, "rotation"), [(2, 0.0), (10, 80.0)]);
    // A key animates where it is, and moving it elsewhere makes the next one. Undo takes back the whole drag.
    let state = app.input(json!({ "click": "Animate position" }));
    assert_eq!(keyframes(&state, "position").len(), 1);
    app.act(json!({ "type": "goto_frame", "frame": 12 }));
    let at = [grab[0] + 60.0, grab[1]];
    let state = app.input(json!({ "drag": [at, [at[0] - 100.0, at[1] + 40.0]] }));
    assert_eq!(keyframes(&state, "position").iter().map(|k| k.0).collect::<Vec<_>>(), [6, 12]);
    let state = app.input(json!({ "key": "Z", "modifiers": ["command"] }));
    assert_eq!(keyframes(&state, "position").len(), 1);
    // By number for what moves is refused with the right way.
    assert!(app.fail(json!({ "type": "put_overlay", "overlay": { "id": id, "rotation": 5 } })).contains("set_keyframe"));
    // It stays as it is without them.
    app.act(json!({ "type": "goto_frame", "frame": 6 }));
    let state = app.act(json!({ "type": "clear_keyframes", "id": id }));
    let layer = &state["project"]["overlays"][0];
    assert!(layer.get("keyframes").is_none() && (layer["rotation"].as_f64().unwrap() - 40.0).abs() < 0.01);
}

#[test]
fn keyframes_are_moved_and_shaped_in_the_timeline_and_the_panel() {
    let app = App::start();
    let id = animated(&app);
    let shows = |label: &str| app.get("/ui").to_string().contains(&format!("\"{label}\""));
    // The layer has opened, with a line for the property.
    let name = rect_of(&app, "Rotation keyframes of Test clip");
    let y = (name[1] + name[3]) / 2.0;
    // They are where their frame begins.
    let x = |frame: i64| app.clips()(frame as f64, 0)[0];
    let clip = middle(rect_of(&app, "Layer Test clip"))[1];
    assert!(y > clip + 15.0);
    // Selected, it is in the panel, and Delete is about it.
    let state = app.input(json!({ "click": [x(10), y] }));
    assert_eq!(state["selected_keyframes"], json!([{ "layer": id, "property": "rotation", "frame": 10 }]));
    assert!(shows("Rotation keyframe") && shows("Delete keyframe"));
    // Grabbed a little beside its middle, it stays until it is nearer to another frame.
    let cell = x(1) - x(0);
    for by in [-6.0, 6.0] {
        let from = x(10) + by;
        let moves = [from + 12.0, from + cell * 0.4, from - cell * 0.4, from].map(|x| json!({ "move": [x, y] }));
        let state = app.input(std::iter::once(json!({ "press": [from, y] })).chain(moves).chain([json!({ "release": [from, y] })]).collect());
        assert_eq!(keyframes(&state, "rotation"), [(2, 0.0), (10, 80.0)]);
    }
    // Dragged past nothing and onto another frame.
    let state = app.input(json!({ "drag": [[x(10), y], [x(13), y]] }));
    assert_eq!((keyframes(&state, "rotation"), &state["selected_keyframes"][0]["frame"]), (vec![(2, 0.0), (13, 80.0)], &json!(13)));
    // Around both, and both at once.
    let state = app.input(json!({ "drag": [[x(0), y + 9.0], [x(15), y - 9.0]] }));
    assert_eq!(state["selected_keyframes"].as_array().unwrap().len(), 2);
    app.input(json!({ "key": "F9" }));
    let state = app.input(json!({ "drag": [[x(2), y], [x(4), y]] }));
    assert_eq!(keyframes(&state, "rotation"), [(4, 0.0), (15, 80.0)]);
    let easing = &state["project"]["overlays"][0]["keyframes"]["rotation"][0]["easing"]["custom"];
    let near = |v: &Value, to: f64| (v.as_f64().unwrap() - to).abs() < 0.01;
    assert!(near(&easing[1], 0.0) && near(&easing[3], 1.0), "{easing}");
    // One of them out with Shift. Then the panel is about the other.
    app.input(json!([{ "click": [x(4), y], "modifiers": ["shift"] }]));
    assert_eq!(app.state()["selected_keyframes"][0]["frame"], 15);
    app.input(json!([{ "click": "Linear" }]));
    // A menu there, and Delete. With one left it stands still.
    app.input(json!([{ "right_click": [x(15), y] }, { "click": "Delete keyframe" }]));
    assert_eq!(keyframes(&app.state(), "rotation"), [(4, 0.0)]);
    let state = app.input(json!([{ "click": [x(4), y] }, { "key": "Delete" }]));
    assert!(state["project"]["overlays"][0].get("keyframes").is_none());
    assert!(!shows("Rotation keyframes of Test clip"));
}

#[test]
fn a_closed_layer_shows_a_summary_of_its_keyframes() {
    let app = App::start();
    let id = animated(&app);
    app.act(json!([{ "type": "set_keyframe", "id": id, "property": "scale", "frame": 10, "value": 0.5 }, { "type": "select", "item": { "overlay": id } }]));
    app.input(json!({ "click": "Hide keyframes of Test clip" }));
    let bottom = rect_of(&app, "Layer Test clip")[3] - 8.0;
    // Both that are on that frame, and the clip beside them can still be moved.
    let at = [app.clips()(10.0, 0)[0], bottom];
    let state = app.input(json!({ "click": at }));
    assert_eq!(state["selected_keyframes"].as_array().unwrap().len(), 2);
    let from = app.clips()(4.0, 0);
    let state = app.input(json!({ "drag": [from, [from[0] + 120.0, from[1]]] }));
    // Its keyframes go along.
    assert_eq!((&state["project"]["overlays"][0]["start"], keyframes(&state, "rotation")), (&json!(3), vec![(2, 0.0), (10, 80.0)]));
    // From one to the next: they are on frames 5 and 13 now.
    app.act(json!({ "type": "goto_frame", "frame": 0 }));
    app.input(json!({ "click": "Layer Test clip" }));
    let mut seen = Vec::new();
    for key in ["ArrowRight", "ArrowRight", "ArrowLeft"] {
        seen.push(app.input(json!({ "key": key, "modifiers": ["alt"] }))["playhead"]["pos"].clone());
    }
    assert_eq!(seen, [5, 13, 5]);
}

#[test]
fn the_graph_changes_values_and_curves() {
    let app = App::start();
    let id = animated(&app);
    let state = app.input(json!({ "key": "G" }));
    assert_eq!(state["settings"]["panels"]["hidden"], json!([]));
    let last = middle(rect_of(&app, "Rotation keyframe at frame 11"));
    let first = middle(rect_of(&app, "Rotation keyframe at frame 3"));
    // Up by a quarter of the way between the two, with Shift not in time.
    let up = (first[1] - last[1]) / 4.0;
    let state = app.input(json!({ "drag": { "from": first, "to": [first[0] + 9.0, first[1] - up], "modifiers": ["shift"] } }));
    let keys = keyframes(&state, "rotation");
    assert!(keys[0].0 == 2 && (keys[0].1 - 20.0).abs() < 1.5 && keys[1] == (10, 80.0), "{keys:?}");
    // The handle of the selected one. It may go beyond.
    let handle = middle(rect_of(&app, "Handle out of frame 3"));
    let state = app.input(json!({ "drag": [handle, [handle[0] + 10.0, handle[1] + 90.0]] }));
    let curve = &state["project"]["overlays"][0]["keyframes"]["rotation"][0]["easing"]["custom"];
    assert!(curve[0].as_f64().unwrap() > 0.35 && curve[1].as_f64().unwrap() < 0.0, "{curve}");
    // A double-click on the curve adds one that fits. In the middle of the ruler one can scrub.
    let last = middle(rect_of(&app, "Rotation keyframe at frame 11"));
    let state = app.input(json!({ "click": [last[0], last[1] + 60.0] }));
    // Or the next two are taken for more of the same.
    std::thread::sleep(std::time::Duration::from_millis(900));
    assert_eq!(state["selected_keyframes"], json!([]));
    app.act(json!({ "type": "interpolate_keyframes", "keys": [{ "layer": id, "property": "rotation", "frame": 2 }], "how": "linear" }));
    let (a, b) = (middle(rect_of(&app, "Rotation keyframe at frame 3")), middle(rect_of(&app, "Rotation keyframe at frame 11")));
    let state = app.input(json!({ "double_click": [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0] }));
    assert_eq!(keyframes(&state, "rotation").len(), 3);
    assert_eq!(state["selected_keyframes"][0]["frame"], 6);
    // Another one of its properties, and the key closes it.
    app.act(json!([{ "type": "set_keyframe", "id": id, "property": "scale", "frame": 1, "value": [0.4, 0.4] }, { "type": "set_keyframe", "id": id, "property": "scale", "frame": 9, "value": [0.4, 0.8] }]));
    app.input(json!({ "click": "Graph of scale" }));
    rect_of(&app, "Scale keyframe y at frame 10");
    assert_eq!(app.input(json!({ "key": "G" }))["settings"]["panels"]["hidden"], json!(["graph"]));
}

#[test]
fn a_child_follows_its_parent() {
    let app = App::start();
    let state = app.post("/simulate", json!({ "frames": 12, "pos": 0, "overlay_frames": 48, "overlay_clips": 2, "project": { "fps": 12 } }));
    let id = |i: usize| state["project"]["overlays"][i]["id"].as_u64().unwrap();
    let (parent, child) = (id(0), id(1));
    app.act(json!([
        { "type": "put_overlay", "overlay": { "id": parent, "scale": [0.5, 0.5], "center": [0.5, 0.3] } },
        { "type": "put_overlay", "overlay": { "id": child, "scale": [0.2, 0.2], "center": [1.2, 0.7] } },
        { "type": "select", "item": { "overlay": child } }
    ]));
    app.input(json!([{ "click": "Parent" }, { "click": "Test clip 1" }]));
    let layer = |i: usize| app.state()["project"]["overlays"][i].clone();
    assert_eq!(layer(1)["parent"], parent);
    // Relative to a parent at half its size.
    assert!((layer(1)["scale"][0].as_f64().unwrap() - 0.4).abs() < 1e-3);
    // The parent moves by 0.4 and the child with it: it is found where it went, and dragged as far as the pointer goes.
    app.act(json!([{ "type": "put_overlay", "overlay": { "id": parent, "center": [0.9, 0.3] } }, { "type": "select", "item": "none" }]));
    let at = app.canvas()(1.6, 0.7);
    assert_eq!(app.input(json!({ "click": at }))["selected"], json!({ "overlay": child }));
    let old = layer(1)["center"][1].as_f64().unwrap();
    let to = app.canvas()(1.6, 0.6);
    app.input(json!({ "drag": [at, to] }));
    assert!((layer(1)["center"][1].as_f64().unwrap() - (old - 0.2)).abs() < 0.01, "{} {old}", layer(1)["center"]);
    // No circles, and it says why.
    assert!(app.fail(json!({ "type": "set_parent", "id": parent, "parent": child })).contains("already follows"));
    assert!(app.fail(json!({ "type": "put_overlay", "overlay": { "id": child, "parent": null } })).contains("set_parent"));
    // Without its parent it stays where it is, also after a restart.
    app.act(json!({ "type": "delete_overlay", "id": parent }));
    let free = layer(0);
    assert!(free.get("parent").is_none() && (free["center"][0].as_f64().unwrap() - 1.6).abs() < 0.01 && (free["scale"][0].as_f64().unwrap() - 0.2).abs() < 1e-3, "{free}");
    let state = app.input(json!({ "key": "Z", "modifiers": ["command"] }));
    assert_eq!(state["project"]["overlays"][1]["parent"], parent);
}

#[test]
fn the_way_of_a_layer_is_shaped_in_the_viewer() {
    let app = App::start();
    let id = animated(&app);
    app.act(json!([
        { "type": "clear_keyframes", "id": id }, { "type": "goto_frame", "frame": 5 },
        { "type": "set_keyframe", "id": id, "property": "position", "frame": 0, "value": [0.3, 0.8] },
        { "type": "set_keyframe", "id": id, "property": "position", "frame": 10, "value": [1.4, 0.8] },
        { "type": "select", "item": { "overlay": id } }
    ]));
    let end = app.canvas()(1.4, 0.8);
    let state = app.input(json!({ "drag": [end, app.canvas()(1.5, 0.5)] }));
    assert_eq!((keyframes(&state, "position"), &state["selected_keyframes"][0]["frame"]), (vec![(0, 0.3), (10, 1.5)], &json!(10)));
    // Alt-click makes a curve of it, as on a motion path.
    let state = app.input(json!({ "click": app.canvas()(1.5, 0.5), "modifiers": ["alt"] }));
    assert!(state["project"]["overlays"][0]["keyframes"]["position"][1]["h_in"].is_array());
    // Something follows a motion path along it.
    let state = app.act(json!({ "type": "put_overlay", "overlay": { "kind": "path", "start": 0, "path": { "anchors": [{ "p": [0.2, 0.2] }, { "p": [1.2, 0.2] }], "ticks": 11 } } }));
    let path = state["selected"]["overlay"].as_u64().unwrap();
    app.act(json!([{ "type": "clear_keyframes", "id": id }, { "type": "goto_frame", "frame": 0 }, { "type": "set_parent", "id": id, "parent": path }, { "type": "goto_frame", "frame": 10 }, { "type": "select", "item": "none" }]));
    // It was at 0.7 or so when it began to follow, and has gone 1 to the right with it.
    let state = app.state();
    let layer = state["project"]["overlays"].as_array().unwrap().iter().find(|o| o["id"] == id).unwrap();
    let x = layer["center"][0].as_f64().unwrap() + 1.0;
    // Turned by 80 degrees, it is higher than wide.
    let inside = app.canvas()((x - 0.15).min(1.75), layer["center"][1].as_f64().unwrap());
    assert_eq!(app.input(json!({ "click": inside }))["selected"], json!({ "overlay": id }), "{layer}");
}

#[test]
fn selected_keyframes_stay_the_ones_that_were_selected() {
    let app = App::start();
    let id = animated(&app);
    let key = |frame: i64| json!([{ "layer": id, "property": "rotation", "frame": frame }]);
    // One dragged onto another replaces it. Undone, the one that was dragged is selected, not the other.
    app.act(json!([{ "type": "select_keyframes", "keys": key(2) }, { "type": "move_keyframes", "by": 8 }]));
    let state = app.input(json!({ "key": "Z", "modifiers": ["command"] }));
    assert_eq!((state["selected_keyframes"].clone(), keyframes(&state, "rotation").len()), (key(2), 2));
    // Each kind of change by itself.
    app.act(json!([{ "type": "move_keyframes", "by": 1 }, { "type": "ease_keyframes", "easing": "cubic_in" }, { "type": "undo" }]));
    assert_eq!(keyframes(&app.state(), "rotation")[0].0, 3);
    // Two of a cut clip, and the speed of the film: the later part begins elsewhere, with its keyframes.
    app.act(json!([{ "type": "cut_overlay", "id": id, "at": 8 }, { "type": "set_fps", "fps": 12 }]));
    let part = app.state()["selected"]["overlay"].as_u64().unwrap();
    app.act(json!({ "type": "select_keyframes", "keys": [{ "layer": part, "property": "rotation", "frame": 10 }] }));
    let state = app.act(json!({ "type": "set_fps", "fps": 24 }));
    let start = state["project"]["overlays"].as_array().unwrap().iter().find(|o| o["id"] == part).unwrap()["start"].as_i64().unwrap();
    assert_eq!((start, &state["selected_keyframes"][0]["frame"]), (16, &json!(18)));
    // What is locked is left alone.
    let state = app.act(json!({ "type": "set_layer", "row": 0, "locked": true }));
    let locked = state["project"]["overlays"].as_array().unwrap().iter().find(|o| o["locked"] == true).unwrap()["id"].clone();
    for change in [json!({ "keyframes": { "scale": [{ "at": 0, "value": 2 }] } }), json!({ "center": [0.1, 0.1] })] {
        let mut overlay = change;
        overlay["id"] = locked.clone();
        assert!(app.fail(json!({ "type": "put_overlay", "overlay": overlay })).contains("locked"));
    }
}

#[test]
fn an_overshooting_opacity_is_only_looked_at() {
    let app = App::start();
    let id = animated(&app);
    app.act(json!([
        { "type": "set_keyframe", "id": id, "property": "opacity", "frame": 0, "value": 0, "easing": { "custom": [0.3, -1.0, 0.3, 2.0] } },
        { "type": "set_keyframe", "id": id, "property": "opacity", "frame": 10, "value": 1 },
        { "type": "select", "item": { "overlay": id } }
    ]));
    for frame in 0..10 {
        app.act(json!({ "type": "goto_frame", "frame": frame }));
    }
    assert_eq!(keyframes(&app.state(), "opacity").len(), 2);
}

#[test]
fn a_keyframe_stops_where_the_pointer_does() {
    let app = App::start();
    animated(&app);
    app.input(json!({ "key": "G" }));
    let (a, b) = (middle(rect_of(&app, "Rotation keyframe at frame 3")), middle(rect_of(&app, "Rotation keyframe at frame 11")));
    // Half of the way back, with some moves and some waiting.
    let half = [(a[0] + b[0]) / 2.0, b[1]];
    app.input(json!([{ "press": b }, { "move": [b[0] - 20.0, b[1]] }, { "move": half }, { "move": half }]));
    std::thread::sleep(std::time::Duration::from_millis(300));
    let state = app.input(json!([{ "move": half }, { "release": half }]));
    assert_eq!(keyframes(&state, "rotation")[1].0, 6);
}

#[test]
fn a_word_takes_a_picture() {
    let app = App::start();
    let say = |text: &str| app.act(json!({ "type": "simulate_speech", "text": text }));
    let shows = |text: &str| app.get("/ui").to_string().contains(text);
    assert!(app.fail(json!({ "type": "simulate_speech", "text": "Capture." })).contains("off"));
    app.input(json!([{ "click": "Voice trigger" }, { "click": "Start voice trigger" }]));
    assert!(shows("Listening…"));
    // One button of two halves. While that is in sight there is no other light for it.
    let (left, right) = (rect_of(&app, "Capture"), rect_of(&app, "Voice trigger"));
    assert_eq!((left[2], left[1], left[3]), (right[0], right[1], right[3]));
    assert!(!shows("Listening. Say “capture” to capture."));
    // By itself, and not in a sentence.
    say("We should capture this one later.");
    assert!(shows("Heard “We should capture this one later.”"));
    assert_eq!(frames(&app.state()), 0);
    say("Capture.");
    app.until("a frame", |s| frames(s) == 1);
    // Said twice in a row it is one.
    say("Capture!");
    std::thread::sleep(std::time::Duration::from_millis(1000));
    assert_eq!(frames(&app.state()), 1);
    // A microphone that listens is seen wherever one is.
    app.input(json!({ "key": "Escape" }));
    app.act(json!({ "type": "collapse_panels", "panel": "timeline", "on": true }));
    assert!(shows("Listening. Say “capture” to capture."));
    app.act(json!([{ "type": "collapse_panels", "panel": "timeline", "on": false }, { "type": "ui", "ui": { "big": true } }]));
    assert!(shows("Listening. Say “capture” to capture."));
    app.act(json!({ "type": "ui", "ui": { "big": false } }));
    // Another word, as it is heard.
    app.input(json!({ "click": "Voice trigger" }));
    say("Cheese.");
    let state = app.input(json!({ "click": "Use this" }));
    assert_eq!(state["voice_trigger"]["word"], "cheese");
    app.input(json!({ "key": "Escape" }));
    say("Capture.");
    say("cheese");
    app.until("a frame", |s| frames(s) == 2);
    // Not while a dialog is open or the film plays.
    std::thread::sleep(std::time::Duration::from_millis(1000));
    app.act(json!({ "type": "ui", "ui": { "dialog": "settings" } }));
    say("Cheese");
    app.act(json!([{ "type": "ui", "ui": { "dialog": null } }, { "type": "play" }]));
    say("Cheese");
    app.act(json!({ "type": "stop" }));
    assert_eq!(frames(&app.state()), 2);
    // Its key turns it off. The word stays, but it never listens by itself after a start.
    let state = app.input(json!({ "key": "H" }));
    assert!(state["voice_trigger"].is_null());
    assert!(app.fail(json!({ "type": "set_voice_trigger", "on": true, "word": " ?! " })).contains("word"));
    let app = App::start_in(app.quit());
    let state = app.state();
    assert_eq!((&state["voice_trigger"], &state["settings"]["voice_word"]), (&json!(null), &json!("cheese")));
}

#[test]
fn numbers_of_keyframes_count_when_they_are_typed_out() {
    let app = App::start();
    let id = animated(&app);
    let key = |property: &str, frame: i64| json!({ "layer": id, "property": property, "frame": frame });
    app.act(json!([{ "type": "set_keyframe", "id": id, "property": "rotation", "frame": 0, "value": 5 }, { "type": "select_keyframes", "keys": [key("rotation", 2)] }]));
    // 12 is not first 1, where there is another one. Dragged past others, those stay.
    let field = middle(rect_of(&app, "Keyframe frame"));
    let state = app.input(json!([{ "click": field }, { "key": "A", "modifiers": ["command"] }, { "text": "13" }, { "key": "Enter" }]));
    assert_eq!(keyframes(&state, "rotation"), [(0, 5.0), (10, 80.0), (12, 0.0)]);
    let state = app.input(json!({ "drag": [field, [field[0] - 60.0, field[1]]] }));
    let at = state["selected_keyframes"][0]["frame"].as_i64().unwrap();
    assert!(at < 10 && at > 0 && keyframes(&state, "rotation").len() == 3, "{state}");
    // Several values change by as much, also those that would have been stopped on the way.
    app.act(json!([
        { "type": "set_keyframe", "id": id, "property": "opacity", "frame": 0, "value": 0.5 }, { "type": "set_keyframe", "id": id, "property": "opacity", "frame": 5, "value": 0.3 },
        { "type": "select_keyframes", "keys": [key("opacity", 0), key("opacity", 5)] }
    ]));
    let field = middle(rect_of(&app, "Opacity"));
    std::thread::sleep(std::time::Duration::from_millis(900));
    let state = app.input(json!([{ "click": field }, { "key": "A", "modifiers": ["command"] }, { "text": "55" }, { "key": "Enter" }]));
    assert_eq!(keyframes(&state, "opacity"), [(0, 0.55), (5, 0.35)]);
}

#[test]
fn a_layer_turns_as_far_as_the_knob_goes() {
    let app = App::start();
    let id = animated(&app);
    app.act(json!([{ "type": "clear_keyframes", "id": id }, { "type": "goto_frame", "frame": 2 }, { "type": "set_keyframe", "id": id, "property": "rotation", "value": 0 }]));
    let (at, corner) = (app.canvas()(0.889, 0.5), app.canvas()(0.889, 0.3));
    let r = at[1] - corner[1] + 26.0;
    let on = |degrees: f64| [at[0] + r * degrees.to_radians().sin(), at[1] - r * degrees.to_radians().cos()];
    let mut moves = vec![json!({ "press": on(0.0) })];
    moves.extend((1..=27).map(|i| json!({ "move": on(i as f64 * 10.0) })));
    moves.push(json!({ "release": on(270.0) }));
    let state = app.input(json!(moves));
    assert!((keyframes(&state, "rotation")[0].1 - 270.0).abs() < 2.0, "{:?}", keyframes(&state, "rotation"));
    // All of that was one change.
    let state = app.input(json!({ "key": "Z", "modifiers": ["command"] }));
    assert_eq!(keyframes(&state, "rotation"), [(2, 0.0)]);
}

#[test]
fn delete_and_duplicate_are_about_what_is_selected() {
    let app = App::start();
    let id = animated(&app);
    // A keyframe stays selected while one goes elsewhere, and Delete means it.
    app.act(json!([{ "type": "select_keyframes", "keys": [{ "layer": id, "property": "rotation", "frame": 10 }] }, { "type": "goto_frame", "frame": 5 }]));
    let state = app.input(json!({ "key": "Delete" }));
    assert_eq!((frames(&state), keyframes(&state, "rotation").len()), (16, 1));
    // A click on a frame is about that frame.
    app.act(json!([{ "type": "select_keyframes", "keys": [{ "layer": id, "property": "rotation", "frame": 2 }] }]));
    let strip = rect_of(&app, "Frames");
    let state = app.input(json!([{ "click": [strip[0] + 12.0 + 5.5 * 40.0, (strip[1] + strip[3]) / 2.0] }, { "key": "Delete" }]));
    assert_eq!((frames(&state), keyframes(&state, "rotation").len()), (15, 1));
    // A copy of a layer, with its keyframes.
    app.input(json!({ "click": "Layer Test clip" }));
    let state = app.input(json!({ "key": "D", "modifiers": ["command"] }));
    let layers = state["project"]["overlays"].as_array().unwrap();
    assert_eq!((layers.len(), &layers[1]["name"], &layers[1]["row"], &layers[1]["keyframes"]), (2, &json!("Test clip 2"), &json!(0), &layers[0]["keyframes"]));
    assert_eq!((state["selected"]["overlay"].clone(), frames(&state)), (layers[1]["id"].clone(), 15));
}

#[test]
fn what_is_locked_is_left_out_of_a_selection() {
    let app = App::start();
    let id = animated(&app);
    let state = app.act(json!({ "type": "duplicate_overlay", "id": id }));
    let copy = state["selected"]["overlay"].as_u64().unwrap();
    app.act(json!({ "type": "set_layer", "row": 0, "locked": true }));
    let keys: Vec<Value> = [id, copy].iter().map(|l| json!({ "layer": l, "property": "rotation", "frame": 10 })).collect();
    app.act(json!({ "type": "select_keyframes", "keys": keys }));
    let state = app.input(json!({ "key": "Delete" }));
    let count = |i: usize| state["project"]["overlays"][i]["keyframes"]["rotation"].as_array().unwrap().len();
    assert_eq!((count(0), count(1)), (1, 2));
    assert!(app.fail(json!({ "type": "delete_keyframes" })).contains("locked"));
}

/// The sketches of the only sketch layer: on which frame of the film, and how many strokes.
fn sketches(state: &Value) -> Vec<(i64, usize)> {
    let layers = state["project"]["overlays"].as_array().unwrap();
    let layer = layers.iter().find(|o| o["kind"] == "sketch").expect("a sketch layer");
    let start = layer["start"].as_i64().unwrap();
    layer["sketch"]["sketches"].as_array().unwrap().iter().map(|d| (start + d["at"].as_i64().unwrap(), d["strokes"].as_array().unwrap().len())).collect()
}

/// Draws with the mouse along these places in the picture.
fn by_hand(app: &App, points: &[[f64; 2]]) -> Value {
    let at = app.canvas();
    let at: Vec<_> = points.iter().map(|p| at(p[0], p[1])).collect();
    let moves = at[1..].iter().map(|p| json!({ "move": p }));
    app.input(std::iter::once(json!({ "press": at[0] })).chain(moves).chain([json!({ "release": at[at.len() - 1] })]).collect())
}

#[test]
fn sketches_are_made_frame_by_frame_with_the_brush() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6 }));
    let wave: Vec<[f64; 2]> = (0..40).map(|i| f64::from(i) / 40.0).map(|t| [0.3 + t, 0.5 + 0.1 * (t * 9.0).sin()]).collect();
    // The first stroke makes the layer, where the next frame will be.
    app.input(json!({ "key": "Q" }));
    let state = by_hand(&app, &wave);
    assert_eq!((&state["tool"], sketches(&state)), (&json!("draw"), vec![(6, 1)]));
    let layer = &state["project"]["overlays"][0];
    assert_eq!((&layer["name"], &layer["opacity"], &layer["sketch"]["frames"]), (&json!("Sketch 1"), &json!(1.0), &json!(1)));
    let points = layer["sketch"]["sketches"][0]["strokes"][0]["points"].as_array().unwrap();
    assert!((10..120).contains(&points.len()), "{}", points.len());
    let end = |p: &Value| (p[0].as_f64().unwrap() - 1.275).abs() < 0.005;
    assert!(end(&points[points.len() - 1]), "{points:?}");

    // Another frame gets its own, also one that is not filmed yet. Shapes are made by dragging.
    app.input(json!([{ "key": "ArrowRight" }, { "key": "ArrowRight" }, { "click": "Arrow" }, { "click": "Green" }]));
    by_hand(&app, &[[0.4, 0.4], [0.8, 0.41]]);
    app.input(json!({ "click": "Ellipse" }));
    let state = by_hand(&app, &[[0.4, 0.4], [0.8, 0.6]]);
    assert_eq!(sketches(&state), [(6, 1), (8, 2)]);
    let strokes = &state["project"]["overlays"][0]["sketch"]["sketches"][1]["strokes"];
    assert_eq!((&strokes[0]["arrow"], &strokes[0]["color"], strokes[1]["points"].as_array().unwrap().len()), (&json!(true), &json!([72, 214, 120]), 65));
    assert_eq!(sketches(&app.input(json!({ "click": app.canvas()(1.0, 0.8) }))), [(6, 1), (8, 2)], "a click makes no ellipse");

    // The eraser cuts what it goes over, and a whole drag of it undoes at once.
    app.input(json!({ "key": "J" }));
    let state = by_hand(&app, &[[0.6, 0.3], [0.6, 0.35], [0.6, 0.38], [0.6, 0.42], [0.6, 0.46]]);
    assert_eq!(sketches(&state), [(6, 1), (8, 4)], "the arrow and the ellipse are in two each");
    assert_eq!(sketches(&app.input(json!({ "key": "U" }))), [(6, 1), (8, 2)]);
    assert_eq!(sketches(&app.input(json!({ "key": "U" }))), [(6, 1), (8, 1)], "each stroke by itself");

    // Delete takes the sketch and never the layer, as long as one draws.
    let state = app.input(json!([{ "key": "Delete" }, { "key": "Delete" }]));
    assert_eq!((sketches(&state), frames(&state)), (vec![(6, 1)], 6));
    assert!(state["notices"].to_string().contains("Sketch on frame 9 deleted"), "{}", state["notices"]);
    // With the pencil a click is a dot. Esc puts it away, and the layer stays chosen.
    let state = app.input(json!([{ "key": "Q" }, { "click": app.canvas()(1.0, 0.8) }, { "key": "Escape" }]));
    assert_eq!((sketches(&state), &state["tool"], &state["selected"]), (vec![(6, 1), (8, 1)], &json!("select"), &json!({ "overlay": layer["id"] })));

    // It is there after opening the project again.
    let (saved, dir) = (state["project"]["overlays"].clone(), state["dir"].clone());
    let state = app.act(json!([{ "type": "save_as", "path": app.dir.path().join("kept") }]));
    let _ = (state, dir);
    let state = app.until("it is copied", |s| s["dir"].as_str().unwrap().ends_with("kept") && s["unsaved"] == false);
    let state = app.act(json!([{ "type": "new_project" }, { "type": "open_project", "path": state["dir"] }]));
    assert_eq!(state["project"]["overlays"], saved);
}

#[test]
fn sketches_are_timed_in_the_timeline() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 20, "pos": 0, "ui": { "timeline_zoom": 40 } }));
    let stroke = json!([{ "points": [[0.2, 0.5], [1.0, 0.5]] }]);
    let draw = |frame: i64| json!({ "type": "draw", "frame": frame, "strokes": stroke });
    let state = app.act(json!([draw(2), draw(6), draw(7), { "type": "goto_frame", "frame": 0 }]));
    assert_eq!(sketches(&state), [(2, 1), (6, 1), (7, 1)]);
    // Each is a frame of its own and is held until the next one. The last one is as long as it was made.
    let lasts = |state: &Value| {
        let o = &state["project"]["overlays"][0];
        o["start"].as_i64().unwrap() + o["sketch"]["frames"].as_i64().unwrap()
    };
    assert_eq!(lasts(&state), 8);
    let at = app.clips();
    let state = app.input(json!({ "drag": { "from": at(6.4, 0), "to": at(4.4, 0) } }));
    assert_eq!((sketches(&state), lasts(&state)), (vec![(2, 1), (4, 1), (7, 1)], 8));
    let state = app.input(json!({ "drag": { "from": at(4.4, 0), "to": at(10.4, 0), "modifiers": ["alt"] } }));
    assert_eq!((sketches(&state), lasts(&state)), (vec![(2, 1), (4, 1), (7, 1), (10, 1)], 13), "a copy, as long as the one it is of");
    // A click goes there. Delete then means that sketch, also where it is held, and the button says so.
    let state = app.input(json!({ "click": at(8.4, 0) }));
    assert_eq!(state["playhead"]["pos"], 8);
    assert!(app.get("/ui").to_string().contains("\"Delete sketch\""));
    let state = app.input(json!({ "key": "Delete" }));
    assert_eq!((sketches(&state), frames(&state)), (vec![(2, 1), (4, 1), (10, 1)], 20));
    // Its right edge says for how long it is held, and those after it move along. So do the keys and the field.
    let end = |frame: f64| [at(frame, 0)[0] - 4.0, at(frame, 0)[1]];
    let state = app.input(json!({ "drag": { "from": end(4.0), "to": end(7.0) } }));
    assert_eq!((sketches(&state), lasts(&state)), (vec![(2, 1), (7, 1), (13, 1)], 16));
    let state = app.input(json!([{ "click": at(3.4, 0) }, { "key": "Minus" }, { "key": "Minus" }, { "key": "Minus" }]));
    assert_eq!((sketches(&state), frames(&state), lasts(&state)), (vec![(2, 1), (4, 1), (10, 1)], 20, 13));
    assert!(app.get("/ui").to_string().contains("Hold sketch"));
    let state = app.act(json!({ "type": "hold_sketch", "frame": 11, "frames": 1 }));
    assert_eq!(lasts(&state), 11);
    // With the command key all of them move.
    let state = app.input(json!({ "drag": { "from": at(6.5, 0), "to": at(7.5, 0), "modifiers": ["command"] } }));
    assert_eq!((sketches(&state), lasts(&state)), (vec![(3, 1), (5, 1), (11, 1)], 12));
    // From the menu at a frame.
    app.input(json!({ "right_click": at(8.5, 0) }));
    assert_eq!(sketches(&app.input(json!({ "click": "Blank sketch on frame 9" }))), [(3, 1), (5, 1), (8, 0), (11, 1)]);
    app.input(json!({ "right_click": at(6.5, 0) }));
    assert!(app.get("/ui").to_string().contains("Delete sketch on frame 6"));
    assert_eq!(sketches(&app.input(json!({ "click": "Copy previous sketch to frame 7" }))), [(3, 1), (5, 1), (6, 1), (8, 0), (11, 1)]);
    // All of them on twos, and along them with the keys.
    let state = app.input(json!({ "click": "Expose sketches on 2s" }));
    assert_eq!((sketches(&state), lasts(&state)), (vec![(3, 1), (5, 1), (7, 1), (9, 0), (11, 1)], 13));
    app.act(json!({ "type": "goto_frame", "frame": 5 }));
    let state = app.input(json!([{ "click": "Layer Sketch 1" }, { "key": "ArrowRight", "modifiers": ["alt"] }]));
    assert_eq!(state["playhead"]["pos"], 7);
    // Split, each part has its own.
    let state = app.act(json!({ "type": "cut_overlay", "at": 8 }));
    let parts: Vec<_> = state["project"]["overlays"].as_array().unwrap().iter().map(|o| (o["start"].as_i64().unwrap(), o["sketch"]["sketches"].as_array().unwrap().len())).collect();
    assert_eq!(parts, [(3, 3), (8, 3)]);
}

#[test]
fn what_is_higher_in_the_timeline_covers_what_is_lower() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 4, "pos": 1 }));
    // Three kinds of layers over one place: a picture, a sketch and a motion path.
    let red = app.dir.path().join("red.png");
    image::RgbImage::from_pixel(160, 90, image::Rgb([200, 0, 0])).save(&red).unwrap();
    app.act(json!({ "type": "import_overlay", "source": red, "at": 0 }));
    let state = app.until("it is there", |s| s["jobs"].as_array().unwrap().is_empty() && !s["project"]["overlays"].as_array().unwrap().is_empty());
    let id = state["project"]["overlays"][0]["id"].clone();
    let bar = |color: [u8; 3]| json!([{ "points": [[0.3, 0.5], [1.4, 0.5]], "width": 0.2, "color": color }]);
    let state = app.act(json!([
        { "type": "put_overlay", "overlay": { "id": id, "opacity": 1.0 } },
        { "type": "draw", "frame": 1, "strokes": bar([0, 200, 0]) },
        { "type": "select", "item": "none" },
        { "type": "draw", "frame": 1, "strokes": bar([0, 0, 200]) },
        { "type": "select", "item": "none" },
    ]));
    assert_eq!(layers(&state), ["Sketch 2", "Sketch 1", "red"]);
    let seen = || {
        app.until("it is drawn", |s| s["idle"] == true);
        let [x, y] = app.canvas()(0.9, 0.5);
        app.screenshot()[(x as u32, y as u32)].0
    };
    assert_eq!(seen(), [0, 0, 200]);
    // By dragging its head, as one would.
    let head = |name: &str| middle(rect_of(&app, &format!("Layer {name}")));
    let to = |name: &str, by: f64| [head(name)[0], head(name)[1] + by];
    let state = app.input(json!({ "drag": { "from": head("Sketch 2"), "to": to("Sketch 1", 9.0) } }));
    assert_eq!((layers(&state), seen()), (vec!["Sketch 1".to_owned(), "Sketch 2".into(), "red".into()], [0, 200, 0]));
    let state = app.input(json!({ "drag": { "from": head("red"), "to": to("Sketch 1", -9.0) } }));
    assert_eq!((layers(&state), seen()), (vec!["red".to_owned(), "Sketch 1".into(), "Sketch 2".into()], [200, 0, 0]));
}

#[test]
fn a_sketch_layer_keeps_out_of_the_way_and_out_of_the_film() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 4, "overlay_frames": 12, "pos": 1 }));
    let line = json!([{ "points": [[0.5, 0.3], [1.3, 0.3]], "width": 0.01 }]);
    let state = app.act(json!({ "type": "draw", "strokes": line }));
    let (sketch, video) = (state["selected"].clone(), json!({ "overlay": state["project"]["overlays"][0]["id"] }));
    assert_ne!(sketch, video);
    app.act(json!({ "type": "select", "item": "none" }));
    let at = app.canvas();
    // A click finds the stroke, and beside it what is under the layer.
    assert_eq!(app.input(json!({ "click": at(0.9, 0.305) }))["selected"], sketch);
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(app.input(json!({ "click": at(0.9, 0.5) }))["selected"], video);
    // Dragged, it moves as any layer does, and what is drawn then is where the pointer is.
    std::thread::sleep(Duration::from_millis(900));
    app.input(json!({ "click": at(0.9, 0.305) }));
    let state = app.input(json!({ "drag": { "from": at(0.9, 0.3), "to": at(0.9, 0.5) } }));
    let moved = state["project"]["overlays"].as_array().unwrap().iter().find(|o| o["kind"] == "sketch").unwrap()["center"][1].as_f64().unwrap();
    assert!((moved - 0.7).abs() < 0.01, "{moved}");
    app.input(json!({ "key": "Q" }));
    let state = by_hand(&app, &[[0.5, 0.8], [0.7, 0.8], [0.9, 0.8]]);
    let strokes = &state["project"]["overlays"].as_array().unwrap().iter().find(|o| o["kind"] == "sketch").unwrap()["sketch"]["sketches"][0]["strokes"];
    let y = strokes[1]["points"][0][1].as_f64().unwrap();
    assert!((y - 0.6).abs() < 0.01, "{y}");

    // Nobody draws on one that is locked or hidden, or on a video.
    app.act(json!({ "type": "set_layer", "row": 0, "locked": true }));
    assert!(app.fail(json!({ "type": "draw", "id": sketch["overlay"], "strokes": line })).contains("is locked"));
    assert!(app.fail(json!({ "type": "draw", "id": video["overlay"], "strokes": line })).contains("not a sketch layer"));
    assert_eq!(sketches(&by_hand(&app, &[[0.5, 0.2], [0.9, 0.2]])), [(1, 2)]);
    assert!(app.fail(json!({ "type": "erase", "points": [[0.5, 0.5]], "width": 0.1, "frame": 1 })).contains("is locked"));
    app.act(json!({ "type": "set_layer", "row": 0, "locked": false }));
    assert!(app.fail(json!({ "type": "delete_sketch", "frame": 3 })).contains("no sketch on frame 4"));
    assert!(app.fail(json!({ "type": "draw", "strokes": [] })).contains("no strokes"));

    // What is exported is the film without it.
    let out = app.dir.path().join("frames");
    app.act(json!({ "type": "export", "format": "png", "out": out }));
    app.until("it is exported", |s| s["jobs"].as_array().unwrap().is_empty());
    let red = |p: &std::path::Path| image::open(p).unwrap().to_rgb8().pixels().filter(|p| p[0] > 245 && p[1] < 95 && p[2] < 85).count();
    for file in std::fs::read_dir(&out).unwrap() {
        assert_eq!(red(&file.unwrap().path()), 0);
    }
}

#[test]
fn while_one_draws_nothing_else_is_deleted_and_no_stroke_is_lost() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6 }));
    let line = |y: f64| [[0.4, y], [0.7, y], [1.0, y]];
    app.input(json!({ "key": "Q" }));
    by_hand(&app, &line(0.3));
    // Going to the live view forgets what was chosen, but not what one draws on.
    let state = app.input(json!([{ "key": "ArrowRight" }, { "key": "ArrowRight" }, { "key": "L" }]));
    assert_eq!(state["selected"], json!({ "overlay": state["project"]["overlays"][0]["id"] }));
    assert_eq!(sketches(&by_hand(&app, &line(0.4))), [(6, 2)]);
    let state = app.input(json!([{ "key": "Delete" }, { "key": "Delete" }, { "key": "ArrowLeft" }, { "key": "Delete" }]));
    assert_eq!((frames(&state), sketches(&state)), (6, vec![]), "no frame of the film");
    assert_eq!(sketches(&app.input(json!([{ "key": "U" }, { "key": "L" }]))), [(6, 2)]);

    // A picture is taken in the middle of a stroke, which belongs to the frame it was begun on.
    let at = app.canvas();
    app.input(json!([{ "press": at(0.4, 0.6) }, { "move": at(0.6, 0.6) }]));
    let state = app.act(json!({ "type": "capture" }));
    assert_eq!(frames(&state), 7);
    let state = app.input(json!([{ "move": at(1.0, 0.6) }, { "release": at(1.0, 0.6) }]));
    assert_eq!(sketches(&state), [(6, 3)]);
    // Put away while one draws: what was drawn so far stays.
    app.input(json!([{ "press": at(0.4, 0.7) }, { "move": at(0.6, 0.7) }]));
    app.act(json!({ "type": "set_tool", "tool": "select" }));
    assert_eq!(sketches(&app.input(json!({ "release": at(0.6, 0.7) }))), [(6, 3), (7, 1)]);
}

#[test]
fn a_split_sketch_layer_is_drawn_on_where_one_is() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 30, "pos": 2 }));
    let line = |y: f64| [[0.4, y], [0.7, y], [1.0, y]];
    app.input(json!({ "key": "Q" }));
    by_hand(&app, &line(0.3));
    let state = app.act(json!([{ "type": "hold_sketch", "frames": 28 }, { "type": "goto_frame", "frame": 20 }, { "type": "cut_overlay" }]));
    let parts = |state: &Value| -> Vec<(i64, Vec<usize>)> {
        state["project"]["overlays"].as_array().unwrap().iter()
            .map(|o| (o["start"].as_i64().unwrap(), o["sketch"]["sketches"].as_array().unwrap().iter().map(|d| d["strokes"].as_array().unwrap().len()).collect())).collect()
    };
    assert_eq!(parts(&state), [(2, vec![1]), (20, vec![1])]);
    app.act(json!({ "type": "goto_frame", "frame": 6 }));
    assert_eq!(parts(&by_hand(&app, &line(0.4))), [(2, vec![1, 1]), (20, vec![1])]);
    app.act(json!({ "type": "goto_frame", "frame": 25 }));
    assert_eq!(parts(&by_hand(&app, &line(0.5))), [(2, vec![1, 1]), (20, vec![1, 1])]);
    // Also with the tool taken up anew, and by an agent that leaves out the layer.
    app.input(json!({ "key": "Escape" }));
    app.act(json!([{ "type": "select", "item": "none" }, { "type": "set_tool", "tool": "draw" }]));
    assert_eq!(parts(&by_hand(&app, &line(0.6))), [(2, vec![1, 1]), (20, vec![1, 2])]);
    let state = app.act(json!({ "type": "draw", "frame": 6, "strokes": [{ "points": [[0.5, 0.5]] }] }));
    assert_eq!(parts(&state), [(2, vec![1, 2]), (20, vec![1, 2])]);
    for from in [i64::MIN, i64::MAX] {
        assert!(app.fail(json!({ "type": "move_sketch", "from": from, "to": 3 })).contains("no such frame"));
    }
}

#[test]
fn a_sketch_that_takes_long_to_paint_does_not_hold_up_the_window() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 2, "pos": 0 }));
    // Back and forth over the whole picture.
    let points: Vec<[f64; 2]> = (0..6000).map(|i| [f64::from(i % 2) * 1.7, f64::from(i) / 6000.0]).collect();
    let began = Instant::now();
    let strokes = json!([{ "points": points, "width": 0.002 }]);
    let (status, _) = app.http("POST", "/action?wait=0", &json!({ "type": "draw", "strokes": strokes }).to_string(), "");
    assert_eq!(status, 200);
    app.http("GET", "/summary", "", "");
    assert!(began.elapsed() < Duration::from_millis(1500), "{:?}", began.elapsed());
    let [x, y] = app.canvas()(0.9, 0.5);
    app.until("it is painted", |s| s["idle"] == true);
    std::thread::sleep(Duration::from_millis(300));
    assert!(app.screenshot()[(x as u32, y as u32)].0[0] > 200);
}

#[test]
fn layers_are_exported_together_in_their_order_or_each_alone() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 4, "pos": 1, "project": { "fps": 12 } }));
    let red = app.dir.path().join("red.png");
    image::RgbImage::from_pixel(160, 90, image::Rgb([200, 0, 0])).save(&red).unwrap();
    app.act(json!({ "type": "import_overlay", "source": red, "at": 0 }));
    let state = app.until("it is there", |s| s["jobs"].as_array().unwrap().is_empty() && !s["project"]["overlays"].as_array().unwrap().is_empty());
    let picture = state["project"]["overlays"][0]["id"].clone();
    // The left half of the picture is red, and a green bar goes through the middle, also after the last frame.
    let bar = json!([{ "points": [[0.3, 0.5], [1.4, 0.5]], "width": 0.2, "color": [0, 200, 0] }]);
    let state = app.act(json!([
        { "type": "put_overlay", "overlay": { "id": picture, "opacity": 1.0, "scale": [0.5, 0.5], "center": [0.444, 0.5] } },
        { "type": "trim_overlay", "id": picture, "end": 4 },
        { "type": "draw", "frame": 1, "strokes": bar },
        { "type": "hold_sketch", "frames": 6 },
        { "type": "set_play_all", "on": false },
    ]));
    let sketch = state["selected"]["overlay"].clone();
    // References are not in the film.
    assert_eq!(state["plays"], json!([0, 3]));
    let out = app.dir.path().join("out");
    let run = |name: &str, more: Value| -> Vec<image::RgbaImage> {
        let folder = out.join(name);
        let mut action = json!({ "type": "export", "format": "png", "out": folder });
        action.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        app.act(action);
        let state = app.until("it is exported", |s| s["jobs"].as_array().unwrap().is_empty());
        assert!(state["notices"].to_string().contains(&format!("Exported {name}")), "{}", state["notices"]);
        let mut files: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort();
        files.iter().map(|f| image::open(f).unwrap().into_rgba8()).collect()
    };
    let (red, green, plain) = ([200, 0, 0, 255], [0, 200, 0, 255], run("plain", json!({})));
    assert_eq!(plain.len(), 4);
    let spots = |p: &image::RgbaImage| [(190, 200), (300, 270), (700, 270)].map(|(x, y)| p.get_pixel(x, y).0);

    // The switch at the head.
    let state = app.input(json!([{ "click": "Export red" }, { "click": "Export Sketch 1" }]));
    assert!(state["project"]["overlays"].as_array().unwrap().iter().all(|o| o["export"] == true), "{}", state["project"]["overlays"]);
    assert_eq!(state["plays"], json!([0, 6]), "the film goes on as long as what is in it");
    let film = run("film", json!({}));
    assert_eq!((film.len(), spots(&film[0])), (7, [red, red, spots(&plain[0])[2]]));
    assert_eq!(spots(&film[2]), [red, green, green]);
    assert_eq!(spots(&film[6]), [[0, 0, 0, 0], green, green]);
    // What is exported is what one sees.
    app.act(json!([{ "type": "set_onion", "onion": { "enabled": false } }, { "type": "goto_frame", "frame": 2 }, { "type": "select", "item": "none" }, { "type": "show_overlays", "on": false }]));
    app.until("it is drawn", |s| s["idle"] == true);
    let (shot, to) = (app.screenshot(), app.canvas());
    for (x, y) in [(190.0, 200.0), (300.0, 270.0), (700.0, 270.0), (700.0, 100.0), (60.0, 500.0)] {
        let [sx, sy] = to(x / 540.0, y / 540.0);
        let (seen, made) = (shot[(sx as u32, sy as u32)].0, film[2].get_pixel(x as u32, y as u32).0);
        assert!((0..3).all(|i| seen[i].abs_diff(made[i]) < 8), "{seen:?} and {made:?} at {x}, {y}");
    }

    // The other way around.
    app.act(json!({ "type": "move_layer", "row": 0, "to": 1 }));
    assert_eq!(spots(&run("turned", json!({ "range": [2, 2] }))[0]), [red, red, green]);
    // One alone, as long as the film, and transparent or on a color. The frames alone are as they were.
    let alone = run("alone", json!({ "layer": sketch }));
    assert_eq!((alone.len(), spots(&alone[0]), spots(&alone[6])), (7, [[0; 4]; 3], [[0; 4], green, green]));
    assert_eq!(spots(&run("white", json!({ "layer": sketch, "background": [255, 255, 255], "range": [0, 0] }))[0]), [[255; 4]; 3]);
    let frames = run("frames", json!({ "layer": 0 }));
    assert_eq!((frames.len(), frames[2] == plain[2]), (4, true));
    // In the shape of the film, where only a part of the picture is left.
    app.act(json!({ "type": "set_shape", "shape": [1, 1], "at": 0.0 }));
    let square = run("square", json!({ "range": [2, 2] }));
    assert_eq!((square[0].dimensions(), square[0].get_pixel(300, 270).0, square[0].get_pixel(520, 270).0), ((540, 540), red, green));
    // One that is hidden is not in it, and a path never is.
    app.act(json!([{ "type": "set_shape", "shape": null }, { "type": "set_layer", "row": 0, "visible": false }]));
    assert_eq!(spots(&run("hidden", json!({ "range": [2, 2] }))[0])[1], green);
    app.act(json!({ "type": "put_overlay", "overlay": { "kind": "path", "path": { "ticks": 5, "anchors": [{ "p": [0.2, 0.2] }, { "p": [0.9, 0.2] }] } } }));
    assert!(app.fail(json!({ "type": "set_layer", "row": 0, "export": true })).contains("cannot be in the film"));
}

#[test]
fn several_things_are_exported_at_once_through_the_dialog() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 3, "overlay_frames": 6, "project": { "name": "Plan" } }));
    let shows = |label: &str| app.get("/ui").to_string().contains(label);
    app.input(json!({ "key": "E", "modifiers": ["command"] }));
    // Without a layer in the film there is nothing to choose.
    assert!(!shows("Captured frames only") && !shows("Background"));
    app.input(json!({ "key": "Escape" }));
    app.act(json!({ "type": "set_layer", "row": 0, "export": true }));
    app.input(json!({ "key": "E", "modifiers": ["command"] }));
    app.input(json!([{ "click": "Test clip only" }, { "click": "Captured frames only" }]));
    let ui = app.get("/ui").to_string();
    assert!(ui.contains("Plan.mp4, ") && ui.contains("Plan - Captured frames.mp4") && ui.contains("Plan - Test clip.mp4"), "{ui}");
    assert!(ui.contains("Background"));
    app.input(json!([{ "click": "Film" }, { "click": "Test clip only" }, { "click": "Captured frames only" }]));
    assert!(shows("Nothing is selected to export"));
}

#[test]
fn audio_can_be_a_reference_too() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 12, "project": { "fps": 12 }, "words": ["one", "two"] }));
    let streams = |name: &str| {
        let film = app.dir.path().join(name);
        app.act(json!({ "type": "export", "format": "mp4", "out": film, "sound": true }));
        app.until("it is exported", |s| s["jobs"].as_array().unwrap().is_empty());
        let out = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0"]).arg(&film).output().unwrap();
        String::from_utf8(out.stdout).unwrap().lines().count()
    };
    assert_eq!(streams("with.mp4"), 2);
    let state = app.act(json!({ "type": "set_layer", "row": 0, "export": false }));
    assert_eq!(state["project"]["overlays"][0]["export"], false);
    // It is heard with all layers, and not in the film.
    let sounding = |on: bool| app.act(json!([{ "type": "set_play_all", "on": on }, { "type": "play" }]))["sounding"].clone();
    assert_eq!((sounding(true), sounding(false)), (json!(1), Value::Null));
    app.act(json!({ "type": "stop" }));
    // The panel has the same choice.
    app.input(json!([{ "click": "Layer Test voice" }]));
    assert!(app.get("/ui").to_string().contains("\"Reference\""));
    assert_eq!(streams("without.mp4"), 1);
}

#[test]
fn deleting_sketches_never_takes_the_layer() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6, "pos": 0, "ui": { "timeline_zoom": 40 } }));
    let stroke = json!([{ "points": [[0.2, 0.5], [1.0, 0.5]] }]);
    let draw = |frame: i64| json!({ "type": "draw", "frame": frame, "strokes": stroke });
    app.act(json!([draw(1), draw(3), draw(5)]));
    app.input(json!({ "click": app.clips()(5.4, 0) }));
    for _ in 0..3 {
        assert_eq!(sketches(&app.input(json!({ "key": "Delete" }))), [(1, 1), (3, 1)]);
    }
    // One that begins before the film does is deleted and held as any other.
    let id = app.state()["project"]["overlays"][0]["id"].clone();
    app.act(json!([{ "type": "hold_sketch", "frame": 1, "frames": 6 }, { "type": "move_overlay", "id": id, "start": -3 }, { "type": "goto_frame", "frame": 1 }, { "type": "select", "item": { "overlay": id } }]));
    let state = app.input(json!({ "key": "Plus" }));
    assert_eq!(sketches(&state), [(-3, 1), (4, 1)]);
    // Its right edge, one frame to the left.
    let at = app.clips();
    let edge = |frame: f64| [at(frame, 0)[0] - 4.0, at(frame, 0)[1]];
    let state = app.input(json!({ "drag": { "from": edge(4.0), "to": edge(3.0) } }));
    assert_eq!(sketches(&state), [(-3, 1), (3, 1)]);
    assert_eq!(sketches(&app.input(json!({ "key": "Delete" }))), [(3, 1)]);
}

#[test]
fn the_film_can_go_on_after_the_last_picture() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 4, "pos": 1, "project": { "fps": 12 } }));
    app.act(json!([
        { "type": "draw", "frame": 2, "strokes": [{ "points": [[0.2, 0.5], [1.0, 0.5]] }] },
        { "type": "hold_sketch", "frame": 2, "frames": 8 },
        { "type": "set_layer", "row": 0, "export": true },
    ]));
    // The end of the film, and in and out points up to there.
    let state = app.input(json!([{ "key": "Escape" }, { "key": "End" }]));
    assert_eq!(state["playhead"]["slot"], json!({ "empty": 9 }), "{}", state["playhead"]);
    let state = app.input(json!({ "key": "O" }));
    assert_eq!(state["project"]["range"], json!([0, 9]));
    app.act(json!({ "type": "goto_frame", "frame": 2 }));
    let state = app.input(json!({ "key": "I" }));
    assert_eq!((&state["project"]["range"], &state["plays"]), (&json!([2, 9]), &json!([2, 9])));
    assert!(app.fail(json!({ "type": "set_range", "range": [2, 10] })).contains("within the film"));
    // It is there after the project was opened again.
    let state = app.act(json!({ "type": "save_as", "path": app.dir.path().join("kept") }));
    let _ = state;
    let state = app.until("it is copied", |s| s["dir"].as_str().unwrap().ends_with("kept") && s["unsaved"] == false);
    let state = app.act(json!([{ "type": "new_project" }, { "type": "open_project", "path": state["dir"] }]));
    assert_eq!(state["project"]["range"], json!([2, 9]));
    // A voice is recorded along with all of it.
    app.act(json!([{ "type": "set_range", "range": null }, { "type": "goto_frame", "frame": 0 }, { "type": "start_recording" }]));
    let state = app.until("it is after the last picture", |s| s["playhead"]["pos"].as_u64().unwrap() > 6);
    assert!(!state["recording"].is_null());
    app.act(json!({ "type": "stop_recording", "keep": false }));
}

#[test]
fn many_exports_wait_for_each_other_and_none_replaces_another() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 12 }));
    let out = app.dir.path().join("out");
    let export = |name: &str, times: usize| json!({ "type": "export", "format": "mp4", "out": out.join(name), "times": times });
    // Names that are the same for most computers.
    app.post("/action?wait=0", json!([export("Walk.mp4", 200), export("walk.mp4", 1), export("WALK.mp4", 1), export("last.mp4", 1)]));
    let jobs = app.get("/state?wait=0")["jobs"].as_array().unwrap().clone();
    let busy = jobs.iter().filter(|j| j["progress"].as_f64().unwrap() > 0.0).count();
    assert!(jobs.len() >= 2 && busy <= 1, "{jobs:?}");
    // One that waits can be canceled, and the others still get their turn.
    app.act(json!({ "type": "cancel_job", "id": jobs[2]["id"] }));
    app.until("they are exported", |s| s["jobs"].as_array().unwrap().is_empty());
    let mut files: Vec<_> = std::fs::read_dir(&out).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    files.sort();
    assert_eq!(files, ["Walk.mp4", "last.mp4", "walk 2.mp4"]);
}

#[test]
fn lines_are_undone_and_redone_one_by_one() {
    let app = App::start();
    app.post("/simulate", json!({ "frames": 6, "pos": 2 }));
    app.input(json!({ "key": "Q" }));
    let usable = |name: &str| {
        let ui = app.get("/ui");
        let button = ui.as_array().unwrap().iter().find(|e| e["label"] == name).unwrap_or_else(|| panic!("no {name}")).clone();
        button["disabled"] != true && button["enabled"] != false
    };
    assert!(!usable("Undo line") && !usable("Redo line"), "{}", app.get("/ui"));
    let line = |y: f64| [[0.4, y], [0.7, y], [1.0, y]];
    for y in [0.3, 0.4, 0.5] {
        by_hand(&app, &line(y));
    }
    app.input(json!({ "key": "ArrowRight" }));
    assert_eq!(sketches(&by_hand(&app, &line(0.6))), [(2, 3), (3, 1)]);
    // From another frame it goes to where the line was.
    app.act(json!({ "type": "goto_frame", "frame": 5 }));
    let state = app.input(json!({ "click": "Undo line" }));
    assert_eq!((sketches(&state), &state["playhead"]["pos"]), (vec![(2, 3)], &json!(3)));
    assert!(app.get("/ui").to_string().contains("Undone: line"));
    let state = app.input(json!([{ "click": "Undo line" }, { "click": "Undo line" }]));
    assert_eq!((sketches(&state), &state["playhead"]["pos"], &state["tool"]), (vec![(2, 1)], &json!(2), &json!("draw")));
    assert_eq!(sketches(&app.input(json!({ "click": "Redo line" }))), [(2, 2)]);
    // With the keys, those of the Mac and those of everyone else. The first one takes the layer along.
    assert_eq!(sketches(&app.input(json!({ "key": "Z", "modifiers": ["ctrl", "shift"] }))), [(2, 3)]);
    assert_eq!(sketches(&app.input(json!({ "key": "Z", "modifiers": ["ctrl"] }))), [(2, 2)]);
    let state = app.input(json!([{ "key": "Z", "modifiers": ["command"] }, { "key": "Z", "modifiers": ["ctrl"] }]));
    assert_eq!((&state["project"]["overlays"], &state["ui"]["big"]), (&json!([]), &json!(false)));
    assert!(!usable("Undo line") && usable("Redo line"));
    let state = app.input(json!([{ "click": "Redo line" }, { "click": "Redo line" }, { "click": "Redo line" }, { "click": "Redo line" }]));
    assert_eq!(sketches(&state), [(2, 3), (3, 1)]);
    // The buttons never take back anything else.
    app.act(json!({ "type": "duplicate_frames", "from": 0, "to": 0 }));
    assert!(!usable("Undo line"));
}
