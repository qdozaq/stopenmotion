//! Project model: the single source of truth for application state.
//!
//! A project is a directory on disk (`<dir>/project.json` + `<dir>/frames/`).
//! All state is serde-serializable and can be reconstructed by replaying the
//! event log (see `events::EventLog` and [`Project::apply`]).

use crate::events::{Event, EventLog};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// How many frames backward/forward are overlaid ("onion skinned") and how
/// their opacity decays with distance from the current frame.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OnionSkinConfig {
    pub enabled: bool,
    pub frames_backward: u32,
    pub frames_forward: u32,
    /// Opacity of the frame nearest to the cursor (0.0..=1.0).
    pub base_opacity: f32,
    /// Per-step opacity multiplier (0.0..=1.0). Each further frame away is
    /// multiplied by this value, producing the falloff.
    pub falloff: f32,
}

impl Default for OnionSkinConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            frames_backward: 1,
            frames_forward: 1,
            base_opacity: 0.5,
            falloff: 0.5,
        }
    }
}

/// Opacity of an onion-skin layer `distance` frames away from the cursor.
pub fn onion_alpha(config: &OnionSkinConfig, distance: u32) -> f32 {
    if !config.enabled {
        return 0.0;
    }
    let a = config.base_opacity * config.falloff.powi(distance as i32);
    a.clamp(0.0, 1.0)
}

/// Speed profile used to distribute the perpendicular tick marks along a
/// guide curve. Tick spacing encodes motion speed: a linear path gets evenly
/// spaced ticks; easing functions compress/expand spacing along the curve.
///
/// Wire format: `"linear" | "quadratic" | "cubic" | {"power": k}`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SpacingFn {
    /// Equal spacing between ticks.
    Linear,
    /// Ease-in (slow start).
    Quadratic,
    /// Ease-in-out (slow start and end).
    Cubic,
    /// User-defined: `t = u.powf(k)` where `u` is uniform 0..=1.
    /// k < 1 => fast start, k > 1 => slow start.
    Power(f32),
}

impl Default for SpacingFn {
    fn default() -> Self {
        SpacingFn::Linear
    }
}

/// A motion-reference curve: cubic bezier with two endpoints and handles,
/// plus a speed profile for tick distribution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GuideLine {
    pub p0: [f32; 2],
    pub c0: [f32; 2],
    pub c1: [f32; 2],
    pub p1: [f32; 2],
    pub spacing: SpacingFn,
    /// Number of perpendicular tick marks along the curve.
    pub tick_count: usize,
}

/// An imported video/image-sequence overlay used as a motion guide.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VideoOverlay {
    /// Absolute path to the video file.
    pub path: PathBuf,
    /// Position on screen (normalized 0..1 of canvas).
    pub x: f32,
    pub y: f32,
    /// Independent x/y scale (1.0 = native size relative to canvas).
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotation_deg: f32,
    pub opacity: f32,
    /// Which project frame the overlay playback starts at.
    pub start_frame: u32,
    /// Source-fps -> project-fps time mapping. 1.0 = play at source speed;
    /// 2.0 = overlay advances twice as fast per project frame, etc.
    pub fps_mapping: f32,
}

impl Default for VideoOverlay {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            x: 0.5,
            y: 0.5,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_deg: 0.0,
            opacity: 0.5,
            start_frame: 0,
            fps_mapping: 1.0,
        }
    }
}

/// Reduce `name` to a filename-safe slug: keep alphanumerics, `-`, and `_`,
/// map spaces to `_`, and drop everything else (path separators, `.`, control
/// characters). Falls back to `"untitled"` when nothing survives.
///
/// Used for project names, which are joined into output paths (export
/// filenames), so path-escaping segments like `..` or `/` must never survive.
pub fn filename_slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        match ch {
            c if c.is_alphanumeric() || c == '-' || c == '_' => out.push(c),
            ' ' => out.push('_'),
            _ => {}
        }
    }
    if out.is_empty() {
        out.push_str("untitled");
    }
    out
}

/// True when `path` resolves inside `frames_dir`. Prefers canonicalization
/// (symlink-safe); falls back to a lexical prefix check rejecting `..`
/// components when either path cannot be canonicalized, so containment is
/// still enforced for entries that cannot be stat-ed.
fn is_frame_contained(path: &Path, frames_dir: &Path) -> bool {
    match (path.canonicalize(), frames_dir.canonicalize()) {
        (Ok(p), Ok(d)) => p.starts_with(&d),
        _ => {
            path.starts_with(frames_dir)
                && !path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
        }
    }
}

