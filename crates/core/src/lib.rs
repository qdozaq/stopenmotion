//! The project model and its maths. No UI, camera or video code lives here.

pub mod angles;
pub mod animate;
pub mod even;
pub mod guide;
pub mod holds;
pub mod onion;
pub mod overlay;
pub mod pt;
pub mod project;
pub mod rows;
pub mod sketch;
pub mod store;

pub use angles::{Angle, Pictures};
pub use animate::{Interpolation, KeyRef, Keyframe, Keyframes, LayerKeyframes, Property, Value};
pub use guide::{Anchor, Easing, MotionPath};
pub use onion::Onion;
pub use overlay::{Kind, Overlay, Timing};
pub use project::{Frame, Project, Slot, TakenOut};
pub use pt::Pt;
pub use sketch::{SketchLayer, Stroke};
