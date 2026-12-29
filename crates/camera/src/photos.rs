//! Cameras that take photos of their own, larger than their live view: DSLRs and phones.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use stopenmotion_dslr as dslr;
use stopenmotion_phone as phone;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

use crate::shared::{Event, Shared};
use crate::{Status, not_connected};

pub type Photo = Result<Vec<u8>, String>;

/// What to do with a photo. Reports a failure if it is dropped without having been given one, so
/// that whoever waits for the photo always hears of it.
pub struct Taken(Option<Box<dyn FnOnce(Photo) + Send>>);

impl Taken {
    pub fn new(done: impl FnOnce(Photo) + Send + 'static) -> Taken {
        Taken(Some(Box::new(done)))
    }
    pub fn done(mut self, photo: Photo) {
        if let Some(done) = self.0.take() {
            done(photo);
        }
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        if let Some(done) = self.0.take() {
            done(Err("The camera was closed before it had taken the picture.".to_owned()));
        }
    }
}

pub fn run_dslr(
    id: &str, shared: &Arc<Shared>, events: &Sender<Event>, inbox: &Receiver<Event>,
) -> Result<(), String> {
    let (screen, lost) = (shared.clone(), events.clone());
    let camera = dslr::Camera::open(id, Arc::new(move |news| match news {
        dslr::News::Picture(jpeg) => show(&screen, &jpeg),
        dslr::News::Failed(why) => drop(lost.send(Event::Lost(why))),
    }));
    loop {
        match inbox.recv() {
            Ok(Event::Take(taken)) => camera.take(Box::new(move |photo| taken.done(photo.map(|p| p.jpeg)))),
            Ok(Event::Lost(why)) => return Err(why),
            Ok(Event::Stop) | Err(_) => return Ok(()),
            #[cfg(target_os = "macos")]
            Ok(Event::Permission(_)) => {}
        }
    }
}

pub fn run_phone(
    phones: Option<Arc<phone::Phones>>, id: &str, shared: &Arc<Shared>, inbox: &Receiver<Event>,
) -> Result<(), String> {
    let phones = phones.ok_or_else(not_connected)?;
    let screen = shared.clone();
    let watch = phones.watch(id, Arc::new(move |news| match news {
        phone::News::Picture(jpeg) => show(&screen, &jpeg),
        // It may come back by itself, and the next picture then sets this right.
        phone::News::Failed(why) => screen.set_status(Status::Failed(why)),
    }));
    loop {
        match inbox.recv() {
            Ok(Event::Take(taken)) => watch.take(Box::new(move |photo| taken.done(photo.map(|p| p.jpeg)))),
            Ok(Event::Stop) | Err(_) => return Ok(()),
            Ok(_) => {}
        }
    }
}

/// Publishes a JPEG. One that is damaged is skipped: the next is a moment away.
fn show(shared: &Shared, jpeg: &[u8]) {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    if decoder.decode_headers().is_err() {
        return;
    }
    let (Some((width, height)), Some(len)) = (decoder.dimensions(), decoder.output_buffer_size()) else { return };
    let mut rgba = shared.pixel_buffer(len);
    if len == width * height * 4 && len > 0 && decoder.decode_into(&mut rgba).is_ok() {
        shared.publish(width as u32, height as u32, rgba);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_photo_that_never_comes_is_reported_once() {
        let (tx, rx) = channel();
        let again = tx.clone();
        drop(Taken::new(move |p| tx.send(p).unwrap()));
        assert!(rx.recv().unwrap().unwrap_err().contains("closed"));
        Taken::new(move |p| again.send(p).unwrap()).done(Ok(vec![1]));
        assert_eq!(rx.iter().collect::<Vec<_>>(), [Ok(vec![1])]);
    }

    #[test]
    fn damaged_pictures_are_skipped() {
        let shared = Shared::new(Arc::new(|| {}));
        for bad in [&b""[..], b"\xff\xd8", b"not a picture", b"\xff\xd8\xff\xe0\x00\x10JFIF"] {
            show(&shared, bad);
        }
        assert!(shared.latest().is_none());
        show(&shared, &crate::sim::photo(0));
        let frame = shared.latest().unwrap();
        assert_eq!((frame.width, frame.height), (3840, 2160));
        assert!(frame.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }
}
