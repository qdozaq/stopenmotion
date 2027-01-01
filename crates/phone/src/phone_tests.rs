use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::{Duration, Instant};

use serde_json::json;

use super::*;
use crate::fake_phone::{FakePhone, id, post};
use crate::testing::{Heard, LOOPBACK, address, connected, jpeg, no_wake, take, until};

const SOON: Duration = Duration::from_secs(10);

fn start() -> Phones {
    Phones::start_with(Options::default(), no_wake(), LOOPBACK)
}

/// Does not wait long for anything.
const HASTY: Setup = Setup {
    connect: Duration::from_secs(1),
    still: Duration::from_millis(700),
    whole_still: Duration::from_secs(3),
    picture: Duration::from_secs(1),
    look: Duration::from_millis(100),
    ..LOOPBACK
};

#[test]
fn a_firewall_in_the_way_is_noticed_and_also_when_it_is_gone() {
    static BLOCKED: AtomicBool = AtomicBool::new(true);
    let setup = Setup { cut_off: |_| BLOCKED.load(Ordering::Relaxed), ..HASTY };
    let phones = Phones::start_with(Options::default(), no_wake(), setup);
    let is = |wanted: bool| matches!(phones.invitation(), Invitation::Ready { blocked, .. } if blocked == wanted).then_some(());
    until("the warning", 5, || is(true));
    BLOCKED.store(false, Ordering::Relaxed);
    until("no warning", 5, || is(false));
}

#[track_caller]
fn failure(heard: &Heard, text: &str) {
    until(text, 10, || heard.failures().iter().any(|f| f == text).then_some(()));
}

#[test]
fn a_phone_connects_is_watched_and_takes_pictures() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let count = wakes.clone();
    let wake: Wake = Arc::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let phones = Phones::start_with(Options::default(), wake, LOOPBACK);
    let url = address(&phones);
    assert!(url.starts_with("https://127.0.0.1:"));
    until("a wake for the address", 5, || (wakes.load(Ordering::Relaxed) > 0).then_some(()));

    let before = wakes.load(Ordering::Relaxed);
    let mut phone = FakePhone::join(&url, 'a', "Pixel 9");
    let there = connected(&phones, 1, 5);
    assert_eq!(there, [Phone { id: id('a'), name: "Pixel 9".into() }]);
    until("a wake for the phone", 5, || (wakes.load(Ordering::Relaxed) > before).then_some(()));
    assert_eq!(phone.hear("watch")["on"], false);

    let heard = Heard::default();
    let watch = phones.watch(&id('a'), heard.listener());
    assert_eq!(phone.hear("watch")["on"], true);
    for number in 1..=20 {
        phone.send_live(number, &jpeg(1280, 720, 100_000 + number as usize));
        phone.live_on(Duration::from_millis(10));
    }
    phone.until("the last picture", |_| heard.last() == jpeg(1280, 720, 100_020));
    assert_eq!(phone.told.pop().unwrap(), json!({ "t": "got", "n": 20 }));

    let taken = take(&watch);
    let number = phone.hear("take")["n"].as_u64().unwrap() as u32;
    let still = jpeg(3840, 2160, 3_000_000);
    phone.send_still(number, &still);
    phone.live_on(Duration::from_millis(500));
    assert_eq!(taken.recv_timeout(SOON).unwrap().unwrap().jpeg, still);

    drop(watch);
    assert_eq!(phone.hear("watch")["on"], false);
    assert!(heard.failures().is_empty());
    drop(phones);
    phone.hear("bye");
}

