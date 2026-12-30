//! Running the speech engine, transcribe.cpp.

use crate::timing::{Loudness, level, place, whole_words};
use crate::{Error, RATE, Step, Word, catalog, download, pieces};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, SystemTime};
use transcribe_cpp::{Backend, CancelToken, ModelOptions, RunOptions, Session, TimestampKind};

/// Silence put before and after each piece: without it the model misses words at the very edges.
const PADDING: usize = RATE as usize / 2;
/// Decibels below which there is nothing to hear.
const SILENT: f32 = -65.0;
/// How often the caller is asked whether to go on.
const TICK: Duration = Duration::from_millis(50);

pub fn words(model: &Path, samples: &[f32], step: Step) -> Result<Vec<Word>, Error> {
    if samples
        .chunks(RATE as usize / 100)
        .all(|c| level(c).is_nan() || level(c) < SILENT)
    {
        return Ok(vec![]);
    }
    check(model, &mut *step)?;

    let stop = &CancelToken::new();
    std::thread::scope(|scope| {
        let (send, progress) = channel();
        let work = move || {
            recognise(model, samples, stop, &|share| {
                let _ = send.send(share);
            })
        };
        // As much stack as a main thread has: the engine is made for that.
        let work = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, work);
        let work = work
            .map_err(|e| Error::Failed(format!("The speech engine could not be started. ({e})")))?;
        let mut share = 0.0;
        while !work.is_finished() {
            match progress.recv_timeout(TICK) {
                Ok(s) => share = s,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(1)),
            }
            if !stop.is_cancelled() && !step(share) {
                stop.cancel();
            }
        }
        let words = work.join().unwrap_or_else(|_| {
            Err(Error::Failed(
                "The speech engine stopped unexpectedly.".into(),
            ))
        })?;
        if stop.is_cancelled() || !step(1.0) {
            Err(Error::Cancelled)
        } else {
            Ok(words)
        }
    })
}

/// Makes sure that a model from the catalog is whole: with damaged contents the engine would
/// write nonsense. Once for each file, as it takes a moment.
pub fn check(path: &Path, step: Step) -> Result<(), Error> {
    static WHOLE: Mutex<Vec<(PathBuf, SystemTime)>> = Mutex::new(vec![]);
    let missing = |e: std::io::Error| {
        Error::Failed(format!(
            "The speech model at {} cannot be read. ({e})",
            path.display()
        ))
    };
    let mut file = File::open(path).map_err(missing)?;
    let about = file.metadata().map_err(missing)?;
    let Some((model, source)) = catalog::by_file(path) else {
        return Ok(());
    };
    let this = (path.to_path_buf(), about.modified().map_err(missing)?);
    let known = || WHOLE.lock().unwrap_or_else(|e| e.into_inner());
    if about.len() == model.bytes {
        if known().contains(&this) {
            return Ok(());
        }
        let mut hash = Sha256::new();
        download::read_into(&mut hash, &mut file, model.bytes, step)?;
        if download::hex(hash) == source.sha256 {
            known().push(this);
            return Ok(());
        }
    }
    Err(damaged(path))
}

fn damaged(path: &Path) -> Error {
    Error::Failed(format!(
        "The speech model is damaged. Delete it and download it again: {}",
        path.display()
    ))
}

fn recognise(
    path: &Path,
    samples: &[f32],
    stop: &CancelToken,
    progress: &dyn Fn(f32),
) -> Result<Vec<Word>, Error> {
    let lag = catalog::by_file(path).map_or(0.0, |(_, source)| source.lag);
    let mut engine = Engine::load(path, stop)?;
    let loudness = Loudness::of(samples);
    let seconds = |sample: usize| sample as f64 / RATE as f64;
    let mut words = vec![];
    let mut done = 0;
    for piece in pieces::pieces(samples.len(), &loudness) {
        if stop.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut found = engine.run(&samples[piece.clone()])?;
        for word in &mut found {
            word.start += seconds(piece.start) - lag;
            word.end += seconds(piece.start) - lag;
        }
        pieces::join(
            &mut words,
            whole_words(found),
            seconds(piece.start)..seconds(done),
        );
        done = piece.end;
        progress(done as f32 / samples.len() as f32);
    }
    place(&mut words, &loudness, seconds(samples.len()));
    Ok(words)
}

pub struct Engine {
    path: PathBuf,
    stop: CancelToken,
    session: Session,
    on_cpu: bool,
}

impl Engine {
    /// On the graphics processor if there is one it works with, else on the CPU.
    pub fn load(path: &Path, stop: &CancelToken) -> Result<Self, Error> {
        transcribe_cpp::disable_logging();
        let (session, on_cpu) = match open(path, stop, Backend::Auto) {
            Ok(session) => (session, false),
            Err(_) => (
                open(path, stop, Backend::Cpu).map_err(|e| failure(path, e))?,
                true,
            ),
        };
        Ok(Engine {
            path: path.into(),
            stop: stop.clone(),
            session,
            on_cpu,
        })
    }

