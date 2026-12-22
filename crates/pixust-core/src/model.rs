//! Annotation model. All coordinates are in **image pixel space of the
//! current orientation**, so they survive zooming and panning; rotating or
//! flipping transforms them along with the image.

use std::sync::Arc;

/// A point in image pixel coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(hex: u32) -> Self {
        Self { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8, a: 255 }
    }

    pub fn to_hex(self) -> u32 {
        (self.r as u32) << 16 | (self.g as u32) << 8 | self.b as u32
    }
}

/// Freehand tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Pencil,
    Highlighter,
}

impl Tool {
    /// Opacity a whole stroke of this tool is composited with. A stroke is
    /// always rendered as one opaque shape first, so self-overlaps never
    /// darken; only then is this opacity applied.
    pub fn layer_opacity(self) -> f32 {
        match self {
            Tool::Pencil => 1.0,
            Tool::Highlighter => 0.4,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub tool: Tool,
    pub color: Rgba,
    /// Width in image pixels.
    pub width: f32,
    pub points: Vec<Pt>,
}

impl Stroke {
    /// Add a point, skipping ones too close to the last to matter.
    pub fn push(&mut self, p: Pt) {
        if let Some(last) = self.points.last() {
            let (dx, dy) = (p.x - last.x, p.y - last.y);
            if dx * dx + dy * dy < 0.25 {
                return;
            }
        }
        self.points.push(p);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShapeKind {
    Line,
    Rect,
    Ellipse,
    Arrow,
}

/// A geometric shape between two points (`a` = where the drag started).
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub kind: ShapeKind,
    /// The pen it is drawn with: a highlighter shape is translucent.
    pub tool: Tool,
    pub color: Rgba,
    pub width: f32,
    pub a: Pt,
    pub b: Pt,
}

impl Shape {
    /// Shift-constrain: square / circle, or 45° steps for lines and arrows.
    pub fn constrain(kind: ShapeKind, a: Pt, b: Pt) -> Pt {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        match kind {
            ShapeKind::Rect | ShapeKind::Ellipse => {
                let s = dx.abs().max(dy.abs());
                Pt::new(a.x + s * dx.signum(), a.y + s * dy.signum())
            }
            ShapeKind::Line | ShapeKind::Arrow => {
                let len = (dx * dx + dy * dy).sqrt();
                let step = std::f32::consts::FRAC_PI_4;
                let ang = (dy.atan2(dx) / step).round() * step;
                Pt::new(a.x + len * ang.cos(), a.y + len * ang.sin())
            }
        }
    }
}

/// A single annotation.
#[derive(Clone, Debug, PartialEq)]
pub enum Annotation {
    Stroke(Stroke),
    Shape(Shape),
}

impl Annotation {
    pub fn opacity(&self) -> f32 {
        match self {
            Annotation::Stroke(s) => s.tool.layer_opacity(),
            Annotation::Shape(s) => s.tool.layer_opacity(),
        }
    }

    pub fn color(&self) -> Rgba {
        match self {
            Annotation::Stroke(s) => s.color,
            Annotation::Shape(s) => s.color,
        }
    }

    pub fn translated(&self, dx: f32, dy: f32) -> Self {
        let mut a = self.clone();
        a.map(|p| Pt::new(p.x + dx, p.y + dy));
        a
    }

    fn map(&mut self, f: impl Fn(Pt) -> Pt) {
        match self {
            Annotation::Stroke(s) => s.points.iter_mut().for_each(|p| *p = f(*p)),
            Annotation::Shape(s) => {
                s.a = f(s.a);
                s.b = f(s.b);
            }
        }
    }
}

/// Integer rectangle in image pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectI {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl RectI {
    /// Normalized rectangle spanned by two points, clamped to the image.
    pub fn from_points(a: Pt, b: Pt, img_w: u32, img_h: u32) -> Option<Self> {
        let cl = |v: f32, max: u32| v.round().clamp(0.0, max as f32) as u32;
        let (x0, x1) = (cl(a.x.min(b.x), img_w), cl(a.x.max(b.x), img_w));
        let (y0, y1) = (cl(a.y.min(b.y), img_h), cl(a.y.max(b.y), img_h));
        (x1 > x0 && y1 > y0).then_some(Self { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
    }
}

/// Orientation of the original image: flip horizontally (if `flip`), then
/// rotate `rot` quarter turns clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Orient {
    pub rot: u8,
    pub flip: bool,
}

/// Everything that can be undone.
///
/// Annotations are shared between snapshots (`Arc`): an undo snapshot copies
/// pointers, never points. Edits that change existing annotations (rotate,
/// flip) copy them on write.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocState {
    pub annotations: Vec<Arc<Annotation>>,
    /// Crop in the oriented image's pixels. `None` = whole image.
    pub crop: Option<RectI>,
    pub orient: Orient,
}

/// The editable document with snapshot undo/redo. Snapshots are small: the
/// image itself never changes, only this vector data does.
#[derive(Default, Debug)]
pub struct Document {
    state: DocState,
    undo: Vec<DocState>,
    redo: Vec<DocState>,
    /// Bumped on every change, so renderers can cache.
    revision: u64,
    /// Revision and state at the last save.
    saved_revision: u64,
    saved_state: DocState,
    /// What the opened file shows: the untouched image until it is overwritten.
    file_state: DocState,
}

impl Document {
    pub fn state(&self) -> &DocState {
        &self.state
    }

    pub fn annotations(&self) -> &[Arc<Annotation>] {
        &self.state.annotations
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// There are edits that no file has.
    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision && self.state != self.saved_state && self.differs_from_file()
    }

    /// Saving over the opened file would change it.
    pub fn differs_from_file(&self) -> bool {
        self.state != self.file_state
    }

    /// The current state was written to a file; `overwrote`: the opened one.
    pub fn mark_saved(&mut self, overwrote: bool) {
        self.saved_revision = self.revision;
        self.saved_state = self.state.clone();
        if overwrote {
            self.file_state = self.state.clone();
        }
    }

    fn edit(&mut self, f: impl FnOnce(&mut DocState)) {
        self.undo.push(self.state.clone());
        self.redo.clear();
        f(&mut self.state);
        self.revision += 1;
    }

    pub fn push(&mut self, a: Annotation) {
        self.edit(|s| s.annotations.push(Arc::new(a)));
    }

    /// Swap annotation `i` for another, keeping its place in the stack.
    pub fn replace(&mut self, i: usize, a: Annotation) {
        if i < self.state.annotations.len() {
            self.edit(|s| s.annotations[i] = Arc::new(a));
        }
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.state.annotations.len() {
            self.edit(|s| {
                s.annotations.remove(i);
            });
        }
    }

    pub fn set_crop(&mut self, crop: Option<RectI>) {
        if self.state.crop != crop {
            self.edit(|s| s.crop = crop);
        }
    }

    /// Rotate 90° clockwise. `w`, `h`: oriented image size before rotating.
    pub fn rotate_cw(&mut self, _w: u32, h: u32) {
        self.edit(|s| {
            let hf = h as f32;
            s.annotations.iter_mut().for_each(|a| Arc::make_mut(a).map(|p| Pt::new(hf - p.y, p.x)));
            s.crop = s.crop.map(|c| RectI { x: h - c.y - c.h, y: c.x, w: c.h, h: c.w });
            s.orient.rot = (s.orient.rot + 1) % 4;
        });
    }

    /// Rotate 90° counter-clockwise.
    pub fn rotate_ccw(&mut self, w: u32, _h: u32) {
        self.edit(|s| {
            let wf = w as f32;
            s.annotations.iter_mut().for_each(|a| Arc::make_mut(a).map(|p| Pt::new(p.y, wf - p.x)));
            s.crop = s.crop.map(|c| RectI { x: c.y, y: w - c.x - c.w, w: c.h, h: c.w });
            s.orient.rot = (s.orient.rot + 3) % 4;
        });
    }

    /// Mirror left-right.
    pub fn flip_h(&mut self, w: u32) {
        self.edit(|s| {
            let wf = w as f32;
            s.annotations.iter_mut().for_each(|a| Arc::make_mut(a).map(|p| Pt::new(wf - p.x, p.y)));
            s.crop = s.crop.map(|c| RectI { x: w - c.x - c.w, ..c });
            // F ∘ R^r ∘ F^f = R^-r ∘ F^(f+1)
            s.orient = Orient { rot: (4 - s.orient.rot) % 4, flip: !s.orient.flip };
        });
    }

    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(prev) => {
                self.redo.push(std::mem::replace(&mut self.state, prev));
                self.revision += 1;
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(&mut self.state, next));
                self.revision += 1;
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> Annotation {
        Annotation::Stroke(Stroke { tool: Tool::Pencil, color: Rgba::rgb(0), width: 1.0, points: vec![] })
    }

    #[test]
    fn snapshots_share_annotations() {
        let mut d = Document::default();
        d.push(s());
        d.push(s());
        // The snapshot before the second push holds the same first annotation.
        assert!(Arc::ptr_eq(&d.undo[1].annotations[0], &d.state.annotations[0]));
        // Rotating copies on write: the snapshot keeps the unrotated one.
        d.rotate_cw(10, 10);
        assert!(!Arc::ptr_eq(&d.undo[2].annotations[0], &d.state.annotations[0]));
    }

    #[test]
    fn dirty_tracks_files() {
        let mut d = Document::default();
        assert!(!d.is_dirty());
        d.push(s());
        assert!(d.is_dirty());
        d.mark_saved(false); // a copy: the original still exists
        assert!(!d.is_dirty());
        d.undo();
        assert!(!d.is_dirty(), "back to the untouched original");
        d.redo();
        assert!(!d.is_dirty(), "back to the saved copy");
        d.mark_saved(true);
        d.undo();
        assert!(d.is_dirty(), "the original was replaced: undoing is a change");
    }

    #[test]
    fn replace_and_remove_undo() {
        let mut d = Document::default();
        d.push(s());
        let moved = d.annotations()[0].translated(1.0, 1.0);
        d.replace(0, moved);
        d.remove(0);
        assert!(d.annotations().is_empty());
        d.undo();
        d.undo();
        assert_eq!(*d.annotations()[0], s());
    }

    #[test]
    fn undo_redo() {
        let mut d = Document::default();
        d.push(s());
        d.push(s());
        assert!(d.undo());
        assert_eq!(d.annotations().len(), 1);
        assert!(d.redo());
        assert_eq!(d.annotations().len(), 2);
        d.undo();
        d.push(s());
        assert!(!d.can_redo(), "a new edit clears redo");
    }

    #[test]
    fn rotate_and_flip_roundtrip() {
        let mut d = Document::default();
        d.push(Annotation::Shape(Shape {
            kind: ShapeKind::Line,
            tool: Tool::Pencil,
            color: Rgba::rgb(0),
            width: 1.0,
            a: Pt::new(10.0, 20.0),
            b: Pt::new(30.0, 5.0),
        }));
        d.set_crop(Some(RectI { x: 5, y: 2, w: 40, h: 30 }));
        let before = d.state().clone();
        // 100x60 image
        d.rotate_cw(100, 60);
        assert_eq!(d.state().crop, Some(RectI { x: 28, y: 5, w: 30, h: 40 }));
        d.rotate_ccw(60, 100);
        assert_eq!(d.state(), &before);
        d.flip_h(100);
        d.flip_h(100);
        assert_eq!(d.state().annotations, before.annotations);
        assert_eq!(d.state().orient, Orient::default());
    }

    #[test]
    fn constrain() {
        let p = Shape::constrain(ShapeKind::Rect, Pt::new(0., 0.), Pt::new(10., -4.));
        assert_eq!(p, Pt::new(10., -10.));
        let p = Shape::constrain(ShapeKind::Line, Pt::new(0., 0.), Pt::new(10., 1.));
        assert!((p.y).abs() < 1e-4);
    }
}
