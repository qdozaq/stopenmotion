//! A project on disk is a folder: `project.json`, `frames/` and `overlays/`.

use crate::Project;
use serde::Serialize;
use std::fs::{self, File, TryLockError};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

pub const FILE: &str = "project.json";
const LOCK: &str = ".lock";
/// Of a project file. Those of long films have a few megabytes.
const MOST: u64 = 256 << 20;

/// Held while a project is open, so that a second window cannot overwrite it.
/// The system releases it when the process ends, however that happens.
pub struct Lock(#[expect(dead_code)] File);

/// None if the folder cannot be written to; there is nothing to protect then.
pub fn lock(dir: &Path) -> Result<Option<Lock>, String> {
    refuse_links(dir)?;
    let Ok(file) = File::options().create(true).truncate(false).write(true).open(dir.join(LOCK)) else {
        return Ok(None);
    };
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock(file))),
        Err(TryLockError::WouldBlock) => {
            let name = dir.file_name().unwrap_or_default().to_string_lossy();
            Err(format!("{name} is already open in another stopenmotion window"))
        }
        // Some network drives have no locks.
        Err(TryLockError::Error(_)) => Ok(None),
    }
}

pub fn frames_dir(dir: &Path) -> PathBuf {
    dir.join("frames")
}
pub fn overlays_dir(dir: &Path) -> PathBuf {
    dir.join("overlays")
}

/// JSON that people can read and compare, but with what is deep inside on one line: the points of a stroke
/// would otherwise take four lines each.
#[derive(Default)]
struct Lines {
    depth: usize,
    filled: bool,
}

impl Lines {
    const DEEP: usize = 7;

    fn begin<W: ?Sized + Write>(&mut self, to: &mut W, bracket: &[u8]) -> io::Result<()> {
        self.depth += 1;
        self.filled = false;
        to.write_all(bracket)
    }
    fn item<W: ?Sized + Write>(&mut self, to: &mut W, first: bool) -> io::Result<()> {
        to.write_all(if first { b"" } else { b"," })?;
        self.line(to, self.depth)
    }
    fn end<W: ?Sized + Write>(&mut self, to: &mut W, bracket: &[u8]) -> io::Result<()> {
        if self.filled {
            // Not as far in as what is inside.
            self.line(to, self.depth - 1)?;
        }
        self.depth -= 1;
        to.write_all(bracket)
    }
    fn line<W: ?Sized + Write>(&self, to: &mut W, depth: usize) -> io::Result<()> {
        if self.depth >= Lines::DEEP {
            return Ok(());
        }
        to.write_all(b"\n")?;
        (0..depth).try_for_each(|_| to.write_all(b"  "))
    }
}

impl serde_json::ser::Formatter for Lines {
    fn begin_array<W: ?Sized + Write>(&mut self, to: &mut W) -> io::Result<()> {
        self.begin(to, b"[")
    }
    fn begin_array_value<W: ?Sized + Write>(&mut self, to: &mut W, first: bool) -> io::Result<()> {
        self.item(to, first)
    }
    fn end_array_value<W: ?Sized + Write>(&mut self, _: &mut W) -> io::Result<()> {
        self.filled = true;
        Ok(())
    }
    fn end_array<W: ?Sized + Write>(&mut self, to: &mut W) -> io::Result<()> {
        self.end(to, b"]")
    }
    fn begin_object<W: ?Sized + Write>(&mut self, to: &mut W) -> io::Result<()> {
        self.begin(to, b"{")
    }
    fn begin_object_key<W: ?Sized + Write>(&mut self, to: &mut W, first: bool) -> io::Result<()> {
        self.item(to, first)
    }
    fn begin_object_value<W: ?Sized + Write>(&mut self, to: &mut W) -> io::Result<()> {
        to.write_all(if self.depth < Lines::DEEP { b": " } else { b":" })
    }
    fn end_object_value<W: ?Sized + Write>(&mut self, _: &mut W) -> io::Result<()> {
        self.filled = true;
        Ok(())
    }
    fn end_object<W: ?Sized + Write>(&mut self, to: &mut W) -> io::Result<()> {
        self.end(to, b"}")
    }
}

