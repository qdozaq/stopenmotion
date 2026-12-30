//! Cameras on the network, read with ffmpeg: anything with an address, such as `rtsp://...`.

use std::io::{BufReader, Read};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::shared::{Event, Shared};
use crate::{CameraInfo, Kind, Status};

const SCHEMES: [&str; 11] =
    ["rtsp", "rtsps", "http", "https", "rtmp", "rtmps", "srt", "udp", "tcp", "rtp", "mms"];
/// Some cameras only send a whole picture every ten seconds, and nothing can be shown before.
const FIRST_PICTURE: Duration = Duration::from_secs(20);
const NEXT_PICTURE: Duration = Duration::from_secs(8);
const RETRY: Duration = Duration::from_secs(3);
/// No camera sends more than 8K.
const LARGEST: usize = 7680 * 4320;

/// Checks an address the user typed.
pub fn describe(address: &str) -> Result<CameraInfo, String> {
    let address = address.trim();
    let example = "Type the whole address of the camera's video, such as rtsp://192.168.1.50/stream";
    let (scheme, rest) = address.split_once("://").ok_or(example)?;
    if !SCHEMES.contains(&scheme.to_lowercase().as_str()) {
        return Err(format!("Addresses that start with {scheme}:// do not work. {example}"));
    }
    if rest.is_empty() || address.contains(char::is_whitespace) || address.contains(char::is_control) {
        return Err(example.to_owned());
    }
    Ok(CameraInfo { id: address.to_owned(), name: without_password(address), kind: Kind::Network })
}

/// The address without what must not be shown: names, passwords and keys.
pub fn without_password(address: &str) -> String {
    let Some((_, rest)) = address.split_once("://") else { return address.to_owned() };
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.rsplit('@').next().unwrap_or(host);
    if path.is_empty() { host.to_owned() } else { format!("{host}/{path}") }
}

/// Shows the camera until the stream is dropped. Keeps trying when the connection is lost.
pub fn run(address: &str, shared: &Arc<Shared>, inbox: &Receiver<Event>) -> Result<(), String> {
    // Whoever gave it: ffmpeg can also read files.
    describe(address)?;
    let ffmpeg = stopenmotion_media::find_tool("ffmpeg").ok_or("Network cameras need ffmpeg. Install it, and try again.")?;
    loop {
        let mut reader = Reader::start(&mut command(&ffmpeg, address), shared)?;
        let mut limit = FIRST_PICTURE;
        let (mut seen, mut since) = (shared.seq(), Instant::now());
        let problem = loop {
            match inbox.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                _ => {}
            }
            if shared.seq() != seen {
                (seen, since, limit) = (shared.seq(), Instant::now(), NEXT_PICTURE);
            }
            if reader.ended() {
                break explain(&reader.last_words());
            }
            if since.elapsed() > limit {
                break "The camera sends no pictures. Check that it is on and on the same network.".to_owned();
            }
        };
        drop(reader);
        shared.set_status(Status::Failed(format!("{problem} Trying again until it works.")));
        match inbox.recv_timeout(RETRY) {
            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            _ => {}
        }
    }
}

fn command(ffmpeg: &std::path::Path, address: &str) -> Command {
    let mut command = Command::new(ffmpeg);
    command.args(["-hide_banner", "-nostdin", "-loglevel", "error"]);
    // As little delay as possible.
    command.args(["-fflags", "nobuffer", "-flags", "low_delay", "-analyzeduration", "1000000"]);
    if address.to_lowercase().starts_with("rtsp") {
        // Over UDP, lost packets smear the picture.
        command.args(["-rtsp_transport", "tcp"]);
    }
    command.args(["-i", address, "-map", "0:v:0", "-fps_mode", "passthrough"]);
    // PAM says before each picture how large it is.
    command.args(["-c:v", "pam", "-pix_fmt", "rgba", "-f", "image2pipe", "-"]);
    command
}

/// A running ffmpeg whose pictures are published. Dropping it ends ffmpeg.
struct Reader {
    child: Child,
    /// Closed when there are no more pictures.
    pictures: Receiver<()>,
    log: Arc<Mutex<Vec<u8>>>,
    logger: Option<thread::JoinHandle<()>>,
}

impl Reader {
    fn start(command: &mut Command, shared: &Arc<Shared>) -> Result<Reader, String> {
        let mut child = stopenmotion_media::quiet(command)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg could not be started ({e}). Install it again."))?;
        let output = child.stdout.take().expect("stdout is piped");
        let (open, pictures) = channel();
        let shared = shared.clone();
        thread::spawn(move || {
            let _open = open;
            let mut output = BufReader::with_capacity(1 << 20, output);
            while let Some((width, height)) = read_header(&mut output) {
                let mut rgba = shared.pixel_buffer(width * height * 4);
                if output.read_exact(&mut rgba).is_err() {
                    break;
                }
                rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
                shared.publish(width as u32, height as u32, rgba);
            }
        });
        let log = Arc::new(Mutex::new(Vec::new()));
        let (errors, kept) = (child.stderr.take().expect("stderr is piped"), log.clone());
        let logger = Some(thread::spawn(move || keep_end(errors, &kept)));
        Ok(Reader { child, pictures, log, logger })
    }

