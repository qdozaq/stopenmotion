//! The real page in a real browser. They need Google Chrome and a network (any), and take minutes:
//!
//! ```sh
//! cargo test --release chrome -- --ignored --test-threads=1 --nocapture
//! ```

use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;

use crate::chrome::{CAMERA, Chrome};
use crate::net::Order;
use crate::testing::{FakeCloudflared, Heard, LOOPBACK, address, connected, no_wake, take, unpack, until};
use crate::{Options, Phones};

const FAKE_CAMERA: &str = include_str!("fake_camera.js");
const PHONE: (u32, u32) = (390, 844);

#[test]
#[ignore = "needs Chrome"]
fn chrome_live_view_and_stills() {
    let phones = Phones::start_with(Options::default(), no_wake(), LOOPBACK);
    let chrome = Chrome::with_camera("live");
    let tab = chrome.open(&address(&phones), PHONE, "");
    tab.screenshot("start-390x844");
    tab.tap("go");
    let began = Instant::now();
    let phone = connected(&phones, 1, 20).remove(0);
    println!("connected after {:?}: {phone:?}", began.elapsed());
    tab.until("state === 'connected'", 5);
    println!("video: {}", tab.run("`${video.videoWidth} x ${video.videoHeight}`"));
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(tab.run("live.number"), 0, "sends although nobody watches");
    tab.screenshot("connected-390x844");

    let heard = Heard::default();
    let watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);
    tab.screenshot("used-390x844");
    let before = heard.pictures();
    std::thread::sleep(Duration::from_secs(10));
    let rate = (heard.pictures() - before) as f64 / 10.0;
    let live = unpack(&heard.last());
    println!(
        "live: {rate} per second, {} x {}, {} kB, level {}, delay {} ms",
        live.width,
        live.height,
        heard.last().len() / 1000,
        tab.run("live.level"),
        tab.run("Math.round(live.delay)"),
    );
    assert!(rate >= 15.0);

    for _ in 0..5 {
        let asked = Instant::now();
        let photo = take(&watch).recv_timeout(Duration::from_secs(20)).unwrap().unwrap();
        let after = asked.elapsed();
        let still = unpack(&photo.jpeg);
        println!("still: {} x {}, {} kB after {after:?}", still.width, still.height, photo.jpeg.len() / 1000);
        std::fs::write(crate::chrome::scratch().join("still.jpg"), &photo.jpeg).unwrap();
    }
    std::fs::write(crate::chrome::scratch().join("live.jpg"), heard.last()).unwrap();
    assert!(heard.failures().is_empty(), "{:?}", heard.failures());

    drop(watch);
    tab.until("!watched", 3);
    let before = heard.pictures();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(heard.pictures(), before);
    drop(phones);
    tab.until("state === 'closed'", 3);
    tab.screenshot("closed-390x844");
    until("", 1, || Some(()));
}

/// Says whether the connection works although the firewall of macOS does not let anybody in.
#[test]
#[ignore = "needs Chrome and a network"]
fn chrome_through_the_firewall() {
    let fake = FakeCloudflared::new("firewall", "address one-two; registered; stay");
    let options = Options { cloudflared: Some(fake.program()) };
    let phones = Phones::start(options, no_wake());
    let path = address(&phones).replace("https://one-two.trycloudflare.com", "");
    let chrome = Chrome::start("firewall", &[CAMERA]);
    let tab = chrome.open(&format!("http://127.0.0.1:{}{path}", fake.port()), PHONE, "");
    tab.tap("go");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let _watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);
    println!("pair: {}", tab.run("link.pc.getStats().then(s => { const a = [...s.values()], p = a.find(x => x.nominated); return ['localCandidateId', 'remoteCandidateId'].map(k => a.find(x => x.id === p[k]).address).join(' to '); })"));
}