/// Writes through a temporary file, so a crash leaves the old project or the new one, never half.
pub fn save(dir: &Path, project: &Project) -> io::Result<()> {
    fs::create_dir_all(frames_dir(dir))?;
    let version = if project.overlays.iter().any(|o| o.is_sketch() || o.export.is_some()) {
        6
    } else if project.overlays.iter().any(|o| o.is_animated() || o.path.as_ref().is_some_and(|p| p.easing == crate::Easing::Hold)) {
        5
    } else if project.overlays.iter().any(|o| o.is_path()) {
        4
    } else if project.angles.is_empty() {
        1
    } else {
        2
    };
    let mut json = Vec::new();
    let mut to = serde_json::Serializer::with_formatter(&mut json, Lines::default());
    Project { version, ..project.clone() }.serialize(&mut to).map_err(io::Error::other)?;
    write_atomic(&dir.join(FILE), &json)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_with(path, bytes, File::options().write(true))
}

/// As [`write_atomic`], for what other users of the computer must not read.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = File::options();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    write_with(path, bytes, options.write(true))
}

/// A folder that other users of the computer cannot look into.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

fn write_with(path: &Path, bytes: &[u8], options: &mut fs::OpenOptions) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    // Nobody can have put a link there before, and a file that is there is not touched.
    name.push(format!(".{:016x}.tmp", RandomState::new().hash_one(std::process::id())));
    let tmp = path.with_file_name(name);
    let mut file = options.create_new(true).open(&tmp)?;
    let written = Ok(()).and_then(|()| {
        let f = &mut file;
        f.write_all(bytes)?;
        f.sync_all()
    });
    drop(file);
    written.and_then(|()| fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

pub struct Loaded {
    pub project: Project,
    /// Files of frames that are not there. The frames stay: the files may yet come back,
    /// for instance when a synced folder catches up.
    pub missing: Vec<String>,
}

/// Motion paths used to be in a list of their own, in front of everything, the last one foremost.
fn guides_to_layers(json: &mut serde_json::Value) {
    let shown = json["show_guides"] != false;
    let Some(serde_json::Value::Array(guides)) = json.as_object_mut().and_then(|p| p.remove("guides")) else { return };
    if guides.is_empty() {
        return;
    }
    let Some(layers) = json["overlays"].as_array().cloned().or_else(|| json.get("overlays").is_none().then(Vec::new)) else { return };
    let n = guides.len() as u64;
    let paths = guides.into_iter().enumerate().map(|(i, mut path)| {
        let mut layer = serde_json::json!({ "kind": "path", "row": n - 1 - i as u64 });
        for key in ["id", "name", "angle", "visible", "locked", "start"] {
            if let Some(value) = path.as_object_mut().and_then(|p| p.remove(key)) {
                layer[key] = value;
            }
        }
        if !shown {
            layer["visible"] = false.into();
        }
        layer["path"] = path;
        layer
    });
    let below = layers.into_iter().map(|mut layer| {
        layer["row"] = (layer["row"].as_u64().unwrap_or(0) + n).into();
        layer
    });
    json["overlays"] = below.chain(paths).collect();
}

/// Projects may come from anyone. A link in one could lead to any file of the user, which would then be shown, copied
/// or written over. The app never makes any.
fn refuse_links(dir: &Path) -> Result<(), String> {
    fn find(path: &Path) -> Option<PathBuf> {
        let kind = path.symlink_metadata().ok()?.file_type();
        if kind.is_symlink() {
            return Some(path.to_owned());
        }
        if !kind.is_dir() {
            return None;
        }
        // Most entries are pictures, and looking at each of them again would be slow.
        fs::read_dir(path).ok()?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink())).find_map(|e| find(&e.path()))
    }
    match [FILE, LOCK, "frames", "overlays"].iter().find_map(|name| find(&dir.join(name))) {
        None => Ok(()),
        Some(link) => Err(format!("{} is a link to another place on this computer, which no project has. It was not opened.", link.display())),
    }
}

