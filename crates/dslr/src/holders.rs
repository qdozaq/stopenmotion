//! Gets a camera back from whoever has it.
//!
//! As soon as a camera is plugged in, macOS starts `ptpcamerad`, which opens it so that Photos and
//! Image Capture can show what is on it. Only one program can have a camera at a time, and there
//! is no way to ask that one to let go: it carries on when it is asked to quit. So it is killed,
//! and the camera is opened before macOS has started it again. From then on it leaves the camera
//! alone. It keeps nothing that could be lost, and macOS starts it again when it is needed.

use crate::usb::Device;

/// Who has the camera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holder {
    /// Part of macOS. It was made to let go.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    System,
    /// An app that the user can quit.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    App(String),
    /// Nobody, as far as macOS says.
    Unknown,
}

/// The programs of macOS that take cameras: now, and in older versions.
#[cfg(target_os = "macos")]
const SYSTEM: &[&str] = &["ptpcamerad", "PTPCamera", "mscamerad-xpc"];

/// Only for a camera that is about to be opened and that somebody else has.
#[cfg(target_os = "macos")]
pub fn free_up(device: &Device) -> Holder {
    processes::free_up(device.user.as_deref(), SYSTEM)
}

#[cfg(not(target_os = "macos"))]
pub fn free_up(_: &Device) -> Holder {
    Holder::Unknown
}

#[cfg(target_os = "macos")]
mod processes {
    use std::ffi::c_int;
    use std::time::{Duration, Instant};

    use super::Holder;

    /// How long a killed process may take to be gone.
    const GONE_WITHIN: Duration = Duration::from_millis(500);

    /// `user` is what macOS says about who has the camera, `system` what may be killed.
    pub fn free_up(user: Option<&str>, system: &[&str]) -> Holder {
        let Some(user) = user else {
            // Older versions of macOS do not say who it is.
            let all = all().into_iter();
            let killed = all.filter(|pid| is_one_of(*pid, system)).map(kill).count();
            return if killed > 0 {
                Holder::System
            } else {
                Holder::Unknown
            };
        };
        let Some((pid, short_name)) = parse(user) else {
            return Holder::Unknown;
        };
        if is_one_of(pid, system) {
            kill(pid);
            return Holder::System;
        }
        Holder::App(name(pid).unwrap_or(short_name))
    }

    /// Of a text such as "pid 873, ptpcamerad".
    pub fn parse(user: &str) -> Option<(c_int, String)> {
        let (pid, name) = user.strip_prefix("pid ")?.split_once(", ")?;
        let pid = pid.parse().ok().filter(|pid| *pid > 1)?;
        Some((pid, name.to_owned()))
    }

    /// Whether it has exactly one of these names and belongs to this user.
    fn is_one_of(pid: c_int, names: &[&str]) -> bool {
        name(pid).is_some_and(|name| names.contains(&name.as_str())) && is_ours(pid)
    }

    fn all() -> Vec<c_int> {
        // Room for some that start in the meantime.
        // SAFETY: without a buffer it only counts.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) }.max(0) as usize + 64;
        let mut pids: Vec<c_int> = vec![0; count];
        let size = c_int::try_from(size_of_val(pids.as_slice())).unwrap_or(0);
        // SAFETY: the buffer has this size in bytes.
        let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
        pids.truncate(usize::try_from(count).unwrap_or(0));
        pids
    }

    /// The name of its program file.
    fn name(pid: c_int) -> Option<String> {
        let mut path = [0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer has this size in bytes.
        let length =
            unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
        let path = path.get(..usize::try_from(length).ok()?)?;
        let name = path.rsplit(|c| *c == b'/').next()?;
        let name = String::from_utf8_lossy(name).into_owned();
        (!name.is_empty()).then_some(name)
    }

    fn is_ours(pid: c_int) -> bool {
        // SAFETY: all fields are numbers, for which zero is a value.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = size_of_val(&info) as c_int;
        // SAFETY: the buffer has the layout and size of what is asked for.
        let written = unsafe {
            let info = (&raw mut info).cast();
            libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, info, size)
        };
        // SAFETY: has no conditions.
        written == size && info.pbi_uid == unsafe { libc::getuid() }
    }

    /// Returns when it is gone, so that the camera is free.
    fn kill(pid: c_int) {
        let started = Instant::now();
        // SAFETY: has no conditions. A process that is already gone does no harm.
        while unsafe { libc::kill(pid, libc::SIGKILL) } == 0 && started.elapsed() < GONE_WITHIN {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
#[path = "holders_tests.rs"]
mod tests;
