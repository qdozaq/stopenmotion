//! What the user reads on this computer when something is wrong.

use crate::wire::CameraState;

pub const NOT_THERE: &str = "This phone is not connected. Open the camera page on the phone, or \
    scan the code again.";

pub const LOST: &str = "The connection to the phone was lost. Check that the phone is on, that \
    the camera page is open, and that it is in the same Wi-Fi as this computer.";

pub const NO_PICTURES: &str = "The phone sends no pictures. Look at the camera page on the phone. \
    If nothing moves there, load the page again.";

pub const LOST_STILL: &str = "The connection to the phone was lost before the picture arrived. \
    Wait until the phone is back, then take the picture again.";

pub const SLOW_STILL: &str = "The phone took too long to send the picture. Take it again. If this \
    happens often, bring the phone closer to the Wi-Fi router.";

pub const TOO_MANY: &str = "The phone still has many pictures to send. Wait a moment, then take \
    the picture again.";

pub const NOT_WANTED: &str = "The picture was not taken because another camera was chosen.";

pub const NO_NETWORK: &str = "This computer is not in a network. Connect it to the Wi-Fi that the \
    phone uses.";

pub const NO_TUNNEL: &str = "There is no address that phones trust, because cloudflared got no \
    connection. Check the internet connection of this computer.";

pub const NO_CLOUDFLARED: &str = "There is no address that phones trust, because cloudflared \
    does not start. Install it again.";

pub fn broken(why: &str) -> String {
    format!("Phones cannot connect because of a problem on this computer ({why}). Restart the app.")
}

/// None if the camera is fine.
pub fn camera(state: CameraState) -> Option<&'static str> {
    Some(match state {
        CameraState::Fine => return None,
        CameraState::Hidden => {
            "The phone is locked or shows something else. Unlock it and go back to the camera page."
        }
        CameraState::Denied => {
            "The phone does not let the page use its camera. Allow the camera on the phone."
        }
        CameraState::Busy => {
            "Another app on the phone is using its camera. Close that app, then tap \"Try again\" \
             on the phone."
        }
        CameraState::Missing => "The phone has no camera that the page can use. Use another phone.",
        CameraState::Stopped => {
            "The camera of the phone has stopped. Look at the camera page on the phone."
        }
    })
}

/// Why there is no still, and what to do.
pub fn no_still(state: CameraState) -> &'static str {
    camera(state).unwrap_or("The phone could not take the picture. Take it again.")
}