fn cpu_seconds(pid: u32) -> f64 {
    let ps = Command::new("ps").args(["-o", "time=", "-p", &pid.to_string()]).output();
    let text = String::from_utf8(ps.unwrap().stdout).unwrap();
    text.trim().split(':').fold(0.0, |sum, part| sum * 60.0 + part.parse::<f64>().unwrap_or(0.0))
}

/// Pictures with real detail: size, speed, delay, which way up, and stills not older than asked.
#[test]
#[ignore = "needs Chrome"]
fn chrome_detailed_pictures() {
    let phones = Phones::start_with(Options::default(), no_wake(), LOOPBACK);
    let chrome = Chrome::with_camera("detail");
    let tab = chrome.open(&address(&phones), PHONE, FAKE_CAMERA);
    tab.tap("go");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);
    std::thread::sleep(Duration::from_secs(5));
    let cpu = |what: &str| {
        let before = cpu_seconds(std::process::id());
        std::thread::sleep(Duration::from_secs(10));
        println!("our CPU {what}: {:.1} %", (cpu_seconds(std::process::id()) - before) * 10.0);
    };
    cpu("while watched");
    let before = heard.pictures();
    let begun = Instant::now();
    let mut delays = Vec::new();
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(200));
        delays.push(heard.delay());
    }
    delays.sort();
    let rate = (heard.pictures() - before) as f64 / begun.elapsed().as_secs_f64();
    let live = unpack(&heard.last());
    println!(
        "live: {rate:.1} per second, {} x {}, {} kB, level {}, delay {} ms (worst {})",
        live.width,
        live.height,
        heard.last().len() / 1000,
        tab.run("live.level"),
        delays[delays.len() / 2],
        delays[delays.len() - 1],
    );
    assert_eq!(live.corners(), "RGWB");
    assert!(rate >= 15.0 && delays[delays.len() / 2] < 150);

    for _ in 0..10 {
        let (asked, clock) = (SystemTime::now(), Instant::now());
        let photo = take(&watch).recv_timeout(Duration::from_secs(20)).unwrap().unwrap();
        let after = clock.elapsed();
        let still = unpack(&photo.jpeg);
        let age = still.age_at(asked);
        println!(
            "still: {} x {}, {} kB after {after:?}, taken {} ms after it was asked for",
            still.width,
            still.height,
            photo.jpeg.len() / 1000,
            -age,
        );
        assert!(age <= 0, "older than asked");
        assert_eq!((still.width, still.height), (3840, 2160));
        assert_eq!(still.corners(), "RGWB");
    }
    drop(watch);
    tab.until("!watched", 3);
    cpu("while connected and not watched");
    drop(chrome);
    connected(&phones, 0, 10);
    cpu("without a phone");
}

fn start() -> Phones {
    Phones::start_with(Options::default(), no_wake(), LOOPBACK)
}

fn order(phones: &Phones, order: Order) {
    phones.orders.as_ref().unwrap().send(order);
}

/// Loading the page again, a second tab, and going back to the first one.
#[test]
#[ignore = "needs Chrome"]
fn chrome_reload_and_second_tab() {
    let phones = start();
    let url = address(&phones);
    let chrome = Chrome::with_camera("reload");
    let tab = chrome.open(&url, PHONE, "");
    tab.tap("go");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);

    let begun = Instant::now();
    tab.ask("Page.reload", json!({}));
    until("the news", 5, || (!heard.failures().is_empty()).then_some(()));
    heard.more(10);
    println!("pictures again {:?} after loading the page again", begun.elapsed());
    assert_eq!(phones.phones(), std::slice::from_ref(&phone));

    let second = chrome.open(&url, PHONE, "");
    second.tap("go");
    tab.until("state === 'replaced'", 10);
    second.until("state === 'connected' && watched", 5);
    heard.more(5);
    assert_eq!(phones.phones(), std::slice::from_ref(&phone));
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(tab.run("state"), "replaced", "they fight");
    tab.show();
    println!("hidden: first {}, second {}", tab.run("document.hidden"), second.run("document.hidden"));
    tab.screenshot("replaced-390x844");
    // The user closes the second one and goes back to the first, which takes over again.
    second.close();
    connected(&phones, 0, 10);
    tab.run("document.dispatchEvent(new Event('visibilitychange'))");
    tab.until("state === 'connected' && watched", 10);
    heard.more(5);
    assert_eq!(phones.phones(), std::slice::from_ref(&phone));
    assert!(take(&watch).recv_timeout(Duration::from_secs(20)).unwrap().is_ok());
}

