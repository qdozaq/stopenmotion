//! One running `AVCaptureSession` and the object that receives its frames.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{
    AVCaptureCenterStageControlMode, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceFormat,
    AVCaptureDeviceInput, AVCaptureDeviceWasDisconnectedNotification, AVCaptureOutput,
    AVCaptureSession, AVCaptureSessionErrorKey, AVCaptureSessionRuntimeErrorNotification,
    AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaTypeVideo,
};
use objc2_core_media::{CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetDimensions};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA, kCVReturnSuccess,
};
use objc2_foundation::{
    NSDictionary, NSError, NSNotification, NSNotificationCenter, NSNotificationName, NSNumber,
    NSString,
};

use super::format::{Format, TARGET_FPS, best_format};
use super::pixels::bgra_to_rgba;
use super::{cannot_use, guarded, reported_reason};
use crate::shared::{Event, Shared};

/// Turns the camera on when created and off when dropped. Both block, so only for camera threads.
pub struct Capture {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureVideoDataOutput>,
    /// The output does not keep its delegate alive.
    receiver: Retained<FrameReceiver>,
    queue: DispatchRetained<DispatchQueue>,
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl Capture {
    pub fn start(
        device: &AVCaptureDevice,
        shared: &Arc<Shared>,
        events: &Sender<Event>,
        inbox: &Receiver<Event>,
    ) -> Result<Capture, String> {
        guarded(|| {
            let capture = Capture::new(device, shared, events);
            capture.connect(device)?;
            // Asked while the capture still exists, because dropping it ends the reports.
            capture.turn_on(device).map_err(|error| {
                reported_reason(inbox).map_or(error, |reason| cannot_use(&reason))
            })?;
            Ok(capture)
        })?
    }

    /// Sets everything up except the camera itself, which stays untouched.
    fn new(device: &AnyObject, shared: &Arc<Shared>, events: &Sender<Event>) -> Capture {
        let session = unsafe { AVCaptureSession::new() };
        let observers = vec![
            report_loss(
                unsafe { AVCaptureSessionRuntimeErrorNotification },
                &session,
                events,
            ),
            report_loss(
                unsafe { AVCaptureDeviceWasDisconnectedNotification },
                device,
                events,
            ),
        ];
        let capture = Capture {
            session,
            output: unsafe { AVCaptureVideoDataOutput::new() },
            receiver: FrameReceiver::new(shared.clone()),
            queue: DispatchQueue::new("stopenmotion.camera.frames", DispatchQueueAttr::SERIAL),
            observers,
        };
        // SAFETY: a CFString is an NSString.
        let format_key: &NSString = unsafe {
            NonNull::from(kCVPixelBufferPixelFormatTypeKey)
                .cast()
                .as_ref()
        };
        let bgra = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
        let settings = NSDictionary::<NSString, AnyObject>::from_slices(&[format_key], &[&*bgra]);
        // SAFETY: the settings hold the documented key and value type, and the queue is serial as
        // the delegate requires.
        unsafe {
            capture.output.setAlwaysDiscardsLateVideoFrames(true);
            capture.output.setVideoSettings(Some(&settings));
            capture.output.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*capture.receiver)),
                Some(&capture.queue),
            );
        }
        capture
    }

    fn connect(&self, device: &AVCaptureDevice) -> Result<(), String> {
        // SAFETY: called on the one thread that owns the session.
        unsafe {
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(device)
                .map_err(|error| cannot_use(&error.localizedDescription().to_string()))?;
            self.session.beginConfiguration();
            let compatible =
                self.session.canAddInput(&input) && self.session.canAddOutput(&self.output);
            if compatible {
                self.session.addInput(&input);
                self.session.addOutput(&self.output);
                let connection =
                    AVMediaTypeVideo.and_then(|video| self.output.connectionWithMediaType(video));
                if let Some(connection) = connection
                    && connection.isVideoMirroringSupported()
                {
                    connection.setAutomaticallyAdjustsVideoMirroring(false);
                    connection.setVideoMirrored(false);
                }
            }
            self.session.commitConfiguration();
            if compatible {
                Ok(())
            } else {
                Err(cannot_use("it does not deliver video this app can read"))
            }
        }
    }

    /// Also starts a session again that macOS has stopped.
    pub fn turn_on(&self, device: &AVCaptureDevice) -> Result<(), String> {
        // Not worth failing for: the camera works all the same.
        let _ = guarded(|| {
            if supports_center_stage(device) {
                turn_off_center_stage();
            }
        });
        // The session picks its own format when it starts, unless the device is locked meanwhile.
        // A device that cannot be locked or refuses the format still works at its default size.
        let locked = unsafe { device.lockForConfiguration() }.is_ok();
        if locked {
            let _ = guarded(|| use_best_format(device));
        }
        let started = guarded(|| unsafe { self.session.startRunning() });
        if locked {
            let _ = guarded(|| unsafe { device.unlockForConfiguration() });
        }
        started?;
        if self.is_running()? {
            Ok(())
        } else {
            Err(cannot_use(
                "it did not start, maybe because another app is using it",
            ))
        }
    }

    /// False once macOS has stopped the session, which it does for example when the Mac sleeps.
    pub fn is_running(&self) -> Result<bool, String> {
        guarded(|| unsafe { self.session.isRunning() })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        for observer in self.observers.drain(..) {
            unsafe { NSNotificationCenter::defaultCenter().removeObserver((*observer).as_ref()) };
        }
        let _ = guarded(|| unsafe { self.output.setSampleBufferDelegate_queue(None, None) });
        let _ = guarded(|| unsafe { self.session.stopRunning() });
        // Wait for a frame that is still being handled before the receiver goes away.
        self.queue.exec_sync(|| {});
    }
}

