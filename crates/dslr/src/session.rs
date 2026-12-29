//! The thread that talks to a camera: opens it, runs the live view, takes photos, and closes it.

use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::gphoto::{self, Connection, Event, FilePath, Library, Trouble};
use crate::holders::{self, Holder};
use crate::line::{Line, Next};
use crate::usb::{self, Device};
use crate::{Photo, words};

/// Shown instead of a live view that the camera does not have.
pub const NO_LIVE_VIEW: &[u8] = include_bytes!("no_live_view.jpg");

/// Where photos go: a setting that libgphoto2 has for Canon, Nikon, Panasonic and Sony.
const TARGET: &CStr = c"capturetarget";
/// What it calls the camera's own memory.
const INTERNAL: &[&str] = &["Internal RAM", "sdram"];
/// Where a Fujifilm camera keeps photos until the computer has them. It shows no live view
/// before they are deleted from there.
const FUJIFILM_BUFFER: &str = "/store_10000001";

/// What a camera thread needs from outside. Tests replace it.
pub trait World: Send + Sync {
    fn library(&self) -> Result<&'static Library, String>;
    /// None if this camera is not plugged in.
    fn find(&self, id: &str) -> Option<Device>;
    /// Makes whoever has the camera let go of it, if possible.
    fn free_up(&self, device: &Device) -> Holder;
    fn pace(&self) -> Pace;
}

pub struct Real;

impl World for Real {
    fn library(&self) -> Result<&'static Library, String> {
        gphoto::library()
    }
    fn find(&self, id: &str) -> Option<Device> {
        usb::find(id)
    }
    fn free_up(&self, device: &Device) -> Holder {
        holders::free_up(device)
    }
    fn pace(&self) -> Pace {
        PACE
    }
}

#[derive(Clone, Copy)]
pub struct Pace {
    /// How long to wait for another user of the same camera to be done with it.
    pub previous: Duration,
    /// How often opening is tried, and the pause between tries.
    pub tries: u32,
    pub retry: Duration,
    /// Until a call counts as hanging: opening, a live picture, taking or copying a photo.
    /// A photo may be exposed for 30 seconds, and as long again for noise reduction.
    pub open_limit: Duration,
    pub picture_limit: Duration,
    pub photo_limit: Duration,
    /// Shortest time between two live pictures.
    pub picture: Duration,
    /// How long the live view may fail before the camera is opened again or given up.
    pub patience: Duration,
    /// Shortest time between two times that this is tried.
    pub reopen: Duration,
    /// How long to wait for a camera that is busy to take a photo.
    pub busy: Duration,
    /// How long to wait for the JPEG after a RAW file, or for a RAW file after the JPEG.
    pub second_file: Duration,
    /// How long nothing must happen before a photo counts as complete.
    pub quiet: Duration,
    /// How often to look at what else happened on the camera.
    pub look: Duration,
}

const PACE: Pace = Pace {
    previous: Duration::from_secs(60),
    tries: 15,
    retry: Duration::from_millis(400),
    open_limit: Duration::from_secs(60),
    picture_limit: Duration::from_secs(12),
    photo_limit: Duration::from_secs(150),
    picture: Duration::from_millis(33),
    patience: Duration::from_secs(8),
    reopen: Duration::from_secs(60),
    busy: Duration::from_secs(10),
    second_file: Duration::from_secs(5),
    quiet: Duration::from_millis(100),
    look: Duration::from_secs(1),
};

/// Why the thread stops using a connection.
enum End {
    /// A new connection may help.
    Sick(String),
    Final(String),
}

/// Runs a camera until its owner drops it (`Ok`) or it fails. It is closed on return.
pub fn run(
    id: &str,
    line: &Line,
    world: &dyn World,
    stuck: &Arc<AtomicBool>,
) -> Result<(), String> {
    let Some(_in_use) = InUse::wait(id, line, stuck, world.pace().previous)? else {
        return Ok(());
    };
    let library = world.library()?;
    let mut last_opened: Option<Instant> = None;
    loop {
        let opened = match open(id, library, line, world) {
            // It was there a moment ago.
            Err(why) if last_opened.is_some() && why == words::NOT_CONNECTED => {
                return Err(words::GONE.into());
            }
            opened => opened?,
        };
        let Some((connection, device)) = opened else {
            return Ok(());
        };
        let started = Instant::now();
        let mut session = Session::new(connection, device, id, line, world);
        let end = session.run();
        // Not over and over: then it does not help.
        let often = last_opened.is_some_and(|last| last.elapsed() < world.pace().reopen);
        let result = match end {
            Ok(()) => Some(Ok(())),
            Err(End::Sick(_)) if !often => None,
            Err(End::Sick(why) | End::Final(why)) => Some(Err(why)),
        };
        if let Some(Err(why)) = &result {
            // Now, because closing a camera that has a problem takes a while.
            line.fail(why.clone());
        }
        line.limited(world.pace().open_limit, || session.close());
        if let Some(result) = result {
            return result;
        }
        last_opened = Some(started);
    }
}

