//! Sending a finished film to someone, the way the system does it.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    AirDrop,
    Mail,
    Messages,
}

impl Way {
    pub const ALL: [Way; 3] = [Way::AirDrop, Way::Mail, Way::Messages];

    pub fn name(self) -> &'static str {
        match self {
            Way::AirDrop => "AirDrop to a phone nearby",
            Way::Mail => "Mail",
            Way::Messages => "Messages",
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSSharingService, NSSharingServiceNameComposeEmail, NSSharingServiceNameComposeMessage,
        NSSharingServiceNameSendViaAirDrop,
    };
    use objc2_foundation::{NSArray, NSString, NSURL};
    use std::cell::RefCell;

    thread_local! {
        /// Kept until the next one, as its window may still be open.
        static LAST: RefCell<Option<Retained<NSSharingService>>> = const { RefCell::new(None) };
    }

    fn service(way: Way) -> Option<Retained<NSSharingService>> {
        // SAFETY: these are constants of the system.
        let name = unsafe {
            match way {
                Way::AirDrop => NSSharingServiceNameSendViaAirDrop,
                Way::Mail => NSSharingServiceNameComposeEmail,
                Way::Messages => NSSharingServiceNameComposeMessage,
            }
        };
        NSSharingService::sharingServiceNamed(name)
    }

    fn items(path: &Path) -> Retained<NSArray> {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let item: Retained<AnyObject> = url.into();
        NSArray::from_retained_slice(&[item])
    }

    pub fn ways(path: &Path) -> Vec<Way> {
        if MainThreadMarker::new().is_none() {
            return Vec::new();
        }
        let items = items(path);
        // SAFETY: the list holds a URL, which all of these take.
        let can = |way: &Way| service(*way).is_some_and(|s| unsafe { s.canPerformWithItems(Some(&items)) });
        Way::ALL.into_iter().filter(can).collect()
    }

    pub fn send(way: Way, path: &Path) {
        if MainThreadMarker::new().is_none() {
            return;
        }
        if let Some(service) = service(way) {
            // SAFETY: as above.
            unsafe { service.performWithItems(&items(path)) };
            LAST.with(|last| *last.borrow_mut() = Some(service));
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::{send, ways};

#[cfg(not(target_os = "macos"))]
pub fn ways(_: &Path) -> Vec<Way> {
    Vec::new()
}
#[cfg(not(target_os = "macos"))]
pub fn send(_: Way, _: &Path) {}

/// Opens a file with the program for it.
pub fn play(path: &Path) {
    let opener = if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
    if let Ok(mut child) = std::process::Command::new(opener).arg(path).spawn() {
        std::thread::spawn(move || child.wait());
    }
}