/// The full project state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub fps: u32,
    /// Directory containing `project.json` and `frames/`.
    pub project_dir: PathBuf,
    /// Frame files, in order. Always stored inside `frames/` with sequential
    /// zero-padded names (`00000.jpg`, `00001.jpg`, ...).
    pub frames: Vec<PathBuf>,
    /// Current frame cursor.
    #[serde(default)]
    pub cursor: usize,
    pub onion_skin: OnionSkinConfig,
    pub guides: Vec<GuideLine>,
    pub overlays: Vec<VideoOverlay>,
}

impl Project {
    /// Create a new project on disk (creates `project_dir/frames/`).
    pub fn new(name: &str, dir: &Path, fps: u32) -> crate::Result<Project> {
        let frames_dir = dir.join("frames");
        fs::create_dir_all(&frames_dir)?;
        Ok(Self {
            name: filename_slug(name),
            fps: fps.clamp(1, 120),
            project_dir: dir.to_path_buf(),
            frames: Vec::new(),
            cursor: 0,
            onion_skin: OnionSkinConfig::default(),
            guides: Vec::new(),
            overlays: Vec::new(),
        })
    }

    pub fn frames_dir(&self) -> PathBuf {
        self.project_dir.join("frames")
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub fn current_frame(&self) -> Option<&Path> {
        self.frames.get(self.cursor).map(|v| v.as_path())
    }

    /// Save `project.json` into the project directory. Compact JSON: this
    /// file is rewritten on every mutation and human formatting is not a
    /// contract.
    pub fn save(&self) -> crate::Result<()> {
        let path = self.project_dir.join("project.json");
        let json = serde_json::to_string(self)?;
        fs::write(path, json)?;
        Ok(())
    }

    /// Load a project from its directory. Frame paths are filtered to those
    /// contained in `frames/` (a hostile project.json must not be able to
    /// point at, or later delete, arbitrary files).
    pub fn load(dir: &Path) -> crate::Result<Project> {
        let path = dir.join("project.json");
        let json = fs::read_to_string(&path)?;
        let mut project: Project = serde_json::from_str(&json)?;
        filter_frames_to_dir(&mut project);
        Ok(project)
    }

    /// Store a captured JPEG as the next frame. Returns the frame path.
    pub fn store_frame(&mut self, jpeg: &[u8]) -> crate::Result<PathBuf> {
        let index = self.frames.len();
        let path = self.frames_dir().join(format!("{index:05}.jpg"));
        fs::write(&path, jpeg)?;
        self.frames.push(path.clone());
        Ok(path)
    }

    /// Import an existing image file into the project as the next frame
    /// (copied into `frames/` with the sequential name). Only image
    /// extensions are accepted; anything else is rejected with an error
    /// naming the file.
    pub fn import_frame(&mut self, source: &Path) -> crate::Result<PathBuf> {
        const IMAGE_EXTS: [&str; 8] = ["jpg", "jpeg", "png", "tiff", "tif", "bmp", "webp", "gif"];
        let ext = match source
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())
        {
            Some(e) if IMAGE_EXTS.contains(&e.as_str()) => e,
            _ => {
                return Err(crate::Error::Other(format!(
                    "unsupported frame file: {} (allowed extensions: {})",
                    source.display(),
                    IMAGE_EXTS.join(", ")
                )))
            }
        };
        let index = self.frames.len();
        let path = self.frames_dir().join(format!("{index:05}.{ext}"));
        fs::copy(source, &path)?;
        self.frames.push(path.clone());
        Ok(path)
    }

    /// Remove the frame at `index`, clamping the cursor.
    pub fn remove_frame(&mut self, index: usize) -> crate::Result<()> {
        if index >= self.frames.len() {
            return Err(crate::Error::IndexOutOfRange { index });
        }
        // Never delete files outside `frames/`, even if state says so.
        if is_frame_contained(&self.frames[index], &self.frames_dir()) {
            fs::remove_file(&self.frames[index])?;
        }
        self.frames.remove(index);
        if self.cursor >= self.frames.len() && !self.frames.is_empty() {
            self.cursor = self.frames.len() - 1;
        } else if self.frames.is_empty() {
            self.cursor = 0;
        }
        Ok(())
    }

    /// Move the cursor by `delta`, clamped to the frame range.
    pub fn step(&mut self, delta: i32) {
        if self.frames.is_empty() {
            self.cursor = 0;
            return;
        }
        let next = self.cursor as i64 + delta as i64;
        self.cursor = next.clamp(0, self.frames.len() as i64 - 1) as usize;
    }

    pub fn set_cursor(&mut self, index: usize) {
        self.cursor = index.min(self.frames.len().saturating_sub(1));
    }

