//! A camera from end to end, with the stand-in for libgphoto2.

use std::sync::Mutex;
use std::sync::mpsc::{TryRecvError, channel};
use std::time::{Duration, Instant};

use super::*;
use crate::fake::{Fake, Opened, answer, text, until};
use crate::{usb, words};

/// How long dropping a camera may take: it only signals.
const AT_ONCE: Duration = Duration::from_millis(50);

/// Takes some photos in a row and checks that each is the one that was asked for.
fn take_in_order(fake: &Fake, count: usize) {
    let opened = fake.open();
    let answers: Vec<_> = (0..count).map(|_| opened.start()).collect();
    for (number, photo) in answers.iter().enumerate() {
        let photo = answer(photo).unwrap();
        assert_eq!(text(&photo.jpeg), format!("photo {}", number + 1));
    }
    drop(opened);
    fake.check();
    assert_eq!(fake.get("photos"), count as i32);
}

#[test]
fn live_view_runs_and_goes_on_after_a_photo() {
    let fake = Fake::canon(&[]);
    let opened = fake.open();
    assert!(text(&opened.picture()).starts_with("live "));
    assert_eq!(text(&opened.take().unwrap().jpeg), "photo 1");
    while opened.news.try_recv().is_ok() {}
    assert!(text(&opened.picture()).starts_with("live "));
    drop(opened);
    fake.check();
    // Freed as soon as it was copied.
    assert_eq!(fake.get("deleted"), 1);
}

#[test]
fn photos_asked_for_at_once_come_in_order() {
    take_in_order(&Fake::canon(&[]), 20);
}

#[test]
fn photos_are_right_with_raw_files_in_any_order() {
    for kind in [2, 3] {
        for late in [0, 5, 60] {
            for vendor in [usb::CANON, usb::NIKON, usb::SONY + 1] {
                let settings = [("kind", kind), ("second file ms", late)];
                let fake = Fake::new(vendor, &settings);
                take_in_order(&fake, 6);
                assert_eq!(fake.get("raw downloads"), 0);
            }
        }
    }
}

#[test]
fn nothing_is_deleted_from_a_card() {
    // The camera has no choice of where photos go, so they go to the card.
    for kind in [0, 2, 3] {
        let fake = Fake::canon(&[("to card", 1), ("no target", 1), ("kind", kind)]);
        take_in_order(&fake, 8);
        assert_eq!(fake.get("deleted"), 0);
    }
}

#[test]
fn fujifilm_buffer_is_emptied_so_that_the_live_view_comes_back() {
    for kind in [0, 2, 3] {
        let fake = Fake::new(usb::FUJIFILM, &[("to buffer", 1), ("kind", kind)]);
        let opened = fake.open();
        for number in 1..5 {
            let photo = opened.take().unwrap();
            assert_eq!(text(&photo.jpeg), format!("photo {number}"));
            while opened.news.try_recv().is_ok() {}
            opened.picture();
        }
        drop(opened);
        fake.check();
        assert_eq!(fake.get("deleted"), if kind == 0 { 4 } else { 8 });
    }
}

#[test]
fn a_folder_like_the_fujifilm_buffer_that_is_a_card_is_left_alone() {
    let settings = [("to buffer", 1), ("buffer is a card", 1), ("no preview", 1)];
    let fake = Fake::new(usb::FUJIFILM, &settings);
    let opened = fake.open();
    opened.take().unwrap();
    drop(opened);
    fake.check();
    assert_eq!(fake.get("deleted"), 0);
}

#[test]
fn photos_go_to_the_memory_of_the_camera_and_the_setting_is_put_back() {
    let fake = Fake::canon(&[("target", 1)]);
    let opened = fake.open();
    opened.picture();
    assert_eq!(fake.get("target"), 0);
    opened.take().unwrap();
    drop(opened);
    fake.check();
    assert_eq!(fake.get("target"), 1);

    // And is not touched if it was right.
    let fake = Fake::canon(&[]);
    fake.open().picture();
    fake.check();
    assert_eq!(fake.get("settings"), 0);
}

#[test]
fn only_a_raw_file_is_an_error_that_says_what_to_do() {
    let fake = Fake::canon(&[("kind", 1)]);
    let opened = fake.open();
    assert_eq!(opened.take().unwrap_err(), words::ONLY_RAW);
    // As told.
    fake.set("kind", 0);
    assert_eq!(text(&opened.take().unwrap().jpeg), "photo 2");
    drop(opened);
    fake.check();
    assert_eq!(fake.get("raw downloads"), 0);
}

