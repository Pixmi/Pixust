//! SVG files, drawn once into pixels: the editor works on pixels, so an SVG
//! is opened like a photo and saved as one of the raster formats.

use std::{
    path::Path,
    sync::{Arc, LazyLock},
};

use image::RgbaImage;
use resvg::{tiny_skia, usvg};

/// Small drawings (icons) are drawn at least this large on their longer side,
/// so that they are not a blur when zoomed in or converted.
const MIN_SIDE: f32 = 1024.0;
/// And at most this large, whatever size the file claims.
const MAX_SIDE: f32 = 8192.0;
/// Refuse files beyond this before parsing them.
const MAX_BYTES: u64 = 64 << 20;

/// System fonts, found once and only for a drawing with text: finding them
/// takes a moment.
static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    Arc::new(db)
});

/// Windows' own fonts for characters the chosen font lacks (CJK above all),
/// tried before any other font that has them: usvg would take the first such
/// font it finds, and when that font has every character of the line, it is
/// used for the whole line, Latin letters too. A font tried here that lacks
/// the character is simply passed over: usvg asks again without it.
const FALLBACKS: &[&str] = &[
    "Microsoft JhengHei UI",
    "Microsoft YaHei UI",
    "Yu Gothic UI",
    "Malgun Gothic",
    "Nirmala UI",
    "Segoe UI Symbol",
    "Segoe UI Emoji",
];

fn fallback(c: char, used: &[usvg::fontdb::ID], db: &mut Arc<usvg::fontdb::Database>) -> Option<usvg::fontdb::ID> {
    let base = used.first().and_then(|id| db.face(*id));
    let (weight, style) = base.map_or((Default::default(), Default::default()), |f| (f.weight, f.style));
    let preferred = FALLBACKS.iter().find_map(|name| {
        let q = usvg::fontdb::Query {
            families: &[usvg::fontdb::Family::Name(name)],
            weight,
            style,
            ..Default::default()
        };
        db.query(&q).filter(|id| !used.contains(id))
    });
    preferred.or_else(|| (usvg::FontResolver::default_fallback_selector())(c, used, db))
}

pub fn decode(path: &Path) -> Result<RgbaImage, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err(format!("{} MB: too large for an SVG", size >> 20));
    }
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    decode_bytes(&data)
}

/// Most an .svgz may unpack to: a small file can unpack to gigabytes.
const MAX_UNPACKED: u64 = 256 << 20;

pub fn decode_bytes(data: &[u8]) -> Result<RgbaImage, String> {
    if data.starts_with(&[0x1f, 0x8b]) {
        use std::io::Read;
        let mut text = Vec::new();
        flate2::read::GzDecoder::new(data)
            .take(MAX_UNPACKED + 1)
            .read_to_end(&mut text)
            .map_err(|e| e.to_string())?;
        if text.len() as u64 > MAX_UNPACKED {
            return Err(format!("unpacks to over {} MB: too large for an SVG", MAX_UNPACKED >> 20));
        }
        return decode_bytes(&text);
    }
    // Compressed files (.svgz) may have text too; we cannot tell unpacked.
    let has_text = data.starts_with(&[0x1f, 0x8b]) || data.windows(5).any(|w| w == b"<text");
    let opt = usvg::Options {
        fontdb: if has_text { FONTS.clone() } else { Arc::default() },
        font_family: "Segoe UI".into(),
        // Pictures embedded as data: URLs only. Others would read files the
        // drawing names, or pass for missing in other viewers anyway.
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        font_resolver: usvg::FontResolver {
            select_font: usvg::FontResolver::default_font_selector(),
            select_fallback: Box::new(fallback),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(data, &opt).map_err(|e| e.to_string())?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let long = w.max(h);
    let scale = (MIN_SIDE / long).max(1.0).min(MAX_SIDE / long);
    let (pw, ph) = ((w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32);
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph).ok_or("empty drawing")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(pw as f32 / w, ph as f32 / h), &mut pixmap.as_mut());
    let mut out = RgbaImage::new(pw, ph);
    for (o, p) in out.pixels_mut().zip(pixmap.pixels()) {
        let c = p.demultiply();
        o.0 = [c.red(), c.green(), c.blue(), c.alpha()];
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_drawing_is_scaled_up_sharply() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="12">
            <rect width="12" height="12" fill="#ff0000"/></svg>"##;
        let img = decode_bytes(svg).unwrap();
        assert_eq!(img.dimensions(), (1024, 512));
        assert_eq!(img.get_pixel(100, 100).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(900, 100).0[3], 0, "outside the shape stays transparent");
    }

    #[test]
    fn huge_size_is_capped() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1000000" height="10"/>"#;
        assert_eq!(decode_bytes(svg).unwrap().width(), MAX_SIDE as u32);
    }

    #[test]
    fn external_files_are_not_read() {
        let dir = std::env::temp_dir().join("pixust-svg-test");
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("pixel.png");
        RgbaImage::from_pixel(1, 1, image::Rgba([0, 255, 0, 255])).save(&png).unwrap();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="1024" height="1024">
            <image width="1024" height="1024" xlink:href="{}"/></svg>"#,
            png.display()
        );
        assert_eq!(decode_bytes(svg.as_bytes()).unwrap().get_pixel(512, 512).0[3], 0);
    }

    #[test]
    fn broken_file_is_an_error() {
        assert!(decode_bytes(b"<svg").is_err());
    }
}

