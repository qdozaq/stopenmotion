use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};

use super::*;

impl Line {
    /// Whether exactly this many photos are waiting while another one is being taken.
    pub fn next_is_waiting(&self, count: usize) -> bool {
        let state = self.lock();
        state.current.is_some() && state.wanted.len() == count
    }
}

/// Runs `serve` and returns what came out, in order.
fn served(line: &Arc<Line>) -> (std::thread::JoinHandle<()>, Arc<Mutex<Vec<String>>>) {
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let (line, its_heard) = (line.clone(), heard.clone());
    let listener: Listener = Arc::new(move |news| {
        its_heard.lock().unwrap().push(match news {
            News::Picture(jpeg) => format!("picture {}", jpeg[0]),
            News::Failed(why) => format!("failed {why}"),
        });
    });
    let thread = std::thread::spawn(move || line.serve(listener, || {}));
    (thread, heard)
}

fn want(line: &Line, heard: &Arc<Mutex<Vec<String>>>, name: &'static str) {
    let heard = heard.clone();
    line.want(Box::new(move |result| {
        let result = result.map(|photo| photo.jpeg[0].to_string());
        heard.lock().unwrap().push(format!("{name} {result:?}"));
    }));
}

#[test]
fn a_picture_replaces_the_one_before_but_never_a_photo() {
    let line = Arc::new(Line::default());
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    want(&line, &heard, "photo");
    line.picture(vec![1]);
    line.picture(vec![2]);
    assert_eq!(line.next(Duration::ZERO), Next::Photo);
    line.answer(Ok(Photo { jpeg: vec![9] }));
    line.picture(vec![3]);
    line.picture(vec![4]);
    let kinds: Vec<_> = line
        .lock()
        .answers
        .iter()
        .map(|answer| match answer {
            Answer::Picture(jpeg) => jpeg[0],
            _ => 0,
        })
        .collect();
    assert_eq!(kinds, [2, 0, 4]);
}

#[test]
fn everything_is_answered_before_a_failure_and_nothing_follows_it() {
    let line = Arc::new(Line::default());
    let (thread, heard) = served(&line);
    want(&line, &heard, "a");
    want(&line, &heard, "b");
    assert_eq!(line.next(Duration::ZERO), Next::Photo);
    line.fail("x".into());
    line.fail("y".into());
    line.picture(vec![1]);
    line.answer(Ok(Photo { jpeg: vec![1] }));
    assert_eq!(line.next(Duration::from_secs(9)), Next::Close);
    assert!(!line.pause(Duration::from_secs(9)));
    while heard.lock().unwrap().len() < 3 {
        std::thread::yield_now();
    }
    want(&line, &heard, "late");
    line.close();
    thread.join().unwrap();
    let heard = heard.lock().unwrap();
    assert_eq!(
        *heard,
        [
            "a Err(\"x\")",
            "b Err(\"x\")",
            "failed x",
            "late Err(\"x\")"
        ]
    );
}

#[test]
fn a_call_that_takes_too_long_fails_the_camera() {
    let line = Arc::new(Line::default());
    let (told, stuck) = channel();
    let (tell, news) = channel();
    let its_line = line.clone();
    let listener: Listener = Arc::new(move |_| tell.send(()).unwrap());
    let thread = std::thread::spawn(move || its_line.serve(listener, || told.send(()).unwrap()));
    // In time.
    line.limited(Duration::from_secs(5), || ());
    assert!(news.recv_timeout(Duration::from_millis(20)).is_err());
    let result = line.limited(Duration::from_millis(20), || {
        news.recv_timeout(Duration::from_secs(5))
    });
    assert!(result.is_ok(), "told while the call was still going on");
    assert!(stuck.try_recv().is_ok());
    line.close();
    thread.join().unwrap();
}

#[test]
fn waiting_ends_as_soon_as_there_is_something_to_do() {
    let line = Arc::new(Line::default());
    let its_line = line.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        its_line.want(Box::new(|_| {}));
    });
    let started = Instant::now();
    assert_eq!(line.next(Duration::from_secs(9)), Next::Photo);
    assert!(started.elapsed() < Duration::from_secs(5));
    thread.join().unwrap();
    line.answer(Err(String::new()));
    assert_eq!(line.next(Duration::from_millis(1)), Next::Nothing);
    assert!(line.pause(Duration::from_millis(1)));
}
