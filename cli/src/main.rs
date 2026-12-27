//! Headless driver for stopenmotion.
//!
//! Every subcommand mutates the project through the same event-sourced API
//! the UI uses, so any state can be reproduced from the JSONL event log:
//!
//! ```text
//! smotion new <dir> --name NAME --fps 12
//! smotion open <dir>
//! smotion capture <dir> [--camera INDEX]        # append a frame (mock camera if no native)
//! smotion import <dir> <paths...>                # import image files as frames
//! smotion state <dir>                            # print project JSON
//! smotion events <dir> [--tail N]                # print event log
//! smotion replay <dir>                           # rebuild state from events, print JSON
//! smotion export <dir> --format mp4|jpg|png|tiff [--range A-B] [--fps N] [--out DIR]
//! smotion tick <dir> --cursor N                   # move cursor
//! ```

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use stopenmotion_core::capture::{CameraBackend, MockBackend};
use stopenmotion_core::events::EventLog;
use stopenmotion_core::export::{self, ExportFormat, ExportOptions};
use stopenmotion_core::project::Project;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> stopenmotion_core::Result<()> {
    let Some(cmd) = args.first() else {
        eprint_usage();
        return Ok(());
    };
    let rest = &args[1..];
    match cmd.as_str() {
        "new" => cmd_new(rest),
        "open" => cmd_open(rest),
        "capture" => cmd_capture(rest),
        "import" => cmd_import(rest),
        "state" => cmd_state(rest),
        "events" => cmd_events(rest),
        "replay" => cmd_replay(rest),
        "export" => cmd_export(rest),
        "tick" => cmd_tick(rest),
        "help" | "--help" | "-h" => {
            eprint_usage();
            Ok(())
        }
        other => {
            eprintln!("unknown command: {other}");
            eprint_usage();
            Ok(())
        }
    }
}

fn eprint_usage() {
    eprintln!(
        "usage: smotion <new|open|capture|import|state|events|replay|export|tick> [args]\n\
         run `smotion help` for details (see cli/src/main.rs header)"
    );
}

/// Parse `--flag value` pairs; returns (positionals, flags).
fn parse_flags(args: &[String]) -> (Vec<String>, Vec<(String, String)>) {
    let mut pos = Vec::new();
    let mut flags = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i].starts_with("--") {
            let key = args[i].trim_start_matches('-').to_string();
            if let Some((_, v)) = args[i].split_once('=') {
                flags.push((key, v.to_string()));
                i += 1;
            } else if i + 1 < args.len() {
                flags.push((key, args[i + 1].clone()));
                i += 2;
            } else {
                flags.push((key, String::new()));
                i += 1;
            }
        } else {
            pos.push(args[i].clone());
            i += 1;
        }
    }
    (pos, flags)
}

fn flag<'a>(flags: &'a [(String, String)], name: &str) -> Option<&'a str> {
    flags
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn cmd_new(args: &[String]) -> stopenmotion_core::Result<()> {
    let (pos, flags) = parse_flags(args);
    let dir = pos
        .first()
        .cloned()
        .ok_or_else(|| stopenmotion_core::Error::Other("new: <dir> required".into()))?;
    let name = flag(&flags, "name").unwrap_or("untitled").to_string();
    let fps: u32 = flag(&flags, "fps").and_then(|v| v.parse().ok()).unwrap_or(12);
    let project = Project::new(&name, Path::new(&dir), fps)?;
    let log = EventLog::open(&project.project_dir);
    log.append(&stopenmotion_core::events::Event::ProjectCreated {
        name: name.clone(),
        dir: project.project_dir.clone(),
        fps,
    })?;
    project.save()?;
    println!("{}", serde_json::to_string_pretty(&project)?);
    Ok(())
}

fn open_project(dir: &str) -> stopenmotion_core::Result<Project> {
    Project::load(Path::new(dir))
}

fn cmd_open(args: &[String]) -> stopenmotion_core::Result<()> {
    let (pos, _) = parse_flags(args);
    let dir = pos
        .first()
        .cloned()
        .ok_or_else(|| stopenmotion_core::Error::Other("open: <dir> required".into()))?;
    let project = open_project(&dir)?;
    println!("{}", serde_json::to_string_pretty(&project)?);
    Ok(())
}

fn cmd_capture(args: &[String]) -> stopenmotion_core::Result<()> {
    let (pos, flags) = parse_flags(args);
    let dir = pos
        .first()
        .cloned()
        .ok_or_else(|| stopenmotion_core::Error::Other("capture: <dir> required".into()))?;
    let mut project = open_project(&dir)?;
    let log = EventLog::open(&project.project_dir);

    // Use the native backend when a camera index is explicitly requested or
    // when native is available; fall back to the mock so headless/CI flows
    // (and agent simulation) always work.
    let camera: Option<usize> = flag(&flags, "camera").and_then(|v| v.parse().ok());
    let jpeg = match camera {
        Some(_) => {
            let backend = stopenmotion_core::capture::NativeBackend::default();
            backend.capture(camera.unwrap_or(0))?.jpeg
        }
        None => {
            let mock = MockBackend::default();
            mock.capture(0)?.jpeg
        }
    };
    project.store_frame(&jpeg)?;
    let path = project.frames.last().cloned().unwrap();
    log.append(&stopenmotion_core::events::Event::FrameCaptured { path })?;
    project.save()?;
    println!("{}", serde_json::to_string_pretty(&project)?);
    Ok(())
}

