//! State shared between a [`Stream`](crate::Stream) and its camera thread.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::photos::Taken;
use crate::{Frame, Status, Trouble, Wake};

/// What a camera thread waits for.
pub enum Event {
    /// The stream was dropped.
    Stop,
    /// The user answered the camera permission question.
    #[cfg(target_os = "macos")]
    Permission(bool),
    /// The camera can no longer deliver, for this reason.
    Lost(String),
    /// A photo is wanted. Only for cameras that take their own.
    Take(Taken),
}

#[derive(Default)]
struct Frames {
    seq: u64,
    latest: Option<Arc<Frame>>,
    /// The frame before `latest`. Its pixel buffer is reused unless someone still holds it.
    previous: Option<Arc<Frame>>,
}

pub struct Shared {
    wake: Wake,
    closed: AtomicBool,
    step: AtomicU64,
    trouble: Mutex<Trouble>,
    status: Mutex<Status>,
    frames: Mutex<Frames>,
}

impl Shared {
    pub fn new(wake: Wake) -> Shared {
        Shared {
            wake,
            closed: AtomicBool::new(false),
            step: AtomicU64::new(0),
            trouble: Mutex::default(),
            status: Mutex::new(Status::Starting),
            frames: Mutex::default(),
        }
    }

    pub fn latest(&self) -> Option<Arc<Frame>> {
        lock(&self.frames).latest.clone()
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    pub fn set_status(&self, status: Status) {
        let changed = {
            let mut current = lock(&self.status);
            let changed = *current != status;
            *current = status;
            changed
        };
        if changed {
            self.notify();
        }
    }

    /// The simulated camera's animation step.
    pub fn step(&self) -> u64 {
        self.step.load(Ordering::SeqCst)
    }

    pub fn advance_step(&self) {
        self.step.fetch_add(1, Ordering::SeqCst);
    }

    /// What has gone wrong in the simulated camera's scene.
    pub fn trouble(&self) -> Trouble {
        *lock(&self.trouble)
    }

    pub fn set_trouble(&self, trouble: Trouble) {
        *lock(&self.trouble) = trouble;
    }

    /// The owner is gone: publish nothing more and stop waking it.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    #[cfg(target_os = "macos")]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Number of frames published so far.
    pub fn seq(&self) -> u64 {
        lock(&self.frames).seq
    }

    /// A buffer of `len` bytes with unspecified contents, reusing an earlier frame's if possible.
    pub fn pixel_buffer(&self, len: usize) -> Vec<u8> {
        let previous = lock(&self.frames).previous.take();
        match previous.and_then(Arc::into_inner) {
            Some(frame) if frame.rgba.len() == len => frame.rgba,
            _ => vec![0; len],
        }
    }

    /// Makes a frame the latest one. The first one turns the status to `Running`.
    pub fn publish(&self, width: u32, height: u32, rgba: Vec<u8>) {
        {
            let mut frames = lock(&self.frames);
            frames.seq += 1;
            let frame = Arc::new(Frame {
                width,
                height,
                rgba,
                seq: frames.seq,
                at: Instant::now(),
            });
            frames.previous = frames.latest.replace(frame);
        }
        self.notify();
        self.set_status(Status::Running);
    }

    /// Must be called without holding a lock: the wake function may call back into the stream.
    fn notify(&self) {
        if !self.closed.load(Ordering::SeqCst) {
            // Runs on system-owned threads too, which a panic must not unwind into.
            let _ = catch_unwind(AssertUnwindSafe(|| (self.wake)()));
        }
    }
}

/// No code panics while holding these locks in an inconsistent state, so poisoning is ignored.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
