//! With the real libgphoto2 2.5 and cameras that are only emulated, in emulated.c. They need the
//! library, its headers and its camera driver ptp2:
//!
//! `STOPENMOTION_LIBGPHOTO2=/opt/homebrew/lib/libgphoto2.dylib cargo test real_tests --
//! --ignored --test-threads=1 --nocapture --skip nikon_that --skip ports_are`
//!
//! `nikon_that_comes_with_libgphoto2` also needs libgphoto2 to be configured with
//! `--enable-vusb`, and a folder with a .jpg in it in the environment variable `VCAMERADIR`.
//! `ports_are_numbered_as_in_libgphoto2` needs the output of `gphoto2 --list-ports` in
//! `PORTS_OF_LIBGPHOTO2`.

use std::ffi::{CString, c_char, c_int};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::fake::{self, Opened, answer, text};
use crate::gphoto::{self, Connection, Event, Library};
use crate::holders::Holder;
use crate::session::{Pace, Real, World};
use crate::usb::{self, Device};
use crate::{Camera, words};

const EOS: c_int = 1;
const NIKON: c_int = 2;
const FUJI: c_int = 3;

struct Emulated {
    library: &'static Library,
    /// With a folder for each driver, as libgphoto2 uses only one of a kind.
    folder: PathBuf,
    clear: unsafe extern "C" fn(c_int),
    get: unsafe extern "C" fn(c_int, *const c_char) -> c_int,
    set: unsafe extern "C" fn(c_int, *const c_char, c_int),
}

fn emulated() -> &'static Emulated {
    static EMULATED: OnceLock<Emulated> = OnceLock::new();
    EMULATED.get_or_init(|| {
        let library = std::env::var("STOPENMOTION_LIBGPHOTO2");
        let library = PathBuf::from(library.expect("where is libgphoto2?"));
        let library = library.canonicalize().unwrap();
        let include = library.ancestors().nth(2).unwrap().join("include");
        let folder = std::env::temp_dir().join(format!("dslr-real-{}", std::process::id()));
        for ports in ["emulated", "vusb"] {
            std::fs::create_dir_all(folder.join(ports)).unwrap();
        }
        let driver = folder.join("emulated/emulated.so");
        let mut compiler = Command::new("cc");
        compiler.args(["-shared", "-fPIC", "-O1", "-I"]);
        compiler
            .arg(&include)
            .arg("-I")
            .arg(include.join("gphoto2"));
        if cfg!(target_os = "macos") {
            compiler.args(["-undefined", "dynamic_lookup"]);
        }
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/src/emulated.c");
        compiler.arg(source).arg("-o").arg(&driver);
        assert!(compiler.status().unwrap().success());
        if let Some(vusb) = vusb(library.parent().unwrap()) {
            std::os::unix::fs::symlink(vusb, folder.join("vusb/vusb.so")).unwrap();
        }
        // SAFETY: these tests run one after another, and libgphoto2 is not loaded yet. It writes
        // settings into the home folder, which must not be the user's.
        unsafe {
            std::env::set_var("IOLIBS", folder.join("emulated"));
            std::env::set_var("HOME", &folder);
            std::env::remove_var("XDG_CONFIG_HOME");
        }
        let library = gphoto::library().unwrap();
        // SAFETY: the types are those in emulated.c, and it is never unloaded.
        unsafe {
            let driver = Box::leak(Box::new(libloading::Library::new(&driver).unwrap()));
            Emulated {
                library,
                folder,
                clear: *driver.get(b"emulated_clear").unwrap(),
                get: *driver.get(b"emulated_get").unwrap(),
                set: *driver.get(b"emulated_set").unwrap(),
            }
        }
    })
}

/// The port driver with the camera that comes with libgphoto2.
fn vusb(libraries: &Path) -> Option<PathBuf> {
    let versions = std::fs::read_dir(libraries.join("libgphoto2_port")).ok()?;
    let mut drivers = versions.flatten().map(|v| v.path().join("vusb.so"));
    drivers.find(|driver| driver.exists())
}

#[derive(Clone, Copy)]
struct Body(c_int);

impl Body {
    fn new(kind: c_int, settings: &[(&str, c_int)]) -> Body {
        // SAFETY: the number is one that emulated.c knows, and no such camera is open.
        unsafe { (emulated().clear)(kind) };
        let body = Body(kind);
        body.set("live size", 100_000);
        for (name, value) in settings {
            body.set(name, *value);
        }
        body
    }

    fn get(self, name: &str) -> c_int {
        let name = CString::new(name).unwrap();
        // SAFETY: the text ends in a zero and lives until after the call.
        unsafe { (emulated().get)(self.0, name.as_ptr()) }
    }

