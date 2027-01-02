//! Speaking to the film: records the microphone while the pictures play, and puts what was heard
//! where it was said.

use super::*;
use stopenmotion_sound::{RATE, Recorder, Recording};

enum Mic {
    Real(Recorder),
    /// Without a window nobody speaks: a hum, for tests.
    Pretend(Instant),
}

pub(super) struct Take {
    mic: Mic,
    /// The frame that plays first.
    from: usize,
    /// When it did. None until the microphone is open.
    began: Option<Instant>,
}

/// For the interface.
pub enum Listening {
    Opening,
    Running { seconds: f64, level: f32 },
    Failed(String),
}

impl Engine {
    pub fn recording(&self) -> Option<Listening> {
        let take = self.take.as_ref()?;
        Some(match &take.mic {
            Mic::Real(recorder) => match recorder.state() {
                Recording::Opening => Listening::Opening,
                Recording::Running { seconds, level } => Listening::Running { seconds, level },
                Recording::Failed(why) => Listening::Failed(why),
            },
            Mic::Pretend(since) => {
                let seconds = since.elapsed().as_secs_f64();
                Listening::Running { seconds, level: ((seconds * 5.0).sin() * 0.5 + 0.5) as f32 }
            }
        })
    }

    /// Records from the picture that is shown on, or on the live view from the start.
    pub(super) fn start_recording(&mut self) -> Outcome {
        if self.take.is_some() {
            return Err("A recording is already going on".into());
        }
        self.check_not_copying()?;
        self.make_dir()?;
        self.end_retake();
        (self.timer_at, self.flipped) = (None, false);
        let from = match self.slot() {
            Slot::Frame(i) => self.project.held(i).0,
            Slot::Empty(time) if time < self.to_speak_over() => time,
            _ => 0,
        };
        self.halt();
        let mic = if self.silent { Mic::Pretend(Instant::now()) } else { Mic::Real(Recorder::start(self.wake.clone())) };
        self.take = Some(Take { mic, from, began: None });
        Ok(())
    }

    /// How many frames run along with the voice: the film, or if there is none, what there is to plan it by.
    fn to_speak_over(&self) -> usize {
        match self.project.film_length(self.project.view) {
            0 => self.project.play_span().map_or(0, |(_, last)| last + 1),
            length => length,
        }
    }

    /// Lets the film run once the microphone listens, so that no first word is lost.
    pub(super) fn follow_recording(&mut self) {
        let length = self.to_speak_over();
        let listening = matches!(self.recording(), Some(Listening::Running { .. }));
        let began = Instant::now() + self.count_in();
        let Some(take) = self.take.as_mut().filter(|t| t.began.is_none() && listening) else { return };
        let from = take.from;
        take.began = Some(began);
        if let Some(last) = length.checked_sub(1) {
            self.start_playback(from.min(last), false, Some((from.min(last), last)));
            let since = self.playback.as_ref().map(|p| p.since);
            if let Some(take) = &mut self.take {
                take.began = since;
            }
        }
    }