#[test]
fn a_file_that_is_not_a_jpeg_is_an_error() {
    let fake = Fake::canon(&[("heif", 1)]);
    let opened = fake.open();
    assert_eq!(opened.take().unwrap_err(), words::NOT_JPEG);
    drop(opened);
    fake.check();
}

#[test]
fn autofocus_that_fails_is_explained_and_the_camera_goes_on() {
    let fake = Fake::canon(&[("no focus", 1)]);
    let opened = fake.open();
    assert_eq!(opened.take().unwrap_err(), words::NO_FOCUS);
    fake.set("no focus", 0);
    assert_eq!(text(&opened.take().unwrap().jpeg), "photo 1");
}

#[test]
fn a_late_raw_file_does_not_hide_why_the_next_photo_failed() {
    let fake = Fake::canon(&[("kind", 3), ("second file ms", 13)]);
    let opened = fake.open();
    for _ in 0..5 {
        fake.set("no focus", 0);
        opened.take().unwrap();
        fake.set("no focus", 1);
        assert_eq!(opened.take().unwrap_err(), words::NO_FOCUS);
    }
}

#[test]
fn a_photo_is_found_even_if_the_camera_reports_a_failure() {
    take_in_order(&Fake::canon(&[("fails but takes", 1)]), 5);
}

#[test]
fn a_busy_camera_is_asked_again() {
    let fake = Fake::canon(&[("busy", 4), ("download errors", 3)]);
    take_in_order(&fake, 3);

    let fake = Fake::canon(&[("busy", 1_000_000)]);
    let error = fake.open().take().unwrap_err();
    assert!(error.contains("busy"), "{error}");
}

#[test]
fn a_camera_that_talks_all_the_time_still_works() {
    take_in_order(&Fake::canon(&[("talks", 1), ("kind", 2)]), 4);
    take_in_order(&Fake::canon(&[("never waits", 1), ("kind", 2)]), 4);
    take_in_order(&Fake::canon(&[("settings changed", 3000)]), 4);
}

#[test]
fn photos_made_with_the_button_of_the_camera_are_cleared_away() {
    for vendor in [usb::CANON, usb::SONY + 1] {
        let fake = Fake::new(vendor, &[]);
        let opened = fake.open();
        for number in 1..6 {
            fake.set("button", 2);
            fake.wait_for("button", 0);
            let photo = opened.take().unwrap();
            assert_eq!(text(&photo.jpeg), format!("photo {number}"));
        }
        drop(opened);
        fake.check();
        assert_eq!(fake.get("deleted"), 15);
    }
}

#[test]
fn a_photo_made_with_the_button_of_a_fujifilm_is_not_deleted() {
    let settings = [("to buffer", 1), ("kind", 3), ("button", 1)];
    let mut fake = Fake::new(usb::FUJIFILM, &settings);
    // Until it is gone there is no live view.
    fake.pace.patience = Duration::from_secs(20);
    let opened = fake.open();
    fake.wait_for("button", 0);
    assert_eq!(text(&opened.take().unwrap().jpeg), "photo 1");
    drop(opened);
    fake.check();
    // Only the two files of the photo that was asked for.
    assert_eq!(fake.get("deleted"), 2);
    assert_eq!(fake.get("files"), 3);
}

#[test]
fn system_programs_let_go_of_the_camera() {
    let fake = Fake::canon(&[("held", 1), ("claim errors", 3)]);
    let opened = fake.open();
    opened.picture();
    assert_eq!(fake.get("freed"), 4);
    drop(opened);
    fake.check();
}

#[test]
fn nobody_is_disturbed_if_the_camera_is_free() {
    let fake = Fake::canon(&[]);
    fake.open().picture();
    fake.check();
    assert_eq!(fake.get("freed"), 0);
}

#[test]
fn an_app_that_has_the_camera_is_named() {
    let fake = Fake::canon(&[("held", 1), ("held by app", 1)]);
    let error = fake.open().failure();
    assert!(error.contains("Quit EOS Utility"), "{error}");
    fake.check();
}

#[test]
fn a_camera_that_was_left_in_a_mess_is_reset() {
    let fake = Fake::canon(&[("confused", 1)]);
    let opened = fake.open();
    opened.picture();
    assert_eq!(fake.get("resets"), 1);
    assert_eq!(text(&opened.take().unwrap().jpeg), "photo 1");
}

