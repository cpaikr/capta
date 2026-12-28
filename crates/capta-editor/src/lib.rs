//! capta's image editor: drawing an edited image, the window to edit it in,
//! and the library of saved captures. Nothing here needs Windows; see
//! `ARCHITECTURE.md`.

#![forbid(unsafe_code)]

mod bars;
mod draw;
pub mod files;
mod host;
mod icons;
pub mod language;
pub mod library;
mod marks;
mod overlay;
mod preferences;
#[cfg(test)]
mod scratch;
mod storage;
mod strip;
mod text;
mod theme;
mod view;
mod window;
mod writing;

pub use host::{Ask, Host, Open, Pasted};
pub use window::{Start, Window, run};
