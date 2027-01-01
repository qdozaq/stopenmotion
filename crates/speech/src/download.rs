//! Fetching a model from huggingface.co.
//!
//! The network runs on its own thread and hands its data over, so that a stalled connection never
//! keeps the caller from cancelling. After a lost connection the download goes on where it was,
//! within one call and, from the `.part` file it leaves, in the next.

use crate::{Error, Step, catalog};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};
use ureq::tls::{RootCerts, TlsConfig};

/// How often the caller is asked whether to go on.
const TICK: Duration = Duration::from_millis(50);
/// Connections in a row that bring nothing new before giving up.
const TRIES: u32 = 3;
/// Room to leave on the disk.
const SPARE: u64 = 200_000_000;

struct Request<'a> {
    url: String,
    bytes: u64,
    sha256: &'a str,
    dir: &'a Path,
    file: &'a str,
    /// Longest silence of the server.
    stall: Duration,
    /// Wait before connecting again.
    pause: Duration,
}

pub fn download(id: &str, dir: &Path, step: Step) -> Result<PathBuf, Error> {
    let (model, source) = catalog::by_id(id)
        .ok_or_else(|| Error::Failed(format!("There is no speech model “{id}”.")))?;
    let request = Request {
        url: format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            source.repo, source.revision, source.file
        ),
        bytes: model.bytes,
        sha256: source.sha256,
        dir,
        file: source.file,
        stall: Duration::from_secs(30),
        pause: Duration::from_secs(1),
    };
    fetch(&request, step)
}

fn fetch(request: &Request, step: Step) -> Result<PathBuf, Error> {
    std::fs::create_dir_all(request.dir).map_err(disk)?;
    let done = request.dir.join(request.file);
    if done.metadata().is_ok_and(|m| m.len() == request.bytes) {
        let mut hash = Sha256::new();
        read_into(
            &mut hash,
            &mut File::open(&done).map_err(disk)?,
            request.bytes,
            &mut *step,
        )?;
        if hex(hash) == request.sha256 {
            return Ok(done);
        }
    }

    let part = request.dir.join(format!("{}.part", request.file));
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&part)
        .map_err(disk)?;
    if let Err(std::fs::TryLockError::WouldBlock) = file.try_lock() {
        return Err(Error::Failed(
            "This speech model is already being downloaded.".into(),
        ));
    }
    let outcome = fill(request, &mut file, step);
    drop(file);
    match outcome {
        Ok(()) => {
            std::fs::rename(&part, &done).map_err(|e| {
                let _ = std::fs::remove_file(&part);
                disk(e)
            })?;
            Ok(done)
        }
        Err((error, keep)) => {
            if !keep || part.metadata().is_ok_and(|m| m.len() == 0) {
                let _ = std::fs::remove_file(&part);
            }
            Err(error)
        }
    }
}

/// What went wrong, and whether what has arrived so far is worth keeping.
type Setback = (Error, bool);

fn fill(request: &Request, file: &mut File, step: Step) -> Result<(), Setback> {
    let lost = |e: std::io::Error| (disk(e), false);
    let mut hash = Sha256::new();
    let mut have = file.metadata().map_err(lost)?.len();
    if have > request.bytes {
        have = 0;
        file.set_len(0).map_err(lost)?;
    }
    read_into(&mut hash, file, have, &mut *step).map_err(|e| (e, false))?;

    if let Ok(free) = fs4::available_space(request.dir)
        && free < request.bytes - have + SPARE
    {
        let text = format!(
            "There is not enough room on the disk: the speech model needs {} MB and {} MB are free. Make some room and try again.",
            (request.bytes - have + SPARE).div_ceil(1_000_000),
            free / 1_000_000
        );
        return Err((Error::Failed(text), true));
    }

    let mut best = have;
    let mut tries = 0;
    while have < request.bytes {
        match receive(request, file, &mut hash, &mut have, &mut *step)? {
            None => {}
            Some(trouble) => {
                tries = if have > best { 1 } else { tries + 1 };
                best = best.max(have);
                if tries >= TRIES {
                    return Err((Error::Failed(trouble), true));
                }
                let again = Instant::now() + request.pause;
                while Instant::now() < again {
                    if !step(share(have, request.bytes)) {
                        return Err((Error::Cancelled, false));
                    }
                    std::thread::sleep(TICK.min(request.pause));
                }
            }
        }
    }
    if hex(hash) != request.sha256 {
        return Err((
            Error::Failed("The speech model was damaged on the way. Try again.".into()),
            false,
        ));
    }
    file.flush().map_err(lost)
}