fn cmd_import(args: &[String]) -> stopenmotion_core::Result<()> {
    let (pos, _) = parse_flags(args);
    let dir = pos
        .first()
        .cloned()
        .ok_or_else(|| stopenmotion_core::Error::Other("import: <dir> required".into()))?;
    let mut project = open_project(&dir)?;
    let log = EventLog::open(&project.project_dir);
    let mut paths = Vec::new();
    for src in &pos[1..] {
        let p = project.import_frame(Path::new(src))?;
        paths.push(p);
    }
    if !paths.is_empty() {
        log.append(&stopenmotion_core::events::Event::FramesImported {
            paths: paths.clone(),
        })?;
        project.save()?;
    }
    println!("{}", serde_json::to_string_pretty(&project)?);
    Ok(())
}

fn cmd_state(args: &[String]) -> stopenmotion_core::Result<()> {
    let (pos, _) = parse_flags(args);
    let dir = pos
        .first()
        .cloned()
        .ok_or_else(|| stopenmotion_core::Error::Other("state: <dir> required".into()))?;
    let project = open_project(&dir)?;
    println!("{}", serde_json::to_string_pretty(&project)?);
    Ok(())
}

fn cmd_events(args: &[String]) -> stopenmotion_core::Result<()> {
    let (pos, flags) = parse_flags(args);
    let dir = pos
        .first()
        .cloned()
        .ok_or_else(|| stopenmotion_core::Error::Other("events: <dir> required".into()))?;
    let log = EventLog::open(Path::new(&dir));
    let events = log.read_all()?;
    let tail: Option<usize> = flag(&flags, "tail").and_then(|v| v.parse().ok());
    let events = match tail {
        Some(n) => events.iter().rev().take(n).rev().cloned().collect::<Vec<_>>(),
        None => events,
    };
    for e in events {
        println!("{}", serde_json::to_string(&e)?);
    }
    Ok(())
}

fn cmd_replay(args: &[String]) -> stopenmotion_core::Result<()> {
    let (pos, _) = parse_flags(args);
    let dir = pos
        .first()
        .cloned()
        .ok_or_else(|| stopenmotion_core::Error::Other("replay: <dir> required".into()))?;
    let log_path = PathBuf::from(dir).join("events.jsonl");
    let project = Project::replay(&log_path)?;
    println!("{}", serde_json::to_string_pretty(&project)?);
    Ok(())
}

fn cmd_tick(args: &[String]) -> stopenmotion_core::Result<()> {
    let (pos, flags) = parse_flags(args);
    let dir = pos
        .first()
        .cloned()
        .ok_or_else(|| stopenmotion_core::Error::Other("tick: <dir> required".into()))?;
    let mut project = open_project(&dir)?;
    let log = EventLog::open(&project.project_dir);
    if let Some(cursor) = flag(&flags, "cursor").and_then(|v| v.parse().ok()) {
        project.set_cursor(cursor);
        log.append(&stopenmotion_core::events::Event::CursorMoved { cursor })?;
    }
    if let Some(delta) = flag(&flags, "step").and_then(|v| v.parse().ok()) {
        project.step(delta);
        log.append(&stopenmotion_core::events::Event::CursorMoved {
            cursor: project.cursor,
        })?;
    }
    project.save()?;
    println!("{}", serde_json::to_string_pretty(&project)?);
    Ok(())
}

fn cmd_export(args: &[String]) -> stopenmotion_core::Result<()> {
    let (pos, flags) = parse_flags(args);
    let dir = pos
        .first()
        .cloned()
        .ok_or_else(|| stopenmotion_core::Error::Other("export: <dir> required".into()))?;
    let project = open_project(&dir)?;
    let log = EventLog::open(&project.project_dir);
    let format = match flag(&flags, "format").unwrap_or("mp4") {
        "mp4" => ExportFormat::Mp4,
        "mov" => ExportFormat::Mov,
        "jpg" | "jpeg" => ExportFormat::Jpeg,
        "png" => ExportFormat::Png,
        "tiff" => ExportFormat::Tiff,
        other => {
            return Err(stopenmotion_core::Error::Other(format!(
                "unknown format: {other}"
            )))
        }
    };
    let range = flag(&flags, "range")
        .and_then(|v| v.split_once('-'))
        .and_then(|(a, b)| {
            Some((
                a.trim().parse().ok()?,
                b.trim().parse().ok()?,
            ))
        });
    let fps: u32 = flag(&flags, "fps").and_then(|v| v.parse().ok()).unwrap_or(0);
    let out_dir = flag(&flags, "out").map(PathBuf::from);
    let opts = ExportOptions {
        format,
        range,
        fps,
        ffmpeg: None,
        out_dir,
    };
    let target = format.ext().to_string();
    log.append(&stopenmotion_core::events::Event::ExportStarted {
        target: target.clone(),
        range,
    })?;
    match export::export(&project, &opts) {
        Ok(report) => {
            log.append(&stopenmotion_core::events::Event::ExportFinished {
                target,
                ok: true,
            })?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        Err(e) => {
            // Always close the ExportStarted pair so the event log is never
            // left with an orphaned start event.
            log.append(&stopenmotion_core::events::Event::ExportFinished {
                target,
                ok: false,
            })?;
            Err(e)
        }
    }
}
