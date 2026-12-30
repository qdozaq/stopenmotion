//! macOS's own dictation, through `apple/dictation.swift`.

use crate::{Error, RATE};
use std::ffi::{CStr, c_char};

unsafe extern "C" {
    safe fn dictation_exists() -> bool;
    safe fn dictation_prepare() -> *mut c_char;
    fn dictation_hear(samples: *const f32, count: isize) -> *mut c_char;
    fn dictation_free(text: *mut c_char);
}

/// Silence around an utterance, in samples. Without it "capture" often ends as "cap".
const AROUND: usize = RATE as usize / 4;

/// Whether this macOS has it: from 26 on.
pub fn exists() -> bool {
    dictation_exists()
}

/// Takes a moment, and longer the first time if the system has to fetch the language.
pub fn load() -> Result<impl FnMut(&[f32]) -> Result<String, Error>, Error> {
    if let Some(why) = text(dictation_prepare()) {
        return Err(Error::Failed(format!(
            "The dictation of macOS could not be started. Check the internet connection, as it may still have to be downloaded, and try again. ({why})"
        )));
    }
    // A word that it cannot make out is no reason to stop.
    let hear = |samples: &[f32]| {
        let silence = vec![0.0; AROUND];
        let samples = [&silence, samples, &silence].concat();
        // SAFETY: it reads that many samples before it returns.
        let heard = unsafe { dictation_hear(samples.as_ptr(), samples.len() as isize) };
        Ok(text(heard).unwrap_or_default().trim().to_owned())
    };
    // The first one takes ten times as long as the others.
    hear(&crate::spotter::hiss())?;
    Ok(hear)
}

fn text(from: *mut c_char) -> Option<String> {
    if from.is_null() {
        return None;
    }
    // SAFETY: it is a C string that is ours until it is freed, which happens here only.
    unsafe {
        let text = CStr::from_ptr(from).to_string_lossy().into_owned();
        dictation_free(from);
        Some(text)
    }
}
