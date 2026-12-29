//! Putting finished files in place without ever harming what was there before.

use std::ffi::OsString;
use std::fmt::Display;
use std::fs;
use std::io;
use std::path::{Path, PathBuf, absolute};

use tempfile::TempDir;

use crate::{Error, Result};

/// `Could not <action> <path>: <reason>`. A bare io::Error does not say which file it is about.
pub fn failed(action: &str, path: &Path, reason: impl Display) -> Error {
    Error::Failed(format!("Could not {action} {}: {reason}", path.display()))
}

/// Hidden scratch folder next to where the results will go, so that moving them is a rename.
pub fn scratch_dir(parent: &Path) -> Result<TempDir> {
    tempfile::Builder::new()
        .prefix(".stopenmotion-")
        .tempdir_in(parent)
        .map_err(|error| failed("write to", parent, error))
}

/// A path ffmpeg cannot mistake for an option, another protocol or a file-name pattern.
pub fn ffmpeg_url(path: &Path) -> Result<OsString> {
    let mut url = OsString::from("file:");
    url.push(absolute(path)?);
    Ok(url)
}

/// Moves `names` from `from` to `to`, replacing files of the same name. All or nothing:
/// if one cannot be moved, the ones already moved are taken back and the old files restored.
pub fn move_into(from: &Path, to: &Path, names: &[String]) -> Result<Vec<PathBuf>> {
    let mut replaced = scratch_dir(to)?;
    let mut moved = Vec::with_capacity(names.len());
    for name in names {
        let target = to.join(name);
        let result = set_aside(&target, &replaced.path().join(name))
            .and_then(|()| fs::rename(from.join(name), &target));
        if let Err(error) = result {
            let mut undone = put_back(replaced.path(), to, name).is_ok();
            for (name, target) in names.iter().zip(&moved) {
                undone &= match put_back(replaced.path(), to, name) {
                    Ok(true) => true,
                    Ok(false) => fs::remove_file(target).is_ok(),
                    Err(_) => false,
                };
            }
            if !undone {
                // Better a stray hidden folder than a lost original.
                replaced.disable_cleanup(true);
            }
            return Err(failed("write", &target, error));
        }
        moved.push(target);
    }
    Ok(moved)
}

/// False if there was no such file before.
fn put_back(aside: &Path, to: &Path, name: &str) -> io::Result<bool> {
    match fs::rename(aside.join(name), to.join(name)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Moves an existing file out of the way. A folder of that name is an error.
fn set_aside(target: &Path, aside: &Path) -> io::Result<()> {
    match target.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Err(io::Error::other("a folder with that name exists")),
        Ok(_) => fs::rename(target, aside),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_move_restores_everything() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(to.join("c")).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(from.join(name), "new").unwrap();
        }
        fs::write(to.join("a"), "old").unwrap();
        let names = ["a", "b", "c"].map(String::from);

        let error = move_into(&from, &to, &names).unwrap_err().to_string();
        assert!(error.contains("a folder with that name exists"), "{error}");
        assert_eq!(fs::read_to_string(to.join("a")).unwrap(), "old");
        assert!(!to.join("b").exists());
        assert!(to.join("c").is_dir());
        assert_eq!(fs::read_dir(&to).unwrap().count(), 2, "scratch folder left behind");

        fs::remove_dir(to.join("c")).unwrap();
        fs::write(from.join("a"), "new").unwrap();
        fs::write(from.join("b"), "new").unwrap();
        assert_eq!(move_into(&from, &to, &names).unwrap().len(), 3);
        assert_eq!(fs::read_to_string(to.join("a")).unwrap(), "new");
    }
}