    /// The words of one piece, with times from its start.
    pub fn run(&mut self, samples: &[f32]) -> Result<Vec<Word>, Error> {
        use transcribe_cpp::Error as E;
        if samples
            .chunks(RATE as usize / 100)
            .all(|c| level(c) < SILENT)
        {
            return Ok(vec![]);
        }
        let mut padded = vec![0.0; samples.len() + 2 * PADDING];
        for (to, from) in padded[PADDING..].iter_mut().zip(samples) {
            *to = if from.is_finite() {
                from.clamp(-1.0, 1.0)
            } else {
                0.0
            };
        }
        let options = RunOptions {
            timestamps: TimestampKind::Word,
            ..Default::default()
        };
        let mut outcome = self.session.run(&padded, &options);
        if !self.on_cpu
            && matches!(
                outcome,
                Err(E::Backend(_) | E::OutOfMemory(_) | E::Other(_))
            )
        {
            self.session =
                open(&self.path, &self.stop, Backend::Cpu).map_err(|e| failure(&self.path, e))?;
            self.on_cpu = true;
            outcome = self.session.run(&padded, &options);
        }
        let transcript = match outcome {
            Ok(transcript) => transcript,
            // What it wrote before it began to repeat itself is still good.
            Err(
                E::OutputTruncated {
                    partial: Some(partial),
                    ..
                }
                | E::OutputRepetition {
                    partial: Some(partial),
                    ..
                },
            ) => *partial,
            Err(e) => return Err(failure(&self.path, e)),
        };
        let seconds = |ms: i64| ms as f64 / 1000.0 - PADDING as f64 / RATE as f64;
        let words = transcript.words.into_iter();
        Ok(words
            .map(|w| Word {
                text: w.text,
                start: seconds(w.t0_ms),
                end: seconds(w.t1_ms),
            })
            .collect())
    }
}

/// What a `Spotter` uses where there is nothing better: keeps the model loaded.
#[cfg(target_os = "macos")]
pub fn load_for_words(model: &Path, stop: &CancelToken) -> Result<impl FnMut(&[f32]) -> Result<String, Error> + use<>, Error> {
    check(model, &mut |_| !stop.is_cancelled())?;
    let mut engine = Engine::load(model, stop)?;
    engine.run(&crate::spotter::hiss())?;
    Ok(move |samples: &[f32]| {
        let words = whole_words(engine.run(samples)?);
        let words: Vec<String> = words.into_iter().map(|w| w.text).collect();
        Ok(words.join(" "))
    })
}

fn open(path: &Path, stop: &CancelToken, backend: Backend) -> transcribe_cpp::Result<Session> {
    let options = ModelOptions {
        backend,
        ..Default::default()
    };
    let mut session = transcribe_cpp::Model::load_with(path, &options)?.session()?;
    session.set_cancel_token(stop);
    Ok(session)
}

fn failure(path: &Path, error: transcribe_cpp::Error) -> Error {
    use transcribe_cpp::Error as E;
    match error {
        E::Aborted { .. } => Error::Cancelled,
        E::ModelLoad(_) => damaged(path),
        E::OutOfMemory(_) => Error::Failed("There is not enough memory for this speech model. Close other programs or choose a smaller model.".into()),
        E::Unsupported(_) => Error::Failed("This speech model does not give times for words. Choose another one.".into()),
        other => Error::Failed(format!("The words could not be found. ({other})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(outcome: Result<Vec<Word>, Error>) -> String {
        match outcome {
            Err(Error::Failed(text)) => text,
            other => panic!("{other:?}"),
        }
    }

    fn tone(seconds: usize) -> Vec<f32> {
        (0..seconds * RATE as usize)
            .map(|i| (i as f32 * 0.1).sin() * 0.3)
            .collect()
    }

    #[test]
    fn nothing_to_hear_needs_no_model() {
        for samples in [
            vec![],
            vec![0.0; 1],
            vec![0.0; 40_000],
            vec![1e-5; 40_000],
            vec![f32::NAN; 1000],
        ] {
            assert_eq!(
                words(Path::new("/none"), &samples, &mut |_| true),
                Ok(vec![])
            );
        }
    }

    #[test]
    fn a_missing_or_damaged_model_is_a_failure() {
        let temp = tempfile::tempdir().unwrap();
        let try_it = |path: &Path| failed(words(path, &tone(1), &mut |_| true));
        assert!(try_it(&temp.path().join("none.gguf")).contains("cannot be read"));
        for (name, content) in [
            ("empty", vec![]),
            ("page", b"<html>".repeat(999)),
            ("head", [b"GGUF".to_vec(), vec![255; 999]].concat()),
        ] {
            let path = temp.path().join(name);
            std::fs::write(&path, content).unwrap();
            assert!(try_it(&path).contains("damaged"));
        }
        // By its name from the catalog: too short, and the right size with the wrong contents.
        let (model, source) = catalog::by_id("parakeet-tdt_ctc-110m").unwrap();
        let path = temp.path().join(source.file);
        for bytes in [1000, model.bytes] {
            File::create(&path).unwrap().set_len(bytes).unwrap();
            assert!(try_it(&path).contains("damaged"));
        }
    }

    #[test]
    fn can_be_cancelled_while_the_model_is_checked() {
        let temp = tempfile::tempdir().unwrap();
        let (model, source) = catalog::by_id("cohere-transcribe-2.0").unwrap();
        let path = temp.path().join(source.file);
        File::create(&path).unwrap().set_len(model.bytes).unwrap();
        assert_eq!(
            words(&path, &tone(1), &mut |_| false),
            Err(Error::Cancelled)
        );
    }
}