/// None if the owner has dropped the camera.
fn open(
    id: &str,
    library: &'static Library,
    line: &Line,
    world: &dyn World,
) -> Result<Option<(Connection, Device)>, String> {
    let pace = world.pace();
    let mut failure = words::NOT_CONNECTED.to_owned();
    let mut missing = 0;
    let mut was_reset = false;
    for _ in 0..pace.tries {
        let Some(device) = world.find(id) else {
            // It is away for a moment after a reset.
            missing += 1;
            if missing > 5 {
                return Err(words::NOT_CONNECTED.into());
            }
            if !line.pause(pace.retry) {
                return Ok(None);
            }
            continue;
        };
        let result = line.limited(pace.open_limit, || Connection::open(library, &device));
        let trouble = match result {
            Ok(connection) => return Ok(Some((connection, device))),
            Err(trouble) => trouble,
        };
        let mut pause = pace.retry;
        let mut holder = Holder::Unknown;
        match trouble.code {
            gphoto::USB_CLAIM | gphoto::LOCKED => {
                // Asked again, as whoever has it may have changed since.
                let device = world.find(id).unwrap_or(device);
                holder = world.free_up(&device);
                if holder == Holder::System {
                    // It will be back in about a second.
                    pause = Duration::ZERO;
                }
            }
            gphoto::USB_FIND | gphoto::BUSY => {}
            gphoto::LIBRARY | gphoto::NOT_SUPPORTED => {
                return Err(words::not_opened(&trouble, &holder));
            }
            // Whoever had the camera before may have left it in the middle of something. Some
            // cameras then answer nothing until they are plugged in anew.
            _ if !was_reset => {
                was_reset = true;
                let _ = line.limited(pace.open_limit, || library.reset(&device));
            }
            _ => {}
        }
        failure = words::not_opened(&trouble, &holder);
        if !line.pause(pause) {
            return Ok(None);
        }
    }
    Err(failure)
}

struct Session<'a> {
    connection: Connection,
    device: Device,
    id: &'a str,
    line: &'a Line,
    world: &'a dyn World,
    pace: Pace,
    /// None until the first picture or until it is known that there will be none.
    live_view: Option<bool>,
    /// Since when the live view fails.
    failing: Option<Instant>,
    looked: Instant,
    /// Where photos went before.
    target: Option<String>,
    has_buffer: bool,
    /// The last photo had more than one file.
    pairs: bool,
    /// The last photo that is on a card, without the ending of its name.
    last: Option<(String, String)>,
    /// The name of the last photo in the buffer of a Fujifilm camera, without its ending.
    last_in_buffer: Option<String>,
}