#[test]
fn a_camera_without_live_view_says_so_and_takes_photos() {
    let fake = Fake::canon(&[("no preview", 1)]);
    let opened = fake.open();
    assert!(opened.picture() == session::NO_LIVE_VIEW);
    for number in 1..4 {
        assert_eq!(
            text(&opened.take().unwrap().jpeg),
            format!("photo {number}")
        );
    }
    assert!(opened.news.try_recv().is_err());
    // Noticed although nothing is asked of it.
    fake.set("gone", -52);
    assert_eq!(opened.failure(), words::GONE);
}

#[test]
fn a_camera_that_can_do_nothing_says_what_to_set() {
    let mut fake = Fake::new(usb::NIKON, &[("no preview", 1)]);
    fake.device.product = 2;
    let error = fake.open().failure();
    assert!(error.contains("cannot be controlled"), "{error}");

    let error = Fake::new(usb::SONY, &[]).open().failure();
    assert!(error.contains("PC Remote"), "{error}");
}

#[test]
fn a_model_that_libgphoto2_does_not_know_works() {
    let mut fake = Fake::canon(&[]);
    fake.device.product = 0xffff;
    take_in_order(&fake, 2);
}

#[test]
fn unplugging_during_the_live_view_is_reported_once() {
    for code in [-52, -7, -10, -1] {
        let fake = Fake::canon(&[]);
        let opened = fake.open();
        opened.picture();
        fake.set("gone", code);
        assert_eq!(opened.failure(), words::GONE);
        // Photos are still answered.
        assert_eq!(opened.take().unwrap_err(), words::GONE);
        assert!(opened.news.try_recv().is_err(), "nothing follows a failure");
        drop(opened);
        fake.check();
    }
}

#[test]
fn unplugging_during_a_photo_answers_all_photos_then_fails() {
    let fake = Fake::canon(&[("unplug in capture", 1), ("capture ms", 20)]);
    let opened = fake.open();
    let photos: Vec<_> = (0..3).map(|_| opened.start()).collect();
    for photo in &photos {
        assert_eq!(answer(photo).unwrap_err(), words::GONE);
    }
    assert_eq!(opened.failure(), words::GONE);
    fake.wait_for("open", 0);
}

#[test]
fn short_trouble_with_the_live_view_is_passed_over() {
    let fake = Fake::canon(&[("preview errors", 3), ("empty previews", 3)]);
    let opened = fake.open();
    opened.picture();
    assert_eq!(fake.get("opened"), 1);
}

#[test]
fn longer_trouble_makes_it_open_the_camera_again() {
    let fake = Fake::canon(&[]);
    let opened = fake.open();
    opened.picture();
    // Not a number of errors: on a slow computer some would be left for the next one.
    fake.set("bad connections", 1);
    fake.wait_for("opened", 2);
    while opened.news.try_recv().is_ok() {}
    opened.picture();
    assert_eq!(text(&opened.take().unwrap().jpeg), "photo 1");
    drop(opened);
    fake.check();

    let fake = Fake::canon(&[("preview errors", 1_000_000), ("battery empty", 1)]);
    let error = fake.open().failure();
    assert!(error.contains("battery is empty"), "{error}");
    assert_eq!(fake.get("opened"), 2);
    fake.check();
}

#[test]
fn a_call_that_hangs_is_reported_and_the_camera_can_be_opened_again() {
    for hang in ["preview", "capture", "event", "download", "delete"] {
        let hang = format!("hang in {hang}");
        let fake = Fake::canon(&[]);
        let opened = fake.open();
        opened.picture();
        fake.set(&hang, 1);
        // It would not get that far with a photo to take.
        if hang != "hang in preview" {
            let photos = [opened.start(), opened.start()];
            let first = answer(&photos[0]);
            // This happens only when the first photo is already there.
            if hang != "hang in delete" {
                assert_eq!(first.unwrap_err(), words::NO_ANSWER);
            }
            assert_eq!(answer(&photos[1]).unwrap_err(), words::NO_ANSWER);
        }
        assert_eq!(opened.failure(), words::NO_ANSWER);
        let started = Instant::now();
        drop(opened);
        assert!(started.elapsed() < AT_ONCE);

        // The next one waits until the call returns, as it does when the camera is turned off.
        let next = fake.open();
        fake.set(&hang, 0);
        next.picture();
        drop(next);
        fake.check();
    }
}