/// The Wi-Fi goes away for a short and for a long time.
#[test]
#[ignore = "needs Chrome"]
fn chrome_network_cuts() {
    let phones = start();
    let chrome = Chrome::with_camera("cut");
    let tab = chrome.open(&address(&phones), PHONE, "");
    tab.tap("go");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);
    for seconds in [1, 3, 8, 40] {
        order(&phones, Order::Cut(true));
        let taken = take(&watch);
        std::thread::sleep(Duration::from_secs(seconds));
        if seconds == 40 {
            tab.screenshot("lost-390x844");
        }
        order(&phones, Order::Cut(false));
        let back = Instant::now();
        heard.more(20);
        let result = taken.recv_timeout(Duration::from_secs(20)).unwrap();
        println!(
            "cut for {seconds} s: pictures again after {:?}, still {:?}",
            back.elapsed(),
            result.map(|p| p.jpeg.len())
        );
        assert_eq!(phones.phones(), std::slice::from_ref(&phone));
        assert!(take(&watch).recv_timeout(Duration::from_secs(20)).unwrap().is_ok());
    }
    println!("{:?}", heard.failures());
}

/// As when the phone is locked, or another app is in front.
#[test]
#[ignore = "needs Chrome"]
fn chrome_hidden_and_frozen() {
    let phones = start();
    let chrome = Chrome::with_camera("hidden");
    let tab = chrome.open(&address(&phones), PHONE, "");
    tab.tap("go");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);

    // Another tab in front.
    let other = chrome.open(&address(&phones), PHONE, "");
    other.show();
    until("hidden", 5, || (!heard.failures().is_empty()).then_some(()));
    println!("{:?}", heard.failures());
    let result = take(&watch).recv_timeout(Duration::from_secs(20)).unwrap();
    println!("still while hidden: {:?}", result.unwrap_err());
    tab.show();
    let begun = Instant::now();
    heard.more(10);
    println!("pictures {:?} after being shown again", begun.elapsed());

    for seconds in [3, 45] {
        other.show();
        tab.freeze(true);
        std::thread::sleep(Duration::from_secs(seconds));
        println!("frozen for {seconds} s, connected: {}", phones.phones().len());
        assert!(heard.failures().len() < 5, "says it again and again");
        tab.freeze(false);
        let begun = Instant::now();
        tab.show();
        heard.more(20);
        println!("pictures {:?} after going on", begun.elapsed());
        assert_eq!(phones.phones(), std::slice::from_ref(&phone));
    }
}

/// Megabytes of a process and those it has started.
fn memory(pid: u32) -> f64 {
    let ps = Command::new("ps").args(["-axo", "pid=,ppid=,rss="]).output().unwrap();
    let text = String::from_utf8(ps.stdout).unwrap();
    let all: Vec<Vec<f64>> = text
        .lines()
        .map(|line| line.split_whitespace().filter_map(|n| n.parse().ok()).collect())
        .collect();
    let family = |p: &&Vec<f64>| p[0] == f64::from(pid) || p[1] == f64::from(pid);
    all.iter().filter(family).map(|p| p[2]).sum::<f64>() / 1024.0
}