pub fn load(dir: &Path) -> Result<Loaded, String> {
    refuse_links(dir)?;
    let path = dir.join(FILE);
    if path.metadata().is_ok_and(|m| !m.is_file() || m.len() > MOST) {
        return Err(format!("{} is not a project file, or far too large for one", path.display()));
    }
    let text = fs::read_to_string(&path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => format!("{} is not a stopenmotion project (no {FILE} in it)", dir.display()),
        _ => format!("Could not read {}: {e}", path.display()),
    })?;
    let damaged = |e: serde_json::Error| format!("{} is damaged: {e}", path.display());
    // First, because a later version may hold things that cannot be read here.
    let mut json: serde_json::Value = serde_json::from_str(&text).map_err(damaged)?;
    if json["version"].as_u64().is_some_and(|v| v == 3 || v > crate::project::VERSION.into()) {
        return Err("This project was made with another version of stopenmotion, and uses something this one does not have".into());
    }
    guides_to_layers(&mut json);
    let mut project: Project = serde_json::from_value(json).map_err(damaged)?;
    project.overlays.retain(|o| o.is_path() || o.is_sketch() || is_plain(&o.dir) && is_plain(&o.ext));
    project.sanitize();
    for i in (0..project.frames.len()).rev() {
        let frame = &mut project.frames[i];
        frame.angles.retain(|_, file| is_plain(file));
        if !is_plain(&frame.file) {
            frame.file.clear();
            if frame.angles.is_empty() {
                project.remove(i, i);
            }
        }
    }
    let frames = frames_dir(dir);
    let missing =
        project.frames.iter().flat_map(|f| f.pictures().into_values()).filter(|f| !frames.join(f).is_file()).collect();
    Ok(Loaded { project, missing })
}

/// A single file name: project files may come from anyone and must not reach outside their folder.
pub fn is_plain(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None)) && !name.contains(['/', '\\'])
}

