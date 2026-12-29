# stopenmotion

An open source stop motion app, written in Rust. Take pictures with a camera, see the last ones ghosted over the live view, and play or export the result.

## Run it

You need [Rust](https://rustup.rs), cmake to build the speech recognition, and ffmpeg for video and sound. yt-dlp is only needed for YouTube links.

```sh
brew install cmake ffmpeg yt-dlp
cargo run --release
```

On macOS, build an app bundle so that the app can ask for the camera under its own name:

```sh
./scripts/bundle-macos.sh && open dist/stopenmotion.app
```

Real cameras work on macOS 14 or newer. On Linux and Windows only the simulated camera is available so far; nothing there has been tested.

## Use it

- Space takes a picture. Choose another key in Settings.
- The red Live slot in the timeline is where the next picture goes. Right-click a frame to take pictures after it, or to take just that one again.
- Arrow keys step, P plays, L returns to the camera. Settings lists the other keys.
- Drag along the numbers to scrub. Drag a frame to move it. Shift-click to pick several. I and O set the range to play and export.
- Onion skin: how many frames before and after, their opacity, and how fast it falls off.
- Even brightness (E): smooths out the flicker that automatic exposure and changing light cause, when you play and export. Fades and cuts stay, and your pictures are never changed. It is off until you turn it on.
- Motion paths (B): click to add points, drag to bend. Each mark is where the object should be in one picture; the spacing curve decides how it speeds up and slows down. The mark for the current frame is highlighted.
- References: videos, pictures or YouTube links over the picture, as many as you like. Drag to move, corners to scale, the knob to turn. Hold Alt to scale x and y separately. They are never exported.
- References are clips in the timeline, in rows under the pictures. Drag a clip to move it, also to another row (the top row is in front). Drag an end to show more or less of it. C cuts it at the playhead, or right-click to cut anywhere.
- A sound can be a reference too: a recording, or only the sound of a video. It shows as a waveform, with a mark and the word where each word starts, so you can animate to a voice. It plays along, and you hear a frame's worth when you step.
- Words are found by speech recognition on your own computer. Settings lets you choose the model. If Handy or Hugging Face's tools already have it, that copy is used; otherwise it is downloaded once.
- The button next to the loop button (A) sets what plays: everything in the timeline, to the end of the longest reference, or only your pictures.
- You can also drop files on the window: pictures become frames, videos become references.

Projects save themselves as you work, in `~/Movies/stopenmotion`. A project is a folder with `project.json`, `frames/` and `overlays/`. Deleted frames stay on disk in `frames/`, so nothing you photographed is ever erased by the app.

## Test it, or let an agent drive it

The app can run without a window, with a simulated camera, controlled over HTTP on your own computer:

```sh
cargo run -- --headless --control 7777
curl localhost:7777/                 # explains the API
curl localhost:7777/simulate -d '{"frames": 24, "pos": 5, "project": {"fps": 12}}'
curl localhost:7777/input -d '[{"key": "Space"}, {"click": "Play (P)"}]'
curl localhost:7777/state
curl localhost:7777/screenshot -o shot.png
curl localhost:7777/events
```

`/input` sends real mouse and keyboard events, `/action` calls the same actions the interface does, and `/simulate` puts the app in any state in a scratch project. Without `--headless`, `--control` works on the normal window. It is off by default: whoever can reach it can read and write files as you.

The bug icon opens the same things in the app: the event log, the state, and simulated states. Logs are kept in `~/Library/Application Support/stopenmotion/logs`.

```sh
cargo test --workspace                              # unit tests, and the app end to end
cargo test -p stopenmotion -- --ignored youtube     # needs the network and yt-dlp
cargo test -p stopenmotion -- --ignored real_speech # needs the speech model
cargo run -p stopenmotion-camera --example probe    # checks a real camera
```

## Speech models

The app does not contain any; it downloads the one you choose from [handy-computer](https://huggingface.co/handy-computer) on Hugging Face. The Parakeet models are by NVIDIA (Parakeet Unified under the NVIDIA Open Model License, the others under CC BY 4.0) and the Cohere ones by Cohere (Apache 2.0).

## How it is built

| Crate | What it holds |
| --- | --- |
| `crates/core` | The project, onion skin, motion path and timing maths, saving and loading |
| `crates/camera` | Cameras (AVFoundation) and the simulated one |
| `crates/media` | ffmpeg and yt-dlp: reading videos, exporting |
| `crates/sound` | Playing sounds in step with the pictures |
| `crates/speech` | Finding words in a sound, with transcribe.cpp |
| `crates/app` | The engine, the interface (egui) and the control API |

Every change goes through one list of actions (`crates/app/src/action.rs`), whether it comes from the interface, the control API or a test. The engine logs each one.
