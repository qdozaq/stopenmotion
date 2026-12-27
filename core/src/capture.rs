//! Camera capture behind a trait so tests/simulation can use a mock.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CameraInfo {
    pub index: usize,
    pub name: String,
}

/// A captured frame, JPEG-encoded for direct display/storage.
#[derive(Debug, Clone)]
pub struct CapturedImage {
    pub width: u32,
    pub height: u32,
    pub jpeg: Vec<u8>,
}

pub trait CameraBackend: Send + Sync {
    fn list(&self) -> crate::Result<Vec<CameraInfo>>;
    /// Capture a single still from camera `index`.
    fn capture(&self, index: usize) -> crate::Result<CapturedImage>;
    /// Release any native camera state held by this backend.
    /// Default: no-op (stateless backends need no release).
    fn release(&self) {}
}

/// Build a tiny synthetic JPEG of a solid color, used by [`MockBackend::default`].
fn synthetic_frame(color: image::Rgb<u8>) -> CapturedImage {
    let (width, height) = (16u32, 16u32);
    let img = image::ImageBuffer::from_pixel(width, height, color);
    let mut jpeg = Vec::new();
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
        .expect("in-memory JPEG encoding cannot fail");
    CapturedImage {
        width,
        height,
        jpeg,
    }
}

/// Mock backend for tests and agent simulation. Cycles through a fixed set
/// of tiny JPEGs so capture-dependent flows can be exercised headlessly.
#[derive(Debug, Default)]
pub struct MockBackend {
    state: Mutex<MockState>,
}

#[derive(Debug)]
struct MockState {
    frames: Vec<CapturedImage>,
    /// Round-robin cursor into `frames`.
    next: usize,
}

impl Default for MockState {
    fn default() -> Self {
        Self {
            frames: vec![
                synthetic_frame(image::Rgb([255, 0, 0])),
                synthetic_frame(image::Rgb([0, 255, 0])),
                synthetic_frame(image::Rgb([0, 0, 255])),
            ],
            next: 0,
        }
    }
}

impl MockBackend {
    /// Create a mock that cycles through the given frames.
    pub fn new(frames: Vec<CapturedImage>) -> Self {
        Self {
            state: Mutex::new(MockState {
                frames,
                next: 0,
            }),
        }
    }
}

impl CameraBackend for MockBackend {
    fn list(&self) -> crate::Result<Vec<CameraInfo>> {
        Ok(vec![CameraInfo {
            index: 0,
            name: "Mock Camera".to_string(),
        }])
    }

    fn capture(&self, index: usize) -> crate::Result<CapturedImage> {
        if index != 0 {
            return Err(crate::Error::Camera(format!(
                "MockBackend has a single camera; index {index} out of range"
            )));
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| crate::Error::Camera("mock backend state poisoned".to_string()))?;
        if state.frames.is_empty() {
            return Err(crate::Error::Camera(
                "MockBackend has no frames to capture".to_string(),
            ));
        }
        let frame = state.frames[state.next].clone();
        state.next = (state.next + 1) % state.frames.len();
        Ok(frame)
    }
}

/// Native backend using nokhwa (AVFoundation on macOS, V4L2/DirectShow/etc.).
///
/// The camera is opened once and held open across captures: AVFoundation's
/// open costs ~0.5-2s, so reopening per capture would strobe the camera
/// light when the UI polls previews every 500ms. `camera-sync-impl` makes
/// `nokhwa::Camera: Send` so it can live in a `Mutex`; the unsafe impl is
/// sound here because every access to the device is serialized behind this
/// mutex, so there is never concurrent access. `release()` closes it.
#[derive(Default)]
pub struct NativeBackend {
    /// Camera held open across captures, with the device index it was opened
    /// for. `camera-sync-impl` makes `nokhwa::Camera: Send` so it can live in
    /// a Mutex; all device access is serialized by this mutex, so the
    /// `unsafe impl Send` nokhwa provides is sound here (no concurrent access).
    held: Mutex<Option<(usize, nokhwa::Camera)>>,
}