enum News {
    /// The server begins to send, from this byte.
    From(u64),
    Data(Vec<u8>),
    End,
    /// Worth another try.
    Trouble(String),
    /// Not worth another try.
    Refused(String),
}

/// Takes what one connection brings. Returns why it ended early, if trying again may help.
fn receive(
    request: &Request,
    file: &mut File,
    hash: &mut Sha256,
    have: &mut u64,
    step: Step,
) -> Result<Option<String>, Setback> {
    let lost = |e: std::io::Error| (disk(e), false);
    let (send, news) = sync_channel(8);
    let (url, from, stall) = (request.url.clone(), *have, request.stall);
    std::thread::spawn(move || {
        let last = connect(&url, from, stall, &send).unwrap_or_else(|end| end);
        let _ = send.send(last);
    });
    let mut heard = Instant::now();
    let mut asked = Instant::now();
    loop {
        let next = wait(&news, TICK);
        if asked.elapsed() >= TICK || next.is_none() {
            asked = Instant::now();
            if !step(share(*have, request.bytes)) {
                return Err((Error::Cancelled, false));
            }
        }
        match next {
            // The thread has time limits of its own; this one covers what they leave out.
            None if heard.elapsed() > request.stall * 2 => return Ok(Some(offline("no answer"))),
            None => continue,
            Some(News::From(start)) => {
                if start != *have {
                    *have = 0;
                    *hash = Sha256::new();
                    file.set_len(0).map_err(lost)?;
                }
                file.seek(SeekFrom::Start(*have)).map_err(lost)?;
            }
            Some(News::Data(data)) => {
                if *have + data.len() as u64 > request.bytes {
                    return Err((Error::Failed(WRONG.into()), false));
                }
                file.write_all(&data).map_err(lost)?;
                hash.update(&data);
                *have += data.len() as u64;
            }
            Some(News::End) if *have == request.bytes => {
                step(1.0);
                return Ok(None);
            }
            Some(News::End) => return Ok(Some(offline("the connection was lost"))),
            Some(News::Trouble(text)) => return Ok(Some(text)),
            Some(News::Refused(text)) => return Err((Error::Failed(text), false)),
        }
        heard = Instant::now();
    }
}

const WRONG: &str = "The server sent something other than the speech model. Try again later.";

fn wait(news: &Receiver<News>, time: Duration) -> Option<News> {
    match news.recv_timeout(time) {
        Ok(news) => Some(news),
        Err(RecvTimeoutError::Timeout) => None,
        Err(RecvTimeoutError::Disconnected) => {
            Some(News::Trouble(offline("the connection was lost")))
        }
    }
}

