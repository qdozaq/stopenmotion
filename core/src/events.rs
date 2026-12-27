//! Append-only JSONL event log + event-driven state mutations.
//!
//! Every user/domain action is an [`Event`]. The UI applies events to the
//! [`Project`], and the same events are appended to `events.jsonl` in the
//! project directory. Replaying the log reconstructs any state — this is the
//! hook for agent-driven testing/simulation.

use crate::project::{GuideLine, OnionSkinConfig, VideoOverlay};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// A domain event. Serialized as JSON lines (one object per line).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    ProjectCreated {
        name: String,
        dir: PathBuf,
        fps: u32,
    },
    FrameCaptured {
        path: PathBuf,
    },
    FramesImported {
        paths: Vec<PathBuf>,
    },
    FrameRemoved {
        index: usize,
    },
    CursorMoved {
        cursor: usize,
    },
    FpsChanged {
        fps: u32,
    },
    OnionSkinChanged {
        config: OnionSkinConfig,
    },
    GuideAdded {
        guide: GuideLine,
    },
    GuideRemoved {
        index: usize,
    },
    GuideChanged {
        index: usize,
        guide: GuideLine,
    },
    OverlayAdded {
        overlay: VideoOverlay,
    },
    OverlayRemoved {
        index: usize,
    },
    OverlayChanged {
        index: usize,
        overlay: VideoOverlay,
    },
    ExportStarted {
        target: String,
        range: Option<(usize, usize)>,
    },
    ExportFinished {
        target: String,
        ok: bool,
    },
}

/// A JSONL file of [`Event`]s.
#[derive(Debug, Clone)]
pub struct EventLog {
    path: PathBuf,
}

impl EventLog {
    /// Open (creating if needed) the log at `project_dir/events.jsonl`.
    pub fn open(project_dir: &Path) -> Self {
        Self {
            path: project_dir.join("events.jsonl"),
        }
    }

