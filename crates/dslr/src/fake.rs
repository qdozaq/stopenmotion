//! Cameras for tests: a stand-in for libgphoto2 that misbehaves on demand, and what goes with it.

use std::ffi::{CString, c_char, c_int};
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::gphoto::Library;
use crate::holders::Holder;
use crate::session::{Pace, World};
use crate::usb::{self, Device};
use crate::{Camera, News, Photo};

/// Quick, so that the tests are.
pub const PACE: Pace = Pace {
    previous: Duration::from_secs(5),
    tries: 8,
    retry: Duration::from_millis(5),
    open_limit: Duration::from_secs(2),
    picture_limit: Duration::from_millis(300),
    photo_limit: Duration::from_millis(400),
    picture: Duration::from_millis(1),
    // The short trouble in a test is six pauses of `quiet`, which a slow computer makes much longer.
    patience: Duration::from_millis(800),
    reopen: Duration::from_secs(60),
    // Long enough for a few tries on a slow computer.
    busy: Duration::from_secs(1),
    second_file: Duration::from_millis(300),
    quiet: Duration::from_millis(10),
    look: Duration::from_millis(20),
};

/// How long tests wait for what should happen soon.
const SOON: Duration = Duration::from_secs(20);

struct Built {
    path: PathBuf,
    library: &'static Library,
    get: unsafe extern "C" fn(*const c_char, *const c_char) -> c_int,
    set: unsafe extern "C" fn(*const c_char, *const c_char, c_int),
}

fn built() -> &'static Built {
    static BUILT: OnceLock<Built> = OnceLock::new();
    BUILT.get_or_init(|| {
        let folder = std::env::temp_dir().join(format!("dslr-fake-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("libgphoto2-fake.dylib");
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/src/fake.c");
        let mut compiler = Command::new("cc");
        compiler.args(["-shared", "-fPIC", "-pthread", "-O1", source, "-o"]);
        assert!(compiler.arg(&path).status().unwrap().success());
        let library = Box::leak(Box::new(Library::load(&path).unwrap()));
        // SAFETY: the types are those in fake.c, and the library is never unloaded.
        unsafe {
            let raw = Box::leak(Box::new(libloading::Library::new(&path).unwrap()));
            Built {
                library,
                get: *raw.get(b"fake_get").unwrap(),
                set: *raw.get(b"fake_set").unwrap(),
                path,
            }
        }
    })
}

/// Where the stand-in for libgphoto2 is.
pub fn library_path() -> PathBuf {
    built().path.clone()
}

/// A camera with its own port, so that tests can run at the same time.
#[derive(Clone)]
pub struct Fake {
    pub device: Device,
    port: CString,
    pub pace: Pace,
}

impl Fake {
    pub fn new(vendor: u16, settings: &[(&str, i32)]) -> Fake {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let plugged = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let port = format!("fake:{plugged}");
        let fake = Fake {
            port: CString::new(port.as_str()).unwrap(),
            device: Device {
                vendor,
                product: 1,
                plugged,
                port,
                ..Device::default()
            },
            pace: PACE,
        };
        for (name, value) in settings {
            fake.set(name, *value);
        }
        fake
    }

    pub fn canon(settings: &[(&str, i32)]) -> Fake {
        Fake::new(usb::CANON, settings)
    }

    pub fn set(&self, name: &str, value: i32) {
        let name = CString::new(name).unwrap();
        // SAFETY: both texts end in a zero and live until after the call.
        unsafe { (built().set)(self.port.as_ptr(), name.as_ptr(), value) };
    }

    pub fn get(&self, name: &str) -> i32 {
        let name = CString::new(name).unwrap();
        // SAFETY: as above.
        unsafe { (built().get)(self.port.as_ptr(), name.as_ptr()) }
    }

    pub fn id(&self) -> String {
        self.device.port.clone()
    }

    pub fn open(&self) -> Opened {
        let (tell, news) = channel();
        let camera = Camera::open_in(
            Arc::new(self.clone()),
            &self.id(),
            Arc::new(move |news| {
                let _ = tell.send(news);
            }),
        );
        Opened { camera, news }
    }

    pub fn wait_for(&self, name: &str, value: i32) {
        until(&format!("{name} to be {value}"), || self.get(name) == value);
    }

    /// What must be true of every camera in the end.
    pub fn check(&self) {
        self.wait_for("open", 0);
        assert_eq!(self.get("wrong thread"), 0);
        assert_eq!(self.get("opened twice"), 0);
        assert_eq!(self.get("deleted from card"), 0);
    }
}

impl World for Fake {
    fn library(&self) -> Result<&'static Library, String> {
        Ok(built().library)
    }
    fn find(&self, _: &str) -> Option<Device> {
        let device = Device {
            plugged: self.device.plugged + 1000 * self.get("resets") as u64,
            ..self.device.clone()
        };
        (self.get("gone") == 0).then_some(device)
    }
    fn free_up(&self, _: &Device) -> Holder {
        self.set("freed", self.get("freed") + 1);
        if self.get("held by app") != 0 {
            return Holder::App("EOS Utility".into());
        }
        self.set("held", 0);
        Holder::System
    }
    fn pace(&self) -> Pace {
        self.pace
    }
}

pub struct Opened {
    pub camera: Camera,
    pub news: Receiver<News>,
}

impl Opened {
    /// The next live picture.
    pub fn picture(&self) -> Vec<u8> {
        match self.news.recv_timeout(SOON).unwrap() {
            News::Picture(jpeg) => jpeg,
            News::Failed(why) => panic!("{why}"),
        }
    }

    /// Skips what is left of the live view.
    pub fn failure(&self) -> String {
        loop {
            if let News::Failed(why) = self.news.recv_timeout(SOON).unwrap() {
                return why;
            }
        }
    }

    pub fn start(&self) -> Receiver<Result<Photo, String>> {
        let (tell, answer) = channel();
        let taken = move |result| {
            let _ = tell.send(result);
        };
        self.camera.take(Box::new(taken));
        answer
    }

    pub fn take(&self) -> Result<Photo, String> {
        answer(&self.start())
    }
}

pub fn answer(answer: &Receiver<Result<Photo, String>>) -> Result<Photo, String> {
    let result = answer.recv_timeout(SOON).unwrap();
    // Once and not more often.
    assert!(answer.recv_timeout(Duration::from_millis(1)).is_err());
    result
}

/// The text that the stand-in put into a picture, such as "photo 3".
pub fn text(jpeg: &[u8]) -> String {
    let end = jpeg.iter().position(|b| *b == b';').unwrap();
    String::from_utf8(jpeg[4..end].to_vec()).unwrap()
}

pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < SOON, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}
