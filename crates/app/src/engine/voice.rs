//! Capturing by voice, for when both hands are on the set: listens for one word and takes a frame when it is
//! said by itself. Everything is worked out on this computer, and nothing that is heard is kept.

use super::*;
use stopenmotion_sound::{Listener, Listening as Ear};
use stopenmotion_speech::{Spotter, Spotting};

/// Two in a row are one: people repeat themselves when nothing seems to happen.
const PAUSE: Duration = Duration::from_millis(900);
/// For how long it is shown what was heard.
const SHOWN: Duration = Duration::from_secs(4);

pub(super) struct Voice {
    /// None without a window: then nobody speaks, and tests say what is heard.
    parts: Option<Parts>,
    heard: Option<(String, Instant)>,
    taken: Option<Instant>,
}

struct Parts {
    ear: Listener,
    /// Once the model is there.
    spotter: Option<Spotter>,
    /// Samples left over from the last look, as three become one.
    rest: Vec<i16>,
}

/// For the interface.
#[derive(Debug, Clone, PartialEq)]
pub enum Hearing {
    /// The microphone is opened, or the model is fetched or loaded.
    Starting(&'static str),
    /// How loud it is, 0 to 1.
    Listening(f32),
    Failed(String),
}

impl Engine {
    /// How the voice trigger is doing; None if it is off.
    pub fn hearing(&self) -> Option<Hearing> {
        let voice = self.voice.as_ref()?;
        let Some(parts) = &voice.parts else { return Some(Hearing::Listening(0.0)) };
        Some(match (parts.ear.state(), parts.spotter.as_ref().map(Spotter::state)) {
            (Ear::Failed(why), _) | (_, Some(Spotting::Failed(why))) => Hearing::Failed(why),
            (_, None) => Hearing::Starting("Downloading the speech model"),
            (Ear::Opening, _) => Hearing::Starting("Opening the microphone"),
            (_, Some(Spotting::Loading)) => Hearing::Starting("Getting ready"),
            (Ear::Running { level }, Some(Spotting::Ready)) => Hearing::Listening(level),
        })
    }

    /// What was said last, for a moment, and whether that was the word.
    pub fn last_heard(&self) -> Option<(&str, bool)> {
        let (text, _) = self.voice.as_ref()?.heard.as_ref().filter(|(_, at)| at.elapsed() < SHOWN)?;
        Some((text, speech::is_said(text, &self.settings.voice_word)))
    }

    pub(super) fn voice_state(&self) -> Value {
        let state = match self.hearing() {
            None => return Value::Null,
            Some(Hearing::Starting(what)) => json!({ "starting": what }),
            Some(Hearing::Listening(level)) => json!({ "listening": level }),
            Some(Hearing::Failed(why)) => json!({ "failed": why }),
        };
        json!({ "word": self.settings.voice_word, "state": state, "heard": self.last_heard().map(|h| h.0) })
    }

    /// How much there is to download first, if anything.
    pub fn voice_download(&self) -> Option<u64> {
        self.voice_needs().map(|m| m.bytes)
    }

    fn voice_needs(&self) -> Option<&'static speech::Model> {
        speech::needs(&self.models_dir(), &self.settings.speech_model)
    }

    pub(super) fn set_voice(&mut self, on: bool, word: Option<String>) -> Outcome {
        if let Some(word) = word {
            let word = word.split_whitespace().collect::<Vec<_>>().join(" ");
            if !word.chars().any(char::is_alphanumeric) || word.chars().count() > 40 {
                return Err("Choose a word or a short phrase to say".into());
            }
            if word != self.settings.voice_word {
                if let Some(spotter) = self.voice.as_ref().and_then(|v| v.parts.as_ref()?.spotter.as_ref()) {
                    spotter.expect(&word);
                }
                self.settings.voice_word = word;
                self.settings_dirty = Some(Instant::now());
            }
        }
        if !on {
            self.voice = None;
            return Ok(());
        }
        // Asked for again after something went wrong, it starts over.
        if self.voice.is_some() && !matches!(self.hearing(), Some(Hearing::Failed(_))) {
            return Ok(());
        }
        let parts = (!self.silent).then(|| Parts { ear: Listener::start(self.wake.clone()), spotter: None, rest: Vec::new() });
        self.voice = Some(Voice { parts, heard: None, taken: None });
        if self.silent {
            return Ok(());
        }
        let Some(model) = self.voice_needs() else {
            self.voice_ready();
            return Ok(());
        };
        if !self.jobs.iter().any(|j| j.label == FETCHING) {
            let models = self.models_dir();
            self.start_job(FETCHING, true, move |progress| {
                let mut step = |done: f32| {
                    progress.set(done);
                    !progress.is_cancelled()
                };
                speech::download(model.id, &models, &mut step).map(|_| Done::VoiceModel).map_err(|e| match e {
                    speech::Error::Cancelled => "cancelled".to_owned(),
                    speech::Error::Failed(reason) => reason,
                })
            });
        }
        Ok(())
    }

    pub(super) fn voice_ready(&mut self) {
        let (wake, models, model) = (self.wake.clone(), self.models_dir(), self.settings.speech_model.clone());
        let word = self.settings.voice_word.clone();
        if let Some(parts) = self.voice.as_mut().and_then(|v| v.parts.as_mut()) {
            parts.spotter = Some(Spotter::start(&models, &model, &word, wake));
        }
    }

    /// Hands on what the microphone hears, and does what was said.
    pub(super) fn run_voice(&mut self) {
        // What the film says is not meant for the app, nor what is said to the film.
        let deaf = self.playing() || self.take.is_some();
        let fetching = self.jobs.iter().any(|j| j.label == FETCHING);
        let Some(voice) = &mut self.voice else { return };
        let Some(parts) = &mut voice.parts else { return };
        let mut samples = std::mem::take(&mut parts.rest);
        samples.extend(parts.ear.take());
        let Some(spotter) = &parts.spotter else {
            if !fetching {
                // The download was cancelled, or has failed and said why.
                self.voice = None;
            }
            return;
        };
        parts.rest = samples.split_off(samples.len() / 3 * 3);
        if !samples.is_empty() && !deaf {
            spotter.hear(&sound::for_speech(&samples));
        }
        let said: Vec<String> = spotter.heard().into_iter().map(|h| h.text).collect();
        for text in said.into_iter().filter(|_| !deaf) {
            self.hear(text);
        }
    }

    /// Something was said. The word takes a frame, unless a dialog is open: there one tries it out.
    pub(super) fn hear(&mut self, text: String) {
        let busy = self.ui.dialog.is_some() || self.playing() || self.take.is_some() || !self.shots.is_empty();
        let Some(voice) = &mut self.voice else { return };
        let said = speech::is_said(&text, &self.settings.voice_word);
        voice.heard = Some((text, Instant::now()));
        let again = voice.taken.is_some_and(|at| at.elapsed() < PAUSE);
        if !said || again || busy {
            return;
        }
        voice.taken = Some(Instant::now());
        // A failure is said and heard as with any other capture.
        let _ = self.dispatch(Action::Capture);
    }
}

pub(super) const FETCHING: &str = "Downloading the speech model";
