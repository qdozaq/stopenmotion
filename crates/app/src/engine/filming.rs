//! The cameras, one for each angle, and taking a picture with all of them at once.

use super::*;
use stopenmotion_core::Pictures;

const STARTING: &str = "The camera is still starting";

/// The camera of one angle.
#[derive(Default)]
pub(super) struct Eye {
    pub camera: Option<String>,
    stream: Option<Stream>,
    /// Says why it cannot be used, whatever the stream says.
    pub error: Option<String>,
    /// As last seen, to log changes.
    status: Option<Status>,
    /// It failed and is not there; it is opened again when it is.
    gone: bool,
    /// Of the last picture taken from its live view.
    last_seq: u64,
    taken_at: Option<Instant>,
}

impl Eye {
    fn status(&self) -> Option<Status> {
        let stream = self.stream.as_ref()?;
        Some(self.error.clone().map_or_else(|| stream.status(), Status::Failed))
    }
    fn live_frame(&self) -> Option<Arc<camera::Frame>> {
        match self.status() {
            Some(Status::Failed(_)) => None,
            _ => self.stream.as_ref()?.latest(),
        }
    }
    pub fn trouble(&self, trouble: camera::Trouble) {
        if let Some(stream) = &self.stream {
            stream.sim_trouble(trouble);
        }
    }
    fn takes_photos(&self) -> bool {
        self.stream.as_ref().is_some_and(Stream::takes_photos)
    }
}

/// What one press of the button is to become: a frame with a picture from each angle.
pub(super) struct Shot {
    id: u64,
    epoch: u64,
    dir: PathBuf,
    began: Instant,
    /// The picture that it replaces.
    retake: Option<Retake>,
    parts: BTreeMap<u64, Part>,
}

enum Part {
    /// To be taken from the live view.
    Wanted,
    /// Taken, or being taken by the camera; it will be heard of.
    Coming,
    /// The file, and its size if that is not the live view's.
    Done(String, Option<(u32, u32)>),
    Failed(String),
}

/// What a picture is for.
#[derive(Clone)]
pub(super) struct Place {
    shot: u64,
    angle: u64,
    dir: PathBuf,
}

pub(super) enum Picture {
    Live(Arc<camera::Frame>),
    Jpeg(Vec<u8>),
}

/// The file of a new picture, and its size if that is not the live view's.
pub(super) type Saved = Result<(String, Option<(u32, u32)>), String>;

/// A camera's id as a project may keep it: without any password in its address.
pub(super) fn plain_id(id: &str) -> String {
    match id.split_once("://") {
        Some((scheme, _)) => format!("{scheme}://{}", camera::without_password(id)),
        None => id.to_owned(),
    }
}

impl Engine {
    // ---- What the interface shows ----

