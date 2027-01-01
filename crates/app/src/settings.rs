//! What is remembered between runs, and where files live.

use serde::{Deserialize, Serialize};
use crate::action::Brush;
use crate::panels::{Layout, Panels};
use crate::shortcuts::{Command, Shortcuts};
use std::path::{Path, PathBuf};
use stopenmotion_core::store::{create_private_dir, write_private};
use stopenmotion_core::{Onion, Project};

/// What new films begin with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub fps: f64,
    pub per_picture: usize,
    pub shape: Option<[u32; 2]>,
    pub onion: Onion,
}

impl Start {
    pub fn like(p: &Project) -> Start {
        Start { fps: p.fps, per_picture: p.per_picture, shape: p.shape, onion: p.onion }
    }
    pub fn film(&self, name: String) -> Project {
        let Start { fps, per_picture, shape, onion } = *self;
        let mut film = Project { name, fps, per_picture, shape, onion, ..Default::default() };
        film.sanitize();
        film
    }
    /// Such as "24 fps, each picture for 2 frames, 9:16".
    pub fn describe(&self) -> String {
        let mut text = format!("{} fps", self.fps);
        if self.per_picture > 1 {
            text += &format!(", on {}s", self.per_picture);
        }
        if let Some([w, h]) = self.shape.map(stopenmotion_core::project::ratio) {
            text += &format!(", {w}:{h}");
        }
        text
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Keys that were changed.
    pub shortcuts: Shortcuts,
    pub camera: Option<String>,
    /// Their addresses, with any passwords in them.
    pub network_cameras: Vec<String>,
    /// Id of the model that finds the words in sounds; "none" to not look for them.
    pub speech_model: String,
    /// Projects opened lately, newest first.
    pub recent: Vec<PathBuf>,
    /// Click when a picture is taken, and beep when it was not.
    pub click: bool,
    /// Say when the camera has moved, the light has changed or a hand was in a picture.
    pub watch: bool,
    /// Seconds between pictures that the timer takes.
    pub timer: f64,
    /// What to say to take a picture, where that is turned on.
    pub voice_word: String,
    /// Only a few large buttons, for small children and for strangers at a table.
    pub simple: bool,
    /// What a new film is like; None = as the app comes.
    pub start: Option<Start>,
    /// How large text and buttons are; 1 = as designed.
    pub scale: f32,
    pub inspector: bool,
    /// Where the panels are.
    #[serde(deserialize_with = "crate::panels::lenient")]
    pub panels: Panels,
    /// Layouts saved by name, and which one was chosen last; None = the one the app comes with.
    #[serde(deserialize_with = "crate::panels::lenient")]
    pub layouts: Vec<Layout>,
    pub layout: Option<String>,
    /// Sections of stacked panels that are closed, by the names in `ui::SECTIONS`.
    pub collapsed: std::collections::BTreeSet<String>,
    /// How exports are compressed, where that was changed.
    pub encoding: std::collections::BTreeMap<stopenmotion_media::Format, stopenmotion_media::encoding::Encoding>,
    pub timeline_zoom: f32,
    /// What drawings are made with.
    #[serde(deserialize_with = "crate::panels::lenient")]
    pub brush: Brush,
    /// Whether to look for new versions of the app now and then.
    pub updates: bool,
    /// Whether agents and scripts may use the app, through a socket that only this user can open.
    pub agents: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            shortcuts: Default::default(),
            camera: None,
            network_cameras: Vec::new(),
            speech_model: stopenmotion_speech::models()[0].id.into(),
            recent: Vec::new(),
            click: true,
            watch: true,
            timer: 10.0,
            voice_word: "capture".into(),
            simple: false,
            start: None,
            scale: 1.0,
            inspector: true,
            collapsed: Default::default(),
            encoding: Default::default(),
            timeline_zoom: 108.0,
            brush: Brush::default(),
            agents: true,
            updates: true,
            panels: Default::default(),
            layouts: Vec::new(),
            layout: None,
        }
    }
}

impl Settings {
    pub fn encoding(&self, format: stopenmotion_media::Format) -> stopenmotion_media::encoding::Encoding {
        self.encoding.get(&format).cloned().unwrap_or_default()
    }

    /// Settings that cannot be read are not worth refusing to start over.
    pub fn load(dir: &Path) -> Settings {
        let text = std::fs::read_to_string(dir.join("settings.json")).unwrap_or_default();
        let mut settings: Settings = serde_json::from_str(&text).unwrap_or_default();
        // From before the panels could be moved.
        let old: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        if let (None, Some(height)) = (old.get("panels"), old["layers_height"].as_f64()) {
            let _ = settings.panels.size(None, &[], &[480.0, 176.0 + height as f32]);
        }
        // From before there were others that could be changed.
        if let (None, Some(Ok(key))) = (old.get("shortcuts"), old["capture_key"].as_str().map(str::parse)) {
            let _ = settings.shortcuts.set(Command::Capture, vec![key], true);
        }
        let known = |id: &str| id == "none" || stopenmotion_speech::models().iter().any(|m| m.id == id);
        if !known(&settings.speech_model) {
            settings.speech_model = Settings::default().speech_model;
        }
        settings.scale = if settings.scale.is_finite() { settings.scale.clamp(0.8, 2.0) } else { 1.0 };
        settings.timer = if settings.timer.is_finite() { settings.timer.clamp(1.0, 86_400.0) } else { 10.0 };
        settings.timeline_zoom = settings.timeline_zoom.clamp(6.0, 240.0);
        settings.brush.sanitize();
        settings.panels.sanitize();
        settings.layouts.iter_mut().for_each(|l| l.panels.sanitize());
        settings
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        // It has addresses of cameras with their passwords.
        create_private_dir(dir)?;
        write_private(&dir.join("settings.json"), &serde_json::to_vec_pretty(self)?)
    }

    pub fn remember(&mut self, project: &Path) {
        self.recent.retain(|p| p != project);
        self.recent.insert(0, project.to_owned());
        self.recent.truncate(8);
    }
}

#[derive(Debug, Clone)]
pub struct Places {
    /// Settings and logs.
    pub data: PathBuf,
    /// Where new projects go.
    pub projects: PathBuf,
}

impl Places {
    pub fn standard() -> Places {
        let home = home();
        let mac = cfg!(target_os = "macos");
        Places {
            data: match std::env::var_os("XDG_DATA_HOME") {
                _ if mac => home.join("Library/Application Support/stopenmotion"),
                Some(dir) => PathBuf::from(dir).join("stopenmotion"),
                None if cfg!(windows) => std::env::var_os("APPDATA").map_or_else(|| home.join("AppData/Roaming"), PathBuf::from).join("stopenmotion"),
                None => home.join(".local/share/stopenmotion"),
            },
            projects: home.join(if mac { "Movies" } else { "Videos" }).join("stopenmotion"),
        }
    }

    /// Everything in one folder, away from the user's own projects.
    pub fn inside(dir: &Path) -> Places {
        Places { data: dir.join("data"), projects: dir.join("projects") }
    }
}

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(std::env::temp_dir)
}
