//! What several tests need.

use std::net::{Ipv4Addr, TcpStream};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::net::{SETUP, Setup};
use crate::{Invitation, Listener, News, Phone, Phones, Photo, Wake, Watch};

/// On this computer only. The firewall of macOS keeps others away from programs it does not know,
/// and even this computer, if it takes the address in the network.
pub const LOOPBACK: Setup = Setup {
    addresses: || vec![Ipv4Addr::LOCALHOST.into()],
    cut_off: |_| false,
    ..SETUP
};

pub fn no_wake() -> Wake {
    Arc::new(|| {})
}

/// Waits until `check` gives something.
#[track_caller]
pub fn until<T>(what: &str, seconds: u64, mut check: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(found) = check() {
            return found;
        }
        assert!(Instant::now() < end, "not within {seconds} s: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The address of the page, as soon as there is one.
#[track_caller]
pub fn address(phones: &Phones) -> String {
    until("an address", 10, || match phones.invitation() {
        Invitation::Ready { url, .. } => Some(url),
        _ => None,
    })
}

#[track_caller]
pub fn connected(phones: &Phones, count: usize, seconds: u64) -> Vec<Phone> {
    until(&format!("{count} phones"), seconds, || {
        Some(phones.phones()).filter(|p| p.len() == count)
    })
}

/// Notes everything that a listener hears.
#[derive(Clone, Default)]
pub struct Heard(Arc<Mutex<Notes>>);

#[derive(Default)]
struct Notes {
    pictures: usize,
    last: Vec<u8>,
    at: Option<std::time::SystemTime>,
    failures: Vec<String>,
}

impl Heard {
    pub fn listener(&self) -> Listener {
        let notes = self.0.clone();
        Arc::new(move |news| {
            let mut notes = notes.lock().unwrap();
            match news {
                News::Picture(jpeg) => {
                    notes.pictures += 1;
                    notes.last = jpeg;
                    notes.at = Some(std::time::SystemTime::now());
                }
                News::Failed(why) => notes.failures.push(why),
            }
        })
    }
    pub fn pictures(&self) -> usize {
        self.0.lock().unwrap().pictures
    }
    pub fn last(&self) -> Vec<u8> {
        self.0.lock().unwrap().last.clone()
    }
    /// How old the last picture was when it came.
    pub fn delay(&self) -> i64 {
        let (jpeg, at) = {
            let notes = self.0.lock().unwrap();
            (notes.last.clone(), notes.at.unwrap())
        };
        unpack(&jpeg).age_at(at)
    }
    pub fn failures(&self) -> Vec<String> {
        self.0.lock().unwrap().failures.clone()
    }
    #[track_caller]
    pub fn more(&self, seconds: u64) {
        let before = self.pictures();
        until("more pictures", seconds, || (self.pictures() > before + 2).then_some(()));
    }
}

pub fn take(watch: &Watch) -> Receiver<Result<Photo, String>> {
    let (send, taken) = channel();
    watch.take(Box::new(move |result| {
        let _ = send.send(result);
    }));
    taken
}

/// A picture unpacked to RGB.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

#[track_caller]
pub fn unpack(jpeg: &[u8]) -> Picture {
    let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(jpeg));
    let rgb = decoder.decode().expect("a JPEG");
    let (width, height) = decoder.dimensions().expect("a size");
    assert_eq!(rgb.len(), width * height * 3);
    Picture { width, height, rgb }
}

impl Picture {
    /// The mean colour around a place given in parts of the width and height.
    pub fn colour(&self, x: f64, y: f64) -> [u8; 3] {
        let (cx, cy) = ((x * self.width as f64) as usize, (y * self.height as f64) as usize);
        let mut sum = [0_usize; 3];
        let mut count = 0;
        for y in cy.saturating_sub(2)..(cy + 3).min(self.height) {
            for x in cx.saturating_sub(2)..(cx + 3).min(self.width) {
                let at = (y * self.width + x) * 3;
                for (sum, value) in sum.iter_mut().zip(&self.rgb[at..at + 3]) {
                    *sum += usize::from(*value);
                }
                count += 1;
            }
        }
        sum.map(|s| (s / count) as u8)
    }

    /// The colours of `fake_camera.js` in the corners, clockwise from the top left.
    pub fn corners(&self) -> String {
        let places = [(0.05, 0.05), (0.95, 0.05), (0.95, 0.95), (0.05, 0.95)];
        let name = |(x, y)| match self.colour(x, y) {
            [200..=255, 0..60, 0..60] => 'R',
            [0..60, 200..=255, 0..60] => 'G',
            [0..60, 0..60, 200..=255] => 'B',
            [200..=255, 200..=255, 200..=255] => 'W',
            [0..20, 0..20, 0..20] => '-',
            _ => '?',
        };
        places.map(name).iter().collect()
    }

    /// How old the picture of `fake_camera.js` was at a time, in milliseconds.
    pub fn age_at(&self, time: std::time::SystemTime) -> i64 {
        let mut shown = 0;
        for bit in 0..24 {
            let [_, green, _] = self.colour(0.2125 + f64::from(bit) * 0.025, 0.5);
            shown |= i64::from(green > 127) << bit;
        }
        let time = time.duration_since(std::time::UNIX_EPOCH);
        // A little below zero is possible, as one clock may be read before the other.
        (time.unwrap().as_millis() as i64 - shown + 1000).rem_euclid(1 << 24) - 1000
    }
}

/// A script that behaves as cloudflared. Notes each start, with its process number and what it
/// was told, in `started` next to it.
#[cfg(unix)]
pub struct FakeCloudflared {
    pub folder: std::path::PathBuf,
}

#[cfg(unix)]
impl FakeCloudflared {
    /// `then` is what it does after noting its start; `$n` is the how manieth start it is.
    pub fn new(name: &str, then: &str) -> FakeCloudflared {
        use std::os::unix::fs::PermissionsExt;
        let id = std::process::id();
        let folder = std::env::temp_dir().join(format!("stopenmotion-phone-{name}-{id}"));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let fake = FakeCloudflared { folder };
        let script = format!(
            "#!/bin/bash\ncd '{}'\necho \"$$ $*\" >> started\nn=$(wc -l < started | tr -d ' ')\n{HELPERS}{then}\n",
            fake.folder.display()
        );
        std::fs::write(fake.program(), script).unwrap();
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(fake.program(), mode).unwrap();
        fake
    }

    pub fn program(&self) -> std::path::PathBuf {
        self.folder.join("cloudflared")
    }

    /// Process number and arguments of each start.
    pub fn starts(&self) -> Vec<(u32, String)> {
        let started = std::fs::read_to_string(self.folder.join("started")).unwrap_or_default();
        let lines = started.lines().filter_map(|line| line.split_once(' '));
        lines.map(|(pid, rest)| (pid.parse().unwrap(), rest.to_owned())).collect()
    }

    /// The port that the last start was told.
    pub fn port(&self) -> u16 {
        let (_, arguments) = self.starts().pop().expect("a start");
        let (_, rest) = arguments.split_once("http://127.0.0.1:").expect("a port");
        rest.split(' ').next().unwrap().parse().unwrap()
    }
}

#[cfg(unix)]
impl Drop for FakeCloudflared {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// What the real one prints.
#[cfg(unix)]
const HELPERS: &str = r#"
now() { date -u +%Y-%m-%dT%H:%M:%SZ; }
address() {
    echo "$(now) INF Thank you for trying Cloudflare Tunnel. Doing so, without a Cloudflare account, is a quick way to experiment. See https://developers.cloudflare.com/cloudflare-one/connections/connect-apps" >&2
    echo "$(now) INF Requesting new quick Tunnel on trycloudflare.com..." >&2
    echo "$(now) INF +--------------------------------------------------------------------------------------------+" >&2
    echo "$(now) INF |  Your quick Tunnel has been created! Visit it at (it may take some time to be reachable):  |" >&2
    echo "$(now) INF |  https://$1.trycloudflare.com                                          |" >&2
    echo "$(now) INF +--------------------------------------------------------------------------------------------+" >&2
}
registered() {
    echo "$(now) INF Registered tunnel connection connIndex=0 connection=0c8a event=0 ip=198.41.200.13 location=fra08 protocol=quic" >&2
}
stay() { while :; do sleep 0.2; done; }
"#;

#[cfg(unix)]
pub fn is_running(pid: u32) -> bool {
    let ps = std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output();
    let state = String::from_utf8(ps.unwrap().stdout).unwrap();
    !state.trim().is_empty() && !state.starts_with('Z')
}

/// Something that has the size and looks of a JPEG, with this much in it.
pub fn jpeg(width: u16, height: u16, length: usize) -> Vec<u8> {
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2];
    jpeg.extend([0xff, 0xc0, 0, 17, 8]);
    jpeg.extend(height.to_be_bytes());
    jpeg.extend(width.to_be_bytes());
    jpeg.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    jpeg.extend([0xff, 0xda, 0, 2]);
    jpeg.extend((0..length).map(|i| (i % 251) as u8));
    jpeg.extend([0xff, 0xd9]);
    jpeg
}

type Secured = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

/// What the user does when the browser warns.
pub fn accept_any_certificate(name: &str, stream: TcpStream) -> Secured {
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{DigitallySignedStruct, Error, SignatureScheme};

    #[derive(Debug)]
    struct Any(rustls::crypto::CryptoProvider);
    impl ServerCertVerifier for Any {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> Result<ServerCertVerified, Error> {
            Ok(ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, Error> {
            let all = &self.0.signature_verification_algorithms;
            rustls::crypto::verify_tls12_signature(message, cert, dss, all)
        }
        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, Error> {
            let all = &self.0.signature_verification_algorithms;
            rustls::crypto::verify_tls13_signature(message, cert, dss, all)
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider.clone()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Any(provider)))
        .with_no_client_auth();
    let name = ServerName::try_from(name.to_owned()).unwrap();
    let connection = rustls::ClientConnection::new(Arc::new(config), name).unwrap();
    rustls::StreamOwned::new(connection, stream)
}