impl<'a> Session<'a> {
    fn new(
        connection: Connection,
        device: Device,
        id: &'a str,
        line: &'a Line,
        world: &'a dyn World,
    ) -> Session<'a> {
        Session {
            connection,
            device,
            id,
            line,
            world,
            pace: world.pace(),
            live_view: None,
            failing: None,
            looked: Instant::now(),
            target: None,
            has_buffer: false,
            pairs: false,
            last: None,
            last_in_buffer: None,
        }
    }

    fn run(&mut self) -> Result<(), End> {
        let pace = self.pace;
        if self.device.vendor == usb::SONY && self.connection.model.contains("(MTP") {
            return Err(End::Final(words::no_control(usb::SONY)));
        }
        self.line.limited(pace.photo_limit, || self.prepare());
        let mut due = Instant::now();
        loop {
            let wait = due.saturating_duration_since(Instant::now());
            match self.line.next(wait) {
                Next::Close => return Ok(()),
                Next::Photo => self.photo()?,
                Next::Nothing => {
                    let pause = if self.live_view == Some(false) {
                        self.look_after()?;
                        pace.look
                    } else {
                        self.picture()?
                    };
                    // From when it was due, or waking up late every time would add up.
                    due = (due + pause).max(Instant::now());
                }
            }
        }
    }

    fn prepare(&mut self) {
        // To the camera's own memory: that needs no card, is faster and does not fill it up.
        if let Ok(Some(setting)) = self.connection.setting(TARGET) {
            let internal = setting.choices.iter().find(|c| INTERNAL.contains(&&***c));
            if let Some(internal) = internal
                && *internal != setting.value
                && self.connection.set(TARGET, internal).is_ok()
            {
                self.target = Some(setting.value);
            }
        }
        if self.device.vendor == usb::FUJIFILM {
            let folders = self.connection.internal_folders().unwrap_or_default();
            self.has_buffer = folders.iter().any(|folder| folder == FUJIFILM_BUFFER);
        }
    }

    /// Puts back what was changed and lets go of the camera. libgphoto2 ends the live view.
    fn close(self) {
        if let Some(target) = &self.target {
            // If the camera is gone there is nothing to put back.
            let _ = self.connection.set(TARGET, target);
        }
    }

    /// Gets a live picture. Returns the time from this one to the next.
    fn picture(&mut self) -> Result<Duration, End> {
        let pace = self.pace;
        let result = self
            .line
            .limited(pace.picture_limit, || self.connection.preview());
        let trouble = match result {
            Ok(jpeg) if is_jpeg(&jpeg) => {
                self.line.picture(jpeg);
                self.live_view = Some(true);
                self.failing = None;
                if self.looked.elapsed() >= pace.look {
                    self.look_after()?;
                }
                return Ok(pace.picture);
            }
            // The camera had none ready.
            Ok(_) => Trouble {
                code: gphoto::BUSY,
                said: "No live picture".into(),
            },
            Err(trouble) => trouble,
        };
        if trouble.code == gphoto::NOT_SUPPORTED && self.live_view.is_none() {
            if !self.connection.takes_photos {
                return Err(End::Final(words::no_control(self.device.vendor)));
            }
            self.live_view = Some(false);
            self.line.picture(NO_LIVE_VIEW.to_vec());
            return Ok(Duration::ZERO);
        }
        self.check_presence(&trouble)?;
        let since = *self.failing.get_or_insert_with(Instant::now);
        if since.elapsed() >= pace.patience {
            return Err(End::Sick(words::no_live_view(&trouble)));
        }
        Ok(pace.quiet)
    }

    /// Fails if the camera is not there any more.
    fn check_presence(&self, trouble: &Trouble) -> Result<(), End> {
        if !self.is_there() {
            return Err(End::Final(words::GONE.into()));
        }
        if trouble.code == gphoto::USB_FIND {
            return Err(End::Sick(words::GONE.into()));
        }
        Ok(())
    }

    fn is_there(&self) -> bool {
        let device = self.world.find(self.id);
        device.is_some_and(|d| d.plugged == self.device.plugged)
    }

    /// Clears away what happened on the camera by itself or came late, before it piles up.
    fn look_after(&mut self) -> Result<(), End> {
        self.looked = Instant::now();
        // Without a live view nothing else would notice.
        if self.live_view == Some(false) && !self.is_there() {
            return Err(End::Final(words::GONE.into()));
        }
        // Others answer slowly, or leave the live view for it.
        if matches!(self.device.vendor, usb::CANON | usb::NIKON) {
            let late = self.gather(Duration::ZERO, |_| false)?;
            self.pairs |= !late.is_empty();
            self.clear_late(late);
        }
        Ok(())
    }

    /// Collects files that the camera made. Ends when nothing happened for this long, or when
    /// `enough` says so of the last file.
    fn gather(
        &self,
        quiet: Duration,
        enough: impl Fn(&FilePath) -> bool,
    ) -> Result<Vec<FilePath>, End> {
        let mut files = Vec::new();
        let mut since = Instant::now();
        let mut others = 0;
        loop {
            let left = quiet.saturating_sub(since.elapsed());
            // Not longer, because some cameras do not notice new files while they wait.
            let wait = left.min(Duration::from_millis(100));
            let limit = self.pace.photo_limit;
            let event = self.line.limited(limit, || self.connection.event(wait));
            match event {
                Ok(Event::Added(path)) => {
                    since = Instant::now();
                    let enough = enough(&path);
                    files.push(path);
                    if enough {
                        break;
                    }
                }
                Ok(Event::Nothing) => {
                    if since.elapsed() >= quiet {
                        break;
                    }
                    // Some drivers do not wait as long as they are told to.
                    std::thread::sleep(Duration::from_millis(2));
                }
                // A setting that changed or the like. There may be many, but a camera that never
                // stops telling must not hold up everything else.
                Ok(Event::Other) => {
                    others += 1;
                    if others > 500 || (!quiet.is_zero() && since.elapsed() >= quiet) {
                        break;
                    }
                }
                Err(trouble) => {
                    self.check_presence(&trouble)?;
                    break;
                }
            }
        }
        Ok(files)
    }

    /// Frees the camera's own memory. Files on a card are never touched.
    fn clear(&self, mut files: Vec<FilePath>) {
        files.retain(|file| self.is_internal(file));
        // Some Fujifilm cameras always delete the oldest one, which is the RAW file.
        files.sort_by_key(|file| !is_raw(file));
        for file in files {
            let limit = self.pace.photo_limit;
            // If it fails, the memory fills up and the camera says so.
            let _ = self.line.limited(limit, || self.connection.delete(&file));
        }
    }

    /// The same for files that came without being asked for. In the buffer of a Fujifilm camera
    /// only what belongs to the last photo goes: the rest was taken with the camera's own button
    /// and may be nowhere else.
    fn clear_late(&self, mut files: Vec<FilePath>) {
        files.retain(|file| {
            let own = self.last_in_buffer.as_deref() == Some(stem(&file.name));
            file.folder != FUJIFILM_BUFFER || own
        });
        self.clear(files);
    }

    fn is_internal(&self, file: &FilePath) -> bool {
        // Cards have their photos in a folder in DCIM. Nothing in a folder is deleted, whatever
        // else is known about it.
        let is_top = file.folder.starts_with('/') && !file.folder[1..].contains('/');
        // libgphoto2 names files like this that it has already copied from the camera's memory.
        // They are only in the memory of the computer.
        let is_temporary = file.name.starts_with("capt");
        is_top && (is_temporary || (self.has_buffer && file.folder == FUJIFILM_BUFFER))
    }

    /// Takes the photo that was asked for and answers it.
    fn photo(&mut self) -> Result<(), End> {
        // What is left from before must not be taken for this photo.
        let late = self.gather(Duration::ZERO, |_| false)?;
        self.clear_late(late);

        let mut files = Vec::new();
        let result = self.expose(&mut files);
        let answer = match result.and_then(|failure| {
            let jpeg = self.find_jpeg(&mut files);
            jpeg.map_err(|miss| match (miss, failure) {
                (Miss::Photo(_), Some(why)) => Miss::Photo(why),
                (miss, _) => miss,
            })
        }) {
            Ok(jpeg) => Ok(Photo { jpeg }),
            Err(Miss::Lost(end)) => return Err(end),
            Err(Miss::Photo(why)) => Err(why),
        };
        let worked = answer.is_ok();
        // Before the rest is cleared away, so that the user gets it as early as possible.
        self.line.answer(answer);

        if worked && files.len() < 2 {
            let pace = self.pace;
            let quiet = if self.pairs {
                pace.second_file
            } else {
                pace.quiet
            };
            files.extend(self.gather(quiet, |_| self.pairs)?);
        }
        if worked {
            self.pairs = files.len() > 1;
        }
        self.last = files
            .first()
            .filter(|file| !self.is_internal(file))
            .map(|file| (file.folder.clone(), stem(&file.name).to_owned()));
        self.last_in_buffer = files
            .iter()
            .find(|file| file.folder == FUJIFILM_BUFFER)
            .map(|file| stem(&file.name).to_owned());
        self.clear(files);
        Ok(())
    }

    /// Makes the camera take a photo and adds its first file, if there is one. Returns what the
    /// camera said if it reported a failure and there is a file all the same.
    fn expose(&self, files: &mut Vec<FilePath>) -> Result<Option<String>, Miss> {
        let pace = self.pace;
        let started = Instant::now();
        loop {
            let result = self
                .line
                .limited(pace.photo_limit, || self.connection.capture());
            let trouble = match result {
                Ok(file) => {
                    files.extend(Some(file).filter(|file| !self.is_of_last(file)));
                    return Ok(None);
                }
                Err(trouble) => trouble,
            };
            self.check_presence(&trouble)?;
            let why = words::no_photo(&trouble, self.device.vendor);
            let late = self.gather(pace.quiet, |_| false)?;
            if trouble.code != gphoto::BUSY {
                // Some report a failure and have taken the photo all the same.
                files.extend(late.into_iter().filter(|file| !self.is_of_last(file)));
                return if files.is_empty() {
                    Err(Miss::Photo(why))
                } else {
                    Ok(Some(why))
                };
            }
            // It has not taken this one yet. These are from before and may be what it is busy with.
            self.clear_late(late);
            if started.elapsed() >= pace.busy {
                return Err(Miss::Photo(why));
            }
            if !self.line.pause(pace.quiet) {
                return Err(Miss::Photo(words::CLOSED.into()));
            }
        }
    }

    /// Whether it is the RAW file of the last photo, or that photo once more.
    fn is_of_last(&self, file: &FilePath) -> bool {
        let last = self.last.as_ref();
        last.is_some_and(|(folder, name)| *folder == file.folder && name == stem(&file.name))
    }

    /// Copies the JPEG among the files of a photo, waiting for it if it is not there yet.
    fn find_jpeg(&self, files: &mut Vec<FilePath>) -> Result<Vec<u8>, Miss> {
        let mut seen = 0;
        let mut only_raw = true;
        let started = Instant::now();
        loop {
            while let Some(file) = files.get(seen) {
                seen += 1;
                if is_raw(file) {
                    continue;
                }
                let data = self.download(file)?;
                if is_jpeg(&data) {
                    return Ok(data);
                }
                only_raw = false;
            }
            let left = self.pace.second_file.saturating_sub(started.elapsed());
            let more = self.gather(left, |file| !self.is_of_last(file))?;
            files.extend(more.into_iter().filter(|file| !self.is_of_last(file)));
            if files.len() == seen {
                return Err(Miss::Photo(
                    match (files.is_empty(), only_raw) {
                        (true, _) => words::NOTHING_CAME,
                        (_, true) => words::ONLY_RAW,
                        (_, false) => words::NOT_JPEG,
                    }
                    .into(),
                ));
            }
        }
    }

    fn download(&self, file: &FilePath) -> Result<Vec<u8>, Miss> {
        let pace = self.pace;
        let mut tries = 0;
        loop {
            let limit = pace.photo_limit;
            let result = self.line.limited(limit, || self.connection.download(file));
            let trouble = match result {
                Ok(data) if !data.is_empty() => return Ok(data),
                Ok(_) => Trouble {
                    code: gphoto::BUSY,
                    said: "The file is empty".into(),
                },
                Err(trouble) => trouble,
            };
            self.check_presence(&trouble)?;
            // It is still on the camera, so another try costs nothing.
            tries += 1;
            if tries >= 5 || !self.line.pause(pace.quiet) {
                return Err(Miss::Photo(words::not_downloaded(&trouble)));
            }
        }
    }
}