#[test]
#[ignore = "needs Chrome"]
fn chrome_300_stills() {
    let phones = start();
    let chrome = Chrome::with_camera("many");
    let tab = chrome.open(&address(&phones), PHONE, FAKE_CAMERA);
    tab.tap("go");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);
    let begun = Instant::now();
    let mut slowest = Duration::ZERO;
    let mut last_age = i64::MAX;
    for number in 1..=300 {
        let (asked, clock) = (SystemTime::now(), Instant::now());
        // Now and then several at once.
        let count = if number % 20 == 0 { 4 } else { 1 };
        let taken: Vec<_> = (0..count).map(|_| take(&watch)).collect();
        for taken in taken {
            let photo = taken.recv_timeout(Duration::from_secs(20)).unwrap().unwrap();
            let age = unpack(&photo.jpeg).age_at(asked);
            assert!(age <= 0, "older than asked");
            assert!(count == 1 || age < last_age || last_age == i64::MAX, "not in order");
            last_age = if count == 1 { i64::MAX } else { age };
        }
        last_age = i64::MAX;
        slowest = slowest.max(clock.elapsed() / count);
        if number % 50 == 0 {
            println!(
                "{number} stills after {:?}: slowest {slowest:?}, we use {:.0} MB, Chrome {:.0} MB",
                begun.elapsed(),
                memory(std::process::id()),
                memory(chrome.pid()),
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(heard.failures().is_empty(), "{:?}", heard.failures());
    heard.more(5);
}

#[test]
#[ignore = "needs Chrome"]
fn chrome_two_phones() {
    let phones = start();
    let chrome = Chrome::with_camera("two");
    let url = address(&phones);
    let one = chrome.open(&url, PHONE, "");
    one.tap("go");
    let first = connected(&phones, 1, 20).remove(0);
    // In a browser of its own, because a tab in the background gets no pictures.
    let chrome = Chrome::with_camera("second");
    let two = chrome.open(&url, PHONE, "");
    two.tap("go");
    let second = connected(&phones, 2, 20).remove(1);
    println!("{first:?}, {second:?}");
    assert_ne!(first.id, second.id);
    assert_ne!(first.name, second.name);
    let (left, right) = (Heard::default(), Heard::default());
    let watch_left = phones.watch(&first.id, left.listener());
    let watch_right = phones.watch(&second.id, right.listener());
    left.more(5);
    right.more(5);
    let before = (left.pictures(), right.pictures());
    std::thread::sleep(Duration::from_secs(5));
    println!(
        "per second: {}, {}",
        (left.pictures() - before.0) as f64 / 5.0,
        (right.pictures() - before.1) as f64 / 5.0
    );
    assert!(take(&watch_left).recv_timeout(Duration::from_secs(20)).unwrap().is_ok());
    drop(watch_left);
    one.until("!watched", 3);
    let before = left.pictures();
    right.more(5);
    assert!(left.pictures() <= before + 1);
    assert!(take(&watch_right).recv_timeout(Duration::from_secs(20)).unwrap().is_ok());
    let watch_left = phones.watch(&first.id, left.listener());
    left.more(5);
    drop((watch_left, watch_right));
}

/// The live view gets worse pictures instead of a delay, and better ones again later.
#[test]
#[ignore = "needs Chrome"]
fn chrome_slow_network() {
    let phones = start();
    let chrome = Chrome::with_camera("slow");
    let tab = chrome.open(&address(&phones), PHONE, FAKE_CAMERA);
    tab.tap("go");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);
    for megabits in [0, 30, 10, 4, 0] {
        order(&phones, Order::Slow(megabits * 1_000_000 / 8));
        std::thread::sleep(Duration::from_secs(12));
        let before = heard.pictures();
        let mut delays: Vec<i64> = (0..40)
            .map(|_| {
                std::thread::sleep(Duration::from_millis(200));
                heard.delay()
            })
            .collect();
        delays.sort();
        println!(
            "{megabits} Mbit/s: {:.1} per second, {} kB, level {}, delay {} ms, worst {}",
            (heard.pictures() - before) as f64 / 8.0,
            heard.last().len() / 1000,
            tab.run("live.level"),
            delays[20],
            delays[39],
        );
        assert!(delays[20] < 150, "a delay has built up");
        let begun = Instant::now();
        let still = take(&watch).recv_timeout(Duration::from_secs(60)).unwrap();
        println!("    still after {:?}: {:?}", begun.elapsed(), still.as_ref().map(|p| p.jpeg.len()));
        assert!(still.is_ok());
    }
    let begun = Instant::now();
    tab.until("live.level === 0", 100);
    println!("the best pictures again {:?} later", begun.elapsed());
}

/// The screen turns although the phone lies still, and the user turns the picture.
#[test]
#[ignore = "needs Chrome"]
fn chrome_turning() {
    let phones = start();
    let chrome = Chrome::with_camera("turn");
    let tab = chrome.open(&address(&phones), PHONE, FAKE_CAMERA);
    // As browsers do it: upright phone, upright video.
    let upright = "Object.assign(fake, { width: 2160, height: 3840 })";
    let lying = "Object.assign(fake, { width: 3840, height: 2160 })";
    tab.run(upright);
    tab.tap("go");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);
    let live = |what: &str, size: (usize, usize), corners: &str| {
        until(what, 5, || {
            let live = unpack(&heard.last());
            ((live.width, live.height) == size && live.corners() == corners).then_some(())
        });
    };
    let still = || {
        let photo = take(&watch).recv_timeout(Duration::from_secs(20)).unwrap().unwrap();
        let still = unpack(&photo.jpeg);
        ((still.width, still.height), still.corners())
    };
    live("upright", (720, 1280), "RGWB");
    // Before the first still the picture follows the phone.
    tab.resize((844, 390));
    tab.run(lying);
    live("lying", (1280, 720), "RGWB");
    assert_eq!(still(), ((3840, 2160), "RGWB".into()));

    // Now the screen turns. The camera lies as before, so the video is turned by 90 degrees.
    tab.resize(PHONE);
    tab.run(upright);
    // The fake camera paints upright; what matters is that size and place stay as they were.
    tab.until("wasTurned()", 5);
    std::thread::sleep(Duration::from_secs(1));
    let (size, corners) = still();
    println!("after the screen has turned: {size:?} {corners}");
    assert_eq!(size, (3840, 2160));
    // Turned counterclockwise by 90 degrees: from 90 back to 0.
    assert_eq!(corners, "GWBR");
    live("the same for live pictures", (1280, 720), "GWBR");
    tab.screenshot("turned-390x844");
    tab.tap("turned-button");
    live("the new direction", (720, 1280), "RGWB");
    assert_eq!(still(), ((2160, 3840), "RGWB".into()));

    // The user turns it by hand, clockwise.
    tab.tap("turn");
    live("turned by hand", (1280, 720), "BRGW");
    tab.tap("turn");
    live("upside down", (720, 1280), "WBRG");
    assert_eq!(still(), ((2160, 3840), "WBRG".into()));

    // Another resolution all of a sudden: the pictures keep their size.
    tab.run("Object.assign(fake, { width: 1080, height: 1920 })");
    tab.until("video.videoWidth === 1080", 5);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(still(), ((2160, 3840), "WBRG".into()));
}

