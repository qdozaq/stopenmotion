//! A small model that is part of the app, for systems without dictation. By itself it mishears many words. Told
//! which one to expect it is as good at that one as models a hundred times its size.

use crate::{Error, RATE};
use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// How much likelier the expected word is taken to be. With more, words like "chapter" turn into "capture".
const EXPECTED: f32 = 3.0;
/// Seconds of silence around an utterance, or the model misses its ends.
const BEFORE: f32 = 0.3;
const AFTER: f32 = 0.6;

const FILES: [(&str, &[u8]); 5] = [
    ("encoder.onnx", include_bytes!("../small/encoder.onnx")),
    ("decoder.onnx", include_bytes!("../small/decoder.onnx")),
    ("joiner.onnx", include_bytes!("../small/joiner.onnx")),
    ("tokens.txt", include_bytes!("../small/tokens.txt")),
    ("bpe.vocab", include_bytes!("../small/bpe.vocab")),
];

/// The engine reads files, so they are put into `dir` first.
pub fn load(dir: &Path, phrase: Arc<Mutex<String>>) -> Result<impl FnMut(&[f32]) -> Result<String, Error> + use<>, Error> {
    let dir = dir.join("small-english-1");
    let failed = |why: String| Error::Failed(format!("The speech model could not be set up in {}. ({why})", dir.display()));
    std::fs::create_dir_all(&dir).map_err(|e| failed(e.to_string()))?;
    for (name, content) in FILES {
        let path = dir.join(name);
        // Written under another name first, so that one that is there is whole.
        if path.metadata().map_or(0, |m| m.len()) != content.len() as u64 {
            let part = dir.join(format!("{name}.{}.part", std::process::id()));
            std::fs::write(&part, content).and_then(|()| std::fs::rename(&part, &path)).map_err(|e| failed(e.to_string()))?;
        }
    }
    let file = |name: &str| Some(dir.join(name).to_string_lossy().into_owned());
    let mut config = OnlineRecognizerConfig::default();
    let model = &mut config.model_config;
    (model.transducer.encoder, model.transducer.decoder) = (file("encoder.onnx"), file("decoder.onnx"));
    (model.transducer.joiner, model.tokens) = (file("joiner.onnx"), file("tokens.txt"));
    (model.modeling_unit, model.bpe_vocab) = (Some("bpe".into()), file("bpe.vocab"));
    config.decoding_method = Some("modified_beam_search".into());
    config.max_active_paths = 4;
    config.hotwords_score = EXPECTED;
    let recognizer = OnlineRecognizer::create(&config).ok_or_else(|| failed("the engine did not start".into()))?;
    let hear = move |samples: &[f32]| {
        let expected = expected(&phrase.lock().unwrap_or_else(|e| e.into_inner()));
        let stream = match expected {
            Some(words) => recognizer.create_stream_with_hotwords(&words),
            None => recognizer.create_stream(),
        };
        let silence = |seconds: f32| vec![0.0; (seconds * RATE as f32) as usize];
        stream.accept_waveform(RATE as i32, &[silence(BEFORE), samples.to_vec(), silence(AFTER)].concat());
        stream.input_finished();
        while recognizer.is_ready(&stream) {
            recognizer.decode(&stream);
        }
        // It writes in capitals.
        let text = recognizer.get_result(&stream).map(|r| r.text.trim().to_lowercase());
        Ok(text.unwrap_or_default())
    };
    hear(&crate::spotter::hiss())?;
    Ok(hear)
}

/// The phrase as the model writes it. None if it cannot: it knows English letters only.
fn expected(phrase: &str) -> Option<String> {
    let known = |c: char| c.is_ascii_alphabetic() || c == '\'';
    let words: Vec<&str> = phrase.split(|c: char| !known(c)).filter(|w| !w.is_empty()).collect();
    let all = phrase.chars().all(|c| known(c) || c.is_whitespace() || c.is_ascii_punctuation());
    (all && !words.is_empty()).then(|| words.join(" ").to_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_english_words_can_be_expected() {
        assert_eq!(expected("next frame!").as_deref(), Some("NEXT FRAME"));
        for phrase in ["", " ?", "écran", "写真", "frame 3"] {
            assert_eq!(expected(phrase), None, "{phrase}");
        }
    }
}
