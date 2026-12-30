//! GPU-side image tiles and annotation paths.

use std::sync::Arc;

use gpui::{Hsla, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, Point, RenderImage, StrokeOptions, point, px, rgb};
use image::{Frame, RgbaImage};
use pixust_core::{Annotation, Orient, Pt, geometry::{Prim, prims}, pyramid, render};

/// One GPU-ready tile of one pyramid level, in image pixels.
pub struct GpuTile {
    /// The area this tile covers (clip rect).
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// The padded pixels' rect (1 px of neighbours around the clip rect).
    pub px: f32,
    pub py: f32,
    pub pw: f32,
    pub ph: f32,
    pub image: Arc<RenderImage>,
}

pub struct GpuLevel {
    pub tiles: Vec<GpuTile>,
}

/// The display pyramid, built lazily.
///
/// The halved images are kept un-oriented on the CPU (a third of the
/// original's size). A level's GPU tiles are made the first time a zoom needs
/// that level, for the current orientation, so a fitted 8K image never holds
/// full-size tiles, and rotating only rebuilds the level on screen.
pub struct Pyramid {
    /// Levels 1, 2, ... of the original, un-oriented. Level 0 is the original.
    mips: Vec<RgbaImage>,
    /// GPU tiles per level, for `orient`.
    gpu: Vec<Option<GpuLevel>>,
    orient: Orient,
}

impl Pyramid {
    pub fn new(original: &RgbaImage) -> Self {
        Self::with_mips(pyramid::mips(original))
    }

    /// From levels already made (off the UI thread) by `pyramid::mips`.
    pub fn with_mips(mips: Vec<RgbaImage>) -> Self {
        let gpu = (0..=mips.len()).map(|_| None).collect();
        Self { mips, gpu, orient: Orient::default() }
    }

    /// The coarsest level that is never magnified at this zoom.
    pub fn pick(&self, device_zoom: f32) -> usize {
        (0..self.gpu.len()).rev().find(|&i| device_zoom * (1u32 << i) as f32 <= 1.0 + 1e-3).unwrap_or(0)
    }

    /// Switch orientation. Returns the tiles built for the old one, to release.
    pub fn set_orient(&mut self, o: Orient) -> Vec<Arc<RenderImage>> {
        if o == self.orient {
            return Vec::new();
        }
        self.orient = o;
        self.gpu.iter_mut().filter_map(Option::take).flat_map(GpuLevel::into_images).collect()
    }

    /// Level `i`'s tiles, built now if needed. `original` is level 0.
    pub fn level(&mut self, i: usize, original: &RgbaImage) -> &GpuLevel {
        let (mips, orient) = (&self.mips, self.orient);
        self.gpu[i].get_or_insert_with(|| {
            let src = if i == 0 { original } else { &mips[i - 1] };
            let tiles = if orient == Orient::default() {
                pyramid::tile(src)
            } else {
                pyramid::tile(&render::orient_image(src, orient))
            };
            gpu_level(1 << i, tiles)
        })
    }

    pub fn into_images(self) -> impl Iterator<Item = Arc<RenderImage>> {
        self.gpu.into_iter().flatten().flat_map(GpuLevel::into_images)
    }
}

impl GpuLevel {
    fn into_images(self) -> impl Iterator<Item = Arc<RenderImage>> {
        self.tiles.into_iter().map(|t| t.image)
    }
}

fn gpu_level(scale: u32, tiles: Vec<pyramid::Tile>) -> GpuLevel {
    let s = scale as f32;
    GpuLevel {
        tiles: tiles
            .into_iter()
            .map(|t| GpuTile {
                x: t.x as f32 * s,
                y: t.y as f32 * s,
                w: t.w as f32 * s,
                h: t.h as f32 * s,
                px: t.px as f32 * s,
                py: t.py as f32 * s,
                pw: t.pixels.width() as f32 * s,
                ph: t.pixels.height() as f32 * s,
                image: Arc::new(RenderImage::new(vec![Frame::new(to_bgra(t.pixels))])),
            })
            .collect(),
    }
}

/// RGBA -> BGRA in place (GPUI's RenderImage is BGRA).
pub fn to_bgra(mut img: RgbaImage) -> RgbaImage {
    for px in img.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    img
}

/// GPUI paths for one annotation, in window coordinates.
pub fn annotation_paths(
    a: &Annotation,
    zoom: f32,
    to_screen: &dyn Fn(Pt) -> Point<Pixels>,
) -> Vec<(gpui::Path, Hsla)> {
    let color = Hsla::from(rgb(a.color().to_hex())).opacity(a.opacity());
    prims(a).into_iter().filter_map(|p| prim_path(&p, zoom, to_screen).map(|path| (path, color))).collect()
}

fn prim_path(p: &Prim, zoom: f32, to_screen: &dyn Fn(Pt) -> Point<Pixels>) -> Option<gpui::Path> {
    match p {
        Prim::Polyline { points, width, closed } => polyline_path(points, *width, *closed, zoom, to_screen),
        Prim::Polygon { points } => {
            if points.len() < 3 {
                return None;
            }
            let mut b = PathBuilder::fill();
            b.move_to(to_screen(points[0]));
            for q in &points[1..] {
                b.line_to(to_screen(*q));
            }
            b.close();
            b.build().ok()
        }
    }
}

/// A round-capped polyline (a dot for one point), straight from the points:
/// the stroke being drawn is built from its own buffer, not a copy.
pub fn polyline_path(
    points: &[Pt],
    width: f32,
    closed: bool,
    zoom: f32,
    to_screen: &dyn Fn(Pt) -> Point<Pixels>,
) -> Option<gpui::Path> {
    let w = (width * zoom).max(0.75);
    match points.len() {
        0 => None,
        1 => {
            let c = to_screen(points[0]);
            let r = px(w / 2.0);
            let mut b = PathBuilder::fill();
            b.move_to(point(c.x + r, c.y));
            b.arc_to(point(r, r), px(0.), false, false, point(c.x - r, c.y));
            b.arc_to(point(r, r), px(0.), false, false, point(c.x + r, c.y));
            b.close();
            b.build().ok()
        }
        _ => {
            let mut b = PathBuilder::stroke(px(w)).with_style(PathStyle::Stroke(StrokeOptions {
                line_width: w,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                miter_limit: 4.0,
            }));
            b.move_to(to_screen(points[0]));
            for q in &points[1..] {
                b.line_to(to_screen(*q));
            }
            if closed {
                b.close();
            }
            b.build().ok()
        }
    }
}
