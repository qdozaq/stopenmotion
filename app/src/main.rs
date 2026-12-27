#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Tauri v2 backend for stopenmotion.
//!
//! Thin command layer over `stopenmotion-core`: every command locks the
//! in-memory [`Project`], mutates it, appends the corresponding domain
//! event(s) to the project's JSONL log, saves `project.json`, and returns
//! the updated project to the frontend.

use base64::Engine as _;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use stopenmotion_core::capture::{CameraBackend, CameraInfo, MockBackend, NativeBackend};
use stopenmotion_core::events::{Event, EventLog};
use stopenmotion_core::export::{self, ExportFormat, ExportOptions};
use stopenmotion_core::guides::{self, Tick};
use stopenmotion_core::project::{GuideLine, OnionSkinConfig, Project, VideoOverlay};

/// Shared application state managed by Tauri.
struct AppState {
    /// The currently open project, if any.
    project: Mutex<Option<Project>>,
    /// Index of the camera selected in the UI (default 0).
    selected: Mutex<Option<usize>>,
    /// Camera backend. Native by default; falls back to [`MockBackend`] on
    /// capture failure so the app keeps working on headless machines.
    backend: Mutex<Box<dyn CameraBackend>>,
}

/// Lock the project state, mapping poisoning to a frontend-visible error.
fn lock_project<'a>(
    state: &'a tauri::State<'a, AppState>,
) -> Result<std::sync::MutexGuard<'a, Option<Project>>, String> {
    state
        .project
        .lock()
        .map_err(|_| "internal error: project state lock poisoned".to_string())
}

/// Lock → mutate → append event(s) → save → clone → return.
///
/// The closure performs the domain mutation and returns the events to append
/// to the log (empty is allowed).
fn mutate<F>(state: &tauri::State<'_, AppState>, f: F) -> Result<Project, String>
where
    F: FnOnce(&mut Project) -> Result<Vec<Event>, stopenmotion_core::Error>,
{
    let mut guard = lock_project(state)?;
    let project = guard
        .as_mut()
        .ok_or_else(|| "no project open".to_string())?;
    let events = f(project).map_err(|e| e.to_string())?;
    let log = EventLog::open(&project.project_dir);
    for event in &events {
        log.append(event)
            .map_err(|e| format!("event log append failed: {e}"))?;
    }
    project.save().map_err(|e| format!("save failed: {e}"))?;
    Ok(project.clone())
}

/// Capture one JPEG frame from camera `index_override` (or the currently
/// selected camera, or camera 0), falling back to the mock backend once if
/// native capture fails.
fn capture_jpeg(
    state: &tauri::State<'_, AppState>,
    index_override: Option<usize>,
) -> Result<Vec<u8>, String> {
    let index = index_override
        .or_else(|| {
            state
                .selected
                .lock()
                .ok()
                .and_then(|sel| *sel)
        })
        .unwrap_or(0);
    let mut backend = state
        .backend
        .lock()
        .map_err(|_| "internal error: camera backend lock poisoned".to_string())?;
    match backend.capture(index) {
        Ok(image) => Ok(image.jpeg),
        Err(e) => {
            eprintln!("camera {index} capture failed ({e}); falling back to MockBackend");
            *backend = Box::new(MockBackend::default());
            backend
                .capture(index)
                .map(|image| image.jpeg)
                .map_err(|e| format!("camera capture failed: {e}"))
        }
    }
}

// ---------------------------------------------------------------------------
// Project lifecycle commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn new_project(
    state: tauri::State<'_, AppState>,
    name: String,
    dir: Option<String>,
    fps: u32,
) -> Result<Project, String> {
    // The UI sends `dir: null` when the user left the field blank; fall back
    // to a per-project directory under the system temp dir so headless flows
    // still work.
    let dir = dir.filter(|d| !d.trim().is_empty()).map(PathBuf::from).unwrap_or_else(|| {
        let fallback = std::env::temp_dir().join("stopenmotion").join(&name);
        eprintln!("new_project: no directory given; using fallback {:?}", fallback);
        fallback
    });
    let project = Project::new(&name, &dir, fps).map_err(|e| e.to_string())?;
    let created = Event::ProjectCreated {
        name: project.name.clone(),
        dir: project.project_dir.clone(),
        fps: project.fps,
    };
    EventLog::open(&dir)
        .append(&created)
        .map_err(|e| format!("event log append failed: {e}"))?;
    project.save().map_err(|e| format!("save failed: {e}"))?;
    let mut guard = lock_project(&state)?;
    *guard = Some(project.clone());
    Ok(project)
}