/// The app is closed and opened again: the page says so, and works with the new address.
#[test]
#[ignore = "needs Chrome"]
fn chrome_app_restart() {
    let phones = start();
    let old = address(&phones);
    let chrome = Chrome::with_camera("restart");
    let tab = chrome.open(&old, PHONE, "");
    tab.tap("go");
    connected(&phones, 1, 20);
    drop(phones);
    tab.until("state === 'closed'", 5);
    println!("{}: {}", tab.text("status-title"), tab.text("status-text"));

    let phones = start();
    let new = address(&phones);
    assert_ne!(old, new);
    let tab = chrome.open(&new, PHONE, "");
    tab.tap("go");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let _watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);
}

/// What goes wrong with cameras, and what the page and the app say then.
#[test]
#[ignore = "needs Chrome"]
fn chrome_camera_problems() {
    let phones = start();
    let chrome = Chrome::with_camera("problems");
    let tab = chrome.open(&address(&phones), PHONE, FAKE_CAMERA);
    tab.run("fake.fail = 'NotAllowedError'");
    tab.tap("go");
    for (error, problem) in [
        ("NotAllowedError", "denied"),
        ("NotReadableError", "busy"),
        ("NotFoundError", "missing"),
    ] {
        tab.run(&format!("fake.fail = '{error}'"));
        tab.tap("cover-button");
        tab.until(&format!("problem === '{problem}' && !cameraBusy"), 5);
        println!("{problem}: {}", tab.text("cover-text"));
        tab.screenshot(&format!("{problem}-390x844"));
    }
    tab.run("fake.fail = null");
    tab.tap("cover-button");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let _watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);

    // Another app takes the camera, and gives it back later.
    tab.run("fake.fail = 'NotReadableError'; track.onended()");
    tab.until("problem === 'stopped'", 5);
    until("the news", 5, || (!heard.failures().is_empty()).then_some(()));
    println!("the app hears: {:?}", heard.failures());
    tab.until("problem === 'busy'", 15);
    tab.run("fake.fail = null");
    tab.tap("cover-button");
    heard.more(10);

    // The video stands still for no reason that the browser tells.
    let opened = tab.run("fake.opened");
    tab.run("fake.still = true");
    tab.until(&format!("fake.opened > {opened}"), 20);
    heard.more(10);
}

