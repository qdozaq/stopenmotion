//! Pictures on the GPU: decoded on worker threads, kept while there is room.

use crate::files;
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use stopenmotion_camera::Frame;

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
            Size::Thumb => 256,
            Size::View => 1280,
            Size::Full => 4096,
        }
    }
    /// Bytes to keep.
    fn budget(self) -> usize {
        match self {
            Size::Thumb => 150 << 20,
            Size::View => 800 << 20,
            Size::Full => 300 << 20,
        }
    }
}

type Key = (PathBuf, Size);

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

pub struct Images {
    ctx: Context,
    entries: HashMap<Key, Entry>,
    queue: Arc<(Mutex<Queue>, Condvar)>,
    done: Receiver<(Key, Option<ColorImage>)>,
    now: u64,
    epoch: u64,
    live: Option<(u64, usize, TextureHandle)>,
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
        Images { ctx: ctx.clone(), entries: HashMap::new(), queue, done, now: 0, epoch: 0, live: None }
    }

    /// Call once per UI frame, before asking for pictures.
    pub fn begin(&mut self, epoch: u64) {
        self.now += 1;
        if epoch != self.epoch {
            self.epoch = epoch;
            self.entries.clear();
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
    pub fn get(&mut self, path: &Path, size: Size) -> Option<TextureHandle> {
        self.ask(path, size, true)
    }

    /// Loads a picture that will be wanted shortly.
    pub fn prefetch(&mut self, path: &Path, size: Size) {
        self.ask(path, size, false);
    }

    pub fn failed(&self, path: &Path, size: Size) -> bool {
        matches!(self.entries.get(&(path.to_owned(), size)), Some(Entry::Failed))
    }

    /// The best that is already loaded, without asking for more.
    pub fn any(&mut self, path: &Path) -> Option<TextureHandle> {
        [Size::Full, Size::View, Size::Thumb].into_iter().find_map(|size| {
            match self.entries.get_mut(&(path.to_owned(), size)) {
                Some(Entry::Ready { texture, used }) => {
                    *used = self.now;
                    Some(texture.clone())
                }
                _ => None,
            }
        })
    }

    fn ask(&mut self, path: &Path, size: Size, urgent: bool) -> Option<TextureHandle> {
        let key = (path.to_owned(), size);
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

    /// The camera picture, uploaded only when it changed. `stream` tells one camera from another.
    pub fn live(&mut self, frame: &Arc<Frame>) -> TextureHandle {
        let id = Arc::as_ptr(frame) as usize;
        match &mut self.live {
            Some((seq, ptr, texture)) if (*seq, *ptr) == (frame.seq, id) => texture.clone(),
            live => {
                let size = [frame.width as usize, frame.height as usize];
                let image = ColorImage::from_rgba_premultiplied(size, &frame.rgba);
                let texture = match live.take() {
                    Some((.., mut texture)) => {
                        texture.set(image, TextureOptions::LINEAR);
                        texture
                    }
                    None => self.ctx.load_texture("live", image, TextureOptions::LINEAR),
                };
                *live = Some((frame.seq, id, texture.clone()));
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
        let image = std::panic::catch_unwind(|| load(&key.0, key.1)).ok().flatten();
        if done.send((key, image)).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn load(path: &Path, size: Size) -> Option<ColorImage> {
    let image = files::shrink(files::read_upright(path).ok()?.0, size.max_side()).into_rgba8();
    let dims = [image.width() as usize, image.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(dims, &image))
}