/// Request camera permission (macOS AVFoundation) and fail with a descriptive
/// error when access is not granted, instead of only logging it.
fn ensure_camera_permission() -> crate::Result<()> {
    // nokhwa's callback must be 'static, so the granted flag lives in a
    // function-local static; the macOS callback fires synchronously before
    // nokhwa_initialize returns.
    static GRANTED: AtomicBool = AtomicBool::new(true);
    GRANTED.store(true, Ordering::SeqCst);
    nokhwa::nokhwa_initialize(|g| GRANTED.store(g, Ordering::SeqCst));
    if !GRANTED.load(Ordering::SeqCst) {
        return Err(crate::Error::Camera(
            "camera permission was not granted; allow camera access for this app \
             (e.g. System Settings > Privacy & Security > Camera on macOS)"
                .to_string(),
        ));
    }
    Ok(())
}

/// Open a camera for `index`, preferring a 1920x1080 MJPEG frame and falling
/// back to the best available format.
fn open_camera(index: usize) -> crate::Result<nokhwa::Camera> {
    let camera_index = nokhwa::utils::CameraIndex::Index(index as u32);
    let preferred = nokhwa::utils::RequestedFormat::new::<nokhwa::pixel_format::RgbFormat>(
        nokhwa::utils::RequestedFormatType::Closest(nokhwa::utils::CameraFormat::new_from(
            1920,
            1080,
            nokhwa::utils::FrameFormat::MJPEG,
            30,
        )),
    );
    match nokhwa::Camera::new(camera_index.clone(), preferred) {
        Ok(camera) => Ok(camera),
        Err(_) => {
            nokhwa::Camera::new(
                camera_index,
                nokhwa::utils::RequestedFormat::new::<nokhwa::pixel_format::RgbFormat>(
                    nokhwa::utils::RequestedFormatType::AbsoluteHighestResolution,
                ),
            )
            .map_err(|e| crate::Error::Camera(e.to_string()))
        }
    }
}

/// Grab one frame from an open camera. MJPEG frames are stored as-is — the
/// wire bytes are already JPEG — while other formats are decoded to RGB and
/// re-encoded as JPEG.
fn grab_frame(camera: &mut nokhwa::Camera) -> crate::Result<CapturedImage> {
    if !camera.is_stream_open() {
        camera
            .open_stream()
            .map_err(|e| crate::Error::Camera(e.to_string()))?;
    }
    let frame = camera.frame().map_err(|e| crate::Error::Camera(e.to_string()))?;
    let resolution = frame.resolution();
    let jpeg = if camera.frame_format() == nokhwa::utils::FrameFormat::MJPEG {
        frame.buffer().to_vec()
    } else {
        let rgb = frame
            .decode_image::<nokhwa::pixel_format::RgbFormat>()
            .map_err(|e| crate::Error::Camera(e.to_string()))?;
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageRgb8(rgb)
            .write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
            .map_err(|e| crate::Error::Camera(format!("JPEG encode failed: {e}")))?;
        jpeg
    };
    Ok(CapturedImage {
        width: resolution.width(),
        height: resolution.height(),
        jpeg,
    })
}

impl CameraBackend for NativeBackend {
    fn list(&self) -> crate::Result<Vec<CameraInfo>> {
        ensure_camera_permission()?;
        let api = nokhwa::native_api_backend()
            .ok_or_else(|| crate::Error::Camera("no native camera backend on this platform".into()))?;
        let devices = nokhwa::query(api).map_err(|e| crate::Error::Camera(e.to_string()))?;
        let mut cameras = Vec::with_capacity(devices.len());
        for d in &devices {
            let index =
                usize::try_from(d.index().clone()).map_err(|e| crate::Error::Camera(e.to_string()))?;
            cameras.push(CameraInfo {
                index,
                name: d.human_name(),
            });
        }
        Ok(cameras)
    }