    /// Apply a domain event, mutating state accordingly.
    ///
    /// This is the single mutation path: live use and replay both go through
    /// it, so replayed state always equals live state. `ExportStarted` and
    /// `ExportFinished` are log-only and mutate nothing.
    pub fn apply(&mut self, event: Event) -> crate::Result<()> {
        match event {
            Event::ProjectCreated { name, dir, fps } => {
                self.name = name;
                self.project_dir = dir;
                self.fps = fps;
            }
            Event::FrameCaptured { path } => {
                // The file already exists on disk; only state changes.
                self.frames.push(path);
            }
            Event::FramesImported { paths } => {
                self.frames.extend(paths);
            }
            Event::FrameRemoved { index } => {
                if index >= self.frames.len() {
                    return Err(crate::Error::IndexOutOfRange { index });
                }
                // Only ever delete files inside `frames/`: a hostile or
                // corrupted project state must not delete arbitrary files.
                let path = self.frames[index].clone();
                if is_frame_contained(&path, &self.frames_dir()) {
                    // The file may already be gone (replay of an externally
                    // modified directory); a missing file is not an error here.
                    match fs::remove_file(&path) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                self.frames.remove(index);
                if self.frames.is_empty() {
                    self.cursor = 0;
                } else if self.cursor >= self.frames.len() {
                    self.cursor = self.frames.len() - 1;
                }
            }
            Event::CursorMoved { cursor } => {
                self.set_cursor(cursor);
            }
            Event::FpsChanged { fps } => {
                self.fps = fps;
            }
            Event::OnionSkinChanged { config } => {
                self.onion_skin = config;
            }
            Event::GuideAdded { guide } => {
                self.guides.push(guide);
            }
            Event::GuideRemoved { index } => {
                if index >= self.guides.len() {
                    return Err(crate::Error::IndexOutOfRange { index });
                }
                self.guides.remove(index);
            }
            Event::GuideChanged { index, guide } => {
                if index >= self.guides.len() {
                    return Err(crate::Error::IndexOutOfRange { index });
                }
                self.guides[index] = guide;
            }
            Event::OverlayAdded { overlay } => {
                self.overlays.push(overlay);
            }
            Event::OverlayRemoved { index } => {
                if index >= self.overlays.len() {
                    return Err(crate::Error::IndexOutOfRange { index });
                }
                self.overlays.remove(index);
            }
            Event::OverlayChanged { index, overlay } => {
                if index >= self.overlays.len() {
                    return Err(crate::Error::IndexOutOfRange { index });
                }
                self.overlays[index] = overlay;
            }
            Event::ExportStarted { .. } | Event::ExportFinished { .. } => {}
        }
        Ok(())
    }

    /// Reconstruct a project by replaying events from the JSONL log at
    /// `log_path`. The first event must be `ProjectCreated`; no disk side
    /// effects occur beyond reading the log.
    pub fn replay(log_path: &Path) -> crate::Result<Project> {
        let events = EventLog::at(log_path.to_path_buf()).read_all()?;
        match events.first() {
            Some(Event::ProjectCreated { .. }) => {}
            Some(_) => {
                return Err(crate::Error::Other(
                    "event log must start with a ProjectCreated event".to_string(),
                ))
            }
            None => {
                return Err(crate::Error::Other(
                    "event log is empty: expected a ProjectCreated event".to_string(),
                ))
            }
        }
        let mut project = Project {
            name: String::new(),
            fps: 0,
            project_dir: PathBuf::new(),
            frames: Vec::new(),
            cursor: 0,
            onion_skin: OnionSkinConfig::default(),
            guides: Vec::new(),
            overlays: Vec::new(),
        };
        for event in events {
            project.apply(event)?;
        }
        filter_frames_to_dir(&mut project);
        Ok(project)
    }
}

/// Drop frame entries that do not resolve inside `frames/` (hostile or stale
/// project.json / event-log entries), warning on each dropped path, and clamp
/// the cursor to the surviving frames.
fn filter_frames_to_dir(project: &mut Project) {
    let frames_dir = project.frames_dir();
    let canonical_frames = match frames_dir.canonicalize() {
        Ok(d) => d,
        Err(_) => {
            // No frames dir on disk: no entry can be verified as contained.
            if !project.frames.is_empty() {
                eprintln!(
                    "warning: dropping {} frame path(s): frames dir {:?} is unavailable",
                    project.frames.len(),
                    frames_dir
                );
            }
            project.frames.clear();
            project.cursor = 0;
            return;
        }
    };
    project.frames.retain(|path| {
        // Relative paths in a hostile file resolve against the project dir.
        let resolved = if path.is_relative() {
            project.project_dir.join(path)
        } else {
            path.clone()
        };
        let contained = resolved
            .canonicalize()
            .map(|c| c.starts_with(&canonical_frames))
            .unwrap_or(false);
        if !contained {
            eprintln!("warning: dropping frame path outside frames dir: {}", resolved.display());
        }
        contained
    });
    if project.cursor >= project.frames.len() {
        project.cursor = project.frames.len().saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_project_creates_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("proj");
        let p = Project::new("test", &dir, 12).unwrap();
        assert!(dir.join("frames").is_dir());
        assert_eq!(p.fps, 12);
    }

    #[test]
    fn store_and_save_load_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("proj");
        let mut p = Project::new("test", &dir, 12).unwrap();
        p.store_frame(&[0xff, 0xd8, 0xff]).unwrap();
        p.save().unwrap();
        let q = Project::load(&dir).unwrap();
        assert_eq!(q.frames.len(), 1);
        assert_eq!(q.name, "test");
    }

