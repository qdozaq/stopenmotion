//! The parts of libgphoto2 that are used, loaded at run time.
//!
//! The declarations follow the headers of version 2.5.34. They are the same in every 2.5.

use std::ffi::{CStr, CString, OsStr, c_char, c_int, c_ulong, c_void};
use std::marker::{PhantomData, PhantomPinned};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::usb::Device;

pub const NOT_SUPPORTED: c_int = -6;
pub const NO_MEMORY: c_int = -3;
pub const LIBRARY: c_int = -4;
pub const USB_FIND: c_int = -52;
pub const USB_CLAIM: c_int = -53;
pub const LOCKED: c_int = -60;
pub const BUSY: c_int = -110;
pub const NO_SPACE: c_int = -115;

const PORT_USB: c_int = 1 << 2;
const CAPTURE_IMAGE: c_int = 0;
const FILE_NORMAL: c_int = 1;
const WIDGET_TEXT: c_int = 2;
const WIDGET_RADIO: c_int = 5;
const WIDGET_MENU: c_int = 6;
const STORAGE_HAS_TYPE: c_int = 1 << 4;
const STORAGE_FIXED_RAM: c_int = 3;

/// How long the user may need to install the library before it is noticed.
const LOOK_AGAIN: Duration = Duration::from_secs(3);

