//! Real cameras through AVFoundation.
//!
//! Each stream owns one `AVCaptureSession` on its own thread for its whole life. Frames arrive on
//! a private serial queue. Calls that can throw go through [`guarded`], so an Objective-C
//! exception becomes an error message instead of unwinding through Rust.

mod capture;
mod format;
mod pixels;

use std::panic::AssertUnwindSafe;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::Bool;
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureDevice, AVCaptureDeviceDiscoverySession,
    AVCaptureDevicePosition, AVCaptureDeviceTypeBuiltInWideAngleCamera,
    AVCaptureDeviceTypeContinuityCamera, AVCaptureDeviceTypeDeskViewCamera,
    AVCaptureDeviceTypeExternal, AVMediaType, AVMediaTypeVideo,
};
use objc2_foundation::NSArray;

use crate::shared::{Event, Shared};
use crate::{CameraInfo, Kind, not_connected};
use capture::Capture;

/// How often a running camera is checked for having gone away.
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// Generous, because a Continuity Camera iPhone takes several seconds to start.
const NO_FRAMES_LIMIT: Duration = Duration::from_secs(10);
/// How often a camera that macOS stopped is started again before giving up. More than once, as it
/// may need a moment after the Mac wakes up.
const MAX_RESTARTS: u32 = 3;
/// How long to wait for the reason when a camera does not start.
const REASON_LIMIT: Duration = Duration::from_millis(500);
const PREVIOUS_STREAM_LIMIT: Duration = Duration::from_secs(10);

pub fn list() -> Vec<CameraInfo> {
    let describe = |device: Retained<AVCaptureDevice>| CameraInfo {
        id: unsafe { device.uniqueID() }.to_string(),
        name: unsafe { device.localizedName() }.to_string(),
        kind: if unsafe { device.isContinuityCamera() } { Kind::Continuity } else { Kind::Webcam },
    };
    autoreleasepool(|_| {
        guarded(|| devices().into_iter().map(describe).collect()).unwrap_or_default()
    })
}

/// Streams from a camera until told to stop. The camera is off when this returns.
pub fn run(
    id: &str,
    shared: &Arc<Shared>,
    events: &Sender<Event>,
    inbox: &Receiver<Event>,
) -> Result<(), String> {
    let device = autoreleasepool(|_| {
        guarded(|| {
            devices()
                .into_iter()
                .find(|device| unsafe { device.uniqueID() }.to_string() == id)
        })
    })?;
    let device = device.ok_or_else(not_connected)?;
    if !wait_for_permission(events, inbox)? {
        return Ok(());
    }
    let Some(_in_use) = InUse::wait(id, shared)? else {
        return Ok(());
    };
    autoreleasepool(|_| {
        let capture = Capture::start(&device, shared, events, inbox)?;
        let result = watch(&device, &capture, shared, inbox);
        drop(capture);
        result
    })
}

/// Returns when the stream is dropped, or with an error when the camera stops delivering.
fn watch(
    device: &AVCaptureDevice,
    capture: &Capture,
    shared: &Shared,
    inbox: &Receiver<Event>,
) -> Result<(), String> {
    let mut health = Health::new(Instant::now());
    let mut stop_reason = None;
    // Checked too, because waiting for the reason of a failed restart may have used up the event.
    while !shared.is_closed() {
        let lost = match inbox.recv_timeout(CHECK_EVERY) {
            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(Event::Lost(reason)) => Some(reason),
            Ok(Event::Permission(_) | Event::Take(_)) | Err(RecvTimeoutError::Timeout) => None,
        };
        // Polled as well, because the unplugged notification needs a running main event loop.
        autoreleasepool(|_| {
            if !guarded(|| unsafe { device.isConnected() })? {
                return Err("The camera was unplugged or went out of range. \
                     Reconnect it, then choose it again."
                    .to_owned());
            }
            let running = capture.is_running()?;
            if let Some(reason) = lost {
                if running {
                    return Err(cannot_use(&reason));
                }
                stop_reason = Some(reason);
            }
            let failure = match health.check(shared.seq(), running, Instant::now()) {
                Verdict::Fine => return Ok(()),
                Verdict::Restart => {
                    stop_reason = match capture.turn_on(device) {
                        Ok(()) => None,
                        Err(_) => reported_reason(inbox).or(stop_reason.take()),
                    };
                    return Ok(());
                }
                Verdict::Stopped => camera_stopped(stop_reason.as_deref()),
                Verdict::Silent => "The camera is on but sends no picture. Quit other apps that \
                     use it, or unplug it and plug it back in, then choose it again."
                    .to_owned(),
            };
            Err(if guarded(|| unsafe { device.isSuspended() })? {
                "The camera is paused, for example because the laptop lid is closed. \
                 Open the lid, then choose the camera again."
                    .to_owned()
            } else {
                failure
            })
        })?;
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Fine,
    /// macOS stopped the session, which may work again if started.
    Restart,
    /// Starting it again did not help.
    Stopped,
    /// The session runs but has delivered nothing for too long.
    Silent,
}

/// Judges a running camera by the frames it delivers.
struct Health {
    seen: u64,
    /// When the last new frame was noticed or the session last started again.
    active_at: Instant,
    /// Since the last new frame.
    restarts: u32,
}

impl Health {
    fn new(now: Instant) -> Health {
        Health {
            seen: 0,
            active_at: now,
            restarts: 0,
        }
    }

    fn check(&mut self, seq: u64, running: bool, now: Instant) -> Verdict {
        if seq != self.seen {
            (self.seen, self.active_at, self.restarts) = (seq, now, 0);
        }
        if !running {
            if self.restarts == MAX_RESTARTS {
                return Verdict::Stopped;
            }
            self.restarts += 1;
            self.active_at = now;
            Verdict::Restart
        } else if now.duration_since(self.active_at) > NO_FRAMES_LIMIT {
            Verdict::Silent
        } else {
            Verdict::Fine
        }
    }
}

fn camera_stopped(reason: Option<&str>) -> String {
    let reason = reason.map_or_else(String::new, |reason| format!(" ({reason})"));
    format!(
        "The camera stopped, maybe because the Mac went to sleep or was locked, and did not start \
         again{reason}. Choose it again. If that does not help, quit other apps that use it."
    )
}

/// Why the camera failed according to macOS, which reports that apart from the failure itself and
/// maybe a little later. `None` also if the stream is dropped meanwhile.
fn reported_reason(inbox: &Receiver<Event>) -> Option<String> {
    let deadline = Instant::now() + REASON_LIMIT;
    loop {
        match inbox.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Event::Lost(reason)) => return Some(reason),
            Ok(Event::Permission(_) | Event::Take(_)) => {}
            Ok(Event::Stop) | Err(_) => return None,
        }
    }
}

