#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Tauri v2 backend for stopenmotion.
//!
//! Thin command layer over `stopenmotion-core`: every command locks the
//! in-memory [`Project`], mutates it, appends the corresponding domain
//! event(s) to the project's JSONL log, saves `project.json`, and returns
//! the updated project to the frontend.

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use stopenmotion_core::capture::{CameraBackend, CameraInfo, MockBackend, NativeBackend};
use stopenmotion_core::events::{Event, EventLog};
use stopenmotion_core::export::{self, ExportFormat, ExportOptions};
use stopenmotion_core::guides::{self, Tick};
use stopenmotion_core::project::{GuideLine, OnionSkinConfig, Project, VideoOverlay};

/// Shared application state managed by Tauri.
struct AppState {
    /// The currently open project, if any.
    project: Mutex<Option<Project>>,
    /// Directory of the pre-project "capture session" project, if any.
    /// A session is a real [`Project`] living in a temp dir; when this is
    /// `Some`, the project in `project` IS the session project.
    session: Mutex<Option<PathBuf>>,
    /// Index of the camera selected in the UI (default 0).
    selected: Arc<Mutex<Option<usize>>>,
    /// Camera backend. Native by default; a single mock frame is used for a
    /// capture when the native backend fails, so headless machines keep
    /// working without replacing the live backend.
    backend: Arc<Mutex<Box<dyn CameraBackend>>>,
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
    // Rollback snapshot: if the log append or save below fails, live state
    // must not diverge from the event log / project.json.
    let backup = project.clone();
    let events = f(project).map_err(|e| e.to_string())?;
    let log = EventLog::open(&project.project_dir);
    for event in &events {
        if let Err(e) = log.append(event) {
            *project = backup;
            return Err(format!("event log append failed: {e}"));
        }
    }
    if let Err(e) = project.save() {
        *project = backup;
        return Err(format!("save failed: {e}"));
    }
    Ok(project.clone())
}

/// Directory of the capture-session project (frames captured before any
/// real project exists live here until saved or discarded).
fn session_dir() -> PathBuf {
    std::env::temp_dir().join("stopenmotion").join("session")
}

/// Create the capture-session project if no session is active. Clears a
/// stale session dir from a prior run (frames, event log, project.json)
/// so old captures never mix into the new session.
fn ensure_session_project(state: &tauri::State<'_, AppState>) -> Result<(), String> {
    let dir = session_dir();
    if dir.exists() {
        eprintln!("capture session: clearing stale session dir {dir:?}");
        std::fs::remove_dir_all(&dir)
            .map_err(|e| format!("clearing stale session dir failed: {e}"))?;
    }
    let project = Project::new("session", &dir, 12).map_err(|e| e.to_string())?;
    let mut project_guard = lock_project(state)?;
    let mut session_guard = state
        .session
        .lock()
        .map_err(|_| "internal error: session lock poisoned".to_string())?;
    *project_guard = Some(project);
    *session_guard = Some(dir);
    Ok(())
}

