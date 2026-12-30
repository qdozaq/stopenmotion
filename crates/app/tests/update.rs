//! An app that updates itself from a server of our own. Only builds for development take another key than the real
//! one, and the new version is a script.
#![cfg(all(unix, debug_assertions))]

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_stopenmotion");
const SYSTEM: &str = stopenmotion_update::SYSTEM;

/// Serves the list of versions and the file.
struct Releases {
    address: String,
    served: Arc<Mutex<(Value, Vec<u8>)>>,
    keys: minisign::KeyPair,
}

impl Releases {
    fn new() -> Releases {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.server_addr());
        let served = Arc::new(Mutex::new((Value::Null, Vec::new())));
        let to_serve = served.clone();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let (feed, file) = to_serve.lock().unwrap().clone();
                let answer = if request.url() == "/latest.json" { feed.to_string().into_bytes() } else { file };
                let _ = request.respond(tiny_http::Response::from_data(answer));
            }
        });
        Releases { address, served, keys: minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).unwrap() }
    }

    fn offer(&self, version: &str, file: Vec<u8>, signed_for: &str) {
        let signature = minisign::sign(Some(&self.keys.pk), &self.keys.sk, &file[..], Some(signed_for), None).unwrap().to_string();
        let asset = json!({ "url": format!("{}/file", self.address), "bytes": file.len(), "signature": signature });
        *self.served.lock().unwrap() = (json!({ "version": version, "page": "https://example.com/new", "files": { SYSTEM: asset } }), file);
    }
}

/// The app as it is installed.
struct Installed {
    dir: tempfile::TempDir,
    port: u16,
    app: Child,
}

fn program_in(dir: &Path) -> PathBuf {
    dir.join(if cfg!(target_os = "macos") { "stopenmotion.app/Contents/MacOS/stopenmotion" } else { "stopenmotion" })
}

/// What a release has for this system: the script in its place, packed if it is.
fn packed(script: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let file = program_in(dir.path());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, script).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    if !cfg!(target_os = "macos") {
        return std::fs::read(file).unwrap();
    }
    let out = Command::new("/usr/bin/tar").args(["-czf", "-", "-C"]).arg(dir.path()).arg("stopenmotion.app").output().unwrap();
    out.stdout
}

/// Says that it is this version, and is otherwise the app that is tested.
fn version(number: &str) -> Vec<u8> {
    packed(&format!("#!/bin/sh\nif [ \"$1\" = --version ]; then echo stopenmotion {number}; else exec '{PROGRAM}' \"$@\"; fi\n"))
}

impl Installed {
    fn start(releases: &Releases) -> Installed {
        let dir = tempfile::tempdir().unwrap();
        let program = program_in(dir.path());
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::copy(PROGRAM, &program).unwrap();
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut command = Command::new(&program);
        command
            .args(["--headless", "--camera", "sim", "--control", &port.to_string(), "--data-dir"])
            .arg(dir.path().join("data"))
            .env("APPIMAGE", &program)
            .env("STOPENMOTION_UPDATE_FEED", format!("{}/latest.json", releases.address))
            .env("STOPENMOTION_UPDATE_KEY", releases.keys.pk.to_box().unwrap().to_string())
            .stdout(Stdio::null());
        // Another test that starts something can still hold the copy open.
        let app = loop {
            match command.spawn() {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(Duration::from_millis(50)),
                app => break app.unwrap(),
            }
        };
        let installed = Installed { dir, port, app };
        installed.until("it starts", |s| s["camera"]["status"] == "running");
        installed
    }

    fn http(&self, method: &str, path: &str, body: &str) -> Option<(u16, Value)> {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).ok()?;
        write!(s, "{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n\r\n{body}", self.port, body.len()).ok()?;
        let mut answer = String::new();
        s.read_to_string(&mut answer).ok()?;
        let (head, body) = answer.split_once("\r\n\r\n")?;
        Some((head.get(9..12)?.parse().ok()?, serde_json::from_str(body).ok()?))
    }

    #[track_caller]
    fn post(&self, path: &str, body: Value) -> Value {
        let (status, answer) = self.http("POST", path, &body.to_string()).unwrap();
        assert_eq!(status, 200, "{body}: {}", answer["errors"]);
        answer
    }

    #[track_caller]
    fn until(&self, what: &str, mut done: impl FnMut(&Value) -> bool) -> Value {
        let give_up = Instant::now() + Duration::from_secs(30);
        loop {
            let state = self.http("GET", "/state", "").map(|a| a.1).unwrap_or_default();
            if done(&state) {
                return state;
            }
            assert!(Instant::now() < give_up, "waited too long until {what}: {} {}", state["update"], state["notices"]);
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// Everything beside the app, to see that nothing is left there.
    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        let _ = self.http("POST", "/quit", "{}");
        let _ = self.app.kill();
        let _ = self.app.wait();
    }
}

