//! Finds the app that runs, talks to it, and starts one.

use crate::control::socket_dir;
use crate::settings::Places;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Why something could not be done.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// No app runs, or more than one and it is not clear which is meant.
    NoApp(String),
    Failed(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let (Trouble::NoApp(text) | Trouble::Failed(text)) = self;
        f.write_str(text)
    }
}

type Result<T> = std::result::Result<T, Trouble>;

/// An app that runs.
#[derive(Debug, Clone)]
pub struct App {
    pub pid: u32,
    socket: PathBuf,
}

/// Which app is meant, where there may be several.
#[derive(Debug, Clone, Default)]
pub struct Which {
    pub pid: Option<u32>,
    /// Only one that keeps its data there, as the app's `--data-dir`.
    pub data_dir: Option<PathBuf>,
}

impl Which {
    fn folders(&self) -> Vec<PathBuf> {
        let data = match &self.data_dir {
            Some(dir) => vec![Places::inside(dir).data],
            None => {
                let usual = Places::standard().data;
                // The one from scripts/dev.
                let dev = Places::inside(&usual.with_file_name("stopenmotion-dev")).data;
                vec![usual, dev]
            }
        };
        data.iter().map(|d| socket_dir(d)).collect()
    }

    pub fn running(&self) -> Vec<App> {
        let files = self.folders().into_iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path());
        let mut apps: Vec<App> = files
            .filter_map(|socket| Some(App { pid: socket.file_name()?.to_str()?.strip_suffix(".sock")?.parse().ok()?, socket }))
            .filter(|app| {
                let there = connect(&app.socket).is_ok();
                if !there {
                    // It crashed, and could not remove it.
                    let _ = std::fs::remove_file(&app.socket);
                }
                there
            })
            .filter(|app| self.pid.is_none_or(|pid| pid == app.pid))
            .collect();
        apps.sort_by_key(|a| a.pid);
        apps
    }

    pub fn app(&self) -> Result<App> {
        let mut apps = self.running();
        match (apps.len(), self.pid) {
            (1, _) => Ok(apps.remove(0)),
            (0, Some(pid)) => Err(Trouble::NoApp(format!("No stopenmotion with number {pid} is running"))),
            (0, None) => Err(Trouble::NoApp("stopenmotion is not running. Start it first".into())),
            _ => {
                let all: Vec<_> = apps.iter().map(App::describe).collect();
                Err(Trouble::NoApp(format!("Several are running. Say which one by its number: {}", all.join("; "))))
            }
        }
    }
}

#[cfg(unix)]
fn connect(socket: &Path) -> std::io::Result<std::os::unix::net::UnixStream> {
    std::os::unix::net::UnixStream::connect(socket)
}
#[cfg(not(unix))]
fn connect(_: &Path) -> std::io::Result<std::net::TcpStream> {
    Err(std::io::ErrorKind::Unsupported.into())
}

pub struct Answer {
    pub status: u16,
    pub kind: String,
    pub data: Vec<u8>,
}

impl App {
    /// Waits this long at most.
    pub fn ask(&self, path: &str, body: Option<&Value>, patience: Duration) -> Result<Answer> {
        let gone = |e: std::io::Error| Trouble::Failed(format!("stopenmotion ({}) does not answer: {e}", self.pid));
        let mut stream = connect(&self.socket).map_err(gone)?;
        stream.set_read_timeout(Some(patience + Duration::from_secs(15))).map_err(gone)?;
        let (method, body) = body.map_or(("GET", String::new()), |b| ("POST", b.to_string()));
        write!(stream, "{method} {path} HTTP/1.0\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}", body.len()).map_err(gone)?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).map_err(gone)?;
        let split = answer.windows(4).position(|w| w == b"\r\n\r\n").ok_or(Trouble::Failed("The app broke off its answer".into()))?;
        let head = String::from_utf8_lossy(&answer[..split]).into_owned();
        let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(500);
        let kind = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("content-type"))).map_or("", |(_, v)| v.trim());
        Ok(Answer { status, kind: kind.to_owned(), data: answer.split_off(split + 4) })
    }

    /// The answer as JSON, whether it went well or not.
    pub fn json(&self, path: &str, body: Option<&Value>, patience: Duration) -> Result<Value> {
        let answer = self.ask(path, body, patience)?;
        serde_json::from_slice(&answer.data).map_err(|e| Trouble::Failed(format!("The app's answer makes no sense: {e}")))
    }

    /// The answer, or what the app says is wrong.
    pub fn get(&self, path: &str) -> Result<Value> {
        let answer = self.ask(path, None, Duration::from_secs(30))?;
        let value: Value = serde_json::from_slice(&answer.data).unwrap_or_default();
        if answer.status == 200 { Ok(value) } else { Err(Trouble::Failed(errors(&value))) }
    }

    /// A picture and its kind.
    pub fn picture(&self, of: &str, size: u32, angle: Option<u64>) -> Result<Answer> {
        let angle = angle.map(|a| format!("&angle={a}")).unwrap_or_default();
        let answer = self.ask(&format!("/picture?of={}&size={size}{angle}", encoded(of)), None, Duration::from_secs(60))?;
        if answer.status == 200 {
            return Ok(answer);
        }
        Err(Trouble::Failed(errors(&serde_json::from_slice(&answer.data).unwrap_or_default())))
    }

    pub fn act(&self, actions: &Value, wait: Duration) -> Result<Value> {
        self.json(&format!("/action?brief=1&wait={}", wait.as_secs_f64()), Some(actions), wait)
    }

    pub fn info(&self) -> Value {
        let Ok(summary) = self.get("/summary") else { return json!({ "pid": self.pid }) };
        json!({
            "pid": self.pid, "project": summary["project"]["name"], "folder": summary["project"]["folder"],
            "version": summary["app"]["version"], "development": summary["app"]["development"],
        })
    }

    fn describe(&self) -> String {
        let info = self.info();
        let dev = if info["development"] == true { ", development version" } else { "" };
        format!("{} (project {}{dev})", self.pid, info["project"].as_str().unwrap_or("?"))
    }
}

