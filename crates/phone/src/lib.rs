//! Phones as cameras: any phone with a browser that opens a page of ours. No app to install.
//! No UI on this computer and no project knowledge.
//!
//! The page and the start of a connection come from `web`, either through a `tunnel` or directly
//! (`lan`). Everything else goes straight from phone to computer: `session` is one WebRTC
//! connection, `wire` what is said over it. `net` is the thread that brings all this together,
//! `news` the one that calls the app.

mod lan;
mod net;
mod news;
mod session;
mod tunnel;
mod web;
mod wire;
mod words;

#[cfg(all(test, unix))]
mod chrome;
#[cfg(all(test, unix))]
mod chrome_tests;
#[cfg(test)]
mod fake_phone;
#[cfg(test)]
mod testing;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use net::{Board, Order, Orders, SETUP, Setup};
use news::{Ear, Messenger, Promise};

/// Called from any thread when `invitation()` or `phones()` may have changed.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// cloudflared, if it is installed. With it phones get an address their browser trusts;
    /// without it they connect directly and have to accept a warning once.
    pub cloudflared: Option<PathBuf>,
}

/// How to get a phone to connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invitation {
    Starting,
    Ready {
        /// To be shown as a QR code. Secret: whoever has it can connect a camera.
        url: String,
        /// The browser will warn about the address, and the user has to go on anyway.
        warns: bool,
        /// Why there is no trusted address although cloudflared is there. For the user.
        note: Option<String>,
        /// No phone can get there: something on this computer, such as a firewall, cuts off who comes from the
        /// network before they reach the app.
        blocked: bool,
    },
    /// For the user: says what went wrong and what to do.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phone {
    /// The same when the same phone connects again while this runs.
    pub id: String,
    /// Such as "iPhone" or "Pixel 9"; made unique with a number.
    pub name: String,
}

pub enum News {
    /// A JPEG of the live view.
    Picture(Vec<u8>),
    /// The phone went away. For the user: says what to do. If the phone comes back, pictures
    /// follow again.
    Failed(String),
}

/// Called on a thread of this crate.
pub type Listener = Arc<dyn Fn(News) + Send + Sync>;

/// A picture at the phone camera's full video resolution, framed exactly as the live view.
#[derive(Debug)]
pub struct Photo {
    pub jpeg: Vec<u8>,
}

/// Called exactly once, on a thread of this crate. The error is for the user.
pub type Taken = Box<dyn FnOnce(Result<Photo, String>) + Send>;

/// Waits for phones and talks to them. Dropping it disconnects them and stops everything it
/// started. All methods return at once and never panic.
pub struct Phones {
    board: Arc<Board>,
    /// None if there are no threads to be had.
    orders: Option<Orders>,
    watches: AtomicU64,
}

impl Phones {
    pub fn start(options: Options, wake: Wake) -> Phones {
        Phones::start_with(options, wake, SETUP)
    }

    fn start_with(options: Options, wake: Wake, setup: Setup) -> Phones {
        let board = Arc::new(Board::new());
        let started = Messenger::start(wake)
            .and_then(|messenger| net::start(options, board.clone(), messenger, setup));
        if let Err(error) = &started {
            *board.invitation() = Invitation::Failed(words::broken(&error.to_string()));
        }
        Phones {
            board,
            orders: started.ok(),
            watches: AtomicU64::new(0),
        }
    }

    pub fn invitation(&self) -> Invitation {
        self.board.invitation().clone()
    }

    /// Phones that are connected now.
    pub fn phones(&self) -> Vec<Phone> {
        self.board.phones().clone()
    }

    /// Has the phone send its live view until the result is dropped. A phone that nobody watches
    /// sends nothing, to spare its battery. Watching an unknown phone gives `Failed`.
    pub fn watch(&self, id: &str, listener: Listener) -> Watch {
        let number = self.watches.fetch_add(1, Ordering::Relaxed);
        let ear = Ear::new(listener);
        if let Some(orders) = &self.orders {
            orders.send(Order::Watch(number, id.to_owned(), ear.clone()));
        }
        Watch {
            number,
            ear,
            orders: self.orders.clone(),
        }
    }
}

impl Drop for Phones {
    /// Only signals: the threads end by themselves.
    fn drop(&mut self) {
        if let Some(orders) = &self.orders {
            orders.send(Order::Quit);
        }
    }
}

/// Somebody looks at the picture of a phone. Goes on when the phone comes back after it was away.
pub struct Watch {
    number: u64,
    ear: Arc<Ear>,
    orders: Option<Orders>,
}

impl Watch {
    /// Takes a picture of what the camera sees from now on. Several come back in order.
    pub fn take(&self, taken: Taken) {
        let promise = Promise::new(taken);
        if let Some(orders) = &self.orders {
            orders.send(Order::Take(self.number, promise));
        }
    }
}

impl Drop for Watch {
    /// The listener may be in the middle of a call, but is not called again.
    fn drop(&mut self) {
        self.ear.close();
        if let Some(orders) = &self.orders {
            orders.send(Order::Unwatch(self.number));
        }
    }
}

#[cfg(test)]
#[path = "phone_tests.rs"]
mod tests;
