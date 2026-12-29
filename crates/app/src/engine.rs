//! The app without its interface: owns the project, camera, jobs and history, and carries out
//! [`Action`]s. Lives on one thread; slow work goes to workers that report back in [`Engine::tick`].

use crate::action::{Action, Selected, Simulated, Tool, UiState};
use crate::files;
use crate::log::{EventLog, Level};
use crate::settings::{Places, Settings};
use crate::sim;
use crate::sound::{self, Sound, Word, Words};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use stopenmotion_camera::{self as camera, CameraInfo, Status, Stream};
use stopenmotion_core::project::{MAX_FPS, MIN_FPS, sanitize_guide, sanitize_overlay};
use stopenmotion_core::overlay::SOUND_UNITS;
use stopenmotion_core::{Frame, Guide, Kind, Overlay, Project, Slot, pt::pt, store};
use stopenmotion_media::{self as media, ExportSpec, Progress, Trim};
use stopenmotion_sound::{Clip, Player, Playing};
use stopenmotion_speech as speech;

pub type Wake = Arc<dyn Fn() + Send + Sync>;
type Outcome = Result<(), String>;

const UNDO_LIMIT: usize = 200;
/// Changes to one thing this close together undo as one.
const UNDO_MERGE: Duration = Duration::from_secs(1);
const SAVE_DELAY: Duration = Duration::from_millis(600);
const SOUND_LEAD: Duration = Duration::from_millis(130);
/// How long a picture may wait for the camera to deliver.
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(3);
/// Overlay clips are only looked at, so this is plenty and keeps them quick to load.
const OVERLAY_SIDE: u32 = 1280;

pub struct Options {
    pub places: Places,
    /// Overrides the remembered camera; "none" for no camera.
    pub camera: Option<String>,
    pub open: Option<PathBuf>,
    /// Make no sound.
    pub silent: bool,
}

/// The part of a project that undo covers.
#[derive(Clone, PartialEq)]
struct Edit {
    size: (u32, u32),
    fps: f64,
    frames: Vec<Frame>,
    live_at: usize,
    range: Option<[usize; 2]>,
    guides: Vec<Guide>,
    overlays: Vec<Overlay>,
}

struct Playback {
    since: Instant,
    from: usize,
    /// Go back to the camera afterwards.
    was_live: bool,
}

pub struct Job {
    pub id: u64,
    pub label: String,
    pub progress: Progress,
    epoch: u64,
    outlives_project: bool,
    copies_project: bool,
    /// The folder of the sound it looks for words in.
    words_in: Option<String>,
}

pub struct Notice {
    pub id: u64,
    pub level: Level,
    pub text: String,
    pub at: Instant,
    /// Something to show in the file manager.
    pub path: Option<PathBuf>,
}

enum Done {
    Frames(files::Imported),
    /// And whether to look for words in it.
    Overlay(Box<Overlay>, bool),
    Exported(PathBuf),
    /// Of the sound in this folder of the project.
    Words { dir: String, words: Words },
    /// The pictures are in the new folder, which this process has locked.
    Copied(PathBuf, Option<store::Lock>),
}

enum Message {
    Cameras(Vec<CameraInfo>),
    Captured { epoch: u64, result: Result<String, String> },
    Job { id: u64, result: Result<Done, String> },
    Measured { run: u64, file: String, level: Option<Arc<[f32]>> },
    Sound { epoch: u64, dir: String, sound: Result<Sound, String> },
}

/// What evening out brightness needs to know about the frames.
#[derive(Default)]
struct Evening {
    levels: files::Levels,
    /// Files being measured, by the run numbered `run`, which ends early when `stop` is set.
    measuring: HashSet<String>,
    run: u64,
    stop: Arc<AtomicBool>,
    /// By frame id, worked out for the files in `gains_for`.
    gains: HashMap<u64, f32>,
    gains_for: Option<Vec<String>>,
}

/// A sound clip as it is to be heard.
#[derive(Clone, PartialEq)]
struct Heard {
    dir: String,
    start: f64,
    end: f64,
    from: f64,
    loops: Option<(f64, f64)>,
    speed: f64,
    volume: f32,
}

#[derive(Clone, PartialEq)]
struct Mix {
    since: Instant,
    from: f64,
    span: (f64, f64),
    looped: bool,
    clips: Vec<Heard>,
}

impl Evening {
    fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Default::default();
        self.run += 1;
        self.measuring.clear();
    }
}

struct ToSave {
    epoch: u64,
    dir: PathBuf,
    frame: Arc<camera::Frame>,
}

pub struct Engine {
    pub project: Project,
    /// The project's folder. It may not exist yet: an empty new project leaves no trace.
    pub dir: PathBuf,
    /// Whether this project has been written to or read from its folder.
    on_disk: bool,
    lock: Option<store::Lock>,
    /// Changes whenever another project is loaded.
    pub epoch: u64,
    /// Playhead, in timeline slots.
    pub pos: usize,
    /// Frames picked in the timeline, both ends included.
    pub picked: Option<(usize, usize)>,
    pub selected: Selected,
    pub tool: Tool,
    pub ui: UiState,
    pub settings: Settings,
    pub places: Places,
    pub log: EventLog,
    pub notices: Vec<Notice>,
    pub jobs: Vec<Job>,

    pub cameras: Vec<CameraInfo>,
    pub camera: Option<String>,
    pub shutter_at: Option<Instant>,
    stream: Option<Stream>,
    camera_error: Option<String>,
    camera_status: Option<Status>,
    camera_chosen: bool,
    listing: bool,
    wanted: usize,
    wanted_since: Instant,
    saving: usize,
    last_seq: u64,

    /// While one frame is being taken again: where pictures go after that.
    live_after_retake: Option<usize>,
    evening: Evening,
    /// By folder. None while it loads or if it cannot be.
    sounds: HashMap<String, Option<Arc<Sound>>>,
    loading_sounds: usize,
    player: Player,
    /// What the player was last told.
    mix: Option<Mix>,
    /// The time stepped to since the last tick, to let hear what that frame sounds like.
    stepped: Option<usize>,
    sound_problem: Option<String>,
    playback: Option<Playback>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    undo_key: Option<(String, Instant)>,
    dirty: Option<Instant>,
    settings_dirty: Option<Instant>,
    simulated: bool,
    next_id: u64,
    wake: Wake,
    tx: Sender<Message>,
    rx: Receiver<Message>,
    to_save: Sender<ToSave>,
}

impl Engine {
    pub fn new(options: Options, wake: Wake) -> Engine {
        let Options { places, camera, open, silent } = options;
        let settings = Settings::load(&places.data);
        let (tx, rx) = channel();
        let to_save = start_saver(tx.clone(), wake.clone());
        let mut engine = Engine {
            project: Project::default(),
            dir: files::free_path(&places.projects, "Untitled"),
            on_disk: false,
            lock: None,
            epoch: 1,
            pos: 0,
            picked: None,
            selected: Selected::None,
            tool: Tool::Select,
            ui: UiState {
                inspector: settings.inspector,
                timeline_zoom: settings.timeline_zoom,
                ..Default::default()
            },
            log: EventLog::new(Some(&places.data.join("logs"))),
            notices: Vec::new(),
            jobs: Vec::new(),
            cameras: Vec::new(),
            camera: camera.or_else(|| settings.camera.clone()),
            shutter_at: None,
            stream: None,
            camera_error: None,
            camera_status: None,
            camera_chosen: false,
            listing: false,
            wanted: 0,
            wanted_since: Instant::now(),
            saving: 0,
            last_seq: 0,
            live_after_retake: None,
            evening: Evening::default(),
            sounds: HashMap::new(),
            loading_sounds: 0,
            player: Player::new(silent),
            mix: None,
            stepped: None,
            sound_problem: None,
            playback: None,
            undo: Vec::new(),
            redo: Vec::new(),
            undo_key: None,
            dirty: None,
            settings_dirty: None,
            simulated: false,
            next_id: 1,
            settings,
            places,
            wake,
            tx,
            rx,
            to_save,
        };
        engine.log.add(Level::Info, "app", "started", json!({ "version": env!("CARGO_PKG_VERSION") }));
        let last = engine.settings.recent.first().filter(|p| p.join(store::FILE).exists()).cloned();
        if let Some(path) = open.or(last) {
            let _ = engine.dispatch(Action::OpenProject { path });
        }
        engine.list_cameras();
        engine
    }

    // ---- Reading ----

