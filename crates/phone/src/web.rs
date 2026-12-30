//! The web server for the page on the phone. Knows only what it needs: one request per
//! connection, three files, one place to connect.
//!
//! Without the secret in the address there is nothing to see here but "not found".

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::json;

use crate::wire::{Hello, MAX_HELLO};

/// For everything that one connection does. Also the longest that a slow or bad visitor can keep
/// one of the places.
const TIME: Duration = Duration::from_secs(12);
const PLACES: usize = 48;
/// For one address, so that a single device cannot keep the others out. A browser takes six.
const PLACES_EACH: usize = 12;
const MAX_HEAD: usize = 16 << 10;

const HTML: &str = include_str!("page/index.html");
const CSS: &str = include_str!("page/page.css");
const JS: &str = include_str!("page/page.js");

/// Why a phone cannot connect. The page has the words for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Too many phones.
    Full,
    /// This computer is in no network.
    NoNetwork,
    /// What the phone sent makes no sense.
    Nonsense,
    /// The app is closing or too busy.
    Away,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Welcome {
    /// The WebRTC answer.
    pub answer: String,
    /// What was wrong with the last connection, if this is known.
    pub hint: Option<&'static str>,
}

type Connect = Box<dyn Fn(Hello) -> Result<Welcome, Refusal> + Send + Sync>;

pub struct Site {
    token: String,
    connect: Connect,
    busy: AtomicUsize,
    /// How many of them each address has.
    from: Mutex<HashMap<IpAddr, usize>>,
}

/// How the visitors of a listener come.
#[derive(Clone)]
pub enum Door {
    /// Through the tunnel, which has done the encryption.
    Tunnel,
    Lan(Arc<ServerConfig>),
}

impl Site {
    pub fn new(token: String, connect: Connect) -> Site {
        Site {
            token,
            connect,
            busy: AtomicUsize::new(0),
            from: Mutex::default(),
        }
    }

    /// The path of the page.
    pub fn path(&self) -> String {
        format!("/{}/", self.token)
    }

    /// Serves one visitor on a thread of its own. Too many at once are turned away.
    pub fn welcome(self: &Arc<Site>, stream: TcpStream, door: Door) {
        // Through the tunnel, all come from this computer.
        let from = matches!(door, Door::Lan(_)).then(|| stream.peer_addr().ok()).flatten().map(|a| a.ip());
        let place = Place(self.clone(), from);
        let many = from.is_some_and(|ip| {
            let mut from = self.from.lock().unwrap_or_else(|e| e.into_inner());
            let count = from.entry(ip).or_default();
            *count += 1;
            *count > PLACES_EACH
        });
        if self.busy.fetch_add(1, Ordering::Relaxed) >= PLACES || many {
            return;
        }
        // If there is no thread, the visitor finds the connection closed and tries again.
        let _ = std::thread::Builder::new()
            .name("phone page".into())
            .spawn(move || {
                let _ = place.0.serve(stream, door);
            });
    }

    fn serve(&self, stream: TcpStream, door: Door) -> io::Result<()> {
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let timed = Timed {
            stream,
            until: Instant::now() + TIME,
        };
        match door {
            Door::Tunnel => {
                let mut stream = timed;
                self.talk(&mut stream, true)?;
                stream.finish()
            }
            Door::Lan(config) => {
                let connection = ServerConnection::new(config).map_err(io::Error::other)?;
                let mut stream = StreamOwned::new(connection, timed);
                self.talk(&mut stream, false)?;
                stream.conn.send_close_notify();
                stream.flush()?;
                stream.sock.finish()
            }
        }
    }

    fn talk(&self, stream: &mut (impl Read + Write), tunnel: bool) -> io::Result<()> {
        let reply = match Request::read(stream, |method, path| self.find(method, path)) {
            Ok((Page::Connect, body)) => self.connect(&body),
            Ok((Page::File(kind, text), _)) => Reply {
                status: "200 OK",
                kind,
                body: text.into(),
            },
            Ok((Page::Slash, _)) => Reply::text("308 Permanent Redirect", ""),
            Err(Bad::Status(status)) => Reply::text(status, "There is nothing here.\n"),
            Err(Bad::Io(error)) => return Err(error),
        };
        stream.write_all(self.head(&reply, tunnel).as_bytes())?;
        stream.write_all(reply.body.as_bytes())?;
        stream.flush()
    }

    fn find(&self, method: &str, path: &str) -> Option<Page> {
        let path = path.split('?').next()?.strip_prefix('/')?;
        let (token, name) = match path.split_once('/') {
            Some((token, name)) => (token, Some(name)),
            None => (path, None),
        };
        if !same(token.as_bytes(), self.token.as_bytes()) {
            return None;
        }
        Some(match (method, name) {
            ("GET", None) => Page::Slash,
            ("GET", Some("")) => Page::File("text/html", HTML),
            ("GET", Some("page.css")) => Page::File("text/css", CSS),
            ("GET", Some("page.js")) => Page::File("text/javascript", JS),
            ("POST", Some("connect")) => Page::Connect,
            _ => return None,
        })
    }

