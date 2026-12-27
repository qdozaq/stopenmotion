# stopenmotion

An open source stop motion application.

**Architecture:** Rust core + Tauri v2 desktop app.

- `core/` — pure domain logic, no UI dependencies. Event-sourced: every
  mutation is an `Event` appended to a JSONL log, so any state can be
  reconstructed by replay (`Project::replay`). This is the hook for
  agent-driven testing and simulation.
- `app/` — Tauri v2 shell. Thin command bridge over the core; the webview
  UI is a pure function of project state.
- `ui/` — static HTML/JS/CSS frontend (no bundler). Canvas rendering for
  onion skinning, guide curves, and timeline; `<video>` overlays track the
  project cursor.
- `cli/` — `smotion`, a headless driver for scripting, simulation, and
  agent testing. Every subcommand goes through the same event-sourced API
  the UI uses.

## Build

```sh
cargo build            # core + cli
cargo test             # core test suite
cargo build -p stopenmotion-app   # desktop app (slow first build)
```

Runtime deps for full functionality: `ffmpeg` (export) and `yt-dlp`
(YouTube overlay import). Both are invoked as subprocesses.

## Usage (CLI)

```sh
smotion new ~/myproj --name "Shot 1" --fps 12
smotion capture ~/myproj              # mock camera (headless-friendly)
smotion capture ~/myproj --camera 0   # native camera
smotion import ~/myproj img/*.png     # import frames
smotion export ~/myproj --format mp4 --fps 12
smotion replay ~/myproj               # rebuild state from events.jsonl
smotion events ~/myproj --tail 10
```

## Desktop app

```sh
cargo run -p stopenmotion-app
```

Keyboard: <kbd>Space</kbd> capture, <kbd>←</kbd>/<kbd>→</kbd> step frames,
<kbd>Home</kbd>/<kbd>End</kbd> jump. Alt-drag an overlay scales X only.

## Project format

A project is a directory:

```
myproj/
  project.json    # serialized Project state
  events.jsonl    # append-only event log (replayable)
  frames/         # 00000.jpg, 00001.jpg, ...
  exports/        # default export output
  overlays/       # YouTube downloads
```