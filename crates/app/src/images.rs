//! Pictures on the GPU: decoded on worker threads, kept while there is room.

use crate::files;
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions, Vec2, vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use stopenmotion_camera::Frame;
use stopenmotion_core::Words;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    /// For the timeline.
    Thumb,
    /// Quick to load: for playback, onion skins and overlays.
    View,
    /// For looking at one frame closely.
    Full,
}

impl Size {
    const ALL: [Size; 3] = [Size::Thumb, Size::View, Size::Full];
    fn max_side(self) -> u32 {
        match self {
            Size::Thumb => 384,
            Size::View => 1280,
            Size::Full => 4096,
        }
    }
    /// Bytes to keep.
    fn budget(self) -> usize {
        match self {
            Size::Thumb => 200 << 20,
            Size::View => 800 << 20,
            Size::Full => 300 << 20,
        }
    }
}

/// Path, size and gain in steps of `1 / GAIN_STEPS`.
type Key = (PathBuf, Size, u16);

/// Fine enough not to see, coarse enough that a tiny change does not reload a picture.
const GAIN_STEPS: f32 = 256.0;

fn key(path: &Path, size: Size, gain: f32) -> Key {
    (path.to_owned(), size, (gain * GAIN_STEPS).round() as u16)
}

enum Entry {
    Loading,
    Failed,
    Ready { texture: TextureHandle, used: u64 },
}

struct Request {
    key: Key,
    /// Shown now, as opposed to wanted soon.
    urgent: bool,
    asked: u64,
}

#[derive(Default)]
struct Queue {
    requests: Vec<Request>,
    closed: bool,
}

struct Drawn {
    words: Words,
    size: [u32; 2],
    texture: Option<(TextureHandle, Vec2)>,
    used: u64,
}

pub struct Images {
    ctx: Context,
    entries: HashMap<Key, Entry>,
    queue: Arc<(Mutex<Queue>, Condvar)>,
    done: Receiver<(Key, Option<ColorImage>)>,
    now: u64,
    epoch: u64,
    /// Drawn for a size in pixels, with where they go and when they were used last.
    words: Vec<Drawn>,
    /// By angle: the number of the picture, where it is in memory, and the texture.
    live: HashMap<u64, (u64, usize, TextureHandle)>,
}

