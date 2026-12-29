use cpal::{Error, ErrorKind};

use super::{NO_INPUT, NOT_ALLOWED, UNPLUGGED, in_plain_words};

#[test]
fn problems_are_told_in_plain_words() {
    let told = |kind: ErrorKind, gone| in_plain_words(&kind.into(), gone);
    assert_eq!(told(ErrorKind::DeviceNotAvailable, NO_INPUT), NO_INPUT);
    assert_eq!(told(ErrorKind::DeviceNotAvailable, UNPLUGGED), UNPLUGGED);
    assert_eq!(told(ErrorKind::PermissionDenied, NO_INPUT), NOT_ALLOWED);
    assert!(told(ErrorKind::DeviceBusy, NO_INPUT).contains("Another program"));
    let error = Error::with_message(ErrorKind::BackendError, "error -50");
    assert!(in_plain_words(&error, NO_INPUT).contains("error -50"));
    // Every one says what to do.
    for kind in [
        ErrorKind::DeviceBusy,
        ErrorKind::DeviceNotAvailable,
        ErrorKind::HostUnavailable,
        ErrorKind::PermissionDenied,
        ErrorKind::StreamInvalidated,
        ErrorKind::UnsupportedConfig,
        ErrorKind::Other,
    ] {
        let told = told(kind, UNPLUGGED).to_lowercase();
        assert!(told.contains("record again"), "{told}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn says_where_to_allow_the_microphone() {
    assert!(NOT_ALLOWED.contains("System Settings, Privacy & Security, Microphone"));
}