    fn connect(&self, body: &[u8]) -> Reply {
        let result = Hello::read(body)
            .map_err(|_| Refusal::Nonsense)
            .and_then(|hello| (self.connect)(hello));
        let (status, body) = match result {
            Ok(welcome) => (
                "200 OK",
                json!({ "answer": welcome.answer, "hint": welcome.hint }),
            ),
            Err(Refusal::Full) => ("429 Too Many Requests", json!({ "error": "full" })),
            Err(Refusal::NoNetwork) => ("503 Service Unavailable", json!({ "error": "network" })),
            Err(Refusal::Nonsense) => ("400 Bad Request", json!({ "error": "nonsense" })),
            Err(Refusal::Away) => ("503 Service Unavailable", json!({ "error": "away" })),
        };
        Reply {
            status,
            kind: "application/json",
            body: body.to_string(),
        }
    }

    fn head(&self, reply: &Reply, tunnel: bool) -> String {
        // When cloudflared is started again, the address changes, and a page that is still open
        // has to connect through the new one.
        let elsewhere = if tunnel { " https://*.trycloudflare.com" } else { "" };
        let mut head = format!(
            "HTTP/1.1 {}\r\n\
             Content-Type: {}; charset=utf-8\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\
             Cache-Control: no-store, no-transform\r\n\
             Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; \
             img-src data:; connect-src 'self'{elsewhere}; base-uri 'none'; form-action 'none'; \
             frame-ancestors 'none'\r\n\
             Permissions-Policy: camera=(self), microphone=(), geolocation=()\r\n\
             Referrer-Policy: no-referrer\r\n\
             X-Content-Type-Options: nosniff\r\n\
             X-Robots-Tag: noindex\r\n",
            reply.status,
            reply.kind,
            reply.body.len(),
        );
        if reply.status.starts_with("308") {
            head += &format!("Location: {}\r\n", self.path());
        }
        if tunnel && reply.kind == "application/json" {
            // Harmless, as whoever asks has to know the secret.
            head += "Access-Control-Allow-Origin: *\r\n";
        }
        head + "\r\n"
    }
}

/// Counts a visitor until it goes.
struct Place(Arc<Site>, Option<IpAddr>);

impl Drop for Place {
    fn drop(&mut self) {
        self.0.busy.fetch_sub(1, Ordering::Relaxed);
        if let Some(ip) = self.1 {
            let mut from = self.0.from.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(count) = from.get_mut(&ip) {
                *count -= 1;
                if *count == 0 {
                    from.remove(&ip);
                }
            }
        }
    }
}

enum Page {
    File(&'static str, &'static str),
    /// The page without the slash at the end, which the files need.
    Slash,
    Connect,
}

struct Reply {
    status: &'static str,
    kind: &'static str,
    body: String,
}

impl Reply {
    fn text(status: &'static str, body: &str) -> Reply {
        Reply {
            status,
            kind: "text/plain",
            body: body.into(),
        }
    }
}

/// Compares in a time that does not depend on where the first difference is.
fn same(a: &[u8], b: &[u8]) -> bool {
    aws_lc_rs::constant_time::verify_slices_are_equal(a, b).is_ok()
}

enum Bad {
    Status(&'static str),
    Io(io::Error),
}

impl From<io::Error> for Bad {
    fn from(error: io::Error) -> Bad {
        Bad::Io(error)
    }
}

const BAD: Bad = Bad::Status("400 Bad Request");

struct Request;

impl Request {
    /// Reads the body only if `find` finds something and it needs one.
    fn read(
        stream: &mut impl Read,
        find: impl Fn(&str, &str) -> Option<Page>,
    ) -> Result<(Page, Vec<u8>), Bad> {
        let mut buffer = Vec::new();
        let end = loop {
            if let Some(end) = position(&buffer, b"\r\n\r\n") {
                break end;
            }
            if buffer.len() > MAX_HEAD {
                return Err(Bad::Status("431 Request Header Fields Too Large"));
            }
            more(stream, &mut buffer)?;
        };
        let head = str::from_utf8(&buffer[..end]).map_err(|_| BAD)?;
        let mut lines = head.split("\r\n");
        let mut words = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(path), Some(version), None) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            return Err(BAD);
        };
        if !version.starts_with("HTTP/1.") {
            return Err(BAD);
        }
        let page = find(method, path).ok_or(Bad::Status("404 Not Found"))?;
        if !matches!(page, Page::Connect) {
            return Ok((page, Vec::new()));
        }

