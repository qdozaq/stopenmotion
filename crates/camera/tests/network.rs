//! Network cameras, with ffmpeg playing the camera. Does nothing where ffmpeg is not installed.

use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use stopenmotion_camera::{Status, Stream};

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

struct Killed(Child);
impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn camera(ffmpeg: &std::path::Path, port: u16, size: &str) -> Killed {
    let source = format!("color=red:size={size}:rate=25");
    let mut command = Command::new(ffmpeg);
    command.args(["-v", "error", "-nostdin", "-re", "-f", "lavfi", "-i", &source, "-c:v", "mjpeg", "-q:v", "3"]);
    command.args(["-f", "mpjpeg", "-listen", "1", &format!("http://127.0.0.1:{port}/video")]);
    Killed(command.stderr(Stdio::null()).spawn().unwrap())
}

#[track_caller]
fn until(what: &str, seconds: u64, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        assert!(Instant::now() < end, "waited too long until {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_network_camera_is_shown_and_found_again_after_it_was_gone() {
    let Some(ffmpeg) = stopenmotion_media::find_tool("ffmpeg") else { return };
    let port = free_port();
    let first = camera(&ffmpeg, port, "640x360");
    let stream = Stream::open(&format!("http://127.0.0.1:{port}/video"), Arc::new(|| {}));
    assert!(!stream.takes_photos());
    until("it runs", 20, || stream.status() == Status::Running);
    let frame = stream.latest().unwrap();
    assert_eq!((frame.width, frame.height), (640, 360));
    let [r, g, b, a] = frame.rgba.as_chunks::<4>().0[1000];
    assert!(r > 200 && g < 60 && b < 60 && a == 255, "{r} {g} {b} {a}");
    until("more pictures come", 5, || stream.latest().unwrap().seq > frame.seq + 10);

    drop(first);
    until("the loss is noticed", 12, || matches!(stream.status(), Status::Failed(_)));
    let _second = camera(&ffmpeg, port, "320x240");
    until("it is back", 30, || stream.status() == Status::Running);
    assert_eq!(stream.latest().unwrap().width, 320);
}

#[test]
fn what_is_wrong_is_said() {
    if stopenmotion_media::find_tool("ffmpeg").is_none() {
        return;
    }
    let stream = Stream::open(&format!("http://127.0.0.1:{}/video", free_port()), Arc::new(|| {}));
    until("it fails", 15, || matches!(stream.status(), Status::Failed(_)));
    let Status::Failed(why) = stream.status() else { unreachable!() };
    assert!(why.contains("cannot be reached"), "{why}");
}