/// Runs on the network thread. Ends early when nobody listens any more.
fn connect(url: &str, from: u64, stall: Duration, send: &SyncSender<News>) -> Result<News, News> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .https_only(url.starts_with("https:"))
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .user_agent("stopenmotion")
            .timeout_resolve(Some(stall))
            .timeout_connect(Some(stall))
            .timeout_recv_response(Some(stall))
            .timeout_per_read(Some(stall))
            .build(),
    );
    let mut get = agent.get(url);
    if from > 0 {
        get = get.header("Range", format!("bytes={from}-"));
    }
    let response = get.call().map_err(|e| match e {
        ureq::Error::StatusCode(code @ (408 | 429 | 500..)) => {
            News::Trouble(format!("huggingface.co cannot deliver the speech model just now (error {code}). Try again later."))
        }
        ureq::Error::StatusCode(code) => {
            News::Refused(format!("huggingface.co no longer offers this speech model (error {code}). Choose another one."))
        }
        other => News::Trouble(offline(&other.to_string())),
    })?;
    let start = match response.status().as_u16() {
        206 => {
            let range = response
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok());
            let start =
                range.and_then(|v| v.strip_prefix("bytes ")?.split('-').next()?.parse().ok());
            start
                .filter(|s| *s == from)
                .ok_or_else(|| News::Refused(WRONG.into()))?
        }
        _ => 0,
    };
    let gone = |_| News::End;
    send.send(News::From(start)).map_err(gone)?;
    let mut body = response.into_body().into_reader();
    loop {
        let mut data = vec![0; 1 << 17];
        match body.read(&mut data) {
            Ok(0) => return Ok(News::End),
            Ok(n) => {
                data.truncate(n);
                send.send(News::Data(data)).map_err(gone)?;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(News::Trouble(offline(&e.to_string()))),
        }
    }
}

/// Hashes the next `bytes` of `file`, asking now and then whether to go on.
pub fn read_into(hash: &mut Sha256, file: &mut File, bytes: u64, step: Step) -> Result<(), Error> {
    let mut buffer = vec![0; 1 << 20];
    let mut left = bytes;
    let mut asked = Instant::now();
    while left > 0 {
        let want = buffer.len().min(left as usize);
        let n = file.read(&mut buffer[..want]).map_err(disk)?;
        if n == 0 {
            return Err(disk(ErrorKind::UnexpectedEof.into()));
        }
        hash.update(&buffer[..n]);
        left -= n as u64;
        if asked.elapsed() >= TICK {
            asked = Instant::now();
            if !step(0.0) {
                return Err(Error::Cancelled);
            }
        }
    }
    Ok(())
}

pub fn hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn share(have: u64, bytes: u64) -> f32 {
    (have as f64 / bytes as f64) as f32
}

fn offline(why: &str) -> String {
    format!(
        "huggingface.co could not be reached. Check the internet connection and try again. ({why})"
    )
}