    fn set(self, name: &str, value: c_int) {
        let name = CString::new(name).unwrap();
        // SAFETY: as above.
        unsafe { (emulated().set)(self.0, name.as_ptr(), value) }
    }

    fn device(self) -> Device {
        Device {
            vendor: [0, usb::CANON, usb::NIKON, usb::FUJIFILM][self.0 as usize],
            product: [0, 0x32da, 0x0437, 0x02fc][self.0 as usize],
            plugged: 1 + self.get("resets") as u64,
            port: format!("usb:900,{:03}", self.0),
            ..Device::default()
        }
    }

    fn open(self) -> Opened {
        open(self, &format!("emulated {}", self.0))
    }
}

fn open(world: impl World + 'static, id: &str) -> Opened {
    let (tell, news) = std::sync::mpsc::channel();
    let listener = std::sync::Arc::new(move |news| {
        let _ = tell.send(news);
    });
    let camera = Camera::open_in(std::sync::Arc::new(world), id, listener);
    Opened { camera, news }
}

impl World for Body {
    fn library(&self) -> Result<&'static Library, String> {
        Ok(emulated().library)
    }
    fn find(&self, _: &str) -> Option<Device> {
        (self.get("gone") == 0).then(|| self.device())
    }
    fn free_up(&self, _: &Device) -> Holder {
        self.set("held", 0);
        Holder::System
    }
    fn pace(&self) -> Pace {
        Real.pace()
    }
}

/// Takes photos with a live view before, between and after them.
fn take_photos(body: Body, opened: &Opened, first: usize, count: usize) {
    for number in first..first + count {
        assert!(text(&opened.picture()).starts_with("live "));
        let started = Instant::now();
        let photo = opened.take().unwrap_or_else(|why| {
            panic!("photo {number} of camera {}: {why}", body.0);
        });
        assert_eq!(text(&photo.jpeg), format!("photo {number}"));
        let size = body.get("photo size").max(100_000) as usize;
        assert_eq!(photo.jpeg.len(), size);
        assert!(photo.jpeg.ends_with(&[0xff, 0xd9]));
        if number == first {
            println!("camera {}: photo after {:?}", body.0, started.elapsed());
        }
        while opened.news.try_recv().is_ok() {}
    }
    opened.picture();
}

#[test]
#[ignore = "needs libgphoto2"]
fn live_view_and_photos() {
    for kind in [EOS, NIKON, FUJI] {
        for (files, late) in [(0, 0), (1, 0), (1, 400)] {
            let body = Body::new(kind, &[("files", files), ("second file ms", late)]);
            println!("camera {kind}, files {files}, second one after {late} ms");
            let opened = body.open();
            take_photos(body, &opened, 1, 5);
            // Again at once.
            drop(opened);
            let opened = body.open();
            take_photos(body, &opened, 6, 5);
            assert_eq!(body.get("photos"), 10);
            drop(opened);
            fake::until("closing", || body.get("opened") == 2 && !is_open(body));
            // Nothing is left in its memory.
            let made = if files == 0 { 10 } else { 20 };
            assert_eq!(body.get("deleted"), made);
            assert_eq!(body.get("deleted from card"), 0);
        }
    }
}

/// Whether somebody has the camera, found out by opening it.
fn is_open(body: Body) -> bool {
    Connection::open(emulated().library, &body.device()).is_err()
}

#[test]
#[ignore = "needs libgphoto2"]
fn frame_rate() {
    for kind in [EOS, NIKON, FUJI] {
        let body = Body::new(kind, &[]);
        let opened = body.open();
        opened.picture();
        let (started, mut count) = (Instant::now(), 0);
        while started.elapsed() < Duration::from_secs(2) {
            opened.picture();
            count += 1;
        }
        let rate = f64::from(count) / started.elapsed().as_secs_f64();
        println!("camera {kind}: {rate:.1} pictures a second");
        assert!((20.0..35.0).contains(&rate), "{rate}");
    }
}

#[test]
#[ignore = "needs libgphoto2"]
fn only_raw_and_no_focus_are_explained() {
    for kind in [EOS, NIKON, FUJI] {
        let body = Body::new(kind, &[("files", 2)]);
        let opened = body.open();
        assert_eq!(opened.take().unwrap_err(), words::ONLY_RAW);
        body.set("files", 0);
        take_photos(body, &opened, 2, 2);
        if kind != EOS {
            body.set("no focus", 1);
            assert_eq!(opened.take().unwrap_err(), words::NO_FOCUS);
            body.set("no focus", 0);
            take_photos(body, &opened, 4, 1);
        }
    }
}