/// Why there is no photo.
enum Miss {
    /// Only this one.
    Photo(String),
    /// The camera is of no use any more.
    Lost(End),
}

impl From<End> for Miss {
    fn from(end: End) -> Miss {
        Miss::Lost(end)
    }
}

fn is_jpeg(data: &[u8]) -> bool {
    data.starts_with(&[0xff, 0xd8, 0xff])
}

/// By its name, to save copying it.
fn is_raw(file: &FilePath) -> bool {
    const ENDINGS: &[&str] = &[
        "3fr", "arw", "cr2", "cr3", "crw", "dng", "fff", "iiq", "nef", "nrw", "orf", "ori", "pef",
        "raf", "raw", "rw2", "rwl", "srw", "x3f",
    ];
    let ending = file.name.rsplit('.').next().unwrap_or_default();
    ENDINGS.contains(&ending.to_lowercase().as_str())
}

/// The name without its ending.
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Cameras that are in use by this app, and whether their thread hangs. A camera can only be
/// opened once, and lets go of the last user a while after that one has dropped it.
struct InUse {
    id: String,
}

struct Users {
    cameras: Mutex<Option<HashMap<String, Arc<AtomicBool>>>>,
    changed: Condvar,
}

static USERS: Users = Users {
    cameras: Mutex::new(None),
    changed: Condvar::new(),
};