    fn capture(&self, index: usize) -> crate::Result<CapturedImage> {
        ensure_camera_permission()?;
        let mut held = self
            .held
            .lock()
            .map_err(|_| crate::Error::Camera("native backend state poisoned".to_string()))?;
        // Reuse the held camera when it was opened for the same index; a
        // camera for a different index must be replaced first.
        if !matches!(&*held, Some((held_index, _)) if *held_index == index) {
            *held = None;
            *held = Some((index, open_camera(index)?));
        }
        let (_, camera) = held.as_mut().expect("camera was just stored");
        match grab_frame(camera) {
            Ok(frame) => Ok(frame),
            Err(first_err) => {
                // Likely a stale device (e.g. unplugged since open): drop and
                // reopen once, then retry.
                *held = None;
                let mut camera = open_camera(index)?;
                let frame = grab_frame(&mut camera).map_err(|_| first_err)?;
                *held = Some((index, camera));
                Ok(frame)
            }
        }
    }

    fn release(&self) {
        // Ignore poisoning: we just want the device released.
        if let Ok(mut held) = self.held.lock() {
            if let Some((_, camera)) = held.as_mut() {
                // Explicitly stopping the stream guarantees the device light
                // turns off on release even if nokhwa's Drop doesn't close it.
                if camera.is_stream_open() {
                    let _ = camera.stop_stream();
                }
            }
            *held = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// JPEG magic bytes (SOI marker); every valid JPEG starts with these.
    const JPEG_MAGIC: [u8; 2] = [0xFF, 0xD8];

    #[test]
    fn mock_backend_lists_single_camera() {
        let backend = MockBackend::default();
        let cameras = backend.list().expect("list should succeed");
        assert_eq!(cameras.len(), 1);
        assert_eq!(cameras[0].name, "Mock Camera");
        assert_eq!(cameras[0].index, 0);
    }

    #[test]
    fn mock_backend_capture_cycles_round_robin() {
        let frames = vec![
            CapturedImage {
                width: 2,
                height: 2,
                jpeg: vec![1, 2, 3],
            },
            CapturedImage {
                width: 4,
                height: 4,
                jpeg: vec![4, 5, 6],
            },
        ];
        let backend = MockBackend::new(frames);
        let first = backend.capture(0).expect("capture should succeed");
        let second = backend.capture(0).expect("capture should succeed");
        let third = backend.capture(0).expect("capture should succeed");
        assert_eq!(first.jpeg, vec![1, 2, 3]);
        assert_eq!(second.jpeg, vec![4, 5, 6]);
        // Wraps back to the first frame.
        assert_eq!(third.jpeg, vec![1, 2, 3]);
    }

    #[test]
    fn mock_backend_default_frames_are_valid_jpegs() {
        let backend = MockBackend::default();
        // Three default frames: three captures wrap around to the first.
        let a = backend.capture(0).unwrap();
        let _b = backend.capture(0).unwrap();
        let _c = backend.capture(0).unwrap();
        let d = backend.capture(0).unwrap();
        assert_eq!(a.jpeg, d.jpeg);
        for frame in [&a] {
            assert!(frame
                .jpeg
                .starts_with(&JPEG_MAGIC), "frame should start with JPEG magic bytes");
        }
    }

    #[test]
    fn mock_backend_rejects_unknown_index() {
        let backend = MockBackend::default();
        let err = backend.capture(1).expect_err("index 1 should be rejected");
        assert!(matches!(err, crate::Error::Camera(_)));
    }

    #[test]
    #[ignore = "requires real camera hardware"]
    fn native_backend_lists_cameras() {
        let backend = NativeBackend::default();
        let cameras = backend.list().expect("list should succeed");
        assert!(!cameras.is_empty(), "expected at least one camera");
    }

    #[test]
    #[ignore = "requires real camera hardware"]
    fn native_backend_captures_valid_jpeg() {
        let backend = NativeBackend::default();
        let frame = backend.capture(0).expect("capture should succeed");
        assert!(frame.width > 0 && frame.height > 0);
        assert!(
            frame.jpeg.starts_with(&JPEG_MAGIC),
            "captured frame should be a JPEG"
        );
        // Round-trip: the JPEG must decode back to the recorded dimensions.
        let decoded = image::load_from_memory(&frame.jpeg).expect("JPEG should decode");
        assert_eq!(decoded.width(), frame.width);
        assert_eq!(decoded.height(), frame.height);
    }
}