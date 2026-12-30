//! Where the app is on this computer, and how another one gets there.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    /// The `.app` of a Mac; a new one comes packed with tar and gzip.
    Bundle(PathBuf),
    /// One file that is the whole app: an AppImage, or an `.exe`.
    File(PathBuf),
}

/// Beside the app, as a rename only works within a disk.
const NEW: &str = ".stopenmotion-update";
const STALE: Duration = Duration::from_secs(600);

impl Place {
    /// Of the app that runs.
    pub fn of_this_app() -> Result<Place, String> {
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        if cfg!(target_os = "macos") {
            let bundle = program.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"));
            let bundle = bundle.ok_or("Only the app can be updated, not a program by itself.")?;
            return Ok(Place::Bundle(bundle.to_owned()));
        }
        if cfg!(windows) {
            return Ok(Place::File(program));
        }
        let image = std::env::var_os("APPIMAGE").ok_or("Only the AppImage can be updated.")?;
        Ok(Place::File(image.into()))
    }

    fn path(&self) -> &Path {
        let (Place::Bundle(path) | Place::File(path)) = self;
        path
    }

    fn folder(&self) -> &Path {
        self.path().parent().unwrap_or(Path::new("/"))
    }

    pub(crate) fn is_writable(&self) -> Result<(), String> {
        // macOS runs an app that was never moved out of the downloads from a place of its own.
        let hidden = self.path().components().any(|c| c.as_os_str() == "AppTranslocation");
        if hidden || cfg!(target_os = "macos") && self.path().starts_with("/Volumes") && self.fresh().is_err() {
            return Err("Move stopenmotion to the Applications folder first, and open it from there.".into());
        }
        self.fresh().map(drop).map_err(|e| format!("The app cannot be replaced where it is, in {}: {e}", self.folder().display()))
    }

    /// An empty folder beside the app, which goes when it is dropped.
    fn fresh(&self) -> std::io::Result<Fresh> {
        let fresh = Fresh(self.folder().join(format!("{NEW}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&fresh.0);
        std::fs::create_dir(&fresh.0)?;
        Ok(fresh)
    }

    /// Replaces the app. `file` is genuine.
    pub(crate) fn put(&self, file: &[u8], version: &str) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("The update could not be installed: {e}");
        let fresh = self.fresh().map_err(failed)?;
        let new = match self {
            Place::Bundle(_) => {
                let packed = fresh.0.join("new.tar.gz");
                std::fs::write(&packed, file).map_err(failed)?;
                let done = Command::new("/usr/bin/tar").arg("-xzf").arg(&packed).arg("-C").arg(&fresh.0).status().map_err(failed)?;
                if !done.success() {
                    return Err("The update could not be unpacked. Is the disk full?".into());
                }
                fresh.0.join("stopenmotion.app")
            }
            Place::File(old) => {
                let new = fresh.0.join(old.file_name().unwrap_or_default());
                std::fs::write(&new, file).map_err(failed)?;
                #[cfg(unix)]
                std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(failed)?;
                new
            }
        };
        runs(&program(&new), version)?;

        // Both systems let one move a program that runs, but Windows does not let one delete it.
        let old = fresh.0.join("old");
        std::fs::rename(self.path(), &old).map_err(failed)?;
        if let Err(e) = std::fs::rename(&new, self.path()) {
            let _ = std::fs::rename(&old, self.path());
            return Err(failed(e));
        }
        Ok(())
    }

    /// Removes what an update had to leave behind because it was still in use.
    pub fn tidy(&self) {
        for entry in std::fs::read_dir(self.folder()).into_iter().flatten().flatten() {
            // Another app may be updating at this moment.
            let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
            if entry.file_name().to_string_lossy().starts_with(NEW) && age.is_some_and(|age| age > STALE) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

struct Fresh(PathBuf);

impl Drop for Fresh {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn program(app: &Path) -> PathBuf {
    if app.extension().is_some_and(|e| e == "app") { app.join("Contents/MacOS/stopenmotion") } else { app.to_owned() }
}

/// Whether a new version starts on this computer at all. If not, one would be left without any.
fn runs(program: &Path, version: &str) -> Result<(), String> {
    let mut command = Command::new(program);
    let command = quiet(command.arg("--version").stdin(Stdio::null()));
    let mut said = command.output();
    // A child that is started at this very moment, such as ffmpeg, can still hold the new file open.
    for _ in 0..20 {
        if !said.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::ExecutableFileBusy) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        said = command.output();
    }
    match said {
        Ok(out) if String::from_utf8_lossy(&out.stdout).trim() == format!("stopenmotion {version}") => Ok(()),
        Ok(out) => Err(format!("Version {version} does not run on this computer, so it was not installed. {}", String::from_utf8_lossy(&out.stderr).trim())),
        Err(e) => Err(format!("Version {version} does not run on this computer, so it was not installed: {e}")),
    }
}

/// Without the console window that Windows opens for it.
fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000);
    command
}

/// Starts the app that is at this place now. Only when this one has saved and is about to end.
/// `by_hand`: without the system knowing, for one that has no window.
pub fn relaunch(place: &Place, args: Vec<OsString>, by_hand: bool) -> std::io::Result<()> {
    let mut command = match place {
        // By way of the system, or it would count as a part of this one, for example where the camera is allowed.
        Place::Bundle(app) if !by_hand => {
            let mut open = Command::new("/usr/bin/open");
            open.arg("-n").arg(app).arg("--args");
            open
        }
        place => Command::new(program(place.path())),
    };
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(drop)
}