/// Capture one JPEG frame from camera `index_override` (or the currently
/// selected camera, or camera 0). If native capture fails, one frame is
/// captured from a fresh [`MockBackend`] for this call only; the live
/// backend is never replaced.
fn capture_jpeg(
    selected: &Arc<Mutex<Option<usize>>>,
    backend: &Arc<Mutex<Box<dyn CameraBackend>>>,
    index_override: Option<usize>,
) -> Result<Vec<u8>, String> {
    let index = index_override
        .or_else(|| {
            selected
                .lock()
                .ok()
                .and_then(|sel| *sel)
        })
        .unwrap_or(0);
    let guard = backend
        .lock()
        .map_err(|_| "internal error: camera backend lock poisoned".to_string())?;
    match guard.capture(index) {
        Ok(image) => Ok(image.jpeg),
        Err(e) => {
            eprintln!("camera {index} capture failed ({e}); the frame returned below is SYNTHETIC (mock), not from a real camera");
            let mock = MockBackend::default();
            mock.capture(index)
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
        // Sanitize the name so it cannot escape the fallback root via `/`,
        // `\`, or `..` segments.
        let safe_name = name
            .replace('/', "_")
            .replace('\\', "_")
            .replace("..", "_");
        let fallback = std::env::temp_dir().join("stopenmotion").join(safe_name);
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
    // A freshly created/opened project is never a capture session.
    *state
        .session
        .lock()
        .map_err(|_| "internal error: session lock poisoned".to_string())? = None;
    Ok(project)
}

#[tauri::command]
fn open_project(state: tauri::State<'_, AppState>, dir: String) -> Result<Project, String> {
    let project = Project::load(Path::new(&dir)).map_err(|e| e.to_string())?;
    let mut guard = lock_project(&state)?;
    *guard = Some(project.clone());
    // Opening a project ends any capture session (the session marker is
    // cleared, but an orphaned session temp dir is intentionally left in
    // place to avoid data loss).
    *state
        .session
        .lock()
        .map_err(|_| "internal error: session lock poisoned".to_string())? = None;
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

/// Info about the active capture session, as sent to the UI.
#[derive(Serialize)]
struct SessionInfo {
    pub dir: String,
    pub frames: usize,
}

/// Whether a capture session is currently active.
fn session_active(state: &tauri::State<'_, AppState>) -> Result<bool, String> {
    Ok(state
        .session
        .lock()
        .map_err(|_| "internal error: session lock poisoned".to_string())?
        .is_some())
}

#[tauri::command]
fn capture_frame(state: tauri::State<'_, AppState>) -> Result<Project, String> {
    if !session_active(&state)? {
        // Without a session: capture into the open project when there is
        // one; otherwise start a capture session first.
        let project_open = lock_project(&state)?.is_some();
        if !project_open {
            ensure_session_project(&state)?;
        }
    }
    let jpeg = capture_jpeg(&state.selected, &state.backend, None)?;
    mutate(&state, move |project| {
        let path = project.store_frame(&jpeg)?;
        Ok(vec![Event::FrameCaptured { path }])
    })
}

#[tauri::command]
fn session_state(state: tauri::State<'_, AppState>) -> Result<Option<SessionInfo>, String> {
    let dir = state
        .session
        .lock()
        .map_err(|_| "internal error: session lock poisoned".to_string())?
        .clone();
    match dir {
        Some(dir) => {
            let frames = lock_project(&state)?.as_ref().map(|p| p.frame_count()).unwrap_or(0);
            Ok(Some(SessionInfo {
                dir: dir.display().to_string(),
                frames,
            }))
        }
        None => Ok(None),
    }
}

#[tauri::command]
fn save_session_as_project(
    state: tauri::State<'_, AppState>,
    name: String,
    dir: String,
    fps: u32,
) -> Result<Project, String> {
    let session_dir = state
        .session
        .lock()
        .map_err(|_| "internal error: session lock poisoned".to_string())?
        .clone()
        .ok_or_else(|| "no capture session".to_string())?;
    let session_project = {
        let guard = lock_project(&state)?;
        guard
            .as_ref()
            .ok_or_else(|| "no capture session".to_string())?
            .clone()
    };
    let mut project = Project::new(&name, Path::new(&dir), fps).map_err(|e| e.to_string())?;
    // Carry the session's frames over by re-encoding each stored JPEG into
    // the new project (store_frame renumbers sequentially).
    let mut events = vec![Event::ProjectCreated {
        name: project.name.clone(),
        dir: project.project_dir.clone(),
        fps: project.fps,
    }];
    for frame in &session_project.frames {
        let jpeg = std::fs::read(frame)
            .map_err(|e| format!("reading session frame {} failed: {e}", frame.display()))?;
        let path = project.store_frame(&jpeg).map_err(|e| e.to_string())?;
        events.push(Event::FrameCaptured { path });
    }
    // Carry guides/overlays/onion-skin config over. Overlay paths stay
    // absolute, so they keep pointing at the original video files.
    project.guides = session_project.guides.clone();
    project.overlays = session_project.overlays.clone();
    project.onion_skin = session_project.onion_skin.clone();
    for guide in &project.guides {
        events.push(Event::GuideAdded {
            guide: guide.clone(),
        });
    }
    for overlay in &project.overlays {
        events.push(Event::OverlayAdded {
            overlay: overlay.clone(),
        });
    }
    events.push(Event::OnionSkinChanged {
        config: project.onion_skin.clone(),
    });
    let log = EventLog::open(&project.project_dir);
    for event in &events {
        log.append(event)
            .map_err(|e| format!("event log append failed: {e}"))?;
    }
    project.save().map_err(|e| format!("save failed: {e}"))?;
    {
        let mut guard = lock_project(&state)?;
        *guard = Some(project.clone());
        *state
            .session
            .lock()
            .map_err(|_| "internal error: session lock poisoned".to_string())? = None;
    }
    // The session dir has served its purpose; a removal failure must not
    // fail the save (the new project is already complete on disk).
    if let Err(e) = std::fs::remove_dir_all(&session_dir) {
        eprintln!("save_session_as_project: removing session dir {session_dir:?} failed: {e}");
    }
    Ok(project)
}

#[tauri::command]
fn discard_session(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let dir = state
        .session
        .lock()
        .map_err(|_| "internal error: session lock poisoned".to_string())?
        .clone();
    if let Some(dir) = dir {
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            eprintln!("discard_session: removing session dir {dir:?} failed: {e}");
        }
    }
    *lock_project(&state)? = None;
    *state
        .session
        .lock()
        .map_err(|_| "internal error: session lock poisoned".to_string())? = None;
    Ok(())
}

#[tauri::command]
async fn pick_folder(app: tauri::AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    // The dialog API is callback/blocking-only; run the blocking picker off
    // the async IPC thread. None means the user cancelled or it failed.
    let path = tauri::async_runtime::spawn_blocking(move || app.dialog().file().blocking_pick_folder())
        .await
        .ok()
        .flatten();
    path.and_then(|p| p.into_path().ok()).map(|p| p.display().to_string())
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
fn select_camera(state: tauri::State<'_, AppState>, index: usize) -> Result<(), String> {
    *state
        .selected
        .lock()
        .map_err(|_| "internal error: camera selection lock poisoned".to_string())? = Some(index);
    Ok(())
}

/// Release any native camera state held by the backend (no-op for
/// stateless backends). Invoked by the UI when preview is toggled off.
#[tauri::command]
fn release_camera(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let backend = state
        .backend
        .lock()
        .map_err(|_| "internal error: camera backend lock poisoned".to_string())?;
    backend.release();
    Ok(())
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

/// Hostile or typo tick counts cause unbounded allocation in `guide_ticks`;
/// clamp before applying a guide from the frontend.
const MAX_TICK_COUNT: usize = 10_000;

/// Return `guide` with `tick_count` clamped to [`MAX_TICK_COUNT`].
fn clamp_guide_ticks(guide: GuideLine) -> GuideLine {
    GuideLine {
        tick_count: guide.tick_count.min(MAX_TICK_COUNT),
        ..guide
    }
}

#[tauri::command]
fn add_guide(state: tauri::State<'_, AppState>, guide: GuideLine) -> Result<Project, String> {
    mutate(&state, move |project| {
        let guide = clamp_guide_ticks(guide);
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
        project.guides[index] = clamp_guide_ticks(guide.clone());
        let guide = project.guides[index].clone();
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

/// Map a spawn failure of yt-dlp to a user-facing error string.
fn yt_dlp_spawn_error(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        "yt-dlp not found; install yt-dlp and ensure it is on PATH".to_string()
    } else {
        format!("failed to run yt-dlp: {e}")
    }
}

/// Last-resort fallback: newest .mp4 in the dedicated download dir.
fn newest_mp4_in(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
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
}

#[tauri::command]
fn download_youtube(url: String) -> Result<String, String> {
    // Always download into a dedicated dir under the system temp dir so
    // yt-dlp output never lands in the raw temp dir.
    let dir = std::env::temp_dir().join("stopenmotion").join("overlays");
    std::fs::create_dir_all(&dir).map_err(|e| format!("create download dir failed: {e}"))?;
    let dir_str = dir.display().to_string();
    // The URL is passed after "--" so a pasted value like "--exec=..." is
    // treated as a positional argument, never as a yt-dlp option.
    let mut output = Command::new("yt-dlp")
        .arg("-P")
        .arg(&dir_str)
        .arg("--no-playlist")
        .arg("--restrict-filenames")
        .arg("-o")
        .arg("%(title).60s.%(ext)s")
        .arg("--print")
        .arg("after_move:filepath")
        .arg("--")
        .arg(&url)
        .output()
        .map_err(yt_dlp_spawn_error)?;
    if !output.status.success() {
        // Older yt-dlp builds reject the after_move stage; retry with a plain
        // template. --no-simulate is required there because a bare --print
        // implies --simulate (no download would happen).
        output = Command::new("yt-dlp")
            .arg("-P")
            .arg(&dir_str)
            .arg("--no-playlist")
            .arg("--restrict-filenames")
            .arg("-o")
            .arg("%(title).60s.%(ext)s")
            .arg("--print")
            .arg("filepath")
            .arg("--no-simulate")
            .arg("--")
            .arg(&url)
            .output()
            .map_err(yt_dlp_spawn_error)?;
    }
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("yt-dlp failed: {}", stderr.trim()));
    }
    // The printed path is the exact downloaded file. Only fall back to a dir
    // scan when stdout did not yield a usable path.
    if let Some(path) = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        let absolute = std::fs::canonicalize(&path).unwrap_or(path);
        return Ok(absolute.display().to_string());
    }
    let newest = newest_mp4_in(&dir).ok_or_else(|| {
        "yt-dlp finished but no .mp4 was found in the download directory".to_string()
    })?;
    let absolute = std::fs::canonicalize(&newest).unwrap_or(newest);
    Ok(absolute.display().to_string())
}

#[tauri::command]
fn get_events(
    state: tauri::State<'_, AppState>,
    tail: Option<usize>,
) -> Result<Vec<Event>, String> {
    let guard = lock_project(&state)?;
    match guard.as_ref() {
        Some(project) => {
            let log = EventLog::open(&project.project_dir);
            match tail {
                Some(n) => log.read_tail(n).map_err(|e| e.to_string()),
                None => log.read_all().map_err(|e| e.to_string()),
            }
        }
        None => Ok(Vec::new()),
    }
}

#[tauri::command]
async fn preview_frame(state: tauri::State<'_, AppState>, camera: Option<usize>) -> Result<String, String> {
    // Camera open can take seconds; keep it off the IPC thread.
    let selected = state.selected.clone();
    let backend = state.backend.clone();
    let jpeg = tauri::async_runtime::spawn_blocking(move || {
        capture_jpeg(&selected, &backend, camera)
    })
    .await
    .map_err(|e| format!("preview task failed: {e}"))??;
    Ok(base64::engine::general_purpose::STANDARD.encode(jpeg))
}

fn main() {
    let state = AppState {
        project: Mutex::new(None),
        session: Mutex::new(None),
        selected: Arc::new(Mutex::new(Some(0))),
        backend: Arc::new(Mutex::new(Box::new(NativeBackend::default()))),
    };
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            new_project,
            open_project,
            save_project,
            get_state,
            capture_frame,
            session_state,
            save_session_as_project,
            discard_session,
            pick_folder,
            list_cameras,
            select_camera,
            release_camera,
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