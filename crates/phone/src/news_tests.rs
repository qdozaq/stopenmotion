use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use super::*;
use crate::testing::no_wake;

const SOON: Duration = Duration::from_secs(5);

/// A listener that waits for permission before each call returns.
fn slow_ear() -> (Arc<Ear>, Receiver<String>, std::sync::mpsc::Sender<()>) {
    let (send, heard) = channel();
    let (go, wait) = channel();
    let both = Mutex::new((send, wait));
    let ear = Ear::new(Arc::new(move |news| {
        let both = both.lock().unwrap();
        let text = match news {
            News::Picture(jpeg) => format!("picture {}", jpeg[0]),
            News::Failed(why) => why,
        };
        both.0.send(text).unwrap();
        let _ = both.1.recv();
    }));
    (ear, heard, go)
}

fn promise() -> (Promise, Receiver<Result<Photo, String>>) {
    let (send, taken) = channel();
    (Promise::new(Box::new(move |result| drop(send.send(result)))), taken)
}

#[test]
fn a_slow_listener_gets_only_the_newest_picture() {
    let messenger = Messenger::start(no_wake()).unwrap();
    let (ear, heard, go) = slow_ear();
    messenger.tell(&ear, News::Picture(vec![0]));
    assert_eq!(heard.recv_timeout(SOON).unwrap(), "picture 0");
    for number in 1..100 {
        messenger.tell(&ear, News::Picture(vec![number]));
    }
    messenger.tell(&ear, News::Failed("gone".into()));
    messenger.tell(&ear, News::Picture(vec![100]));
    drop(go);
    assert_eq!(heard.recv_timeout(SOON).unwrap(), "gone");
    assert_eq!(heard.recv_timeout(SOON).unwrap(), "picture 100");
}

#[test]
fn a_closed_ear_hears_nothing_more() {
    let messenger = Messenger::start(no_wake()).unwrap();
    let (ear, heard, go) = slow_ear();
    messenger.tell(&ear, News::Picture(vec![0]));
    heard.recv_timeout(SOON).unwrap();
    messenger.tell(&ear, News::Picture(vec![1]));
    ear.close();
    drop(go);
    drop(messenger);
    drop(ear);
    assert!(heard.recv_timeout(SOON).is_err());
}

#[test]
fn a_panic_of_the_app_does_not_stop_the_others() {
    let messenger = Messenger::start(no_wake()).unwrap();
    let ear = Ear::new(Arc::new(|_| panic!("part of the test")));
    messenger.tell(&ear, News::Picture(vec![0]));
    let bad = Promise::new(Box::new(|_| panic!("part of the test")));
    messenger.keep(bad, Err(String::new()));
    let (good, taken) = promise();
    messenger.keep(good, Ok(Photo { jpeg: vec![7] }));
    assert_eq!(taken.recv_timeout(SOON).unwrap().unwrap().jpeg, [7]);
}

#[test]
fn everything_is_said_before_the_end() {
    let messenger = Messenger::start(no_wake()).unwrap();
    let all: Vec<_> = (0..50)
        .map(|_| {
            let (promise, taken) = promise();
            messenger.keep(promise, Err("the end".into()));
            taken
        })
        .collect();
    drop(messenger);
    for taken in all {
        assert_eq!(taken.recv_timeout(SOON).unwrap().unwrap_err(), "the end");
        // And not twice.
        assert!(taken.recv_timeout(SOON).is_err());
    }
}

#[test]
fn a_forgotten_promise_is_kept_on_another_thread() {
    let (send, taken) = channel();
    let promise = Promise::new(Box::new(move |result| {
        send.send((std::thread::current().id(), result.unwrap_err())).unwrap();
    }));
    drop(promise);
    let (thread, why) = taken.recv_timeout(SOON).unwrap();
    assert_ne!(thread, std::thread::current().id());
    assert_eq!(why, STOPPED);
}