#[test]
fn a_camera_that_hangs_for_good_does_not_make_the_next_one_wait_long() {
    let fake = Fake::canon(&[("hang in open", 1)]);
    let opened = fake.open();
    assert_eq!(opened.failure(), words::NO_ANSWER);
    let started = Instant::now();
    assert_eq!(fake.open().failure(), words::STILL_BUSY);
    assert!(started.elapsed() < Duration::from_secs(4));
    fake.set("hang in open", 0);
    fake.check();
}

#[test]
fn dropping_never_waits_and_the_camera_can_be_opened_at_once() {
    let fake = Fake::canon(&[("slow close", 30), ("slow open", 10)]);
    for number in 0..10 {
        let opened = fake.open();
        if number % 2 == 0 {
            opened.picture();
        }
        let started = Instant::now();
        drop(opened);
        assert!(started.elapsed() < AT_ONCE);
    }
    fake.open().picture();
    fake.check();
}

#[test]
fn dropping_during_a_photo_finishes_it_and_answers_the_others() {
    let fake = Fake::canon(&[("capture ms", 100)]);
    let opened = fake.open();
    let photos: Vec<_> = (0..3).map(|_| opened.start()).collect();
    fake.wait_for("tries", 1);
    until("the photo to begin", || {
        opened.camera.line.next_is_waiting(2)
    });
    drop(opened);
    assert_eq!(text(&answer(&photos[0]).unwrap().jpeg), "photo 1");
    assert_eq!(answer(&photos[1]).unwrap_err(), words::CLOSED);
    assert_eq!(answer(&photos[2]).unwrap_err(), words::CLOSED);
    fake.check();
    assert_eq!(fake.get("photos"), 1);
}