#[test]
fn the_app_updates_itself_and_opens_the_same_project() {
    let releases = Releases::new();
    releases.offer("99.0.0", version("99.0.0"), &format!("stopenmotion 99.0.0 {SYSTEM}"));
    let mut app = Installed::start(&releases);
    app.post("/action", json!([{ "type": "new_project", "name": "Mine" }, { "type": "capture" }, { "type": "capture" }]));
    // By itself, soon after the start.
    let before = app.until("it finds the version", |s| s["update"]["available"] == "99.0.0");
    let pid = app.http("GET", "/summary", "").unwrap().1["app"]["pid"].clone();
    app.post("/input", json!([{ "click": "Update available" }, { "click": "Install update" }]));
    app.until("it is installed", |s| s["update"]["installed"] == "99.0.0");
    assert!(std::fs::read(program_in(app.dir.path())).unwrap().starts_with(b"#!/bin/sh"));
    assert_eq!(app.files().len(), 2, "{:?}", app.files());

    // Not in the middle of something.
    app.post("/action", json!({ "type": "set_timer", "seconds": 60 }));
    assert_ne!(app.http("POST", "/action", r#"{"type":"restart"}"#).unwrap().0, 200);
    app.post("/action", json!({ "type": "set_timer", "seconds": null }));
    app.post("/action?wait=0", json!({ "type": "restart" }));
    assert!(app.app.wait().unwrap().success());
    let after = app.until("the new one runs", |s| s["camera"]["status"] == "running");
    assert_ne!(app.http("GET", "/summary", "").unwrap().1["app"]["pid"], pid);
    assert_eq!(after["dir"], before["dir"]);
    assert_eq!(after["project"]["frames"].as_array().unwrap().len(), 2);
}

#[test]
fn only_a_genuine_version_that_runs_is_installed() {
    let releases = Releases::new();
    let right = format!("stopenmotion 99.0.0 {SYSTEM}");
    releases.offer("99.0.0", version("99.0.0"), &right);
    let app = Installed::start(&releases);
    app.until("it finds the version", |s| s["update"]["available"] == "99.0.0");
    let old = std::fs::read(program_in(app.dir.path())).unwrap();
    let refused = |why: &str| {
        app.post("/action?wait=0", json!({ "type": "check_for_updates" }));
        app.until("it has looked", |s| s["update"]["available"] == "99.0.0");
        app.post("/action?wait=0", json!({ "type": "install_update" }));
        let state = app.until("it is refused", |s| s["notices"].to_string().contains(why));
        for notice in state["notices"].as_array().unwrap() {
            app.post("/action", json!({ "type": "dismiss", "id": notice["id"] }));
        }
        app.until("one can try again", |s| s["update"]["available"] == "99.0.0");
        assert!(std::fs::read(program_in(app.dir.path())).unwrap() == old, "it was replaced");
        assert_eq!(app.files().len(), 2, "{:?}", app.files());
    };

    // Changed on the way.
    releases.served.lock().unwrap().1[40] ^= 1;
    refused("not a genuine one");
    // Cut off.
    releases.served.lock().unwrap().1.pop();
    refused("as a whole");
    // Signed by someone else.
    let others = Releases::new();
    others.offer("99.0.0", version("99.0.0"), &right);
    *releases.served.lock().unwrap() = others.served.lock().unwrap().clone();
    refused("not a genuine one");
    // An old one that claims to be new, and one for another system.
    releases.offer("99.0.0", version("0.0.1"), &format!("stopenmotion 0.0.1 {SYSTEM}"));
    refused("not the version it claims to be");
    releases.offer("99.0.0", version("99.0.0"), "stopenmotion 99.0.0 amiga");
    refused("not the version it claims to be");
    // Made for a newer system than this.
    releases.offer("99.0.0", packed("#!/bin/sh\necho no such library >&2; exit 1\n"), &right);
    refused("no such library");
}

#[test]
fn older_versions_and_silence_are_no_updates() {
    let releases = Releases::new();
    let source = stopenmotion_update::Source { feed: format!("{}/latest.json", releases.address), key: String::new() };
    let check = |now: &str| stopenmotion_update::check(&source, now).map(|n| n.map(|n| n.version));
    assert!(check("0.1.0").unwrap_err().contains("cannot be read"));
    releases.offer("0.10.0", Vec::new(), "");
    assert_eq!(check("0.9.0"), Ok(Some("0.10.0".into())));
    assert_eq!(check("0.10.0-rc.1"), Ok(Some("0.10.0".into())));
    assert_eq!(check("0.10.0"), Ok(None));
    assert_eq!(check("0.11.0"), Ok(None));
    // Not for this system.
    let files = releases.served.lock().unwrap().0["files"][SYSTEM].take();
    releases.served.lock().unwrap().0["files"] = json!({ "amiga": files });
    assert_eq!(check("0.9.0"), Ok(None));
    let nowhere = stopenmotion_update::Source { feed: "http://127.0.0.1:9/latest.json".into(), key: String::new() };
    assert!(stopenmotion_update::check(&nowhere, "0.1.0").unwrap_err().contains("internet connection"));
    // The real key can be read.
    assert!(stopenmotion_update::Source::default().key.starts_with("untrusted comment: "));
}