fn supports_center_stage(device: &AVCaptureDevice) -> bool {
    let formats = unsafe { device.formats() }.to_vec();
    formats
        .iter()
        .any(|format| unsafe { format.isCenterStageSupported() })
}

/// Center Stage moves the picture to follow people, which would ruin a shot between two frames.
/// The setting is for the whole app, not one camera.
///
/// Reaction effects (balloons, confetti) have no such switch: apps can only change their default,
/// with `NSCameraReactionEffectGesturesEnabledDefault` in the `Info.plist`.
fn turn_off_center_stage() {
    // SAFETY: plain class properties. The second one throws unless the first is set before.
    unsafe {
        AVCaptureDevice::setCenterStageControlMode(AVCaptureCenterStageControlMode::App);
        AVCaptureDevice::setCenterStageEnabled(false);
    }
}

/// The device must be locked for configuration.
fn use_best_format(device: &AVCaptureDevice) {
    let formats = unsafe { device.formats() }.to_vec();
    let described: Vec<Format> = formats.iter().map(|format| describe(format)).collect();
    let Some(best) = best_format(&described) else {
        return;
    };
    let format = &formats[best];
    unsafe {
        device.setActiveFormat(format);
        // Only the fastest rate is limited, so the camera may still expose longer in dim light.
        let target = f64::from(TARGET_FPS);
        let ranges = format.videoSupportedFrameRateRanges().to_vec();
        let duration = if ranges
            .iter()
            .any(|range| range.minFrameRate() <= target && target <= range.maxFrameRate())
        {
            Some(CMTime::new(1, TARGET_FPS as i32))
        } else {
            ranges
                .iter()
                .max_by(|a, b| a.maxFrameRate().total_cmp(&b.maxFrameRate()))
                .map(|range| range.minFrameDuration())
        };
        if let Some(duration) = duration {
            device.setActiveVideoMinFrameDuration(duration);
        }
    }
}

fn describe(format: &AVCaptureDeviceFormat) -> Format {
    // SAFETY: only formats of video devices are passed in, so the description is a video one.
    unsafe {
        let description = format.formatDescription();
        let size = CMVideoFormatDescriptionGetDimensions(&description);
        let ranges = format.videoSupportedFrameRateRanges().to_vec();
        Format {
            width: size.width.max(0) as u32,
            height: size.height.max(0) as u32,
            max_fps: ranges
                .iter()
                .map(|range| range.maxFrameRate())
                .fold(0.0, f64::max),
            // The 10-bit formats are called x420, x422 and so on.
            eight_bit: description.media_sub_type().to_be_bytes()[0] != b'x',
        }
    }
}

/// Sends [`Event::Lost`] when `object` posts the notification, on whichever thread it does.
fn report_loss(
    name: &NSNotificationName,
    object: &AnyObject,
    events: &Sender<Event>,
) -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
    let events = events.clone();
    let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
        // SAFETY: the notification is valid for the duration of the call.
        let reason = session_error(unsafe { notification.as_ref() });
        let reason = reason.unwrap_or_else(|| "it stopped unexpectedly".to_owned());
        let _ = events.send(Event::Lost(reason));
    });
    // SAFETY: the block captures only a `Sender`, which may be used from any thread.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(name),
            Some(object),
            None,
            &block,
        )
    }
}

fn session_error(notification: &NSNotification) -> Option<String> {
    let error = notification
        .userInfo()?
        .objectForKey(unsafe { AVCaptureSessionErrorKey })?;
    let error = error.downcast::<NSError>().ok()?;
    Some(error.localizedDescription().to_string())
}