    /// Ends it, and with `keep` puts it in the timeline.
    pub(super) fn stop_recording(&mut self, keep: bool) -> Outcome {
        // Whoever ends it before it has begun has changed their mind.
        let keep = keep && self.speak_at().is_none();
        let take = self.take.take().ok_or("Nothing is being recorded")?;
        self.halt();
        self.go(self.project.pos_at(take.from as i64).max(0) as usize);
        if !keep {
            return Ok(());
        }
        let (since, samples) = match take.mic {
            Mic::Real(recorder) => (recorder.since(), recorder.stop()?),
            Mic::Pretend(since) => (Some(since), hum(since.elapsed())),
        };
        let fps = self.project.fps;
        // How long after the first picture the first sample was heard; negative if before.
        let late = match (since, take.began) {
            (Some(heard), Some(shown)) if heard >= shown => (heard - shown).as_secs_f64(),
            (Some(heard), Some(shown)) => -(shown - heard).as_secs_f64(),
            _ => 0.0,
        };
        let (start, samples) = placed(samples, late, fps);
        if samples.is_empty() {
            return Err("The recording was too short".into());
        }
        let root = store::overlays_dir(&self.make_dir()?);
        let id = self.project.new_id();
        let dir = files::free_path(&root, &id.to_string());
        let number = self.project.overlays.iter().filter(|o| o.source == RECORDED).count() + 1;
        let overlay = Overlay {
            id,
            kind: Kind::Sound,
            name: format!("Recording {number}"),
            source: RECORDED.into(),
            dir: folder_name(&dir),
            count: (samples.len() as f64 / f64::from(RATE) * SOUND_UNITS).round().max(1.0) as usize,
            fps: SOUND_UNITS,
            start: (take.from + start) as i64,
            ..Default::default()
        };
        // At once, so that it is there whatever comes next: another film, or the end of the app.
        std::fs::create_dir_all(&dir)
            .and_then(|()| sound::write_wav(&dir.join(sound::FILE), RATE, &samples))
            .map_err(|e| format!("The recording could not be saved: {e}"))?;
        // Looks for words only if that needs no download, which nobody has asked for.
        let words = speech::find(&self.settings.speech_model, &self.models_dir()).is_some();
        self.finish(Done::Overlay(Box::new(overlay), words), self.epoch);
        self.notify(Level::Info, "sound", "recording kept", format!("Recording {number} is in the timeline"), None);
        self.save_now()
    }

    /// Ends it because something else begins. If it cannot be kept, that is said.
    pub(super) fn keep_recording(&mut self) {
        if self.take.is_some()
            && let Err(e) = self.stop_recording(true)
        {
            self.notify(Level::Error, "sound", "recording not kept", e, None);
        }
    }

    /// How long until the film begins, for one who is about to speak.
    pub(super) fn count_in(&self) -> Duration {
        if self.silent { Duration::from_millis(300) } else { Duration::from_secs(3) }
    }

    /// When the film begins that one is going to speak to, while that is still to come.
    pub fn speak_at(&self) -> Option<Instant> {
        self.take.as_ref()?.began.filter(|at| *at > Instant::now())
    }
}

pub(super) const RECORDED: &str = "recorded here";

/// The frame a recording starts in, and its samples from the beginning of that frame on.
fn placed(mut samples: Vec<i16>, late: f64, fps: f64) -> (usize, Vec<i16>) {
    let rate = f64::from(RATE);
    if late < 0.0 {
        // Said before the film began.
        let early = ((-late * rate) as usize).min(samples.len());
        samples.drain(..early);
        return (0, samples);
    }
    let start = (late * fps).floor();
    let silence = ((late - start / fps) * rate).round().max(0.0) as usize;
    let mut all = vec![0; silence];
    all.append(&mut samples);
    (start as usize, all)
}

fn hum(length: Duration) -> Vec<i16> {
    let n = (length.as_secs_f64() * f64::from(RATE)) as usize;
    (0..n).map(|i| ((i as f64 / f64::from(RATE) * 200.0 * std::f64::consts::TAU).sin() * 9000.0) as i16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_starts_where_it_was_said() {
        let second = RATE as usize;
        // A quarter of a second late at 10 fps: in frame 2, half a frame in.
        let (start, samples) = placed(vec![7; second], 0.25, 10.0);
        assert_eq!((start, samples.len()), (2, second + second / 20));
        assert!(samples[..second / 20 - 1].iter().all(|s| *s == 0) && samples[second / 20 + 1] == 7);
        // Before the film: that part is left out.
        assert_eq!(placed(vec![7; second], -0.5, 10.0), (0, vec![7; second / 2]));
        assert_eq!(placed(vec![7; 10], -5.0, 10.0).1.len(), 0);
    }
}