/// Something that only libgphoto2 looks into.
#[repr(C)]
pub struct Opaque {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

type Handle = *mut Opaque;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Abilities {
    model: [c_char; 128],
    status: c_int,
    port: c_int,
    speed: [c_int; 64],
    operations: c_int,
    file_operations: c_int,
    folder_operations: c_int,
    usb_vendor: c_int,
    usb_product: c_int,
    usb_class: c_int,
    usb_subclass: c_int,
    usb_protocol: c_int,
    library: [c_char; 1024],
    id: [c_char; 1024],
    device_type: c_int,
    reserved: [c_int; 7],
}

#[repr(C)]
struct RawPath {
    name: [c_char; 128],
    folder: [c_char; 1024],
}

#[repr(C)]
struct Storage {
    fields: c_int,
    folder: [c_char; 256],
    label: [c_char; 256],
    description: [c_char; 256],
    kind: c_int,
    filesystem: c_int,
    access: c_int,
    capacity: u64,
    free: u64,
    free_images: u64,
}

type OnError = unsafe extern "C" fn(Handle, *const c_char, *mut c_void);

unsafe extern "C" {
    /// The system's, as libgphoto2 uses it.
    fn free(memory: *mut c_void);
}

macro_rules! functions {
    ($($name:ident: fn($($argument:ty),*) $(-> $result:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Functions {
            $($name: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*
        }

        impl Functions {
            fn find(library: &libloading::Library) -> Result<Functions, libloading::Error> {
                Ok(Functions {
                    // SAFETY: the type is that of the function of this name in the headers of
                    // libgphoto2 2.5. The library is never unloaded, so the pointer stays valid.
                    $($name: *unsafe { library.get(stringify!($name).as_bytes())? },)*
                })
            }
        }
    };
}

// Those of libgphoto2_port are found too, because libgphoto2 depends on that library.
functions! {
    gp_abilities_list_new: fn(*mut Handle) -> c_int;
    gp_abilities_list_load: fn(Handle, Handle) -> c_int;
    gp_abilities_list_free: fn(Handle) -> c_int;
    gp_abilities_list_count: fn(Handle) -> c_int;
    gp_abilities_list_get_abilities: fn(Handle, c_int, *mut Abilities) -> c_int;
    gp_port_info_list_new: fn(*mut Handle) -> c_int;
    gp_port_info_list_load: fn(Handle) -> c_int;
    gp_port_info_list_free: fn(Handle) -> c_int;
    gp_port_info_list_lookup_path: fn(Handle, *const c_char) -> c_int;
    gp_port_info_list_get_info: fn(Handle, c_int, *mut Handle) -> c_int;
    gp_port_new: fn(*mut Handle) -> c_int;
    gp_port_free: fn(Handle) -> c_int;
    gp_port_set_info: fn(Handle, Handle) -> c_int;
    gp_port_usb_find_device: fn(Handle, c_int, c_int) -> c_int;
    gp_port_open: fn(Handle) -> c_int;
    gp_port_reset: fn(Handle) -> c_int;
    gp_port_close: fn(Handle) -> c_int;
    gp_context_new: fn() -> Handle;
    gp_context_unref: fn(Handle);
    gp_context_set_error_func: fn(Handle, OnError, *mut c_void);
    gp_camera_new: fn(*mut Handle) -> c_int;
    gp_camera_unref: fn(Handle) -> c_int;
    gp_camera_set_abilities: fn(Handle, Abilities) -> c_int;
    gp_camera_set_port_info: fn(Handle, Handle) -> c_int;
    gp_camera_init: fn(Handle, Handle) -> c_int;
    gp_camera_exit: fn(Handle, Handle) -> c_int;
    gp_camera_capture: fn(Handle, c_int, *mut RawPath, Handle) -> c_int;
    gp_camera_capture_preview: fn(Handle, Handle, Handle) -> c_int;
    gp_camera_wait_for_event: fn(Handle, c_int, *mut c_int, *mut *mut c_void, Handle) -> c_int;
    gp_camera_file_get: fn(Handle, *const c_char, *const c_char, c_int, Handle, Handle) -> c_int;
    gp_camera_file_delete: fn(Handle, *const c_char, *const c_char, Handle) -> c_int;
    gp_camera_get_storageinfo: fn(Handle, *mut *mut Storage, *mut c_int, Handle) -> c_int;
    gp_camera_get_single_config: fn(Handle, *const c_char, *mut Handle, Handle) -> c_int;
    gp_camera_set_single_config: fn(Handle, *const c_char, Handle, Handle) -> c_int;
    gp_widget_get_type: fn(Handle, *mut c_int) -> c_int;
    gp_widget_get_value: fn(Handle, *mut c_void) -> c_int;
    gp_widget_set_value: fn(Handle, *const c_void) -> c_int;
    gp_widget_count_choices: fn(Handle) -> c_int;
    gp_widget_get_choice: fn(Handle, c_int, *mut *const c_char) -> c_int;
    gp_widget_unref: fn(Handle) -> c_int;
    gp_file_new: fn(*mut Handle) -> c_int;
    gp_file_unref: fn(Handle) -> c_int;
    gp_file_get_data_and_size: fn(Handle, *mut *const c_char, *mut c_ulong) -> c_int;
    gp_result_as_string: fn(c_int) -> *const c_char;
}

/// What libgphoto2 says about a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    pub code: c_int,
    /// In English, for people who know cameras. May be empty.
    pub said: String,
}

pub struct Library {
    functions: Functions,
    /// Every camera model that it knows. Loading them takes a while, so it is done once.
    models: Mutex<Option<Models>>,
    /// Held while libgphoto2 loads or unloads drivers, which older versions cannot do on two
    /// threads at a time. None for newer ones: these see to it themselves, and one camera that
    /// hangs must not hold up the others.
    drivers: Option<Mutex<()>>,
}

struct Models(Handle);

// SAFETY: the list is not changed any more once it is loaded, and it is read under a lock.
unsafe impl Send for Models {}

/// Also when a thread panicked while it held the lock: nothing is left half done.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct Search {
    found: Option<&'static Library>,
    failed: Option<(Instant, String)>,
}

static SEARCH: Mutex<Search> = Mutex::new(Search {
    found: None,
    failed: None,
});

/// The installed libgphoto2, or what the user can do to get it. Quick, except for the first time.
pub fn library() -> Result<&'static Library, String> {
    let mut search = lock(&SEARCH);
    if let Some(library) = search.found {
        return Ok(library);
    }
    if let Some((when, why)) = &search.failed
        && when.elapsed() < LOOK_AGAIN
    {
        return Err(why.clone());
    }
    match first_that_loads(places(
        std::env::var_os("STOPENMOTION_LIBGPHOTO2").as_deref(),
    )) {
        Ok(library) => {
            search.found = Some(library);
            Ok(library)
        }
        Err(why) => {
            search.failed = Some((Instant::now(), why.clone()));
            Err(why)
        }
    }
}

fn places(chosen: Option<&OsStr>) -> Vec<PathBuf> {
    let names: &[&str] = if cfg!(target_os = "macos") {
        &["libgphoto2.6.dylib", "libgphoto2.dylib"]
    } else {
        &["libgphoto2.so.6", "libgphoto2.6.so"]
    };
    // Without a folder the system looks for it, on a Mac also in the folder the app was started from. On Windows there
    // is none, and other users might be able to put one at such a path.
    let folders: &[&str] = if cfg!(windows) {
        &[]
    } else if cfg!(target_os = "macos") {
        &["/opt/homebrew/lib", "/usr/local/lib", "/opt/homebrew/opt/libgphoto2/lib"]
    } else {
        &["/usr/local/lib", ""]
    };
    let usual = folders.iter().flat_map(|folder| {
        names
            .iter()
            .map(move |name| PathBuf::from(folder).join(name))
    });
    chosen.map(PathBuf::from).into_iter().chain(usual).collect()
}

fn first_that_loads(places: Vec<PathBuf>) -> Result<&'static Library, String> {
    let mut broken = None;
    for place in places {
        match Library::load(&place) {
            Ok(library) => return Ok(Box::leak(Box::new(library))),
            Err(why) if place.exists() => {
                broken.get_or_insert((place, why));
            }
            Err(_) => {}
        }
    }
    Err(match broken {
        None => "Cameras on USB need the free program libgphoto2. To install it, open Terminal, \
                 type \"brew install libgphoto2\" and press Return. If Terminal does not know \
                 brew, install Homebrew from brew.sh first."
            .to_owned(),
        Some((place, why)) => format!(
            "libgphoto2 is installed but does not work. To install it again, open Terminal, type \
             \"brew reinstall libgphoto2\" and press Return. ({}: {why})",
            place.display()
        ),
    })
}