#[test]
#[ignore = "needs libgphoto2"]
fn photos_on_a_card_are_found_and_left_there() {
    for kind in [EOS, NIKON] {
        let body = Body::new(kind, &[("files", 1)]);
        let camera = Connection::open(emulated().library, &body.device()).unwrap();
        let setting = camera.setting(c"capturetarget").unwrap().unwrap();
        assert_eq!(setting.choices, ["Internal RAM", "Memory card"]);
        camera.set(c"capturetarget", "Memory card").unwrap();
        let mut files = vec![camera.capture().unwrap()];
        while files.len() < 2 {
            match camera.event(Duration::from_millis(100)).unwrap() {
                Event::Added(file) => files.push(file),
                Event::Nothing | Event::Other => {}
            }
        }
        files.sort_by_key(|file| file.name.ends_with(".JPG"));
        for file in &files {
            assert_eq!(file.folder, "/store_00010001/DCIM/100TESTS");
        }
        assert_eq!(files[1].name, "IMG_0001.JPG");
        let jpeg = camera.download(&files[1]).unwrap();
        assert_eq!(text(&jpeg), "photo 1");
        assert!(camera.setting(c"no such setting").unwrap().is_none());
        drop(camera);

        // The app uses the camera's memory, and puts this back.
        let opened = body.open();
        take_photos(body, &opened, 2, 2);
        drop(opened);
        fake::until("closing", || !is_open(body));
        let camera = Connection::open(emulated().library, &body.device()).unwrap();
        let setting = camera.setting(c"capturetarget").unwrap().unwrap();
        assert_eq!(setting.value, "Memory card");
        camera.set(c"capturetarget", "Internal RAM").unwrap();
        assert_eq!(body.get("deleted from card"), 0);
        assert_eq!(body.get("deleted"), 4);
    }
}

#[test]
#[ignore = "needs libgphoto2"]
fn the_buffer_of_a_fujifilm_is_recognised() {
    let body = Body::new(FUJI, &[]);
    let camera = Connection::open(emulated().library, &body.device()).unwrap();
    assert_eq!(camera.internal_folders().unwrap(), ["/store_10000001"]);
    drop(camera);
    let body = Body::new(EOS, &[]);
    let camera = Connection::open(emulated().library, &body.device()).unwrap();
    assert!(camera.internal_folders().unwrap().is_empty());
}

