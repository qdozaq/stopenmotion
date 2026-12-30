//! DSLR and mirrorless cameras over USB: live view, and photos at full resolution.
//! No UI and no project knowledge.
//!
//! Uses libgphoto2, which is loaded when it is needed, so that the app builds and runs without it.
//!
//! Only macOS lists cameras. Elsewhere there are none.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use line::Line;
use session::{Real, World};

mod gphoto;
mod holders;
mod line;
mod names;
mod session;
mod usb;
mod words;

// They build a stand-in for libgphoto2 with cc.
#[cfg(all(test, unix))]
mod fake;
#[cfg(all(test, unix))]
mod real_tests;

/// A camera that is plugged in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The same whenever this camera is plugged in, into any port.
    pub id: String,
    /// Such as "Canon EOS R6".
    pub name: String,
}

/// Cameras that are plugged in and turned on. Quick, may be called every few seconds, needs no
/// libgphoto2, and does not disturb a camera that is in use. Leaves out phones and tablets.
pub fn list() -> Vec<Found> {
    usb::cameras().into_iter().map(|(found, _)| found).collect()
}

/// None if libgphoto2 is there. Otherwise tells the user how to install it. May be called for
/// every frame of the UI: looks again only every few seconds.
pub fn missing() -> Option<String> {
    gphoto::library().err()
}

pub enum News {
    /// A JPEG of the live view.
    Picture(Vec<u8>),
    /// The camera can no longer be used. For the user: says what went wrong and what to do.
    /// Nothing follows it.
    Failed(String),
}

/// Called on the camera's thread.
pub type Listener = Arc<dyn Fn(News) + Send + Sync>;

/// A photo exactly as the camera made it.
#[derive(Debug)]
pub struct Photo {
    /// A JPEG file.
    pub jpeg: Vec<u8>,
}

/// Called once, on the camera's thread. The error is for the user.
pub type Taken = Box<dyn FnOnce(Result<Photo, String>) + Send>;

/// An open camera. Dropping it ends the live view, puts back what was changed on the camera and
/// lets go of it, on the camera's thread: the caller never waits.
///
/// A camera without a live view sends one picture that says so. A photo that was begun when the
/// camera is dropped is still finished; the ones after it get an error.
pub struct Camera {
    line: Arc<Line>,
    /// Why there is no thread to call back.
    no_thread: Option<String>,
}

impl Camera {
    /// Returns at once; opening happens on another thread. Never panics.
    pub fn open(id: &str, listener: Listener) -> Camera {
        Camera::open_in(Arc::new(Real), id, listener)
    }

    fn open_in(world: Arc<dyn World>, id: &str, listener: Listener) -> Camera {
        let line = Arc::new(Line::default());
        let (its_line, its_listener, id) = (line.clone(), listener.clone(), id.to_owned());
        let spawned = std::thread::Builder::new()
            .name("dslr".into())
            .spawn(move || call_back(world, id, its_line, its_listener));
        let no_thread = spawned.err().map(|error| words::no_thread(&error));
        if let Some(why) = &no_thread {
            let why = why.clone();
            let _ = catch_unwind(AssertUnwindSafe(|| listener(News::Failed(why))));
        }
        Camera { line, no_thread }
    }

    /// Takes a photo. The live view goes on afterwards. Photos asked for while one is being taken
    /// are taken after it.
    pub fn take(&self, taken: Taken) {
        match &self.no_thread {
            None => self.line.want(taken),
            Some(why) => taken(Err(why.clone())),
        }
    }
}

impl Drop for Camera {
    /// Only signals: the camera's thread does the rest.
    fn drop(&mut self) {
        self.line.close();
    }
}

/// The thread that calls back. It starts the one that talks to the camera.
fn call_back(world: Arc<dyn World>, id: String, line: Arc<Line>, listener: Listener) {
    let stuck = Arc::new(AtomicBool::new(false));
    let (its_line, its_stuck) = (line.clone(), stuck.clone());
    let talk = move || {
        let run = || session::run(&id, &its_line, &*world, &its_stuck);
        let result = catch_unwind(AssertUnwindSafe(run));
        if let Err(why) = result.unwrap_or_else(|_| Err(words::INTERNAL.into())) {
            its_line.fail(why);
        }
        its_line.end();
    };
    let spawned = std::thread::Builder::new()
        .name("dslr-usb".into())
        .spawn(talk);
    if let Err(error) = spawned {
        line.fail(words::no_thread(&error));
        line.end();
    }
    line.serve(listener, || stuck.store(true, Ordering::SeqCst));
}

#[cfg(all(test, unix))]
#[path = "camera_tests.rs"]
mod tests;