/// Zoom, holding, light and the choice of the camera, with a track that can do all this.
#[test]
#[ignore = "needs Chrome"]
fn chrome_controls() {
    let phones = start();
    let chrome = Chrome::with_camera("controls");
    let tab = chrome.open(&address(&phones), PHONE, FAKE_CAMERA);
    tab.run("fake.able = true");
    tab.tap("go");
    let phone = connected(&phones, 1, 20).remove(0);
    let heard = Heard::default();
    let _watch = phones.watch(&phone.id, heard.listener());
    heard.more(5);
    tab.until("!cameraBusy", 5);
    assert_eq!(tab.text("hold-label"), "Hold focus, exposure and colour");
    tab.run("$('zoom').value = 2.5; $('zoom').oninput()");
    tab.until("fake.settings.zoom === 2.5", 5);
    tab.tap("hold");
    tab.until("fake.settings.focusMode === 'manual' && fake.settings.whiteBalanceMode === 'manual'", 5);
    assert_eq!(tab.run("fake.settings.zoom"), 2.5, "forgot the zoom");
    assert_eq!(tab.run("fake.settings.exposureTime"), 100);
    for (width, height) in [(390, 844), (844, 390), (360, 640)] {
        tab.resize((width, height));
        std::thread::sleep(Duration::from_millis(700));
        tab.screenshot(&format!("controls-{width}x{height}"));
        let fits = "document.documentElement.scrollWidth <= innerWidth && $('stage').clientHeight >= 160";
        assert_eq!(tab.run(fits), true, "{width} x {height}");
    }
    // All of it is still so when the camera is opened again.
    tab.run("openCamera()");
    assert_eq!(tab.run("[fake.settings.zoom, fake.settings.focusMode].join()"), "2.5,manual");
    tab.tap("hold");
    tab.until("fake.settings.focusMode === 'continuous'", 5);

    tab.run("$('lens').selectedIndex = 1; $('lens').onchange()");
    tab.until("!cameraBusy && !!track", 5);
    let wish = "fake.wish.video.deviceId.exact === $('lens').options[1].value";
    assert_eq!(tab.run(wish), true);
    let label = tab.run("lens.label");
    tab.ask("Page.reload", json!({}));
    tab.until("typeof lens === 'object' && !!lens && !cameraBusy && !!track", 15);
    assert_eq!(tab.run("lens.label"), label, "forgot the camera");
    heard.more(10);

    let start = chrome.open(&address(&phones), (844, 390), "");
    start.screenshot("start-844x390");
    start.resize((360, 640));
    start.screenshot("start-360x640");
}
