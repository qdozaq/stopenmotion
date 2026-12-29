//! Which models there are, where they come from, and where they may already be.

use crate::Model;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub static MODELS: [Model; 5] = [
    Model {
        id: "parakeet-unified-en-0.6b",
        name: "Parakeet Unified (English)",
        detail: "English only. Fast and accurate: the best choice for English.",
        bytes: 731_357_568,
    },
    Model {
        id: "parakeet-tdt-0.6b-v3",
        name: "Parakeet v3 (25 European languages)",
        detail: "Finds the language by itself: English, French, German, Spanish, Polish, Ukrainian and more. Fast.",
        bytes: 739_508_576,
    },
    Model {
        id: "parakeet-tdt_ctc-110m",
        name: "Parakeet Small (English)",
        detail: "English only. A small download for slower computers; gets more words wrong.",
        bytes: 135_373_280,
    },
    Model {
        id: "cohere-transcribe-2.0-nano",
        name: "Cohere Transcribe Nano (14 languages)",
        detail: "For Japanese, Chinese, Korean, Vietnamese and Arabic, and nine European languages.",
        bytes: 527_797_280,
    },
    Model {
        id: "cohere-transcribe-2.0",
        name: "Cohere Transcribe (14 languages)",
        detail: "The same languages as Nano with fewer mistakes. Slow, and needs a computer with plenty of memory.",
        bytes: 2_352_361_856,
    },
];

/// Where a model comes from. The same order as `MODELS`.
///
/// All give times for words in transcribe.cpp 0.6; Whisper only does for whole sentences there.
/// Licences: Parakeet Unified NVIDIA Open Model License, the other Parakeets CC BY 4.0 (NVIDIA),
/// Cohere Transcribe Apache 2.0.
pub struct Source {
    pub repo: &'static str,
    pub revision: &'static str,
    pub file: &'static str,
    pub sha256: &'static str,
    /// Seconds by which the model reports words late, measured on speech with known word times.
    pub lag: f64,
}

pub static SOURCES: [Source; 5] = [
    Source {
        repo: "handy-computer/parakeet-unified-en-0.6b-gguf",
        revision: "7e948f21b7bdbac698d3318db9d350f1096f3b6c",
        file: "parakeet-unified-en-0.6b-Q8_0.gguf",
        sha256: "4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795",
        lag: 0.27,
    },
    Source {
        repo: "handy-computer/parakeet-tdt-0.6b-v3-gguf",
        revision: "85ac09ea12fc4b1112fa76810059364bc6adc9de",
        file: "parakeet-tdt-0.6b-v3-Q8_0.gguf",
        sha256: "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7",
        // Not measured: taken from the small Parakeet, which finds words the same way.
        lag: 0.07,
    },
    Source {
        repo: "handy-computer/parakeet-tdt_ctc-110m-gguf",
        revision: "9d66d34f9e1594075c5dd72c90c0f4c321b29f21",
        file: "parakeet-tdt_ctc-110m-Q8_0.gguf",
        sha256: "7dd44c74a331d788a4e5f8b16913b3feb29ced22cf5613aad0e0f6cd30516296",
        lag: 0.07,
    },
    Source {
        repo: "handy-computer/cohere-transcribe-2.0-nano-gguf",
        revision: "e964315c3683c5c767418452ccce0819f455ac11",
        file: "cohere-transcribe-2.0-nano-Q8_0.gguf",
        sha256: "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89",
        // Not measured: it reports times from a separate, exact alignment.
        lag: 0.0,
    },
    Source {
        repo: "handy-computer/cohere-transcribe-2.0-gguf",
        revision: "c5ee570b152bafdede71a08da15a10526d889209",
        file: "cohere-transcribe-2.0-Q8_0.gguf",
        sha256: "5541edf296d1c2eac72aa299d653ad750dc1161c8986e1a3df560c3f1507d9ca",
        lag: 0.0,
    },
];

pub fn by_id(id: &str) -> Option<(&'static Model, &'static Source)> {
    MODELS.iter().zip(&SOURCES).find(|(m, _)| m.id == id)
}

/// The model a file is, going by its name.
pub fn by_file(path: &Path) -> Option<(&'static Model, &'static Source)> {
    let name = path.file_name()?.to_str()?;
    MODELS.iter().zip(&SOURCES).find(|(_, s)| s.file == name)
}

/// Where other programs keep models. Only ever read.
#[derive(Debug, Default, PartialEq)]
pub struct Places {
    pub hugging_face: Option<PathBuf>,
    pub handy: Option<PathBuf>,
}

impl Places {
    pub fn of_this_user() -> Places {
        Places::from(|name| std::env::var_os(name))
    }

    fn from(var: impl Fn(&str) -> Option<OsString>) -> Places {
        let home = var("HOME")
            .or_else(|| var("USERPROFILE"))
            .map(PathBuf::from);
        let dir = |name: &str| {
            let path = PathBuf::from(var(name).filter(|v| !v.is_empty())?);
            match (path.strip_prefix("~"), &home) {
                (Ok(rest), Some(home)) => Some(home.join(rest)),
                _ => Some(path),
            }
        };
        let cache = || dir("XDG_CACHE_HOME").or_else(|| Some(home.as_ref()?.join(".cache")));
        let hugging_face = dir("HF_HUB_CACHE")
            .or_else(|| Some(dir("HF_HOME")?.join("hub")))
            .or_else(|| Some(cache()?.join("huggingface/hub")));
        let handy = home
            .as_ref()
            .map(|h| h.join("Library/Application Support/com.pais.handy/models"));
        Places {
            hugging_face,
            handy,
        }
    }
}

