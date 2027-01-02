//! stopenmotion: everything but `main`.
//!
//! The UI, the control API and tests all change the app the same way: by sending an
//! [`action::Action`] to the [`engine::Engine`], which logs it. See README.md.

pub mod action;
pub mod agent;
mod compose;
pub mod control;
pub mod engine;
pub mod files;
pub mod films;
pub mod headless;
pub mod images;
pub mod log;
pub mod panels;
pub mod settings;
pub mod share;
pub mod shortcuts;
pub mod sim;
pub mod sound;
pub mod ui;
