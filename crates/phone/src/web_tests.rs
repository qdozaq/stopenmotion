use std::net::{SocketAddr, TcpListener};
use std::sync::mpsc::channel;

use super::*;
use crate::testing::{accept_any_certificate, jpeg};

const TOKEN: &str = "abcdefghjkmnpqrstuvwxyz234";

struct Server {
    address: SocketAddr,
    site: Arc<Site>,
}

/// Answers every phone with its own name.
fn serve(door: Door) -> Server {
    let connect = |hello: Hello| match hello.name.as_str() {
        "full" => Err(Refusal::Full),
        name => Ok(Welcome { answer: name.into(), hint: Some("silent") }),
    };
    let site = Arc::new(Site::new(TOKEN.into(), Box::new(connect)));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let its = site.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            its.welcome(stream.unwrap(), door.clone());
        }
    });
    Server { address, site }
}

impl Server {
    /// What comes back for raw bytes. Empty if the connection is just closed.
    fn ask(&self, request: impl AsRef<[u8]>) -> String {
        let mut stream = TcpStream::connect(self.address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        // The server may have heard enough before all is written.
        let _ = stream.write_all(request.as_ref());
        let _ = stream.shutdown(Shutdown::Write);
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        String::from_utf8(answer).unwrap()
    }
    fn get(&self, path: &str) -> String {
        self.ask(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n"))
    }
    fn post(&self, headers: &str, body: &str) -> String {
        self.ask(format!("POST /{TOKEN}/connect HTTP/1.1\r\nHost: x\r\n{headers}\r\n{body}"))
    }
}

fn hello(name: &str) -> String {
    let id = "a".repeat(32);
    let offer = "v=0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n";
    json!({ "id": id, "page": id, "name": name, "offer": offer }).to_string()
}

fn status(answer: &str) -> &str {
    answer.split(' ').nth(1).unwrap_or("nothing")
}

#[test]
fn serves_the_page_to_those_who_know_the_secret() {
    let server = serve(Door::Tunnel);
    for (path, kind, content) in [
        ("", "text/html", HTML),
        ("page.css", "text/css", CSS),
        ("page.js", "text/javascript", JS),
    ] {
        let answer = server.get(&format!("/{TOKEN}/{path}"));
        assert_eq!(status(&answer), "200");
        assert!(answer.contains(&format!("Content-Type: {kind}; charset=utf-8\r\n")));
        assert!(answer.contains("Content-Security-Policy: default-src 'none';"));
        assert!(answer.contains("Referrer-Policy: no-referrer\r\n"));
        assert!(answer.ends_with(content));
        assert!(!answer.contains("Access-Control"));
    }
    let answer = server.get(&format!("/{TOKEN}"));
    assert_eq!(status(&answer), "308");
    assert!(answer.contains(&format!("Location: /{TOKEN}/\r\n")));
    assert_eq!(status(&server.get(&format!("/{TOKEN}/?from=somewhere"))), "200");
}

#[test]
fn tells_others_nothing() {
    let server = serve(Door::Tunnel);
    let nothing = server.get("/");
    assert_eq!(status(&nothing), "404");
    let almost = TOKEN.replace("234", "235");
    for path in [
        "/favicon.ico",
        "/page.js",
        "/connect",
        "//",
        "/../",
        "*",
        "http://x/",
        "/%00",
        &format!("/{}/", &TOKEN[1..]),
        &format!("/{almost}/"),
        &format!("/{TOKEN}x/"),
        &format!("/{TOKEN}/nothing"),
        &format!("/{TOKEN}/../Cargo.toml"),
        &format!("/{}/", TOKEN.to_uppercase()),
    ] {
        assert_eq!(server.get(path), nothing, "{path}");
    }
    for method in ["HEAD", "PUT", "OPTIONS", "DELETE", "post"] {
        let answer = server.ask(format!("{method} /{TOKEN}/connect HTTP/1.1\r\n\r\n"));
        assert_eq!(answer, nothing, "{method}");
    }
    assert!(!nothing.contains("stopenmotion"));
}

#[test]
fn connects_phones() {
    let server = serve(Door::Tunnel);
    let body = hello("Pixel 9");
    let expected = json!({ "answer": "Pixel 9", "hint": "silent" }).to_string();
    let answer = server.post(&format!("Content-Length: {}\r\n", body.len()), &body);
    assert_eq!(status(&answer), "200");
    assert!(answer.ends_with(&expected), "{answer}");
    // A page that is still open at the last address of the tunnel comes from elsewhere.
    assert!(answer.contains("Access-Control-Allow-Origin: *\r\n"));

    let (start, end) = body.split_at(20);
    let chunked = format!("{:x}\r\n{start}\r\n{:X};x=y\r\n{end}\r\n0\r\n\r\n", start.len(), end.len());
    let answer = server.post("transfer-encoding: chunked\r\n", &chunked);
    assert!(answer.ends_with(&expected), "{answer}");

    let full = hello("full");
    let answer = server.post(&format!("Content-Length: {}\r\n", full.len()), &full);
    assert_eq!(status(&answer), "429");
    assert!(answer.ends_with(r#"{"error":"full"}"#));
}

#[test]
fn refuses_bad_requests() {
    let server = serve(Door::Tunnel);
    let body = hello("x");
    let length = format!("Content-Length: {}\r\n", body.len());
    let headers = |text: &str| status(&server.post(text, &body)).to_owned();
    assert_eq!(headers(""), "411");
    assert_eq!(headers("Content-Length: 999999999\r\n"), "413");
    assert_eq!(headers("Content-Length: 99999999999999999999999\r\n"), "400");
    assert_eq!(headers("Content-Length: -5\r\n"), "400");
    assert_eq!(headers("Content-Length: +5\r\n"), "400");
    assert_eq!(headers(&format!("{length}{length}")), "400");
    assert_eq!(headers(&format!("{length}Transfer-Encoding: chunked\r\n")), "400");
    assert_eq!(headers("Transfer-Encoding: gzip, chunked\r\n"), "400");
    assert_eq!(headers("nonsense\r\n"), "400");

    let chunked = |body: &str| status(&server.post("Transfer-Encoding: chunked\r\n", body)).to_owned();
    assert_eq!(chunked("zz\r\n"), "400");
    assert_eq!(chunked("\r\n"), "400");
    assert_eq!(chunked("ffffffffffffffffffff\r\n"), "400");
    assert_eq!(chunked("fffffff\r\n"), "413");
    assert_eq!(chunked("-1\r\n"), "400");
    assert_eq!(chunked("2\r\nabXX0\r\n\r\n"), "400");
    assert_eq!(chunked(&"1\r\na\r\n".repeat(200_000)), "413");
    assert_eq!(chunked(&"x".repeat(100_000)), "400");

    let post = |body: &str| {
        let answer = server.post(&format!("Content-Length: {}\r\n", body.len()), body);
        status(&answer).to_owned()
    };
    for bad in ["", "{}", "null", "[[[[", r#"{"id":1}"#, "\u{0}\u{0}"] {
        assert_eq!(post(bad), "400", "{bad:?}");
    }

    let raw = |request: &[u8]| status(&server.ask(request)).to_owned();
    assert_eq!(raw(b""), "nothing");
    assert_eq!(raw(b"\r\n\r\n"), "400");
    assert_eq!(raw(b"GET / HTTP/2.0\r\n\r\n"), "400");
    assert_eq!(raw(b"GET  / HTTP/1.1\r\n\r\n"), "400");
    assert_eq!(raw(b"GET / HTTP/1.1 x\r\n\r\n"), "400");
    assert_eq!(raw(b"\xff\xfe\x00\r\n\r\n"), "400");
    assert_eq!(raw(&[b'a'; 100_000]), "431");
    assert_eq!(raw(&jpeg(10, 10, 50_000)), "431");
    // The server is still fine.
    assert_eq!(status(&server.get(&format!("/{TOKEN}/"))), "200");
}

/// Somebody who connects and then says little or nothing, many times over.
#[test]
fn slow_visitors_do_not_stay_forever_nor_take_all_memory() {
    let server = serve(Door::Tunnel);
    let mut slow: Vec<TcpStream> = (0..200)
        .map(|_| {
            let mut stream = TcpStream::connect(server.address).unwrap();
            let _ = stream.write_all(b"GET /");
            stream
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    assert!(server.site.busy.load(Ordering::Relaxed) <= PLACES);
    // Dripping does not buy time.
    let end = Instant::now() + TIME + Duration::from_secs(3);
    while server.site.busy.load(Ordering::Relaxed) > 0 {
        assert!(Instant::now() < end, "still there");
        for stream in &mut slow {
            let _ = stream.write_all(b"x");
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    assert_eq!(status(&server.get(&format!("/{TOKEN}/"))), "200");
}

#[test]
fn speaks_https_with_its_own_certificate() {
    let config = own_certificate(Ipv4Addr::LOCALHOST).unwrap();
    let server = serve(Door::Lan(config));
    let get = || {
        let stream = TcpStream::connect(server.address).unwrap();
        let mut stream = accept_any_certificate("127.0.0.1", stream);
        stream.write_all(format!("GET /{TOKEN}/ HTTP/1.1\r\n\r\n").as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    };
    let answer = get();
    assert_eq!(status(&answer), "200");
    assert!(answer.ends_with(HTML));
    // There is only one address, so nothing may be fetched from others.
    assert!(answer.contains("connect-src 'self';"));

    // Without encryption there is no answer that makes sense, and no harm.
    let (send, done) = channel();
    let address = server.address;
    std::thread::spawn(move || {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(format!("GET /{TOKEN}/ HTTP/1.1\r\n\r\n").as_bytes()).unwrap();
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        send.send(answer).unwrap();
    });
    let answer = done.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!String::from_utf8_lossy(&answer).contains("HTTP"));
    assert_eq!(status(&get()), "200");
}
