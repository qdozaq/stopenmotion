//! Camera access: device listing and live streams, plus a simulated camera.
//!
//! * macOS (14 or newer): real cameras through AVFoundation, one capture session per [`Stream`].
//!   The app bundle must have `NSCameraUsageDescription` in its `Info.plist`; macOS kills a
//!   bundled app that asks for the camera without it.
//! * Linux and Windows: only the simulated camera is listed. There is no real backend yet.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use shared::{Event, Shared};

#[cfg(target_os = "macos")]
mod macos;
mod shared;
mod sim;

/// Id of the built-in simulated camera. Always listed last.
pub const SIM_ID: &str = "sim";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    /// Stable across runs (the AVFoundation uniqueID on macOS).
    pub id: String,
    pub name: String,
    pub simulated: bool,
}

/// One decoded video frame, tightly packed RGBA8, alpha always 255.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Starts at 1, increases by one per delivered frame of a stream.
    pub seq: u64,
    pub at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Starting,
    Running,
    /// Human-readable, says what the user can do about it.
    Failed(String),
}

/// Called from a camera thread whenever a new frame or status is available.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Connected cameras, then the simulated one. Does not need camera permission.
pub fn list() -> Vec<CameraInfo> {
    let simulated = CameraInfo {
        id: SIM_ID.to_owned(),
        name: "Simulated camera".to_owned(),
        simulated: true,
    };
    real_cameras().into_iter().chain([simulated]).collect()
}

#[cfg(target_os = "macos")]
use macos::list as real_cameras;

#[cfg(not(target_os = "macos"))]
fn real_cameras() -> Vec<CameraInfo> {
    Vec::new()
}

/// A live stream. Dropping it stops the camera and turns its light off.
pub struct Stream {
    shared: Arc<Shared>,
    events: Sender<Event>,
}

impl Stream {
    /// Returns at once; opening happens on another thread. Never panics.
    pub fn open(id: &str, wake: Wake) -> Stream {
        let shared = Arc::new(Shared::new(wake));
        let (events, inbox) = channel();
        let worker = {
            let (id, shared, events) = (id.to_owned(), shared.clone(), events.clone());
            move || {
                let result = catch_unwind(AssertUnwindSafe(|| run(&id, &shared, &events, &inbox)));
                let result = result.unwrap_or_else(|_| {
                    Err("The camera stopped because of an internal error. Choose it again.".into())
                });
                if let Err(message) = result {
                    shared.set_status(Status::Failed(message));
                }
            }
        };
        let spawned = std::thread::Builder::new()
            .name("camera".into())
            .spawn(worker);
        if let Err(error) = spawned {
            shared.set_status(Status::Failed(format!(
                "The camera could not be started ({error}). Close some other apps and try again."
            )));
        }
        Stream { shared, events }
    }

    /// Newest frame, cheap to call every UI frame.
    pub fn latest(&self) -> Option<Arc<Frame>> {
        self.shared.latest()
    }

    pub fn status(&self) -> Status {
        self.shared.status()
    }

    /// Simulated camera only: move its scene on by one animation step (called after each capture).
    /// No-op on real devices.
    pub fn sim_advance(&self) {
        self.shared.advance_step();
    }
}

impl Drop for Stream {
    /// Only signals: the worker thread stops the camera, so the caller never waits for hardware.
    fn drop(&mut self) {
        self.shared.close();
        let _ = self.events.send(Event::Stop);
    }
}

/// Runs a stream until its owner drops it (`Ok`) or it fails. Everything is torn down on return.
fn run(
    id: &str,
    shared: &Arc<Shared>,
    events: &Sender<Event>,
    inbox: &Receiver<Event>,
) -> Result<(), String> {
    if id == SIM_ID {
        sim::run(shared, inbox);
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    return macos::run(id, shared, events, inbox);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = events;
        Err(not_connected())
    }
}

