//! Everything the app can be asked to do. As JSON: `{"type": "set_fps", "fps": 24}`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use crate::panels::{Pane, Place};
use stopenmotion_core::{Onion, Overlay};
use stopenmotion_media::{Format, encoding::Encoding};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    // Camera
    RefreshCameras,
    /// Lets phones connect as cameras, or disconnects them all.
    InvitePhones { on: bool },
    /// Remembers a camera by the address of its video, and uses it.
    AddNetworkCamera { address: String },
    RemoveNetworkCamera { address: String },
    /// Films with another camera at the same time, from another angle, and shows that.
    AddAngle { camera: Option<String>, name: Option<String> },
    /// 0 is the first angle.
    ShowAngle { angle: u64 },
    RenameAngle { angle: u64, name: String },
    /// Its pictures stay on disk, and undo brings it back.
    RemoveAngle { angle: u64 },
    /// Takes a picture by itself every so many seconds, until it is told null.
    SetTimer { seconds: Option<f64> },
    /// Whether the app clicks when a picture is taken, and beeps when it was not.
    SetClick { on: bool },
    /// Whether the app keeps an eye on the set: did the camera move, did the light change, was a
    /// hand in the picture?
    SetWatch { on: bool },
    /// Closes or opens a section of stacked panels: layer, onion, shot, markers or angles.
    CollapseSection { section: String, on: bool },
    /// Moves a panel, also into a window of its own.
    MovePanel { panel: Pane, to: Place },
    /// Shows a panel, in front of others in its group, or closes it.
    ShowPanel { panel: Pane, on: bool },
    /// Shows the group of a panel one below the other, or as tabs.
    StackPanels { panel: Pane, on: bool },
    /// The sizes of all parts of a row or column, in points. `path` leads to it from the top of
    /// `settings.panels.main`, or of a window.
    SizePanels {
        #[serde(default)]
        window: Option<u64>,
        path: Vec<usize>,
        sizes: Vec<f32>,
    },
    /// Where a window with panels is on the screen.
    PlaceWindow { window: u64, at: Option<[f32; 2]>, size: [f32; 2] },
    /// Its panels go back to where they were.
    CloseWindow { window: u64 },
    /// Keeps the panels as they are now, instead of what has this name.
    SaveLayout { name: String },
    /// Arranges the panels as they were saved. null = as the app comes.
    UseLayout { name: Option<String> },
    DeleteLayout { name: String },
    /// For the angle that is shown. `id: null` turns the camera off.
    SelectCamera { id: Option<String> },
    Capture,

    // Playhead and playback. `pos` counts timeline slots including the live one; `frame` counts frames from 0.
    Goto { pos: usize },
    GotoFrame { frame: usize },
    GotoLive,
    Step { by: i64 },
    Play,
    Stop,
    TogglePlay,
    /// Plays the last second before the live view and ends on that: does the next move fit?
    PlayEnd,
    /// Plays the whole film from its start and ends on the live view. A very short one a few times.
    Watch,
    /// Shows the picture before instead of what the playhead is on, to flip between the two.
    Flip { on: bool },
    SetFps { fps: f64 },
    /// For how many frames each new picture is up: 1, or 2 for filming "on twos".
    SetPerPicture { frames: usize },
    /// Keeps every picture up for this many frames, and new ones too.
    HoldAll { frames: usize },
    SetLoop { on: bool },
    /// Play the references along with the pictures, to the end of the longest; or only the pictures.
    SetPlayAll { on: bool },
    /// First and last frame to play and export, both included; null = all.
    SetRange { range: Option<[usize; 2]> },

    // Frames
    SelectFrames { range: Option<[usize; 2]> },
    DeleteFrames { from: usize, to: usize },
    DuplicateFrames { from: usize, to: usize },
    /// Keeps a picture up for this many frames in all. `frame` is any of its frames; null = the
    /// one at the playhead, or on the live view the last one taken.
    Hold {
        #[serde(default)]
        frame: Option<usize>,
        frames: usize,
    },
    /// Moves frames in front of what is at timeline slot `pos` now.
    MoveFrames { from: usize, to: usize, pos: usize },
    /// Removes a picture, for as long as it is held, so that the next one takes its place. The one after that goes where
    /// pictures went before.
    RetakeFrame { frame: usize },
    /// Looks for pictures on disk that are not in the film (any more).
    ListTakenOut,
    /// Puts one of them back in, after the picture that is shown, or where the next one would go.
    PutBack { file: String },
    /// Ends taking a frame again, and puts back the picture it had.
    KeepOld,
    /// Marks a picture to come back to, with a note that may be empty; null = removes the mark.
    /// `frame` null = the one at the playhead.
    Pin {
        #[serde(default)]
        frame: Option<usize>,
        note: Option<String>,
    },
    /// Goes to the next pinned picture.
    NextPin,
    /// Where the next pictures go: before frame `at`.
    SetLivePosition { at: usize },
    /// Image files or folders of them. They land where the next picture would.
    ImportFrames { paths: Vec<PathBuf> },

    // Drawing aids
    /// The shape of the finished film, as width and height such as [9, 16]. The rest of each picture
    /// is left out when it plays and is exported, and stays in the file. Null = all of the picture.
    /// `at` says which part: 0 = the left or top, 0.5 = the middle, 1 = the right or bottom.
    SetShape {
        shape: Option<[u32; 2]>,
        #[serde(default = "middle")]
        at: f32,
    },
    /// Whether that part moves during the film.
    MoveShape { on: bool },
    /// The part to show at a picture, if it moves: it glides from one to the next. Null = not chosen.
    SetPart { frame: usize, at: Option<f32> },
    /// Lines over the picture, to compose by. They are never exported.
    ShowGrid { on: bool },
    /// How many upright and level lines the grid has, 0 to 50. `[2, 2]` = thirds.
    SetGrid { lines: [u32; 2] },
    SetOnion { onion: Onion },
    /// Smooths out flicker when playing and exporting. The pictures themselves stay as they are.
    SetEvenBrightness { on: bool },
    /// Shows or hides all layers that are not heard: videos, images and motion paths.
    ShowOverlays { on: bool },
    /// A video, image or sound file, folder of images, or http(s) URL. Times are seconds into it.
    ImportOverlay {
        source: String,
        /// Of a video, take only the sound.
        #[serde(default)]
        sound: bool,
        /// In a sound, look for words with the model in the settings. Downloads it if need be.
        #[serde(default = "yes")]
        words: bool,
        #[serde(default)]
        start: f64,
        #[serde(default)]
        duration: Option<f64>,
        /// The project frame it starts at; null = the playhead.
        #[serde(default)]
        at: Option<usize>,
    },
    /// Replaces the clip with the same id. The part of the source it uses and its layer stay.
    /// With id 0 and kind `path` it adds a motion path.
    PutOverlay { overlay: Overlay },
    /// Moves a whole layer to where layer `to` is. 0 = the one in front.
    MoveLayer { row: usize, to: usize },
    /// Shows, hides, mutes, locks or unlocks a whole layer. Null = as it is.
    SetLayer {
        row: usize,
        #[serde(default)]
        visible: Option<bool>,
        #[serde(default)]
        locked: Option<bool>,
    },
    /// Moves a clip to start at project frame `start`, in timeline row `row` (null = its own; one
    /// past the last = a new one). It goes to the nearest place that is free.
    MoveOverlay {
        id: u64,
        start: i64,
        #[serde(default)]
        row: Option<usize>,
    },
    /// Moves an end of a clip, showing more or less of the source. `end` is the frame after its last.
    TrimOverlay {
        id: u64,
        #[serde(default)]
        start: Option<i64>,
        #[serde(default)]
        end: Option<i64>,
    },
    /// Cuts a clip in two before project frame `at` (null = the playhead). `id` null = the selected
    /// one, or without a selection all at that frame.
    CutOverlay {
        #[serde(default)]
        id: Option<u64>,
        #[serde(default)]
        at: Option<usize>,
    },
    /// Records the microphone while the film plays from the playhead on, or from the start.
    StartRecording,
    /// Ends that, and puts the recording in the timeline or throws it away.
    StopRecording { keep: bool },
    /// Looks for the words in a sound (again), with the model in the settings.
    FindWords { id: u64 },
    /// Which model finds words; "none" to not look for them. `/state` lists them.
    SetSpeechModel { id: String },
    DeleteOverlay { id: u64 },
    Select { item: Selected },
    SetTool { tool: Tool },

    // Project
    /// Begins a film in a new folder: at `path`, or with this name where films are kept.
    NewProject {
        #[serde(default)]
        path: Option<PathBuf>,
        #[serde(default)]
        name: Option<String>,
        /// With the speed, shape and onion skin of this one, instead of those that new films have.
        #[serde(default)]
        alike: bool,
    },
    /// Whether new films begin with the speed, shape and onion skin of this one, or as the app comes.
    SetStart { like_this: bool },
    /// Looks for the user's films, for the shelf.
    ListFilms,
    /// Moves a film's folder to the Trash. Not the one that is open.
    TrashFilm { path: PathBuf },
    OpenProject { path: PathBuf },
    /// Copies the project to a new folder and goes on there.
    SaveAs { path: PathBuf },
    Rename { name: String },
    Undo,
    Redo,
    /// How exports in a format are compressed from now on, for all projects. What is left out is as it comes.
    SetEncoding {
        format: Format,
        #[serde(default)]
        encoding: Encoding,
    },
    /// Video: `out` is the file. Images: `out` is the folder. `range` null = all of it,
    /// whatever the play range is.
    Export {
        format: Format,
        out: PathBuf,
        /// Null = as was set for this format.
        #[serde(default)]
        encoding: Option<Encoding>,
        #[serde(default)]
        range: Option<[usize; 2]>,
        /// Null = the size of the pictures.
        #[serde(default)]
        size: Option<[u32; 2]>,
        /// Null = the one that is shown.
        #[serde(default)]
        angle: Option<u64>,
        /// In a video, put in the sounds as they are heard when it plays.
        #[serde(default)]
        sound: bool,
        /// Another shape than the film has, for this file only.
        #[serde(default)]
        shape: Option<[u32; 2]>,
        /// Go through it this many times, for a short film that is to loop.
        #[serde(default = "once")]
        times: usize,
    },

    // Interface
    SetCaptureKey { key: String },
    /// How large text and buttons are; 1 = as designed.
    SetScale { scale: f32 },
    Ui { ui: UiState },
    CancelJob { id: u64 },
    Dismiss { id: u64 },

    // Simulation
    /// Replaces the project with a scratch one in the given state. See [`Simulated`].
    Simulate { state: Box<Simulated> },
    /// Something goes wrong at the set of the simulated camera: it is pushed by some pixels, the
    /// light changes (1 = as before), an arm is in the way. Without any of them all is well again.
    SimulateTrouble {
        #[serde(default)]
        shift: [i32; 2],
        #[serde(default = "full")]
        light: f32,
        #[serde(default)]
        hand: bool,
    },
    /// Makes the camera look failed with this message; null = back to normal.
    SimulateCameraError { message: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selected {
    #[default]
    None,
    Overlay(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    #[default]
    Select,
    Pen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialog {
    /// The shelf of films.
    Films,
    /// Asks for the name of a new film.
    NewFilm,
    Export,
    /// How to connect phones, DSLRs and others.
    Cameras,
    ImportOverlay,
    Settings,
    /// Pictures that were taken out of the film, to put back.
    TakenOut,
    /// What all the keys do.
    Keys,
}

/// What the arrangement that the app comes with is called.
pub const DEFAULT_LAYOUT: &str = "Default";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    pub dialog: Option<Dialog>,
    pub dev_tools: bool,
    /// Whether docked panels other than the viewer and the timeline are shown.
    pub inspector: bool,
    /// Only the picture and a few large buttons, for small children and for strangers at a table.
    pub simple: bool,
    /// Only the picture, and in huge type where one is: for looking from across the room.
    pub big: bool,
    /// Width of a frame in the timeline, in points.
    pub timeline_zoom: f32,
}

impl Default for UiState {
    fn default() -> Self {
        UiState { dialog: None, dev_tools: false, inspector: true, simple: false, big: false, timeline_zoom: 108.0 }
    }
}

/// A state to put the app in. Everything is optional; what is left out is as in a new project.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Simulated {
    /// Fields of a project, as `/state` shows them. Frames whose file does not exist are left out.
    pub project: serde_json::Value,
    /// Draw this many test frames.
    pub frames: usize,
    /// Make those frames flicker by up to this fraction, such as 0.2.
    pub flicker: f32,
    /// Add a drawn overlay clip of this many frames at `overlay_fps`.
    pub overlay_frames: usize,
    /// How many such clips, each in its own row; left out = one.
    pub overlay_clips: Option<usize>,
    pub overlay_fps: Option<f64>,
    /// Add a sound in which these words are "said", half a second apart.
    pub words: Vec<String>,
    /// Timeline position; left out = live.
    pub pos: Option<usize>,
    pub playing: bool,
    pub camera: Option<String>,
    pub camera_error: Option<String>,
    pub selected: Selected,
    pub tool: Tool,
    pub ui: Option<UiState>,
}

fn full() -> f32 {
    1.0
}

fn middle() -> f32 {
    0.5
}

fn once() -> usize {
    1
}

fn yes() -> bool {
    true
}

impl Action {
    /// Those that only arrange the window.
    pub fn is_about_panels(&self) -> bool {
        use Action::*;
        matches!(
            self,
            MovePanel { .. } | ShowPanel { .. } | StackPanels { .. } | SizePanels { .. } | PlaceWindow { .. } | CloseWindow { .. }
                | SaveLayout { .. } | UseLayout { .. } | DeleteLayout { .. } | CollapseSection { .. }
        )
    }

    /// Its name as in JSON.
    pub fn name(&self) -> String {
        let value = serde_json::to_value(self).unwrap_or_default();
        value["type"].as_str().unwrap_or("?").to_owned()
    }
}

/// One of each, as documentation for the control API; a test keeps them parsing.
pub const EXAMPLES: &str = r#"[
{"type":"refresh_cameras"},
{"type":"select_camera","id":"sim"},
{"type":"invite_phones","on":true},
{"type":"add_network_camera","address":"rtsp://192.168.1.50/stream"},
{"type":"remove_network_camera","address":"rtsp://192.168.1.50/stream"},
{"type":"add_angle","camera":"sim-dslr","name":"From above"},
{"type":"show_angle","angle":0},
{"type":"rename_angle","angle":0,"name":"Front"},
{"type":"remove_angle","angle":7},
{"type":"capture"},
{"type":"set_timer","seconds":10},
{"type":"set_click","on":true},
{"type":"set_watch","on":true},
{"type":"collapse_section","section":"onion","on":true},
{"type":"goto","pos":3},
{"type":"goto_frame","frame":0},
{"type":"goto_live"},
{"type":"step","by":-1},
{"type":"play"},
{"type":"stop"},
{"type":"toggle_play"},
{"type":"play_end"},
{"type":"watch"},
{"type":"flip","on":true},
{"type":"set_fps","fps":12},
{"type":"set_per_picture","frames":2},
{"type":"hold_all","frames":2},
{"type":"set_loop","on":true},
{"type":"set_play_all","on":true},
{"type":"set_range","range":[2,8]},
{"type":"select_frames","range":[1,2]},
{"type":"delete_frames","from":1,"to":2},
{"type":"duplicate_frames","from":0,"to":0},
{"type":"hold","frame":3,"frames":8},
{"type":"move_frames","from":0,"to":1,"pos":4},
{"type":"retake_frame","frame":3},
{"type":"keep_old"},
{"type":"list_taken_out"},
{"type":"put_back","file":"000004.png"},
{"type":"pin","frame":3,"note":"the tail fell"},
{"type":"next_pin"},
{"type":"set_live_position","at":2},
{"type":"import_frames","paths":["/path/to/folder","/path/to/a.jpg"]},
{"type":"set_shape","shape":[9,16],"at":0.4},
{"type":"move_shape","on":true},
{"type":"set_part","frame":4,"at":0.8},
{"type":"show_grid","on":true},
{"type":"set_grid","lines":[3,2]},
{"type":"set_onion","onion":{"enabled":true,"before":3,"after":1,"opacity":0.5,"falloff":0.4,"tint":true}},
{"type":"set_even_brightness","on":true},
{"type":"put_overlay","overlay":{"kind":"path","name":"Arc","start":4,"path":{"anchors":[{"p":[0.2,0.8],"h_out":[0.2,-0.5]},{"p":[1.5,0.8],"h_in":[-0.2,-0.5]}],"ticks":12,"easing":"cubic_in_out"}}},
{"type":"put_overlay","overlay":{"kind":"path","path":{"anchors":[{"p":[0.2,0.5]},{"p":[1.5,0.5]}],"easing":{"custom":[0.4,0.0,0.2,1.0]}}}},
{"type":"move_layer","row":2,"to":0},
{"type":"set_layer","row":0,"visible":false},
{"type":"select","item":{"overlay":6}},
{"type":"show_overlays","on":true},
{"type":"import_overlay","source":"/path/to/video.mp4","start":1.5,"duration":10},
{"type":"import_overlay","source":"/path/to/voice.m4a","words":true,"at":0},
{"type":"put_overlay","overlay":{"id":6,"center":[0.9,0.5],"scale":[0.5,0.5],"rotation":15,"opacity":0.4,"start":4,"timing":{"mode":"real_time","speed":1.0}}},
{"type":"move_overlay","id":6,"start":12,"row":1},
{"type":"trim_overlay","id":6,"start":3,"end":20},
{"type":"cut_overlay","id":6,"at":10},
{"type":"cut_overlay"},
{"type":"find_words","id":6},
{"type":"start_recording"},
{"type":"stop_recording","keep":true},
{"type":"set_speech_model","id":"none"},
{"type":"delete_overlay","id":6},
{"type":"set_tool","tool":"pen"},
{"type":"new_project","name":"The red goat"},
{"type":"set_start","like_this":true},
{"type":"list_films"},
{"type":"trash_film","path":"/path/to/project"},
{"type":"open_project","path":"/path/to/project"},
{"type":"save_as","path":"/path/to/copy"},
{"type":"rename","name":"My film"},
{"type":"undo"},
{"type":"redo"},
{"type":"export","format":"mp4","out":"/tmp/film.mp4","range":[0,23],"sound":true,"times":1},
{"type":"export","format":"mov","out":"/tmp/film.mov","encoding":{"codec":"h265","crf":20,"ten_bit":true}},
{"type":"set_encoding","format":"mp4","encoding":{"codec":"h264","bitrate":8.0,"speed":"slow","keyframes":24,"audio_bitrate":256}},
{"type":"set_encoding","format":"gif","encoding":{"colors":64,"dither":"bayer","repeat":true}},
{"type":"set_capture_key","key":"Space"},
{"type":"move_panel","panel":"onion","to":{"window":{"at":[100,100],"size":[300,240]}}},
{"type":"move_panel","panel":"onion","to":"back"},
{"type":"move_panel","panel":"layer","to":{"beside":{"panel":"viewer","side":"left","size":300}}},
{"type":"move_panel","panel":"shot","to":{"with":{"panel":"onion","before":"onion"}}},
{"type":"move_panel","panel":"timeline","to":{"edge":{"side":"top"}}},
{"type":"show_panel","panel":"markers","on":false},
{"type":"stack_panels","panel":"shot","on":false},
{"type":"size_panels","path":[],"sizes":[480,420]},
{"type":"place_window","window":1,"at":[100,100],"size":[300,400]},
{"type":"close_window","window":1},
{"type":"save_layout","name":"Animating"},
{"type":"use_layout","name":"Animating"},
{"type":"use_layout","name":null},
{"type":"delete_layout","name":"Animating"},
{"type":"set_scale","scale":1.25},
{"type":"ui","ui":{"dialog":"export","dev_tools":true}},
{"type":"cancel_job","id":1},
{"type":"dismiss","id":1},
{"type":"simulate","state":{"frames":24,"overlay_frames":48,"project":{"fps":12},"pos":5,"playing":false,"camera":"sim"}},
{"type":"simulate_trouble","shift":[9,-4],"light":0.8,"hand":true},
{"type":"simulate_camera_error","message":"The camera was unplugged"}
]"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_parse_and_cover_every_action() {
        let examples: Vec<Action> = serde_json::from_str(EXAMPLES).unwrap();
        let names: std::collections::BTreeSet<_> = examples.iter().map(Action::name).collect();
        // serde lists every variant when it meets one it does not know.
        let err = serde_json::from_str::<Action>(r#"{"type":"?"}"#).unwrap_err().to_string();
        let known: std::collections::BTreeSet<_> =
            err.split('`').skip(3).step_by(2).map(str::to_owned).collect();
        assert!(known.len() > 30, "{err}");
        assert_eq!(names, known);
    }
}
