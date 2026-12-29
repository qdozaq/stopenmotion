//! The project model and its maths. No UI, camera or video code lives here.

pub mod angles;
pub mod even;
pub mod guide;
pub mod holds;
pub mod onion;
pub mod overlay;
pub mod pt;
pub mod project;
pub mod rows;
pub mod store;
pub mod words;

pub use angles::{Angle, Pictures};
pub use guide::{Anchor, Easing, Guide};
pub use onion::Onion;
pub use overlay::{Kind, Overlay, Timing};
pub use project::{Frame, Project, Slot, TakenOut};
pub use pt::Pt;
pub use words::Words;