impl Images {
    pub fn new(ctx: &Context) -> Images {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (tx, done) = channel();
        let workers = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 6));
        for _ in 0..workers {
            let (queue, tx, ctx) = (queue.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || work(&queue, &tx, &ctx));
        }
        Images { ctx: ctx.clone(), entries: HashMap::new(), queue, done, now: 0, epoch: 0, words: Vec::new(), live: HashMap::new() }
    }

    /// Call once per UI frame, before asking for pictures.
    pub fn begin(&mut self, epoch: u64) {
        self.now += 1;
        if epoch != self.epoch {
            self.epoch = epoch;
            self.entries.clear();
            self.live.clear();
            self.queue.0.lock().unwrap().requests.clear();
        }
        // Forget what nobody asked for lately, such as thumbnails scrolled past.
        let stale = self.now.saturating_sub(3);
        self.queue.0.lock().unwrap().requests.retain(|r| {
            let keep = r.asked >= stale;
            if !keep {
                self.entries.remove(&r.key);
            }
            keep
        });
        while let Ok((key, image)) = self.done.try_recv() {
            // Not in the map: the project was changed while it loaded.
            if let Some(entry) = self.entries.get_mut(&key) {
                *entry = match image {
                    None => Entry::Failed,
                    Some(image) => {
                        let name = key.0.to_string_lossy();
                        let texture = self.ctx.load_texture(name, image, TextureOptions::LINEAR);
                        Entry::Ready { texture, used: self.now }
                    }
                };
            }
        }
        self.evict();
    }

    /// Words for a film of this many pixels, and where on it they go. None if there is nothing to see.
    pub fn words(&mut self, words: &Words, size: [u32; 2]) -> Option<(TextureHandle, Vec2)> {
        let now = self.now;
        if let Some(d) = self.words.iter_mut().find(|d| d.size == size && d.words == *words) {
            d.used = now;
            return d.texture.clone();
        }
        // It takes a few thousandths of a second.
        let drawn = stopenmotion_text::draw(words, size[0], size[1]);
        let texture = drawn.map(|d| {
            let (w, h) = d.image.dimensions();
            let image = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], d.image.as_raw());
            (self.ctx.load_texture("words", image, TextureOptions::LINEAR), vec2(d.x as f32, d.y as f32))
        });
        self.words.retain(|d| d.used + 600 > now);
        if self.words.len() > 60 {
            self.words.remove(0);
        }
        self.words.push(Drawn { words: words.clone(), size, texture: texture.clone(), used: now });
        texture
    }

    fn evict(&mut self) {
        for size in Size::ALL {
            let mut ready: Vec<(u64, usize, &Key)> = self
                .entries
                .iter()
                .filter(|(key, _)| key.1 == size)
                .filter_map(|(key, entry)| match entry {
                    Entry::Ready { texture, used } => Some((*used, texture.byte_size(), key)),
                    _ => None,
                })
                .collect();
            let mut total: usize = ready.iter().map(|r| r.1).sum();
            if total <= size.budget() {
                continue;
            }
            ready.sort_unstable_by_key(|r| r.0);
            let mut drop = Vec::new();
            for (used, bytes, key) in ready {
                if total <= size.budget() || used + 1 >= self.now {
                    break;
                }
                total -= bytes;
                drop.push(key.clone());
            }
            for key in drop {
                self.entries.remove(&key);
            }
        }
    }

    /// The picture if it is loaded; otherwise it will be soon, and the UI repaints when it is.
    /// `gain` is what to multiply its pixel values by.
    pub fn get(&mut self, path: &Path, size: Size, gain: f32) -> Option<TextureHandle> {
        self.ask(key(path, size, gain), true)
    }

    /// Loads a picture that will be wanted shortly.
    pub fn prefetch(&mut self, path: &Path, size: Size, gain: f32) {
        self.ask(key(path, size, gain), false);
    }

    pub fn failed(&self, path: &Path, size: Size, gain: f32) -> bool {
        matches!(self.entries.get(&key(path, size, gain)), Some(Entry::Failed))
    }

    /// The best that is already loaded, without asking for more: nearest in brightness, or it
    /// would flash, and then the largest.
    pub fn any(&mut self, path: &Path, gain: f32) -> Option<TextureHandle> {
        let wanted = key(path, Size::Full, gain).2;
        let ready = self.entries.iter_mut().filter(|(k, _)| k.0 == path).filter_map(|(k, entry)| match entry {
            Entry::Ready { texture, used } => Some((k.2.abs_diff(wanted), k.1, texture, used)),
            _ => None,
        });
        let (.., texture, used) = ready.min_by_key(|(off, size, ..)| (*off, std::cmp::Reverse(size.max_side())))?;
        *used = self.now;
        Some(texture.clone())
    }

    fn ask(&mut self, key: Key, urgent: bool) -> Option<TextureHandle> {
        match self.entries.get_mut(&key) {
            Some(Entry::Ready { texture, used }) => {
                *used = self.now;
                return Some(texture.clone());
            }
            Some(Entry::Failed) => return None,
            Some(Entry::Loading) => {
                let mut queue = self.queue.0.lock().unwrap();
                if let Some(r) = queue.requests.iter_mut().find(|r| r.key == key) {
                    // Keep the most urgent of what was asked within one frame.
                    r.urgent = urgent || (r.urgent && r.asked == self.now);
                    r.asked = self.now;
                }
            }
            None => {
                self.entries.insert(key.clone(), Entry::Loading);
                self.queue.0.lock().unwrap().requests.push(Request { key, urgent, asked: self.now });
                self.queue.1.notify_one();
            }
        }
        None
    }

    /// The camera picture of an angle, uploaded only when it changed.
    pub fn live(&mut self, angle: u64, frame: &Arc<Frame>) -> TextureHandle {
        let id = Arc::as_ptr(frame) as usize;
        match self.live.remove(&angle) {
            Some(same) if (same.0, same.1) == (frame.seq, id) => {
                self.live.entry(angle).insert_entry(same).get().2.clone()
            }
            before => {
                let size = [frame.width as usize, frame.height as usize];
                let image = ColorImage::from_rgba_premultiplied(size, &frame.rgba);
                let texture = match before {
                    Some((.., mut texture)) => {
                        texture.set(image, TextureOptions::LINEAR);
                        texture
                    }
                    None => self.ctx.load_texture("live", image, TextureOptions::LINEAR),
                };
                self.live.insert(angle, (frame.seq, id, texture.clone()));
                texture
            }
        }
    }

    pub fn idle(&self) -> bool {
        !self.entries.values().any(|e| matches!(e, Entry::Loading))
    }
}

impl Drop for Images {
    fn drop(&mut self) {
        self.queue.0.lock().unwrap().closed = true;
        self.queue.1.notify_all();
    }
}

fn work(queue: &(Mutex<Queue>, Condvar), done: &Sender<(Key, Option<ColorImage>)>, ctx: &Context) {
    loop {
        let key = {
            let mut q = queue.0.lock().unwrap();
            loop {
                if q.closed {
                    return;
                }
                // Urgent ones first, then in the order asked for.
                let next = (0..q.requests.len()).min_by_key(|&i| (!q.requests[i].urgent, i));
                match next {
                    Some(i) => break q.requests.remove(i).key,
                    None => q = queue.1.wait(q).unwrap(),
                }
            }
        };
        let image = std::panic::catch_unwind(|| load(&key)).ok().flatten();
        if done.send((key, image)).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn load((path, size, gain): &Key) -> Option<ColorImage> {
    let mut image = files::shrink(files::read_upright(path).ok()?.0, size.max_side()).into_rgba8();
    let gain = *gain as f32 / GAIN_STEPS;
    if gain != 1.0 {
        let table = stopenmotion_media::gain_table(gain);
        for pixel in image.pixels_mut() {
            (0..3).for_each(|c| pixel.0[c] = table[pixel.0[c] as usize]);
        }
    }
    let dims = [image.width() as usize, image.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(dims, &image))
}