pub fn errors(value: &Value) -> String {
    let all: Vec<_> = value["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if all.is_empty() { "The app could not do that".into() } else { all.join("; ") }
}

/// For a part of an address.
pub fn encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Makes paths in actions absolute, as the app runs in another folder than who asks.
pub fn absolute(action: &mut Value, folder: &Path) {
    let whole = |value: &mut Value| {
        if let Some(text) = value.as_str().filter(|t| !t.contains("://")) {
            let path = match text.strip_prefix("~/") {
                Some(rest) => crate::settings::home().join(rest),
                None => folder.join(text),
            };
            *value = path.to_string_lossy().into();
        }
    };
    for key in ["out", "path", "source"] {
        if let Some(value) = action.get_mut(key) {
            whole(value);
        }
    }
    action.get_mut("paths").and_then(Value::as_array_mut).into_iter().flatten().for_each(whole);
}

/// How to start one.
#[derive(Debug, Clone, Default)]
pub struct Start {
    pub project: Option<PathBuf>,
    pub headless: bool,
}

/// Starts an app and waits until it answers.
pub fn start(which: &Which, how: &Start) -> Result<App> {
    let failed = |e: String| Trouble::Failed(format!("stopenmotion did not start: {e}"));
    let before: Vec<u32> = Which { pid: None, ..which.clone() }.running().iter().map(|a| a.pid).collect();
    let program = std::env::current_exe().map_err(|e| failed(e.to_string()))?;
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    if how.headless {
        args.push("--headless".into());
    }
    if let Some(dir) = &which.data_dir {
        args.extend(["--data-dir".into(), dir.into()]);
    }
    args.extend(how.project.iter().map(Into::into));
    let bundle = program.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).filter(|_| !how.headless);
    let mut command = match bundle {
        // By way of the system: then it is the app that asks for the camera, not whoever starts it.
        Some(bundle) => {
            let mut open = Command::new("open");
            open.arg("-n").arg("-a").arg(bundle).arg("--args").args(args);
            open
        }
        None => {
            let mut direct = Command::new(program);
            direct.args(args);
            direct
        }
    };
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| failed(e.to_string()))?;
    let give_up = Instant::now() + Duration::from_secs(30);
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let new = Which { pid: None, ..which.clone() }.running().into_iter().find(|a| !before.contains(&a.pid));
        if let Some(app) = new.filter(|a| a.get("/summary").is_ok()) {
            return Ok(app);
        }
        if let Ok(Some(status)) = child.try_wait()
            && !status.success()
        {
            return Err(failed(status.to_string()));
        }
        if Instant::now() > give_up {
            return Err(failed("it did not answer within 30 seconds".into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_those_of_who_asks() {
        let mut action = json!({ "type": "export", "out": "film.mp4", "paths": ["a.jpg", "/b.jpg"], "source": "https://example.com/a", "path": "~/x" });
        absolute(&mut action, Path::new("/work"));
        assert_eq!((&action["out"], &action["paths"], &action["source"]), (&json!("/work/film.mp4"), &json!(["/work/a.jpg", "/b.jpg"]), &json!("https://example.com/a")));
        assert_eq!(action["path"], json!(crate::settings::home().join("x")));
        // In the sizes of panels it is a list of numbers.
        let mut sizes = json!({ "type": "size_panels", "path": [0, 1] });
        absolute(&mut sizes, Path::new("/work"));
        assert_eq!(sizes["path"], json!([0, 1]));
        assert_eq!(encoded("0-9 é"), "0-9%20%C3%A9");
    }
}
