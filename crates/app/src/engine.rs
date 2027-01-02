//! The app without its interface: owns the project, camera, jobs and history, and carries out
//! [`Action`]s. Lives on one thread; slow work goes to workers that report back in [`Engine::tick`].

mod animating;
mod sketching;
mod filming;
pub mod recording;
pub mod updating;
pub mod voice;
mod watching;

use filming::{Eye, Picture, Place, Saved, Shot, start_saver};
use watching::{Kept, Looked, Watching};
use crate::compose::Composer;
use crate::action::{Action, DEFAULT_LAYOUT, Selected, Simulated, Tool, UiState};
use crate::files;
use crate::films::{self, Film};
use crate::log::{EventLog, Level};
use crate::panels::{Layout, Pane};
use crate::settings::{Places, Settings, Start};
use crate::shortcuts::Command;
use crate::sim;
use crate::sound::{self, Sound, Word};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use stopenmotion_camera::{self as camera, CameraInfo, Cameras, Invitation, Status, Stream, Taken};
use stopenmotion_core::project::{MAX_FPS, MIN_FPS, sanitize_overlay};
use stopenmotion_core::overlay::SOUND_UNITS;
use stopenmotion_core::{Angle, Frame, KeyRef, Kind, Overlay, Pictures, Project, Slot, pt::pt, store};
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
/// How often to look for cameras that were plugged in or came back.
const LOOK_AGAIN: Duration = Duration::from_secs(3);
/// Overlay clips are only looked at, so this is plenty and keeps them quick to load.
const OVERLAY_SIDE: u32 = 1920;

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
    /// What was done to it then.
    what: String,
    size: (u32, u32),
    first_angle: String,
    angles: Vec<Angle>,
    fps: f64,
    frames: Vec<Frame>,
    live_at: usize,
    range: Option<[usize; 2]>,
    shape_moves: bool,
    overlays: Vec<Overlay>,
    /// What was selected of it.
    keyed: Vec<KeyRef>,
}

struct Playback {
    since: Instant,
    from: usize,
    /// Go back to the camera afterwards.
    was_live: bool,
    /// Only this, whatever the project says about ranges and loops,
    only: Option<(usize, usize)>,
    /// this many times.
    rounds: usize,
}

/// Taking a picture again. The old one stays in the film until the new one is there, so nothing
/// can come between and leave a gap. Only the live slot moves in front of it.
struct Retake {
    /// The first frame of the picture.
    id: u64,
    /// The frame that pictures went in front of before; None = they went at the end.
    then: Option<u64>,
}

/// What was just done, to say it in large type for a moment.
pub struct Deed {
    /// A picture was taken, rather than taken away.
    pub good: bool,
    pub at: Instant,
    pub text: String,
    pub more: String,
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
    /// Where an export goes.
    out: Option<PathBuf>,
    /// The film an export reads.
    reads: Option<PathBuf>,
}

pub struct Notice {
    pub id: u64,
    pub level: Level,
    pub text: String,
    pub at: Instant,
    /// Something to show in the file manager.
    pub path: Option<PathBuf>,
    /// The number of the edit it is about, which can be undone from the message while it is the last.
    undo: Option<u64>,
    /// Takes a while to read.
    long: bool,
}

enum Done {
    /// For this angle.
    Frames(files::Imported, u64),
    /// And whether to look for words in it.
    Overlay(Box<Overlay>, bool),
    Exported(PathBuf),
    /// Of the sound in this folder of the project.
    Words { dir: String, words: sound::Words },
    /// The pictures are in the new folder, which this process has locked.
    Copied(PathBuf, Option<store::Lock>),
    /// The model that finds the word to capture by.
    VoiceModel,
    /// This version of the app is in place.
    Updated(String),
}

enum Message {
    Cameras(Vec<CameraInfo>),
    Films(Vec<Film>),
    Looked(Looked),
    Kept(Kept),
    Captured { place: Place, result: Saved },
    Job { id: u64, result: Result<Done, String> },
    Measured { run: u64, file: String, level: Option<Arc<[f32]>> },
    Sound { epoch: u64, dir: String, sound: Result<Sound, String> },
    Update(updating::Found),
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
    /// Selected keyframes. The layer that is selected is one of theirs.
    pub keyed: Vec<KeyRef>,
    /// Layers whose keyframes have lines of their own in the timeline.
    pub expanded: BTreeSet<u64>,
    pub tool: Tool,
    pub ui: UiState,
    pub settings: Settings,
    pub places: Places,
    pub log: EventLog,
    pub notices: Vec<Notice>,
    pub jobs: Vec<Job>,

    /// Pictures on disk that are not in the film, newest first, as last looked for.
    pub taken_out: Vec<PathBuf>,
    /// On the shelf, as last looked for.
    pub films: Vec<Film>,
    pub cameras: Vec<CameraInfo>,
    /// To open first, once it is known which there are.
    first_camera: Option<String>,
    /// By angle.
    eyes: BTreeMap<u64, Eye>,
    shots: VecDeque<Shot>,
    watching: Watching,
    /// The picture the set was last compared with after opening a film.
    recalled: Option<PathBuf>,
    pub shutter_at: Option<Instant>,
    /// When the timer takes the next picture, if it is on.
    pub timer_at: Option<Instant>,
    /// When the last picture was safely in the timeline.
    pub taken_at: Option<Instant>,
    pub deed: Option<Deed>,
    opener: Arc<Cameras>,
    /// Phones that are or were connected.
    phones: Vec<CameraInfo>,
    looked_at: Instant,
    /// Whether the user asked for the look for cameras that is going on.
    asked_to_look: bool,
    camera_chosen: bool,
    listing: bool,
    /// While one frame is being taken again.
    retake: Option<Retake>,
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
    /// While the microphone is recorded.
    take: Option<recording::Take>,
    /// While it listens for the word that takes a frame.
    voice: Option<voice::Voice>,
    updates: updating::Updates,
    /// The app is to close and open again.
    restarting: bool,
    silent: bool,
    /// Whether the picture before is shown instead.
    flipped: bool,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    undo_key: Option<(String, Instant)>,
    /// Counts the presses of the mouse button, and whether it is down: what is dragged undoes at once.
    pub gesture: (u64, bool),
    /// During which one the last edit was.
    edited_in: u64,
    /// How many pictures the last edit has deleted.
    deleted: usize,
    /// The exports that run or wait, by the order in which they were asked for.
    exports: Turns,
    /// Goes up with every edit, for messages that offer to undo one.
    edits: u64,
    dirty: Option<Instant>,
    settings_dirty: Option<Instant>,
    simulated: bool,
    next_id: u64,
    wake: Wake,
    tx: Sender<Message>,
    rx: Receiver<Message>,
    to_save: Sender<(Place, Picture)>,
}

