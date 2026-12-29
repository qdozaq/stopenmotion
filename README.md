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

The app runs on macOS 14 or newer. On Linux and Windows nothing has been tested, and webcams and DSLRs do not work there yet.

## Cameras

Choose one in the camera menu at the top. New ones appear there by themselves a few seconds after you connect them, and a camera that was unplugged goes on when it is back. "Connect a camera or phone…" explains each kind.

- **Webcams, HDMI capture boxes and virtual cameras** (OBS, a camera maker's webcam program): just connect them.
- **iPhone with the same Apple Account as the Mac:** in the menu by itself (Continuity Camera).
- **Any iPhone or Android phone:** scan a code, and the phone opens a page that is the camera. Nothing to install on the phone. Both must be on the same Wi-Fi; pictures go straight from the phone to your computer. The browser warns about the page once, unless you have `brew install cloudflared`: then the page, but never the pictures, comes through a temporary Cloudflare address. macOS may ask whether stopenmotion may accept incoming connections and use the local network; allow both, or the phone cannot reach it.
- **Android 14 or newer, by cable:** tap the USB notification on the phone and choose Webcam.
- **DSLR and mirrorless cameras, by USB:** live view, and photos at full size as the camera makes them. Needs `brew install libgphoto2`, which knows [these cameras](http://www.gphoto.org/proj/libgphoto2/support.php). Set the camera to M, manual focus, and JPEG or RAW and JPEG. To get at the camera, the app ends `ptpcamerad`, the part of macOS that takes every camera for Photos and Image Capture; macOS starts it again by itself. Take pictures in the app: ones taken with the camera's own button while it is connected are not kept. Files on the memory card are never deleted.
- **Network cameras:** anything with a video address that ffmpeg can read, such as `rtsp://192.168.1.50/stream`. Addresses are kept in the settings file as you typed them, with any password.

### Several angles at once

"Film from another angle too" in the camera menu adds a camera. From then on every press takes a picture with each of them, and a strip at the left shows what each one sees. The first angle can be a DSLR, the second a phone, the third a webcam; there can be up to nine.

- Click an angle, or press its number, to look at it. The live view, onion skin, timeline, motion paths and picture references are those of that angle. Sounds are for all of them.
- A frame holds a picture from each angle, so moving, deleting and taking frames again keeps the angles in step.
- If a camera is not ready nothing is taken, and the app says which one it is: once you have moved your puppet, a missing angle cannot be made up for. Choose "No camera" for an angle to go on without it.
- Export writes a file for each angle, all of the same length, ready to cut between in a video editor. Where an angle has no picture, the one before stays up.

A project with several angles can only be opened with this version or a newer one.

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
cargo run -p stopenmotion-camera --example probe    # checks a real webcam
cargo run -p stopenmotion-dslr --example dslr -- photos 20       # takes 20 photos with a DSLR
cargo run --release -p stopenmotion-phone --example phone        # tries a phone
cargo test --release -p stopenmotion-phone chrome_ -- --ignored --test-threads=1   # needs Chrome
```

## Speech models

The app does not contain any; it downloads the one you choose from [handy-computer](https://huggingface.co/handy-computer) on Hugging Face. The Parakeet models are by NVIDIA (Parakeet Unified under the NVIDIA Open Model License, the others under CC BY 4.0) and the Cohere ones by Cohere (Apache 2.0).

## How it is built

| Crate | What it holds |
| --- | --- |
| `crates/core` | The project, onion skin, motion path and timing maths, saving and loading |
| `crates/camera` | Every kind of camera behind one interface: AVFoundation, network, simulated, and the two below |
| `crates/dslr` | DSLR and mirrorless cameras over USB, with libgphoto2 |
| `crates/phone` | Phones as cameras: the page they open, and the connection (WebRTC) |
| `crates/media` | ffmpeg and yt-dlp: reading videos, exporting |
| `crates/sound` | Playing sounds in step with the pictures |
| `crates/speech` | Finding words in a sound, with transcribe.cpp |
| `crates/app` | The engine, the interface (egui) and the control API |

Every change goes through one list of actions (`crates/app/src/action.rs`), whether it comes from the interface, the control API or a test. The engine logs each one.