    #[test]
    fn step_clamps_cursor() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = Project::new("t", &tmp.path().join("p"), 12).unwrap();
        p.store_frame(b"a").unwrap();
        p.store_frame(b"b").unwrap();
        p.step(-5);
        assert_eq!(p.cursor, 0);
        p.step(5);
        assert_eq!(p.cursor, 1);
    }

    #[test]
    fn new_project_sanitizes_name_to_slug() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Project::new("My Shot!!", &tmp.path().join("p"), 12).unwrap();
        assert_eq!(p.name, "My_Shot");
        let p = Project::new("../../../../etc/passwd", &tmp.path().join("p2"), 12).unwrap();
        assert!(!p.name.contains('/') && !p.name.contains('.') && !p.name.contains(".."));
        let p = Project::new("...", &tmp.path().join("p3"), 12).unwrap();
        assert_eq!(p.name, "untitled");
        let p = Project::new("", &tmp.path().join("p4"), 12).unwrap();
        assert_eq!(p.name, "untitled");
    }

    #[test]
    fn filename_slug_keeps_safe_chars() {
        assert_eq!(filename_slug("a-b_c 1"), "a-b_c_1");
        assert_eq!(filename_slug("a/../b\\c.txt"), "abctxt");
        assert_eq!(filename_slug(""), "untitled");
        assert_eq!(filename_slug(".."), "untitled");
    }

    #[test]
    fn load_drops_frame_paths_outside_frames_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("proj");
        let mut p = Project::new("t", &dir, 12).unwrap();
        p.store_frame(b"a").unwrap(); // contained, exists on disk
        // A real file outside frames/ that a hostile project.json lists.
        let outsider = tmp.path().join("evil.jpg");
        fs::write(&outsider, b"x").unwrap();
        p.frames.push(outsider.clone());
        p.save().unwrap();
        // Tamper: ensure the saved json lists both frames.
        let q = Project::load(&dir).unwrap();
        assert_eq!(q.frames.len(), 1, "outside frame path must be dropped");
        assert!(q.frames[0].starts_with(p.frames_dir()));
        assert!(outsider.exists(), "load must not touch the outsider file");
    }

    #[test]
    fn frame_removed_skips_delete_outside_frames_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("proj");
        let mut p = Project::new("t", &dir, 12).unwrap();
        let outsider = tmp.path().join("victim.jpg");
        fs::write(&outsider, b"x").unwrap();
        p.frames.push(outsider.clone());
        p.apply(Event::FrameRemoved { index: 0 }).unwrap();
        assert!(p.frames.is_empty(), "entry is removed from state");
        assert!(outsider.exists(), "file outside frames_dir must not be deleted");
    }

    #[test]
    fn import_frame_rejects_non_image_extensions() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("notes.txt");
        fs::write(&src, b"hello").unwrap();
        let mut p = Project::new("t", &tmp.path().join("p"), 12).unwrap();
        let err = p.import_frame(&src).unwrap_err();
        match err {
            crate::Error::Other(msg) => {
                assert!(msg.contains("notes.txt"), "error must name the file: {msg}")
            }
            other => panic!("expected Other error, got {other:?}"),
        }
        let src = tmp.path().join("clip.mp4");
        fs::write(&src, b"x").unwrap();
        assert!(p.import_frame(&src).is_err());
        // Allowed extensions still work.
        let src = tmp.path().join("pic.PNG");
        fs::write(&src, b"x").unwrap();
        let path = p.import_frame(&src).unwrap();
        assert_eq!(path.extension().unwrap(), "png");
        assert!(p.frames_dir().join("00000.png").is_file());
    }

    #[test]
    fn onion_alpha_decays() {
        let cfg = OnionSkinConfig::default();
        assert_eq!(onion_alpha(&cfg, 0), 0.5);
        assert!((onion_alpha(&cfg, 1) - 0.25).abs() < 1e-6);
        let off = OnionSkinConfig {
            enabled: false,
            ..Default::default()
        };
        assert_eq!(onion_alpha(&off, 1), 0.0);
    }
}