impl Engine {
    pub fn new(options: Options, wake: Wake) -> Engine {
        let Options { places, camera, open, silent } = options;
        let settings = Settings::load(&places.data);
        // The logs are in it, too.
        let _ = store::create_private_dir(&places.data);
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
            keyed: Vec::new(),
            expanded: BTreeSet::new(),
            tool: Tool::Select,
            ui: UiState {
                inspector: settings.inspector,
                simple: settings.simple,
                timeline_zoom: settings.timeline_zoom,
                ..Default::default()
            },
            log: EventLog::new(Some(&places.data.join("logs"))),
            notices: Vec::new(),
            jobs: Vec::new(),
            films: Vec::new(),
            taken_out: Vec::new(),
            cameras: Vec::new(),
            first_camera: camera.or_else(|| settings.camera.clone()),
            eyes: BTreeMap::new(),
            shots: VecDeque::new(),
            watching: Watching::default(),
            recalled: None,
            shutter_at: None,
            timer_at: None,
            taken_at: None,
            deed: None,
            opener: Arc::default(),
            phones: Vec::new(),
            looked_at: Instant::now(),
            asked_to_look: false,
            camera_chosen: false,
            listing: false,
            retake: None,
            evening: Evening::default(),
            sounds: HashMap::new(),
            loading_sounds: 0,
            player: Player::new(silent),
            mix: None,
            stepped: None,
            sound_problem: None,
            playback: None,
            take: None,
            voice: None,
            updates: updating::Updates::new(silent),
            restarting: false,
            silent,
            flipped: false,
            undo: Vec::new(),
            redo: Vec::new(),
            undo_key: None,
            gesture: (0, false),
            edited_in: 0,
            deleted: 0,
            exports: Turns::default(),
            edits: 0,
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
        // Listing the fonts takes a moment, which nobody should notice.
        engine.asked_to_look = true;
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
    /// What to paint: the picture before the slot while it is flipped to, or else the slot.
    pub fn seen(&self) -> Slot {
        self.flipped_to().map_or(self.slot(), Slot::Frame)
    }
    pub fn flipped_to(&self) -> Option<usize> {
        if !self.flipped || self.playing() || self.retaking() {
            return None;
        }
        match self.slot() {
            Slot::Live => self.project.live_at,
            Slot::Frame(i) => self.project.held(i).0,
            Slot::Empty(_) => 0,
        }
        .checked_sub(1)
    }
    /// While a frame is taken again and it is flipped to: what it had before.
    pub fn flipped_to_old(&self) -> Option<PathBuf> {
        self.old_picture().filter(|_| self.flipped && self.slot() == Slot::Live)
    }
    /// Whether another picture is shown than the one at the playhead.
    pub fn flipped(&self) -> bool {
        self.flipped_to().is_some() || self.flipped_to_old().is_some()
    }
    pub fn can_flip(&self) -> bool {
        self.retaking() || self.project.frame_near(self.slot()).is_some()
    }
    pub fn retaking(&self) -> bool {
        self.retake.is_some()
    }
    /// The first frame of the picture that is being taken again.
    pub fn retaken(&self) -> Option<usize> {
        let id = self.retake.as_ref()?.id;
        self.project.frames.iter().position(|f| f.id == id)
    }
    /// First and last time that playback goes through.
    pub fn playing_span(&self) -> Option<(usize, usize)> {
        self.playback.as_ref().and_then(|p| p.only).or_else(|| self.project.play_span())
    }
    fn loops(&self) -> bool {
        self.project.looped && self.playback.as_ref().is_none_or(|p| p.only.is_none())
    }
    /// Whether playback is of the film alone, as it would be exported.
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
        self.frame_path_of(index, self.project.view)
    }
    /// The picture of a frame from an angle. While playing, gaps are filled as in an export.
    pub fn frame_path_of(&self, index: usize, angle: u64) -> Option<PathBuf> {
        let file = if self.playing() {
            self.project.film_at(index, angle)
        } else {
            self.project.frames.get(index)?.picture(angle)
        };
        Some(store::frames_dir(&self.dir).join(file?))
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
    /// For how many seconds a sound goes on after the last picture, where the film cuts it off.
    pub fn sound_cut_off(&self) -> f64 {
        let end = self.project.film_length(self.project.view) as f64 / self.project.fps;
        self.exported_sound().iter().filter(|h| h.start < end && h.end < 1e8).map(|h| h.end - end).fold(0.0, f64::max)
    }
    /// Whether a sound begins only after the last picture.
    pub fn sound_unheard(&self) -> bool {
        let end = self.project.film_length(self.project.view) as f64 / self.project.fps;
        self.exported_sound().iter().any(|h| h.start >= end)
    }
    /// The picture that is being replaced, from the angle that is shown.
    pub fn old_picture(&self) -> Option<PathBuf> {
        let id = self.retake.as_ref()?.id;
        let old = self.project.frames.iter().find(|f| f.id == id)?.picture(self.project.view)?;
        Some(store::frames_dir(&self.dir).join(old))
    }
    /// Whether there is anything to be heard in the film.
    pub fn has_sound(&self) -> bool {
        !self.exported_sound().is_empty()
    }
    /// The key of a command as it is shown; empty if it has none.
    pub fn key(&self, command: Command) -> String {
        self.settings.shortcuts.label(command)
    }
    /// A hint with the key after it.
    pub fn hint(&self, text: &str, command: Command) -> String {
        self.settings.shortcuts.hint(text, command)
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
    /// How phones can connect; None when they are not being waited for.
    pub fn invitation(&self) -> Option<Invitation> {
        self.opener.invitation()
    }
    /// True when nothing is going on in the background.
    pub fn idle(&self) -> bool {
        self.jobs.is_empty() && self.captures_pending() == 0 && !self.asked_to_look && self.measuring() == 0 && !self.loading_sound()
    }
    /// How long until playback shows its next frame.
    pub fn next_frame_in(&self) -> Option<Duration> {
        let p = self.playback.as_ref()?;
        let gone = p.since.elapsed().as_secs_f64() * self.project.fps;
        Some(Duration::from_secs_f64((1.0 - gone.fract()) / self.project.fps))
    }

    pub fn state(&self) -> Value {
        let mut camera = self.camera_state(self.project.view);
        camera["available"] = self.cameras.iter().map(|c| json!({
            "id": filming::plain_id(&c.id), "name": c.name, "kind": format!("{:?}", c.kind).to_lowercase(),
        })).collect();
        // Agents hand on what they read to whoever runs them.
        let mut settings = self.settings.clone();
        settings.network_cameras.iter_mut().chain(&mut settings.camera).for_each(|id| *id = filming::plain_id(id));
        json!({
            "dir": self.dir,
            "project": self.project,
            "playhead": { "pos": self.pos, "slot": self.slot() },
            "playing": self.playing(),
            "flipped": self.flipped_to(),
            "retaking": self.retaking(),
            "recording": self.recording().map(|r| match r {
                recording::Listening::Opening => json!("opening"),
                recording::Listening::Running { seconds, level } => json!({ "seconds": seconds, "level": level }),
                recording::Listening::Failed(why) => json!({ "failed": why }),
            }),
            "noticed": self.watch_state(),
            "timer": self.timer_at.map(|at| at.saturating_duration_since(Instant::now()).as_secs_f64()),
            "voice_trigger": self.voice_state(),
            "plays": self.project.play_span().map(|(a, b)| [a, b]),
            "picked": self.picked.map(|(a, b)| [a, b]),
            "selected": self.selected,
            "selected_keyframes": self.keyed,
            "expanded_layers": self.expanded,
            "tool": self.tool,
            "ui": self.ui,
            "camera": camera,
            "angles": self.cameras_state(),
            "phones": match self.invitation() {
                None => json!("not invited"),
                Some(Invitation::Starting) => json!("starting"),
                Some(Invitation::Failed(why)) => json!({ "failed": why }),
                Some(Invitation::Ready { url, warns, note, blocked }) => json!({ "url": url, "warns": warns, "note": note, "blocked_by_firewall": blocked }),
            },
            "brightness_gains": self.project.even_brightness.then(|| {
                (0..self.project.frames.len()).map(|i| self.frame_gain(i)).collect::<Vec<_>>()
            }),
            "sounding": self.mix.as_ref().map(|m| m.clips.len()),
            "words": self.words_state(),
            "shortcuts": self.settings.shortcuts.list(),
            "films": self.films.iter().map(|f| json!({ "path": f.path, "name": f.name, "exposures": f.pictures, "seconds": f.seconds })).collect::<Vec<_>>(),
            "taken_out": self.taken_out.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy()).collect::<Vec<_>>(),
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
            "settings": settings,
            "update": self.update_state(),
            "log_file": self.log.path,
        })
    }

    /// What an agent wants to know first, in few words.
    pub fn summary(&self) -> Value {
        let p = &self.project;
        let layers = p.front_first().into_iter().map(|o| {
            json!({
                "id": o.id, "name": o.name, "kind": o.kind, "row": o.row, "start": o.start, "end": o.end(p.fps),
                "visible": o.visible, "exported": o.in_film(), "locked": o.locked, "parent": o.parent,
                "sketches_on": o.sketch.as_ref().map(|s| s.sketches.iter().map(|d| o.start + d.at).collect::<Vec<_>>()),
                "keyframes": o.keyframes.animated().map(|p| (p.name().to_lowercase(), json!(o.keyframes[p].len()))).collect::<serde_json::Map<_, _>>(),
            })
        });
        let markers = p.frames.iter().enumerate().filter_map(|(i, f)| Some(json!({ "frame": i, "note": f.pin.as_ref()? })));
        let (width, height) = p.size();
        json!({
            "project": {
                "name": p.name, "folder": self.dir, "fps": p.fps, "frames": p.frames.len(), "exposures": p.picture_count(),
                "seconds": (p.film_length(p.view) as f64 / p.fps * 1000.0).round() / 1000.0, "frame_size": [width, height],
                "shoot_on": p.per_picture, "aspect_ratio": p.shape, "in_out": p.range, "onion_skinning": p.onion.enabled,
                "deflicker": p.even_brightness,
            },
            "playhead": match self.slot() {
                Slot::Live => json!("live"),
                Slot::Frame(i) => json!({ "frame": i }),
                Slot::Empty(_) => json!({ "after_the_film": self.pos }),
            },
            "captures_go_before_frame": Some(p.live_at).filter(|at| *at < p.frames.len()),
            "playing": self.playing(),
            "retaking": self.retaking(),
            "recording": self.recording().is_some(),
            "timer_running": self.timer_at.is_some(),
            "voice_trigger": self.voice_state(),
            "camera": self.camera_state(p.view),
            "angles": p.angle_ids().skip_while(|_| p.angles.is_empty()).map(|a| json!({ "angle": a, "name": p.angle_name(a), "shown": a == p.view })).collect::<Vec<_>>(),
            "layers": layers.collect::<Vec<_>>(),
            "markers": markers.collect::<Vec<_>>(),
            "selected": self.selected,
            "jobs": self.jobs.iter().map(|j| json!({ "id": j.id, "label": j.label, "progress": j.progress.get() })).collect::<Vec<_>>(),
            "notices": self.notices.iter().map(|n| json!({ "id": n.id, "level": n.level, "text": n.text })).collect::<Vec<_>>(),
            "dialog": self.ui.dialog,
            "can_undo": self.can_undo(),
            "can_redo": self.can_redo(),
            "app": {
                "pid": std::process::id(), "version": env!("CARGO_PKG_VERSION"), "development": cfg!(debug_assertions),
                "projects_folder": self.places.projects, "update": self.update_state(),
            },
        })
    }

    // ---- Doing ----

    /// Carries out an action. A failure is logged and shown to the user as well as returned.
    pub fn dispatch(&mut self, action: Action) -> Outcome {
        let mut data = action.in_short();
        let name = action.name();
        if let Some(fields) = data.as_object_mut() {
            fields.remove("type");
            // Addresses of cameras can contain a password.
            for key in ["id", "address"] {
                if let Some(value) = fields.get_mut(key)
                    && let Some(address) = value.as_str().filter(|v| v.contains("://"))
                {
                    *value = json!(camera::without_password(address));
                }
            }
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

    /// So that what was just moved or opened can be seen.
    fn show_side_panels(&mut self, panel: Pane) {
        if self.settings.panels.window_of(panel).is_none() {
            (self.ui.inspector, self.settings.inspector) = (true, true);
        }
        self.settings_dirty = Some(Instant::now());
    }

    fn apply(&mut self, mut action: Action) -> Outcome {
        if self.take.is_some()
            && !action.is_about_panels()
            && !matches!(action, Action::StartRecording | Action::StopRecording { .. } | Action::Ui { .. } | Action::Dismiss { .. } | Action::RefreshCameras | Action::Flip { .. })
        {
            // The film runs along with the voice. Whatever interferes with that ends the recording,
            // which is kept: it is more likely to be missed than unwanted.
            if matches!(action, Action::Capture) {
                return Err("Stop the recording first".into());
            }
            self.keep_recording();
            if matches!(action, Action::Stop | Action::TogglePlay) {
                return Ok(());
            }
        }
        if let Action::MoveFrames { pos, .. } = &mut action
            && self.retaking()
        {
            // It counts the live slot, which goes back to its place first.
            let time = self.project.time_at(*pos as i64);
            self.end_retake();
            *pos = self.project.pos_at(time) as usize;
        }
        // What rearranges the film goes by where things really are.
        if matches!(
            action,
            Action::DeleteFrames { .. }
                | Action::DuplicateFrames { .. }
                | Action::SetLivePosition { .. }
                | Action::ImportFrames { .. }
                | Action::AddAngle { .. }
                | Action::RemoveAngle { .. }
        ) {
            self.end_retake();
        }
        match action {
            Action::RefreshCameras => {
                self.asked_to_look = true;
                self.list_cameras();
            }
            Action::InvitePhones { on } => {
                if on {
                    self.opener.invite(self.wake.clone());
                } else {
                    self.opener.stop_inviting();
                    let phones: Vec<_> = std::mem::take(&mut self.phones).into_iter().map(|p| p.id).collect();
                    self.let_go(&phones);
                }
            }
            Action::AddNetworkCamera { address } => {
                let camera = camera::network_camera(&address)?;
                let id = camera.id.clone();
                if !self.settings.network_cameras.contains(&id) {
                    self.settings.network_cameras.push(id.clone());
                    self.cameras.push(camera);
                }
                return self.dispatch(Action::SelectCamera { id: Some(id) });
            }
            Action::RemoveNetworkCamera { address } => {
                let address = self.whole_id(address);
                self.settings.network_cameras.retain(|a| *a != address);
                self.settings_dirty = Some(Instant::now());
                self.let_go(&[address]);
            }
            Action::SelectCamera { id } => return self.choose_camera(self.project.view, id),
            Action::AddAngle { camera, name } => return self.add_angle(camera, name),
            Action::ShowAngle { angle } => return self.show_angle(angle),
            Action::RenameAngle { angle, name } => {
                let name = name.trim().to_owned();
                if name.is_empty() || !self.project.has_angle(angle) {
                    return Err("An angle needs a name".into());
                }
                self.edit("rename angle");
                match self.project.angles.iter_mut().find(|a| a.id == angle) {
                    Some(a) => a.name = name,
                    None => self.project.first_angle = name,
                }
            }
            Action::RemoveAngle { angle } => {
                if angle == 0 || !self.project.has_angle(angle) {
                    return Err("Only angles you have added can be removed".into());
                }
                self.edit("remove angle");
                self.project.remove_angle(angle);
                self.angle_changed();
            }
            Action::Capture => {
                let result = self.capture();
                if result.is_err() {
                    self.sound_out(sound::failed());
                }
                return result;
            }
            Action::SetTimer { seconds: None } => self.timer_at = None,
            Action::SetTimer { seconds: Some(seconds) } => {
                if !(1.0..=86_400.0).contains(&seconds) {
                    return Err("The timer goes from 1 second to a day".into());
                }
                self.settings.timer = seconds;
                self.settings_dirty = Some(Instant::now());
                self.go(self.project.live_at);
                self.timer_at = Some(Instant::now() + Duration::from_secs_f64(seconds));
            }
            Action::SetVoiceTrigger { on, word } => return self.set_voice(on, word),
            Action::SimulateSpeech { text } => {
                if self.voice.is_none() {
                    return Err("The voice trigger is off".into());
                }
                self.hear(text);
            }
            Action::SetWatch { on } => {
                self.settings.watch = on;
                self.settings_dirty = Some(Instant::now());
                self.forget_look();
                self.recalled = None;
            }
            Action::CollapseSection { section, on } => {
                if !crate::ui::SECTIONS.iter().any(|s| s.1 == section) {
                    return Err(format!("There is no section {section}"));
                }
                if on { self.settings.collapsed.insert(section) } else { self.settings.collapsed.remove(&section) };
                self.settings_dirty = Some(Instant::now());
            }
            Action::MovePanel { panel, to, group } => {
                self.settings.panels.move_to(panel, group, to)?;
                self.show_side_panels(panel);
            }
            Action::ShowPanel { panel, on } => {
                self.settings.panels.show(panel, on)?;
                if on {
                    if let Some((_, section)) = crate::ui::SECTIONS.iter().find(|s| s.0 == panel) {
                        self.settings.collapsed.remove(*section);
                    }
                    self.show_side_panels(panel);
                }
                self.settings_dirty = Some(Instant::now());
            }
            Action::CollapsePanels { panel, on } => {
                let with_viewer = self.settings.panels.tree_of(panel).group_of(panel).is_some_and(|g| g.panels.contains(&Pane::Viewer));
                if on && with_viewer && self.take.is_some() {
                    // A microphone that listens has to be seen.
                    return Err("Stop the recording first".into());
                }
                self.settings.panels.collapse(panel, on)?;
                self.settings_dirty = Some(Instant::now());
            }
            Action::StackPanels { panel, on } => {
                self.settings.panels.stack(panel, on)?;
                if let Some((_, section)) = crate::ui::SECTIONS.iter().find(|s| on && s.0 == panel) {
                    // What was seen as a tab is still seen.
                    self.settings.collapsed.remove(*section);
                }
                self.settings_dirty = Some(Instant::now());
            }
            Action::SizePanels { window, path, sizes } => {
                self.settings.panels.size(window, &path, &sizes)?;
                self.settings_dirty = Some(Instant::now());
            }
            Action::PlaceWindow { window, at, size } => {
                let placed = self.settings.panels.windows.iter_mut().find(|w| w.id == window).ok_or("There is no such window")?;
                (placed.at, placed.size) = (at, size);
                self.settings.panels.sanitize();
                self.settings_dirty = Some(Instant::now());
            }
            Action::CloseWindow { window } => {
                self.settings.panels.windows.retain(|w| w.id != window);
                self.settings_dirty = Some(Instant::now());
            }
            Action::SaveLayout { name } => {
                let name = name.trim().to_owned();
                if name.is_empty() || name == DEFAULT_LAYOUT {
                    return Err("Choose another name".into());
                }
                let layout = Layout { name: name.clone(), panels: self.settings.panels.clone(), collapsed: self.settings.collapsed.clone() };
                match self.settings.layouts.iter_mut().find(|l| l.name == name) {
                    Some(old) => *old = layout,
                    None => self.settings.layouts.push(layout),
                }
                self.settings.layout = Some(name);
                self.settings_dirty = Some(Instant::now());
            }
            Action::UseLayout { name } => {
                match &name {
                    None => (self.settings.panels, self.settings.collapsed) = Default::default(),
                    Some(name) => {
                        let layout = self.settings.layouts.iter().find(|l| l.name == *name).ok_or(format!("There is no layout {name}"))?;
                        (self.settings.panels, self.settings.collapsed) = (layout.panels.clone(), layout.collapsed.clone());
                    }
                }
                self.settings.layout = name;
                (self.ui.inspector, self.settings.inspector) = (true, true);
                self.settings_dirty = Some(Instant::now());
            }
            Action::DeleteLayout { name } => {
                let before = self.settings.layouts.len();
                self.settings.layouts.retain(|l| l.name != name);
                if self.settings.layouts.len() == before {
                    return Err(format!("There is no layout {name}"));
                }
                // The panels stay as they are.
                self.settings.layout = self.settings.layout.take().filter(|l| *l != name);
                self.settings_dirty = Some(Instant::now());
            }
            Action::CheckForUpdates => self.look_for_updates(true)?,
            Action::InstallUpdate => self.install_update()?,
            Action::Restart => self.restart()?,
            Action::SetUpdateChecks { on } => {
                self.settings.updates = on;
                self.settings_dirty = Some(Instant::now());
            }
            Action::AllowAgents { on } => {
                self.settings.agents = on;
                self.settings_dirty = Some(Instant::now());
            }
            Action::SetClick { on } => {
                self.settings.click = on;
                self.settings_dirty = Some(Instant::now());
                self.sound_out(sound::click());
            }

            Action::Goto { pos } => self.go(pos),
            Action::GotoFrame { frame } => {
                if frame >= self.project.frames.len() {
                    return Err(format!("There is no frame {}", frame + 1));
                }
                self.go(self.project.pos_of(Slot::Frame(frame)));
            }
            Action::GotoLive => {
                // What was chosen before is not what one is here for, and Delete goes by it.
                self.selected = Selected::None;
                self.go(self.project.live_at);
            }
            Action::Step { by } => self.go(self.pos.saturating_add_signed(by as isize)),
            Action::Play => return self.play(),
            Action::Stop => self.stop(),
            Action::TogglePlay if self.playing() => self.stop(),
            Action::TogglePlay => return self.play(),
            Action::PlayEnd => {
                let end = self.project.live_at.checked_sub(1).ok_or("Capture a frame first")?;
                let span = ((end + 1).saturating_sub(self.project.fps.round().max(2.0) as usize), end);
                self.start_playback(span.0, true, Some(span));
            }
            Action::Watch => {
                let last = self.project.film_length(self.project.view).checked_sub(1).ok_or("Capture a frame first")?;
                self.go(self.project.live_at);
                self.start_playback(0, true, Some((0, last)));
                // A film of half a second is over before one has looked.
                let seconds = (last + 1) as f64 / self.project.fps;
                if let Some(playback) = &mut self.playback {
                    playback.rounds = (3.0 / seconds).ceil().clamp(1.0, 6.0) as usize;
                }
            }
            Action::Flip { on } => self.flipped = on,
            Action::SetFps { fps } => {
                if !fps.is_finite() || !(MIN_FPS..=MAX_FPS).contains(&fps) {
                    return Err(format!("The frame rate must be between {MIN_FPS} and {MAX_FPS}"));
                }
                if fps != self.project.fps {
                    self.edit("fps");
                    self.rearrange(|p| p.set_fps(fps));
                    self.go_on_from_here();
                }
            }
            Action::HoldAll { frames } => {
                self.end_retake();
                self.edit("hold all");
                self.project.hold_all(frames);
                self.project.per_picture = frames;
                self.project.sanitize();
                self.go(self.project.live_at);
            }
            Action::SetPerPicture { frames } => {
                self.project.per_picture = frames;
                self.project.sanitize();
                self.changed();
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
                    && (a > b || b >= self.project.film_length(self.project.view))
                {
                    return Err("The range must be within the film".into());
                }
                self.edit("range");
                self.project.range = range;
            }

            Action::SelectFrames { range } => {
                self.halt();
                let n = self.project.frames.len();
                // Held pictures are picked whole.
                self.picked = range
                    .map(|[a, b]| (a.min(b), a.max(b)))
                    .filter(|(_, b)| *b < n)
                    .map(|(a, b)| (self.project.held(a).0, self.project.held(b).1));
            }
            Action::DeleteFrames { from, to } => {
                self.check_frames(from, to)?;
                let was = self.slot();
                let before = self.project.picture_count();
                // Several in quick succession are one edit, which one undo takes back.
                if !self.edit("delete") {
                    self.deleted = 0;
                }
                self.project.note_taken_out(from, to);
                self.project.remove(from, to);
                self.deleted += before.saturating_sub(self.project.picture_count());
                let text = match self.deleted {
                    0 | 1 => "Frame deleted".to_owned(),
                    n => format!("{n} frames deleted"),
                };
                self.deed = Some(Deed { at: Instant::now(), text: text.clone(), more: String::new(), good: false });
                self.offer_undo("frames deleted", text);
                self.picked = None;
                self.pos = self.project.pos_of(match was {
                    Slot::Frame(i) if i > to => Slot::Frame(i - (to - from + 1)),
                    Slot::Frame(i) if i >= from => match self.project.frames.len() {
                        0 => Slot::Live,
                        n => Slot::Frame(from.min(n - 1)),
                    },
                    other => other,
                });
                // The next Delete is about the picture that is there now, not about something that was
                // selected before.
                self.selected = Selected::None;
                self.picked = match self.slot() {
                    Slot::Frame(i) => Some(self.project.held(i)),
                    _ => None,
                };
            }
            Action::DuplicateFrames { from, to } => {
                self.check_frames(from, to)?;
                self.check_not_copying()?;
                let dir = store::frames_dir(&self.make_dir()?);
                let mut made = Vec::new();
                let mut project = self.project.clone();
                let copies = project.duplicate(from, to, |pictures| {
                    let copy = |(angle, file): (&u64, &String)| {
                        made.push(files::copy_picture(&dir, file)?);
                        Ok((*angle, made[made.len() - 1].clone()))
                    };
                    pictures.iter().map(copy).collect::<std::io::Result<_>>()
                });
                let (first, last) = copies.map_err(|e| {
                    made.iter().for_each(|file| drop(std::fs::remove_file(dir.join(file))));
                    format!("The frame could not be copied: {e}")
                })?;
                self.edit("duplicate");
                self.project = project;
                // Several are picked, so that they can be moved at once.
                self.picked = (self.project.held(first).1 < last).then_some((first, last));
                self.pos = self.project.pos_of(Slot::Frame(first));
            }
            Action::Hold { frame, frames } => {
                let i = frame.or(self.project.frame_near(self.slot())).ok_or("Capture a frame first")?;
                self.check_frames(i, i)?;
                let (first, last) = self.project.held(i);
                let frames = frames.clamp(1, stopenmotion_core::holds::MAX_HOLD);
                if frames != last - first + 1 {
                    let was = self.slot();
                    self.edit(&format!("hold {}", self.project.frames[first].id));
                    self.project.hold(i, frames);
                    self.pos = self.project.pos_of(match was {
                        Slot::Frame(at) if at > last => Slot::Frame(at + frames - (last - first + 1)),
                        Slot::Frame(at) if at >= first => Slot::Frame(at.min(first + frames - 1)),
                        other => other,
                    });
                    self.picked = matches!(was, Slot::Frame(_)).then_some((first, first + frames - 1));
                }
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
                let first = self.project.held(frame).0;
                self.end_retake();
                self.halt();
                let then = self.project.frames.get(self.project.live_at).map(|f| f.id);
                self.retake = Some(Retake { id: self.project.frames[first].id, then });
                self.project.live_at = first;
                self.pos = first;
                (self.picked, self.selected, self.deed) = (None, Selected::None, None);
                self.forget_look();
            }
            Action::ListTakenOut => {
                self.taken_out = files::unused(&store::frames_dir(&self.dir), &self.project);
            }
            Action::PutBack { file } => {
                let path = store::frames_dir(&self.dir).join(&file);
                if !store::is_plain(&file) || !path.is_file() {
                    return Err("That frame is not there".into());
                }
                self.end_retake();
                let at = match self.slot() {
                    Slot::Frame(i) => self.project.held(i).1 + 1,
                    _ => self.project.live_at,
                };
                self.edit("put back");
                let at = self.project.put_back(&file, at);
                self.taken_out = files::unused(&store::frames_dir(&self.dir), &self.project);
                // To see where it went.
                self.go(self.project.pos_of(Slot::Frame(at)));
            }
            Action::KeepOld => {
                let id = self.retake.as_ref().ok_or("No retake in progress")?.id;
                self.end_retake();
                let first = self.project.frames.iter().position(|f| f.id == id).unwrap_or(0);
                self.go(self.project.pos_of(Slot::Frame(first)));
            }
            Action::Pin { frame, note } => {
                let at = match self.slot() {
                    Slot::Frame(i) => Some(i),
                    _ => None,
                };
                let i = frame.or(at).ok_or("Go to a frame first")?;
                self.check_frames(i, i)?;
                self.edit(&format!("pin {}", self.project.frames[self.project.held(i).0].id));
                self.project.pin(i, note);
            }
            Action::NextPin => {
                let here = match self.slot() {
                    Slot::Frame(i) => Some(i),
                    _ => None,
                };
                let i = self.project.next_pin(here).ok_or("No markers. Press M on a frame to add one.")?;
                self.go(self.project.pos_of(Slot::Frame(i)));
            }
            Action::SetLivePosition { at } => {
                self.edit("live");
                self.project.live_at = at.min(self.project.frames.len());
                self.pos = self.project.live_at;
                self.picked = None;
            }
            Action::ImportFrames { paths } => {
                self.check_not_copying()?;
                let paths: Vec<PathBuf> = paths.iter().map(|p| files::expand(p)).collect();
                let dir = store::frames_dir(&self.make_dir()?);
                let angle = self.project.view;
                self.start_job("Importing images", false, move |progress| {
                    files::import_images(&paths, &dir, progress).map(|done| Done::Frames(done, angle))
                });
            }

            Action::SetShape { shape, at } => {
                (self.project.shape, self.project.shape_at) = (shape, at);
                self.project.sanitize();
                self.changed();
            }
            Action::MoveShape { on } => {
                self.edit("shape moves");
                self.project.shape_moves = on;
            }
            Action::SetPart { frame, at } => {
                self.check_frames(frame, frame)?;
                self.edit(&format!("part {}", self.project.frames[self.project.held(frame).0].id));
                self.project.set_part(frame, at.filter(|at| at.is_finite()).map(|at| at.clamp(0.0, 1.0)));
            }
            Action::SetGrid { lines } => {
                self.project.grid = lines.map(|n| n.min(stopenmotion_core::project::MAX_GRID));
                self.changed();
            }
            Action::ShowGrid { on } => {
                self.project.show_grid = on;
                self.changed();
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
            Action::ShowOverlays { on } => {
                self.project.show_overlays = on;
                self.changed();
            }
            Action::ImportOverlay { source, sound, words, start, duration, at } => {
                let at = at.unwrap_or_else(|| {
                    let live = self.slot() == Slot::Live;
                    // Behind the last picture is seldom where the first sound belongs.
                    let first = !self.project.overlays.iter().any(|o| o.is_sound());
                    let sound = sound || files::is_sound(Path::new(&source));
                    if live && first && sound { 0 } else { self.project.time_of(self.slot()) }
                });
                return self.import_overlay(source, sound, words, Trim { start, duration }, at);
            }
            Action::StartRecording => {
                self.start_recording()?;
                // Its line has to be seen.
                self.settings.panels.show(Pane::Viewer, true)?;
            }
            Action::StopRecording { keep } => return self.stop_recording(keep),
            Action::FindWords { id } => {
                let clip = self.project.overlay(id).filter(|o| o.is_sound());
                let dir = clip.ok_or("There is no such audio clip")?.dir.clone();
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
                if overlay.id == 0 && overlay.is_sketch() {
                    self.add_sketch_layer(overlay, "new overlay sketch");
                    return Ok(());
                }
                sanitize_overlay(&mut overlay);
                if overlay.id == 0 && overlay.is_path() {
                    self.edit("new overlay");
                    let number = self.project.overlays.iter().filter(|o| o.is_path()).count() + 1;
                    overlay.id = self.project.new_id();
                    overlay.angle = self.project.view;
                    if overlay.name.is_empty() {
                        overlay.name = format!("Path {number}");
                    }
                    (self.selected, self.picked) = (Selected::Overlay(overlay.id), None);
                    self.project.show_overlays = true;
                    self.project.add_overlay(overlay);
                    return Ok(());
                }
                let i = self.project.overlays.iter().position(|o| o.id == overlay.id);
                let i = i.ok_or("There is no such layer")?;
                let old = &self.project.overlays[i];
                // Where its pictures are is not up for change; a script may leave it out.
                overlay = Overlay {
                    kind: old.kind,
                    angle: old.angle,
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
                if let Some(why) = Engine::is_moving(old, &overlay) {
                    return Err(why);
                }
                let how = |o: &Overlay| (o.center, o.scale, o.rotation % 360.0, o.opacity, o.anchor, o.keyframes.clone(), o.sketch.clone());
                if old.locked && overlay.locked && how(old) != how(&overlay) {
                    return Err(format!("{} is locked. Unlock it first.", old.name));
                }
                if overlay.parent != old.parent {
                    return Err("Use set_parent for that: it keeps the layer where it is".into());
                }
                if *old != overlay {
                    let (id, was_still) = (overlay.id, old.keyframes.is_empty());
                    self.edit(&format!("overlay {id}"));
                    self.rearrange(|p| p.put_overlay(overlay));
                    if was_still && self.project.overlay(id).is_some_and(|o| !o.keyframes.is_empty()) {
                        self.expanded.insert(id);
                    }
                }
            }
            Action::MoveLayer { row, to } => {
                if row.max(to) >= self.project.rows() {
                    return Err("There is no such layer".into());
                }
                if row != to {
                    self.edit("move overlay");
                    self.project.move_row(row, to);
                }
            }
            Action::SetLayer { row, visible, locked, export } => {
                if row >= self.project.rows() {
                    return Err("There is no such layer".into());
                }
                if export == Some(true) && self.project.overlays.iter().any(|o| o.row == row && o.is_path()) {
                    return Err("A motion path is a guide. It cannot be in the film".into());
                }
                self.edit(&format!("overlay layer {row}"));
                for o in self.project.overlays.iter_mut().filter(|o| o.row == row) {
                    o.visible = visible.unwrap_or(o.visible);
                    o.locked = locked.unwrap_or(o.locked);
                    o.set_in_film(export.unwrap_or(o.in_film()));
                }
            }
            Action::MoveOverlay { id, start, row } => {
                let old = self.unlocked(id)?.clone();
                let place = self.project.place(id, start, row.unwrap_or(old.row)).filter(|p| {
                    p.new_row || (p.start, p.row) != (old.start, old.row)
                });
                if let Some(place) = place {
                    self.edit("move overlay");
                    self.rearrange(|p| p.move_overlay(id, place));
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
            Action::DuplicateOverlay { id } => {
                self.project.overlay(id).ok_or("There is no such layer")?;
                self.edit("duplicate overlay");
                if let Some(new) = self.project.duplicate_overlay(id) {
                    if self.expanded.contains(&id) {
                        self.expanded.insert(new);
                    }
                    (self.selected, self.picked) = (Selected::Overlay(new), None);
                    self.keyed.clear();
                }
            }
            Action::DeleteOverlay { id } => {
                let clip = self.unlocked(id)?;
                let name = clip.name.clone();
                self.edit("delete overlay");
                let time = self.time();
                self.project.delete_overlay(id, time);
                self.offer_undo("overlay deleted", format!("{name} deleted"));
            }
            Action::Select { item } => {
                // Go to the angle it belongs to.
                let angle = match item {
                    Selected::Overlay(id) => self.project.overlay(id).filter(|o| !o.is_sound()).map(|o| o.angle),
                    Selected::None => None,
                };
                if let Some(angle) = angle {
                    self.show_angle(angle)?;
                }
                self.selected = item;
                self.keyed.clear();
                // One cannot draw on any other.
                if self.tool == Tool::Draw && self.chosen().is_some_and(|o| !o.is_sketch()) {
                    self.tool = Tool::Select;
                }
                // Delete goes by what was picked last.
                if item != Selected::None {
                    self.picked = None;
                }
            }
            Action::SetKeyframe { .. }
            | Action::PutKeyframes { .. }
            | Action::SelectKeyframes { .. }
            | Action::MoveKeyframes { .. }
            | Action::DeleteKeyframes { .. }
            | Action::InterpolateKeyframes { .. }
            | Action::EaseKeyframes { .. }
            | Action::ClearKeyframes { .. }
            | Action::StepKeyframe { .. }
            | Action::SetParent { .. }
            | Action::SetAnchorPoint { .. }
            | Action::ExpandLayer { .. } => return self.animate(action),
            Action::Draw { .. }
            | Action::Erase { .. }
            | Action::MoveSketch { .. }
            | Action::DeleteSketch { .. }
            | Action::HoldSketch { .. }
            | Action::ExposeSketches { .. }
            | Action::SetBrush { .. } => return self.draw(action),
            Action::SetTool { tool } => {
                self.tool = tool;
                if tool == Tool::Pen {
                    self.project.show_overlays = true;
                    self.selected = Selected::None;
                }
                if tool == Tool::Draw {
                    self.project.show_overlays = true;
                    self.picked = None;
                }
            }

            Action::SetStart { like_this } => {
                self.settings.start = like_this.then(|| Start::like(&self.project));
                self.settings_dirty = Some(Instant::now());
            }
            Action::ListFilms => {
                // With what was just done to this one.
                let _ = self.save_now();
                let (folder, recent) = (self.places.projects.clone(), self.settings.recent.clone());
                let (tx, wake) = (self.tx.clone(), self.wake.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(Message::Films(films::find(&folder, &recent)));
                    wake();
                });
            }
            Action::TrashFilm { path } => {
                if path == self.dir {
                    return Err("Open another project first".into());
                }
                if !path.join(store::FILE).is_file() {
                    return Err(format!("{} is not a project", path.display()));
                }
                if self.jobs.iter().any(|j| j.reads.as_ref() == Some(&path)) {
                    return Err("It is still being exported. Wait until that is done.".into());
                }
                // Another window may be working on it.
                drop(store::lock(&path)?);
                #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
                let mut trash = trash::TrashContext::new();
                #[cfg(target_os = "macos")]
                {
                    use trash::macos::{DeleteMethod, TrashContextExtMacos};
                    // The other way asks for the right to control the Finder.
                    trash.set_delete_method(DeleteMethod::NsFileManager);
                }
                trash.delete(&path).map_err(|e| format!("It could not be moved to the Trash: {e}"))?;
                self.settings.recent.retain(|p| *p != path);
                self.settings_dirty = Some(Instant::now());
                self.films.retain(|f| f.path != path);
                self.notify(Level::Info, "project", "film trashed", format!("{} is in the Trash", folder_name(&path)), None);
            }
            Action::NewProject { path, name, alike } => {
                let path = path.map(|p| files::expand(&p));
                if let Some(path) = path.as_ref().filter(|p| !is_vacant(p)) {
                    return Err(format!("{} already exists", path.display()));
                }
                self.leave_project()?;
                // Only now, because leaving may have taken a name.
                let wanted = name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or("Untitled".into());
                let dir = path.unwrap_or_else(|| files::free_path(&self.places.projects, &wanted));
                let name = named(&wanted, &dir);
                let film = match &self.settings.start {
                    _ if alike => Start::like(&self.project).film(name),
                    Some(start) => start.film(name),
                    None => Project { name, ..Default::default() },
                };
                self.enter_project(dir, film, None);
            }
            Action::OpenProject { path } => {
                let path = files::expand(&path);
                // Find out whether it can be opened before giving up this one.
                store::load(&path)?;
                if self.lost() {
                    // Perhaps it was moved to `path`, and then the lock on it is our own.
                    self.lock = None;
                }
                let same = path.canonicalize().ok() == self.dir.canonicalize().ok();
                let lock = if same { None } else { store::lock(&path)? };
                self.leave_project()?;
                // Which may have given the folder its name.
                let path = if same { self.dir.clone() } else { path };
                let loaded = store::load(&path)?;
                let lock = if same { self.lock.take() } else { lock };
                self.enter_project(path, loaded.project, lock);
                self.on_disk = true;
                if !loaded.missing.is_empty() {
                    let text = format!(
                        "{} missing from this project: {}",
                        count(loaded.missing.len(), "image file is", "image files are"),
                        loaded.missing.join(", ")
                    );
                    self.notify(Level::Warn, "project", "pictures missing", text, None);
                }
                self.remember();
                if !self.ui.simple {
                    self.welcome_back();
                }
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
            Action::SetEncoding { format, mut encoding } => {
                encoding.sanitize();
                if encoding == Default::default() {
                    self.settings.encoding.remove(&format);
                } else {
                    self.settings.encoding.insert(format, encoding);
                }
                self.settings_dirty = Some(Instant::now());
            }
            Action::Export { format, out, encoding, range, size, angle, sound, shape, layer, background, times } => {
                let mut encoding = encoding.unwrap_or_else(|| self.settings.encoding(format));
                encoding.sanitize();
                let own = self.project.shape;
                self.project.shape = shape.or(own);
                self.project.sanitize();
                let result = self.export(format, out, encoding, range, size, angle, sound, (layer, background), times);
                self.project.shape = own;
                return result;
            }

            Action::SetShortcut { command, keys, replace } => {
                self.settings.shortcuts.set(command, keys, replace)?;
                self.settings_dirty = Some(Instant::now());
            }
            Action::ResetShortcuts { command } => {
                self.settings.shortcuts.reset(command)?;
                self.settings_dirty = Some(Instant::now());
            }
            Action::SetScale { scale } => {
                if !(0.8..=2.0).contains(&scale) {
                    return Err("The interface scale goes from 0.8 to 2".into());
                }
                self.settings.scale = scale;
                self.settings_dirty = Some(Instant::now());
            }
            Action::Ui { ui } => {
                if ui.simple && !self.ui.simple {
                    // Nothing of what went on before can be ended there.
                    self.end_retake();
                    self.keep_recording();
                    (self.timer_at, self.flipped, self.selected, self.picked) = (None, false, Selected::None, None);
                    self.go(self.project.live_at);
                }
                self.settings.inspector = ui.inspector;
                self.settings.simple = ui.simple;
                self.settings.timeline_zoom = ui.timeline_zoom.clamp(6.0, 240.0);
                self.settings_dirty = Some(Instant::now());
                if ui.dialog.is_some() && ui.dialog != self.ui.dialog {
                    // What keys have said would lie over it.
                    self.notices.retain(|n| n.level != Level::Info || n.path.is_some() || n.undo.is_some() || n.long);
                }
                self.ui = UiState { timeline_zoom: self.settings.timeline_zoom, ..ui };
            }
            Action::CancelJob { id } => {
                let job = self.jobs.iter().find(|j| j.id == id).ok_or("That job has already finished")?;
                job.progress.cancel();
            }
            Action::Dismiss { id } => self.notices.retain(|n| n.id != id),

            Action::Simulate { state } => return self.simulate(*state),
            Action::SimulateTrouble { shift: [right, down], light, hand } => {
                let trouble = camera::Trouble { shift: (right, down), light, hand };
                self.eyes.values().for_each(|eye| eye.trouble(trouble));
            }
            Action::SimulateCameraError { message } => {
                if let Some(eye) = self.eyes.get_mut(&self.project.view) {
                    eye.error = message;
                }
            }
        }
        Ok(())
    }

    /// Where what was shown is, after `n` frames were put in at `at`.
    fn after_insert(&self, slot: Slot, at: usize, n: usize) -> usize {
        self.project.pos_of(match slot {
            Slot::Frame(i) if i >= at => Slot::Frame(i + n),
            slot => slot,
        })
    }

    /// Goes back to where pictures went before one was taken again. The old picture stays.
    fn end_retake(&mut self) {
        let Some(Retake { then, .. }) = self.retake.take() else { return };
        let slot = self.slot();
        self.project.live_at = self.live_after(then);
        self.pos = self.project.pos_of(slot);
        self.forget_look();
    }

    /// Where the live slot goes to be in front of this frame, or at the end.
    fn live_after(&self, then: Option<u64>) -> usize {
        let at = then.and_then(|id| self.project.frames.iter().position(|f| f.id == id));
        at.unwrap_or(self.project.frames.len())
    }

    /// Where new pictures go, also while the live slot is visiting a picture that is taken again.
    fn next_at(&self) -> usize {
        self.retake.as_ref().map_or(self.project.live_at, |r| self.live_after(r.then))
    }

    /// The film as it is without what is only for the moment.
    fn lasting(&self) -> Project {
        Project { live_at: self.next_at(), ..self.project.clone() }
    }

    /// Moves the playhead. The frame it lands on is picked, so that Delete means that frame
    /// and not something selected in the picture earlier.
    fn go(&mut self, pos: usize) {
        self.halt();
        let pos = pos.min(self.last_pos());
        if pos != self.pos {
            self.stepped = Some(self.project.time_of(self.project.slot(pos)));
        }
        if pos != self.pos {
            self.deed = None;
        }
        self.pos = pos;
        self.picked = match self.slot() {
            // While keyframes are selected one looks at them from all sides, and Delete still means them.
            Slot::Frame(i) if self.keyed.is_empty() => Some(self.project.held(i)),
            _ => None,
        };
    }

    fn unlocked(&self, id: u64) -> Result<&Overlay, String> {
        let overlay = self.project.overlay(id).ok_or("There is no such layer")?;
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
            if overlay.is_path() {
                return Err("A motion path cannot be split. Add a point to it, or draw a second one.".into());
            }
            if !inside(overlay) {
                return Err(format!("Go to a frame inside {} first, after its first one.", overlay.name));
            }
            vec![id]
        } else {
            let all = self.project.overlays.iter().filter(|o| self.project.shows(o) && o.visible && !o.locked && !o.is_path() && inside(o));
            all.map(|o| o.id).collect()
        };
        if ids.is_empty() {
            return Err("There is no clip to split at this frame.".into());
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
        self.pos = self.pos.min(self.last_pos());
        self.picked = self.picked.filter(|(_, b)| *b < n);
        let exists = match self.selected {
            Selected::None => true,
            Selected::Overlay(id) => self.project.overlay(id).is_some(),
        };
        if !exists {
            self.selected = Selected::None;
        }
        self.take_sketch_layer();
        self.tidy_keyed();
    }

    /// Call often: takes in finished work and moves playback on.
    pub fn tick(&mut self) {
        while let Ok(message) = self.rx.try_recv() {
            self.receive(message);
        }
        // A capture may have moved the playhead to another part.
        self.take_sketch_layer();
        self.watch_cameras();
        self.watch_eyes();
        self.follow_recording();
        self.run_timer();
        self.run_voice();
        self.run_updates();
        self.recall_look();
        self.watch_set();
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
        let last = self.edits;
        self.notices.retain(|n| n.undo.is_none_or(|edit| edit == last));
        // Whoever exports a long film is elsewhere when it is done, and wants to know where it is.
        // The last one is enough, and not for ever: a new picture means that one has gone on.
        if let Some(newest) = self.notices.iter().filter(|n| n.path.is_some()).map(|n| n.id).max() {
            let gone_on = self.taken_at;
            let several = !self.project.angles.is_empty();
            self.notices.retain(|n| n.path.is_none() || (several || n.id == newest) && gone_on.is_none_or(|at| at < n.at));
        }
        let stays = |n: &Notice| match (n.level, &n.path, n.undo) {
            (_, Some(_), _) => 3600,
            (Level::Info, None, None) if !n.long => 4,
            _ => 12,
        };
        self.notices.retain(|n| n.at.elapsed() < Duration::from_secs(stays(n)));
        self.log.tick();
    }

    fn receive(&mut self, message: Message) {
        match message {
            Message::Cameras(list) => self.found_cameras(list),
            Message::Films(films) => self.films = films,
            Message::Update(found) => self.found_update(found),
            Message::Looked(looked) => self.looked(looked),
            Message::Kept(kept) => self.kept(kept),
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
            Message::Captured { place, result } => self.captured(place, result),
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
            Done::VoiceModel => self.voice_ready(),
            Done::Updated(version) => self.updated(version),
            Done::Exported(path) => {
                let text = format!("Exported {}", path.file_name().unwrap_or_default().to_string_lossy());
                self.notify(Level::Info, "job", "exported", text, Some(path));
            }
            Done::Copied(path, lock) => {
                // What is still on its way belongs to this film, and is copied with it below.
                self.finish_captures();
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
                let project = Project { name: folder_name(&path), ..self.lasting() };
                if !gone_on {
                    let _ = std::fs::remove_dir_all(&path);
                } else if let Err(e) = store::save(&path, &project) {
                    let _ = std::fs::remove_dir_all(&path);
                    let text = format!("Could not save the copy: {e}");
                    self.notify(Level::Error, "project", "copy failed", text, None);
                } else {
                    // The copy has everything, so it does not matter if the old folder takes no more.
                    let _ = self.save_now();
                    let kept = (std::mem::take(&mut self.undo), std::mem::take(&mut self.redo), self.slot());
                    let again = self.retaken();
                    self.enter_project(path, project, lock);
                    (self.undo, self.redo) = (kept.0, kept.1);
                    if let Some(frame) = again {
                        let _ = self.apply(Action::RetakeFrame { frame });
                    }
                    self.pos = self.project.pos_of(kept.2);
                    self.on_disk = true;
                    self.remember();
                    self.notify(Level::Info, "project", "copied", format!("Now in {}", self.project.name), None);
                }
            }
            _ if epoch != self.epoch => {}
            Done::Frames(files::Imported { files, size, skipped }, angle) => {
                self.edit("import");
                // It may have been removed meanwhile.
                let angle = if self.project.has_angle(angle) { angle } else { 0 };
                if !self.project.has_pictures(angle) {
                    self.project.set_size(angle, size);
                }
                let files = files.into_iter().map(|file| Pictures::from([(angle, file)]));
                let (slot, at) = (self.slot(), self.next_at());
                let n = self.project.insert_shots(at, files);
                self.picked = None;
                self.pos = self.after_insert(slot, at, n);
                let text = format!("Imported {}", count(n, "image", "images"));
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
                (self.selected, self.picked) = (Selected::Overlay(overlay.id), None);
                self.project.show_overlays = true;
                let words = overlay.is_sound().then(|| overlay.dir.clone()).filter(|_| find_words);
                let (id, start, spoken) = (overlay.id, overlay.start, overlay.source == recording::RECORDED);
                self.project.add_overlay(*overlay);
                // What is spoken bit by bit stays in one row while there is room.
                let sounds = |row: usize| self.project.overlays.iter().all(|o| o.row != row || o.is_sound());
                let places = (0..self.project.rows() - 1).filter(|row| spoken && sounds(*row));
                if let Some(place) = places.filter_map(|row| self.project.place(id, start, row)).find(|p| !p.new_row) {
                    self.project.move_overlay(id, place);
                }
                if let Some(dir) = words
                    && let Err(e) = self.find_words(dir)
                {
                    self.notify(Level::Error, "job", "words not found", e, None);
                }
            }
            Done::Words { dir, words } => {
                let silent = words.words.is_empty();
                let text = match words.words.len() {
                    0 => "No speech was found".to_owned(),
                    n => format!("Transcribed {}", count(n, "word", "words")),
                };
                if let Some(Some(sound)) = self.sounds.get_mut(&dir) {
                    let (samples, peaks) = (sound.samples.clone(), sound.peaks.clone());
                    *sound = Arc::new(Sound { samples, peaks, words: Some(Arc::new(words)) });
                }
                // Music has none, which is no news.
                if !silent {
                    self.notify(Level::Info, "job", "words found", text, None);
                }
            }
        }
    }

    /// Tells what a key has just done, as one may not have meant to press it.
    pub fn say(&mut self, text: &str) {
        self.notify(Level::Info, "app", "key", text.to_owned(), None);
    }

    /// Shows a message to the user and logs it.
    fn notify(
        &mut self, level: Level, kind: &str, event: impl Into<String>, text: String, path: Option<PathBuf>,
    ) {
        self.log.add(level, kind, event, json!(text));
        // Pressing a key ten times should not stack up ten copies.
        self.notices.retain(|n| n.text != text);
        let id = self.fresh_id();
        self.notices.push(Notice { id, level, text, at: Instant::now(), path, undo: None, long: false });
    }

    /// Whether a message still is about the last thing that was done, so that undo takes that back.
    pub fn can_take_back(&self, notice: &Notice) -> bool {
        notice.undo == Some(self.edits)
    }

    /// Says that something was deleted, and offers to undo it.
    fn offer_undo(&mut self, event: &str, text: String) {
        self.notices.retain(|n| n.undo.is_none());
        self.notify(Level::Info, "project", event, text, None);
        if let Some(notice) = self.notices.last_mut() {
            notice.undo = Some(self.edits);
        }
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
            out: None,
            reads: None,
        });
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&progress)))
                .unwrap_or_else(|_| Err("Something went wrong inside stopenmotion".into()));
            let _ = tx.send(Message::Job { id, result });
            wake();
        });
    }