    /// Use the JSONL file at exactly `path` (no `events.jsonl` join).
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append one event as a single-line JSON object, followed by a
    /// newline. Flushes after each write. Parent dirs are created if needed.
    pub fn append(&self, event: &Event) -> crate::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let line = serde_json::to_string(event)?;
        let mut file = OpenOptions::new().create(true).append(true).open(&self.path)?;
        writeln!(file, "{line}")?;
        file.flush()?;
        Ok(())
    }

    /// Read all events in order. Missing file => empty log (Ok).
    /// Blank lines are skipped; malformed JSON returns an error that
    /// includes the 1-based line number.
    pub fn read_all(&self) -> crate::Result<Vec<Event>> {
        let file = match OpenOptions::new().read(true).open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut events = Vec::new();
        for (i, line) in BufReader::new(file).lines().enumerate() {
            let line = line?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let event: Event = serde_json::from_str(trimmed).map_err(|e| {
                crate::Error::Other(format!("malformed event JSON at line {}: {e}", i + 1))
            })?;
            events.push(event);
        }
        Ok(events)
    }

    /// Read the LAST `n` events in order. Missing file => empty log (Ok).
    /// Malformed lines get the same error treatment as [`read_all`].
    pub fn read_tail(&self, n: usize) -> crate::Result<Vec<Event>> {
        let events = self.read_all()?;
        if events.len() <= n {
            return Ok(events);
        }
        Ok(events[events.len() - n..].to_vec())
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Project, SpacingFn, VideoOverlay};
    use std::fs;

    fn sample_guide(x: f32) -> GuideLine {
        GuideLine {
            p0: [x, 0.1],
            c0: [x + 0.1, 0.3],
            c1: [x + 0.4, 0.8],
            p1: [x + 0.5, 0.9],
            spacing: SpacingFn::Cubic,
            tick_count: 8,
        }
    }

    fn sample_overlay() -> VideoOverlay {
        VideoOverlay {
            path: PathBuf::from("/tmp/overlay.mp4"),
            x: 0.25,
            y: 0.75,
            scale_x: 1.5,
            scale_y: 0.5,
            rotation_deg: 10.0,
            opacity: 0.3,
            start_frame: 3,
            fps_mapping: 2.0,
        }
    }

    /// One event of every variant, in a loggable order.
    fn all_variant_events(dir: &Path) -> Vec<Event> {
        let frames_dir = dir.join("frames");
        vec![
            Event::ProjectCreated {
                name: "rt".to_string(),
                dir: dir.to_path_buf(),
                fps: 12,
            },
            Event::FrameCaptured {
                path: frames_dir.join("00000.jpg"),
            },
            Event::FramesImported {
                paths: vec![frames_dir.join("00001.jpg"), frames_dir.join("00002.jpg")],
            },
            Event::FrameRemoved { index: 0 },
            Event::CursorMoved { cursor: 1 },
            Event::FpsChanged { fps: 24 },
            Event::OnionSkinChanged {
                config: OnionSkinConfig {
                    enabled: false,
                    frames_backward: 2,
                    frames_forward: 3,
                    base_opacity: 0.7,
                    falloff: 0.4,
                },
            },
            Event::GuideAdded {
                guide: sample_guide(0.1),
            },
            Event::GuideAdded {
                guide: sample_guide(0.3),
            },
            Event::GuideChanged {
                index: 0,
                guide: sample_guide(0.2),
            },
            Event::GuideRemoved { index: 1 },
            Event::OverlayAdded {
                overlay: sample_overlay(),
            },
            Event::OverlayChanged {
                index: 0,
                overlay: {
                    let mut o = sample_overlay();
                    o.opacity = 0.9;
                    o
                },
            },
            Event::OverlayRemoved { index: 0 },
            Event::ExportStarted {
                target: "out.mp4".to_string(),
                range: Some((0, 3)),
            },
            Event::ExportFinished {
                target: "out.mp4".to_string(),
                ok: true,
            },
        ]
    }

    #[test]
    fn append_read_all_roundtrip_all_variants() {
        let tmp = tempfile::tempdir().unwrap();
        // Nested dir that does not exist yet: append must create it.
        let dir = tmp.path().join("nested").join("proj");
        let log = EventLog::open(&dir);
        let events = all_variant_events(&dir);
        for e in &events {
            log.append(e).unwrap();
        }
        assert_eq!(log.read_all().unwrap(), events);

        let content = fs::read_to_string(log.path()).unwrap();
        assert!(content.ends_with('\n'), "log must end with newline");
        assert_eq!(content.lines().count(), events.len());
        // Each line is a single JSON object (no pretty-printing).
        for line in content.lines() {
            assert!(!line.contains('\n'));
            serde_json::from_str::<serde_json::Value>(line).unwrap();
        }
    }

    #[test]
    fn read_all_missing_file_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let log = EventLog::open(&tmp.path().join("nope"));
        assert_eq!(log.read_all().unwrap(), Vec::new());
    }

    #[test]
    fn read_all_skips_blank_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let log = EventLog::open(tmp.path());
        fs::write(
            log.path(),
            "{\"type\":\"fps_changed\",\"fps\":8}\n\n   \n",
        )
        .unwrap();
        let events = log.read_all().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0], Event::FpsChanged { fps: 8 });
    }

    #[test]
    fn read_all_malformed_line_reports_line_number() {
        let tmp = tempfile::tempdir().unwrap();
        let log = EventLog::open(tmp.path());
        fs::write(
            log.path(),
            "{\"type\":\"fps_changed\",\"fps\":8}\nnot json\n",
        )
        .unwrap();
        let err = log.read_all().unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("line 2"), "error must include line number: {msg}");
    }

    #[test]
    fn read_tail_returns_last_n_events_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("tail");
        let log = EventLog::open(&dir);
        let events = all_variant_events(&dir);
        for e in &events {
            log.append(e).unwrap();
        }
        assert_eq!(log.read_tail(3).unwrap(), &events[events.len() - 3..]);
        assert_eq!(log.read_tail(0).unwrap(), Vec::<Event>::new());
        // n > len: same as read_all.
        assert_eq!(log.read_tail(events.len() + 10).unwrap(), events);
    }

    #[test]
    fn read_tail_missing_file_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let log = EventLog::open(&tmp.path().join("nope"));
        assert_eq!(log.read_tail(5).unwrap(), Vec::new());
    }

    #[test]
    fn read_tail_malformed_line_reports_line_number() {
        let tmp = tempfile::tempdir().unwrap();
        let log = EventLog::open(tmp.path());
        fs::write(log.path(), "{\"type\":\"fps_changed\",\"fps\":8}\nnot json\n").unwrap();
        let err = log.read_tail(1).unwrap_err();
        assert!(err.to_string().contains("line 2"), "{err}");
    }

    #[test]
    fn replay_reconstructs_project() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("reproj");
        let mut p = Project::new("recon", &dir, 12).unwrap();
        let log = EventLog::open(&dir);

        let mut events = vec![Event::ProjectCreated {
            name: "recon".to_string(),
            dir: dir.clone(),
            fps: 12,
        }];
        // Replay drops frame paths that do not resolve inside `frames/`, so
        // the replayed frames must exist on disk to survive containment.
        let frame_paths = vec![
            p.frames_dir().join("00000.jpg"),
            p.frames_dir().join("00001.jpg"),
            p.frames_dir().join("00002.jpg"),
        ];
        for path in &frame_paths {
            fs::write(path, b"fake-bytes").unwrap();
        }
        events.push(Event::FrameCaptured {
            path: frame_paths[0].clone(),
        });
        events.push(Event::FramesImported {
            paths: vec![frame_paths[1].clone(), frame_paths[2].clone()],
        });
        events.push(Event::CursorMoved { cursor: 2 });
        events.push(Event::FpsChanged { fps: 24 });
        events.push(Event::OnionSkinChanged {
            config: OnionSkinConfig {
                enabled: true,
                frames_backward: 3,
                frames_forward: 1,
                base_opacity: 0.6,
                falloff: 0.5,
            },
        });
        events.push(Event::GuideAdded {
            guide: sample_guide(0.1),
        });
        events.push(Event::GuideChanged {
            index: 0,
            guide: sample_guide(0.2),
        });
        events.push(Event::OverlayAdded {
            overlay: sample_overlay(),
        });
        events.push(Event::OverlayChanged {
            index: 0,
            overlay: {
                let mut o = sample_overlay();
                o.rotation_deg = 45.0;
                o
            },
        });

        for e in &events {
            log.append(e).unwrap();
            p.apply(e.clone()).unwrap();
        }

        let q = Project::replay(log.path()).unwrap();
        assert_eq!(q.name, p.name);
        assert_eq!(q.project_dir, p.project_dir);
        assert_eq!(q.fps, p.fps);
        assert_eq!(q.frames, p.frames);
        assert_eq!(q.cursor, p.cursor);
        assert_eq!(q.onion_skin, p.onion_skin);
        assert_eq!(q.guides, p.guides);
        assert_eq!(q.overlays, p.overlays);
        // Replay made no disk side effects beyond what apply already did.
        assert!(!dir.join("project.json").exists());
    }

    #[test]
    fn replay_rejects_log_not_starting_with_project_created() {
        let tmp = tempfile::tempdir().unwrap();
        let log = EventLog::open(tmp.path());
        log.append(&Event::FpsChanged { fps: 8 }).unwrap();
        let err = Project::replay(log.path()).unwrap_err();
        assert!(
            err.to_string().contains("ProjectCreated"),
            "error must name the expected first event: {err}"
        );
    }

    #[test]
    fn frame_removed_tolerates_missing_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let mut p = Project::new("t", &dir, 12).unwrap();
        // The frame file does not exist on disk; removal must still succeed.
        let ghost = p.frames_dir().join("00000.jpg");
        p.apply(Event::FrameCaptured { path: ghost.clone() }).unwrap();
        p.apply(Event::CursorMoved { cursor: 0 }).unwrap();
        p.apply(Event::FrameRemoved { index: 0 }).unwrap();
        assert!(p.frames.is_empty());
        assert_eq!(p.cursor, 0);
    }
}