impl Library {
    pub fn load(path: &std::path::Path) -> Result<Library, String> {
        // SAFETY: running the library's own start-up code is what loading it is for; libgphoto2
        // has none that depends on us.
        let library = unsafe { libloading::Library::new(path) }.map_err(|e| e.to_string())?;
        // Its drivers may leave threads and callbacks behind, so it stays loaded.
        let library = std::mem::ManuallyDrop::new(library);
        let functions = Functions::find(&library).map_err(|e| e.to_string())?;
        // SAFETY: the type is that of the function of this name in the headers.
        let set_language_folder = unsafe {
            library.get::<unsafe extern "C" fn(*const c_char) -> c_int>(b"gp_init_localedir")
        };
        if let Ok(set_language_folder) = set_language_folder {
            // Without translations, because settings and messages are recognised by their English
            // text. Must come before any other call.
            // SAFETY: the text is a constant that ends in a zero.
            unsafe { set_language_folder(c"/var/empty".as_ptr()) };
        }
        // SAFETY: only looks whether there is such a function.
        let guards_itself = unsafe { library.get::<*const c_void>(b"gpi_libltdl_lock") }.is_ok();
        Ok(Library {
            functions,
            models: Mutex::new(None),
            drivers: (!guards_itself).then(Mutex::default),
        })
    }

    fn check(&self, code: c_int) -> Result<c_int, Trouble> {
        if code >= 0 {
            return Ok(code);
        }
        // SAFETY: returns a constant text for every number.
        let said = unsafe { text((self.functions.gp_result_as_string)(code)) };
        Err(Trouble { code, said })
    }