fn disk(e: std::io::Error) -> Error {
    Error::Failed(match e.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            "The disk is full. Make some room and download the speech model again.".into()
        }
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
            format!("The folder for speech models cannot be written to. ({e})")
        }
        _ => format!("The speech model could not be saved or read. ({e})"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    fn content() -> Vec<u8> {
        (0..3_000_000u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8)
            .collect()
    }

    fn sha(data: &[u8]) -> String {
        hex(Sha256::new_with_prefix(data))
    }

    /// Serves each connection with `answer`, given its number and the byte its Range asks for.
    /// Returns the address, and a list of those bytes.
    fn serve(
        answer: impl Fn(usize, u64, &mut TcpStream) + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<u64>>>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", server.local_addr().unwrap());
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let log = ranges.clone();
        std::thread::spawn(move || {
            for (number, stream) in server.incoming().enumerate() {
                let mut stream = stream.unwrap();
                let mut from = 0;
                for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                    let line = line.unwrap().to_lowercase();
                    if let Some(range) = line.strip_prefix("range: bytes=") {
                        from = range.trim_end_matches('-').parse().unwrap();
                    }
                    if line.is_empty() {
                        break;
                    }
                }
                log.lock().unwrap().push(from);
                answer(number, from, &mut stream);
            }
        });
        (url, ranges)
    }

    fn send(stream: &mut TcpStream, from: u64, all: &[u8], end: usize) {
        let head = match from {
            0 => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", all.len()),
            _ => format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\n\r\n",
                all.len() as u64 - from,
                all.len() - 1,
                all.len()
            ),
        };
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&all[from as usize..end]);
    }

    fn request<'a>(url: &str, dir: &'a Path, sha256: &'a str) -> Request<'a> {
        Request {
            url: url.into(),
            bytes: content().len() as u64,
            sha256,
            dir,
            file: "model.gguf",
            stall: Duration::from_millis(600),
            pause: Duration::from_millis(10),
        }
    }

    fn files(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn failed(outcome: Result<PathBuf, Error>) -> String {
        match outcome {
            Err(Error::Failed(text)) => text,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn downloads_checks_and_names_the_file() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("new/folder");
        let (url, log) = serve(|_, from, s| send(s, from, &content(), content().len()));
        let hash = sha(&content());
        let mut seen = vec![];
        let path = fetch(&request(&url, &dir, &hash), &mut |p| {
            seen.push(p);
            true
        });
        assert_eq!(path, Ok(dir.join("model.gguf")));
        assert_eq!(std::fs::read(dir.join("model.gguf")).unwrap(), content());
        assert_eq!(files(&dir), ["model.gguf"]);
        assert!(seen.is_sorted() && seen.last() == Some(&1.0), "{seen:?}");

        // A second time there is nothing to fetch, unless the file is damaged.
        fetch(&request(&url, &dir, &hash), &mut |_| true).unwrap();
        assert_eq!(log.lock().unwrap().len(), 1);
        std::fs::write(dir.join("model.gguf"), vec![0; content().len()]).unwrap();
        fetch(&request(&url, &dir, &hash), &mut |_| true).unwrap();
        assert_eq!(std::fs::read(dir.join("model.gguf")).unwrap(), content());
    }

    #[test]
    fn a_wrong_hash_leaves_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let (url, _) = serve(|_, from, s| send(s, from, &content(), content().len()));
        let text = failed(fetch(
            &request(&url, temp.path(), &sha(b"other")),
            &mut |_| true,
        ));
        assert!(text.contains("damaged"), "{text}");
        assert!(files(temp.path()).is_empty());
    }

    #[test]
    fn more_than_the_model_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let (url, _) = serve(|_, from, s| {
            let more = [content(), vec![1; 10]].concat();
            send(s, from, &more, more.len());
        });
        failed(fetch(
            &request(&url, temp.path(), &sha(&content())),
            &mut |_| true,
        ));
        assert!(files(temp.path()).is_empty());
    }

    #[test]
    fn cancelling_leaves_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let (url, _) = serve(|_, from, s| {
            send(s, from, &content(), 1_000_000);
            std::thread::sleep(Duration::from_secs(5));
        });
        let outcome = fetch(&request(&url, temp.path(), &sha(&content())), &mut |p| {
            p < 0.3
        });
        assert_eq!(outcome, Err(Error::Cancelled));
        assert!(files(temp.path()).is_empty());
    }

    #[test]
    fn cancels_at_once_while_the_server_says_nothing() {
        // Far less than the server takes, and enough for a slow computer to wake up.
        const PROMPT: Duration = Duration::from_secs(1);
        for bytes in [None, Some(1000)] {
            let temp = tempfile::tempdir().unwrap();
            let (url, _) = serve(move |_, from, s| {
                if let Some(bytes) = bytes {
                    send(s, from, &content(), bytes);
                }
                std::thread::sleep(Duration::from_secs(5));
            });
            let hash = sha(&content());
            let slow = Request {
                stall: Duration::from_secs(5),
                ..request(&url, temp.path(), &hash)
            };
            let start = Instant::now();
            let mut asked = Instant::now();
            let mut longest = Duration::ZERO;
            let outcome = fetch(&slow, &mut |_| {
                longest = longest.max(asked.elapsed());
                asked = Instant::now();
                start.elapsed() < Duration::from_millis(400)
            });
            assert_eq!(outcome, Err(Error::Cancelled));
            assert!(
                asked.elapsed() < PROMPT,
                "{:?}",
                asked.elapsed()
            );
            assert!(longest < PROMPT, "{longest:?}");
            assert!(files(temp.path()).is_empty());
        }
    }

    #[test]
    fn a_missing_model_is_not_asked_for_again() {
        let temp = tempfile::tempdir().unwrap();
        let (url, log) = serve(|_, _, s| {
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        });
        let text = failed(fetch(&request(&url, temp.path(), "0"), &mut |_| true));
        assert!(text.contains("404"), "{text}");
        assert_eq!(log.lock().unwrap().len(), 1);
        assert!(files(temp.path()).is_empty());
    }

    #[test]
    fn a_stalled_connection_is_replaced_and_the_download_goes_on() {
        let temp = tempfile::tempdir().unwrap();
        let (url, log) = serve(|number, from, s| match number {
            0 => {
                send(s, from, &content(), 1_000_000);
                let held = s.try_clone().unwrap();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(5));
                    drop(held);
                });
            }
            1 => send(s, from, &content(), 2_000_000),
            _ => send(s, from, &content(), content().len()),
        });
        fetch(&request(&url, temp.path(), &sha(&content())), &mut |_| true).unwrap();
        assert_eq!(
            std::fs::read(temp.path().join("model.gguf")).unwrap(),
            content()
        );
        assert_eq!(*log.lock().unwrap(), [0, 1_000_000, 2_000_000]);
    }

    #[test]
    fn a_later_call_goes_on_where_a_lost_connection_ended() {
        let temp = tempfile::tempdir().unwrap();
        let hash = sha(&content());
        let (url, _) = serve(|number, from, s| {
            if number == 0 {
                send(s, from, &content(), 1_000_000);
            }
        });
        let text = failed(fetch(&request(&url, temp.path(), &hash), &mut |_| true));
        assert!(text.contains("internet"), "{text}");
        assert_eq!(files(temp.path()), ["model.gguf.part"]);

        let (url, log) = serve(|_, from, s| send(s, from, &content(), content().len()));
        fetch(&request(&url, temp.path(), &hash), &mut |_| true).unwrap();
        assert_eq!(*log.lock().unwrap(), [1_000_000]);
        assert_eq!(
            std::fs::read(temp.path().join("model.gguf")).unwrap(),
            content()
        );
        assert_eq!(files(temp.path()), ["model.gguf"]);
    }

    #[test]
    fn a_server_that_cannot_continue_starts_over() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("model.gguf.part"), &content()[..500_000]).unwrap();
        let (url, _) = serve(|_, _, s| send(s, 0, &content(), content().len()));
        fetch(&request(&url, temp.path(), &sha(&content())), &mut |_| true).unwrap();
        assert_eq!(
            std::fs::read(temp.path().join("model.gguf")).unwrap(),
            content()
        );
    }

    #[test]
    fn offline_says_so_and_leaves_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let closed = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let text = failed(fetch(
            &request(&format!("http://{closed}/x"), temp.path(), "0"),
            &mut |_| true,
        ));
        assert!(text.contains("internet"), "{text}");
        assert!(files(temp.path()).is_empty());
    }

    #[test]
    fn two_downloads_of_one_model_do_not_mix() {
        let temp = tempfile::tempdir().unwrap();
        let other = File::create(temp.path().join("model.gguf.part")).unwrap();
        other.lock().unwrap();
        let text = failed(fetch(
            &request("http://127.0.0.1:1/", temp.path(), "0"),
            &mut |_| true,
        ));
        assert!(text.contains("already"), "{text}");
        assert_eq!(files(temp.path()), ["model.gguf.part"]);
    }

    #[test]
    fn a_model_too_big_for_the_disk_is_refused_before_it_starts() {
        let temp = tempfile::tempdir().unwrap();
        let huge = Request {
            bytes: 1 << 60,
            ..request("http://127.0.0.1:1/", temp.path(), "0")
        };
        let text = failed(fetch(&huge, &mut |_| true));
        assert!(text.contains("room"), "{text}");
        assert!(files(temp.path()).is_empty());
    }

    #[test]
    fn an_unknown_model_cannot_be_downloaded() {
        failed(crate::download(
            "whisper-9",
            Path::new("/nowhere"),
            &mut |_| true,
        ));
    }
}
