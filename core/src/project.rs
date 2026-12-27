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

/// Opacity profile for onion skinning, nearest frame first.
/// Returns `[(distance, alpha); backward + forward]` ordered by distance.
pub fn onion_layers(config: &OnionSkinConfig) -> Vec<(i32, f32)> {
    let mut layers = Vec::new();
    for d in 1..=config.frames_backward.max(config.frames_forward) {
        if (d as i32) <= config.frames_backward as i32 {
            layers.push((-(d as i32), onion_alpha(config, d)));
        }
        if (d as i32) <= config.frames_forward as i32 {
            layers.push((d as i32, onion_alpha(config, d)));
        }
    }
    layers
}

/// Speed profile used to distribute the perpendicular tick marks along a
/// guide curve. Tick spacing encodes motion speed: a linear path gets evenly
/// spaced ticks; easing functions compress/expand spacing along the curve.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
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
            name: name.to_string(),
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

    /// Save `project.json` into the project directory.
    pub fn save(&self) -> crate::Result<()> {
        let path = self.project_dir.join("project.json");
        let json = serde_json::to_string_pretty(self)?;
        fs::write(path, json)?;
        Ok(())
    }

    /// Load a project from its directory.
    pub fn load(dir: &Path) -> crate::Result<Project> {
        let path = dir.join("project.json");
        let json = fs::read_to_string(&path)?;
        let project: Project = serde_json::from_str(&json)?;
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
    /// (copied into `frames/` with the sequential name).
    pub fn import_frame(&mut self, source: &Path) -> crate::Result<PathBuf> {
        let ext = source
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png")
            .to_lowercase();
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
        fs::remove_file(&self.frames[index])?;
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
                // The file may already be gone (replay of an externally
                // modified directory); a missing file is not an error here.
                match fs::remove_file(&self.frames[index]) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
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
        Ok(project)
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