fn devices() -> Vec<Retained<AVCaptureDevice>> {
    // SAFETY: the constants are plain strings, present since macOS 14.
    unsafe {
        let types = NSArray::from_slice(&[
            AVCaptureDeviceTypeBuiltInWideAngleCamera,
            AVCaptureDeviceTypeExternal,
            AVCaptureDeviceTypeContinuityCamera,
            AVCaptureDeviceTypeDeskViewCamera,
        ]);
        AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
            &types,
            AVMediaTypeVideo,
            AVCaptureDevicePosition::Unspecified,
        )
        .devices()
        .to_vec()
    }
}

/// Asks the user if needed. `Ok(false)` means the stream was dropped meanwhile.
fn wait_for_permission(events: &Sender<Event>, inbox: &Receiver<Event>) -> Result<bool, String> {
    let video: &AVMediaType =
        unsafe { AVMediaTypeVideo }.ok_or("This Mac does not support cameras.")?;
    let status = guarded(|| unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) })?;
    match status {
        AVAuthorizationStatus::Authorized => return Ok(true),
        AVAuthorizationStatus::NotDetermined => {}
        AVAuthorizationStatus::Restricted => {
            return Err(
                "Camera access is blocked on this Mac by Screen Time or by whoever \
                 manages it. Allow it in System Settings > Screen Time > Content & Privacy, or \
                 ask the administrator."
                    .to_owned(),
            );
        }
        _ => return Err(permission_denied()),
    }
    let events = events.clone();
    let answer = RcBlock::new(move |granted: Bool| {
        let _ = events.send(Event::Permission(granted.as_bool()));
    });
    autoreleasepool(|_| {
        guarded(|| unsafe {
            AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &answer)
        })
    })?;
    loop {
        match inbox.recv() {
            Ok(Event::Permission(true)) => return Ok(true),
            Ok(Event::Permission(false)) => return Err(permission_denied()),
            Ok(Event::Stop) | Err(_) => return Ok(false),
            Ok(Event::Lost(_) | Event::Take(_)) => {}
        }
    }
}

fn permission_denied() -> String {
    "This app is not allowed to use the camera. Turn it on in System Settings > \
     Privacy & Security > Camera, restart the app if asked, then choose the camera again."
        .to_owned()
}

static IDS_IN_USE: Mutex<Vec<String>> = Mutex::new(Vec::new());
static ID_RELEASED: Condvar = Condvar::new();

/// Held while a stream has a camera open. Because dropping a stream does not wait for the
/// hardware, the next stream on the same camera waits here for the previous one to finish.
struct InUse(String);