#[test]
fn stills_come_back_in_order_and_each_once() {
    let phones = start();
    let mut phone = FakePhone::join(&address(&phones), 'a', "x");
    let watch = phones.watch(&id('a'), Heard::default().listener());
    let (send, taken) = std::sync::mpsc::channel();
    for index in 0..6 {
        let send = send.clone();
        watch.take(Box::new(move |result| send.send((index, result)).unwrap()));
    }
    drop(send);
    for index in 0..6 {
        let number = phone.hear("take")["n"].as_u64().unwrap() as u32;
        if index % 3 == 1 {
            phone.say_after_stills(json!({ "t": "nostill", "n": number, "camera": "hidden" }));
        } else {
            phone.send_still(number, &jpeg(1920, 1080, 1000 + index));
            // The same once more, and one that nobody asked for.
            phone.send_still(number, &jpeg(1920, 1080, 5));
            phone.send_still(1_000_000, &jpeg(1920, 1080, 5));
        }
    }
    phone.live_on(Duration::from_millis(500));
    for expected in 0..6 {
        let (index, result) = taken.recv_timeout(SOON).unwrap();
        assert_eq!(index, expected);
        match result {
            Ok(photo) => assert_eq!(photo.jpeg, jpeg(1920, 1080, 1000 + index)),
            Err(why) => assert_eq!(why, words::no_still(wire::CameraState::Hidden)),
        }
    }
    assert!(taken.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn a_still_that_does_not_come_fails_in_time() {
    let phones = Phones::start_with(Options::default(), no_wake(), HASTY);
    let mut phone = FakePhone::join(&address(&phones), 'a', "x");
    let watch = phones.watch(&id('a'), Heard::default().listener());
    let (never, half, good) = (take(&watch), take(&watch), take(&watch));
    let mut numbers = Vec::new();
    for _ in 0..3 {
        numbers.push(phone.hear("take")["n"].as_u64().unwrap() as u32);
    }
    phone.live_on(Duration::from_millis(900));
    assert_eq!(never.recv_timeout(SOON).unwrap().unwrap_err(), words::SLOW_STILL);
    phone.send_part_of_still(numbers[1], &jpeg(100, 100, 100_000), 2);
    phone.live_on(Duration::from_millis(900));
    assert_eq!(half.recv_timeout(SOON).unwrap().unwrap_err(), words::SLOW_STILL);
    // The one after them has its own time.
    phone.send_still(numbers[2], &jpeg(100, 100, 100_000));
    phone.live_on(Duration::from_millis(100));
    assert!(good.recv_timeout(SOON).unwrap().is_ok());
}

#[test]
fn a_still_ends_with_the_watch_the_phone_and_everything() {
    let phones = start();
    let url = address(&phones);
    let mut phone = FakePhone::join(&url, 'a', "x");
    let heard = Heard::default();

    let watch = phones.watch(&id('a'), heard.listener());
    let taken = take(&watch);
    phone.hear("take");
    drop(watch);
    assert_eq!(taken.recv_timeout(SOON).unwrap().unwrap_err(), words::NOT_WANTED);

    let watch = phones.watch(&id('a'), heard.listener());
    let taken = take(&watch);
    phone.hear("take");
    phone.say(json!({ "t": "bye" }));
    assert_eq!(taken.recv_timeout(SOON).unwrap().unwrap_err(), words::LOST_STILL);
    failure(&heard, words::LOST);
    connected(&phones, 0, 5);
    // Nobody is there to take one.
    assert_eq!(take(&watch).recv_timeout(SOON).unwrap().unwrap_err(), words::NOT_THERE);

    let mut phone = FakePhone::join(&url, 'a', "x");
    let taken: Vec<_> = (0..5).map(|_| take(&watch)).collect();
    phone.hear("take");
    drop(phones);
    let late = take(&watch);
    for taken in taken {
        taken.recv_timeout(SOON).unwrap().unwrap_err();
        assert!(taken.recv_timeout(SOON).is_err(), "called twice");
    }
    assert_eq!(late.recv_timeout(SOON).unwrap().unwrap_err(), news::STOPPED);
}

#[test]
fn a_phone_that_comes_back_is_the_same_and_goes_on() {
    let phones = start();
    let url = address(&phones);
    let heard = Heard::default();
    let _watch = phones.watch(&id('a'), heard.listener());
    failure(&heard, words::NOT_THERE);

    // The watch was there first.
    let mut first = FakePhone::join(&url, 'a', "iPhone");
    let mut other = FakePhone::join(&url, 'b', "iPhone");
    let names: Vec<_> = connected(&phones, 2, 5).into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["iPhone", "iPhone 2"]);
    assert_eq!(first.hear("watch")["on"], true);
    assert_eq!(other.hear("watch")["on"], false);
    first.send_live(1, &jpeg(640, 360, 1));
    first.until("a picture", |_| heard.pictures() == 1);

    // Another page of the same phone takes over, without a gap in between.
    let mut second = FakePhone::join(&url, 'a', "iPhone");
    first.hear("replaced");
    assert_eq!(second.hear("watch")["on"], true);
    second.send_live(1, &jpeg(640, 360, 2));
    second.until("a picture", |_| heard.pictures() == 2);
    assert_eq!(connected(&phones, 2, 1)[0].name, "iPhone");
    assert_eq!(heard.failures(), [words::NOT_THERE]);

    // Now it just falls silent.
    second.alive = false;
    second.live_on(Duration::from_secs(5));
    failure(&heard, words::LOST);
    let mut third = FakePhone::join(&url, 'a', "iPhone");
    third.send_live(1, &jpeg(640, 360, 3));
    third.until("a picture", |_| heard.pictures() == 3);
}

#[test]
fn a_short_cut_heals_by_itself() {
    let phones = start();
    let mut phone = FakePhone::join(&address(&phones), 'a', "x");
    let heard = Heard::default();
    let _watch = phones.watch(&id('a'), heard.listener());
    phone.hear("watch");
    phones.orders.as_ref().unwrap().send(Order::Cut(true));
    phone.live_on(Duration::from_secs(6));
    connected(&phones, 0, 1);
    failure(&heard, words::LOST);
    phones.orders.as_ref().unwrap().send(Order::Cut(false));
    phone.live_on(Duration::from_secs(4));
    connected(&phones, 1, 1);
    phone.send_live(1, &jpeg(640, 360, 3));
    phone.until("a picture", |_| heard.pictures() == 1);
}

#[test]
fn says_what_is_wrong_with_the_camera() {
    let phones = Phones::start_with(Options::default(), no_wake(), HASTY);
    let mut phone = FakePhone::join(&address(&phones), 'a', "x");
    let heard = Heard::default();
    let _watch = phones.watch(&id('a'), heard.listener());
    phone.live_on(Duration::from_millis(1300));
    failure(&heard, words::NO_PICTURES);
    phone.live_on(Duration::from_millis(1300));
    assert_eq!(heard.failures().len(), 1, "says it again and again");
    for _ in 0..3 {
        phone.say(json!({ "t": "camera", "camera": "hidden" }));
    }
    phone.live_on(Duration::from_millis(1300));
    let hidden = words::camera(wire::CameraState::Hidden).unwrap();
    assert_eq!(heard.failures(), [words::NO_PICTURES, hidden]);
    // Somebody else who begins to watch wants to know as well.
    let other = Heard::default();
    let _other = phones.watch(&id('a'), other.listener());
    failure(&other, hidden);
}

#[test]
fn two_watch_the_same_phone() {
    let phones = start();
    let mut phone = FakePhone::join(&address(&phones), 'a', "x");
    let (one, two) = (Heard::default(), Heard::default());
    let first = phones.watch(&id('a'), one.listener());
    let second = phones.watch(&id('a'), two.listener());
    phone.live_on(Duration::from_millis(100));
    phone.send_live(1, &jpeg(640, 360, 3));
    phone.until("a picture for both", |_| one.pictures() + two.pictures() == 2);
    phone.hear("got");
    phone.told.clear();
    drop(first);
    phone.live_on(Duration::from_millis(200));
    assert!(phone.told.is_empty(), "stopped although somebody watches");
    drop(second);
    assert_eq!(phone.hear("watch")["on"], false);
}

#[test]
fn the_app_may_do_anything_when_it_is_called() {
    let phones = Arc::new(start());
    let mut phone = FakePhone::join(&address(&phones), 'a', "x");
    let (its, mine) = (phones.clone(), Heard::default());
    let inner = mine.listener();
    let kept = Arc::new(std::sync::Mutex::new(None));
    let its_watch = kept.clone();
    let watch = phones.watch(
        &id('a'),
        Arc::new(move |news| {
            its.phones();
            its.invitation();
            drop(its.watch("nobody", Arc::new(|_| {})));
            // Drops the watch whose listener this is.
            its_watch.lock().unwrap().take();
            inner(news);
        }),
    );
    *kept.lock().unwrap() = Some(watch);
    phone.live_on(Duration::from_millis(100));
    phone.send_live(1, &jpeg(640, 360, 3));
    phone.until("a picture", |_| mine.pictures() == 1);
    let on: Vec<_> = (0..3).map(|_| phone.hear("watch")["on"] == true).collect();
    assert_eq!(on, [false, true, false]);
}

/// Bad things over the data channels end the connection of this phone and nothing else.
#[test]
fn nonsense_ends_only_the_connection_it_came_from() {
    let phones = start();
    let url = address(&phones);
    let mut good = FakePhone::join(&url, 'g', "good");
    type Bad = fn(&mut FakePhone);
    let bad: [Bad; 10] = [
        |p| p.send_raw_live(b"x"),
        |p| p.send_raw_live(&[0xff; 60_000]),
        |p| p.send_live(1, &jpeg(60_000, 60_000, 10)),
        |p| p.send_live(1, &vec![7; 3_000_000]),
        |p| p.send_raw_still(b"\0\0\0\x01\0\x05\0\x06hello"),
        |p| p.send_still(1, &jpeg(40_000, 40_000, 10)),
        |p| p.send_control(b"{"),
        |p| p.send_control(&[b'['; 100_000]),
        |p| p.say_after_stills(json!([1, 2, 3])),
        |p| p.open_another_channel("surprise"),
    ];
    for (number, spoil) in bad.into_iter().enumerate() {
        let mut phone = FakePhone::join(&url, 'b', "bad");
        connected(&phones, 2, 5);
        spoil(&mut phone);
        phone.live_on(Duration::from_millis(100));
        connected(&phones, 1, 5);
        good.live_on(Duration::from_millis(100));
        assert_eq!(phones.phones()[0].name, "good", "after {number}");
    }
    // Harmless: unknown words, and pictures that nobody wants.
    good.say(json!({ "t": "news from the future" }));
    good.send_live(1, &jpeg(640, 360, 3));
    good.send_still(1, &jpeg(640, 360, 3));
    good.live_on(Duration::from_millis(300));
    assert_eq!(connected(&phones, 1, 1).len(), 1);
}

#[test]
fn bad_offers_are_refused() {
    let phones = start();
    let url = address(&phones);
    let ask = |change: &dyn Fn(String) -> String| FakePhone::ask_to_join(&url, 'a', "x", change);
    let status = |change: &dyn Fn(String) -> String| ask(change).err().map(|(status, _)| status);
    assert_eq!(status(&|_| String::new()), Some(400));
    assert_eq!(status(&|_| "v=0\r\nm=application 9\r\n".into()), Some(400));
    assert_eq!(status(&|sdp| sdp.replace("a=fingerprint", "a=nothing")), Some(400));
    // Damaged in all kinds of places: refused or not, but nothing breaks.
    for at in (0..600).step_by(7) {
        let _ = ask(&|mut sdp| {
            let at = at.min(sdp.len() - 1);
            if sdp.is_char_boundary(at) && sdp.is_char_boundary(at + 1) {
                sdp.replace_range(at..=at, "\u{7f}");
            }
            sdp
        });
    }
    // Names instead of addresses, as browsers give them before they may use the camera. The
    // phone is then found by where its packets come from.
    let hide = |sdp: String| {
        sdp.lines()
            .map(|line| match line.starts_with("a=candidate") {
                true => line.replace("127.0.0.1", "3b2f1c1e-1111-4222-8333-944445555666.local") + "\r\n",
                false => line.to_owned() + "\r\n",
            })
            .collect()
    };
    let mut phone = ask(&hide).unwrap();
    phone.hear("watch");
    connected(&phones, 1, 5);
}

#[test]
fn only_so_many_phones() {
    let phones = Phones::start_with(Options::default(), no_wake(), HASTY);
    let url = address(&phones);
    let mut there: Vec<_> = "abcdefgh".chars().map(|c| FakePhone::join(&url, c, "x")).collect();
    connected(&phones, 8, 5);
    let ninth = FakePhone::ask_to_join(&url, 'i', "x", &|sdp| sdp).err().unwrap();
    assert_eq!(ninth, (429, json!({ "error": "full" })));
    // One that is here already may connect again.
    drop(FakePhone::join(&url, 'c', "x"));
    there[0].say(json!({ "t": "bye" }));
    until("a free place", 5, || {
        FakePhone::ask_to_join(&url, 'i', "x", &|sdp| sdp).ok()
    });
    // Those who ask and never come make room again.
    std::thread::sleep(Duration::from_millis(1500));
    let (_, answer) = post(&url, "{}");
    assert_eq!(answer["error"], "nonsense");
}

#[test]
fn starting_and_stopping_is_quick_and_leaves_nothing() {
    let begun = Instant::now();
    let phones = start();
    assert!(begun.elapsed() < Duration::from_millis(300));
    let url = address(&phones);
    let watch = phones.watch("nobody", Arc::new(|_| {}));
    let begun = Instant::now();
    drop(phones);
    drop(watch);
    assert!(begun.elapsed() < Duration::from_millis(50));
    let host = url.trim_start_matches("https://").split('/').next().unwrap().to_owned();
    until("a closed door", 5, || std::net::TcpStream::connect(&host).is_err().then_some(()));
}

#[test]
fn without_a_network_it_says_so_and_goes_on_when_there_is_one() {
    use std::sync::atomic::AtomicBool;
    static THERE: AtomicBool = AtomicBool::new(false);
    let setup = Setup {
        addresses: || match THERE.load(Ordering::Relaxed) {
            true => (LOOPBACK.addresses)(),
            false => Vec::new(),
        },
        ..HASTY
    };
    let phones = Phones::start_with(Options::default(), no_wake(), setup);
    until("a failure", 5, || {
        (phones.invitation() == Invitation::Failed(words::NO_NETWORK.into())).then_some(())
    });
    THERE.store(true, Ordering::Relaxed);
    let mut phone = FakePhone::join(&address(&phones), 'a', "x");
    phone.hear("watch");
}

#[cfg(unix)]
mod with_a_tunnel {
    use super::*;
    use crate::testing::{FakeCloudflared, is_running};

    const QUICK: Setup = Setup {
        tunnel: Duration::from_millis(800),
        retry: [Duration::from_millis(100); 5],
        ..HASTY
    };

    fn start(fake: &FakeCloudflared) -> Phones {
        let options = Options { cloudflared: Some(fake.program()) };
        Phones::start_with(options, no_wake(), QUICK)
    }

    #[track_caller]
    fn invited(phones: &Phones, check: impl Fn(&str, bool, Option<&str>) -> bool) -> String {
        until("another invitation", 10, || match phones.invitation() {
            Invitation::Ready { url, warns, note, .. } if check(&url, warns, note.as_deref()) => Some(url),
            _ => None,
        })
    }

    #[test]
    fn the_address_follows_the_tunnel() {
        let fake = FakeCloudflared::new("follows", "address words-$n; registered; stay");
        let phones = start(&fake);
        assert_eq!(phones.invitation(), Invitation::Starting);
        let first = invited(&phones, |url, warns, note| {
            url.starts_with("https://words-1.trycloudflare.com/") && !warns && note.is_none()
        });
        // The secret stays the same when the tunnel is another one.
        let (pid, _) = fake.starts().pop().unwrap();
        std::process::Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap();
        let second = invited(&phones, |url, warns, note| {
            url.starts_with("https://words-2.trycloudflare.com/") && !warns && note.is_none()
        });
        assert_eq!(first.split('/').nth(3), second.split('/').nth(3));
        let (pid, _) = fake.starts().pop().unwrap();
        drop(phones);
        until("the end of cloudflared", 5, || (!is_running(pid)).then_some(()));
        assert_eq!(fake.starts().len(), 2);
    }

    #[test]
    fn goes_on_without_one_that_fails_and_takes_it_when_it_works() {
        let fake = FakeCloudflared::new(
            "later",
            "if [ ! -e works ]; then echo 'ERR failed to request quick Tunnel' >&2; exit 1; fi; address at-last; registered; stay",
        );
        let phones = start(&fake);
        let direct = invited(&phones, |url, warns, note| {
            url.starts_with("https://127.0.0.1:") && warns && note == Some(words::NO_TUNNEL)
        });
        // It is a real address.
        let mut phone = FakePhone::join(&direct, 'a', "x");
        std::fs::write(fake.folder.join("works"), "").unwrap();
        invited(&phones, |url, warns, _| url.starts_with("https://at-last.") && !warns);
        // The phone stays, and learns where to connect the next time.
        let home = phone.hear("home")["url"].as_str().unwrap().to_owned();
        assert!(home.starts_with("https://at-last.trycloudflare.com/") && home.ends_with('/'));
        connected(&phones, 1, 1);
    }

    #[test]
    fn does_not_wait_forever_for_a_slow_one() {
        let fake = FakeCloudflared::new("slow", "sleep 2; address slow; registered; stay");
        let phones = start(&fake);
        invited(&phones, |_, warns, note| warns && note == Some(words::NO_TUNNEL));
        invited(&phones, |url, warns, _| url.starts_with("https://slow.") && !warns);
        assert_eq!(fake.starts().len(), 1, "was not given the time");
    }

    #[test]
    fn a_program_that_is_not_there() {
        let options = Options { cloudflared: Some("/nowhere/cloudflared".into()) };
        let phones = Phones::start_with(options, no_wake(), QUICK);
        invited(&phones, |_, warns, note| warns && note.is_some());
    }
}