#[test]
fn dropping_while_somebody_else_has_the_camera_gives_up() {
    let mut fake = Fake::canon(&[("held", 1), ("held by app", 1)]);
    fake.pace.retry = Duration::from_secs(3);
    let opened = fake.open();
    fake.wait_for("tries", 1);
    let started = Instant::now();
    drop(opened.camera);
    // The listener is let go of when the threads have ended.
    until("the end", || {
        matches!(opened.news.try_recv(), Err(TryRecvError::Disconnected))
    });
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_slow_listener_gets_the_newest_picture_and_every_photo() {
    let fake = Fake::canon(&[]);
    let (tell, news) = channel();
    let listener: Listener = Arc::new(move |news| {
        std::thread::sleep(Duration::from_millis(30));
        let _ = tell.send(news);
    });
    let camera = Camera::open_in(Arc::new(fake.clone()), &fake.id(), listener);
    for _ in 0..5 {
        let News::Picture(jpeg) = news.recv().unwrap() else {
            panic!("failed");
        };
        let shown: i32 = text(&jpeg)[5..].parse().unwrap();
        // One may wait while another is shown.
        let newest = fake.get("previews");
        assert!(
            newest - shown < 90,
            "picture {shown} when there were {newest}"
        );
    }
    drop(camera);
    fake.check();
}

#[test]
fn the_camera_may_be_used_and_dropped_from_a_callback() {
    let fake = Fake::canon(&[]);
    let slot: Arc<Mutex<Option<Camera>>> = Arc::default();
    let (tell, done) = channel();
    let opened = fake.open();
    let (its_slot, its_tell) = (slot.clone(), tell.clone());
    let first = Box::new(move |result: Result<Photo, String>| {
        assert!(result.is_ok());
        let its_camera = its_slot.clone();
        let second = Box::new(move |result: Result<Photo, String>| {
            assert!(result.is_ok());
            its_camera.lock().unwrap().take();
            its_tell.send(()).unwrap();
        });
        let slot = its_slot.lock().unwrap();
        slot.as_ref().unwrap().take(second);
    });
    let mut guard = slot.lock().unwrap();
    opened.camera.take(first);
    *guard = Some(opened.camera);
    drop(guard);
    done.recv_timeout(Duration::from_secs(10)).unwrap();
    fake.check();
}

#[test]
fn a_panic_in_a_callback_harms_nothing() {
    let fake = Fake::canon(&[]);
    let world = Arc::new(fake.clone());
    let camera = Camera::open_in(world, &fake.id(), Arc::new(|_| panic!("listener")));
    camera.take(Box::new(|_| panic!("taken")));
    let (tell, answer) = channel();
    camera.take(Box::new(move |result| tell.send(result).unwrap()));
    let photo = answer.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(text(&photo.unwrap().jpeg), "photo 2");
}

#[test]
fn a_camera_that_is_not_there_fails() {
    let fake = Fake::canon(&[("gone", -52)]);
    assert_eq!(fake.open().failure(), words::NOT_CONNECTED);
}

/// Everything that can go wrong now and then, all at once. Run with `--ignored` for the long
/// version.
fn many_photos(count: usize) -> usize {
    let fake = Fake::canon(&[
        ("preview size", 60_000),
        ("photo size", 3_000_000),
        ("kind", 3),
        ("second file ms", 3),
    ]);
    let opened = fake.open();
    let mut before = 0;
    let mut most = 0;
    for number in 1..=count {
        match number % 7 {
            0 => fake.set("busy", 2),
            3 => fake.set("download errors", 2),
            5 => fake.set("preview errors", 2),
            _ => {}
        }
        // Sometimes the user is quicker than the camera.
        let (first, second) = (opened.start(), opened.start());
        for (add, photo) in [(0, first), (1, second)] {
            let jpeg = answer(&photo).unwrap().jpeg;
            assert_eq!(text(&jpeg), format!("photo {}", 2 * number - 1 + add));
            assert_eq!(jpeg.len(), 3_000_000);
        }
        while opened.news.try_recv().is_ok() {}
        opened.picture();
        let memory = resident();
        if number == count / 4 {
            before = memory;
        }
        most = most.max(memory);
    }
    drop(opened);
    fake.check();
    assert_eq!(fake.get("photos"), 2 * count as i32);
    assert_eq!(fake.get("deleted"), 4 * count as i32);
    most.saturating_sub(before)
}

/// Kilobytes of memory that this program uses.
pub fn resident() -> usize {
    let mut ps = std::process::Command::new("ps");
    ps.args(["-o", "rss=", "-p", &std::process::id().to_string()]);
    let text = String::from_utf8(ps.output().unwrap().stdout).unwrap();
    text.trim().parse().unwrap()
}

#[test]
fn many_photos_with_live_view() {
    many_photos(20);
}

#[test]
#[ignore = "takes a while; memory can only be watched if no other test runs"]
fn a_thousand_photos_need_no_more_memory_than_a_few() {
    let grown = many_photos(500);
    assert!(grown < 30_000, "grew by {grown} KB");
}

// ---- Several cameras at once ----

/// Two of the same model, and one of another maker.
fn three() -> [Fake; 3] {
    [Fake::canon(&[]), Fake::canon(&[("kind", 2)]), Fake::new(usb::NIKON, &[("second file ms", 5)])]
}

#[test]
fn several_cameras_take_photos_at_the_same_moment() {
    let fakes = three();
    let opened: Vec<_> = fakes.iter().map(Fake::open).collect();
    opened.iter().for_each(|o| assert!(text(&o.picture()).starts_with("live ")));
    for round in 1..=40 {
        let photos: Vec<_> = opened.iter().map(Opened::start).collect();
        for photo in &photos {
            assert_eq!(text(&answer(photo).unwrap().jpeg), format!("photo {round}"));
        }
    }
    drop(opened);
    for fake in &fakes {
        fake.check();
        assert_eq!((fake.get("photos"), fake.get("freed")), (40, 0));
    }
}

#[test]
fn trouble_with_one_camera_does_not_disturb_the_others() {
    let [good, lost, dropped] = three();
    let steady = good.open();
    let (unplugged, closed) = (lost.open(), dropped.open());
    unplugged.picture();
    closed.picture();
    let photos: Vec<_> = (0..30).map(|_| steady.start()).collect();
    lost.set("gone", -52);
    assert_eq!(unplugged.failure(), words::GONE);
    drop(closed);

    // Another is opened in the middle of it, and a system program has to let go of that one.
    let late = Fake::canon(&[("held", 1), ("claim errors", 2)]);
    let joined = late.open();
    joined.picture();
    assert_eq!(text(&joined.take().unwrap().jpeg), "photo 1");

    for (number, photo) in photos.iter().enumerate() {
        assert_eq!(text(&answer(photo).unwrap().jpeg), format!("photo {}", number + 1));
    }
    while steady.news.try_recv().is_ok() {}
    steady.picture();
    drop((steady, joined));
    good.check();
    late.check();
    // Only the camera that was held was freed.
    assert_eq!((good.get("freed"), late.get("freed") > 0), (0, true));
}
