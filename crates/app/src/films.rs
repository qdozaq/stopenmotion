//! The user's films, for the shelf to choose from.

use std::path::{Path, PathBuf};
use std::time::SystemTime;
use stopenmotion_core::{Project, store};

#[derive(Debug, Clone, PartialEq)]
pub struct Film {
    pub path: PathBuf,
    pub name: String,
    pub pictures: usize,
    pub seconds: f64,
    /// The picture that stands for it.
    pub cover: Option<PathBuf>,
    pub changed: SystemTime,
}

/// The films in a folder and those opened from elsewhere, the last one worked on first.
pub fn find(folder: &Path, elsewhere: &[PathBuf]) -> Vec<Film> {
    let inside = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let mut paths: Vec<PathBuf> = inside.chain(elsewhere.iter().cloned()).collect();
    paths.sort();
    paths.dedup();
    let mut films: Vec<Film> = paths.iter().filter_map(|p| read(p)).collect();
    films.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| a.name.cmp(&b.name)));
    films
}

fn read(path: &Path) -> Option<Film> {
    let file = path.join(store::FILE);
    let changed = file.metadata().and_then(|m| m.modified()).ok()?;
    // Not `store::load`, which looks for every picture. One that cannot be read is left out here;
    // opening its folder says why.
    let project: Project = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let pictures = project.picture_count();
    // From the middle, where something is going on; the first ones are often of an empty set.
    let filmed: Vec<usize> = (0..project.frames.len()).filter(|i| project.frames[*i].words.is_none()).collect();
    let film = filmed.get(filmed.len() / 2).and_then(|middle| project.film_at(*middle, 0));
    let cover = film.filter(|f| store::is_plain(f)).map(|f| store::frames_dir(path).join(f));
    let seconds = if project.fps > 0.0 { project.frames.len() as f64 / project.fps } else { 0.0 };
    Some(Film { path: path.to_owned(), name: project.shown_name().to_owned(), pictures, seconds, cover, changed })
}

/// Such as "3 days ago".
pub fn ago(changed: SystemTime) -> String {
    let minutes = changed.elapsed().unwrap_or_default().as_secs() / 60;
    let several = |n: u64, what: &str| if n == 1 { format!("1 {what} ago") } else { format!("{n} {what}s ago") };
    match minutes {
        0..=1 => "just now".into(),
        2..=59 => several(minutes, "minute"),
        60..=1439 => several(minutes / 60, "hour"),
        1440..=20159 => several(minutes / 1440, "day"),
        20160..=86399 => several(minutes / 10080, "week"),
        86400..=1051199 => several(minutes / 43200, "month"),
        _ => several(minutes / 525600, "year"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn films_are_found_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        for (i, name) in ["Old", "New"].into_iter().enumerate() {
            let mut p = Project { name: name.into(), ..Default::default() };
            p.insert(0, ["a.png", "b.png", "b.png", "../x.png"].map(String::from).into_iter().take(3 + i));
            store::save(&dir.path().join(name), &p).unwrap();
            let time = SystemTime::now() - Duration::from_secs(1000 - i as u64 * 100);
            std::fs::File::options().write(true).open(dir.path().join(name).join(store::FILE)).unwrap().set_modified(time).unwrap();
        }
        std::fs::create_dir(dir.path().join("not a film")).unwrap();
        std::fs::create_dir(dir.path().join("damaged")).unwrap();
        std::fs::write(dir.path().join("damaged").join(store::FILE), "{").unwrap();
        let films = find(dir.path(), &[dir.path().join("Old"), dir.path().join("gone")]);
        assert_eq!(films.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["New", "Old"]);
        assert_eq!((films[1].pictures, films[1].seconds), (2, 0.25));
        assert_eq!(films[1].cover, Some(dir.path().join("Old/frames/b.png")));
        assert!(find(&dir.path().join("nowhere"), &[]).is_empty());
    }

    #[test]
    fn ages_read_well() {
        let at = |minutes: u64| ago(SystemTime::now() - Duration::from_secs(minutes * 60));
        assert_eq!([0, 5, 60, 150, 1440, 4320, 20160, 100_000, 2_000_000].map(at), [
            "just now", "5 minutes ago", "1 hour ago", "2 hours ago", "1 day ago", "3 days ago", "2 weeks ago", "2 months ago",
            "3 years ago"
        ]);
        assert_eq!(ago(SystemTime::now() + Duration::from_secs(99)), "just now");
    }
}