    // ---- Brightness ----

    /// Keeps the gains in step with the frames, measuring new ones first.
    fn even_out(&mut self) {
        let frames = &self.project.frames;
        let e = &mut self.evening;
        if !self.project.even_brightness {
            return;
        }
        let film = self.project.film(self.project.view);
        let current = |files: &Vec<String>| files.iter().map(String::as_str).eq(film.iter().copied().flatten());
        if e.gains_for.as_ref().is_some_and(current) {
            return;
        }
        let files: Vec<String> = film.iter().copied().flatten().map(str::to_owned).collect();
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

    /// The sound clips that can be heard now, with times in seconds: in playback of the film only those that are in it.
    fn heard(&self) -> Vec<Heard> {
        self.clips_of(|o| self.project.play_all || self.take.is_some() || o.in_film())
    }

    fn exported_sound(&self) -> Vec<Heard> {
        self.clips_of(Overlay::in_film)
    }

    fn clips_of(&self, wanted: impl Fn(&Overlay) -> bool) -> Vec<Heard> {
        let fps = self.project.fps;
        let clips = self.project.overlays.iter().filter(|o| o.is_sound() && o.visible && o.volume > 0.0 && wanted(o));
        clips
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
        // The film is silent while one speaks to it, or the microphone would hear that too.
        let span = self.playing_span().filter(|_| self.take.is_none());
        let mix = self.playback.as_ref().zip(span).and_then(|(p, (first, last))| {
            let clips = self.heard();
            (!clips.is_empty()).then(|| Mix {
                since: p.since,
                from: p.from.clamp(first, last) as f64 / fps,
                span: (first as f64 / fps, (last + 1) as f64 / fps),
                looped: self.loops() || p.rounds > 1,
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
            return Err("This clip is already being transcribed".into());
        }
        let (folder, models) = (store::overlays_dir(&self.dir).join(&dir), self.models_dir());
        let here = speech::find(&id, &models);
        let label = if here.is_some() { "Transcribing" } else { "Downloading the model, then transcribing" };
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
            let words = sound::Words { model: model.id.into(), words };
            sound::save_words(&folder, &words).map_err(|e| format!("Could not save the transcript: {e}"))?;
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

    /// Lets a noise of the app itself be heard, unless the film is playing or that is not wanted.
    fn sound_out(&self, samples: Vec<i16>) {
        if !self.settings.click || self.playing() {
            return;
        }
        let seconds = samples.len() as f64 / stopenmotion_sound::RATE as f64;
        let clip = Clip {
            samples: samples.into(),
            start: 0.0,
            end: seconds,
            from: 0.0,
            loop_start: 0.0,
            loop_end: None,
            speed: 1.0,
            volume: 1.0,
        };
        self.player.blip(vec![clip], 0.0, seconds);
    }

    // ---- Playback ----

    fn play(&mut self) -> Outcome {
        let (first, last) = self.project.play_span().ok_or("Capture or import some frames first")?;
        let slot = self.slot();
        let from = match slot {
            Slot::Frame(time) | Slot::Empty(time) if (first..last).contains(&time) => time,
            _ => first,
        };
        self.start_playback(from, slot == Slot::Live, None);
        Ok(())
    }

    fn start_playback(&mut self, from: usize, was_live: bool, only: Option<(usize, usize)>) {
        // Opening the loudspeaker takes a moment, in which the first word would get lost.
        let wait = if self.take.is_some() {
            // Time to put down the mouse and draw breath.
            self.count_in()
        } else if !self.heard().is_empty() { SOUND_LEAD } else { Duration::ZERO };
        let since = Instant::now() + wait;
        self.playback = Some(Playback { since, from, was_live, only, rounds: 1 });
        self.pos = self.project.pos_at(from as i64) as usize;
        self.picked = None;
    }

    /// Call when what or how fast it plays has changed, so that it does not jump.
    fn go_on_from_here(&mut self) {
        let time = self.project.time_of(self.slot());
        let span = self.playing_span();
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
        let Some((first, last)) = self.playing_span() else { return self.halt() };
        let gone = (p.since.elapsed().as_secs_f64() * self.project.fps) as usize;
        let (i, len) = (p.from.clamp(first, last) - first + gone, last - first + 1);
        if i < len * p.rounds || self.loops() {
            self.pos = self.project.pos_at((first + i % len) as i64) as usize;
        } else {
            self.pos = self.project.pos_at(last as i64) as usize;
            self.stop();
        }
    }

    // ---- History ----

    /// Call before changing what undo covers. Quick changes with the same key undo together.
    /// Returns whether it was one of those.
    fn edit(&mut self, key: &str) -> bool {
        let same = self.gesture.0 == self.edited_in;
        // However long someone holds still with it, a drag is one change; and two of them are two.
        let soon = |at: &Instant| same && self.gesture.1 || at.elapsed() < UNDO_MERGE && (same || !key.starts_with("overlay "));
        let merge = self.undo_key.as_ref().is_some_and(|(k, at)| k == key && soon(at))
            && (key.starts_with("hold ") || key.starts_with("pin ") || key.starts_with("part ") || key.starts_with("overlay ") || matches!(key, "range" | "fps" | "delete"));
        if !merge {
            self.undo.push(Edit { what: key.to_owned(), ..self.snapshot() });
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.undo_key = Some((key.to_owned(), Instant::now()));
        self.edited_in = self.gesture.0;
        self.edits += 1;
        self.redo.clear();
        if matches!(key, "delete" | "live" | "move" | "import") {
            // The picture before the live view may be another one now.
            self.forget_look();
            self.recalled = None;
        }
        if !matches!(key, "capture" | "import" | "fps") && !key.starts_with("pin ") && !key.contains("overlay") {
            self.halt();
        }
        self.changed();
        merge
    }

    fn snapshot(&self) -> Edit {
        let p = &self.project;
        Edit {
            what: String::new(),
            size: (p.width, p.height),
            first_angle: p.first_angle.clone(),
            angles: p.angles.clone(),
            fps: p.fps,
            frames: p.frames.clone(),
            live_at: self.next_at(),
            range: p.range,
            shape_moves: p.shape_moves,
            overlays: p.overlays.clone(),
            keyed: self.keyed.clone(),
        }
    }

    fn step_history(&mut self, back: bool) -> Outcome {
        if self.retaking() {
            // Nothing has been done yet that could be taken back.
            return self.apply(Action::KeepOld);
        }
        let was_live = self.slot() == Slot::Live;
        self.halt();
        self.deed = None;
        let now = self.snapshot();
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let edit = from.pop().ok_or(if back { "Nothing to undo" } else { "Nothing to redo" })?;
        let what = edit.what.clone();
        to.push(Edit { what: what.clone(), ..now });
        let before: Vec<_> = self.project.frames.iter().map(|f| (f.id, f.file.clone())).collect();
        let p = &mut self.project;
        (p.width, p.height) = edit.size;
        let now = std::mem::replace(&mut p.angles, edit.angles);
        for angle in &mut p.angles {
            // Which camera is where is a fact of the room, not an edit.
            if let Some(same) = now.iter().find(|a| a.id == angle.id) {
                angle.camera = same.camera.clone();
            }
        }
        p.first_angle = edit.first_angle;
        if !p.has_angle(p.view) {
            p.view = 0;
        }
        // With the clips, whose places depend on it.
        p.fps = edit.fps;
        self.picked = None;
        (p.frames, p.live_at, p.range) = (edit.frames, edit.live_at, edit.range);
        let layers = std::mem::replace(&mut p.overlays, edit.overlays);
        p.shape_moves = edit.shape_moves;
        self.keyed = edit.keyed;
        self.angle_changed();
        if was_live {
            self.pos = self.project.live_at;
        }
        // To where something has changed, or one would not see what was undone.
        let after: Vec<_> = self.project.frames.iter().map(|f| (f.id, f.file.clone())).collect();
        let changed = (0..before.len().max(after.len())).find(|i| before.get(*i) != after.get(*i));
        if let Some(i) = changed.filter(|_| !was_live && !after.is_empty()) {
            self.go(self.project.pos_of(Slot::Frame(i.min(after.len() - 1))));
        }
        if matches!(named_edit(&what), "line" | "erase" | "blank sketch" | "delete sketch")
            && let Some(frame) = self.sketched_differently(&layers).filter(|f| *f != self.time())
        {
            self.go(self.project.pos_at(frame).max(0) as usize);
            // It is still about the layer, not about the frame behind it.
            self.picked = None;
        }
        let verb = if back { "Undone" } else { "Redone" };
        self.deed = Some(Deed { at: Instant::now(), text: format!("{verb}: {}", named_edit(&what)), more: String::new(), good: false });
        self.undo_key = None;
        self.edits += 1;
        self.forget_look();
        self.recalled = None;
        self.changed();
        Ok(())
    }

    // ---- Files ----

    fn changed(&mut self) {
        self.dirty = Some(Instant::now());
    }

    fn worth_saving(&self) -> bool {
        let p = &self.project;
        self.on_disk || !(p.frames.is_empty() && p.overlays.is_empty() && p.angles.is_empty())
    }

    /// Writes the project if it has changed. An unchanged one is left alone: this may not be the
    /// only program with an opinion about the file.
    pub fn save_now(&mut self) -> Outcome {
        if self.dirty.is_some() && self.worth_saving() {
            let dir = self.make_dir()?;
            store::save(&dir, &self.lasting())
                .map_err(|e| format!("Could not save the project in {}: {e}", dir.display()))?;
        }
        self.dirty = None;
        Ok(())
    }

    /// After a break, says where things stand and how to go on.
    fn welcome_back(&mut self) {
        let pictures = self.project.picture_count();
        let Some(last) = self.project.live_at.checked_sub(1) else { return };
        let Some(path) = self.frame_path(last) else { return };
        let Ok(taken) = path.metadata().and_then(|m| m.modified()) else { return };
        if taken.elapsed().is_ok_and(|gone| gone > Duration::from_secs(20 * 60)) {
            let text = format!(
                "{}, {}. Last capture {}. Tap F to check the set against the last frame.",
                self.project.name,
                count(pictures, "picture", "pictures"),
                films::ago(taken),
            );
            self.notify(Level::Info, "project", "welcome back", text, None);
            if let Some(notice) = self.notices.last_mut() {
                notice.long = true;
            }
        }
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
        self.keep_recording();
        while let Ok(message) = self.rx.try_recv() {
            self.receive(message);
        }
        self.finish_captures();
        self.end_retake();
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

    fn enter_project(&mut self, dir: PathBuf, project: Project, lock: Option<store::Lock>) {
        self.epoch += 1;
        self.on_disk = false;
        self.retake = None;
        self.taken_out.clear();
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
        self.keyed.clear();
        self.expanded.clear();
        self.tool = Tool::Select;
        self.timer_at = None;
        self.forget_look();
        self.recalled = None;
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
            // Windows moves no folder with an open file in it, and the lock is one.
            let locked = self.lock.take().is_some();
            let moved = std::fs::rename(&self.dir, &to);
            if locked {
                self.lock = store::lock(if moved.is_ok() { &to } else { &self.dir }).ok().flatten();
            }
            moved.map_err(|e| format!("Could not rename the project folder: {e}"))?;
            self.settings.recent.retain(|p| *p != self.dir);
        }
        self.dir = to;
        // It would look for the pictures in the old place.
        self.evening.halt();
        if self.on_disk {
            self.remember();
        }
        self.project.name = named(name, &self.dir);
        self.changed();
        Ok(())
    }

    fn import_overlay(&mut self, source: String, sound: bool, words: bool, trim: Trim, at: usize) -> Outcome {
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
            angle: self.project.view,
            dir: id.to_string(),
            center: pt(self.project.aspect() / 2.0, 0.5),
            start: at as i64,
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

    /// The last position in the timeline. To sketch ahead there is room after everything else.
    pub fn last_pos(&self) -> usize {
        let ahead = self.tool == Tool::Draw || self.project.overlays.iter().any(|o| o.is_sketch());
        self.project.last_pos() + if ahead { (self.project.fps * 2.0).ceil() as usize } else { 0 }
    }

    /// Whether there is anything to export.
    pub fn has_film(&self) -> bool {
        self.project.angle_ids().any(|angle| self.project.film_length(angle) > 0)
    }

    /// How many frames an export has: of the film, of the captured frames alone (0), or of a layer. That has at least
    /// the length of the film, so that both start and end together in an editor.
    pub fn export_length(&self, layer: Option<u64>, angle: u64) -> usize {
        let p = &self.project;
        match layer {
            Some(0) => p.frames.len(),
            Some(id) => p.film_length(angle).max(p.overlay(id).map_or(0, |layer| p.end_of(|o| o.row == layer.row))),
            None => p.film_length(angle),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn export(
        &mut self, format: media::Format, out: PathBuf, encoding: media::encoding::Encoding, range: Option<[usize; 2]>,
        size: Option<[u32; 2]>, angle: Option<u64>, sound: bool, (layer, background): (Option<u64>, Option<[u8; 3]>), times: usize,
    ) -> Outcome {
        let angle = angle.unwrap_or(self.project.view);
        let row = match layer.filter(|id| *id != 0) {
            None => None,
            Some(id) => {
                let layer = self.project.overlay(id).ok_or("There is no such layer")?;
                if layer.is_sound() || layer.is_path() {
                    return Err(format!("{} cannot be exported by itself: it is no picture", layer.name));
                }
                if layer.angle != angle {
                    return Err(format!("{} belongs to another angle", layer.name));
                }
                Some(layer.row)
            }
        };
        let length = self.export_length(layer, angle);
        let (a, b) = match range {
            Some([a, b]) => (a, b),
            None => (0, length.checked_sub(1).ok_or("There are no frames to export")?),
        };
        if a > b || b >= length {
            return Err("There are no such frames".into());
        }
        let mut out = files::expand(&out);
        if out.as_os_str().is_empty() || !out.is_absolute() {
            return Err("Choose where to put the export".into());
        }
        if format.is_video() {
            if ["mp4", "mov", "gif"].contains(&files::extension(&out).as_str()) {
                out.set_extension(format.extension());
            } else {
                out.as_mut_os_string().push(format!(".{}", format.extension()));
            }
            if out.is_dir() {
                return Err(format!("{} is a folder", out.display()));
            }
        }
        let film = self.project.film(angle);
        let files: Vec<String> = film.into_iter().flatten().filter(|_| row.is_none()).map(str::to_owned).collect();
        let composer = Composer::new(&self.project, &self.dir, angle, row);
        let composer = (layer != Some(0) && !composer.is_empty()).then_some(composer);
        if files.is_empty() && composer.is_none() {
            return Err(format!("{} has no frames to export", self.project.angle_name(angle)));
        }
        let film_size = self.project.film_size(angle);
        let [width, height] = size.unwrap_or(film_size.into());
        if !(16..=8192).contains(&width) || !(16..=8192).contains(&height) {
            return Err("The export size must be between 16 and 8192 pixels".into());
        }
        // By all frames, not just the exported ones, so that it looks as it does when played.
        // Nothing is replaced, and another export may be on its way to the same place.
        let empty = |out: &PathBuf| !format.is_video() && std::fs::read_dir(out).is_ok_and(|mut files| files.next().is_none());
        // On most computers "Walk" and "walk" are the same file.
        let plain = |path: &Path| path.to_string_lossy().to_lowercase();
        let taken = |out: &PathBuf| self.jobs.iter().any(|j| j.out.as_ref().is_some_and(|other| plain(other) == plain(out))) || out.symlink_metadata().is_ok() && !empty(out);
        if taken(&out) {
            let ending = out.extension().filter(|_| format.is_video()).map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
            let name = out.file_name().unwrap_or_default().to_string_lossy();
            let stem = name.strip_suffix(ending.as_str()).unwrap_or(&name).to_owned();
            let next = (2..).map(|n| out.with_file_name(format!("{stem} {n}{ending}")));
            out = next.into_iter().find(|p| !taken(p)).unwrap_or(out);
        }
        let place = out.clone();
        let times = times.clamp(1, 1000);
        let dir = store::frames_dir(&self.dir);
        let even = self.project.even_brightness.then(|| (dir.clone(), files.clone(), self.evening.levels.clone()));
        let mut spec = ExportSpec {
            frames: (a..=b).map(|i| files.get(i).map_or(PathBuf::new(), |f| dir.join(f))).collect(),
            over: None,
            ground: background,
            gains: Vec::new(),
            fps: self.project.fps,
            width,
            height,
            format,
            encoding,
            out,
            name: files::safe_name(&self.project.name),
            whole: self.project.shape.map(|_| {
                let (w, h) = self.project.size_of(angle);
                let part = |side: u32, to: u32, of: u32| (side as f64 * to as f64 / of as f64).round() as u32;
                (part(w, width, film_size.0).max(width), part(h, height, film_size.1).max(height))
            }),
            parts: (a..=b).map(|i| self.project.part_at(i)).collect(),
            sound: None,
        };
        let clips = if sound && format.has_sound() { self.to_play(&self.exported_sound()) } else { Vec::new() };
        let wav = std::env::temp_dir().join(format!("stopenmotion-{}-{}.wav", std::process::id(), self.fresh_id()));
        // One after the other: each uses all of the processor, and a lot of memory.
        let turn = Turn::last(&self.exports, self.next_id);
        self.start_job("Exporting", true, move |progress| {
            turn.wait(progress)?;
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
                let gains = files::gains(files.iter(), &levels);
                spec.gains = (a..=b).map(|i| gains.get(i).copied().unwrap_or(1.0)).collect();
            }
            let once = spec.frames.len();
            if let Some(composer) = composer {
                let looks: Vec<u64> = (a..=b).map(|time| composer.look(time)).collect();
                let paint = move |i: usize, window, picture: &mut image::RgbaImage| composer.paint(a + i % once, window, picture);
                spec.over = Some(media::Over { looks: looks.repeat(times), paint: Box::new(paint) });
            }
            if !clips.is_empty() {
                let samples = sound::mixed(&clips, a as f64 / spec.fps, once as f64 / spec.fps);
                sound::write_wav(&wav, stopenmotion_sound::RATE, &samples.repeat(times))
                    .map_err(|e| format!("Could not write the audio: {e}"))?;
                spec.sound = Some(wav.clone());
            }
            spec.frames = vec![spec.frames; times].concat();
            spec.gains = spec.gains.repeat(times);
            spec.parts = spec.parts.repeat(times);
            let result = media::export(&spec, progress).map(Done::Exported).map_err(|e| e.to_string());
            let _ = std::fs::remove_file(&wav);
            result
        });
        if let Some(job) = self.jobs.last_mut() {
            (job.out, job.reads) = (Some(place), Some(self.dir.clone()));
        }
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
        project.overlays.retain(|o| o.is_path() || o.is_sketch() || store::is_plain(&o.dir) && store::overlays_dir(&dir).join(&o.dir).exists());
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
            self.open_camera(0, Some(id).filter(|id| id != "none"));
        }
        self.follow_angles();
        if let Some(eye) = self.eyes.get_mut(&self.project.view) {
            eye.error = state.camera_error;
        }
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
        self.voice = None;
        self.leave_word();
        speech::wait_for_the_end();
        self.log.add(Level::Info, "app", "closed", Value::Null);
    }
}

type Turns = Arc<std::sync::Mutex<BTreeSet<u64>>>;

/// A place in a queue, which is given up when it is dropped.
struct Turn {
    queue: Turns,
    number: u64,
}

impl Turn {
    fn last(queue: &Turns, number: u64) -> Turn {
        queue.lock().unwrap().insert(number);
        Turn { queue: queue.clone(), number }
    }
    fn wait(&self, progress: &Progress) -> Result<(), String> {
        while self.queue.lock().unwrap().first() != Some(&self.number) {
            if progress.is_cancelled() {
                return Err("cancelled".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.queue.lock().unwrap().remove(&self.number);
    }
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

/// What an edit was, in words.
fn named_edit(key: &str) -> &'static str {
    match key.split(' ').next().unwrap_or_default() {
        _ if key.contains("keyframes") => "keyframes",
        "draw" => "line",
        "overlay" if key.starts_with("overlay erase") => "erase",
        "overlay" if key.starts_with("overlay hold") => "hold",
        "blank" => "blank sketch",
        "new" if key.contains("sketch") => "new sketch layer",
        "delete" if key.contains("sketch") => "delete sketch",
        "move" if key.contains("sketch") => "move sketch",
        "expose" => "exposure of sketches",
        "parent" => "parent",
        "capture" => "capture",
        "delete" if key.contains("overlay") => "delete layer",
        "delete" => "delete frames",
        "duplicate" if key.contains("overlay") => "duplicate layer",
        "duplicate" => "duplicate",
        "hold" => "hold",
        "move" if key.contains("overlay") => "move layer",
        "move" => "move frames",
        "live" => "capture position",
        "pin" => "marker",
        "part" | "shape" => "crop",
        "new" => "new motion path",
        "fps" => "frame rate",
        "range" => "in and out points",
        "import" if key.contains("overlay") => "new layer",
        "import" => "images imported",
        "trim" => "trim",
        "cut" => "split",
        "overlay" => "layer properties",
        "add" | "rename" | "remove" => "angle",
        "put" => "restore frame",
        _ => "last change",
    }
}

/// The name for a film in this folder: as it was typed, or with the number that keeps it apart from
/// another film of the same name.
fn named(typed: &str, dir: &Path) -> String {
    let folder = folder_name(dir);
    if folder == files::safe_name(typed) { typed.to_owned() } else { folder }
}

pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}
