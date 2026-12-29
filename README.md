# stopenmotion

An open source stop motion app, written in Rust. Take pictures with any camera, see the last ones ghosted over the live view, and make a film of them, with sound and titles.

[CHANGELOG.md](CHANGELOG.md) says what is new. [docs/PRODUCT.md](docs/PRODUCT.md) says where this is going and why.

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

Space takes a picture. The line under the picture always says where you are, and offers what you can do there, each with its key. `K` shows all keys.

### While you film

- **Onion skin (S)** shows your last pictures faintly through the live view, to see how far to move.
- **Flip (F):** hold it to see the last picture instead of the camera. Tap it to blink slowly between the two, to put something back exactly where it was.
- **Last second (Enter)** plays the last second and ends on the live view: does the next move fit?
- **Delete** removes the picture you just took, for when a hand was in it.
- **The app watches the set.** It says so in that line when the camera has moved or the light has changed since your last picture. Settings turns this off.
- **Big view (Z)** shows only the picture, and in huge type where you are, to read from across the room. A click tells you that a picture was taken, two low notes that it was not.
- **Timer:** takes a picture every few seconds by itself, when your hands are full.
- **On twos:** "Hold new" in the side panel holds every new picture for 2, 3 or 4 frames.
- **Grid (D)** and **Shape:** thirds to place things by, and the part of the picture that will be in the film: 16:9, 9:16, square and others. You can change the shape at any time; your pictures stay whole. The part that is shown can follow the action.
- **Motion paths (B):** click to add points, drag to bend. Each mark is where the object should be in one picture, and the curve decides how it speeds up and slows down. The mark for the current frame is highlighted.

### Repair and arrange

- Go to a picture with the arrow keys, by clicking it, or by typing its number.
- **Take again (T)** replaces that one. You see the old one through the live view, to line things up. Esc keeps the old one.
- **Hold (+ and −)** keeps a picture up longer or shorter. You can also drag its right end in the timeline.
- `,` and `.` move a picture earlier or later, or drag it. Shift-click picks several.
- **Pin (M)** marks a picture to come back to, also while the film plays, with a note. N goes to the next pin.
- Right-click a picture to take new ones after it.
- I and O play only a part. An export is always the whole film unless you say otherwise.
- **Pictures taken out**, in the film's menu, shows what you deleted or took again, also weeks later. Click one to put it back.
- Even brightness (E) smooths out the flicker of automatic exposure and changing light when you play and export. Your pictures are never changed.

### Sound and text

- **Sound:** music, a voice or a noise, or record your own voice while the film plays (macOS asks once for the microphone). It shows as a waveform in the timeline, plays along, and goes into the film. In a voice the app can mark where each word starts, so that you can animate a mouth to it; it listens on your own computer. Settings lets you choose what listens. If Handy or Hugging Face's tools already have it, that copy is used; otherwise it is downloaded once, if you say so.
- **Titles and words:** a title before the film or a scene, credits after it, or words over the pictures, in any language. "Put the words on the pictures" on a voice makes subtitles.
- **References:** videos, pictures or YouTube links laid over the picture to animate after. They are never in the film. Drag to move, corners to scale, the knob to turn. Hold Alt to scale x and y separately.
- All of these are clips in the timeline. Drag a clip to move it, its ends to show more or less, and press C to cut it.

### Films

- **Films** at the top left shows all of them. They save themselves as you work, in `~/Movies/stopenmotion`. A film is a folder with `project.json`, `frames/` and `overlays/`. Deleted pictures stay on disk in `frames/`, so nothing you photographed is ever erased by the app.
- **Export (X)** makes an MP4, a GIF, a MOV for editing, or single pictures. It never replaces a file. When it is ready you can watch it or send it with AirDrop, Mail or Messages.
- Drop files on the window: pictures become frames, videos become references, sounds become sounds.
- Settings makes text and buttons larger, and starts the **simple view**: the picture and four large buttons, for small children or visitors at a table.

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
| `crates/text` | Drawing titles and subtitles, the same in the window and in the film |
| `crates/watch` | Comparing two pictures: did the camera move, did the light change, is a hand in it? |
| `crates/app` | The engine, the interface (egui) and the control API |

Every change goes through one list of actions (`crates/app/src/action.rs`), whether it comes from the interface, the control API or a test. The engine logs each one.
