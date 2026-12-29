//! Finds the words in a recording, on this computer. No UI and no project knowledge.

mod catalog;
mod download;
mod engine;
mod pieces;
mod timing;

use std::path::{Path, PathBuf};

/// A speech recognition model the user can choose.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    /// Stable: it is kept in the user's settings.
    pub id: &'static str,
    /// Such as "Parakeet Unified (English)".
    pub name: &'static str,
    /// One line to help choose: languages, speed, accuracy.
    pub detail: &'static str,
    /// Size of the download.
    pub bytes: u64,
}

/// All models, the recommended one first. Each gives times for words.
pub fn models() -> &'static [Model] {
    &catalog::MODELS
}

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    /// Seconds from the start of the recording.
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Cancelled,
    /// For the user: says what went wrong and what to do.
    Failed(String),
}

/// Told how far along it is, from 0 to 1. Returns false to stop.
pub type Step<'a> = &'a mut dyn FnMut(f32) -> bool;

/// Where the model is, if it is on this computer and complete: in `dir`, or where another
/// program such as Handy or Hugging Face's tools keeps it.
pub fn find(id: &str, dir: &Path) -> Option<PathBuf> {
    catalog::find_in(id, dir, &catalog::Places::of_this_user())
}

/// Downloads a model into `dir`.
pub fn download(id: &str, dir: &Path, step: Step) -> Result<PathBuf, Error> {
    download::download(id, dir, step)
}

/// The rate `words` takes its samples at.
pub const RATE: u32 = 16_000;

/// The words in a mono recording, in order, each a word as written with its punctuation.
/// A recording without speech gives none.
pub fn words(model: &Path, samples: &[f32], step: Step) -> Result<Vec<Word>, Error> {
    engine::words(model, samples, step)
}
