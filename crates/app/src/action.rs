//! Everything the app can be asked to do. As JSON: `{"type": "set_fps", "fps": 24}`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use crate::panels::{Pane, Place};
use crate::shortcuts::{Command, Keys};
use stopenmotion_core::{Easing, Interpolation, KeyRef, LayerKeyframes, Onion, Overlay, Property, Pt, Stroke, Value, sketch};
use stopenmotion_media::{Format, encoding::Encoding};

/// One thing the app can do. Agents and scripts read these descriptions, so they say what someone needs who
/// cannot see the window. Frames count from 0 here, and from 1 in the window.
// There are only ever a few at a time.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    // Camera
    /// Looks for cameras again: webcams, phones, DSLRs. `camera.available` in the state lists them.
    RefreshCameras,
    /// Lets phones connect as cameras over Wi-Fi, or disconnects them all. `phones` in the state then has the
    /// address to open on the phone, and says if a firewall on this computer keeps phones away from it.
    InvitePhones { on: bool },
    /// Adds a network camera by the address of its video stream (RTSP, HTTP), and uses it.
    AddNetworkCamera { address: String },
    /// Forgets a network camera.
    RemoveNetworkCamera { address: String },
    /// Adds a camera angle: from now on each capture takes a frame from every angle. Shows the new one.
    AddAngle {
        /// Id of a camera that no other angle uses; null = choose later.
        camera: Option<String>,
        name: Option<String>,
    },
    /// Shows another camera angle. 0 is the first one.
    ShowAngle { angle: u64 },
    /// Renames a camera angle.
    RenameAngle { angle: u64, name: String },
    /// Removes a camera angle and its frames. Undo brings them back.
    RemoveAngle { angle: u64 },
    /// Intervalometer, for time-lapse: captures a frame by itself every so many seconds. Null = stops it.
    SetTimer { seconds: Option<f64> },
    /// Captures a frame when a word is said, for hands that are full. It has to be said by itself, not in a sentence.
    /// Turned on, the microphone listens until this is turned off or the app quits; macOS asks the user for access
    /// the first time. Runs locally, with the dictation of macOS 26 or a small built-in model; only on older macOS it downloads one. Pauses during playback, voice-over
    /// recording and while a dialog is open. `voice_trigger` in the state has what was heard last.
    SetVoiceTrigger {
        on: bool,
        /// The word, or a short phrase. Null = the one it was. At first "capture".
        #[serde(default)]
        word: Option<String>,
    },
    /// Whether captures make a sound: a click, or two low tones if one failed.
    SetClick { on: bool },
    /// Whether to warn when the camera has moved, the light has changed or a hand was in a frame. What was
    /// noticed is `noticed` in the state.
    SetWatch { on: bool },
    /// Collapses or expands one section within a stack of panels. For a whole panel or group: `collapse_panels`.
    CollapseSection {
        /// layer, onion, shot, markers or angles.
        section: String,
        /// True = collapsed.
        on: bool,
    },
    /// Moves a panel of the window elsewhere, or into a window of its own.
    MovePanel {
        panel: Pane,
        to: Place,
        /// With all panels of its group, as they are.
        #[serde(default)]
        group: bool,
    },
    /// Opens a panel, in front of the others in its group, or closes it.
    ShowPanel { panel: Pane, on: bool },
    /// Collapses a panel, with its whole group, to its title, so that others get the room; or expands it. Its size
    /// is remembered.
    CollapsePanels { panel: Pane, on: bool },
    /// How a group of panels is shown: one below the other as a stack, or as tabs. Expands it if it is collapsed.
    StackPanels {
        /// Any panel in the group. As tabs, it is the one in front.
        panel: Pane,
        /// True = stack, false = tabs.
        on: bool,
    },
    /// Sets the sizes of all parts of a row or column of panels, in points.
    SizePanels {
        /// Id of a window with panels; null = the main window.
        #[serde(default)]
        window: Option<u64>,
        /// Leads to the row or column: numbers of the parts from the top of `settings.panels.main`, or of the
        /// window's `node`. Empty = the top itself.
        path: Vec<usize>,
        sizes: Vec<f32>,
    },
    /// Moves and resizes a window with panels, in points of the screen.
    PlaceWindow { window: u64, at: Option<[f32; 2]>, size: [f32; 2] },
    /// Closes a window with panels. They go back to where they were in the main window.
    CloseWindow { window: u64 },
    /// Saves the arrangement of the panels (workspace) under a name, replacing what has that name.
    SaveLayout { name: String },
    /// Switches to a saved arrangement of the panels (workspace). Null = the one the app comes with.
    UseLayout { name: Option<String> },
    /// Deletes a saved arrangement of the panels.
    DeleteLayout { name: String },
    /// Chooses the camera of the angle that is shown, by its id from `camera.available` in the state. Null =
    /// turns the camera off.
    SelectCamera { id: Option<String> },
    /// Captures a frame from every angle, at the live position. Fails if a camera is not ready.
    Capture,

    // Playhead and playback. `pos` counts timeline slots including the live one; `frame` counts frames from 0.
    /// Moves the playhead to a slot of the timeline. Slots are the frames plus the live view, which is at
    /// `project.live_at`. To go to a frame, `goto_frame` is easier.
    Goto { pos: usize },
    /// Moves the playhead to a frame.
    GotoFrame { frame: usize },
    /// Moves the playhead to the live view of the camera.
    GotoLive,
    /// Moves the playhead by some slots, back if negative.
    Step { by: i64 },
    /// Plays from the playhead.
    Play,
    /// Stops playback, where it is.
    Stop,
    /// Plays, or stops if it plays.
    TogglePlay,
    /// Plays the last second into the live view, to check the next increment.
    PlayEnd,
    /// Plays the whole film from its start and ends on the live view. A very short one a few times.
    Watch,
    /// Shows the frame before instead of what the playhead is on, to flip between the two.
    Flip { on: bool },
    /// Sets the frame rate of the project, 1 to 60 frames a second. Changes the speed of the film, not its frames.
    SetFps { fps: f64 },
    /// Shoot on 1s, 2s, 3s…: for how many frames each new capture is held. Does not change earlier frames.
    SetPerPicture { frames: usize },
    /// Re-times the whole film: holds every exposure for this many frames, and new ones too. Replaces single holds.
    HoldAll { frames: usize },
    /// Whether playback loops.
    SetLoop { on: bool },
    /// Whether playback includes all layers, to the end of the longest clip, or only the film.
    SetPlayAll { on: bool },
    /// In and out points of playback: first and last frame, both included. Null = the whole film. Exports ignore it.
    SetRange { range: Option<[usize; 2]> },

    // Frames
    /// Selects frames in the timeline, first and last included. Null = none.
    SelectFrames { range: Option<[usize; 2]> },
    /// Deletes frames `from` to `to`, both included. Undo or `put_back` restores them; their files stay.
    DeleteFrames { from: usize, to: usize },
    /// Duplicates frames `from` to `to`, both included, right after them. The copies are exposures of their own,
    /// which can be moved, held, retaken or deleted by themselves. To show a frame longer, use `hold`.
    DuplicateFrames { from: usize, to: usize },
    /// Changes the exposure (hold) of one sketch: for how many frames in all it is shown.
    Hold {
        /// Any frame of the exposure. Null = the one at the playhead, or on the live view the last one.
        #[serde(default)]
        frame: Option<usize>,
        frames: usize,
    },
    /// Moves frames `from` to `to`, both included, in front of what is at timeline slot `pos` now.
    MoveFrames { from: usize, to: usize, pos: usize },
    /// Retake: the next capture replaces this frame, with its whole hold. The original stays until then.
    RetakeFrame { frame: usize },
    /// Looks up deleted and replaced frames that can be restored. Their files are then in `taken_out` of the
    /// state, for `put_back`.
    ListTakenOut,
    /// Restores a deleted frame by its file name, at its old place or after the frame that is shown.
    PutBack { file: String },
    /// Cancels a retake and keeps the original frame.
    KeepOld,
    /// Marker: marks a frame, with a note that may be empty. Null note = removes the marker.
    Pin {
        /// Null = the one at the playhead.
        #[serde(default)]
        frame: Option<usize>,
        note: Option<String>,
    },
    /// Moves the playhead to the next marker.
    NextPin,
    /// Where the next captures go: in front of frame `at`. The number of frames = at the end.
    SetLivePosition { at: usize },
    /// Imports image files, or folders of them, as frames of the film. They land where the next capture would.
    ImportFrames { paths: Vec<PathBuf> },

    // Drawing aids
    /// Aspect ratio (crop) of the film, for playback and export. Source frames are not changed.
    SetShape {
        /// Width and height, such as [16, 9], [9, 16] or [239, 100], up to 10 to 1. Null = the full frame.
        shape: Option<[u32; 2]>,
        /// Which part of the frame: 0 = the left or top, 0.5 = the middle, 1 = the right or bottom.
        #[serde(default = "middle")]
        at: f32,
    },
    /// Whether the crop moves during the film, by keyframes set with `set_part`.
    MoveShape { on: bool },
    /// Crop keyframe: which part of the frame is shown here, 0 to 1, when the crop moves. In between it is
    /// interpolated. Null = removes the keyframe.
    SetPart { frame: usize, at: Option<f32> },
    /// Shows or hides the composition grid. It is never exported.
    ShowGrid { on: bool },
    /// Number of vertical and horizontal lines of the grid, 0 to 50 each. [2, 2] = rule of thirds.
    SetGrid { lines: [u32; 2] },
    /// Onion skinning over the live view. Fields that are left out stay as they are.
    SetOnion { onion: Onion },
    /// Deflicker: evens out exposure in playback and export. Source files stay as they are.
    SetEvenBrightness { on: bool },
    /// Shows or hides all references in the picture: videos, images, motion paths and sketches that are not exported.
    ShowOverlays { on: bool },
    /// Adds a layer to animate against, from a video, audio or image file, a folder of images, or an http(s)
    /// address such as a YouTube link. Video and images begin as references, which are not exported; see `set_layer`.
    ImportOverlay {
        /// Path or http(s) address.
        source: String,
        /// Of a video, take only the audio.
        #[serde(default)]
        sound: bool,
        /// Transcribe the audio, to mark each word on the timeline for lip sync. Runs locally; downloads the
        /// model of the settings if it is not there yet.
        #[serde(default = "yes")]
        words: bool,
        /// Second of the source to begin at.
        #[serde(default)]
        start: f64,
        /// Seconds to take; null = all the rest.
        #[serde(default)]
        duration: Option<f64>,
        /// Frame of the film at which the layer starts; null = the playhead.
        #[serde(default)]
        at: Option<usize>,
    },
    /// Changes the layer with this id: opacity, position, scale, rotation, speed, volume, easing and so on.
    /// Fields that are left out stay as they are. With id 0 (or none) and kind `path` it adds a motion path, with
    /// kind `sketch` a sketch layer, which is easier to fill with `draw`.
    PutOverlay { overlay: Overlay },
    /// Keyframe: gives the position, scale, rotation or opacity of a visual layer a value at a frame. The first one
    /// makes the property animated; it is interpolated between keyframes. `project.overlays` in the state has them.
    SetKeyframe {
        id: u64,
        property: Property,
        /// Frame of the film. Null = the playhead.
        #[serde(default)]
        frame: Option<i64>,
        /// [x, y] for position and scale, or a number. Null = what it is there now.
        #[serde(default)]
        value: Option<Value>,
        /// From this keyframe to the next. Null = as it is.
        #[serde(default)]
        easing: Option<Easing>,
    },
    /// Replaces all keyframes of some layers at once, to write a whole animation.
    PutKeyframes {
        layers: Vec<LayerKeyframes>,
        /// Selects these afterwards. Null = leaves the selection.
        #[serde(default)]
        select: Option<Vec<KeyRef>>,
    },
    /// Selects keyframes, also of several layers. The Layer panel then has their properties. An empty list = none.
    SelectKeyframes { keys: Vec<KeyRef> },
    /// Moves keyframes in time, and adds to their values. One that lands on another replaces it.
    MoveKeyframes {
        /// Null = the selected ones.
        #[serde(default)]
        keys: Option<Vec<KeyRef>>,
        /// Frames, back if negative.
        #[serde(default)]
        by: i64,
        #[serde(default)]
        add: Option<Value>,
    },
    /// Deletes keyframes. A property without any left stays as it was.
    DeleteKeyframes {
        /// Null = the selected ones.
        #[serde(default)]
        keys: Option<Vec<KeyRef>>,
    },
    /// Interpolation into and out of keyframes: linear, ease (easy ease), smooth (auto Bézier) or hold.
    InterpolateKeyframes {
        /// Null = the selected ones.
        #[serde(default)]
        keys: Option<Vec<KeyRef>>,
        how: Interpolation,
    },
    /// Sets the exact easing from keyframes to the next one of each, such as a custom Bézier curve.
    EaseKeyframes {
        /// Null = the selected ones.
        #[serde(default)]
        keys: Option<Vec<KeyRef>>,
        easing: Easing,
    },
    /// Removes the animation of a layer, which stays as it is at the playhead.
    ClearKeyframes {
        id: u64,
        /// Null = of all properties.
        #[serde(default)]
        property: Option<Property>,
    },
    /// Moves the playhead to the next or previous keyframe or sketch of the selected layer, or of all.
    StepKeyframe { forward: bool },
    /// Parents a visual layer to another: it then moves, scales and turns along with it, and its own position,
    /// scale and rotation are relative to it. What follows a motion path goes along the path. Nothing jumps.
    SetParent {
        id: u64,
        /// Null = none.
        parent: Option<u64>,
    },
    /// Sets the point that a layer turns and scales around. The picture stays where it is at the playhead.
    SetAnchorPoint {
        id: u64,
        /// From the middle of the layer, in units of the frame's height at scale 1.
        anchor: Pt,
    },
    /// Draws on a layer of its own, frame by frame, as markup or to plan moves and their timing, also on frames that
    /// are not captured yet. It is a reference and never in the film. Each sketch is shown until the next one. On a
    /// frame that has no sketch of its own yet this begins a new one, and the one before ends there.
    Draw {
        /// A sketch layer. Null = the selected one, or else a new one.
        #[serde(default)]
        id: Option<u64>,
        /// Frame of the film. Null = the playhead. Outside the layer, that grows up to there.
        #[serde(default)]
        frame: Option<i64>,
        /// Added in front of those that are there.
        strokes: Vec<Stroke>,
        /// In place of those that are there. Without strokes this makes a blank sketch, to show nothing from here on.
        #[serde(default)]
        replace: bool,
    },
    /// Erases what is under a line from the sketch on a frame. Strokes are cut where it crosses them.
    Erase {
        /// A sketch layer. Null = the selected one.
        #[serde(default)]
        id: Option<u64>,
        /// Frame of the film, which has a sketch of its own. Null = the playhead.
        #[serde(default)]
        frame: Option<i64>,
        /// [x, y] in units of the frame's height, as in strokes.
        points: Vec<Pt>,
        /// Of the eraser, in units of the frame's height.
        width: f32,
    },
    /// Moves a sketch to another frame, to time it, or copies it there. It replaces a sketch that is there.
    MoveSketch {
        /// A sketch layer. Null = the selected one.
        #[serde(default)]
        id: Option<u64>,
        /// Frame of the film on which the sketch is, or is still shown.
        from: i64,
        to: i64,
        /// Leaves it where it is, too.
        #[serde(default)]
        copy: bool,
    },
    /// Holds a sketch for this many frames in all. Those after it keep their lengths and move along.
    HoldSketch {
        /// A sketch layer. Null = the selected one.
        #[serde(default)]
        id: Option<u64>,
        /// Any frame of the film on which it is shown. Null = the playhead.
        #[serde(default)]
        frame: Option<i64>,
        frames: u32,
    },
    /// Deletes the sketch that is shown on a frame. The one before it is then shown there.
    DeleteSketch {
        /// A sketch layer. Null = the selected one.
        #[serde(default)]
        id: Option<u64>,
        /// Any frame of the film on which it is shown. Null = the playhead.
        #[serde(default)]
        frame: Option<i64>,
    },
    /// Re-times all sketches of a layer: on 1s, 2s, 3s…, from the first one on.
    ExposeSketches {
        /// A sketch layer. Null = the selected one.
        #[serde(default)]
        id: Option<u64>,
        /// For how many frames each is shown.
        frames: u32,
    },
    /// What the user draws with in the viewer: shape, color and size of the brush, and size of the eraser. Fields
    /// that are left out stay as they are. `draw` does not go by this.
    SetBrush { brush: Brush },
    /// Shows the animated properties of a layer in the timeline, a line for each, or only a summary.
    ExpandLayer { id: u64, on: bool },
    /// Reorders layers: moves the one in `row` to where row `to` is. Row 0 is the top layer, in front.
    MoveLayer { row: usize, to: usize },
    /// Shows, hides, mutes, locks or unlocks a whole layer, or makes it part of the film or a reference. Null = as it is.
    SetLayer {
        row: usize,
        /// For audio, false = muted.
        #[serde(default)]
        visible: Option<bool>,
        #[serde(default)]
        locked: Option<bool>,
        /// true = it is in the film and its exports, false = it is a reference to animate against. Motion paths are
        /// always references.
        #[serde(default)]
        export: Option<bool>,
    },
    /// Moves a clip in time, or to another layer. It goes to the nearest place that is free.
    MoveOverlay {
        id: u64,
        /// Frame of the film at which it starts. May be negative.
        start: i64,
        /// Null = its own layer; one past the last = a new layer.
        #[serde(default)]
        row: Option<usize>,
    },
    /// Trims a clip: moves its ends, showing more or less of the source.
    TrimOverlay {
        id: u64,
        /// First frame of the film at which it is shown.
        #[serde(default)]
        start: Option<i64>,
        /// The frame after its last.
        #[serde(default)]
        end: Option<i64>,
    },
    /// Splits a clip in two.
    CutOverlay {
        /// Null = the selected one, or without a selection all at that frame.
        #[serde(default)]
        id: Option<u64>,
        /// The split is before this frame of the film. Null = the playhead.
        #[serde(default)]
        at: Option<usize>,
    },
    /// Records a voice-over with the microphone while the film plays from the playhead, or from the start. macOS
    /// asks the user for access the first time.
    StartRecording,
    /// Ends the voice-over recording.
    StopRecording {
        /// True = adds it as an audio layer, false = throws it away.
        keep: bool,
    },
    /// Transcribes an audio layer (again) and marks its words on the timeline.
    FindWords { id: u64 },
    /// Chooses the transcription model by its id from `speech_models` in the state; "none" = off.
    SetSpeechModel { id: String },
    /// Duplicates a layer, with its keyframes and its parent, in front of it.
    DuplicateOverlay { id: u64 },
    /// Deletes a clip, motion path or sketch layer. Undo brings it back.
    DeleteOverlay { id: u64 },
    /// Selects a layer, whose properties are then in the Layer panel: {"overlay": id} or "none".
    Select { item: Selected },
    /// Chooses the tool of the viewer: select, pen to draw a motion path by hand, or draw to draw on a sketch layer
    /// with the brush.
    SetTool { tool: Tool },

    // Project
    /// Creates a new project and opens it. The one that was open is saved.
    NewProject {
        /// Folder for it, which must not exist yet. Null = by name in the usual folder.
        #[serde(default)]
        path: Option<PathBuf>,
        #[serde(default)]
        name: Option<String>,
        /// With frame rate, exposure, aspect ratio and onion skinning of the open project, instead of the defaults.
        #[serde(default)]
        alike: bool,
    },
    /// Defaults for new projects: like the open one (frame rate, exposure, aspect ratio, onion skinning), or as
    /// the app comes.
    SetStart { like_this: bool },
    /// Reads the list of all projects. They are then in `films` in the state.
    ListFilms,
    /// Moves a project folder to the Trash. Not the one that is open.
    TrashFilm { path: PathBuf },
    /// Opens a project by its folder. The one that was open is saved.
    OpenProject { path: PathBuf },
    /// Copies the project to a new folder and continues there.
    SaveAs { path: PathBuf },
    /// Renames the project, and its folder.
    Rename { name: String },
    /// Undoes the last change to the project.
    Undo,
    /// Redoes what was undone.
    Redo,
    /// Compression and encoding of exports in a format from now on, for all projects. Fields that are left out
    /// go back to the default.
    SetEncoding {
        format: Format,
        #[serde(default)]
        encoding: Encoding,
    },
    /// Exports the film: video (mp4, mov), gif, or an image sequence (jpg, png, tiff, bmp, webp). In it are the
    /// captured frames, and over them all visible layers that are exported, in the order of the timeline. With
    /// `layer` it is one layer by itself. Never replaces a file. It is done when `jobs` in the state is empty.
    Export {
        format: Format,
        /// The file for a video or GIF, the new folder for an image sequence.
        out: PathBuf,
        /// Null = as set for this format with `set_encoding`.
        #[serde(default)]
        encoding: Option<Encoding>,
        /// First and last frame, both included. Null = the whole film, whatever the in and out points are.
        #[serde(default)]
        range: Option<[usize; 2]>,
        /// Width and height in pixels. Null = the size of the frames.
        #[serde(default)]
        size: Option<[u32; 2]>,
        /// Camera angle. Null = the one that is shown.
        #[serde(default)]
        angle: Option<u64>,
        /// Include the audio layers, as they are heard in playback. Only video can hold them.
        #[serde(default)]
        sound: bool,
        /// Aspect ratio for this export only. Null = that of the project.
        #[serde(default)]
        shape: Option<[u32; 2]>,
        /// Only this layer, by the id of any of its clips, at its time in the film. 0 = only the captured frames.
        /// Null = the film, with everything that is in it.
        #[serde(default)]
        layer: Option<u64>,
        /// Red, green, blue: what is behind layers where there is no captured frame. Null = transparent in PNG, TIFF,
        /// WebP, and MOV with ProRes 4444 or 4444 XQ, and black in all others.
        #[serde(default)]
        background: Option<[u8; 3]>,
        /// Play it this many times in a row, for short loops.
        #[serde(default = "once")]
        times: usize,
    },

    // Interface
    /// Remaps a keyboard shortcut: gives a command these keys and no others. `shortcuts` in the state has all
    /// commands with their keys.
    SetShortcut {
        command: Command,
        /// None = no key.
        keys: Vec<Keys>,
        /// Take a key from the command that has it. Without this it fails and says which one that is.
        #[serde(default)]
        replace: bool,
    },
    /// Gives a command the keys it came with. Null = all commands.
    ResetShortcuts { command: Option<Command> },
    /// Interface scale, 0.8 to 2. 1 = 100%.
    SetScale { scale: f32 },
    /// Whether agents and scripts may reach this app. Turned off, only the user can turn it on again, in Settings.
    AllowAgents { on: bool },
    /// Looks for a newer release of the app. `update` in the state then says what there is.
    CheckForUpdates,
    /// Whether to look for new releases at the start and once a day. Nothing is installed without being asked for.
    SetUpdateChecks { on: bool },
    /// Downloads the newer release that was found and puts it in place of this one. It is used from the next start
    /// on, for example with `restart`.
    InstallUpdate,
    /// Saves, closes the app and opens it again with this project. Fails while something is captured, recorded or
    /// exported.
    Restart,
    /// Opens or closes dialogs, monitor view, kiosk mode, side panels, developer tools, and sets the timeline zoom.
    /// Fields that are left out stay as they are.
    Ui { ui: UiState },
    /// Cancels a running job, such as an export, by its id from `jobs` in the state.
    CancelJob { id: u64 },
    /// Dismisses a notice by its id from `notices` in the state.
    Dismiss { id: u64 },

    // Simulation
    /// For testing the app: opens a scratch project in the given state. Not for real work.
    Simulate { state: Box<Simulated> },
    /// For testing the app: something goes wrong at the simulated camera. Without any field all is well again.
    SimulateTrouble {
        /// The camera was pushed by some pixels.
        #[serde(default)]
        shift: [i32; 2],
        /// Brightness of the light; 1 = as before.
        #[serde(default = "full")]
        light: f32,
        /// An arm is in the way.
        #[serde(default)]
        hand: bool,
    },
    /// For testing the app: the voice trigger hears this, without a microphone.
    SimulateSpeech { text: String },
    /// For testing the app: the camera looks failed with this message. Null = back to normal.
    SimulateCameraError { message: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Selected {
    #[default]
    None,
    Overlay(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    #[default]
    Select,
    Pen,
    Draw,
}

/// What a stroke in the viewer becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrushShape {
    #[default]
    Pencil,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Eraser,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Brush {
    pub shape: BrushShape,
    /// Red, green, blue: 0 to 255.
    pub color: [u8; 3],
    /// In units of the frame's height, 0.001 to 0.2.
    pub width: f32,
    /// Size of the eraser, in the same units.
    pub eraser: f32,
}

impl Default for Brush {
    fn default() -> Self {
        Brush { shape: BrushShape::Pencil, color: sketch::COLOR, width: sketch::WIDTH, eraser: 0.04 }
    }
}

impl Brush {
    pub fn sanitize(&mut self) {
        let fit = |v: f32, or: f32| if v.is_finite() { v.clamp(*sketch::WIDTHS.start(), *sketch::WIDTHS.end()) } else { or };
        (self.width, self.eraser) = (fit(self.width, sketch::WIDTH), fit(self.eraser, 0.04));
    }
    /// The size of what is chosen: eraser or brush.
    pub fn size(&mut self) -> &mut f32 {
        if self.shape == BrushShape::Eraser { &mut self.eraser } else { &mut self.width }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct UiState {
    /// The dialog that is open.
    pub dialog: Option<Dialog>,
    pub dev_tools: bool,
    /// Whether docked panels other than the viewer and the timeline are shown.
    pub inspector: bool,
    /// Kiosk mode: viewer and a few large buttons.
    pub simple: bool,
    /// Monitor view: viewer only, with a large readout.
    pub big: bool,
    /// Width of a frame in the timeline, in points, 6 to 240.
    pub timeline_zoom: f32,
}

impl Default for UiState {
    fn default() -> Self {
        UiState { dialog: None, dev_tools: false, inspector: true, simple: false, big: false, timeline_zoom: 108.0 }
    }
}

/// A state to put the app in. Everything is optional; what is left out is as in a new project.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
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
            MovePanel { .. } | ShowPanel { .. } | CollapsePanels { .. } | StackPanels { .. } | SizePanels { .. } | PlaceWindow { .. } | CloseWindow { .. }
                | SaveLayout { .. } | UseLayout { .. } | DeleteLayout { .. } | CollapseSection { .. }
        )
    }

    /// For the log: without all the points of sketches, which there can be very many of.
    pub fn in_short(&self) -> serde_json::Value {
        let mut action = self.clone();
        let (mut strokes, mut points) = (None, None);
        match &mut action {
            Action::Draw { strokes: s, .. } => strokes = Some(std::mem::take(s).len()),
            Action::Erase { points: p, .. } => points = Some(std::mem::take(p).len()),
            Action::PutOverlay { overlay } => strokes = overlay.sketch.take().map(|s| s.sketches.iter().map(|d| d.strokes.len()).sum()),
            _ => {}
        }
        let mut value = serde_json::to_value(&action).unwrap_or_default();
        for (name, count) in [("strokes", strokes), ("points", points)] {
            if let Some(count) = count {
                value[name] = count.into();
            }
        }
        value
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
{"type":"set_voice_trigger","on":true,"word":"capture"},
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
{"type":"set_keyframe","id":6,"property":"position","frame":0,"value":[0.4,0.5],"easing":{"custom":[0.33,0.0,0.67,1.0]}},
{"type":"set_keyframe","id":6,"property":"rotation","value":45},
{"type":"put_keyframes","layers":[{"id":6,"keyframes":{"scale":[{"at":0,"value":[1,1]},{"at":12,"value":0.5,"easing":"hold"}],"rotation":[{"at":0,"value":0,"easing":"cubic_in_out"},{"at":12,"value":90}]}}]},
{"type":"select_keyframes","keys":[{"layer":6,"property":"rotation","frame":12}]},
{"type":"move_keyframes","by":3,"add":10},
{"type":"interpolate_keyframes","how":"smooth"},
{"type":"ease_keyframes","easing":{"custom":[0.33,0.0,0.67,1.0]}},
{"type":"step_keyframe","forward":true},
{"type":"delete_keyframes","keys":[{"layer":6,"property":"rotation","frame":12}]},
{"type":"clear_keyframes","id":6,"property":"scale"},
{"type":"set_parent","id":6,"parent":7},
{"type":"set_parent","id":6,"parent":null},
{"type":"set_anchor_point","id":6,"anchor":[0.0,0.4]},
{"type":"draw","frame":12,"strokes":[{"points":[[0.4,0.7],[0.6,0.45],[0.9,0.4]],"color":[255,82,72],"width":0.006,"arrow":true},{"points":[[1.2,0.5]],"width":0.03}]},
{"type":"draw","id":8,"frame":20,"strokes":[],"replace":true},
{"type":"erase","id":8,"frame":12,"points":[[0.5,0.5],[0.7,0.5]],"width":0.05},
{"type":"move_sketch","id":8,"from":12,"to":15},
{"type":"move_sketch","from":15,"to":18,"copy":true},
{"type":"hold_sketch","id":8,"frame":12,"frames":4},
{"type":"delete_sketch","id":8,"frame":18},
{"type":"expose_sketches","id":8,"frames":2},
{"type":"set_brush","brush":{"shape":"pencil","color":[90,170,255],"width":0.008}},
{"type":"expand_layer","id":6,"on":true},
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
{"type":"duplicate_overlay","id":6},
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
{"type":"set_shortcut","command":"capture","keys":["Space","F5"]},
{"type":"set_shortcut","command":"grid","keys":["Cmd+Shift+G"],"replace":true},
{"type":"reset_shortcuts","command":"grid"},
{"type":"move_panel","panel":"onion","to":{"window":{"at":[100,100],"size":[300,240]}}},
{"type":"move_panel","panel":"onion","to":"back"},
{"type":"move_panel","panel":"layer","to":{"beside":{"panel":"viewer","side":"left","size":300}}},
{"type":"move_panel","panel":"shot","to":{"with":{"panel":"onion","before":"onion"}}},
{"type":"move_panel","panel":"timeline","to":{"edge":{"side":"top"}}},
{"type":"move_panel","panel":"shot","to":{"edge":{"side":"left"}},"group":true},
{"type":"show_panel","panel":"markers","on":false},
{"type":"stack_panels","panel":"shot","on":false},
{"type":"collapse_panels","panel":"timeline","on":true},
{"type":"size_panels","path":[],"sizes":[480,420]},
{"type":"place_window","window":1,"at":[100,100],"size":[300,400]},
{"type":"close_window","window":1},
{"type":"save_layout","name":"Animating"},
{"type":"use_layout","name":"Animating"},
{"type":"use_layout","name":null},
{"type":"delete_layout","name":"Animating"},
{"type":"set_scale","scale":1.25},
{"type":"allow_agents","on":true},
{"type":"check_for_updates"},
{"type":"set_update_checks","on":true},
{"type":"install_update"},
{"type":"restart"},
{"type":"ui","ui":{"dialog":"export","dev_tools":true}},
{"type":"cancel_job","id":1},
{"type":"dismiss","id":1},
{"type":"simulate","state":{"frames":24,"overlay_frames":48,"project":{"fps":12},"pos":5,"playing":false,"camera":"sim"}},
{"type":"simulate_trouble","shift":[9,-4],"light":0.8,"hand":true},
{"type":"simulate_speech","text":"Capture."},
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