#[tauri::command]
fn open_project(state: tauri::State<'_, AppState>, dir: String) -> Result<Project, String> {
    let project = Project::load(Path::new(&dir)).map_err(|e| e.to_string())?;
    let mut guard = lock_project(&state)?;
    *guard = Some(project.clone());
    Ok(project)
}

#[tauri::command]
fn save_project(state: tauri::State<'_, AppState>) -> Result<Project, String> {
    let mut guard = lock_project(&state)?;
    let project = guard
        .as_mut()
        .ok_or_else(|| "no project open".to_string())?;
    project.save().map_err(|e| format!("save failed: {e}"))?;
    Ok(project.clone())
}

#[tauri::command]
fn get_state(state: tauri::State<'_, AppState>) -> Result<Project, String> {
    let guard = lock_project(&state)?;
    guard
        .as_ref()
        .cloned()
        .ok_or_else(|| "no project open".to_string())
}

// ---------------------------------------------------------------------------
// Capture / camera commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn capture_frame(state: tauri::State<'_, AppState>) -> Result<Project, String> {
    let jpeg = capture_jpeg(&state, None)?;
    mutate(&state, move |project| {
        let path = project.store_frame(&jpeg)?;
        Ok(vec![Event::FrameCaptured { path }])
    })
}

#[tauri::command]
fn list_cameras(state: tauri::State<'_, AppState>) -> Vec<CameraInfo> {
    let backend = match state.backend.lock() {
        Ok(b) => b,
        Err(_) => return Vec::new(),
    };
    match backend.list() {
        Ok(cameras) => cameras,
        Err(e) => {
            eprintln!("list_cameras failed: {e}");
            Vec::new()
        }
    }
}

#[tauri::command]
fn select_camera(state: tauri::State<'_, AppState>, index: usize) -> Result<Project, String> {
    *state
        .selected
        .lock()
        .map_err(|_| "internal error: camera selection lock poisoned".to_string())? = Some(index);
    let guard = lock_project(&state)?;
    guard
        .as_ref()
        .cloned()
        .ok_or_else(|| "no project open".to_string())
}

#[tauri::command]
fn import_frames(state: tauri::State<'_, AppState>, paths: Vec<String>) -> Result<Project, String> {
    mutate(&state, move |project| {
        let mut imported = Vec::with_capacity(paths.len());
        for path in &paths {
            imported.push(project.import_frame(Path::new(path))?);
        }
        Ok(vec![Event::FramesImported { paths: imported }])
    })
}

#[tauri::command]
fn remove_frame(state: tauri::State<'_, AppState>, index: usize) -> Result<Project, String> {
    mutate(&state, move |project| {
        project.remove_frame(index)?;
        Ok(vec![Event::FrameRemoved { index }])
    })
}

#[tauri::command]
fn set_cursor(state: tauri::State<'_, AppState>, index: usize) -> Result<Project, String> {
    mutate(&state, move |project| {
        project.set_cursor(index);
        Ok(vec![Event::CursorMoved {
            cursor: project.cursor,
        }])
    })
}

#[tauri::command]
fn step_frame(state: tauri::State<'_, AppState>, delta: i32) -> Result<Project, String> {
    mutate(&state, move |project| {
        project.step(delta);
        Ok(vec![Event::CursorMoved {
            cursor: project.cursor,
        }])
    })
}

#[tauri::command]
fn set_fps(state: tauri::State<'_, AppState>, fps: u32) -> Result<Project, String> {
    mutate(&state, move |project| {
        project.fps = fps.clamp(1, 120);
        let fps = project.fps;
        Ok(vec![Event::FpsChanged { fps }])
    })
}

