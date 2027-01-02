# stopenmotion

An open source stop motion app, written in Rust. Capture from any camera with onion skinning, motion paths with easing, reference video and audio, and export with sound.

[CHANGELOG.md](CHANGELOG.md) says what is new. [docs/PRODUCT.md](docs/PRODUCT.md) says where this is going and why.

## Get it

Download the newest version for your system from the [releases](https://github.com/qdozaq/stopenmotion/releases/latest).

- **macOS:** open the `.dmg` and drag stopenmotion to Applications. The app is not notarized by Apple, so macOS stops the first start: go to System Settings › Privacy & Security and choose Open Anyway.
- **Windows:** run the `-setup.exe`. It needs no administrator. Windows SmartScreen warns, as the app is not signed: choose More info, then Run anyway. The other `.exe` is the app by itself, without an installer.
- **Linux:** make the `.AppImage` executable and run it.

### Requirements

| | macOS | Windows | Linux |
|---|---|---|---|
| **System** | macOS 14 or newer | Windows 10 or newer, 64-bit | Ubuntu 24.04, Debian 12 or newer, or another with glibc 2.36 |
| **Processor** | Apple silicon or Intel | Intel or AMD with AVX2 (most since 2013) | Intel or AMD with AVX2 (most since 2013) |
| **ffmpeg 5.1 or newer** | `brew install ffmpeg` | `winget install ffmpeg` | `apt install ffmpeg` |

The app opens and captures without [ffmpeg](https://ffmpeg.org), but video, sound, network cameras and most exports need it. yt-dlp is only needed for YouTube links, and libgphoto2 for DSLRs.

**On Linux and Windows the app is experimental.** Webcams do not work there yet; phones and network cameras are meant to. Every release is tested there with a simulated camera only. On Windows, agents and scripts reach the app only with `--control`.

### Updates

The app asks GitHub for a newer version at the start and once a day, and shows an Update button at the top when there is one. Nothing is installed until you choose Install, and you restart when it suits you: your project is saved and opens again. Every update is checked against a key in the app. Settings › Updates turns the check off.

## Build it

You need [Rust](https://rustup.rs) and cmake, which builds the speech recognition. On a Mac, the command line tools of Xcode as well; on Linux, `libasound2-dev` and clang; on Windows, Visual Studio's C++ tools, and `TRANSCRIBE_CMAKE_ARGS` set to `-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded`.

```sh
brew install cmake ffmpeg yt-dlp
cargo run --release
```

On macOS, build an app bundle so that the app can ask for the camera under its own name:

```sh
./scripts/bundle-macos.sh && open dist/stopenmotion.app
```

What you build yourself does not look for updates.

## Cameras

Choose one in the camera menu at the top. New ones appear there by themselves a few seconds after you connect them, and a camera that was unplugged goes on when it is back. "Connect a camera or phone…" explains each kind.

- **Webcams, HDMI capture boxes and virtual cameras** (OBS, a camera maker's webcam program): just connect them.
- **iPhone with the same Apple Account as the Mac:** in the menu by itself (Continuity Camera).
- **Any iPhone or Android phone:** scan a code, and the phone opens a page that is the camera. Nothing to install on the phone. Both must be on the same Wi-Fi; pictures go straight from the phone to your computer. The browser warns about the page once, unless you have `brew install cloudflared`: then the page, but never the pictures, comes through a temporary Cloudflare address. macOS may ask whether stopenmotion may accept incoming connections and use the local network; allow both, or the phone cannot reach it. If the page does not load, the dialog says whether the firewall of this computer is in the way.
- **Android 14 or newer, by cable:** tap the USB notification on the phone and choose Webcam.
- **DSLR and mirrorless cameras, by USB:** live view, and photos at full size as the camera makes them. Needs `brew install libgphoto2`, which knows [these cameras](http://www.gphoto.org/proj/libgphoto2/support.php). Set the camera to M, manual focus, and JPEG or RAW and JPEG. To get at the camera, the app ends `ptpcamerad`, the part of macOS that takes every camera for Photos and Image Capture; macOS starts it again by itself. Take pictures in the app: ones taken with the camera's own button while it is connected are not kept. Files on the memory card are never deleted.
- **Network cameras:** anything with a video address that ffmpeg can read, such as `rtsp://192.168.1.50/stream`. Addresses are kept in the settings file as you typed them, with any password.

### Several angles at once

"Add another angle" in the camera menu adds a camera. From then on every capture takes a frame from each of them, and a strip at the left shows what each one sees. The first angle can be a DSLR, the second a phone, the third a webcam; there can be up to nine.

- Click an angle, or press its number, to look at it. The live view, onion skin, timeline, motion paths and visual layers are those of that angle. Audio is shared.
- A frame holds a picture from each angle, so moving, deleting and taking frames again keeps the angles in step.
- If a camera is not ready nothing is taken, and the app says which one it is: once you have moved your puppet, a missing angle cannot be made up for. Choose "No camera" for an angle to go on without it.
- Export writes a file for each angle, all of the same length, ready to cut between in a video editor. Where an angle has no picture, the one before stays up.

A project with several angles can only be opened with this version or a newer one.

## Use it

Space captures. The line under the viewer shows the frame, the exposure and the actions for it, each with its key. `K` lists all shortcuts.

### Capture

- **Onion skinning (S):** frames before, frames after and opacity, with falloff and tint under More. It covers the live view; "Show on captured frames" adds it when you scrub.
- **Shoot on 1s, 2s, 3s or 4s.** "Apply" re-times the frames you already have.
- **Flip (F):** hold to see the last frame, tap to flip automatically.
- **Play last second (Enter)** runs into the live view, to check the next increment.
- **Intervalometer:** captures at a fixed interval.
- **Motion paths (B)** are layers. Click to add points, drag to pull out Bézier handles. Ticks along the path show each increment. Easing is linear, quadratic or cubic (in, out, in-out), or a custom Bézier curve you edit in the graph.
- **Grid (D):** as many vertical (x) and horizontal (y) lines as you like. 2 × 2 is the rule of thirds.
- **Aspect ratio:** 16:9, 9:16, 1:1, 4:5, 4:3, 2.39:1, or your own under Custom, such as 2.35:1. "Animate crop" keyframes the crop. Source frames stay whole.
- **Monitor view (Z):** viewer only, with a readout you can read from the set.
- **Voice trigger (H),** the microphone in the Capture button: say a word and it captures, with both hands on the puppet. The word is "capture", or any other you type. While it listens, the bottom edge of the button shows the input level. It counts only when said by itself, so you can talk while you work. If it understands your word as another one, the popup says what it heard, and "Use this" takes that. Clear words work best: "capture", "action", "next", "picture"; "take", "go" and "shoot" are often misheard. A frame is taken about a third of a second after you have said it. It pauses during playback, voice-overs and dialogs, and is off again after a restart. Everything runs on your computer and nothing is recorded or downloaded: on macOS 26 and later it uses the system's own dictation, and on Linux and Windows a 5 MB model for English that is part of the app. Only macOS 14 and 15 need the model for transcripts, which is downloaded once.
- **Warnings** when the camera or the light has changed since the last frame. Settings turns them off.

### Edit

- Go to a frame with the arrow keys, by clicking it, or by typing its number.
- **Retake (T)** replaces a frame. The original is onion skinned over the live view and stays until the new one is there. Esc cancels.
- **Hold (+ and −)** changes how many frames an exposure lasts. You can also drag its right edge in the timeline.
- `,` and `.` move a frame, or drag it. Shift-click selects a range.
- **Markers (M)**, with notes, also during playback. N goes to the next one.
- Right-click a frame to insert captures after it.
- **I and O** set the in and out points for playback. An export is the whole film unless you say otherwise.
- **Deflicker (E)** evens out exposure in playback and export. Source files are never changed.
- **Deleted frames**, in the project menu, restores what you deleted or retook, also weeks later.

### Layers

Under the frames in the timeline are layers: video, images, audio, motion paths and sketches. Each is a **reference** to animate against, or **exported** with the film. **Add layer** at the left of the timeline, right-click anywhere in it to add one at that frame, or drop a file. The head of each layer exports it, hides or mutes it, locks it and selects it.

- **Arrange:** drag a head up or down. The top layer is in front. `⌘]` and `⌘[` move the selected one, and its menu brings it to the front or sends it to the back.
- **Place:** drag a clip to move it in time, an end to trim it. `C` splits it at the playhead, `⌘D` duplicates it with its keyframes.
- **Edit:** select a layer, in the timeline or in the viewer, and its properties are in the Layer panel:
  - **Video and image:** opacity, position, scale, rotation, and for video speed, duration, loop and frame rate. In the viewer, drag to move, corners to scale (Alt for x and y separately), the knob to rotate.
  - **Audio:** start, speed, duration, loop, volume and transcript.
  - **Motion path:** start, duration, easing, tick size and color. The clip shows the easing. Dragging an end changes how many frames the move takes.
  - **Sketch:** see below.
- Drag the line above the timeline for more room. `R` hides all references.
- The microphone records a voice-over during playback; macOS asks once for access.
- **Transcribe** marks each word on the timeline for lip sync. It runs locally. If Handy or Hugging Face's tools already have the model, that copy is used; otherwise it is downloaded once, if you say so.

### Reference or export

The export button at the head of a layer, or "Use as" in the Layer panel, makes it part of the film or a reference. Video, images and sketches begin as references, audio is exported, and motion paths are always guides.

- **Order:** the top layer in the timeline is in front. The captured frames are behind all layers.
- **What you see is what is exported,** with position, scale, rotation, opacity, keyframes and parents. Play "Film only" (`A`) to see the film without references.
- **Length:** the film goes on for as long as an exported layer does, also after the last captured frame. Audio is cut where the picture ends.
- **Several exports at once:** in the export dialog, tick "Film", "Captured frames only", and any exported layer by itself. Each gets a file of its own, one after the other, and all start at the same frame, so they line up in an editing program.
- **Transparency:** a layer by itself has a transparent background in PNG, TIFF, WebP, and MOV with ProRes 4444. In other formats it is black or white.

New images are kept at up to 3840 pixels, and video and image sequences at up to 1920. Layers added with version 0.1.1 or older have at most 1280; add them again to export them sharper.

### Sketch

A sketch layer is for marking up frames, and for planning a move before you film it: rough poses at the frames where they belong, then play it to feel the timing. `Q`, or **Add layer** › Sketch. It begins as a reference; export it for an animatic or a drawn effect.

- **Draw on any frame,** also on those you have not captured yet; the last captured frame is then behind it, darker. Each frame you draw on becomes a sketch of its own in the timeline, back to back with the others.
- **Tools** are in the Layer panel: pencil, line, arrow, rectangle, ellipse and eraser, with color and size. Shift keeps lines at steps of 15°, and boxes square. The arrows beside "Lines" undo and redo line by line, as `⌘Z` and `⇧⌘Z` do. `J` is the eraser, `⇧[` and `⇧]` change the size, Delete removes the sketch on this frame, Esc puts the tool away.
- **Holds:** a new sketch is one frame long. Draw on a later one, and it is held until there. Drag its right edge, or use "Hold" or `+` and `-`, to hold it longer or shorter; those after it move along. A blank sketch is a gap. Without "Hold each sketch until the next" each shows on its own frame only, like a note.
- **Timing:** drag a sketch to another frame, or `⌥`-drag to copy it. `⌘`-drag moves the whole layer. Delete removes the sketch you clicked, never the layer; that is in its menu and in the Layer panel. "Expose on" puts all of them on 1s, 2s, 3s or 4s. `⌥←` and `⌥→` go from one to the next.
- **Onion skin:** the sketches before and after this frame shine through while you draw, orange and blue, up to ten each way.
- It is a layer as any other: it can be moved, scaled, animated with keyframes, parented, hidden, locked, split and put behind others.

### Animation

Position, scale, rotation and opacity of a visual layer can move over time, as in After Effects.

- **Keyframes:** the diamond beside a property in the Layer panel adds the first one, at the playhead. From then on every change to it, in the panel or by dragging in the viewer, is a keyframe on that frame. A filled diamond means there is one here; a click removes it. `Y` adds one for all that moves, `⌥←` and `⌥→` go from one to the next.
- **In the timeline** the arrow at a layer's head opens a line for each property that moves. Drag keyframes, Shift-click or draw a box around several, also of different layers, and right-click for more. The shape says how they are passed: diamond linear, hourglass ease, circle smooth, square hold.
- **Selected keyframes** are in the Layer panel: frame, value, interpolation and the curve to the next one. With several, all change by as much. `F9` eases them, Delete removes them.
- **Graph editor (G):** the value over time. Drag keyframes, and the handles of the selected ones; Shift keeps the frame or the value, Alt breaks a smooth curve. Double-click the curve to add a keyframe. Scroll to move, pinch to zoom.
- **In the viewer** an animated position is a path with a dot for each frame. Drag its keyframes; Alt-click one for curve handles.
- **Parent:** choose one in the Layer panel, or right-click a clip. The layer then moves, scales and turns along with the parent, and its own keyframes are relative to it. Following a motion path carries it along the path. Nothing jumps when you set or remove a parent, unless it is stretched and the layer turned: that would need a slant, which layers do not have. A hidden layer still leads.
- **Anchor** is the point a layer turns and scales around, such as a shoulder.

Keyframes belong to their layer: they go along when you move the clip, and stay at their frames when you trim or split it.

### Panels

Viewer, timeline, graph editor, layer, onion skinning, shot, markers and angles are panels, arranged as in Adobe programs.

- **Move:** drag a panel by its tab or title, or a whole group by the bar at its top. The place under the pointer lights up: a line shows the seam it goes into, and a tint how much room it gets. That can be a side of another panel, among its tabs, between two panels of a stack, or, at the edge of the window, along all of that side. Esc cancels. Right-click a tab, title or bar for the same without dragging.
- **Pop out:** drop it outside the window, or anywhere with ⌘ held down. It gets a window of its own, also on another screen. Closing that window puts the panel back.
- **Resize:** drag the line between two panels. All panels adapt: at the bottom their rows stand in columns, in a narrow place labels go above the fields and buttons shrink.
- **Collapse:** double-click a tab or the bar of a group, or use the double arrow at its right. Only the titles stay: as a bar, or at the side as a narrow strip. The panels around it take the room. A click on a title opens the group again, as large as it was. A window of its own shrinks to its titles.
- **Stacks and tabs:** the menu of a group shows it as a stack or as tabs, also while it is collapsed. Single panels in a stack collapse from their titles.
- **Panel options:** right-click anywhere in a panel, or use the three dots. In the timeline and on an angle they are at the end of the menu there.
- **Layout** at the top right saves the arrangement under a name, switches between saved ones, and opens closed panels. The button beside it hides all but the viewer, the timeline and the graph editor.

### Keyboard shortcuts

`K` opens the page with all of them. Click a key and press another to change it, also with ⇧, ⌥, ⌃ or ⌘ held down; `+` adds a second key for the same thing. If a key is taken, it says by what and offers to replace it. Buttons and menus show the keys as they are set. Only Esc, Tab, and Enter while drawing a path are fixed. The keys in this document are those the app comes with.

### Projects

- **Projects** at the top left shows all of them. They save themselves in `~/Movies/stopenmotion`. A project is a folder with `project.json`, `frames/` and `overlays/`. Deleted frames stay on disk in `frames/`.
- **Export (X)** never replaces a file. Each format keeps its own settings for the next time:
  - **MP4:** H.264, H.265 or AV1, at a constant quality (CRF) or a target bitrate in two passes (AV1 in one). Under Advanced: encoder preset, 10-bit, keyframes and AAC bitrate.
  - **MOV:** ProRes from Proxy to 4444 XQ, H.264 or H.265, with PCM or AAC audio.
  - **GIF:** number of colors, dithering, loop or play once.
  - **Image sequences:** quality of JPEG and WebP, lossless WebP, compression of PNG and TIFF. BMP has none.
- Drop files on the window: images become frames; video and audio become layers.
- **Kiosk mode**, in Settings: viewer and four large buttons, for workshops.

## Work on it

```sh
scripts/dev
```

runs the app, and builds and reopens it a few seconds after its source changes: at the same project, frame, layer and window place. It waits while you capture, record, export, type or drag, and when a build fails, the app that runs stays. Undo does not go back past a restart.

It works on copies of your projects in `~/Library/Application Support/stopenmotion-dev`, made the first time; delete that folder to get new ones. `scripts/dev --real` works on the real ones. Started this way the app asks for the camera in the name of your terminal.

## Agents and scripts

Everything the window can do, an AI agent or a script can do too, in the app that is open. `stopenmotion` below is the program inside the app, `stopenmotion.app/Contents/MacOS/stopenmotion`, or `target/dev/stopenmotion` while `scripts/dev` runs. Settings › Agents and scripts copies the full commands.

### Agents, over MCP

```sh
claude mcp add --scope user stopenmotion -- /path/to/stopenmotion mcp
```

or, for other clients:

```json
{ "mcpServers": { "stopenmotion": { "command": "/path/to/stopenmotion", "args": ["mcp"] } } }
```

Then ask for what you want: "capture ten frames, two seconds apart", "make the arc slower at both ends", "look at the last second and tell me where the light flickers", "export a square version for Instagram".

There are eight tools and about ninety actions. The agent finds the actions with a search, so they do not fill its context: `find_actions`, `do_actions`, `get_state`, `look` (live view, frames, contact sheets, the window), `read_screen`, `send_input`, `get_events`, `apps`. The server speaks MCP 2026-07-28 and older versions, on standard input and output.

### Scripts, on the command line

```sh
stopenmotion actions aspect ratio                    # finds actions
stopenmotion actions export                          # one of them, with all fields
stopenmotion do set_shape shape=[239,100]
stopenmotion do '[{"type":"goto_live"},{"type":"capture"},{"type":"capture"}]'
stopenmotion do export format=mov out=film.mov encoding.codec=prores_hq sound=true
stopenmotion state project.frames.0-9
stopenmotion look all -o sheet.jpg
stopenmotion help
```

A command returns when its work is done, an export too, and its exit status says how it went. Answers are JSON. Frames count from 0 here, from 1 in the window. `stopenmotion start --headless` starts an app without a window, with a simulated camera, for work in the background.

### Who can reach it

Only programs of your own user account, through a socket file in the app's data folder; nothing on the network and no web page. Such a program can look through the camera, record the microphone if you have allowed that for the app, and read and write files, as the app can. Settings › Agents and scripts turns it off.

## Test it

`--control` opens the same thing on a port, over HTTP on your own computer:

```sh
cargo run -- --headless --control 7777
curl localhost:7777/                 # explains the API
curl localhost:7777/simulate -d '{"frames": 24, "pos": 5, "project": {"fps": 12}}'
curl localhost:7777/input -d '[{"key": "Space"}, {"click": "Play (P)"}]'
curl localhost:7777/screenshot -o shot.png
```

`/input` sends real mouse and keyboard events, `/action` calls the same actions the interface does, and `/simulate` puts the app in any state in a scratch project. The port is off unless you ask for it.

"Developer tools" in Settings opens the same things in the app: the event log, the state, and simulated states. Logs are kept in `~/Library/Application Support/stopenmotion/logs`.

```sh
cargo test --workspace                              # unit tests, and the app end to end
cargo test -p stopenmotion -- --ignored youtube     # needs the network and yt-dlp
cargo test -p stopenmotion -- --ignored real_speech # needs the speech model
cargo run -p stopenmotion-camera --example probe    # checks a real webcam
cargo run -p stopenmotion-dslr --example dslr -- photos 20       # takes 20 photos with a DSLR
cargo run --release -p stopenmotion-phone --example phone        # tries a phone
cargo test --release -p stopenmotion-phone chrome_ -- --ignored --test-threads=1   # needs Chrome
```

## Release it

1. In `CHANGELOG.md`, collect what is new under `## Next`. That part becomes the text of the release.
2. On `main`, with everything committed: `scripts/release 0.2.0`

It writes the version down, commits, tags and pushes. The tag makes [GitHub Actions](.github/workflows/release.yml) test and build the app for macOS, Linux and Windows and try out each package. Only if that works is the release published (on Windows, where not every test can run, the packed app has to work), and apps in use find it. Pull requests are built the same way, without being published.

The tools that build it have fixed versions, in the workflow and in `scripts/package`. They get no fixes by themselves, so raise them now and then; Rust above all, whose standard library is part of the app.

Three secrets of the repository sign it. `UPDATE_KEY` is the key whose public half is `crates/update/update.pub`: **without it, no installed app can ever be updated again,** so keep a copy. `MAC_CERTIFICATE` and `MAC_CERTIFICATE_PASSWORD` are a certificate made for this app, by which macOS knows a new version for the same app and does not ask for the camera again.

## Speech models

The app does not contain any; it downloads the one you choose from [handy-computer](https://huggingface.co/handy-computer) on Hugging Face. The Parakeet models are by NVIDIA (Parakeet Unified under the NVIDIA Open Model License, the others under CC BY 4.0) and the Cohere ones by Cohere (Apache 2.0).

## How it is built

| Crate | What it holds |
| --- | --- |
| `crates/core` | The project, holds, onion skin, motion path and timing maths, saving and loading |
| `crates/camera` | Every kind of camera behind one interface: AVFoundation, network, simulated, and the two below |
| `crates/dslr` | DSLR and mirrorless cameras over USB, with libgphoto2 |
| `crates/phone` | Phones as cameras: the page they open, and the connection (WebRTC) |
| `crates/media` | ffmpeg and yt-dlp: reading videos, exporting |
| `crates/sound` | Playing sounds in step with the pictures |
| `crates/speech` | Finding words in a sound, with transcribe.cpp |
| `crates/watch` | Comparing two pictures: did the camera move, did the light change, is a hand in it? |
| `crates/app` | The engine, the interface (egui), the control API, the command line and the MCP server |

Every change goes through one list of actions (`crates/app/src/action.rs`), whether it comes from the interface, an agent, a script or a test. The engine logs each one. Their descriptions there are what agents read, and their schemas are made from the same types.