impl InUse {
    /// `Ok(None)` means the stream was dropped while waiting.
    fn wait(id: &str, shared: &Shared) -> Result<Option<InUse>, String> {
        let deadline = Instant::now() + PREVIOUS_STREAM_LIMIT;
        let mut ids = IDS_IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
        while ids.iter().any(|used| used == id) {
            if Instant::now() > deadline {
                return Err(
                    "The camera is still in use by this app. Wait a moment, then \
                     choose it again."
                        .to_owned(),
                );
            }
            let slice = Duration::from_millis(50);
            ids = ID_RELEASED
                .wait_timeout(ids, slice)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            if shared.is_closed() {
                return Ok(None);
            }
        }
        ids.push(id.to_owned());
        Ok(Some(InUse(id.to_owned())))
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        let mut ids = IDS_IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
        ids.retain(|id| *id != self.0);
        ID_RELEASED.notify_all();
    }
}

/// Runs AVFoundation calls, turning a thrown Objective-C exception into an error.
fn guarded<R>(calls: impl FnOnce() -> R) -> Result<R, String> {
    objc2::exception::catch(AssertUnwindSafe(calls)).map_err(|exception| {
        let reason = exception.map_or_else(|| "unknown reason".to_owned(), |e| e.to_string());
        cannot_use(&reason)
    })
}

fn cannot_use(reason: &str) -> String {
    format!(
        "The camera could not be used ({reason}). Unplug it and plug it back in, or choose \
         another camera."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::exception::Exception;
    use objc2_foundation::{NSArray, NSString};

    #[test]
    fn a_thrown_exception_becomes_a_message() {
        let empty = NSArray::<NSString>::new();
        let result = guarded(|| {
            // Out of range on purpose, sent untyped so that only Objective-C checks it.
            let _: *const Exception = unsafe { objc2::msg_send![&*empty, objectAtIndex: 5usize] };
        });
        let message = result.unwrap_err();
        assert!(
            message.starts_with("The camera could not be used ("),
            "{message}"
        );
    }

    #[test]
    fn the_reported_reason_is_found_even_if_it_comes_late() {
        let (events, inbox) = std::sync::mpsc::channel();
        assert_eq!(reported_reason(&inbox), None);
        let late = std::thread::spawn(move || {
            events.send(Event::Permission(true)).unwrap();
            std::thread::sleep(Duration::from_millis(50));
            events.send(Event::Lost("in use".to_owned())).unwrap();
            events.send(Event::Stop).unwrap();
            events
        });
        assert_eq!(reported_reason(&inbox).as_deref(), Some("in use"));
        let _events = late.join().unwrap();
        let asked = Instant::now();
        assert_eq!(reported_reason(&inbox), None);
        assert!(asked.elapsed() < REASON_LIMIT, "a drop must not wait");
    }

    #[test]
    fn a_stopped_camera_is_restarted_a_few_times_then_reported() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut health = Health::new(start);
        assert_eq!(health.check(30, true, at(1)), Verdict::Fine);
        // Frames came until just before it stopped.
        assert_eq!(health.check(45, false, at(2)), Verdict::Restart);
        // The restart worked, so a later stop gets all attempts again.
        assert_eq!(health.check(60, true, at(3)), Verdict::Fine);
        for second in 0..u64::from(MAX_RESTARTS) {
            assert_eq!(health.check(60, false, at(4 + second)), Verdict::Restart);
        }
        assert_eq!(health.check(60, false, at(8)), Verdict::Stopped);

        let message = camera_stopped(Some("in use"));
        assert!(message.contains("did not start again (in use). Choose it again"));
        assert!(!message.contains("nplug"), "wrong for a built-in camera");
    }

    #[test]
    fn a_silent_camera_is_reported_after_the_limit() {
        let start = Instant::now();
        let mut health = Health::new(start);
        assert_eq!(
            health.check(0, true, start + NO_FRAMES_LIMIT),
            Verdict::Fine
        );
        // A camera that was started again gets the full time once more.
        let restarted = start + NO_FRAMES_LIMIT;
        assert_eq!(health.check(0, false, restarted), Verdict::Restart);
        let later = restarted + NO_FRAMES_LIMIT;
        assert_eq!(health.check(0, true, later), Verdict::Fine);
        let too_late = later + Duration::from_millis(1);
        assert_eq!(health.check(0, true, too_late), Verdict::Silent);
    }

    #[test]
    fn a_second_stream_waits_for_the_first_to_finish() {
        let shared = Shared::new(Arc::new(|| {}));
        let first = InUse::wait("waiting-test", &shared).unwrap().unwrap();
        let waiter = std::thread::spawn(|| {
            let shared = Shared::new(Arc::new(|| {}));
            let _second = InUse::wait("waiting-test", &shared).unwrap().unwrap();
            Instant::now()
        });
        std::thread::sleep(Duration::from_millis(120));
        let released = Instant::now();
        drop(first);
        assert!(waiter.join().unwrap() >= released);

        let _third = InUse::wait("waiting-test", &shared).unwrap().unwrap();
        shared.close();
        assert!(InUse::wait("waiting-test", &shared).unwrap().is_none());
    }
}