#[test]
#[ignore = "needs libgphoto2"]
fn trouble() {
    for kind in [EOS, NIKON, FUJI] {
        // Somebody else has it.
        let body = Body::new(kind, &[("held", 1)]);
        body.open().picture();

        // It was left in the middle of an answer.
        let body = Body::new(kind, &[("stale", 1)]);
        let opened = body.open();
        take_photos(body, &opened, 1, 1);
        assert_eq!(body.get("resets"), 1);

        // It is unplugged.
        body.set("gone", 1);
        assert_eq!(opened.failure(), words::GONE);
        drop(opened);

        let body = Body::new(kind, &[("exposure ms", 300)]);
        let opened = body.open();
        opened.picture();
        let photo = opened.start();
        fake::until("the photo", || body.get("photos") == 1);
        body.set("gone", 1);
        assert_eq!(answer(&photo).unwrap_err(), words::GONE);
        assert_eq!(opened.failure(), words::GONE);

        // It hangs, and is turned off.
        drop(opened);
        std::thread::sleep(Duration::from_millis(500));
        let body = Body::new(kind, &[]);
        let opened = body.open();
        opened.picture();
        let started = Instant::now();
        body.set("hang", 1);
        assert_eq!(opened.failure(), words::NO_ANSWER);
        println!("hanging noticed after {:?}", started.elapsed());
        body.set("gone", 1);
        body.set("hang", 0);
        drop(opened);
        std::thread::sleep(Duration::from_millis(500));
        body.set("gone", 0);
        body.open().picture();
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[test]
#[ignore = "needs libgphoto2"]
fn cameras_of_three_makers_at_the_same_moment() {
    let settings = [("files", 1), ("photo size", 4_000_000)];
    let bodies = [EOS, NIKON, FUJI].map(|kind| Body::new(kind, &settings));
    let opened = bodies.map(Body::open);
    opened.iter().for_each(|o| assert!(text(&o.picture()).starts_with("live ")));
    let started = Instant::now();
    for round in 1..=60 {
        let photos: Vec<_> = opened.iter().map(Opened::start).collect();
        for (photo, body) in photos.iter().zip(bodies) {
            let photo = answer(photo).unwrap_or_else(|why| panic!("camera {}: {why}", body.0));
            assert_eq!(text(&photo.jpeg), format!("photo {round}"));
            assert_eq!(photo.jpeg.len(), 4_000_000);
        }
        for o in &opened {
            while o.news.try_recv().is_ok() {}
        }
    }
    println!("{:?} for each round", started.elapsed() / 60);

    // One is unplugged; the others go on, and it can come back.
    let [eos, nikon, fuji] = opened;
    bodies[1].set("gone", 1);
    assert_eq!(nikon.failure(), words::GONE);
    take_photos(bodies[0], &eos, 61, 5);
    take_photos(bodies[2], &fuji, 61, 5);
    bodies[1].set("gone", 0);
    let again = bodies[1].open();
    let _ = again.picture();
    assert!(again.take().is_ok());
    take_photos(bodies[0], &eos, 66, 3);
}

#[test]
#[ignore = "needs libgphoto2 and takes minutes"]
fn hundreds_of_photos() {
    for kind in [EOS, NIKON, FUJI] {
        let settings = [("files", 1), ("photo size", 8_000_000)];
        let body = Body::new(kind, &settings);
        let opened = body.open();
        take_photos(body, &opened, 1, 50);
        let before = in_use();
        let started = Instant::now();
        for part in 0..6 {
            take_photos(body, &opened, 51 + part * 50, 50);
            // The system keeps much of what was freed, so the program looks larger than it is.
            let (used, seen) = (in_use() / 1000, crate::tests::resident());
            println!("  {used} KB in use, {seen} KB with what the system keeps");
        }
        let each = started.elapsed() / 300;
        let grown = in_use().saturating_sub(before) / 1000;
        println!("camera {kind}: {each:?} for each photo, grew by {grown} KB");
        // Two photos, of the 300 that went through.
        assert!(grown < 48_000, "grew by {grown} KB");
        assert_eq!(body.get("photos"), 350);
        assert_eq!(body.get("deleted"), 700);
    }
}

/// Bytes that are allocated and not freed.
#[cfg(target_os = "macos")]
fn in_use() -> usize {
    // SAFETY: all fields are numbers, for which zero is a value.
    let mut statistics: libc::malloc_statistics_t = unsafe { std::mem::zeroed() };
    // SAFETY: null stands for all zones, and the result has the right type.
    unsafe { libc::malloc_zone_statistics(std::ptr::null_mut(), &mut statistics) };
    statistics.size_in_use
}

#[cfg(not(target_os = "macos"))]
fn in_use() -> usize {
    crate::tests::resident() * 1000
}

#[test]
#[ignore = "needs libgphoto2 with --enable-vusb"]
fn nikon_that_comes_with_libgphoto2() {
    #[derive(Clone)]
    struct Vusb;
    impl World for Vusb {
        fn library(&self) -> Result<&'static Library, String> {
            Ok(emulated().library)
        }
        fn find(&self, _: &str) -> Option<Device> {
            Some(Device {
                vendor: usb::NIKON,
                product: 0x0437,
                port: "usb:001,001".into(),
                ..Device::default()
            })
        }
        fn free_up(&self, _: &Device) -> Holder {
            Holder::Unknown
        }
        fn pace(&self) -> Pace {
            Real.pace()
        }
    }
    let folder = std::env::var("VCAMERADIR").expect("where are its pictures?");
    let files = std::fs::read_dir(folder).unwrap().flatten();
    let pictures: Vec<_> = files
        .filter(|file| file.file_name().to_string_lossy().ends_with(".jpg"))
        .map(|file| std::fs::read(file.path()).unwrap())
        .collect();
    // SAFETY: the other tests are over or have not begun, and no camera is open.
    let set_driver = |name| unsafe {
        std::env::set_var("IOLIBS", emulated().folder.join(name));
    };
    set_driver("vusb");
    // It has no live view.
    let start = || {
        let opened = open(Vusb, "vusb");
        assert!(opened.picture() == crate::session::NO_LIVE_VIEW);
        opened
    };
    for _ in 0..3 {
        let opened = start();
        for _ in 0..5 {
            assert!(pictures.contains(&opened.take().unwrap().jpeg));
        }
    }
    // Its card is full after 26 photos, and empty again whenever it is opened.
    let opened = start();
    let mut taken = 0;
    let why = loop {
        match opened.take() {
            Ok(photo) => assert!(pictures.contains(&photo.jpeg)),
            Err(why) => break why,
        }
        taken += 1;
        assert!(taken < 50, "the card is never full");
    };
    println!("after {taken} photos: {why}");
    assert!(taken >= 25 && why.contains("full"), "{taken}: {why}");
    drop(opened);
    std::thread::sleep(Duration::from_millis(500));
    set_driver("emulated");
}

/// libgphoto2 must find a device where the system says that it is.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "needs libgphoto2, and a USB device that is not a keyboard or the like"]
fn ports_are_numbered_as_in_libgphoto2() {
    let program = std::env::var("PORTS_OF_LIBGPHOTO2").expect("a list of ports");
    for device in usb::everything() {
        println!("{} {}", device.port, device.product_text);
        assert!(program.lines().any(|line| line.starts_with(&device.port)));
    }
}