    /// The driver for a camera. One that libgphoto2 does not know by its number gets the driver
    /// for all cameras of its kind, which works for most new models.
    fn abilities(&self, device: &Device) -> Result<Abilities, Trouble> {
        let f = &self.functions;
        let mut models = lock(&self.models);
        if models.is_none() {
            let _drivers = self.drivers.as_ref().map(lock);
            let mut list = null_mut();
            // SAFETY: `list` is set by the first call and valid if that succeeds. No context is
            // allowed.
            unsafe {
                self.check((f.gp_abilities_list_new)(&mut list))?;
                if let Err(trouble) = self.check((f.gp_abilities_list_load)(list, null_mut())) {
                    (f.gp_abilities_list_free)(list);
                    return Err(trouble);
                }
            }
            *models = Some(Models(list));
        }
        let list = models.as_ref().map_or(null_mut(), |m| m.0);
        let mut general = None;
        // SAFETY: the list is valid, and the numbers are below its count.
        let count = self.check(unsafe { (f.gp_abilities_list_count)(list) })?;
        for number in 0..count {
            // SAFETY: all fields are numbers, for which zero is a value.
            let mut a: Abilities = unsafe { std::mem::zeroed() };
            // SAFETY: as above; `a` has the layout that is written to.
            self.check(unsafe { (f.gp_abilities_list_get_abilities)(list, number, &mut a) })?;
            if a.port & PORT_USB == 0 {
                continue;
            }
            if (a.usb_vendor, a.usb_product) == (device.vendor.into(), device.product.into()) {
                return Ok(a);
            }
            if (a.usb_class, a.usb_subclass, a.usb_protocol) == (6, 1, 1) {
                general = Some(a);
            }
        }
        general.ok_or_else(|| Trouble {
            code: LIBRARY,
            said: "The camera driver ptp2 is missing".into(),
        })
    }

    /// Calls `use_port` with the USB port that the camera is on.
    fn with_port<T>(
        &self,
        device: &Device,
        use_port: impl FnOnce(Handle) -> Result<T, Trouble>,
    ) -> Result<T, Trouble> {
        let f = &self.functions;
        let path = CString::new(device.port.as_str()).unwrap_or_default();
        let _drivers = self.drivers.as_ref().map(lock);
        let mut list = null_mut();
        // SAFETY: `list` is set by the first call and valid if that succeeds; it is freed once,
        // after the last use of the port information that belongs to it.
        unsafe {
            self.check((f.gp_port_info_list_new)(&mut list))?;
            let result = (|| {
                self.check((f.gp_port_info_list_load)(list))?;
                let number = self.check((f.gp_port_info_list_lookup_path)(list, path.as_ptr()))?;
                let mut port = null_mut();
                self.check((f.gp_port_info_list_get_info)(list, number, &mut port))?;
                use_port(port)
            })();
            (f.gp_port_info_list_free)(list);
            result
        }
    }

    /// Does what unplugging the camera and plugging it in again would do.
    pub fn reset(&self, device: &Device) -> Result<(), Trouble> {
        let f = &self.functions;
        self.with_port(device, |info| {
            let mut port = null_mut();
            // SAFETY: `port` is set by the first call and valid if that succeeds; it is closed
            // only if it was opened, and freed once. `info` is valid during this function.
            unsafe {
                self.check((f.gp_port_new)(&mut port))?;
                let result = (|| {
                    self.check((f.gp_port_set_info)(port, info))?;
                    let (vendor, product) = (device.vendor.into(), device.product.into());
                    self.check((f.gp_port_usb_find_device)(port, vendor, product))?;
                    self.check((f.gp_port_open)(port))?;
                    let result = self.check((f.gp_port_reset)(port));
                    (f.gp_port_close)(port);
                    result
                })();
                (f.gp_port_free)(port);
                result.map(|_| ())
            }
        })
    }
}

