//! Try a phone as a camera:
//!
//! ```sh
//! cargo run --release --example phone -- [--cloudflared PATH] [--stills N] [--out FOLDER] [--seconds N]
//! ```
//!
//! Shows a QR code, watches the first phone that connects, says how many pictures come, and takes
//! stills: N of them one after the other, and one each time you press Enter. Without
//! `--cloudflared` the browser of the phone warns about the address; go on anyway.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use stopenmotion_phone::{Invitation, News, Options, Phones, Watch};

enum Event {
    Changed,
    Picture(usize),
    Failed(String),
    Still(Instant, Result<Vec<u8>, String>),
    Enter,
    Second,
}

fn main() {
    let mut options = Options::default();
    let mut stills = 0;
    let mut out = PathBuf::from("phone-stills");
    let mut end = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let value = arguments.next().unwrap_or_else(|| panic!("{argument} needs a value"));
        match argument.as_str() {
            "--cloudflared" => options.cloudflared = Some(value.into()),
            "--stills" => stills = value.parse().expect("a number"),
            "--out" => out = value.into(),
            "--seconds" => {
                end = Some(Instant::now() + Duration::from_secs(value.parse().expect("a number")));
            }
            _ => panic!("unknown: {argument}"),
        }
    }

    let (events, inbox) = channel();
    let wake = Mutex::new(events.clone());
    let send = move || {
        let _ = wake.lock().unwrap().send(Event::Changed);
    };
    let phones = Phones::start(options, Arc::new(send));
    let clock = events.clone();
    std::thread::spawn(move || {
        while clock.send(Event::Second).is_ok() {
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    let keys = events.clone();
    std::thread::spawn(move || {
        for _ in std::io::stdin().lock().lines() {
            let _ = keys.send(Event::Enter);
        }
    });

    let mut shown = Invitation::Starting;
    let mut watch: Option<Watch> = None;
    let (mut count, mut bytes) = (0, 0);
    let (mut taken, mut to_take) = (0, stills);
    println!("Starting…");
    while let Ok(event) = inbox.recv() {
        match event {
            Event::Changed => {
                let invitation = phones.invitation();
                if invitation != shown {
                    show(&invitation);
                    shown = invitation;
                }
                let there = phones.phones();
                println!("Connected: {there:?}");
                if let (None, Some(phone)) = (&watch, there.first()) {
                    println!("Watching {}.", phone.name);
                    watch = Some(phones.watch(&phone.id, listener(&events)));
                }
            }
            Event::Picture(size) => {
                count += 1;
                bytes += size;
                if to_take > 0 {
                    to_take -= 1;
                    take(&watch, &events);
                }
            }
            Event::Failed(why) => println!("No picture: {why}"),
            Event::Enter => take(&watch, &events),
            Event::Still(asked, Ok(jpeg)) => {
                taken += 1;
                save(&out, taken, &jpeg, asked.elapsed());
            }
            Event::Still(_, Err(why)) => println!("No still: {why}"),
            Event::Second => {
                if let Some(mean) = usize::checked_div(bytes, count) {
                    println!("{count} pictures per second, {} kB each", mean / 1000);
                }
                (count, bytes) = (0, 0);
                if end.is_some_and(|end| Instant::now() > end) {
                    break;
                }
            }
        }
    }
}

fn listener(events: &Sender<Event>) -> stopenmotion_phone::Listener {
    let events = Mutex::new(events.clone());
    Arc::new(move |news| {
        let event = match news {
            News::Picture(jpeg) => Event::Picture(jpeg.len()),
            News::Failed(why) => Event::Failed(why),
        };
        let _ = events.lock().unwrap().send(event);
    })
}

fn take(watch: &Option<Watch>, events: &Sender<Event>) {
    let Some(watch) = watch else { return };
    let (events, asked) = (events.clone(), Instant::now());
    watch.take(Box::new(move |result| {
        let _ = events.send(Event::Still(asked, result.map(|photo| photo.jpeg)));
    }));
}

fn save(folder: &Path, number: usize, jpeg: &[u8], after: Duration) {
    let file = folder.join(format!("still-{number:04}.jpg"));
    let size = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(jpeg)).decode_headers();
    if let Err(error) = size {
        println!("Not a proper JPEG: {error}");
    }
    let saved = std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&file, jpeg));
    let kilobytes = jpeg.len() / 1000;
    match saved {
        Ok(()) => println!("{} after {} ms, {kilobytes} kB", file.display(), after.as_millis()),
        Err(error) => println!("{}: {error}", file.display()),
    }
}

fn show(invitation: &Invitation) {
    match invitation {
        Invitation::Starting => println!("Getting an address…"),
        Invitation::Failed(why) => println!("Failed: {why}"),
        Invitation::Ready { url, warns, note, blocked } => {
            let code = qrcode::QrCode::new(url).expect("a short address");
            let picture = code.render::<qrcode::render::unicode::Dense1x2>().build();
            println!("{picture}\n{url}");
            if *warns {
                println!("The browser will warn about the address. Go on anyway.");
            }
            if *blocked {
                println!("A firewall on this computer keeps phones away.");
            }
            if let Some(note) = note {
                println!("{note}");
            }
        }
    }
}
