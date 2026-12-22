//! Icons compiled into the binary.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub struct Assets;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        fn icon_bytes(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("icons/", $name, ".svg") => Some(include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}

icons!["arrow", "back", "capture", "check", "chevron-down", "close", "copy", "crop", "ellipse", "flip", "hand", "highlighter-tip", "highlighter", "line", "next", "open", "pencil-tip", "pencil", "prev", "rect", "redo", "rotate-ccw", "rotate-cw", "save", "settings", "undo", ];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(icon_bytes(path).map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// Path of a bundled icon.
pub fn icon(name: &str) -> SharedString {
    format!("icons/{name}.svg").into()
}