fn not_connected() -> String {
    "This camera is not connected. Plug it in or choose another camera.".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn open_counting(id: &str) -> (Stream, Arc<AtomicUsize>) {
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        let wake: Wake = Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        (Stream::open(id, wake), wakes)
    }

    fn frame_after(stream: &Stream, seq: u64) -> Arc<Frame> {
        let mut found = None;
        wait_until("a newer frame", || {
            found = stream.latest().filter(|frame| frame.seq > seq);
            found.is_some()
        });
        found.unwrap()
    }

    #[test]
    fn simulated_camera_is_listed_last_and_once() {
        let cameras = list();
        let last = cameras.last().unwrap();
        assert_eq!(last.id, SIM_ID);
        assert_eq!(last.name, "Simulated camera");
        assert_eq!(cameras.iter().filter(|camera| camera.simulated).count(), 1);
    }

    #[test]
    fn simulated_frames_are_opaque_720p_with_increasing_seq() {
        let (stream, wakes) = open_counting(SIM_ID);
        let mut seq = 0;
        for _ in 0..5 {
            let frame = frame_after(&stream, seq);
            assert_eq!((frame.width, frame.height), (1280, 720));
            assert_eq!(frame.rgba.len(), 1280 * 720 * 4);
            assert!(
                frame
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| pixel[3] == 255)
            );
            seq = frame.seq;
        }
        wait_until("running", || stream.status() == Status::Running);
        assert!(wakes.load(Ordering::SeqCst) as u64 >= seq);
    }

    #[test]
    fn simulated_object_moves_only_on_advance() {
        let (stream, _) = open_counting(SIM_ID);
        let before = frame_after(&stream, 0);
        let later = frame_after(&stream, before.seq + 3);
        assert!(sim::same_scene(&before.rgba, &later.rgba));
        assert!(before.rgba != later.rgba, "the live clock should move");

        stream.sim_advance();
        // One frame may already have been drawn; the one after it must show the new step.
        let seq = stream.latest().unwrap().seq;
        let moved = frame_after(&stream, seq + 1);
        assert!(!sim::same_scene(&before.rgba, &moved.rgba));
        let still = frame_after(&stream, moved.seq + 3);
        assert!(sim::same_scene(&moved.rgba, &still.rgba));
    }

    #[test]
    fn dropping_a_stream_ends_its_thread() {
        let (stream, wakes) = open_counting(SIM_ID);
        frame_after(&stream, 0);
        let shared = Arc::downgrade(&stream.shared);
        let started = Instant::now();
        drop(stream);
        assert!(started.elapsed() < Duration::from_millis(50));
        // The thread owns the only other reference.
        wait_until("the thread to end", || shared.strong_count() == 0);
        let count = wakes.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(wakes.load(Ordering::SeqCst), count);
    }

    #[test]
    fn unknown_id_fails_as_not_connected() {
        let (stream, wakes) = open_counting("no-such-camera");
        wait_until("failure", || stream.status() != Status::Starting);
        match stream.status() {
            Status::Failed(message) => assert!(message.contains("not connected"), "{message}"),
            other => panic!("unexpected {other:?}"),
        }
        wait_until("wake", || wakes.load(Ordering::SeqCst) == 1);
        assert!(stream.latest().is_none());
    }

    #[test]
    fn a_panicking_wake_does_not_stop_the_stream() {
        let stream = Stream::open(SIM_ID, Arc::new(|| panic!("wake")));
        frame_after(&stream, 3);
        assert_eq!(stream.status(), Status::Running);
    }

    /// Opens the first real camera. Needs hardware and camera permission; looks at no image.
    #[test]
    #[ignore = "needs a real camera and permission"]
    fn real_camera_delivers_frames_and_reopens_at_once() {
        let camera = list().into_iter().find(|camera| !camera.simulated).unwrap();
        for _ in 0..2 {
            let (stream, _) = open_counting(&camera.id);
            let frame = frame_after(&stream, 5);
            assert_eq!(
                frame.rgba.len(),
                frame.width as usize * frame.height as usize * 4
            );
            assert!(
                frame
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| pixel[3] == 255)
            );
        }
    }
}
