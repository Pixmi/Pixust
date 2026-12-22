//! Opening any supported file: our own decoders first, Windows' for the rest.

use std::path::Path;

use pixust_core::files::{self, Metadata, Opened};
use pixust_win::{dialog::Filter, settings::EditOptions, wic};

use crate::{i18n::Strings, vector};

pub fn open(path: &Path, tr: &Strings) -> Result<Opened, String> {
    if files::VECTOR_EXTS.contains(&files::ext_of(path).as_str()) {
        return vector::decode(path).map(|image| Opened { image, meta: Metadata::default(), animation: None });
    }
    let ours = if files::SYSTEM_EXTS.contains(&files::ext_of(path).as_str()) {
        None
    } else {
        match files::open(path) {
            Ok(o) => return Ok(o),
            Err(e) => Some(e.to_string()),
        }
    };
    // Also the second chance for a HEIC named .jpg, or a variant of a format
    // that our decoder does not know.
    match wic::decode(path) {
        Ok(image) => Ok(Opened { image, meta: Metadata::default(), animation: None }),
        Err(e) => Err(match (ours, e) {
            (Some(e), _) => e,
            (None, wic::Error::NoCodec) => tr.codec_missing.into(),
            (None, wic::Error::Other(e)) => e,
        }),
    }
}

pub fn save_options(o: &EditOptions) -> files::SaveOptions {
    files::SaveOptions { jpeg_quality: o.jpeg_quality, webp_quality: o.webp_lossy.then_some(o.webp_quality) }
}

/// Ask for images to open, in the system's dialog listing only what Pixust
/// opens (or, by choice, every file). Empty: cancelled.
pub fn ask_images(window: &gpui::Window, cx: &gpui::App, title: &'static str, multiple: bool) -> gpui::Task<Vec<std::path::PathBuf>> {
    let owner = crate::ui::hwnd(window);
    let t = crate::i18n::tr(cx);
    let (images, all) = (t.filter_images, t.filter_all);
    gpui::AppContext::background_spawn(cx, async move {
        let exts: Vec<&str> =
            files::OPEN_EXTS.iter().chain(files::SYSTEM_EXTS).chain(files::VECTOR_EXTS).copied().collect();
        let filters = [Filter { name: images, exts: &exts }, Filter { name: all, exts: &[] }];
        pixust_win::dialog::open_files(owner, title, &filters, multiple)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_extension_is_registered() {
        let mut ours: Vec<_> = files::OPEN_EXTS.iter().chain(files::SYSTEM_EXTS).chain(files::VECTOR_EXTS).collect();
        let mut registered: Vec<_> = pixust_win::assoc::EXTS.iter().collect();
        ours.sort();
        registered.sort();
        assert_eq!(ours, registered);
    }

    /// `PIXUST_TEST_IMAGES`: a folder of files to open, for formats we cannot
    /// write ourselves.
    #[test]
    fn opens_sample_files() {
        let Some(dir) = std::env::var_os("PIXUST_TEST_IMAGES") else { return };
        let tr = crate::i18n::strings(pixust_win::settings::Lang::En);
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            match open(&p, tr) {
                Ok(o) => println!(
                    "{}: {:?}, top left {:?}, animated {}",
                    p.display(),
                    o.image.dimensions(),
                    o.image.get_pixel(0, 0).0,
                    o.animation.is_some()
                ),
                Err(e) => println!("{}: FAILED {e}", p.display()),
            }
        }
    }
}
