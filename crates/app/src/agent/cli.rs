//! `stopenmotion do export format=mp4 out=film.mp4`: controls the app that runs, from a shell or a script.

use super::catalog;
use super::remote::{self, App, Start, Trouble, Which};
use serde_json::{Map, Value, json};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

const HELP: &str = "\
Controls the stopenmotion that runs. Everything the window can do is an action.

  stopenmotion status                      project, playhead, camera, layers, jobs in short
  stopenmotion actions [WORDS | NAME]      all actions, those about something, or one with its fields
  stopenmotion do ACTION [FIELD=VALUE ...] does it, and waits until it is done
  stopenmotion do JSON | - | @FILE         one action or a list, from the line, standard input or a file
  stopenmotion wait                        waits until all work, such as an export, is done
  stopenmotion state [PATH]                everything, or a part such as project.frames.0-9
  stopenmotion look [WHAT] [-o FILE]       a picture: live, a frame (12), many (0-23, all), viewer, window
                    [--size N] [--angle N]
  stopenmotion screen                      what is on screen, with labels and positions
  stopenmotion input JSON | - | @FILE      mouse and keys, for what is no action
  stopenmotion events [--since N]          what happened, newest last
  stopenmotion apps                        which are running
  stopenmotion start [--headless] [PROJECT]
  stopenmotion quit
  stopenmotion mcp                         MCP server on standard input and output, for agents

  --app NUMBER     which one, if several run; or set STOPENMOTION_APP
  --data-dir DIR   the one that was started with this --data-dir
  --wait SECONDS   how long to wait at most, 600 unless given; 0 = do not wait

  stopenmotion do set_shape shape=[239,100]
  stopenmotion do export format=mp4 out=film.mp4 encoding.codec=h265 sound=true
  stopenmotion do '[{\"type\":\"goto_live\"},{\"type\":\"capture\"},{\"type\":\"capture\"}]'

Answers are JSON. Frames count from 0; in the window, and only there, they count from 1.
Exit status: 0 done, 1 it failed, 2 used wrongly, 3 no app, 4 still at work after --wait.
";

const COMMANDS: [&str; 14] =
    ["help", "status", "actions", "do", "wait", "state", "look", "screen", "input", "events", "apps", "start", "quit", "mcp"];

enum End {
    Wrong(String),
    Trouble(Trouble),
    /// It was told already.
    Told(u8),
}

impl From<Trouble> for End {
    fn from(trouble: Trouble) -> End {
        End::Trouble(trouble)
    }
}

/// Options, wherever they are on the line, and the rest.
#[derive(Default)]
struct Line {
    which: Which,
    wait: Option<f64>,
    out: Option<PathBuf>,
    size: Option<u32>,
    angle: Option<u64>,
    since: u64,
    headless: bool,
    rest: Vec<String>,
}

fn parse(args: impl Iterator<Item = OsString>) -> Result<Line, End> {
    let mut line = Line::default();
    if let Some(pid) = std::env::var("STOPENMOTION_APP").ok().filter(|v| !v.is_empty()) {
        line.which.pid = Some(pid.parse().map_err(|_| End::Wrong("STOPENMOTION_APP is not a number".into()))?);
    }
    let mut args = args.map(|a| a.to_string_lossy().into_owned());
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(End::Wrong(format!("{arg} needs a value")));
        let wrong = |_| End::Wrong(format!("{arg} needs a number"));
        match arg.as_str() {
            "--app" => line.which.pid = Some(value()?.parse().map_err(wrong)?),
            "--data-dir" => line.which.data_dir = Some(std::path::absolute(value()?).map_err(|e| End::Wrong(e.to_string()))?),
            "--wait" => line.wait = Some(value()?.parse().ok().filter(|s| (0.0..=1e6).contains(s)).ok_or(End::Wrong("--wait needs seconds".into()))?),
            "-o" | "--out" => line.out = Some(value()?.into()),
            "--size" => line.size = Some(value()?.parse().map_err(wrong)?),
            "--angle" => line.angle = Some(value()?.parse().map_err(wrong)?),
            "--since" => line.since = value()?.parse().map_err(wrong)?,
            "--headless" => line.headless = true,
            "-h" | "--help" => return Err(End::Told(print(HELP))),
            _ if arg.starts_with("--") => return Err(End::Wrong(format!("Unknown option {arg}"))),
            _ => line.rest.push(arg),
        }
    }
    Ok(line)
}

