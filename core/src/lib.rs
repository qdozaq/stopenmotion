//! stopenmotion core: pure domain logic, no UI dependencies.
//!
//! The UI (Tauri app) is a thin layer over this crate. Every mutation goes
//! through [`project::Project::apply`] so that any state can be reconstructed
//! by replaying the JSONL event log (see [`events`]).

pub mod capture;
pub mod events;
pub mod export;
pub mod guides;
pub mod project;

/// Crate-wide error type.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("index {index} out of range")]
    IndexOutOfRange { index: usize },
    #[error("camera error: {0}")]
    Camera(String),
    #[error("export error: {0}")]
    Export(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;


pub use project::{GuideLine, OnionSkinConfig, Project, SpacingFn, VideoOverlay};