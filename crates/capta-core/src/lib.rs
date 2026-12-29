//! Capture and editing rules that do not need Windows, so they can be tested
//! without a desktop. See `ARCHITECTURE.md` for what belongs here.

#![forbid(unsafe_code)]

pub mod capture;
pub mod dib;
pub mod edit;
pub mod geom;
pub mod highlight;
pub mod image;
pub mod input;
pub mod marks;
pub mod preview;
pub mod scroll;
pub mod settings;
pub mod shortcuts;
pub mod toolbar;
pub mod updates;
