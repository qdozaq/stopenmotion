//! New versions of the app: looks for them now and then, and installs one when asked to. Nothing is replaced or
//! started again by itself.

use super::*;
use stopenmotion_update::{self as update, Newer, Place as Seat, Source};

/// Between two looks for a new version.
const AGAIN: Duration = Duration::from_secs(24 * 3600);
/// After the start, when there is more important work.
const AT_FIRST: Duration = Duration::from_secs(5);

pub(super) struct Updates {
    /// None if this is not a released build: those who build it themselves get new ones the same way.
    source: Option<Source>,
    next: Instant,
    state: Update,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    /// Not looked yet.
    Unknown,
    Looking,
    Newest,
    Available(Newer),
    Installing(Newer),
    /// In place, and used from the next start on.
    Installed(String),
    /// It could not be found out.
    Failed(String),
}

pub(super) struct Found {
    result: Result<Option<Newer>, String>,
    asked: bool,
}

impl Updates {
    pub(super) fn new(silent: bool) -> Updates {
        // To try updates out. What is installed has to be signed all the same.
        let feed = std::env::var("STOPENMOTION_UPDATE_FEED").ok();
        let released = option_env!("STOPENMOTION_RELEASE").is_some() && !silent;
        let mut source = (released || feed.is_some()).then(Source::default);
        if let (Some(source), Some(feed)) = (&mut source, feed) {
            source.feed = feed;
            if let Some(key) = std::env::var("STOPENMOTION_UPDATE_KEY").ok().filter(|_| cfg!(debug_assertions)) {
                source.key = key;
            }
        }
        if source.is_some() && let Ok(place) = Seat::of_this_app() {
            place.tidy();
        }
        Updates { source, next: Instant::now() + AT_FIRST, state: Update::Unknown }
    }
}

impl Engine {
    /// None if this app is not one that can be updated.
    pub fn update(&self) -> Option<&Update> {
        self.updates.source.as_ref().map(|_| &self.updates.state)
    }

    pub(super) fn update_state(&self) -> Value {
        match self.update() {
            None => Value::Null,
            Some(Update::Unknown) => json!("not checked"),
            Some(Update::Looking) => json!("checking"),
            Some(Update::Newest) => json!("up to date"),
            Some(Update::Available(n)) => json!({ "available": n.version, "page": n.page }),
            Some(Update::Installing(n)) => json!({ "installing": n.version }),
            Some(Update::Installed(version)) => json!({ "installed": version }),
            Some(Update::Failed(why)) => json!({ "failed": why }),
        }
    }

    pub(super) fn look_for_updates(&mut self, asked: bool) -> Outcome {
        let Some(source) = self.updates.source.clone() else {
            return Err("This app was built from source, so it is not updated from releases".into());
        };
        if matches!(self.updates.state, Update::Looking | Update::Installing(_) | Update::Installed(_)) {
            return Ok(());
        }
        self.updates.next = Instant::now() + AGAIN;
        self.updates.state = Update::Looking;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let result = update::check(&source, env!("CARGO_PKG_VERSION"));
            let _ = tx.send(Message::Update(Found { result, asked }));
            wake();
        });
        Ok(())
    }

    pub(super) fn found_update(&mut self, found: Found) {
        self.updates.state = match found.result {
            Ok(None) => Update::Newest,
            Ok(Some(newer)) => {
                self.log.add(Level::Info, "app", "update available", json!(newer.version));
                Update::Available(newer)
            }
            Err(why) => {
                // Whoever is offline on set need not hear of it.
                self.log.add(Level::Info, "app", "no answer about updates", json!(why));
                if found.asked { Update::Failed(why) } else { Update::Unknown }
            }
        };
    }

    pub(super) fn run_updates(&mut self) {
        if self.settings.updates && self.updates.source.is_some() && Instant::now() >= self.updates.next {
            let _ = self.look_for_updates(false);
        }
        // It ended without success, or was cancelled. One can try again.
        if let Update::Installing(newer) = &self.updates.state
            && !self.jobs.iter().any(|j| j.label.starts_with(UPDATING))
        {
            self.updates.state = Update::Available(newer.clone());
        }
    }

    pub(super) fn install_update(&mut self) -> Outcome {
        let (Some(source), Update::Available(newer)) = (self.updates.source.clone(), self.updates.state.clone()) else {
            return Err("There is no update to install. Check for updates first.".into());
        };
        let seat = Seat::of_this_app()?;
        self.updates.state = Update::Installing(newer.clone());
        self.start_job(&format!("{UPDATING} {}", newer.version), true, move |progress| {
            update::install(&source, &newer, &seat, &mut |done| {
                progress.set(done);
                !progress.is_cancelled()
            })?;
            Ok(Done::Updated(newer.version))
        });
        Ok(())
    }

    pub(super) fn updated(&mut self, version: String) {
        self.log.add(Level::Info, "app", "update installed", json!(version));
        self.updates.state = Update::Installed(version);
    }

    /// Saves, closes the app and opens it again, with this project.
    pub(super) fn restart(&mut self) -> Outcome {
        if self.take.is_some() || self.timer_at.is_some() || !self.shots.is_empty() || !self.jobs.is_empty() {
            return Err("Finish capturing, recording and exporting first, then restart".into());
        }
        Seat::of_this_app()?;
        self.restarting = true;
        Ok(())
    }

    /// Whether the window is to close, for a new start.
    pub fn restarting(&self) -> bool {
        self.restarting
    }

    /// After everything is saved.
    pub(super) fn leave_word(&self) {
        if self.restarting {
            let dir = self.dir.join("project.json").exists().then(|| self.dir.clone());
            *AGAIN_WITH.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
        }
    }
}

/// Set once the app has ended in order to start again, with the project it had.
static AGAIN_WITH: std::sync::Mutex<Option<Option<PathBuf>>> = std::sync::Mutex::new(None);

/// At the very end of the program: opens the app again if that was wanted. `args` are the ones it had, without a
/// project.
pub fn start_again(mut args: Vec<std::ffi::OsString>, headless: bool) -> Result<(), String> {
    let Some(dir) = AGAIN_WITH.lock().unwrap_or_else(|e| e.into_inner()).take() else { return Ok(()) };
    args.extend(dir.map(PathBuf::into_os_string));
    update::relaunch(&Seat::of_this_app()?, args, headless).map_err(|e| format!("Could not open the app again: {e}"))
}

const UPDATING: &str = "Installing version";