        let mut length = None;
        let mut chunked = false;
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(BAD)?;
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                if length.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(BAD);
                }
                length = Some(value.parse::<usize>().map_err(|_| BAD)?);
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                if !value.eq_ignore_ascii_case("chunked") {
                    return Err(BAD);
                }
                chunked = true;
            }
        }
        let mut body = buffer.split_off(end + 4);
        match length {
            Some(_) if chunked => return Err(BAD),
            // A proxy may not know the length in advance.
            None if chunked => body = unchunk(stream, body)?,
            None => return Err(Bad::Status("411 Length Required")),
            Some(length) => {
                if length > MAX_HELLO {
                    return Err(Bad::Status("413 Content Too Large"));
                }
                while body.len() < length {
                    more(stream, &mut body)?;
                }
                body.truncate(length);
            }
        }
        Ok((page, body))
    }
}

/// Takes the lengths out of a body that comes in chunks.
fn unchunk(stream: &mut impl Read, mut raw: Vec<u8>) -> Result<Vec<u8>, Bad> {
    let mut body = Vec::new();
    let mut read = raw.len();
    loop {
        let line_end = loop {
            if let Some(end) = position(&raw, b"\r\n") {
                break end;
            }
            read += more(stream, &mut raw)?;
            if raw.len() > MAX_HEAD {
                return Err(BAD);
            }
        };
        let line = str::from_utf8(&raw[..line_end]).map_err(|_| BAD)?;
        let digits = line.split(';').next().unwrap_or_default().trim();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(BAD);
        }
        let length = usize::from_str_radix(digits, 16).map_err(|_| BAD)?;
        if length == 0 {
            return Ok(body);
        }
        if length > MAX_HELLO || body.len() + length > MAX_HELLO {
            return Err(Bad::Status("413 Content Too Large"));
        }
        let start = line_end + 2;
        while raw.len() < start + length + 2 {
            read += more(stream, &mut raw)?;
            // Tiny chunks are mostly packaging.
            if read > 8 * MAX_HELLO {
                return Err(BAD);
            }
        }
        body.extend_from_slice(&raw[start..start + length]);
        if raw[start + length..start + length + 2] != *b"\r\n" {
            return Err(BAD);
        }
        raw.drain(..start + length + 2);
    }
}

fn more(stream: &mut impl Read, buffer: &mut Vec<u8>) -> Result<usize, Bad> {
    let mut piece = [0; 4096];
    match stream.read(&mut piece)? {
        0 => Err(Bad::Io(io::ErrorKind::UnexpectedEof.into())),
        count => {
            buffer.extend_from_slice(&piece[..count]);
            Ok(count)
        }
    }
}

fn position(text: &[u8], what: &[u8]) -> Option<usize> {
    text.windows(what.len()).position(|part| part == what)
}

/// A connection that ends at a fixed time, no matter how the visitor drags it out.
struct Timed {
    stream: TcpStream,
    until: Instant,
}

impl Timed {
    fn left(&self) -> io::Result<Duration> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err(io::ErrorKind::TimedOut.into())
        } else {
            Ok(left)
        }
    }

    /// Closing while something is unread would take back what was sent. So reads a little more.
    fn finish(mut self) -> io::Result<()> {
        self.stream.shutdown(Shutdown::Write)?;
        self.until = self.until.min(Instant::now() + Duration::from_millis(500));
        let mut nothing = [0; 4096];
        while self.read(&mut nothing)? > 0 {}
        Ok(())
    }
}

impl Read for Timed {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.left()?))?;
        self.stream.read(buffer)
    }
}

impl Write for Timed {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.left()?))?;
        self.stream.write(buffer)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// A certificate that nobody has vouched for, which is why the browser warns.
pub fn own_certificate(ip: Ipv4Addr) -> Result<Arc<ServerConfig>, String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let mut params =
        rcgen::CertificateParams::new(vec![ip.to_string()]).map_err(|e| text(&e))?;
    let mut name = rcgen::DistinguishedName::new();
    name.push(rcgen::DnType::CommonName, "stopenmotion");
    params.distinguished_name = name;
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    // Apple's browsers accept at most 825 days. Starts early for phones with a wrong clock.
    let now = std::time::SystemTime::now();
    let day = Duration::from_secs(24 * 60 * 60);
    params.not_before = (now - 30 * day).into();
    params.not_after = (now + 365 * day).into();
    let key = rcgen::KeyPair::generate().map_err(|e| text(&e))?;
    let certificate = params.self_signed(&key).map_err(|e| text(&e))?;
    let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der()));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .and_then(|builder| {
            builder
                .with_no_client_auth()
                .with_single_cert(vec![certificate.der().clone()], key)
        })
        .map_err(|e| text(&e))?;
    Ok(Arc::new(config))
}

#[cfg(test)]
#[path = "web_tests.rs"]
mod tests;
