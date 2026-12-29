//! Finds cameras on USB without talking to them: macOS has already read all that is needed.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use crate::{Found, names};

pub const CANON: u16 = 0x04a9;
pub const FUJIFILM: u16 = 0x04cb;
pub const NIKON: u16 = 0x04b0;
pub const SONY: u16 = 0x054c;

/// Makers of cameras, and names for those that do not give theirs in full. Phones and tablets
/// speak the same USB language as cameras, but none of these makers uses these numbers for one.
const MAKERS: &[(u16, &str)] = &[
    (0x040a, "Kodak"),
    (CANON, "Canon"),
    (NIKON, "Nikon"),
    (FUJIFILM, "Fujifilm"),
    (0x04da, "Panasonic"),
    (SONY, "Sony"),
    (0x05ca, "Ricoh"),
    (0x07b4, "Olympus"),
    (0x07cf, "Casio"),
    (0x0a17, "Pentax"),
    (0x1003, "Sigma"),
    (0x1a98, "Leica"),
    (0x25fb, "Ricoh"),
    (0x2672, "GoPro"),
    (0x2c8d, "Hasselblad"),
    (0x33a2, "OM System"),
];

/// A USB device that offers to be used as a still camera.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Device {
    pub vendor: u16,
    pub product: u16,
    pub maker_text: String,
    pub product_text: String,
    pub serial: String,
    /// Differs each time that something is plugged in.
    pub plugged: u64,
    /// Where libgphoto2 finds it, such as "usb:001,004".
    pub port: String,
    /// Who is using it, as macOS puts it, such as "pid 873, ptpcamerad".
    pub user: Option<String>,
}

/// The cameras that are plugged in. In the order in which they were plugged in.
pub fn cameras() -> Vec<(Found, Device)> {
    // While something stays plugged in, its id must not change.
    static IDS: Mutex<Option<HashMap<u64, String>>> = Mutex::new(None);
    let mut ids = IDS.lock().unwrap_or_else(PoisonError::into_inner);
    identify(devices(), ids.get_or_insert_default())
}

/// None if this camera is not plugged in.
pub fn find(id: &str) -> Option<Device> {
    let mut cameras = cameras().into_iter();
    cameras.find(|(found, _)| found.id == id).map(|(_, d)| d)
}

fn identify(mut devices: Vec<Device>, ids: &mut HashMap<u64, String>) -> Vec<(Found, Device)> {
    devices.retain(is_camera);
    devices.sort_by_key(|d| d.plugged);
    ids.retain(|plugged, _| devices.iter().any(|d| d.plugged == *plugged));
    let named = devices.into_iter().map(|device| {
        if !ids.contains_key(&device.plugged) {
            ids.insert(device.plugged, new_id(&device, ids));
        }
        let found = Found {
            id: ids[&device.plugged].clone(),
            name: name(&device),
        };
        (found, device)
    });
    named.collect()
}

/// From the serial number. Without one, or if two cameras claim to have the same, they are
/// numbered in the order in which they were plugged in.
fn new_id(device: &Device, taken: &HashMap<u64, String>) -> String {
    let id = format!(
        "{:04x}:{:04x}:{}",
        device.vendor, device.product, device.serial
    );
    let numbered = (2..).map(|number| format!("{id}#{number}"));
    let mut ids = std::iter::once(id.clone()).chain(numbered);
    ids.find(|id| !taken.values().any(|t| t == id))
        .unwrap_or(id)
}

/// Known makers are trusted, except for the few other things that they make. From anyone else
/// only what calls itself a camera is taken: phones give the name of their model or "Android".
fn is_camera(device: &Device) -> bool {
    let text = device.product_text.to_lowercase();
    let is_player = ["walkman", "nw-", "xperia", "android", "phone"]
        .iter()
        .any(|word| text.contains(word));
    let is_known = MAKERS.iter().any(|(vendor, _)| *vendor == device.vendor);
    let says_camera = text.contains("camera") || text.contains("dsc");
    // Apple's own devices offer their photos like a camera does.
    device.vendor != 0x05ac && !is_player && (is_known || says_camera)
}

fn name(device: &Device) -> String {
    let table = match device.vendor {
        CANON => names::CANON,
        FUJIFILM => names::FUJIFILM,
        _ => &[],
    };
    let maker = MAKERS.iter().find(|(vendor, _)| *vendor == device.vendor);
    let maker = maker.map_or(tidy(&device.maker_text), |(_, name)| (*name).to_owned());
    let model = match table.binary_search_by_key(&device.product, |(product, _)| *product) {
        Ok(place) => table[place].1.to_owned(),
        Err(_) => model(&maker, &device.product_text),
    };
    let model = if model.is_empty() { "camera" } else { &model };
    format!("{maker} {model}").trim().to_owned()
}

/// Without the maker and words that say nothing. Empty if there is nothing else.
fn model(maker: &str, text: &str) -> String {
    const EMPTY: &[&str] = &[
        "digital",
        "still",
        "camera",
        "usb",
        "ptp",
        "mtp",
        "device",
        "dsc",
        "corporation",
        "corp.",
        "co.,",
        "ltd.",
        "inc.",
    ];
    let text = tidy(text);
    let words = text.split(' ').filter(|word| {
        let word = word.to_lowercase();
        !EMPTY.contains(&word.as_str()) && !maker.to_lowercase().split(' ').any(|part| part == word)
    });
    words.collect::<Vec<_>>().join(" ")
}