impl InUse {
    /// None if the owner drops the camera in the meantime.
    fn wait(
        id: &str,
        line: &Line,
        stuck: &Arc<AtomicBool>,
        limit: Duration,
    ) -> Result<Option<InUse>, String> {
        /// How often to look whether the owner is still there, and how long one that hangs gets.
        const LOOK: Duration = Duration::from_millis(50);
        const GRACE: Duration = Duration::from_secs(3);
        let started = Instant::now();
        let mut users = InUse::lock();
        loop {
            if !line.pause(Duration::ZERO) {
                return Ok(None);
            }
            let cameras = users.get_or_insert_default();
            let Some(other) = cameras.get(id) else {
                cameras.insert(id.to_owned(), stuck.clone());
                return Ok(Some(InUse { id: id.to_owned() }));
            };
            let limit = if other.load(Ordering::SeqCst) {
                limit.min(GRACE)
            } else {
                limit
            };
            if started.elapsed() >= limit {
                return Err(words::STILL_BUSY.into());
            }
            let woken = USERS.changed.wait_timeout(users, LOOK);
            users = woken.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn lock() -> MutexGuard<'static, Option<HashMap<String, Arc<AtomicBool>>>> {
        USERS.cameras.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        if let Some(cameras) = InUse::lock().as_mut() {
            cameras.remove(&self.id);
        }
        USERS.changed.notify_all();
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
