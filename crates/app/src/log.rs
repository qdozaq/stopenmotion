//! The event log: what happened, in order. Kept in memory for the dev tools and the control API,
//! and as one JSON object per line in the log folder.

use serde::Serialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const KEEP: usize = 5000;
const KEEP_FILES: usize = 20;
/// Repeats of one event this close together (a slider being dragged) become one entry.
const MERGE: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub seq: u64,
    /// Milliseconds since the Unix epoch.
    pub time: u64,
    /// Seconds since the app started.
    pub at: f64,
    pub level: Level,
    /// `action`, `camera`, `job`, `project`, `app`, ...
    pub kind: String,
    pub message: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub data: Value,
    /// How many like it were merged into this one; `data` is the last one's.
    #[serde(skip_serializing_if = "is_one")]
    pub count: u32,
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

pub struct EventLog {
    events: VecDeque<Event>,
    seq: u64,
    began: Instant,
    last: Instant,
    /// Whether the newest event still has to be written: it may yet be merged into.
    unwritten: bool,
    file: Option<File>,
    pub path: Option<PathBuf>,
}

impl EventLog {
    pub fn new(dir: Option<&Path>) -> EventLog {
        let opened = dir.and_then(|dir| {
            fs::create_dir_all(dir).ok()?;
            prune(dir);
            let path = dir.join(format!("{}-{}.jsonl", now_ms(), std::process::id()));
            Some((File::create(&path).ok()?, path))
        });
        let (file, path) = opened.unzip();
        let now = Instant::now();
        EventLog { events: VecDeque::new(), seq: 0, began: now, last: now, unwritten: false, file, path }
    }

    pub fn add(&mut self, level: Level, kind: &str, message: impl Into<String>, data: Value) {
        let (message, now) = (message.into(), Instant::now());
        if self.unwritten
            && now - self.last < MERGE
            && let Some(last) = self.events.back_mut()
            && (last.level, last.kind.as_str(), &last.message) == (level, kind, &message)
        {
            last.count += 1;
            last.data = data;
            self.last = now;
            return;
        }
        self.flush();
        self.seq += 1;
        self.events.push_back(Event {
            seq: self.seq,
            time: now_ms(),
            at: (now - self.began).as_secs_f64(),
            level,
            kind: kind.into(),
            message,
            data,
            count: 1,
        });
        if self.events.len() > KEEP {
            self.events.pop_front();
        }
        self.last = now;
        self.unwritten = true;
        if level == Level::Error {
            self.flush();
        }
    }

    /// Call now and then: writes the newest event once nothing more can merge into it.
    pub fn tick(&mut self) {
        if self.unwritten && self.last.elapsed() > MERGE {
            self.flush();
        }
    }

    pub fn flush(&mut self) {
        if !std::mem::take(&mut self.unwritten) {
            return;
        }
        if let (Some(file), Some(event)) = (&mut self.file, self.events.back())
            && let Ok(mut line) = serde_json::to_vec(event)
        {
            line.push(b'\n');
            // Logging must never get in the way of the app.
            let _ = file.write_all(&line);
        }
    }

    pub fn since(&self, seq: u64) -> impl Iterator<Item = &Event> {
        self.events.iter().filter(move |e| e.seq > seq)
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Event> {
        self.events.iter()
    }
}

impl Drop for EventLog {
    fn drop(&mut self) {
        self.flush();
    }
}

fn prune(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut logs: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl")).collect();
    logs.sort();
    for old in logs.iter().rev().skip(KEEP_FILES - 1) {
        let _ = fs::remove_file(old);
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn merges_repeats_and_writes_the_last() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = EventLog::new(Some(dir.path()));
        for fps in 1..=5 {
            log.add(Level::Info, "action", "set_fps", json!({ "fps": fps }));
        }
        log.add(Level::Error, "job", "export failed", Value::Null);
        let events: Vec<_> = log.since(0).collect();
        assert_eq!(events.len(), 2);
        assert_eq!((events[0].count, &events[0].data), (5, &json!({ "fps": 5 })));
        assert_eq!(log.since(1).count(), 1);
        let text = fs::read_to_string(log.path.as_ref().unwrap()).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("\"count\":5") && text.contains("export failed"));
    }
}
