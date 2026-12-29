//! What is remembered between runs, and where files live.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use stopenmotion_core::store::write_atomic;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// An egui key name such as "Space" or "F5".
    pub capture_key: String,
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
    /// How large text and buttons are; 1 = as designed.
    pub scale: f32,
    pub inspector: bool,
    pub timeline_zoom: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            capture_key: "Space".into(),
            camera: None,
            network_cameras: Vec::new(),
            speech_model: stopenmotion_speech::models()[0].id.into(),
            recent: Vec::new(),
            click: true,
            watch: true,
            timer: 10.0,
            scale: 1.0,
            inspector: true,
            timeline_zoom: 108.0,
        }
    }
}

impl Settings {
    /// Settings that cannot be read are not worth refusing to start over.
    pub fn load(dir: &Path) -> Settings {
        let text = std::fs::read_to_string(dir.join("settings.json")).unwrap_or_default();
        let mut settings: Settings = serde_json::from_str(&text).unwrap_or_default();
        let known = |id: &str| id == "none" || stopenmotion_speech::models().iter().any(|m| m.id == id);
        if !known(&settings.speech_model) {
            settings.speech_model = Settings::default().speech_model;
        }
        settings.scale = if settings.scale.is_finite() { settings.scale.clamp(0.8, 2.0) } else { 1.0 };
        settings.timer = if settings.timer.is_finite() { settings.timer.clamp(1.0, 86_400.0) } else { 10.0 };
        settings.timeline_zoom = settings.timeline_zoom.clamp(6.0, 240.0);
        settings
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        write_atomic(&dir.join("settings.json"), &serde_json::to_vec_pretty(self)?)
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
