//! Tool styles: palettes, widths and the current choice of each tool.

use pixust_core::{ShapeKind, Tool as PenKind};

/// Colours and widths offered by one tool's menu.
pub struct Spec {
    pub palette: &'static [u32],
    /// On-screen widths in logical pixels at the moment of drawing.
    pub widths: &'static [f32],
}

pub const PENCIL: Spec = Spec {
    palette: &[0x1C1C1C, 0xFFFFFF, 0xE5484D, 0xF76B15, 0xFFD400, 0x30A46C, 0x3E8EF7, 0x8E4EC6],
    widths: &[2.0, 4.0, 8.0, 14.0],
};

pub const HIGHLIGHTER: Spec = Spec {
    palette: &[0xFFE629, 0x7EE787, 0x5CE1E6, 0xFF8FC7, 0xFFB224, 0xB69CFF],
    widths: &[10.0, 18.0, 28.0, 40.0],
};

/// Shapes share the pencil palette, with thinner choices.
pub const SHAPE: Spec = Spec { palette: PENCIL.palette, widths: &[2.0, 3.0, 5.0, 8.0] };

/// Shape kinds and their icons. Labels are in `i18n`.
pub const SHAPE_KINDS: [(ShapeKind, &str); 4] =
    [(ShapeKind::Line, "line"), (ShapeKind::Rect, "rect"), (ShapeKind::Ellipse, "ellipse"), (ShapeKind::Arrow, "arrow")];

pub fn shape_icon(kind: ShapeKind) -> &'static str {
    SHAPE_KINDS.iter().find(|k| k.0 == kind).map(|k| k.1).unwrap_or("rect")
}

/// Current colour and width of one tool. Each tool remembers its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub color: u32,
    pub width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Styles {
    pub pencil: Style,
    pub highlighter: Style,
    pub shape: Style,
    pub shape_kind: ShapeKind,
}

impl Default for Styles {
    fn default() -> Self {
        Self {
            pencil: Style { color: 0xE5484D, width: 4.0 },
            highlighter: Style { color: 0xFFE629, width: 18.0 },
            shape: Style { color: 0xE5484D, width: 3.0 },
            shape_kind: ShapeKind::Rect,
        }
    }
}

/// The active tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveTool {
    /// Look around: dragging pans, or moves the annotation under the pointer.
    Hand,
    Pen(PenKind),
    Shape,
    Crop,
}

/// Which tool menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    Pencil,
    Highlighter,
    Shape,
    Save,
}

impl Menu {
    pub fn spec(self) -> &'static Spec {
        match self {
            Menu::Pencil => &PENCIL,
            Menu::Highlighter => &HIGHLIGHTER,
            Menu::Shape | Menu::Save => &SHAPE,
        }
    }
}

impl Styles {
    pub fn get(&self, m: Menu) -> Style {
        match m {
            Menu::Pencil => self.pencil,
            Menu::Highlighter => self.highlighter,
            Menu::Shape | Menu::Save => self.shape,
        }
    }

    pub fn get_mut(&mut self, m: Menu) -> &mut Style {
        match m {
            Menu::Pencil => &mut self.pencil,
            Menu::Highlighter => &mut self.highlighter,
            Menu::Shape | Menu::Save => &mut self.shape,
        }
    }

    pub fn pen(&self, k: PenKind) -> Style {
        match k {
            PenKind::Pencil => self.pencil,
            PenKind::Highlighter => self.highlighter,
        }
    }
}