/// Does what the command line asks for, if it is a command and not a start of the app.
pub fn run(args: impl Iterator<Item = OsString>) -> Option<ExitCode> {
    let mut args = args.peekable();
    let command = args.next_if(|a| COMMANDS.iter().any(|c| a == *c))?.to_string_lossy().into_owned();
    let end = parse(args).and_then(|line| go(&command, line));
    Some(ExitCode::from(match end {
        Ok(()) => 0,
        Err(End::Told(code)) => code,
        Err(End::Wrong(text)) => {
            eprintln!("{text}. See: stopenmotion help");
            2
        }
        Err(End::Trouble(trouble)) => {
            eprintln!("{trouble}");
            if matches!(trouble, Trouble::NoApp(_)) { 3 } else { 1 }
        }
    }))
}

/// Not with `println`, which panics when `head` has read enough.
fn print(text: &str) -> u8 {
    let _ = std::io::stdout().write_all(text.as_bytes());
    0
}

fn show(value: &Value) {
    print(&(serde_json::to_string_pretty(value).unwrap_or_default() + "\n"));
}

fn go(command: &str, line: Line) -> Result<(), End> {
    let wait = Duration::from_secs_f64(line.wait.unwrap_or(600.0));
    let app = || line.which.app();
    let first = line.rest.first().map(String::as_str);
    match command {
        "help" => drop(print(HELP)),
        "mcp" => super::mcp::serve(line.which).map_err(|e| Trouble::Failed(e.to_string()))?,
        "actions" => actions(&line.rest.join(" "))?,
        "status" => show(&app()?.get("/summary")?),
        "state" => show(&app()?.get(&format!("/state?path={}", remote::encoded(first.unwrap_or_default())))?),
        "screen" => show(&app()?.get("/ui")?),
        "events" => show(&app()?.get(&format!("/events?since={}", line.since))?),
        "apps" => show(&line.which.running().iter().map(App::info).collect()),
        "quit" => show(&app()?.json("/quit", Some(&json!({})), Duration::from_secs(10))?),
        "start" => {
            let project = first.map(std::path::absolute).transpose().map_err(|e| End::Wrong(e.to_string()))?;
            show(&remote::start(&Which { pid: None, ..line.which }, &Start { project, headless: line.headless })?.info());
        }
        "wait" => finish(app()?.act(&json!([]), wait)?)?,
        "do" => {
            let mut actions = read_actions(&line.rest)?;
            let folder = std::env::current_dir().unwrap_or_default();
            actions.iter_mut().for_each(|a| remote::absolute(a, &folder));
            finish(app()?.act(&actions.into(), wait)?)?;
        }
        "input" => {
            let input: Value = read_json(first.ok_or(End::Wrong("What input?".into()))?)?.into();
            finish(app()?.json(&format!("/input?brief=1&wait={}", wait.as_secs_f64()), Some(&input), wait)?)?;
        }
        "look" => {
            let of = first.unwrap_or("live");
            let picture = app()?.picture(of, line.size.unwrap_or(1600), line.angle)?;
            let file = line.out.unwrap_or_else(|| std::env::temp_dir().join(format!("stopenmotion-{of}.jpg")));
            if file.as_os_str() == "-" {
                let _ = std::io::stdout().write_all(&picture.data);
            } else {
                std::fs::write(&file, &picture.data).map_err(|e| Trouble::Failed(format!("{}: {e}", file.display())))?;
                print(&format!("{}\n", file.display()));
            }
        }
        _ => return Err(End::Wrong(format!("Unknown command {command}"))),
    }
    Ok(())
}

/// Shows how it went, and what that means for the exit status.
fn finish(answer: Value) -> Result<(), End> {
    show(&answer);
    if answer["ok"] != true {
        eprintln!("{}", remote::errors(&answer));
        return Err(End::Told(1));
    }
    if answer["settled"] == false && answer["summary"]["jobs"].as_array().is_some_and(|j| !j.is_empty()) {
        eprintln!("Still at work. To wait for it: stopenmotion wait");
        return Err(End::Told(4));
    }
    Ok(())
}