    fn ended(&self) -> bool {
        self.pictures.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected)
    }

    fn last_words(&mut self) -> String {
        let _ = self.child.kill();
        if let Some(logger) = self.logger.take() {
            let _ = logger.join();
        }
        String::from_utf8_lossy(&self.log.lock().unwrap()).into_owned()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // What was still in the pipe must not be shown after the next status.
        while self.pictures.recv().is_ok() {}
    }
}

fn keep_end(mut errors: ChildStderr, kept: &Mutex<Vec<u8>>) {
    let mut chunk = [0; 2048];
    while let Ok(n @ 1..) = errors.read(&mut chunk) {
        let mut kept = kept.lock().unwrap();
        kept.extend_from_slice(&chunk[..n]);
        let extra = kept.len().saturating_sub(8192);
        kept.drain(..extra);
    }
}

/// The size in a PAM header. None at the end or if it is not one of ours.
fn read_header(from: &mut impl Read) -> Option<(usize, usize)> {
    let mut header = Vec::with_capacity(80);
    while !header.ends_with(b"ENDHDR\n") {
        let mut byte = [0];
        from.read_exact(&mut byte).ok()?;
        header.push(byte[0]);
        if header.len() > 200 {
            return None;
        }
    }
    let text = std::str::from_utf8(&header).ok()?;
    let field = |name| text.lines().find_map(|l| l.strip_prefix(name)?.trim().parse::<usize>().ok());
    let (width, height) = (field("WIDTH ")?, field("HEIGHT ")?);
    let sane = text.starts_with("P7\n") && field("DEPTH ") == Some(4) && width > 0 && height > 0;
    (sane && width.checked_mul(height)? <= LARGEST).then_some((width, height))
}

/// Turns ffmpeg's complaint into something to act on.
fn explain(log: &str) -> String {
    let has = |words: &[&str]| words.iter().any(|w| log.contains(w));
    // Not the numbers of the errors: the log has memory addresses, which can contain them.
    if has(&["Unauthorized", "Forbidden", "authorization failed"]) {
        "The camera wants a name and password. Put them in its address: rtsp://name:password@…"
    } else if has(&["Not Found"]) {
        "The camera answers, but has no video at this address. Look up the exact address in its app or manual."
    } else if has(&["Invalid data", "does not contain any stream", "matches no streams", "Unknown format"]) {
        "What is at this address is not a video. Look up the exact address in the camera's app or manual."
    } else if has(&["resolve", "nodename", "not known"]) {
        "There is no device with this name. Check the address."
    } else if has(&["refused", "No route", "unreachable", "timed out", "Host is down", "Operation not permitted"]) {
        "The camera cannot be reached. Check the address, that the camera is on, and that it is on the same network."
    } else {
        "The connection to the camera ended."
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_checked_and_passwords_hidden() {
        let info = describe(" rtsp://ann:se:cr@et@10.0.0.5:554/live?key=1 ").unwrap();
        assert_eq!(info.id, "rtsp://ann:se:cr@et@10.0.0.5:554/live?key=1");
        assert_eq!(info.name, "10.0.0.5:554/live");
        assert_eq!(describe("http://cam.local").unwrap().name, "cam.local");
        for bad in ["", "10.0.0.5", "file:///etc/passwd", "concat:a|b", "rtsp://", "http://a b", "-i://x"] {
            assert!(describe(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn complaints_are_explained() {
        let refused = "[tcp @ 0x7401404030] Connection to tcp://10.0.0.5:554 failed: Connection refused";
        assert!(explain(refused).contains("cannot be reached"));
        assert!(explain("[http @ 0x1] HTTP error 401 Unauthorized").contains("password"));
        assert!(explain("method DESCRIBE failed: 404 Not Found").contains("no video"));
        assert!(explain("").contains("ended"));
    }

    #[test]
    fn headers_are_read_and_nonsense_is_refused() {
        let header = |w: &str| format!("P7\nWIDTH {w}\nHEIGHT 2\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n");
        assert_eq!(read_header(&mut header("3").as_bytes()), Some((3, 2)));
        for bad in ["0", "-1", "x", "99999999999", "18446744073709551615"] {
            assert_eq!(read_header(&mut header(bad).as_bytes()), None, "{bad}");
        }
        assert_eq!(read_header(&mut [b'x'; 900].as_slice()), None);
        assert_eq!(read_header(&mut "".as_bytes()), None);
    }
}