/// Where a file is on the camera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePath {
    pub folder: String,
    pub name: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// Nothing happened.
    Nothing,
    Added(FilePath),
    Other,
}

/// A camera setting with a fixed set of values.
#[derive(Debug, PartialEq, Eq)]
pub struct Setting {
    pub value: String,
    pub choices: Vec<String>,
}

/// An open camera. Must stay on the thread that opened it, which the pointers in it ensure.
pub struct Connection {
    library: &'static Library,
    camera: Handle,
    context: Handle,
    /// Reused for every download.
    file: Handle,
    /// Where libgphoto2 writes what it has to say about an error.
    said: Box<Mutex<String>>,
    /// As libgphoto2 calls it.
    pub model: String,
    /// Whether the driver expects this camera to take photos.
    pub takes_photos: bool,
}

/// Called by libgphoto2. `data` is the `said` of a connection.
unsafe extern "C" fn on_error(_: Handle, message: *const c_char, data: *mut c_void) {
    // SAFETY: the connection outlives its context, which is the only one to call this.
    let said = unsafe { &*data.cast::<Mutex<String>>() };
    let mut said = lock(said);
    // The first message is the most exact one; what follows repeats it in general terms.
    if said.is_empty() {
        // SAFETY: libgphoto2 passes a text that ends in a zero.
        *said = unsafe { text(message) };
    }
}