fn actions(words: &str) -> Result<(), End> {
    if words.is_empty() {
        let mut group = "";
        for entry in catalog::all() {
            if entry.group != group {
                print(&format!("{}{}\n", if group.is_empty() { "" } else { "\n" }, entry.group));
                group = entry.group;
            }
            print(&format!("  {:<24} {}\n", entry.name, entry.brief()));
        }
        return Ok(());
    }
    if let Some(entry) = catalog::find(words) {
        print(&format!("{}\n\n{}\n\n", entry.signature(), entry.description));
        for example in &entry.examples {
            print(&format!("stopenmotion do '{example}'\n"));
        }
        print("\n");
        show(&entry.schema);
        return Ok(());
    }
    let found = catalog::search(words);
    if found.is_empty() {
        return Err(Trouble::Failed(format!("No action is about {words:?}. All of them: stopenmotion actions")).into());
    }
    for entry in found {
        print(&format!("{}\n    {}\n", entry.signature(), entry.description.replace('\n', "\n    ")));
    }
    Ok(())
}

/// JSON from the line, from standard input or from a file: one value, a list, or one after the other.
fn read_json(from: &str) -> Result<Vec<Value>, End> {
    let text = match from.strip_prefix('@') {
        _ if from == "-" => {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).map_err(|e| End::Wrong(e.to_string()))?;
            text
        }
        Some(file) => std::fs::read_to_string(file).map_err(|e| End::Wrong(format!("{file}: {e}")))?,
        None => from.to_owned(),
    };
    let values: Result<Vec<Value>, _> = serde_json::Deserializer::from_str(&text).into_iter().collect();
    let values = values.map_err(|e| End::Wrong(format!("Not JSON: {e}")))?;
    Ok(values.into_iter().flat_map(|v| if let Value::Array(items) = v { items } else { vec![v] }).collect())
}

fn read_actions(rest: &[String]) -> Result<Vec<Value>, End> {
    let first = rest.first().ok_or(End::Wrong("Do what? All actions: stopenmotion actions".into()))?;
    if first == "-" || first.starts_with(['{', '[', '@']) {
        return read_json(first);
    }
    let mut action = Map::from_iter([("type".to_owned(), json!(first))]);
    for field in &rest[1..] {
        let (name, text) = field.split_once('=').ok_or(End::Wrong(format!("{field}: fields are given as name=value")))?;
        let is_text = catalog::find(first).is_some_and(|e| e.is_text(name));
        let value = match serde_json::from_str(text) {
            Ok(value @ (Value::Null | Value::String(_))) => value,
            Ok(value) if !is_text => value,
            _ => text.into(),
        };
        // encoding.codec=h265 is a field within a field.
        let (last, outer) = name.split('.').collect::<Vec<_>>().split_last().map(|(l, o)| (l.to_string(), o.iter().map(|s| s.to_string()).collect::<Vec<_>>())).unwrap_or_default();
        let mut at = &mut action;
        for part in outer {
            let inner = at.entry(part).or_insert_with(|| json!({}));
            at = inner.as_object_mut().ok_or(End::Wrong(format!("{name}: that is given twice")))?;
        }
        at.insert(last, value);
    }
    Ok(vec![action.into()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &[&str]) -> Vec<Value> {
        read_actions(&line.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap_or_else(|_| panic!("{line:?}"))
    }

    #[test]
    fn actions_are_read_from_the_line() {
        assert_eq!(read(&["export", "format=mp4", "out=a b.mp4", "encoding.codec=h265", "encoding.crf=20", "range=[0,9]", "sound=true"]),
            [json!({ "type": "export", "format": "mp4", "out": "a b.mp4", "encoding": { "codec": "h265", "crf": 20 }, "range": [0, 9], "sound": true })]);
        // A name that looks like a number, and nothing.
        assert_eq!(read(&["rename", "name=2001"]), [json!({ "type": "rename", "name": "2001" })]);
        assert_eq!(read(&["select_camera", "id=null"]), [json!({ "type": "select_camera", "id": null })]);
        assert_eq!(read(&["{\"type\":\"undo\"}\n{\"type\":\"redo\"}"]).len(), 2);
        assert_eq!(read(&["[{\"type\":\"undo\"},{\"type\":\"redo\"}]"]).len(), 2);
        assert!(read_actions(&["rename".into(), "Fox".into()]).is_err());
        assert!(run(["--headless".into()].into_iter()).is_none() && run(["/a/project".into()].into_iter()).is_none());
    }
}