pub fn find_in(id: &str, dir: &Path, places: &Places) -> Option<PathBuf> {
    let (model, source) = by_id(id)?;
    let complete = |path: &PathBuf| {
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == model.bytes)
    };
    let own = dir.join(source.file);
    if complete(&own) {
        return Some(own);
    }
    if let Some(hub) = &places.hugging_face {
        let repo = hub.join(format!("models--{}", source.repo.replace('/', "--")));
        if let Ok(snapshots) = std::fs::read_dir(repo.join("snapshots")) {
            let mut found: Vec<PathBuf> = snapshots
                .flatten()
                .map(|s| s.path().join(source.file))
                .filter(complete)
                .collect();
            found.sort();
            if let Some(path) = found.into_iter().next() {
                return Some(path);
            }
        }
    }
    places
        .handy
        .as_ref()
        .map(|h| h.join(source.file))
        .filter(complete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    /// A file of the right size that takes no room on disk.
    fn sparse(path: &Path, bytes: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create(path).unwrap().set_len(bytes).unwrap();
    }

    #[test]
    fn the_catalog_is_consistent() {
        assert_eq!(MODELS[0].id, "parakeet-unified-en-0.6b");
        for (i, (m, s)) in MODELS.iter().zip(&SOURCES).enumerate() {
            assert!(
                s.file.starts_with(m.id) && s.file.ends_with("-Q8_0.gguf"),
                "{}",
                m.id
            );
            assert_eq!(s.repo, format!("handy-computer/{}-gguf", m.id));
            assert_eq!((s.sha256.len(), s.revision.len()), (64, 40));
            assert!(!m.detail.contains('\n') && !m.name.is_empty());
            assert!(MODELS[..i].iter().all(|other| other.id != m.id));
        }
    }

    #[test]
    fn finds_a_complete_model_in_each_place_and_prefers_its_own_folder() {
        let temp = tempfile::tempdir().unwrap();
        let (model, source) = by_id("parakeet-tdt_ctc-110m").unwrap();
        let dir = temp.path().join("own");
        let places = Places {
            hugging_face: Some(temp.path().join("hub")),
            handy: Some(temp.path().join("handy")),
        };
        let find = || find_in(model.id, &dir, &places);
        assert_eq!(find(), None);

        let handy = temp.path().join("handy").join(source.file);
        sparse(&handy, model.bytes);
        assert_eq!(find(), Some(handy));

        let snapshots = temp
            .path()
            .join("hub/models--handy-computer--parakeet-tdt_ctc-110m-gguf/snapshots");
        sparse(&snapshots.join("aaaa").join(source.file), model.bytes - 1);
        std::fs::create_dir_all(snapshots.join("bbbb")).unwrap();
        let cached = snapshots.join("cccc").join(source.file);
        sparse(&cached, model.bytes);
        assert_eq!(find(), Some(cached));

        let own = dir.join(source.file);
        sparse(&own, model.bytes + 1);
        assert_ne!(find(), Some(own.clone()));
        sparse(&own, model.bytes);
        assert_eq!(find(), Some(own));
    }

    #[cfg(unix)]
    #[test]
    fn follows_the_links_of_the_hugging_face_cache() {
        let temp = tempfile::tempdir().unwrap();
        let (model, source) = by_id("parakeet-tdt_ctc-110m").unwrap();
        let repo = temp
            .path()
            .join("models--handy-computer--parakeet-tdt_ctc-110m-gguf");
        let link = repo.join("snapshots/abc").join(source.file);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("../../blobs/1234", &link).unwrap();
        let places = Places {
            hugging_face: Some(temp.path().into()),
            handy: None,
        };
        assert_eq!(
            find_in(model.id, temp.path(), &places),
            None,
            "a link to nothing"
        );
        sparse(&repo.join("blobs/1234"), model.bytes);
        assert_eq!(find_in(model.id, temp.path(), &places), Some(link));
    }

    #[test]
    fn an_unknown_model_is_nowhere() {
        assert_eq!(
            find_in("whisper-9", Path::new("/"), &Places::default()),
            None
        );
        assert_eq!(crate::find("../x", Path::new("/")), None);
    }

    #[test]
    fn the_hugging_face_variables_are_honoured_in_order() {
        let hub = |vars: &[(&str, &str)]| {
            Places::from(|name| vars.iter().find(|(k, _)| *k == name).map(|(_, v)| v.into()))
                .hugging_face
        };
        let mut vars = vec![("HOME", "/h")];
        assert_eq!(hub(&vars), Some("/h/.cache/huggingface/hub".into()));
        vars.push(("XDG_CACHE_HOME", "/x"));
        assert_eq!(hub(&vars), Some("/x/huggingface/hub".into()));
        vars.push(("HF_HOME", "~/hf"));
        assert_eq!(hub(&vars), Some("/h/hf/hub".into()));
        vars.push(("HF_HUB_CACHE", "/c"));
        assert_eq!(hub(&vars), Some("/c".into()));
        assert_eq!(
            hub(&[("HOME", "/h"), ("HF_HUB_CACHE", "")]),
            Some("/h/.cache/huggingface/hub".into())
        );
        assert_eq!(hub(&[]), None);
    }
}