/// Copies the pictures of a project to another folder, leaving out those that are there already.
/// `project.json` is up to the caller. `step` is called with the number of files done and in all,
/// and returns false to stop.
pub fn copy_pictures(from: &Path, to: &Path, step: &mut dyn FnMut(usize, usize) -> bool) -> io::Result<()> {
    let mut files = Vec::new();
    for dir in [frames_dir(from), overlays_dir(from)] {
        if dir.is_dir() {
            list(&dir, &mut files)?;
        }
    }
    fs::create_dir_all(frames_dir(to))?;
    for (i, file) in files.iter().enumerate() {
        if !step(i, files.len()) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let target = to.join(file.strip_prefix(from).map_err(io::Error::other)?);
        // Pictures never change once written, so the same size means the same picture.
        if fs::metadata(&target).is_ok_and(|t| fs::metadata(file).is_ok_and(|f| f.len() == t.len())) {
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(file, target)?;
    }
    Ok(())
}

fn list(dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            list(&entry.path(), files)?;
        } else if kind.is_file() {
            files.push(entry.path());
        } else {
            return Err(io::Error::other(format!("{} is not a file or folder", entry.path().display())));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, Overlay};

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project { name: "Løve \"1\"".into(), ..Default::default() };
        p.insert(0, ["000001.png".into()]);
        p.overlays.push(Overlay { id: 7, kind: Kind::Path, path: Some(Default::default()), ..Default::default() });
        p.overlays.push(Overlay { id: 8, dir: "8".into(), ..Default::default() });
        p.sanitize();
        save(dir.path(), &p).unwrap();
        fs::write(frames_dir(dir.path()).join("000001.png"), b"x").unwrap();
        let back = load(dir.path()).unwrap();
        assert_eq!(back.project, Project { version: 4, ..p });
        assert!(back.missing.is_empty());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "no temporary files left");
    }

    #[test]
    fn sketches_are_saved_short_and_only_newer_apps_open_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project { name: "Plan".into(), ..Default::default() };
        let stroke = crate::Stroke { points: (0..500).map(|i| crate::pt::pt(i as f32 / 1000.0, 0.1234)).collect(), arrow: true, ..Default::default() };
        let mut sketch = crate::SketchLayer::default();
        sketch.change(3, |strokes| strokes.extend([stroke.clone(), stroke]));
        sketch.change(9, |_| {});
        p.overlays.push(Overlay { id: 7, kind: Kind::Sketch, sketch: Some(sketch), ..Default::default() });
        p.sanitize();
        save(dir.path(), &p).unwrap();
        let text = fs::read_to_string(dir.path().join(FILE)).unwrap();
        // Each stroke on a line, and the rest as before.
        assert!(text.len() < 20_000 && text.lines().count() < 120, "{} {}", text.len(), text.lines().count());
        assert!(text.starts_with("{\n  \"version\": 6,\n  \"name\": \"Plan\","), "{text:.60}");
        assert!(text.contains("[0.499,0.1234]") && text.ends_with("\n}"));
        assert_eq!(load(dir.path()).unwrap().project, Project { version: 6, ..p.clone() });
        // Sketches were called drawings at first.
        let old = text.replace("\"kind\": \"sketch\"", "\"kind\": \"drawing\"").replace("\"sketches\"", "\"drawings\"");
        assert!(old.contains("\"drawing\"") && old.contains("\"drawings\""));
        fs::write(dir.path().join(FILE), old).unwrap();
        assert_eq!(load(dir.path()).unwrap().project, Project { version: 6, ..p.clone() });
        // All others look as they always did.
        p.overlays.clear();
        save(dir.path(), &p).unwrap();
        let text = fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert_eq!(text, serde_json::to_string_pretty(&Project { version: 1, ..p }).unwrap());
    }

    #[test]
    fn paths_from_before_they_were_layers_go_in_front() {
        let dir = tempfile::tempdir().unwrap();
        let old = r#"{"version":1,"show_guides":SHOWN,"overlays":[{"id":3,"name":"Walk","dir":"3","count":9,"row":0}],
            "guides":[{"id":1,"name":"A","visible":true,"start":4,"ticks":20,"easing":"cubic_in","anchors":[{"p":[0.1,0.2]},{"p":[1.0,0.2]}]},{"id":2,"name":"B","locked":true}]}"#;
        fs::write(dir.path().join(FILE), old.replace("SHOWN", "true")).unwrap();
        let p = load(dir.path()).unwrap().project;
        let layers: Vec<_> = p.front_first().iter().map(|o| (o.id, o.name.as_str(), o.kind, o.visible, o.locked)).collect();
        assert_eq!(layers, [(2, "B", Kind::Path, true, true), (1, "A", Kind::Path, true, false), (3, "Walk", Kind::Picture, true, false)]);
        let a = p.overlay(1).unwrap();
        let path = a.path.as_ref().unwrap();
        assert_eq!((a.start, a.end(12.0), path.easing, path.anchors.len()), (4, Some(24), crate::Easing::CubicIn, 2));
        // It is saved as a version that older apps know they cannot read.
        save(dir.path(), &p).unwrap();
        assert_eq!(load(dir.path()).unwrap().project, Project { version: 4, ..p });
        fs::write(dir.path().join(FILE), old.replace("SHOWN", "false")).unwrap();
        assert!(!load(dir.path()).unwrap().project.overlay(1).unwrap().visible);
    }

    #[test]
    fn hostile_files_are_dropped_and_missing_ones_reported() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::default();
        p.insert(0, ["../../etc/passwd".into(), "gone.png".into(), "ok.png".into(), "/etc/hosts".into()]);
        p.overlays.push(Overlay { dir: "..".into(), ..Default::default() });
        save(dir.path(), &p).unwrap();
        fs::write(frames_dir(dir.path()).join("ok.png"), b"x").unwrap();
        let back = load(dir.path()).unwrap();
        let files: Vec<_> = back.project.frames.iter().map(|f| f.file.as_str()).collect();
        assert_eq!(files, ["gone.png", "ok.png"]);
        assert_eq!(back.project.live_at, 2);
        assert_eq!(back.missing, ["gone.png"]);
        assert!(back.project.overlays.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn links_lead_nowhere() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let secret = outside.path().join("secret");
        fs::write(&secret, "mine").unwrap();
        save(dir.path(), &Project::default()).unwrap();
        fs::create_dir_all(overlays_dir(dir.path()).join("3")).unwrap();
        for place in ["frames/000001.png", "overlays/3/sound.wav", "overlays/4", ".lock"] {
            let link = dir.path().join(place);
            // Also where there is nothing yet: a new picture would be written there.
            for to in [&secret, &outside.path().join("new")] {
                symlink(to, &link).unwrap();
                assert!(load(dir.path()).err().unwrap().contains("is a link"), "{place}");
                assert!(lock(dir.path()).err().unwrap().contains("is a link"), "{place}");
                fs::remove_file(&link).unwrap();
            }
        }
        assert!(load(dir.path()).is_ok());
        // The project file itself is replaced, not what it leads to.
        fs::remove_file(dir.path().join(FILE)).unwrap();
        symlink(&secret, dir.path().join(FILE)).unwrap();
        assert!(load(dir.path()).is_err());
        write_private(&dir.path().join(FILE), b"{}").unwrap();
        assert_eq!(dir.path().join(FILE).symlink_metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_to_string(&secret).unwrap(), "mine");
        // A folder may itself be reached by a link.
        let link = outside.path().join("film");
        symlink(dir.path(), &link).unwrap();
        assert!(load(&link).is_ok());
    }

    #[test]
    fn a_project_opens_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let held = lock(dir.path()).unwrap();
        assert!(held.is_some());
        assert!(lock(dir.path()).err().unwrap().contains("already open"));
        drop(held);
        assert!(lock(dir.path()).unwrap().is_some());
    }

    #[test]
    fn copying_takes_pictures_and_can_be_repeated_or_stopped() {
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        save(from.path(), &Project::default()).unwrap();
        fs::create_dir_all(overlays_dir(from.path()).join("3")).unwrap();
        fs::write(overlays_dir(from.path()).join("3/000001.png"), "o").unwrap();
        fs::write(frames_dir(from.path()).join("a.png"), "a").unwrap();
        copy_pictures(from.path(), to.path(), &mut |_, _| true).unwrap();
        fs::write(frames_dir(from.path()).join("b.png"), "b").unwrap();
        let mut steps = 0;
        copy_pictures(from.path(), to.path(), &mut |_, all| { steps += 1; all == 3 }).unwrap();
        assert_eq!(steps, 3);
        assert_eq!(fs::read_to_string(frames_dir(to.path()).join("b.png")).unwrap(), "b");
        assert_eq!(fs::read_to_string(overlays_dir(to.path()).join("3/000001.png")).unwrap(), "o");
        assert!(!to.path().join(FILE).exists());
        assert!(copy_pictures(from.path(), to.path(), &mut |_, _| false).is_err());
    }

    #[test]
    fn errors_say_what_is_wrong() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).err().unwrap().contains("not a stopenmotion project"));
        fs::write(dir.path().join(FILE), "{ nope").unwrap();
        assert!(load(dir.path()).err().unwrap().contains("damaged"));
        fs::write(dir.path().join(FILE), r#"{"version": 99}"#).unwrap();
        assert!(load(dir.path()).err().unwrap().contains("another version"));
    }
}