#[tauri::command]
fn set_onion_skin(
    state: tauri::State<'_, AppState>,
    config: OnionSkinConfig,
) -> Result<Project, String> {
    mutate(&state, move |project| {
        project.onion_skin = config.clone();
        Ok(vec![Event::OnionSkinChanged { config }])
    })
}

// ---------------------------------------------------------------------------
// Guide commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn add_guide(state: tauri::State<'_, AppState>, guide: GuideLine) -> Result<Project, String> {
    mutate(&state, move |project| {
        project.guides.push(guide.clone());
        Ok(vec![Event::GuideAdded { guide }])
    })
}

#[tauri::command]
fn remove_guide(state: tauri::State<'_, AppState>, index: usize) -> Result<Project, String> {
    mutate(&state, move |project| {
        if index >= project.guides.len() {
            return Err(stopenmotion_core::Error::IndexOutOfRange { index });
        }
        project.guides.remove(index);
        Ok(vec![Event::GuideRemoved { index }])
    })
}

#[tauri::command]
fn update_guide(
    state: tauri::State<'_, AppState>,
    index: usize,
    guide: GuideLine,
) -> Result<Project, String> {
    mutate(&state, move |project| {
        if index >= project.guides.len() {
            return Err(stopenmotion_core::Error::IndexOutOfRange { index });
        }
        project.guides[index] = guide.clone();
        Ok(vec![Event::GuideChanged { index, guide }])
    })
}

/// Tick marks for a guide curve. No event, no save: pure computation.
#[tauri::command]
fn guide_ticks(state: tauri::State<'_, AppState>, index: usize) -> Result<Vec<Tick>, String> {
    let guard = lock_project(&state)?;
    let project = guard
        .as_ref()
        .ok_or_else(|| "no project open".to_string())?;
    let guide = project
        .guides
        .get(index)
        .ok_or_else(|| format!("guide index {index} out of range"))?;
    Ok(guides::guide_ticks(guide))
}

// ---------------------------------------------------------------------------
// Overlay commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn add_overlay(
    state: tauri::State<'_, AppState>,
    overlay: VideoOverlay,
) -> Result<Project, String> {
    mutate(&state, move |project| {
        project.overlays.push(overlay.clone());
        Ok(vec![Event::OverlayAdded { overlay }])
    })
}

#[tauri::command]
fn update_overlay(
    state: tauri::State<'_, AppState>,
    index: usize,
    overlay: VideoOverlay,
) -> Result<Project, String> {
    mutate(&state, move |project| {
        if index >= project.overlays.len() {
            return Err(stopenmotion_core::Error::IndexOutOfRange { index });
        }
        project.overlays[index] = overlay.clone();
        Ok(vec![Event::OverlayChanged { index, overlay }])
    })
}

#[tauri::command]
fn remove_overlay(state: tauri::State<'_, AppState>, index: usize) -> Result<Project, String> {
    mutate(&state, move |project| {
        if index >= project.overlays.len() {
            return Err(stopenmotion_core::Error::IndexOutOfRange { index });
        }
        project.overlays.remove(index);
        Ok(vec![Event::OverlayRemoved { index }])
    })
}

// ---------------------------------------------------------------------------
// Export / download / events / preview commands
// ---------------------------------------------------------------------------

/// Frame range as sent by the UI: `{ start, end }` or `null`.
#[derive(Debug, Deserialize)]
struct ExportRangeArg {
    start: usize,
    end: usize,
}