struct ReceiverState {
    shared: Arc<Shared>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and this class has no `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = ReceiverState]
    struct FrameReceiver;

    unsafe impl NSObjectProtocol for FrameReceiver {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for FrameReceiver {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn frame_arrived(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            // A panic must not unwind into the system's queue; the frame is just lost.
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if let Some(image) = unsafe { sample.image_buffer() } {
                    publish(&image, &self.ivars().shared);
                }
            }));
        }
    }
);

impl FrameReceiver {
    fn new(shared: Arc<Shared>) -> Retained<FrameReceiver> {
        let this = FrameReceiver::alloc().set_ivars(ReceiverState { shared });
        unsafe { msg_send![super(this), init] }
    }
}

fn publish(image: &CVPixelBuffer, shared: &Shared) {
    if shared.is_closed() || CVPixelBufferGetPixelFormatType(image) != kCVPixelFormatType_32BGRA {
        return;
    }
    let (width, height) = (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image));
    let mut rgba = shared.pixel_buffer(width * height * 4);
    // SAFETY: the base address is valid between lock and unlock, for `height` rows of `stride`
    // bytes each.
    let converted = unsafe {
        if CVPixelBufferLockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly) != kCVReturnSuccess
        {
            return;
        }
        let stride = CVPixelBufferGetBytesPerRow(image);
        let base = CVPixelBufferGetBaseAddress(image).cast::<u8>();
        let converted = !base.is_null() && {
            let bgra = std::slice::from_raw_parts(base, stride * height);
            bgra_to_rgba(bgra, stride, width, height, &mut rgba)
        };
        CVPixelBufferUnlockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly);
        converted
    };
    if converted {
        shared.publish(width as u32, height as u32, rgba);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    use objc2_core_foundation::CFRetained;
    use objc2_core_video::CVPixelBufferCreate;
    use objc2_foundation::NSInteger;

    #[test]
    fn publishes_a_padded_pixel_buffer_as_tight_rgba() {
        let (width, height) = (37, 5);
        let mut created = std::ptr::null_mut();
        // SAFETY: `created` receives an owned buffer, filled in while it is locked.
        let image = unsafe {
            let status = CVPixelBufferCreate(
                None,
                width,
                height,
                kCVPixelFormatType_32BGRA,
                None,
                NonNull::from(&mut created),
            );
            assert_eq!(status, kCVReturnSuccess);
            let image = CFRetained::from_raw(NonNull::new(created).unwrap());
            CVPixelBufferLockBaseAddress(&image, CVPixelBufferLockFlags::empty());
            let stride = CVPixelBufferGetBytesPerRow(&image);
            assert!(stride > width * 4, "this width should need padding");
            let base = CVPixelBufferGetBaseAddress(&image).cast::<u8>();
            for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
                let pixel = [x as u8, y as u8, 200, 0];
                base.add(y * stride + x * 4).cast::<[u8; 4]>().write(pixel);
            }
            CVPixelBufferUnlockBaseAddress(&image, CVPixelBufferLockFlags::empty());
            image
        };

        let shared = Shared::new(Arc::new(|| {}));
        publish(&image, &shared);
        publish(&image, &shared);
        let frame = shared.latest().unwrap();
        assert_eq!((frame.width, frame.height, frame.seq), (37, 5, 2));
        let expected: Vec<u8> = (0..height)
            .flat_map(|y| (0..width).flat_map(move |x| [200, y as u8, x as u8, 255]))
            .collect();
        assert_eq!(frame.rgba, expected);
    }

    #[test]
    fn center_stage_is_off_and_out_of_the_users_hands() {
        guarded(turn_off_center_stage).unwrap();
        let (mode, enabled) = unsafe {
            (
                AVCaptureDevice::centerStageControlMode(),
                AVCaptureDevice::isCenterStageEnabled(),
            )
        };
        assert_eq!(mode, AVCaptureCenterStageControlMode::App);
        assert!(!enabled);
    }

    /// The session has no input, so no camera is involved.
    #[test]
    fn notices_that_the_session_was_stopped() {
        let shared = Arc::new(Shared::new(Arc::new(|| {})));
        let (events, _inbox) = channel();
        let capture = guarded(|| Capture::new(&NSObject::new(), &shared, &events)).unwrap();
        assert!(!capture.is_running().unwrap());
        guarded(|| unsafe { capture.session.startRunning() }).unwrap();
        assert!(capture.is_running().unwrap());
        guarded(|| unsafe { capture.session.stopRunning() }).unwrap();
        assert!(!capture.is_running().unwrap());
    }

    /// Uses a plain object in place of the device, so no camera is involved.
    #[test]
    fn a_session_error_is_reported_and_teardown_is_clean() {
        let shared = Arc::new(Shared::new(Arc::new(|| {})));
        let (events, inbox) = channel();
        let device = NSObject::new();
        let capture = guarded(|| Capture::new(&device, &shared, &events)).unwrap();

        let error = NSError::new(-7 as NSInteger, &NSString::from_str("test"));
        let info = unsafe {
            NSDictionary::<NSString, AnyObject>::from_slices(
                &[AVCaptureSessionErrorKey],
                &[&*error],
            )
        };
        let center = NSNotificationCenter::defaultCenter();
        let post = || unsafe {
            center.postNotificationName_object_userInfo(
                AVCaptureSessionRuntimeErrorNotification,
                Some(&capture.session),
                Some(info.cast_unchecked()),
            )
        };
        post();
        assert_eq!(
            reported_reason(&inbox),
            Some(error.localizedDescription().to_string())
        );

        let session = capture.session.clone();
        drop(capture);
        unsafe {
            center.postNotificationName_object(
                AVCaptureSessionRuntimeErrorNotification,
                Some(&session),
            );
        }
        assert!(inbox.try_recv().is_err(), "observers must be gone");
        assert_eq!(Arc::strong_count(&shared), 1, "the frame receiver leaked");
    }
}
