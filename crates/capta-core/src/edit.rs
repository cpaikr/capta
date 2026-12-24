//! Editing an image: what it consists of, how it changes, and undo. Nothing
//! here draws or knows about a window.

mod document;
mod editor;
mod line;
mod snap;

pub use document::{
    Axis, Color, Cover, Document, GAP, ImageId, Item, Label, MAX_LINE, Mark, PADDING, Picture, Shape, Style, TEAR,
    round, span,
};
pub use editor::{Editor, Grip, Look, Looks, Pointer, RED, Tool, YELLOW};
pub use line::{Bend, Line};
pub use snap::Guide;