/// # Safety
/// `text` is null or a text that ends in a zero.
unsafe fn text(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: promised by the caller.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

/// A text in a field of fixed size, whether or not it ends in a zero.
fn field(field: &[c_char]) -> String {
    let bytes: Vec<u8> = field
        .iter()
        .map(|c| *c as u8)
        .take_while(|c| *c != 0)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn path(raw: &RawPath) -> FilePath {
    FilePath {
        folder: field(&raw.folder),
        name: field(&raw.name),
    }
}

impl Connection {
    pub fn open(library: &'static Library, device: &Device) -> Result<Connection, Trouble> {
        let f = &library.functions;
        let abilities = library.abilities(device)?;
        let mut connection = Connection {
            library,
            camera: null_mut(),
            context: null_mut(),
            file: null_mut(),
            said: Box::default(),
            model: field(&abilities.model),
            takes_photos: abilities.operations & 1 != 0,
        };
        // SAFETY: every handle is set by the call that makes it and used only if that succeeded.
        // `Drop` frees those that were made. `said` is boxed, so it does not move, and is freed
        // after the context.
        unsafe {
            connection.context = (f.gp_context_new)();
            if connection.context.is_null() {
                return library.check(NO_MEMORY).map(|_| connection);
            }
            let said: *const Mutex<String> = &*connection.said;
            (f.gp_context_set_error_func)(connection.context, on_error, said.cast_mut().cast());
            library.check((f.gp_file_new)(&mut connection.file))?;
            library.check((f.gp_camera_new)(&mut connection.camera))?;
            let camera = connection.camera;
            library.check((f.gp_camera_set_abilities)(camera, abilities))?;
            library.with_port(device, |port| {
                library.check((f.gp_camera_set_port_info)(camera, port))?;
                connection.call(|c| (f.gp_camera_init)(c.camera, c.context))
            })?;
        }
        Ok(connection)
    }

    /// Runs one function of libgphoto2 and collects what it says if it fails.
    fn call(&self, function: impl FnOnce(&Connection) -> c_int) -> Result<c_int, Trouble> {
        lock(&self.said).clear();
        let result = self.library.check(function(self));
        result.map_err(|trouble| {
            let said = std::mem::take(&mut *lock(&self.said));
            Trouble {
                code: trouble.code,
                said: if said.is_empty() { trouble.said } else { said },
            }
        })
    }

    /// A picture of the live view. Empty if the camera has none ready.
    pub fn preview(&self) -> Result<Vec<u8>, Trouble> {
        let f = &self.library.functions;
        // SAFETY: all three handles are valid until the connection is dropped.
        self.call(|c| unsafe { (f.gp_camera_capture_preview)(c.camera, c.file, c.context) })?;
        self.data()
    }

    /// Takes a photo and returns where the camera put it, or the first of its files.
    pub fn capture(&self) -> Result<FilePath, Trouble> {
        let f = &self.library.functions;
        // SAFETY: all fields are numbers, for which zero is a value.
        let mut raw: RawPath = unsafe { std::mem::zeroed() };
        // SAFETY: the handles are valid, and `raw` has the layout that is written to.
        self.call(|c| unsafe {
            (f.gp_camera_capture)(c.camera, CAPTURE_IMAGE, &mut raw, c.context)
        })?;
        Ok(path(&raw))
    }

    /// What happened on the camera, waiting for it if nothing did.
    pub fn event(&self, wait: Duration) -> Result<Event, Trouble> {
        let f = &self.library.functions;
        let wait = c_int::try_from(wait.as_millis()).unwrap_or(c_int::MAX);
        let mut kind = 1;
        let mut data = null_mut();
        // SAFETY: the handles are valid, and both results are written to variables of their type.
        self.call(|c| unsafe {
            (f.gp_camera_wait_for_event)(c.camera, wait, &mut kind, &mut data, c.context)
        })?;
        let event = match kind {
            1 => Event::Nothing,
            // SAFETY: with this kind of event, `data` points to a path unless it is null.
            2 if !data.is_null() => Event::Added(path(unsafe { &*data.cast::<RawPath>() })),
            _ => Event::Other,
        };
        // SAFETY: null, or allocated by libgphoto2 with `malloc` for the caller to free.
        unsafe { free(data) };
        Ok(event)
    }

    pub fn download(&self, path: &FilePath) -> Result<Vec<u8>, Trouble> {
        let f = &self.library.functions;
        let (folder, name) = c_path(path);
        // SAFETY: the handles are valid, and the texts live until after the call.
        self.call(|c| unsafe {
            let (folder, name) = (folder.as_ptr(), name.as_ptr());
            (f.gp_camera_file_get)(c.camera, folder, name, FILE_NORMAL, c.file, c.context)
        })?;
        self.data()
    }

    pub fn delete(&self, path: &FilePath) -> Result<(), Trouble> {
        let f = &self.library.functions;
        let (folder, name) = c_path(path);
        // SAFETY: the handles are valid, and the texts live until after the call.
        self.call(|c| unsafe {
            (f.gp_camera_file_delete)(c.camera, folder.as_ptr(), name.as_ptr(), c.context)
        })?;
        Ok(())
    }

    /// What was last put into the file.
    fn data(&self) -> Result<Vec<u8>, Trouble> {
        let f = &self.library.functions;
        let (mut data, mut size) = (null(), 0);
        // SAFETY: the file is valid, and both results are written to variables of their type.
        self.call(|c| unsafe { (f.gp_file_get_data_and_size)(c.file, &mut data, &mut size) })?;
        if data.is_null() || size == 0 {
            return Ok(Vec::new());
        }
        // SAFETY: that many bytes belong to the file and are not changed before its next use.
        // An allocation is never larger than `usize`.
        Ok(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size as usize) }.to_vec())
    }

    /// Folders of the camera that are in its own memory and not on a card.
    pub fn internal_folders(&self) -> Result<Vec<String>, Trouble> {
        let f = &self.library.functions;
        let (mut storages, mut count) = (null_mut(), 0);
        // SAFETY: the handles are valid, and both results are written to variables of their type.
        self.call(|c| unsafe {
            (f.gp_camera_get_storageinfo)(c.camera, &mut storages, &mut count, c.context)
        })?;
        if storages.is_null() {
            return Ok(Vec::new());
        }
        let count = usize::try_from(count).unwrap_or(0);
        // SAFETY: libgphoto2 allocated this many with `malloc`, for the caller to free.
        let folders = unsafe { std::slice::from_raw_parts(storages, count) }
            .iter()
            .filter(|s| s.fields & STORAGE_HAS_TYPE != 0 && s.kind == STORAGE_FIXED_RAM)
            .map(|s| field(&s.folder))
            .collect();
        // SAFETY: as above, and nothing refers to it any more.
        unsafe { free(storages.cast()) };
        Ok(folders)
    }

    /// None if the camera does not have this setting or it is not a choice.
    pub fn setting(&self, name: &CStr) -> Result<Option<Setting>, Trouble> {
        self.with_widget(name, |f, widget| {
            let mut value: *const c_char = null();
            // SAFETY: the widget is valid and of a type whose value is a text that belongs to it.
            unsafe {
                let place: *mut *const c_char = &mut value;
                self.library
                    .check((f.gp_widget_get_value)(widget, place.cast()))?;
                let count = self.library.check((f.gp_widget_count_choices)(widget));
                let choices = (0..count.unwrap_or(0)).map(|number| {
                    let mut choice = null();
                    (f.gp_widget_get_choice)(widget, number, &mut choice);
                    text(choice)
                });
                Ok(Setting {
                    choices: choices.collect(),
                    value: text(value),
                })
            }
        })
    }

    pub fn set(&self, name: &CStr, value: &str) -> Result<(), Trouble> {
        let value = CString::new(value).unwrap_or_default();
        self.with_widget(name, |f, widget| {
            // SAFETY: the widget is valid and of a type whose value is a text, which it copies.
            // The other handles are valid too.
            unsafe {
                self.library
                    .check((f.gp_widget_set_value)(widget, value.as_ptr().cast()))?;
                self.call(|c| {
                    (f.gp_camera_set_single_config)(c.camera, name.as_ptr(), widget, c.context)
                })
            }
        })?;
        Ok(())
    }

    fn with_widget<T>(
        &self,
        name: &CStr,
        use_widget: impl FnOnce(&Functions, Handle) -> Result<T, Trouble>,
    ) -> Result<Option<T>, Trouble> {
        let f = &self.library.functions;
        let mut widget = null_mut();
        // SAFETY: the handles are valid, and the result is written to a variable of its type.
        let found = self.call(|c| unsafe {
            (f.gp_camera_get_single_config)(c.camera, name.as_ptr(), &mut widget, c.context)
        });
        // A camera without the setting gives different errors, depending on the driver.
        if found.is_err() || widget.is_null() {
            return Ok(None);
        }
        let mut kind = 0;
        // SAFETY: the widget is valid, and freed once after its last use.
        unsafe {
            (f.gp_widget_get_type)(widget, &mut kind);
            let is_text = matches!(kind, WIDGET_TEXT | WIDGET_RADIO | WIDGET_MENU);
            let result = is_text.then(|| use_widget(f, widget)).transpose();
            (f.gp_widget_unref)(widget);
            result
        }
    }
}

fn c_path(path: &FilePath) -> (CString, CString) {
    // They came from C, so there is no zero in them.
    let text = |text: &str| CString::new(text).unwrap_or_default();
    (text(&path.folder), text(&path.name))
}

impl Drop for Connection {
    fn drop(&mut self) {
        let f = &self.library.functions;
        // SAFETY: each handle is null or valid, and is not used again. The camera goes before the
        // context that it may report errors to.
        unsafe {
            if !self.camera.is_null() {
                let _drivers = self.library.drivers.as_ref().map(lock);
                (f.gp_camera_exit)(self.camera, self.context);
                (f.gp_camera_unref)(self.camera);
            }
            if !self.file.is_null() {
                (f.gp_file_unref)(self.file);
            }
            if !self.context.is_null() {
                (f.gp_context_unref)(self.context);
            }
        }
    }
}

#[cfg(all(test, unix))]
#[path = "gphoto_tests.rs"]
mod tests;