#[tauri::command]
async fn export(
    state: tauri::State<'_, AppState>,
    format: String,
    range: Option<ExportRangeArg>,
    fps: u32,
    out_dir: Option<String>,
) -> Result<serde_json::Value, String> {
    let format: ExportFormat =
        serde_json::from_str(&format).map_err(|e| format!("invalid format {format:?}: {e}"))?;
    let out_dir = out_dir.map(PathBuf::from);
    let (project, frame_range, target) = {
        let mut guard = lock_project(&state)?;
        let project = guard
            .as_mut()
            .ok_or_else(|| "no project open".to_string())?;
        let target = out_dir
            .clone()
            .unwrap_or_else(|| project.project_dir.join("exports"))
            .display()
            .to_string();
        let frame_range = range.map(|r| (r.start, r.end));
        EventLog::open(&project.project_dir)
            .append(&Event::ExportStarted {
                target: target.clone(),
                range: frame_range,
            })
            .map_err(|e| format!("event log append failed: {e}"))?;
        (project.clone(), frame_range, target)
    };
    let opts = ExportOptions {
        format,
        range: frame_range,
        fps,
        ffmpeg: None,
        out_dir,
    };
    let report = tauri::async_runtime::spawn_blocking(move || export::export(&project, &opts))
        .await
        .map_err(|e| format!("export task failed: {e}"))?;
    let ok = report.is_ok();
    {
        let guard = lock_project(&state)?;
        if let Some(project) = guard.as_ref() {
            EventLog::open(&project.project_dir)
                .append(&Event::ExportFinished {
                    target: target.clone(),
                    ok,
                })
                .map_err(|e| format!("event log append failed: {e}"))?;
        }
    }
    let report = report.map_err(|e| e.to_string())?;
    serde_json::to_value(report).map_err(|e| e.to_string())
}

#[tauri::command]
fn download_youtube(state: tauri::State<'_, AppState>, url: String) -> Result<String, String> {
    // Download into `<project_dir>/overlays/`, or the temp dir if no project
    // is open yet.
    let dir = {
        let guard = lock_project(&state)?;
        guard
            .as_ref()
            .map(|p| p.project_dir.join("overlays"))
            .unwrap_or_else(|| std::env::temp_dir())
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("create download dir failed: {e}"))?;
    let output = Command::new("yt-dlp")
        .arg("-P")
        .arg(&dir)
        .arg("--no-playlist")
        .arg("-o")
        .arg("%(title).60s.%(ext)s")
        .arg(&url)
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "yt-dlp not found; install yt-dlp and ensure it is on PATH".to_string()
            } else {
                format!("failed to run yt-dlp: {e}")
            }
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("yt-dlp failed: {}", stderr.trim()));
    }
    // Find the newest .mp4 in the download dir (yt-dlp may merge formats).
    let newest = std::fs::read_dir(&dir)
        .map_err(|e| format!("read download dir failed: {e}"))?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("mp4"))
                .unwrap_or(false)
        })
        .filter_map(|entry| {
            let modified = entry.metadata().ok().and_then(|m| m.modified().ok());
            modified.map(|m| (m, entry.path()))
        })
        .max_by_key(|(m, _)| *m)
        .map(|(_, path)| path)
        .ok_or_else(|| {
            "yt-dlp finished but no .mp4 was found in the download directory".to_string()
        })?;
    let absolute = std::fs::canonicalize(&newest).unwrap_or(newest);
    Ok(absolute.display().to_string())
}

#[tauri::command]
fn get_events(state: tauri::State<'_, AppState>) -> Result<Vec<Event>, String> {
    let guard = lock_project(&state)?;
    match guard.as_ref() {
        Some(project) => EventLog::open(&project.project_dir)
            .read_all()
            .map_err(|e| e.to_string()),
        None => Ok(Vec::new()),
    }
}

#[tauri::command]
fn preview_frame(state: tauri::State<'_, AppState>, camera: Option<usize>) -> Result<String, String> {
    let jpeg = capture_jpeg(&state, camera)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(jpeg))
}

fn main() {
    let state = AppState {
        project: Mutex::new(None),
        selected: Mutex::new(Some(0)),
        backend: Mutex::new(Box::new(NativeBackend)),
    };
    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            new_project,
            open_project,
            save_project,
            get_state,
            capture_frame,
            list_cameras,
            select_camera,
            import_frames,
            remove_frame,
            set_cursor,
            step_frame,
            set_fps,
            set_onion_skin,
            add_guide,
            remove_guide,
            update_guide,
            guide_ticks,
            add_overlay,
            update_overlay,
            remove_overlay,
            export,
            download_youtube,
            get_events,
            preview_frame,
        ])
        .run(tauri::generate_context!())
        .expect("error while running stopenmotion");
}