/// Single spaces and nothing that cannot be shown.
fn tidy(text: &str) -> String {
    let text = text.replace(|c: char| c.is_control() || c == '_', " ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(not(target_os = "macos"))]
fn devices() -> Vec<Device> {
    Vec::new()
}

#[cfg(all(test, target_os = "macos"))]
pub use registry::everything;

#[cfg(target_os = "macos")]
fn devices() -> Vec<Device> {
    // Still image, which also covers cameras in the mode for media players.
    registry::devices_with_interface(6, 1, 1)
}

#[cfg(target_os = "macos")]
mod registry {
    use objc2_core_foundation::{CFNumber, CFRetained, CFString, CFType};
    use objc2_io_kit::{
        IOIteratorNext, IOObjectRelease, IORegistryEntryCreateCFProperty,
        IORegistryEntryGetParentEntry, IORegistryEntryGetRegistryEntryID,
        IOServiceGetMatchingServices, IOServiceMatching, io_object_t, kIOMainPortDefault,
    };

    use super::Device;

    /// An object of the kernel, given back when dropped.
    struct Entry(io_object_t);

    impl Drop for Entry {
        fn drop(&mut self) {
            IOObjectRelease(self.0);
        }
    }

    impl Entry {
        fn property(&self, name: &'static str) -> Option<CFRetained<CFType>> {
            let name = CFString::from_static_str(name);
            // SAFETY: the entry is valid, and the default allocator is allowed.
            unsafe { IORegistryEntryCreateCFProperty(self.0, Some(&name), None, 0) }
        }

        fn number(&self, name: &'static str) -> Option<u32> {
            let number = self.property(name)?.downcast::<CFNumber>().ok()?;
            u32::try_from(number.as_i64()?).ok()
        }

        fn text(&self, name: &'static str) -> Option<String> {
            let text = self.property(name)?.downcast::<CFString>().ok()?;
            Some(text.to_string())
        }

        fn id(&self) -> Option<u64> {
            let mut id = 0;
            // SAFETY: the entry is valid, and the result is written to a variable of its type.
            let result = unsafe { IORegistryEntryGetRegistryEntryID(self.0, &mut id) };
            (result == 0).then_some(id)
        }

        fn parent(&self) -> Option<Entry> {
            let mut plane = [0; 128];
            for (to, from) in plane.iter_mut().zip(b"IOService") {
                *to = *from as _;
            }
            let mut parent = 0;
            // SAFETY: the entry is valid, the plane is a text that ends in a zero, and the
            // result is written to a variable of its type.
            let result = unsafe { IORegistryEntryGetParentEntry(self.0, &mut plane, &mut parent) };
            (result == 0 && parent != 0).then_some(Entry(parent))
        }
    }

    pub fn devices_with_interface(class: u32, subclass: u32, protocol: u32) -> Vec<Device> {
        let wanted = [Some(class), Some(subclass), Some(protocol)];
        let kinds = [
            "bInterfaceClass",
            "bInterfaceSubClass",
            "bInterfaceProtocol",
        ];
        let mut devices: Vec<Device> = interfaces()
            .iter()
            .filter(|interface| kinds.map(|kind| interface.number(kind)) == wanted)
            .filter_map(device)
            .collect();
        // Some offer the same interface more than once.
        devices.sort_by_key(|d| d.plugged);
        devices.dedup_by_key(|d| d.plugged);
        devices
    }

    fn interfaces() -> Vec<Entry> {
        let mut list = 0;
        // SAFETY: the name is a text that ends in a zero, the dictionary is of the right kind as
        // it comes from this function, and the result is written to a variable of its type.
        let result = unsafe {
            let matching = IOServiceMatching(c"IOUSBHostInterface".as_ptr());
            let matching = matching.map(|m| CFRetained::cast_unchecked(m));
            IOServiceGetMatchingServices(kIOMainPortDefault, matching, &mut list)
        };
        if result != 0 {
            return Vec::new();
        }
        let list = Entry(list);
        std::iter::from_fn(|| Some(IOIteratorNext(list.0)).filter(|entry| *entry != 0))
            .map(Entry)
            .collect()
    }

    fn device(interface: &Entry) -> Option<Device> {
        let device = interface.parent()?;
        let id = |name| u16::try_from(device.number(name)?).ok();
        let text = |name| device.text(name).unwrap_or_default();
        // As libusb numbers them, and so libgphoto2.
        let bus = device.number("locationID")? >> 24;
        let address = device.number("USB Address")?;
        Some(Device {
            vendor: id("idVendor")?,
            product: id("idProduct")?,
            maker_text: text("USB Vendor Name"),
            product_text: text("USB Product Name"),
            serial: text("USB Serial Number").trim().to_owned(),
            plugged: device.id()?,
            port: format!("usb:{bus:03},{address:03}"),
            user: interface.text("UsbExclusiveOwner"),
        })
    }

    #[cfg(test)]
    pub fn everything() -> Vec<Device> {
        interfaces().iter().filter_map(device).collect()
    }
}

#[cfg(test)]
#[path = "usb_tests.rs"]
mod tests;
