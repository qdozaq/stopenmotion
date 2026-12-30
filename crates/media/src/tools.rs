//! Finding ffmpeg, ffprobe, yt-dlp and the JavaScript runtimes yt-dlp can use.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf, absolute};

use crate::{Error, Result};

/// An app opened from Finder gets a PATH without any of these.
///
/// On Windows such a path would be one on the current disk, where any user may be able to make folders.
const SYSTEM_DIRS: &[&str] = if cfg!(windows) { &[] } else { &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] };
/// Relative to the home directory. The last two are where deno and volta (node) install themselves.
const HOME_DIRS: [&str; 3] = [".local/bin", ".deno/bin", ".volta/bin"];

/// Finds an external program: `STOPENMOTION_<NAME>` (`yt-dlp` -> `STOPENMOTION_YT_DLP`), then
/// PATH, then the usual install folders. An override that is not an executable file finds nothing.
pub fn find_tool(name: &str) -> Option<PathBuf> {
    find(name, env::var_os(override_variable(name)), env::var_os("PATH"))
}

pub(crate) fn require_tool(name: &str) -> Result<PathBuf> {
    find_tool(name).ok_or_else(|| {
        let variable = override_variable(name);
        Error::MissingTool(match env::var_os(&variable) {
            Some(path) if !path.is_empty() => {
                format!("{variable} is set to {}, which is not a program", path.display())
            }
            _ => {
                let formula = if name == "ffprobe" { "ffmpeg" } else { name };
                format!("{name} was not found. {}", how_to_install(formula))
            }
        })
    })
}

/// With what most people have.
fn how_to_install(name: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("Install it with: brew install {name}")
    } else if cfg!(windows) {
        format!("Install it with: winget install {name}, then open the app again")
    } else {
        format!("Install {name} with your package manager, such as: apt install {name}")
    }
}

fn override_variable(name: &str) -> String {
    format!("STOPENMOTION_{}", name.to_uppercase().replace('-', "_"))
}

fn find(name: &str, chosen: Option<OsString>, path: Option<OsString>) -> Option<PathBuf> {
    let found = match chosen.filter(|chosen| !chosen.is_empty()) {
        Some(chosen) => Some(PathBuf::from(chosen)).filter(|file| is_executable(file)),
        None => {
            let home = env::home_dir();
            env::split_paths(&path.unwrap_or_default())
                .filter(|dir| !dir.as_os_str().is_empty())
                .chain(SYSTEM_DIRS.iter().map(PathBuf::from))
                .chain(HOME_DIRS.iter().filter_map(|dir| Some(home.as_ref()?.join(dir))))
                .map(|dir| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)))
                .find(|file| is_executable(file))
        }
    };
    // Children run in another working directory, so a relative path would not resolve there.
    found.and_then(|file| absolute(file).ok())
}

fn is_executable(file: &Path) -> bool {
    file.metadata().is_ok_and(|meta| {
        #[cfg(unix)]
        let runs = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
        #[cfg(not(unix))]
        let runs = true;
        meta.is_file() && runs
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn override_wins_and_a_broken_one_finds_nothing() {
        let sh = Some(OsString::from("/bin/sh"));
        assert_eq!(find("ls", sh, Some("/bin".into())), Some("/bin/sh".into()));
        assert_eq!(find("ls", Some("/nope".into()), Some("/bin".into())), None);
        assert_eq!(find("ls", Some("".into()), Some("/bin".into())), Some("/bin/ls".into()));
        assert_eq!(override_variable("yt-dlp"), "STOPENMOTION_YT_DLP");
    }

    #[test]
    fn install_folders_are_searched_without_a_path() {
        assert_eq!(find("env", None, None), Some("/usr/bin/env".into()));
        assert_eq!(find("no-such-program", None, Some("/bin".into())), None);
    }

    #[test]
    fn missing_tool_says_how_to_install_it() {
        let error = require_tool("no-such-program").unwrap_err();
        assert!(matches!(error, Error::MissingTool(_)));
        assert!(error.to_string().starts_with("no-such-program was not found. Install "));
    }
}