    /// The camera of the angle that is shown.
    pub fn camera(&self) -> Option<&str> {
        self.eyes.get(&self.project.view)?.camera.as_deref()
    }
    /// What the live view of an angle shows now.
    pub fn live_frame_of(&self, angle: u64) -> Option<Arc<camera::Frame>> {
        self.eyes.get(&angle)?.live_frame()
    }
    pub fn live_frame(&self) -> Option<Arc<camera::Frame>> {
        self.live_frame_of(self.project.view)
    }
    /// None when the angle's camera is off.
    pub fn camera_status_of(&self, angle: u64) -> Option<Status> {
        self.eyes.get(&angle)?.status()
    }
    pub fn camera_status(&self) -> Option<Status> {
        self.camera_status_of(self.project.view)
    }
    pub fn camera_name_of(&self, angle: u64) -> &str {
        let Some(id) = self.eyes.get(&angle).and_then(|e| e.camera.as_deref()) else { return "No camera" };
        self.cameras.iter().find(|c| c.id == id).map_or("Camera not connected", |c| &c.name)
    }
    pub fn camera_name(&self) -> &str {
        self.camera_name_of(self.project.view)
    }
    /// The angle that a camera is used for.
    pub fn angle_with(&self, camera: &str) -> Option<u64> {
        self.eyes.iter().find(|(_, e)| e.camera.as_deref() == Some(camera)).map(|(id, _)| *id)
    }
    /// Whether the camera makes its own photos, which takes a moment, instead of using its live view.
    pub fn takes_photos(&self) -> bool {
        self.eyes.get(&self.project.view).is_some_and(Eye::takes_photos)
    }
    /// Whether a camera is at work on a photo, so that nothing in front of it may move.
    pub fn exposing(&self) -> bool {
        !self.shots.is_empty() && self.eyes.values().any(Eye::takes_photos)
    }
    /// Whether there is a camera to take a picture with, for any angle.
    pub fn can_capture(&self) -> bool {
        self.eyes.values().any(|e| e.live_frame().is_some())
    }
    /// Frames asked for but not yet in the timeline.
    pub fn captures_pending(&self) -> usize {
        self.shots.len()
    }
    pub(super) fn cameras_state(&self) -> Value {
        let angles = self.project.angle_ids().map(|id| {
            json!({ "id": id, "name": self.project.angle_name(id), "camera": self.camera_state(id) })
        });
        angles.collect()
    }
    pub(super) fn camera_state(&self, angle: u64) -> Value {
        let status = match self.camera_status_of(angle) {
            None => json!("off"),
            Some(Status::Starting) => json!("starting"),
            Some(Status::Running) => json!("running"),
            Some(Status::Failed(e)) => json!({ "failed": e }),
        };
        json!({
            "id": self.eyes.get(&angle).and_then(|e| e.camera.as_deref()).map(plain_id),
            "name": self.camera_name_of(angle),
            "status": status,
            "size": self.live_frame_of(angle).map(|f| [f.width, f.height]),
            "takes_photos": self.eyes.get(&angle).is_some_and(Eye::takes_photos),
        })
    }

    // ---- Which cameras there are ----

