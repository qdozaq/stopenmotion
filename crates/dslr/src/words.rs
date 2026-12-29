//! What the user is told when something goes wrong: what happened, and what to do next.

use crate::gphoto::{self, Trouble};
use crate::holders::Holder;
use crate::usb;

pub const NOT_CONNECTED: &str =
    "This camera is not connected. Plug it in, turn it on, then choose it again.";

pub const GONE: &str = "The camera is gone. It was unplugged, turned off or went to sleep. Check \
     the cable and the battery, turn the camera on, then choose it again. If this happens often, \
     turn off \"Auto power off\" in the camera's menu.";

pub const NO_ANSWER: &str =
    "The camera does not answer any more. Turn it off and on, then choose it again.";

pub const STILL_BUSY: &str = "The camera is still busy with something it was asked before. Turn \
     it off and on, then choose it again.";

pub const CLOSED: &str = "The camera was closed before this photo was taken.";

pub const INTERNAL: &str =
    "The camera stopped because of an internal error in this app. Choose it again.";

pub const ONLY_RAW: &str = "The camera made only a RAW file, which this app cannot use. In the \
     camera's menu, set the image quality to JPEG or RAW+JPEG, then take the photo again.";

pub const NOT_JPEG: &str = "The camera did not make a JPEG file. In the camera's menu, set the \
     image quality to JPEG and turn HEIF or HDR off, then take the photo again.";

pub const NOTHING_CAME: &str = "The camera did not deliver a photo. If its lens tries to focus, \
     switch the lens to manual focus (MF), then try again.";

pub const NO_FOCUS: &str = "The camera could not focus, so it took no photo. Switch the lens to \
     manual focus (MF), then try again.";

pub fn no_thread(error: &std::io::Error) -> String {
    format!("The camera could not be started ({error}). Close some other apps and try again.")
}

/// Opening the camera failed. `holder` is who had it in the end.
pub fn not_opened(trouble: &Trouble, holder: &Holder) -> String {
    match (trouble.code, holder) {
        (gphoto::USB_CLAIM | gphoto::LOCKED, Holder::App(name)) => format!(
            "The camera is in use by the app {name}. Quit {name}, then choose the camera again."
        ),
        (gphoto::USB_CLAIM | gphoto::LOCKED, _) => {
            "Another app is using the camera. Quit Photos, Image Capture, Preview and the camera \
             maker's own app, then choose the camera again. If that does not help, unplug the \
             camera and plug it in again."
                .into()
        }
        (gphoto::LIBRARY, _) => format!(
            "libgphoto2 is not complete. To install it again, open Terminal, type \"brew \
             reinstall libgphoto2\" and press Return.{}",
            details(trouble)
        ),
        (gphoto::USB_FIND, _) => NOT_CONNECTED.into(),
        _ => format!(
            "The camera could not be opened. Turn it off and on, then choose it again.{}",
            details(trouble)
        ),
    }
}

/// It can be opened, but neither shows a live view nor takes photos.
pub fn no_control(vendor: u16) -> String {
    match vendor {
        usb::SONY => {
            "The camera is not set up for control by a computer. In its menu, set \"USB \
             Connection\" to \"PC Remote\" (on newer models, turn on \"PC Remote\"), then choose \
             the camera again."
        }
        usb::FUJIFILM => {
            "The camera is not set up for control by a computer. In its menu, under \"Connection \
             setting\", set the connection mode to \"USB tether shooting auto\", then choose the \
             camera again."
        }
        _ => {
            "This camera cannot be controlled by a computer in the way it is set up now. If its \
             menu has a USB setting such as \"PC Remote\", \"Tether\" or \"PTP\", choose that, \
             then choose the camera again. Some cameras cannot do this at all."
        }
    }
    .into()
}

/// The live view does not come back.
pub fn no_live_view(trouble: &Trouble) -> String {
    let said = trouble.said.to_lowercase();
    if said.contains("battery") {
        return "The camera's battery is empty. Charge or change it, then choose the camera again."
            .into();
    }
    if said.contains("temperature") {
        return "The camera is too hot for live view. Turn it off, let it cool down, then choose \
                it again."
            .into();
    }
    if said.contains("card") {
        return card();
    }
    if said.contains("p/a/s/m") {
        return "The camera cannot show a live view in this mode. Turn its mode dial to M, then \
                choose the camera again."
            .into();
    }
    format!(
        "The camera stopped sending its live view. Turn it off and on, then choose it again.{}",
        details(trouble)
    )
}

/// A photo was not taken. The camera goes on working.
pub fn no_photo(trouble: &Trouble, vendor: u16) -> String {
    let said = trouble.said.to_lowercase();
    if said.contains("focus") {
        return NO_FOCUS.into();
    }
    match trouble.code {
        gphoto::NO_MEMORY | gphoto::NO_SPACE => card(),
        gphoto::NOT_SUPPORTED => no_control(vendor),
        gphoto::BUSY => "The camera is busy and took no photo. Close its menu and wait until it \
                         has saved its pictures, then try again."
            .into(),
        _ if said.contains("mirror") => "The camera's mirror is locked up, so it took no photo. \
                                         Turn off mirror lock-up in its menu, then try again."
            .into(),
        _ => format!(
            "The camera took no photo. If its lens tries to focus, switch the lens to manual \
             focus (MF), then try again.{}",
            details(trouble)
        ),
    }
}

pub fn not_downloaded(trouble: &Trouble) -> String {
    format!(
        "The photo could not be copied from the camera. Take it again.{}",
        details(trouble)
    )
}

fn card() -> String {
    "The camera's memory card is full, locked or damaged. Put in another card or free up some \
     space, then try again."
        .into()
}

/// For whoever helps the user.
fn details(trouble: &Trouble) -> String {
    format!(" ({}, error {})", trouble.said.trim(), -trouble.code)
}