    /// What to show. While playing never the camera, not even where its slot is played over.
    pub fn slot(&self) -> Slot {
        match self.project.slot(self.pos) {
            Slot::Live if self.playing() => Slot::Empty(self.project.live_at),
            slot => slot,
        }
    }
    /// Whether playback is of the pictures alone, as they would be exported.
    pub fn pictures_only(&self) -> bool {
        self.playing() && !self.project.play_all
    }
    pub fn playing(&self) -> bool {
        self.playback.is_some()
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn frame_path(&self, index: usize) -> Option<PathBuf> {
        Some(store::frames_dir(&self.dir).join(&self.project.frames.get(index)?.file))
    }
    /// What to multiply a frame's pixel values by when showing it.
    pub fn frame_gain(&self, index: usize) -> f32 {
        let frame = self.project.frames.get(index).filter(|_| self.project.even_brightness);
        frame.and_then(|f| self.evening.gains.get(&f.id)).copied().unwrap_or(1.0)
    }
    /// How many pictures still have to be measured to even out their brightness.
    pub fn measuring(&self) -> usize {
        self.evening.measuring.len()
    }
    pub fn sound(&self, clip: &Overlay) -> Option<&Arc<Sound>> {
        self.sounds.get(&clip.dir)?.as_ref()
    }
    pub fn models_dir(&self) -> PathBuf {
        self.places.data.join("models")
    }
    /// Whether the words of this clip's sound are being looked for.
    pub fn finding_words(&self, clip: &Overlay) -> bool {
        self.jobs.iter().any(|j| j.words_in.as_deref() == Some(&clip.dir))
    }
    pub fn overlay_path(&self, overlay: &Overlay, index: usize) -> PathBuf {
        store::overlays_dir(&self.dir).join(overlay.file(index))
    }
    pub fn live_frame(&self) -> Option<Arc<camera::Frame>> {
        match self.camera_status() {
            Some(Status::Failed(_)) => None,
            _ => self.stream.as_ref()?.latest(),
        }
    }
    /// None when the camera is off.
    pub fn camera_status(&self) -> Option<Status> {
        self.stream.as_ref().map(|s| match &self.camera_error {
            Some(message) => Status::Failed(message.clone()),
            None => s.status(),
        })
    }
    pub fn camera_name(&self) -> &str {
        let id = self.camera.as_deref();
        self.cameras.iter().find(|c| Some(c.id.as_str()) == id).map_or("No camera", |c| &c.name)
    }
    /// Pictures asked for but not yet in the timeline.
    pub fn captures_pending(&self) -> usize {
        self.wanted + self.saving
    }
    /// True when nothing is going on in the background.
    pub fn idle(&self) -> bool {
        self.jobs.is_empty() && self.captures_pending() == 0 && !self.listing && self.measuring() == 0 && !self.loading_sound()
    }
    /// How long until playback shows its next frame.
    pub fn next_frame_in(&self) -> Option<Duration> {
        let p = self.playback.as_ref()?;
        let gone = p.since.elapsed().as_secs_f64() * self.project.fps;
        Some(Duration::from_secs_f64((1.0 - gone.fract()) / self.project.fps))
    }

    pub fn state(&self) -> Value {
        let status = match self.camera_status() {
            None => json!("off"),
            Some(Status::Starting) => json!("starting"),
            Some(Status::Running) => json!("running"),
            Some(Status::Failed(e)) => json!({ "failed": e }),
        };
        json!({
            "dir": self.dir,
            "project": self.project,
            "playhead": { "pos": self.pos, "slot": self.slot() },
            "playing": self.playing(),
            "plays": self.project.play_span().map(|(a, b)| [a, b]),
            "picked": self.picked.map(|(a, b)| [a, b]),
            "selected": self.selected,
            "tool": self.tool,
            "ui": self.ui,
            "camera": {
                "id": self.camera,
                "name": self.camera_name(),
                "status": status,
                "size": self.live_frame().map(|f| [f.width, f.height]),
                "available": self.cameras.iter().map(|c| json!({ "id": c.id, "name": c.name })).collect::<Vec<_>>(),
            },
            "brightness_gains": self.project.even_brightness.then(|| {
                (0..self.project.frames.len()).map(|i| self.frame_gain(i)).collect::<Vec<_>>()
            }),
            "sounding": self.mix.as_ref().map(|m| m.clips.len()),
            "words": self.words_state(),
            "speech_models": speech::models().iter().map(|m| json!({
                "id": m.id, "name": m.name, "bytes": m.bytes,
                "here": speech::find(m.id, &self.models_dir()).is_some(),
            })).collect::<Vec<_>>(),
            "captures_pending": self.captures_pending(),
            "jobs": self.jobs.iter().map(|j| json!({ "id": j.id, "label": j.label, "progress": j.progress.get() })).collect::<Vec<_>>(),
            "notices": self.notices.iter().map(|n| json!({ "id": n.id, "level": n.level, "text": n.text })).collect::<Vec<_>>(),
            "can_undo": self.can_undo(),
            "can_redo": self.can_redo(),
            "unsaved": self.dirty.is_some(),
            "idle": self.idle(),
            "settings": self.settings,
            "log_file": self.log.path,
        })
    }

    // ---- Doing ----

    /// Carries out an action. A failure is logged and shown to the user as well as returned.
    pub fn dispatch(&mut self, action: Action) -> Outcome {
        let mut data = serde_json::to_value(&action).unwrap_or_default();
        let name = action.name();
        if let Some(fields) = data.as_object_mut() {
            fields.remove("type");
        }
        let data = if data.as_object().is_some_and(|o| o.is_empty()) { Value::Null } else { data };
        self.log.add(Level::Info, "action", &name, data);
        let result = self.apply(action);
        if let Err(e) = &result {
            self.notify(Level::Error, "action", format!("{name} failed"), e.clone(), None);
        }
        self.tidy();
        result
    }

    fn apply(&mut self, action: Action) -> Outcome {
        match action {
            Action::RefreshCameras => self.list_cameras(),
            Action::SelectCamera { id } => {
                self.settings.camera = Some(id.clone().unwrap_or_else(|| "none".into()));
                self.settings_dirty = Some(Instant::now());
                self.camera = id.filter(|id| id != "none");
                self.open_camera();
            }
            Action::Capture => return self.capture(),

            Action::Goto { pos } => self.go(pos),
            Action::GotoFrame { frame } => {
                if frame >= self.project.frames.len() {
                    return Err(format!("There is no frame {}", frame + 1));
                }
                self.go(self.project.pos_of(Slot::Frame(frame)));
            }
            Action::GotoLive => self.go(self.project.live_at),
            Action::Step { by } => self.go(self.pos.saturating_add_signed(by as isize)),
            Action::Play => return self.play(),
            Action::Stop => self.stop(),
            Action::TogglePlay if self.playing() => self.stop(),
            Action::TogglePlay => return self.play(),
            Action::SetFps { fps } => {
                if !fps.is_finite() || !(MIN_FPS..=MAX_FPS).contains(&fps) {
                    return Err(format!("The frame rate must be between {MIN_FPS} and {MAX_FPS}"));
                }
                if fps != self.project.fps {
                    self.edit("fps");
                    self.project.set_fps(fps);
                    self.go_on_from_here();
                }
            }
            Action::SetLoop { on } => {
                self.project.looped = on;
                self.changed();
            }
            Action::SetPlayAll { on } => {
                self.project.play_all = on;
                self.go_on_from_here();
                self.changed();
            }
            Action::SetRange { range } => {
                if let Some([a, b]) = range
                    && (a > b || b >= self.project.frames.len())
                {
                    return Err("The range must be within the frames".into());
                }
                self.edit("range");
                self.project.range = range;
            }

            Action::SelectFrames { range } => {
                self.halt();
                self.picked = range.map(|[a, b]| (a.min(b), a.max(b)));
            }
            Action::DeleteFrames { from, to } => {
                self.check_frames(from, to)?;
                let was = self.slot();
                self.edit("delete");
                self.project.remove(from, to);
                self.picked = None;
                self.pos = self.project.pos_of(match was {
                    Slot::Frame(i) if i > to => Slot::Frame(i - (to - from + 1)),
                    Slot::Frame(i) if i >= from => match self.project.frames.len() {
                        0 => Slot::Live,
                        n => Slot::Frame(from.min(n - 1)),
                    },
                    other => other,
                });
            }
            Action::DuplicateFrames { from, to } => {
                self.check_frames(from, to)?;
                self.edit("duplicate");
                let copies: Vec<String> =
                    self.project.frames[from..=to].iter().map(|f| f.file.clone()).collect();
                let n = self.project.insert(to + 1, copies);
                self.picked = None;
                self.pos = self.project.pos_of(Slot::Frame(to + n));
            }
            Action::MoveFrames { from, to, pos } => {
                self.check_frames(from, to)?;
                self.edit("move");
                if let Some(first) = self.project.move_frames(from, to, pos) {
                    self.picked = Some((first, first + to - from));
                    self.pos = self.project.pos_of(Slot::Frame(first));
                }
            }
            Action::RetakeFrame { frame } => {
                self.check_frames(frame, frame)?;
                self.edit("retake");
                // Taking the frame out and putting one in cancel out, so this still holds then.
                self.live_after_retake = Some(self.project.live_at);
                self.project.remove(frame, frame);
                self.project.live_at = frame;
                self.pos = frame;
                self.picked = None;
            }
            Action::SetLivePosition { at } => {
                self.edit("live");
                self.live_after_retake = None;
                self.project.live_at = at.min(self.project.frames.len());
                self.pos = self.project.live_at;
                self.picked = None;
            }
            Action::ImportFrames { paths } => {
                self.check_not_copying()?;
                let paths: Vec<PathBuf> = paths.iter().map(|p| files::expand(p)).collect();
                let dir = store::frames_dir(&self.make_dir()?);
                self.start_job("Importing pictures", false, move |progress| {
                    files::import_images(&paths, &dir, progress).map(Done::Frames)
                });
            }

            Action::SetOnion { onion } => {
                self.project.onion = onion;
                self.project.sanitize();
                self.changed();
            }
            Action::SetEvenBrightness { on } => {
                self.project.even_brightness = on;
                self.changed();
            }
            Action::ShowGuides { on } => {
                self.project.show_guides = on;
                self.changed();
            }
            Action::PutGuide { mut guide } => {
                sanitize_guide(&mut guide);
                if guide.id == 0 {
                    self.edit("new guide");
                    guide.id = self.project.new_id();
                    if guide.name.is_empty() {
                        guide.name = format!("Path {}", self.project.guides.len() + 1);
                    }
                    self.selected = Selected::Guide(guide.id);
                    self.project.show_guides = true;
                    self.project.guides.push(guide);
                } else {
                    let i = self.project.guides.iter().position(|g| g.id == guide.id);
                    let i = i.ok_or("There is no such guide")?;
                    if self.project.guides[i] != guide {
                        self.edit(&format!("guide {}", guide.id));
                        self.project.guides[i] = guide;
                    }
                }
            }
            Action::DeleteGuide { id } => {
                if self.project.guide(id).ok_or("There is no such guide")?.locked {
                    return Err("That path is locked. Unlock it first.".into());
                }
                self.edit("delete guide");
                self.project.guides.retain(|g| g.id != id);
            }
            Action::ShowOverlays { on } => {
                self.project.show_overlays = on;
                self.changed();
            }
            Action::ImportOverlay { source, sound, words, start, duration } => {
                return self.import_overlay(source, sound, words, Trim { start, duration });
            }
            Action::FindWords { id } => {
                let clip = self.project.overlay(id).filter(|o| o.is_sound());
                let dir = clip.ok_or("There is no such sound")?.dir.clone();
                return self.find_words(dir);
            }
            Action::SetSpeechModel { id } => {
                if id != "none" && !speech::models().iter().any(|m| m.id == id) {
                    return Err(format!("There is no speech model {id}"));
                }
                self.settings.speech_model = id;
                self.settings_dirty = Some(Instant::now());
            }
            Action::PutOverlay { mut overlay } => {
                sanitize_overlay(&mut overlay);
                let i = self.project.overlays.iter().position(|o| o.id == overlay.id);
                let i = i.ok_or("There is no such overlay")?;
                let old = &self.project.overlays[i];
                // Where its pictures are is not up for change; a script may leave it out.
                overlay = Overlay {
                    kind: old.kind,
                    dir: old.dir.clone(),
                    ext: old.ext.clone(),
                    count: old.count,
                    width: old.width,
                    height: old.height,
                    name: if overlay.name.is_empty() { old.name.clone() } else { overlay.name },
                    row: old.row,
                    source_in: old.source_in,
                    source_out: old.source_out,
                    loop_from: old.loop_from,
                    length: old.length,
                    source: old.source.clone(),
                    ..overlay
                };
                if *old != overlay {
                    self.edit(&format!("overlay {}", overlay.id));
                    self.project.put_overlay(overlay);
                }
            }
            Action::MoveOverlay { id, start, row } => {
                let old = self.unlocked(id)?.clone();
                let place = self.project.place(id, start, row.unwrap_or(old.row)).filter(|p| {
                    p.new_row || (p.start, p.row) != (old.start, old.row)
                });
                if let Some(place) = place {
                    self.edit("move overlay");
                    self.project.move_overlay(id, place);
                }
            }
            Action::TrimOverlay { id, start, end } => {
                let old = self.unlocked(id)?.clone();
                if let Some(clip) = self.project.trimmed(id, start, end).filter(|clip| *clip != old) {
                    self.edit("trim overlay");
                    if let Some(o) = self.project.overlays.iter_mut().find(|o| o.id == id) {
                        *o = clip;
                    }
                }
            }
            Action::CutOverlay { id, at } => return self.cut(id, at),
            Action::DeleteOverlay { id } => {
                self.unlocked(id)?;
                self.edit("delete overlay");
                self.project.delete_overlay(id);
            }
            Action::Select { item } => {
                self.selected = item;
                // Delete goes by what was picked last.
                if item != Selected::None {
                    self.picked = None;
                }
            }
            Action::SetTool { tool } => {
                self.tool = tool;
                if tool == Tool::Pen {
                    self.project.show_guides = true;
                    self.selected = Selected::None;
                }
            }

            Action::NewProject { path } => {
                let path = path.map(|p| files::expand(&p));
                if let Some(path) = path.as_ref().filter(|p| !is_vacant(p)) {
                    return Err(format!("{} already exists", path.display()));
                }
                self.leave_project()?;
                // Only now, because leaving may have taken a name.
                let dir = path.unwrap_or_else(|| files::free_path(&self.places.projects, "Untitled"));
                let name = folder_name(&dir);
                let fps = self.project.fps;
                self.enter_project(dir, Project { name, fps, onion: self.project.onion, ..Default::default() }, None);
            }
            Action::OpenProject { path } => {
                let path = files::expand(&path);
                // Find out whether it can be opened before giving up this one.
                store::load(&path)?;
                if self.lost() {
                    // Perhaps it was moved to `path`, and then the lock on it is our own.
                    self.lock = None;
                }
                let same = self.lock.is_some() && path.canonicalize().ok() == self.dir.canonicalize().ok();
                let lock = if same { None } else { store::lock(&path)? };
                self.leave_project()?;
                let loaded = store::load(&path)?;
                let lock = if same { self.lock.take() } else { lock };
                self.enter_project(path, loaded.project, lock);
                self.on_disk = true;
                if !loaded.missing.is_empty() {
                    let text = format!(
                        "{} missing from this project: {}",
                        count(loaded.missing.len(), "picture is", "pictures are"),
                        loaded.missing.join(", ")
                    );
                    self.notify(Level::Warn, "project", "pictures missing", text, None);
                }
                self.remember();
            }
            Action::SaveAs { path } => {
                let path = files::expand(&path);
                self.check_not_copying()?;
                if self.jobs.iter().any(|j| !j.outlives_project) {
                    return Err("Wait for the running job to finish, then save a copy".into());
                }
                if !is_vacant(&path) {
                    return Err(format!("{} already exists", path.display()));
                }
                if path.starts_with(&self.dir) {
                    return Err("A project cannot be saved inside itself".into());
                }
                if !self.on_disk {
                    self.project.name = folder_name(&path);
                    self.dir = path;
                    self.make_dir()?;
                    return Ok(());
                }
                let from = self.dir.clone();
                self.start_job("Copying the project", false, move |progress| {
                    let copy = || {
                        std::fs::create_dir_all(&path)?;
                        let lock = store::lock(&path).map_err(std::io::Error::other)?;
                        store::copy_pictures(&from, &path, &mut |done, all| {
                            progress.set(done as f32 / all as f32);
                            !progress.is_cancelled()
                        })?;
                        Ok(lock)
                    };
                    match copy() {
                        Ok(lock) => Ok(Done::Copied(path, lock)),
                        Err(e) => {
                            // It was empty or not there before.
                            let _ = std::fs::remove_dir_all(&path);
                            Err(format!("Could not copy the project: {}", std::io::Error::to_string(&e)))
                        }
                    }
                });
                if let Some(job) = self.jobs.last_mut() {
                    job.copies_project = true;
                }
            }
            Action::Rename { name } => return self.rename(name),
            Action::Undo => return self.step_history(true),
            Action::Redo => return self.step_history(false),
            Action::Export { format, out, range, size } => return self.export(format, out, range, size),

            Action::SetCaptureKey { key } => {
                let known = eframe::egui::Key::from_name(&key).ok_or(format!("Unknown key: {key}"))?;
                if ["P", "L", "S", "G", "R", "V", "B", "I", "O", "E", "A", "C", "Tab", "Escape", "Backspace", "Delete", "Home", "End"]
                    .contains(&known.name())
                    || known.name().starts_with("Arrow")
                {
                    return Err(format!("{} already does something else. Choose another key.", known.symbol_or_name()));
                }
                self.settings.capture_key = known.name().into();
                self.settings_dirty = Some(Instant::now());
            }
            Action::Ui { ui } => {
                self.settings.inspector = ui.inspector;
                self.settings.timeline_zoom = ui.timeline_zoom.clamp(6.0, 240.0);
                self.settings_dirty = Some(Instant::now());
                self.ui = UiState { timeline_zoom: self.settings.timeline_zoom, ..ui };
            }
            Action::CancelJob { id } => {
                let job = self.jobs.iter().find(|j| j.id == id).ok_or("That job has already finished")?;
                job.progress.cancel();
            }
            Action::Dismiss { id } => self.notices.retain(|n| n.id != id),

            Action::Simulate { state } => return self.simulate(*state),
            Action::SimulateCameraError { message } => self.camera_error = message,
        }
        Ok(())
    }

    /// Moves the playhead. The frame it lands on is picked, so that Delete means that frame
    /// and not something selected in the picture earlier.
    fn go(&mut self, pos: usize) {
        self.halt();
        let pos = pos.min(self.project.last_pos());
        if pos != self.pos {
            self.stepped = Some(self.project.time_of(self.project.slot(pos)));
        }
        self.pos = pos;
        self.picked = match self.slot() {
            Slot::Frame(i) => Some((i, i)),
            Slot::Live | Slot::Empty(_) => None,
        };
    }

    fn unlocked(&self, id: u64) -> Result<&Overlay, String> {
        let overlay = self.project.overlay(id).ok_or("There is no such reference")?;
        if overlay.locked {
            return Err(format!("{} is locked. Unlock it first.", overlay.name));
        }
        Ok(overlay)
    }

    fn cut(&mut self, id: Option<u64>, at: Option<usize>) -> Outcome {
        let at = at.unwrap_or_else(|| self.project.time_of(self.slot())) as i64;
        let fps = self.project.fps;
        let inside = |o: &Overlay| o.start < at && o.end(fps).is_none_or(|end| at < end);
        let chosen = id.or(match self.selected {
            Selected::Overlay(id) => Some(id),
            _ => None,
        });
        let ids: Vec<u64> = if let Some(id) = chosen {
            let overlay = self.unlocked(id)?;
            if !inside(overlay) {
                return Err(format!("Go to a frame inside {} first, after its first one.", overlay.name));
            }
            vec![id]
        } else {
            let all = self.project.overlays.iter().filter(|o| o.visible && !o.locked && inside(o));
            all.map(|o| o.id).collect()
        };
        if ids.is_empty() {
            return Err("There is no reference to cut at this frame.".into());
        }
        self.edit("cut overlay");
        for id in ids {
            // The new part is what one goes on with, to move or delete it.
            if let Some(new) = self.project.cut_overlay(id, at) {
                self.selected = Selected::Overlay(new);
                self.picked = None;
            }
        }
        Ok(())
    }

    fn check_frames(&self, from: usize, to: usize) -> Outcome {
        if from <= to && to < self.project.frames.len() { Ok(()) } else { Err("There are no such frames".into()) }
    }

    /// Keeps the playhead and selection on things that exist.
    fn tidy(&mut self) {
        let n = self.project.frames.len();
        self.pos = self.pos.min(self.project.last_pos());
        self.picked = self.picked.filter(|(_, b)| *b < n);
        let exists = match self.selected {
            Selected::None => true,
            Selected::Guide(id) => self.project.guide(id).is_some(),
            Selected::Overlay(id) => self.project.overlay(id).is_some(),
        };
        if !exists {
            self.selected = Selected::None;
        }
    }

    /// Call often: takes in finished work and moves playback on.
    pub fn tick(&mut self) {
        while let Ok(message) = self.rx.try_recv() {
            self.receive(message);
        }
        self.watch_camera();
        self.take_pictures();
        self.advance();
        self.even_out();
        self.load_sounds();
        self.play_sound();
        if self.dirty.is_some_and(|at| at.elapsed() > SAVE_DELAY)
            && let Err(e) = self.save_now()
        {
            // Try again later rather than every tick.
            self.dirty = Some(Instant::now() + Duration::from_secs(10));
            self.notify(Level::Error, "project", "save failed", e, None);
        }
        if self.settings_dirty.is_some_and(|at| at.elapsed() >= SAVE_DELAY) {
            self.settings_dirty = None;
            if let Err(e) = self.settings.save(&self.places.data) {
                self.log.add(Level::Warn, "app", "settings not saved", json!(e.to_string()));
            }
        }
        let brief = |n: &Notice| n.level == Level::Info && n.path.is_none();
        self.notices.retain(|n| n.at.elapsed() < Duration::from_secs(if brief(n) { 4 } else { 12 }));
        self.log.tick();
    }

    fn receive(&mut self, message: Message) {
        match message {
            Message::Cameras(list) => {
                self.listing = false;
                if list != self.cameras {
                    let names: Vec<_> = list.iter().map(|c| c.name.as_str()).collect();
                    self.log.add(Level::Info, "camera", "cameras found", json!(names));
                }
                self.cameras = list;
                if !std::mem::replace(&mut self.camera_chosen, true) {
                    let known = |id: &String| id == "none" || self.cameras.iter().any(|c| c.id == *id);
                    self.camera = self
                        .camera
                        .take()
                        .filter(known)
                        .or_else(|| self.cameras.first().map(|c| c.id.clone()))
                        .filter(|id| id != "none");
                    self.open_camera();
                }
            }
            Message::Measured { run, file, level } => {
                if run == self.evening.run {
                    self.evening.measuring.remove(&file);
                    self.evening.levels.insert(file, level);
                }
            }
            Message::Sound { epoch, dir, sound } => {
                self.loading_sounds = self.loading_sounds.saturating_sub(1);
                if epoch != self.epoch {
                    return;
                }
                let sound = sound.map(Arc::new).inspect_err(|e| {
                    self.notify(Level::Warn, "sound", "sound not loaded", e.clone(), None);
                });
                self.sounds.insert(dir, sound.ok());
            }
            Message::Captured { epoch, result } => {
                self.saving = self.saving.saturating_sub(1);
                match result {
                    Ok(file) if epoch == self.epoch => {
                        self.edit("capture");
                        let live = self.slot() == Slot::Live;
                        let at = self.project.live_at;
                        self.project.insert(at, [file.clone()]);
                        if let Some(back) = self.live_after_retake.take() {
                            self.project.live_at = back.min(self.project.frames.len());
                        }
                        self.picked = None;
                        self.pos = if live { self.project.live_at } else { self.pos };
                        self.log.add(Level::Info, "camera", "picture taken", json!({ "frame": at, "file": file }));
                        // Pictures are precious: do not wait for the autosave.
                        if let Err(e) = self.save_now() {
                            self.notify(Level::Error, "project", "save failed", e, None);
                        }
                    }
                    Ok(file) => {
                        let text = format!("A picture was saved too late for its project. It is there as frames/{file}.");
                        self.notify(Level::Warn, "camera", "picture late", text, None);
                    }
                    Err(e) => {
                        let text = format!("The picture could not be saved: {e}");
                        self.notify(Level::Error, "camera", "picture not saved", text, None);
                    }
                }
            }
            Message::Job { id, result } => {
                let Some(i) = self.jobs.iter().position(|j| j.id == id) else { return };
                let job = self.jobs.remove(i);
                match result {
                    Err(_) if job.progress.is_cancelled() => {
                        self.log.add(Level::Info, "job", format!("{} cancelled", job.label), Value::Null);
                    }
                    Err(e) => {
                        self.notify(Level::Error, "job", format!("{} failed", job.label), e, None);
                    }
                    Ok(done) => self.finish(done, job.epoch),
                }
            }
        }
        self.tidy();
    }

    fn finish(&mut self, done: Done, epoch: u64) {
        match done {
            Done::Exported(path) => {
                let text = format!("Exported {}", path.file_name().unwrap_or_default().to_string_lossy());
                self.notify(Level::Info, "job", "exported", text, Some(path));
            }
            Done::Copied(path, lock) => {
                let gone_on = epoch == self.epoch
                    // Pictures taken while it was copying; there are never many.
                    && match store::copy_pictures(&self.dir, &path, &mut |_, _| true) {
                        Ok(()) => true,
                        Err(e) => {
                            let text = format!("Could not copy the project: {e}");
                            self.notify(Level::Error, "project", "copy failed", text, None);
                            false
                        }
                    };
                let project = Project { name: folder_name(&path), ..self.project.clone() };
                if !gone_on {
                    let _ = std::fs::remove_dir_all(&path);
                } else if let Err(e) = store::save(&path, &project) {
                    let _ = std::fs::remove_dir_all(&path);
                    let text = format!("Could not save the copy: {e}");
                    self.notify(Level::Error, "project", "copy failed", text, None);
                } else {
                    // The copy has everything, so it does not matter if the old folder takes no more.
                    let _ = self.save_now();
                    let kept = (std::mem::take(&mut self.undo), std::mem::take(&mut self.redo), self.pos);
                    self.enter_project(path, project, lock);
                    (self.undo, self.redo, self.pos) = kept;
                    self.on_disk = true;
                    self.remember();
                    self.notify(Level::Info, "project", "copied", format!("Now in {}", self.project.name), None);
                }
            }
            _ if epoch != self.epoch => {}
            Done::Frames(files::Imported { files, size, skipped }) => {
                self.edit("import");
                if self.project.frames.is_empty() {
                    (self.project.width, self.project.height) = size;
                }
                let live = self.slot() == Slot::Live;
                let n = self.project.insert(self.project.live_at, files);
                self.picked = None;
                if live {
                    self.pos = self.project.live_at;
                }
                let text = format!("Imported {}", count(n, "picture", "pictures"));
                self.notify(Level::Info, "job", "pictures imported", text, None);
                if let Some(first) = skipped.first() {
                    let text = format!("{} could not be read. {first}", count(skipped.len(), "file", "files"));
                    self.notify(Level::Warn, "job", "files skipped", text, None);
                }
            }
            Done::Overlay(overlay, find_words) => {
                self.edit("import overlay");
                self.log.add(
                    Level::Info,
                    "job",
                    "overlay imported",
                    json!({ "id": overlay.id, "frames": overlay.count, "fps": overlay.fps }),
                );
                self.selected = Selected::Overlay(overlay.id);
                self.project.show_overlays = true;
                let words = overlay.is_sound().then(|| overlay.dir.clone()).filter(|_| find_words);
                self.project.add_overlay(*overlay);
                if let Some(dir) = words
                    && let Err(e) = self.find_words(dir)
                {
                    self.notify(Level::Error, "job", "words not found", e, None);
                }
            }
            Done::Words { dir, words } => {
                let text = match words.words.len() {
                    0 => "No words were found in the sound".to_owned(),
                    n => format!("Found {}", count(n, "word", "words")),
                };
                if let Some(Some(sound)) = self.sounds.get_mut(&dir) {
                    let (samples, peaks) = (sound.samples.clone(), sound.peaks.clone());
                    *sound = Arc::new(Sound { samples, peaks, words: Some(Arc::new(words)) });
                }
                self.notify(Level::Info, "job", "words found", text, None);
            }
        }
    }

    /// Shows a message to the user and logs it.
    fn notify(
        &mut self, level: Level, kind: &str, event: impl Into<String>, text: String, path: Option<PathBuf>,
    ) {
        self.log.add(level, kind, event, json!(text));
        // Pressing a key ten times should not stack up ten copies.
        self.notices.retain(|n| n.text != text);
        let id = self.fresh_id();
        self.notices.push(Notice { id, level, text, at: Instant::now(), path });
    }

    fn fresh_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn start_job(
        &mut self, label: &str, outlives_project: bool,
        work: impl FnOnce(&Progress) -> Result<Done, String> + Send + 'static,
    ) {
        let (id, progress) = (self.fresh_id(), Progress::default());
        self.log.add(Level::Info, "job", format!("{label} started"), json!({ "id": id }));
        let (label, epoch) = (label.to_owned(), self.epoch);
        let progress_shown = progress.clone();
        self.jobs.push(Job {
            id,
            label,
            progress: progress_shown,
            epoch,
            outlives_project,
            copies_project: false,
            words_in: None,
        });
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&progress)))
                .unwrap_or_else(|_| Err("Something went wrong inside stopenmotion".into()));
            let _ = tx.send(Message::Job { id, result });
            wake();
        });
    }

    // ---- Camera ----

    fn list_cameras(&mut self) {
        if std::mem::replace(&mut self.listing, true) {
            return;
        }
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Message::Cameras(camera::list()));
            wake();
        });
    }

    fn open_camera(&mut self) {
        // Close the old one first: it may be the same device.
        self.stream = None;
        self.camera_error = None;
        self.camera_status = None;
        self.last_seq = 0;
        self.wanted = 0;
        self.stream = self.camera.as_deref().map(|id| Stream::open(id, self.wake.clone()));
    }

    fn watch_camera(&mut self) {
        let status = self.camera_status();
        if status != self.camera_status {
            let name = self.camera_name().to_owned();
            match &status {
                Some(Status::Failed(e)) => self.log.add(Level::Error, "camera", "camera failed", json!(e)),
                Some(Status::Running) => self.log.add(Level::Info, "camera", "camera running", json!(name)),
                Some(Status::Starting) => self.log.add(Level::Info, "camera", "camera starting", json!(name)),
                None => self.log.add(Level::Info, "camera", "camera off", Value::Null),
            }
            self.camera_status = status;
        }
        // Until there are pictures, the project takes the camera's shape.
        if self.project.frames.is_empty()
            && let Some(f) = self.live_frame()
            && (self.project.width, self.project.height) != (f.width, f.height)
        {
            (self.project.width, self.project.height) = (f.width, f.height);
        }
    }

    fn capture(&mut self) -> Outcome {
        match self.camera_status() {
            None => return Err("Choose a camera first".into()),
            Some(Status::Failed(e)) => return Err(e),
            Some(Status::Starting) => return Err("The camera is still starting".into()),
            Some(Status::Running) => {}
        }
        self.make_dir()?;
        self.halt();
        self.pos = self.project.live_at;
        self.picked = None;
        if self.wanted == 0 {
            self.wanted_since = Instant::now();
        }
        self.wanted += 1;
        self.take_pictures();
        Ok(())
    }

    /// Hands camera frames to the saver, a different and recent one for each picture asked for.
    fn take_pictures(&mut self) {
        if self.wanted == 0 {
            return;
        }
        let fresh = self
            .live_frame()
            .filter(|f| f.seq >= self.last_seq + 2 && f.at.elapsed() < Duration::from_millis(500));
        if let Some(frame) = fresh {
            self.last_seq = frame.seq;
            self.wanted -= 1;
            self.wanted_since = Instant::now();
            self.saving += 1;
            self.shutter_at = Some(Instant::now());
            let dir = store::frames_dir(&self.dir);
            let _ = self.to_save.send(ToSave { epoch: self.epoch, dir, frame });
            if let Some(stream) = &self.stream {
                stream.sim_advance();
            }
        } else if self.wanted_since.elapsed() > CAPTURE_TIMEOUT {
            self.wanted = 0;
            let text = "The camera stopped sending pictures. Nothing was captured.".to_owned();
            self.notify(Level::Error, "camera", "capture timed out", text, None);
        }
    }

    // ---- Brightness ----

    /// Keeps the gains in step with the frames, measuring new ones first.
    fn even_out(&mut self) {
        let frames = &self.project.frames;
        let e = &mut self.evening;
        let current = |files: &Vec<String>| files.iter().eq(frames.iter().map(|f| &f.file));
        if !self.project.even_brightness || e.gains_for.as_ref().is_some_and(current) {
            return;
        }
        let files: Vec<String> = frames.iter().map(|f| f.file.clone()).collect();
        let mut new = Vec::new();
        for file in &files {
            if !e.levels.contains_key(file) && e.measuring.insert(file.clone()) {
                new.push(file.clone());
            }
        }
        if !new.is_empty() {
            let dir = store::frames_dir(&self.dir);
            let (run, stop) = (e.run, e.stop.clone());
            let (tx, wake) = (self.tx.clone(), self.wake.clone());
            std::thread::spawn(move || {
                files::measure_all(&dir, &new, &|| stop.load(Ordering::Relaxed), &|file, level| {
                    let _ = tx.send(Message::Measured { run, file, level });
                    wake();
                });
            });
        }
        // Until all are measured, frames keep the gains they have.
        if e.measuring.is_empty() {
            let gains = files::gains(files.iter(), &e.levels);
            e.gains = frames.iter().map(|f| f.id).zip(gains).collect();
            e.gains_for = Some(files);
        }
    }

    // ---- Sound ----

    fn loading_sound(&self) -> bool {
        self.project.overlays.iter().any(|o| o.is_sound() && !self.sounds.contains_key(&o.dir))
            || self.loading_sounds > 0
    }

    /// Reads the sounds that the project uses and that are not in memory yet.
    fn load_sounds(&mut self) {
        let new: Vec<String> = self
            .project
            .overlays
            .iter()
            .filter(|o| o.is_sound() && !self.sounds.contains_key(&o.dir))
            .map(|o| o.dir.clone())
            .collect();
        for dir in new {
            if self.sounds.insert(dir.clone(), None).is_some() {
                continue;
            }
            self.loading_sounds += 1;
            let path = store::overlays_dir(&self.dir).join(&dir);
            let (tx, wake, epoch) = (self.tx.clone(), self.wake.clone(), self.epoch);
            std::thread::spawn(move || {
                let _ = tx.send(Message::Sound { epoch, dir, sound: sound::load(&path) });
                wake();
            });
        }
    }

    /// The sound clips that can be heard, with times in seconds.
    fn heard(&self) -> Vec<Heard> {
        let fps = self.project.fps;
        let clips = self.project.overlays.iter().filter(|o| o.is_sound() && o.visible && o.volume > 0.0);
        clips
            .filter(|_| self.project.show_overlays)
            .filter(|o| self.sound(o).is_some())
            .map(|o| {
                let (from, to) = o.used();
                let seconds = |units: f64| units / SOUND_UNITS;
                Heard {
                    dir: o.dir.clone(),
                    start: o.start as f64 / fps,
                    end: o.end(fps).map_or(1e9, |end| end as f64 / fps),
                    from: seconds(from + if o.looped { o.loop_from } else { 0.0 }),
                    loops: o.looped.then(|| (seconds(from), seconds(to))),
                    speed: o.speed(fps),
                    volume: o.volume,
                }
            })
            .collect()
    }

    fn to_play(&self, clips: &[Heard]) -> Vec<Clip> {
        let clip = |h: &Heard| {
            Some(Clip {
                samples: self.sounds.get(&h.dir)?.as_ref()?.samples.clone(),
                start: h.start,
                end: h.end,
                from: h.from,
                loop_start: h.loops.map_or(0.0, |l| l.0),
                loop_end: h.loops.map(|l| l.1),
                speed: h.speed,
                volume: h.volume,
            })
        };
        clips.iter().filter_map(clip).collect()
    }

    /// Keeps what is heard in step with what is seen.
    fn play_sound(&mut self) {
        let fps = self.project.fps;
        let stepped = self.stepped.take();
        let span = self.project.play_span().filter(|_| self.project.play_all);
        let mix = self.playback.as_ref().zip(span).and_then(|(p, (first, last))| {
            let clips = self.heard();
            (!clips.is_empty()).then(|| Mix {
                since: p.since,
                from: p.from.clamp(first, last) as f64 / fps,
                span: (first as f64 / fps, (last + 1) as f64 / fps),
                looped: self.project.looped,
                clips,
            })
        });
        if mix != self.mix {
            match &mix {
                Some(m) => self.player.play(Playing {
                    clips: self.to_play(&m.clips),
                    since: m.since,
                    from: m.from,
                    span: m.span,
                    looped: m.looped,
                }),
                None => self.player.stop(),
            }
            self.mix = mix;
        } else if self.mix.is_none()
            && let Some(time) = stepped
        {
            let clips = self.heard();
            if !clips.is_empty() {
                // One frame of it, but never so short that it is only a click.
                self.player.blip(self.to_play(&clips), time as f64 / fps, (1.0 / fps).max(0.06));
            }
        }
        let problem = self.player.problem();
        if problem != self.sound_problem {
            if let Some(text) = &problem {
                self.notify(Level::Warn, "sound", "no sound output", text.clone(), None);
            }
            self.sound_problem = problem;
        }
    }

    /// Starts looking for the words in a sound of this project.
    fn find_words(&mut self, dir: String) -> Outcome {
        self.check_not_copying()?;
        let id = self.settings.speech_model.clone();
        let Some(model) = speech::models().iter().find(|m| m.id == id) else {
            return Ok(());
        };
        if self.jobs.iter().any(|j| j.words_in.as_deref() == Some(&dir)) {
            return Err("The words in this sound are already being looked for".into());
        }
        let (folder, models) = (store::overlays_dir(&self.dir).join(&dir), self.models_dir());
        let here = speech::find(&id, &models);
        let label = if here.is_some() { "Finding words" } else { "Getting the speech model, then finding words" };
        let name = dir.clone();
        self.start_job(label, false, move |progress| {
            let failed = |e| match e {
                speech::Error::Cancelled => "cancelled".to_owned(),
                speech::Error::Failed(reason) => reason,
            };
            // The download is most of the wait, if there is one.
            let share = if here.is_some() { 0.0 } else { 0.9 };
            let step = |from: f32, to: f32| {
                let progress = progress.clone();
                move |done: f32| {
                    progress.set(from + (to - from) * done);
                    !progress.is_cancelled()
                }
            };
            let path = match here {
                Some(path) => path,
                None => speech::download(model.id, &models, &mut step(0.0, share)).map_err(failed)?,
            };
            let samples = sound::for_speech(&sound::load(&folder)?.samples);
            let found = speech::words(&path, &samples, &mut step(share, 1.0)).map_err(failed)?;
            let words = found.into_iter().map(|w| Word { text: w.text, start: w.start, end: w.end }).collect();
            let words = Words { model: model.id.into(), words };
            sound::save_words(&folder, &words).map_err(|e| format!("Could not save the words: {e}"))?;
            Ok(Done::Words { dir, words })
        });
        if let Some(job) = self.jobs.last_mut() {
            job.words_in = Some(name);
        }
        Ok(())
    }

    /// The words of each sound clip with the frame each starts in, counted from 0.
    fn words_state(&self) -> Value {
        let sounds = self.project.overlays.iter().filter(|o| o.is_sound());
        let words = sounds.filter_map(|o| {
            let sound = self.sound(o)?;
            sound.words.as_ref()?;
            let said = sound.spoken(o, &self.project);
            let said: Vec<_> = said.iter().map(|s| json!({ "text": s.text, "frame": s.start.floor() })).collect();
            Some((o.id.to_string(), json!(said)))
        });
        Value::Object(words.collect())
    }

    // ---- Playback ----

    fn play(&mut self) -> Outcome {
        let (first, last) = self.project.play_span().ok_or("Take or import some pictures first")?;
        let slot = self.slot();
        let from = match slot {
            Slot::Frame(time) | Slot::Empty(time) if (first..last).contains(&time) => time,
            _ => first,
        };
        // Opening the loudspeaker takes a moment, in which the first word would get lost.
        let wait = if self.project.play_all && !self.heard().is_empty() { SOUND_LEAD } else { Duration::ZERO };
        let since = Instant::now() + wait;
        self.playback = Some(Playback { since, from, was_live: slot == Slot::Live });
        self.pos = self.project.pos_at(from as i64) as usize;
        self.picked = None;
        Ok(())
    }

    /// Call when what or how fast it plays has changed, so that it does not jump.
    fn go_on_from_here(&mut self) {
        let time = self.project.time_of(self.slot());
        let span = self.project.play_span();
        if let (Some(p), Some((first, last))) = (&mut self.playback, span) {
            let from = if (first..=last).contains(&time) { time } else { first };
            (p.since, p.from) = (Instant::now(), from);
        }
    }

    /// Ends playback the way the user expects: back at the camera if that is where it began.
    fn stop(&mut self) {
        if self.playback.take().is_some_and(|p| p.was_live) {
            self.pos = self.project.live_at;
        }
    }

    /// Ends playback where it is, because something else decides where to go next.
    fn halt(&mut self) {
        self.playback = None;
    }

    fn advance(&mut self) {
        let Some(p) = &self.playback else { return };
        let Some((first, last)) = self.project.play_span() else { return self.halt() };
        let gone = (p.since.elapsed().as_secs_f64() * self.project.fps) as usize;
        let (i, len) = (p.from.clamp(first, last) - first + gone, last - first + 1);
        if i < len || self.project.looped {
            self.pos = self.project.pos_at((first + i % len) as i64) as usize;
        } else {
            self.pos = self.project.pos_at(last as i64) as usize;
            self.stop();
        }
    }

    // ---- History ----

    /// Call before changing what undo covers. Quick changes with the same key undo together.
    fn edit(&mut self, key: &str) {
        let merge = self.undo_key.as_ref().is_some_and(|(k, at)| k == key && at.elapsed() < UNDO_MERGE)
            && (key.starts_with("guide ") || key.starts_with("overlay ") || matches!(key, "range" | "fps"));
        if !merge {
            self.undo.push(self.snapshot());
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.undo_key = Some((key.to_owned(), Instant::now()));
        self.redo.clear();
        if !matches!(key, "capture" | "import" | "fps") && !key.contains("guide") && !key.contains("overlay") {
            self.halt();
        }
        self.changed();
    }

    fn snapshot(&self) -> Edit {
        let p = &self.project;
        Edit {
            size: (p.width, p.height),
            fps: p.fps,
            frames: p.frames.clone(),
            live_at: p.live_at,
            range: p.range,
            guides: p.guides.clone(),
            overlays: p.overlays.clone(),
        }
    }

    fn step_history(&mut self, back: bool) -> Outcome {
        let was_live = self.slot() == Slot::Live;
        self.halt();
        let now = self.snapshot();
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let edit = from.pop().ok_or(if back { "Nothing to undo" } else { "Nothing to redo" })?;
        to.push(now);
        let p = &mut self.project;
        (p.width, p.height) = edit.size;
        // With the clips, whose places depend on it.
        p.fps = edit.fps;
        self.picked = None;
        self.live_after_retake = None;
        (p.frames, p.live_at, p.range) = (edit.frames, edit.live_at, edit.range);
        (p.guides, p.overlays) = (edit.guides, edit.overlays);
        if was_live {
            self.pos = self.project.live_at;
        }
        self.undo_key = None;
        self.changed();
        Ok(())
    }

    // ---- Files ----

    fn changed(&mut self) {
        self.dirty = Some(Instant::now());
    }

    fn worth_saving(&self) -> bool {
        let p = &self.project;
        self.on_disk || !(p.frames.is_empty() && p.guides.is_empty() && p.overlays.is_empty())
    }

    /// Writes the project if it has changed. An unchanged one is left alone: this may not be the
    /// only program with an opinion about the file.
    pub fn save_now(&mut self) -> Outcome {
        if self.dirty.is_some() && self.worth_saving() {
            let dir = self.make_dir()?;
            store::save(&dir, &self.project)
                .map_err(|e| format!("Could not save the project in {}: {e}", dir.display()))?;
        }
        self.dirty = None;
        Ok(())
    }

    /// The project was moved or deleted behind our back.
    fn lost(&self) -> bool {
        self.on_disk && !self.dir.join(store::FILE).exists()
    }

    fn remember(&mut self) {
        if !self.simulated {
            self.settings.remember(&self.dir);
            // At once: after a crash this is how the project is found again.
            self.settings_dirty = Some(Instant::now() - SAVE_DELAY);
        }
    }

    fn check_not_copying(&self) -> Outcome {
        if self.jobs.iter().any(|j| j.copies_project) {
            return Err("Wait until the copy of the project is finished".into());
        }
        Ok(())
    }

    /// Makes sure the project has its folder.
    fn make_dir(&mut self) -> Result<PathBuf, String> {
        if self.lost() {
            return Err(format!(
                "The project folder {} was moved or deleted. Put it back, or open it where it is now.",
                self.dir.display()
            ));
        }
        if !self.on_disk {
            // Another window may have taken the name since.
            if !is_vacant(&self.dir) {
                let parent = self.dir.parent().unwrap_or(&self.places.projects).to_owned();
                self.dir = files::free_path(&parent, &folder_name(&self.dir));
                self.project.name = folder_name(&self.dir);
            }
            let failed = |e: std::io::Error| format!("Could not create {}: {e}", self.dir.display());
            std::fs::create_dir_all(&self.dir).map_err(failed)?;
            self.lock = store::lock(&self.dir)?;
            store::save(&self.dir, &self.project).map_err(failed)?;
            self.on_disk = true;
            self.remember();
        }
        Ok(self.dir.clone())
    }

    /// Finishes with the current project, so that nothing of it is lost.
    fn leave_project(&mut self) -> Outcome {
        self.halt();
        while let Ok(message) = self.rx.try_recv() {
            self.receive(message);
        }
        // Pictures already asked for are a moment away.
        let until = Instant::now() + Duration::from_millis(500);
        while self.wanted > 0 && Instant::now() < until && matches!(self.camera_status(), Some(Status::Running)) {
            self.take_pictures();
            std::thread::sleep(Duration::from_millis(5));
        }
        self.wanted = 0;
        self.finish_captures();
        if self.lost() {
            // Nowhere to save to, and no reason to be stuck here.
            if self.dirty.take().is_some() {
                let text = format!("The last changes were not saved, because {} is gone.", self.dir.display());
                self.notify(Level::Warn, "project", "changes lost", text, None);
            }
        } else {
            self.save_now()?;
        }
        for job in self.jobs.iter().filter(|j| !j.outlives_project) {
            job.progress.cancel();
        }
        Ok(())
    }

    fn finish_captures(&mut self) {
        while self.saving > 0 {
            match self.rx.recv_timeout(Duration::from_secs(10)) {
                Ok(message) => self.receive(message),
                Err(_) => break,
            }
        }
    }

    fn enter_project(&mut self, dir: PathBuf, project: Project, lock: Option<store::Lock>) {
        self.epoch += 1;
        self.on_disk = false;
        self.live_after_retake = None;
        self.sounds.clear();
        self.stepped = None;
        self.evening.halt();
        self.evening = Evening { run: self.evening.run, ..Default::default() };
        self.lock = lock;
        self.simulated = false;
        self.pos = project.live_at;
        self.project = project;
        self.dir = dir;
        self.picked = None;
        self.selected = Selected::None;
        self.tool = Tool::Select;
        (self.undo, self.redo, self.undo_key) = (Vec::new(), Vec::new(), None);
        self.dirty = None;
        self.log.add(Level::Info, "project", "project opened", json!({ "dir": self.dir }));
    }

    fn rename(&mut self, name: String) -> Outcome {
        let name = name.trim();
        if name.is_empty() {
            return Err("A project needs a name".into());
        }
        if name == self.project.name {
            return Ok(());
        }
        // Jobs and captures write into the folder by its path, so it can only move between them.
        if !self.jobs.is_empty() {
            return Err("Wait for the running job to finish, then rename the project".into());
        }
        self.finish_captures();
        if self.lost() {
            self.make_dir()?;
        }
        let parent = self.dir.parent().unwrap_or(&self.places.projects).to_owned();
        let to = files::free_path(&parent, name);
        if self.on_disk {
            std::fs::rename(&self.dir, &to).map_err(|e| format!("Could not rename the project folder: {e}"))?;
            self.settings.recent.retain(|p| *p != self.dir);
        }
        self.dir = to;
        // It would look for the pictures in the old place.
        self.evening.halt();
        if self.on_disk {
            self.remember();
        }
        self.project.name = name.to_owned();
        self.changed();
        Ok(())
    }

    fn import_overlay(&mut self, source: String, sound: bool, words: bool, trim: Trim) -> Outcome {
        self.check_not_copying()?;
        let mut source = source.trim().to_owned();
        if source.is_empty() {
            return Err("Choose a file or paste a link first".into());
        }
        // A link as people type it.
        let web = ["www.", "youtube.com/", "youtu.be/", "m.youtube.com/"];
        if web.iter().any(|w| source.to_lowercase().starts_with(w)) && !Path::new(&source).exists() {
            source.insert_str(0, "https://");
        }
        let sane = |v: f64| v.is_finite() && v >= 0.0;
        if !sane(trim.start) || trim.duration.is_some_and(|d| !sane(d) || d == 0.0) {
            return Err("The start and length of the clip must be positive numbers".into());
        }
        let root = store::overlays_dir(&self.make_dir()?);
        let id = self.project.new_id();
        let mut overlay = Overlay {
            id,
            dir: id.to_string(),
            center: pt(self.project.aspect() / 2.0, 0.5),
            start: self.project.time_of(self.slot()) as i64,
            fps: self.project.fps,
            ..Default::default()
        };
        // An id is never used twice, but the folder of a deleted overlay may have come back by undo.
        let dir = files::free_path(&root, &overlay.dir);
        overlay.dir = folder_name(&dir);
        let sound = sound || files::is_sound(Path::new(&source));
        overlay.kind = if sound { Kind::Sound } else { Kind::Picture };
        let label = if is_link(&source) { "Downloading reference" } else { "Importing reference" };
        self.start_job(label, false, move |progress| {
            fill_overlay(&mut overlay, &source, &dir, trim, progress).inspect_err(|_| {
                let _ = std::fs::remove_dir_all(&dir);
            })?;
            Ok(Done::Overlay(Box::new(overlay), words))
        });
        Ok(())
    }

    fn export(
        &mut self, format: media::Format, out: PathBuf, range: Option<[usize; 2]>, size: Option<[u32; 2]>,
    ) -> Outcome {
        let (a, b) = match range {
            Some([a, b]) => (a, b),
            None => self.project.play_range().ok_or("There are no pictures to export yet")?,
        };
        self.check_frames(a, b)?;
        let mut out = files::expand(&out);
        if out.as_os_str().is_empty() || !out.is_absolute() {
            return Err("Choose where to put the export".into());
        }
        if format.is_video() {
            if ["mp4", "mov"].contains(&files::extension(&out).as_str()) {
                out.set_extension(format.extension());
            } else {
                out.as_mut_os_string().push(format!(".{}", format.extension()));
            }
            if out.is_dir() {
                return Err(format!("{} is a folder", out.display()));
            }
        }
        let [width, height] = size.unwrap_or([self.project.width, self.project.height]);
        if !(16..=8192).contains(&width) || !(16..=8192).contains(&height) {
            return Err("The export size must be between 16 and 8192 pixels".into());
        }
        // By all frames, not just the exported ones, so that it looks as it does when played.
        let even = self.project.even_brightness.then(|| {
            let files: Vec<String> = self.project.frames.iter().map(|f| f.file.clone()).collect();
            (store::frames_dir(&self.dir), files, self.evening.levels.clone())
        });
        let mut spec = ExportSpec {
            frames: (a..=b).filter_map(|i| self.frame_path(i)).collect(),
            gains: Vec::new(),
            fps: self.project.fps,
            width,
            height,
            format,
            out,
            name: files::safe_name(&self.project.name),
        };
        self.start_job("Exporting", true, move |progress| {
            if let Some(parent) = spec.out.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            if let Some((dir, files, mut levels)) = even {
                let mut new: Vec<String> = files.iter().filter(|f| !levels.contains_key(*f)).cloned().collect();
                new.sort();
                new.dedup();
                let found = std::sync::Mutex::new(Vec::new());
                files::measure_all(&dir, &new, &|| progress.is_cancelled(), &|file, level| {
                    found.lock().unwrap().push((file, level));
                });
                levels.extend(found.into_inner().unwrap());
                spec.gains = files::gains(files.iter(), &levels)[a..=b].to_vec();
            }
            media::export(&spec, progress).map(Done::Exported).map_err(|e| e.to_string())
        });
        Ok(())
    }

    // ---- Simulation ----

    fn simulate(&mut self, state: Simulated) -> Outcome {
        let mut project: Project = match &state.project {
            Value::Null => Project::default(),
            value => serde_json::from_value(value.clone()).map_err(|e| format!("project: {e}"))?,
        };
        let has = |name: &str| state.project.get(name).is_some();
        if state.frames > 2000 || state.overlay_frames > 2000 {
            return Err("At most 2000 frames can be simulated".into());
        }
        self.leave_project()?;
        let id = self.fresh_id();
        let dir = self.simulated_dir().join(id.to_string());
        let frames = store::frames_dir(&dir);
        let make = || -> std::io::Result<Vec<String>> {
            std::fs::create_dir_all(&frames)?;
            let (w, h) = (960, 540);
            (0..state.frames)
                .map(|i| {
                    let name = format!("{:06}.png", i + 1);
                    let file = std::fs::File::create(frames.join(&name))?;
                    let light = sim::light(i, state.flicker.clamp(0.0, 1.0));
                    files::write_png(file, w, h, &sim::frame(i, state.frames, w, h, light))?;
                    Ok(name)
                })
                .collect()
        };
        let drawn = make().map_err(|e| format!("Could not draw test frames: {e}"))?;
        project.frames.retain(|f| store::is_plain(&f.file) && frames.join(&f.file).exists());
        if !has("width") && !has("height") {
            (project.width, project.height) = (960, 540);
        }
        if !drawn.is_empty() {
            project.frames.clear();
            let (live_at, range) = (project.live_at, project.range);
            project.insert(0, drawn);
            project.live_at = if has("live_at") { live_at } else { project.frames.len() };
            project.range = range;
        }
        project.overlays.retain(|o| store::is_plain(&o.dir) && store::overlays_dir(&dir).join(&o.dir).exists());
        let clips = if state.overlay_frames > 0 { state.overlay_clips.unwrap_or(1).min(20) } else { 0 };
        for _ in 0..clips {
            let id = project.new_id();
            let folder = store::overlays_dir(&dir).join(id.to_string());
            let draw = |i: usize| {
                sim::overlay(i, state.overlay_frames, 640, 360).save(folder.join(format!("{:06}.png", i + 1)))
            };
            std::fs::create_dir_all(&folder)
                .map_err(image::ImageError::IoError)
                .and_then(|()| (0..state.overlay_frames).try_for_each(draw))
                .map_err(|e| format!("Could not draw the test overlay: {e}"))?;
            project.add_overlay(Overlay {
                id,
                name: if clips > 1 { format!("Test clip {}", project.overlays.len() + 1) } else { "Test clip".into() },
                source: "simulated".into(),
                dir: id.to_string(),
                ext: "png".into(),
                count: state.overlay_frames,
                width: 640,
                height: 360,
                fps: state.overlay_fps.unwrap_or(24.0),
                center: pt(project.aspect() / 2.0, 0.5),
                ..Default::default()
            });
        }
        if !state.words.is_empty() {
            let id = project.new_id();
            let folder = store::overlays_dir(&dir).join(id.to_string());
            let (samples, words) = sound::simulated(&state.words);
            std::fs::create_dir_all(&folder)
                .and_then(|()| sound::write_wav(&folder.join(sound::FILE), stopenmotion_sound::RATE, &samples))
                .and_then(|()| sound::save_words(&folder, &words))
                .map_err(|e| format!("Could not make the test sound: {e}"))?;
            project.add_overlay(Overlay {
                id,
                kind: Kind::Sound,
                name: "Test voice".into(),
                source: "simulated".into(),
                dir: id.to_string(),
                count: samples.len() / (stopenmotion_sound::RATE as usize / SOUND_UNITS as usize),
                fps: SOUND_UNITS,
                ..Default::default()
            });
        }
        project.name = if has("name") { project.name } else { "Simulated".into() };
        project.sanitize();
        self.enter_project(dir, project, None);
        // Its folder was made above, with the pictures in it.
        store::save(&self.dir, &self.project).map_err(|e| format!("Could not save the test project: {e}"))?;
        (self.simulated, self.on_disk) = (true, true);
        self.pos = state.pos.unwrap_or(self.project.live_at);
        self.selected = state.selected;
        self.tool = state.tool;
        self.ui = state.ui.unwrap_or_default();
        if let Some(id) = state.camera {
            self.camera_chosen = true;
            self.camera = Some(id).filter(|id| id != "none");
            self.open_camera();
        }
        self.camera_error = state.camera_error;
        if state.playing {
            self.play()?;
        }
        Ok(())
    }

    fn simulated_dir(&self) -> PathBuf {
        self.places.data.join("simulated").join(std::process::id().to_string())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Err(e) = self.leave_project() {
            self.log.add(Level::Error, "project", "save failed", json!(e));
        }
        for job in &self.jobs {
            job.progress.cancel();
        }
        // Give cancelled jobs a moment to remove what they wrote.
        let until = Instant::now() + Duration::from_secs(2);
        while !self.jobs.is_empty()
            && let Ok(message) = self.rx.recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            self.receive(message);
        }
        if !self.lost()
            && let Err(e) = self.save_now()
        {
            self.log.add(Level::Error, "project", "save failed", json!(e));
        }
        let _ = self.settings.save(&self.places.data);
        let _ = std::fs::remove_dir_all(self.simulated_dir());
        self.log.add(Level::Info, "app", "closed", Value::Null);
    }
}