    pub(super) fn list_cameras(&mut self) {
        if std::mem::replace(&mut self.listing, true) {
            return;
        }
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Message::Cameras(camera::list()));
            wake();
        });
    }

    pub(super) fn found_cameras(&mut self, mut list: Vec<CameraInfo>) {
        (self.listing, self.asked_to_look) = (false, false);
        self.looked_at = Instant::now();
        list.extend(self.phones.iter().cloned());
        let addresses = self.settings.network_cameras.iter();
        list.extend(addresses.filter_map(|a| camera::network_camera(a).ok()));
        if self.angle_with(camera::SIM_DSLR_ID).is_some() {
            list.push(CameraInfo::simulated_dslr());
        }
        // Simulated ones last; the rest stay in the order they were found in.
        list.sort_by_key(|c| c.kind == camera::Kind::Simulated);
        if list != self.cameras {
            let names: Vec<_> = list.iter().map(|c| c.name.as_str()).collect();
            self.log.add(Level::Info, "camera", "cameras found", json!(names));
        }
        let new = |c: &&CameraInfo| {
            matches!(c.kind, camera::Kind::Webcam | camera::Kind::Dslr) && !self.cameras.contains(c)
        };
        let found = list.iter().filter(|_| self.camera_chosen).filter(new).find(|c| self.angle_with(&c.id).is_none());
        let found = found.map(|c| format!("{} is connected. Choose it in the camera menu to use it.", c.name));
        self.cameras = list;
        if let Some(text) = found {
            self.notify(Level::Info, "camera", "camera connected", text, None);
        }
        self.reopen_cameras();
        if !std::mem::replace(&mut self.camera_chosen, true) {
            let known = |id: &String| id == "none" || self.cameras.iter().any(|c| c.id == *id);
            let elsewhere = |c: &&CameraInfo| self.project.angles.iter().any(|a| a.camera == Some(plain_id(&c.id)));
            let free = self.cameras.iter().find(|c| !elsewhere(c)).map(|c| c.id.clone());
            let first = self.first_camera.take().filter(known).or(free).filter(|id| id != "none");
            self.open_camera(0, first);
        }
    }

    /// Looks for cameras that came and went.
    pub(super) fn watch_cameras(&mut self) {
        let phones = self.opener.connected_phones();
        let new = phones.iter().find(|p| !self.phones.iter().any(|old| old.id == p.id)).map(|p| p.id.clone());
        let more = phones.into_iter().filter(|p| !self.phones.contains(p)).collect::<Vec<_>>();
        if !more.is_empty() {
            for phone in &more {
                self.notify(Level::Info, "camera", "phone connected", format!("{} is connected", phone.name), None);
            }
            self.phones.retain(|p| !more.iter().any(|m| m.id == p.id));
            self.cameras.retain(|c| !more.iter().any(|m| m.id == c.id));
            self.phones.extend(more.iter().cloned());
            self.cameras.splice(0..0, more);
            self.reopen_cameras();
        }
        // It was just connected on purpose, so it is to be used.
        if let Some(id) = new.filter(|id| self.angle_with(id).is_none()) {
            self.camera_chosen = true;
            let shown = self.camera().and_then(|id| self.cameras.iter().find(|c| c.id == id));
            let busy = shown.is_some_and(|c| c.kind == camera::Kind::Phone)
                && matches!(self.camera_status(), Some(Status::Running | Status::Starting));
            let _ = self.dispatch(if busy {
                Action::AddAngle { camera: Some(id), name: None }
            } else {
                Action::SelectCamera { id: Some(id) }
            });
        }
        if self.looked_at.elapsed() > LOOK_AGAIN && !self.playing() {
            self.list_cameras();
        }
        self.follow_angles();
    }

    /// Has a camera open for each angle of the project, and for no other. Angles come and go with
    /// undo and with projects.
    pub(super) fn follow_angles(&mut self) {
        if !self.camera_chosen {
            return;
        }
        let project = &self.project;
        self.eyes.retain(|id, _| project.has_angle(*id));
        let current = |id| self.eyes.get(&id).map(|e| e.camera.as_deref().map(plain_id));
        let changed: Vec<_> = project
            .angles
            .iter()
            .filter(|a| current(a.id) != Some(a.camera.clone()))
            .map(|a| (a.id, a.camera.clone()))
            .collect();
        for (angle, camera) in changed {
            self.open_camera(angle, camera);
        }
    }

    /// Opens cameras again that were gone and are back.
    fn reopen_cameras(&mut self) {
        let mut back = Vec::new();
        for (angle, eye) in &mut self.eyes {
            let Some(id) = &eye.camera else { continue };
            if !self.cameras.iter().any(|c| plain_id(&c.id) == plain_id(id)) {
                eye.gone = matches!(eye.status(), Some(Status::Failed(_)));
            } else if eye.gone {
                back.push((*angle, id.clone()));
            }
        }
        for (angle, id) in back {
            self.open_camera(angle, Some(id));
        }
    }

    pub(super) fn open_camera(&mut self, angle: u64, id: Option<String>) {
        // Close the old one first: it may be the same device.
        self.eyes.remove(&angle);
        self.forget_look();
        for part in self.shots.iter_mut().filter_map(|s| s.parts.get_mut(&angle)) {
            if matches!(part, Part::Wanted) {
                *part = Part::Failed("The camera was changed before it captured.".into());
            }
        }
        let simulated = CameraInfo::simulated_dslr();
        if id.as_ref() == Some(&simulated.id) && !self.cameras.contains(&simulated) {
            self.cameras.push(simulated);
        }
        let id = id.map(|id| self.whole_id(id));
        let user = id.as_deref().and_then(|id| self.angle_with(id));
        let error = user.map(|user| {
            format!("{} uses this camera already. Choose another one for this angle.", self.project.angle_name(user))
        });
        // A project from someone else must not make this computer call an address.
        let error = error.or_else(|| self.check_added(id.as_deref()).err());
        let stream = id.as_deref().map(|id| {
            // An id that no camera has: the stream only says that it is not there.
            self.opener.open(if error.is_some() { "" } else { id }, self.wake.clone())
        });
        self.eyes.insert(angle, Eye { camera: id, stream, error, ..Default::default() });
    }

    /// The user's choice of a camera for an angle.
    pub(super) fn choose_camera(&mut self, angle: u64, id: Option<String>) -> Outcome {
        let id = id.filter(|id| id != "none").map(|id| self.whole_id(id));
        self.check_unused(angle, id.as_deref())?;
        self.check_added(id.as_deref())?;
        if let Some(a) = self.project.angles.iter_mut().find(|a| a.id == angle) {
            a.camera = id.as_deref().map(plain_id);
            self.changed();
        } else if !self.phones.iter().any(|p| Some(&p.id) == id.as_ref()) {
            // A phone has to be connected anew each time the app starts.
            self.settings.camera = Some(id.clone().unwrap_or_else(|| "none".into()));
            self.settings_dirty = Some(Instant::now());
        }
        self.open_camera(angle, id);
        Ok(())
    }

    /// The camera's own id. Projects, agents and scripts have it without a password.
    pub(super) fn whole_id(&self, id: String) -> String {
        if self.cameras.iter().any(|c| c.id == id) {
            return id;
        }
        let same = self.cameras.iter().find(|c| plain_id(&c.id) == plain_id(&id));
        same.map_or(id, |c| c.id.clone())
    }

    /// Only the user's own network cameras are called.
    fn check_added(&self, id: Option<&str>) -> Outcome {
        match id.filter(|id| id.contains("://") && !self.settings.network_cameras.iter().any(|a| a == id)) {
            Some(id) => Err(format!("The network camera {} is not one of yours. Add it in the camera menu to use it.", camera::without_password(id))),
            None => Ok(()),
        }
    }

    pub(super) fn check_unused(&self, angle: u64, id: Option<&str>) -> Outcome {
        match id.and_then(|id| self.angle_with(id)).filter(|user| *user != angle) {
            Some(user) => Err(format!("{} uses this camera already", self.project.angle_name(user))),
            None => Ok(()),
        }
    }

    /// For cameras that are no more.
    pub(super) fn let_go(&mut self, ids: &[String]) {
        for id in ids {
            if let Some(angle) = self.angle_with(id) {
                let _ = self.choose_camera(angle, None);
            }
        }
        self.cameras.retain(|c| !ids.contains(&c.id));
    }

    pub(super) fn watch_eyes(&mut self) {
        let angles: Vec<u64> = self.eyes.keys().copied().collect();
        for angle in angles {
            let status = self.camera_status_of(angle);
            if self.eyes[&angle].status != status {
                let name = self.camera_name_of(angle).to_owned();
                match &status {
                    Some(Status::Failed(e)) => self.log.add(Level::Error, "camera", "camera failed", json!(e)),
                    Some(Status::Running) => self.log.add(Level::Info, "camera", "camera running", json!(name)),
                    Some(Status::Starting) => self.log.add(Level::Info, "camera", "camera starting", json!(name)),
                    None => self.log.add(Level::Info, "camera", "camera off", Value::Null),
                }
                self.eyes.get_mut(&angle).expect("it was there above").status = status;
            }
            // Until there are pictures, the angle takes the camera's shape.
            if let Some(f) = self.live_frame_of(angle)
                && self.project.size_of(angle) != (f.width, f.height)
                && !self.project.has_pictures(angle)
            {
                self.project.set_size(angle, (f.width, f.height));
            }
        }
    }

    // ---- Taking pictures ----

    /// Takes a picture when the timer says so. Not while the film plays: someone is looking at that.
    pub(super) fn run_timer(&mut self) {
        let Some(at) = self.timer_at.filter(|at| *at <= Instant::now()) else { return };
        let every = Duration::from_secs_f64(self.settings.timer);
        if self.playing() || !self.shots.is_empty() {
            self.timer_at = Some(Instant::now() + Duration::from_secs(1).min(every));
            return;
        }
        // From when it was due, so that it does not fall behind.
        self.timer_at = Some((at + every).max(Instant::now() + every / 2));
        if self.dispatch(Action::Capture).is_err() {
            self.timer_at = None;
        }
    }

    /// Takes a picture with every camera that is on. If one of them is not ready nothing is taken:
    /// once the scene has moved on, a missing angle cannot be made up for.
    pub(super) fn capture(&mut self) -> Outcome {
        let mut parts = BTreeMap::new();
        for angle in self.project.angle_ids() {
            let problem = match self.camera_status_of(angle) {
                None => continue,
                Some(Status::Running) => {
                    parts.insert(angle, Part::Wanted);
                    continue;
                }
                Some(Status::Failed(e)) => e,
                Some(Status::Starting) => STARTING.into(),
            };
            return Err(match self.project.angles.len() {
                0 => problem,
                _ => format!(
                    "Nothing was captured: {} is not ready. {problem} To continue without it, set its camera to No camera.",
                    self.project.angle_name(angle),
                ),
            });
        }
        if parts.is_empty() {
            if !self.camera_chosen {
                return Err(STARTING.into());
            }
            return Err("Choose a camera first, at the top of the window".into());
        }
        let dir = store::frames_dir(&self.make_dir()?);
        self.halt();
        let retake = self.retaking().then(|| {
            let id = self.retake.as_ref().map_or(0, |r| r.id);
            self.end_retake();
            Retake { id, then: None }
        });
        self.pos = self.project.live_at;
        (self.picked, self.selected) = (None, Selected::None);
        // A camera that takes its own photos is watched by its live view, which looks the same.
        let view = self.project.view;
        if let Some(frame) = self.eyes.get(&view).filter(|e| e.takes_photos()).and_then(Eye::live_frame) {
            self.keep_look(view, frame);
        }
        let id = self.fresh_id();
        for (angle, part) in &mut parts {
            let Some(stream) = self.eyes[angle].stream.as_ref().filter(|s| s.takes_photos()) else { continue };
            *part = Part::Coming;
            let place = Place { shot: id, angle: *angle, dir: dir.clone() };
            let (to_save, tx, wake) = (self.to_save.clone(), self.tx.clone(), self.wake.clone());
            stream.take(Taken::new(move |photo| match photo {
                Ok(jpeg) => drop(to_save.send((place, Picture::Jpeg(jpeg)))),
                Err(e) => {
                    let _ = tx.send(Message::Captured { place, result: Err(e) });
                    wake();
                }
            }));
        }
        self.shots.push_back(Shot { id, epoch: self.epoch, dir, began: Instant::now(), retake, parts });
        self.take_pictures();
        Ok(())
    }

    /// Hands live pictures to the saver, a different and recent one for each picture asked for.
    pub(super) fn take_pictures(&mut self) {
        let mut taken = None;
        for (angle, eye) in &mut self.eyes {
            let wanted = |s: &&mut Shot| matches!(s.parts.get(angle), Some(Part::Wanted));
            let Some(shot) = self.shots.iter_mut().find(wanted) else { continue };
            let fresh = eye
                .live_frame()
                .filter(|f| f.seq >= eye.last_seq + 2 && f.at.elapsed() < Duration::from_millis(500));
            if let Some(frame) = fresh {
                eye.last_seq = frame.seq;
                eye.taken_at = Some(Instant::now());
                if *angle == self.project.view {
                    self.shutter_at = Some(Instant::now());
                }
                shot.parts.insert(*angle, Part::Coming);
                let place = Place { shot: shot.id, angle: *angle, dir: shot.dir.clone() };
                if *angle == self.project.view {
                    taken = Some((*angle, frame.clone()));
                }
                let _ = self.to_save.send((place, Picture::Live(frame)));
                if let Some(stream) = &eye.stream {
                    stream.sim_advance();
                }
            } else if eye.taken_at.map_or(shot.began, |at| at.max(shot.began)).elapsed() > CAPTURE_TIMEOUT {
                for part in self.shots.iter_mut().filter_map(|s| s.parts.get_mut(angle)) {
                    if matches!(part, Part::Wanted) {
                        *part = Part::Failed("The camera stopped sending images.".into());
                    }
                }
            }
        }
        if let Some((angle, frame)) = taken {
            self.keep_look(angle, frame);
        }
        self.finish_shots();
    }

    pub(super) fn captured(&mut self, place: Place, result: Saved) {
        if let Some(shot) = self.shots.iter_mut().find(|s| s.id == place.shot) {
            let part = match result {
                Ok((file, size)) => Part::Done(file, size),
                Err(e) => Part::Failed(e),
            };
            shot.parts.insert(place.angle, part);
        }
        self.finish_shots();
    }

    /// Puts complete shots in the timeline, in the order they were asked for.
    fn finish_shots(&mut self) {
        let complete = |s: &Shot| s.parts.values().all(|p| matches!(p, Part::Done(..) | Part::Failed(_)));
        while self.shots.front().is_some_and(complete) {
            let shot = self.shots.pop_front().expect("there is one");
            let (mut taken, mut sizes, mut failed) = (Pictures::new(), Vec::new(), Vec::new());
            for (angle, part) in shot.parts {
                match part {
                    Part::Done(file, size) => {
                        taken.insert(angle, file);
                        sizes.extend(size.map(|size| (angle, size)));
                    }
                    Part::Failed(why) => failed.push((angle, why)),
                    Part::Wanted | Part::Coming => {}
                }
            }
            if taken.is_empty() {
                // It is still to be taken again, unless the user has moved on to something else.
                if let Some(id) = shot.retake.map(|r| r.id).filter(|_| shot.epoch == self.epoch && self.slot() == Slot::Live && !self.retaking())
                    && let Some(frame) = self.project.frames.iter().position(|f| f.id == id)
                {
                    let _ = self.dispatch(Action::RetakeFrame { frame });
                }
                if let Some((_, why)) = failed.into_iter().next() {
                    let text = format!("{why} Nothing was captured.");
                    // One camera that stops can fail many at once.
                    if !self.notices.iter().any(|n| n.text == text) {
                        self.notify(Level::Error, "camera", "nothing captured", text, None);
                        self.sound_out(sound::failed());
                    }
                }
            } else if shot.epoch != self.epoch {
                let files: Vec<String> = taken.into_values().map(|f| format!("frames/{f}")).collect();
                let text = format!("A frame was saved too late for its project. The file is {}.", files.join(", "));
                self.notify(Level::Warn, "camera", "picture late", text, None);
            } else {
                self.add_shot(taken, sizes, failed, shot.retake);
            }
        }
    }

    fn add_shot(
        &mut self, taken: Pictures, sizes: Vec<(u64, (u32, u32))>, failed: Vec<(u64, String)>, retake: Option<Retake>,
    ) {
        self.edit("capture");
        for (angle, size) in sizes {
            self.shutter_at = Some(Instant::now());
            // Until now the angle had the shape of the smaller live view.
            if !self.project.has_pictures(angle) {
                self.project.set_size(angle, size);
            }
        }
        let mut slot = self.slot();
        let live = slot == Slot::Live;
        let old = retake.as_ref().and_then(|r| self.project.frames.iter().position(|f| f.id == r.id));
        let at = if let Some(at) = old {
            // Angles that were not taken again keep the picture they had.
            let mut pictures = self.project.frames[at].pictures();
            pictures.extend(taken.clone());
            self.project.retaken(at, pictures);
            at
        } else {
            let at = self.next_at();
            self.project.insert_shots(at, vec![taken.clone(); self.project.per_picture]);
            if let Slot::Frame(i) = slot
                && i >= at
            {
                slot = Slot::Frame(i + self.project.per_picture);
            }
            at
        };
        self.deed = Some(match old {
            Some(_) => Deed { good: true, at: Instant::now(), text: format!("Frame {} replaced", at + 1), more: String::new() },
            None if !taken.contains_key(&self.project.view) => Deed {
                good: true,
                at: Instant::now(),
                text: "Captured".into(),
                more: format!("with {} only", taken.keys().map(|a| self.project.angle_name(*a)).collect::<Vec<_>>().join(", ")),
            },
            None => Deed {
                good: true,
                at: Instant::now(),
                text: "Captured".into(),
                more: format!("frame {}", at + 1),
            },
        });
        self.taken_at = Some(Instant::now());
        self.sound_out(sound::click());
        // What went wrong before has been overcome.
        self.notices.retain(|n| n.level != Level::Error || n.text != STARTING);
        self.picked = None;
        self.pos = if live { self.project.live_at } else { self.project.pos_of(slot) };
        let files: Vec<&String> = taken.values().collect();
        self.log.add(Level::Info, "camera", "picture taken", json!({ "frame": at, "files": files }));
        // Pictures are precious: do not wait for the autosave.
        if let Err(e) = self.save_now() {
            self.notify(Level::Error, "project", "save failed", e, None);
        }
        for (angle, why) in failed {
            let name = self.project.angle_name(angle);
            let text = format!(
                "Frame {} is missing {name}. {why} Retake it (T) before you move anything.",
                self.project.pictures_before(at + 1),
            );
            self.notify(Level::Error, "camera", "angle missing", text, None);
        }
    }

    /// Waits for pictures that were asked for, but not for long for cameras that send nothing.
    pub(super) fn finish_captures(&mut self) {
        // Those from a live view are a moment away.
        let until = Instant::now() + Duration::from_millis(500);
        let wanted = |s: &Shot| s.parts.values().any(|p| matches!(p, Part::Wanted));
        while self.shots.iter().any(wanted) && Instant::now() < until {
            self.take_pictures();
            std::thread::sleep(Duration::from_millis(5));
        }
        self.shots.iter_mut().for_each(|s| s.parts.retain(|_, p| !matches!(p, Part::Wanted)));
        self.finish_shots();
        while !self.shots.is_empty() {
            match self.rx.recv_timeout(Duration::from_secs(10)) {
                Ok(message) => self.receive(message),
                Err(_) => break,
            }
        }
    }

    // ---- Angles ----

    pub(super) fn add_angle(&mut self, camera: Option<String>, name: Option<String>) -> Outcome {
        let camera = camera.filter(|id| id != "none").map(|id| self.whole_id(id));
        self.check_unused(u64::MAX, camera.as_deref())?;
        self.check_added(camera.as_deref())?;
        if self.project.angles.len() + 1 >= stopenmotion_core::angles::MAX_ANGLES {
            return Err(format!("A project can have at most {} angles", stopenmotion_core::angles::MAX_ANGLES));
        }
        self.edit("add angle");
        let (view, off) = (self.project.view, camera.is_none());
        let name = name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
        self.project.add_angle(name, camera.as_deref().map(plain_id));
        if off {
            // There is nothing to see from there yet.
            self.project.view = view;
        }
        self.angle_changed();
        self.follow_angles();
        Ok(())
    }

    pub(super) fn show_angle(&mut self, angle: u64) -> Outcome {
        if !self.project.has_angle(angle) {
            return Err("There is no such angle".into());
        }
        if self.project.view != angle {
            self.project.view = angle;
            self.angle_changed();
            self.changed();
        }
        Ok(())
    }

    /// What was worked out for the pictures of another angle is of no use now.
    pub(super) fn angle_changed(&mut self) {
        self.evening.gains.clear();
        self.evening.gains_for = None;
        self.forget_look();
        self.recalled = None;
        let here = match self.selected {
            Selected::None => true,
            Selected::Overlay(id) => self.project.overlay(id).is_some_and(|o| self.project.shows(o)),
        };
        if !here {
            self.selected = Selected::None;
        }
    }
}

/// One thread saves pictures in the order they were taken, off the UI thread.
pub(super) fn start_saver(tx: Sender<Message>, wake: Wake) -> Sender<(Place, Picture)> {
    let (to_save, queue) = channel::<(Place, Picture)>();
    std::thread::spawn(move || {
        for (place, picture) in queue {
            let result = match picture {
                Picture::Live(f) => files::save_capture(&place.dir, f.width, f.height, &f.rgba)
                    .map(|file| (file, None))
                    .map_err(|e| format!("The frame could not be saved: {e}.")),
                Picture::Jpeg(jpeg) => files::save_photo(&place.dir, &jpeg).map(|(file, size)| (file, Some(size))),
            };
            if tx.send(Message::Captured { place, result }).is_err() {
                return;
            }
            wake();
        }
    });
    to_save
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_never_hold_a_password() {
        let kept = plain_id("rtsp://ann:pw@10.0.0.5:554/live?key=1");
        assert_eq!(kept, "rtsp://10.0.0.5:554/live");
        assert_eq!((plain_id(&kept), plain_id("dslr:canon")), (kept, "dslr:canon".into()));
    }
}
