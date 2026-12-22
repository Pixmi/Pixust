//! Pixust core: the annotation model, view math, image pyramid, file I/O and
//! export. Nothing in here depends on a GUI framework.

pub mod files;
pub mod geometry;
pub mod hit;
pub mod model;
pub mod pyramid;
pub mod recognize;
pub mod render;
pub mod view;

pub use model::{Annotation, DocState, Document, Orient, Pt, RectI, Rgba, Shape, ShapeKind, Stroke, Tool};
pub use view::View;