/// One thread saves pictures in the order they were taken, off the UI thread.
fn start_saver(tx: Sender<Message>, wake: Wake) -> Sender<ToSave> {
    let (to_save, queue) = channel::<ToSave>();
    std::thread::spawn(move || {
        for ToSave { epoch, dir, frame } in queue {
            let result =
                files::save_capture(&dir, frame.width, frame.height, &frame.rgba).map_err(|e| e.to_string());
            if tx.send(Message::Captured { epoch, result }).is_err() {
                return;
            }
            wake();
        }
    });
    to_save
}

fn fill_overlay(
    overlay: &mut Overlay, source: &str, dir: &Path, trim: Trim, progress: &Progress,
) -> Result<(), String> {
    let mut path = files::expand(Path::new(source));
    overlay.source = source.to_owned();
    let download_dir = dir.with_extension("download");
    if is_link(source) {
        std::fs::create_dir_all(&download_dir).map_err(|e| e.to_string())?;
        let download = if overlay.is_sound() { media::download_sound } else { media::download };
        path = download(source, &download_dir, progress).map_err(|e| {
            let _ = std::fs::remove_dir_all(&download_dir);
            e.to_string()
        })?;
        progress.set(0.0);
    }
    overlay.name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let result = if overlay.is_sound() {
        let wav = dir.join(sound::FILE);
        media::extract_sound(&path, &wav, stopenmotion_sound::RATE, trim, progress)
            .map_err(|e| e.to_string())
            .and_then(|()| sound::load(dir))
            .map(|sound| {
                overlay.fps = SOUND_UNITS;
                let seconds = sound.samples.len() as f64 / stopenmotion_sound::RATE as f64;
                overlay.count = (seconds * SOUND_UNITS).round().max(1.0) as usize;
            })
    } else if path.is_dir() || files::is_image(&path) {
        files::import_sequence(&[path.clone()], dir, progress).map(|(count, ext, (width, height))| {
            (overlay.count, overlay.ext) = (count, ext);
            (overlay.width, overlay.height) = (width, height);
            // A still picture stays up; a sequence plays one picture per frame.
            overlay.looped = count == 1;
            if count == 1 {
                overlay.start = 0;
            }
        })
    } else {
        media::probe_with(&path, progress)
            .and_then(|info| {
                let frames = media::extract_frames(&path, dir, trim, OVERLAY_SIDE, progress)?;
                overlay.count = frames.len();
                (overlay.width, overlay.height, overlay.fps) = (info.width, info.height, info.fps);
                Ok(())
            })
            .map_err(|e| e.to_string())
    };
    let _ = std::fs::remove_dir_all(&download_dir);
    result
}

pub fn is_link(source: &str) -> bool {
    let start = source.trim().to_lowercase();
    start.starts_with("http://") || start.starts_with("https://")
}

/// Free to become a project folder: not there, or empty.
fn is_vacant(path: &Path) -> bool {
    match std::fs::read_dir(path) {
        Ok(mut entries) => entries.next().is_none(),
        Err(_) => !path.exists(),
    }
}

fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(|| "Untitled".into(), |n| n.to_string_lossy().into_owned())
}

pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}
