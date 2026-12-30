//! Flatten a document onto its image (export), with tiny-skia on the CPU.
//!
//! Each annotation is first drawn opaque into its own layer, then composited
//! with its opacity. That keeps a highlighter stroke from darkening where it
//! crosses itself, and matches what the GPUI preview draws.

use image::{RgbaImage, imageops};
use tiny_skia::{
    BlendMode, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint,
    Stroke as SkStroke, Transform,
};

use crate::geometry::{Prim, prims};
use crate::model::{Annotation, DocState, Orient};

/// Apply an orientation to the original image.
pub fn orient_image(img: &RgbaImage, o: Orient) -> RgbaImage {
    let flipped;
    let src = if o.flip {
        flipped = imageops::flip_horizontal(img);
        &flipped
    } else {
        img
    };
    match o.rot % 4 {
        1 => imageops::rotate90(src),
        2 => imageops::rotate180(src),
        3 => imageops::rotate270(src),
        _ => src.clone(),
    }
}

/// The final image: oriented, annotated, cropped.
///
/// Crops before drawing, so pixels outside the crop are never rasterised, and
/// gives each translucent annotation a layer only as large as its bounds.
pub fn flatten(original: &RgbaImage, state: &DocState) -> RgbaImage {
    let oriented;
    let base = if state.orient == Orient::default() {
        original
    } else {
        oriented = orient_image(original, state.orient);
        &oriented
    };
    let (cx, cy, w, h) = match state.crop {
        Some(c) => (c.x, c.y, c.w, c.h),
        None => (0, 0, base.width(), base.height()),
    };
    let cropped = |img: &RgbaImage| {
        if (cx, cy, w, h) == (0, 0, img.width(), img.height()) {
            img.clone()
        } else {
            imageops::crop_imm(img, cx, cy, w, h).to_image()
        }
    };
    if state.annotations.is_empty() {
        return cropped(base);
    }

    let mut canvas = to_pixmap(&cropped(base));
    // Annotations are in oriented-image pixels; the canvas starts at the crop origin.
    let to_canvas = Transform::from_translate(-(cx as f32), -(cy as f32));
    for a in &state.annotations {
        let opacity = a.opacity();
        if opacity >= 1.0 {
            draw(&mut canvas, a, to_canvas);
            continue;
        }
        let Some((bx, by, bw, bh)) = bounds(a, cx as f32, cy as f32, w, h) else { continue };
        let Some(mut layer) = Pixmap::new(bw, bh) else { continue };
        draw(&mut layer, a, Transform::from_translate(-(cx as f32) - bx as f32, -(cy as f32) - by as f32));
        canvas.draw_pixmap(
            bx as i32,
            by as i32,
            layer.as_ref(),
            &PixmapPaint { opacity, blend_mode: BlendMode::SourceOver, ..Default::default() },
            Transform::identity(),
            None,
        );
    }
    from_pixmap(&canvas)
}

/// Pixel bounds of an annotation on a canvas of `w`×`h` whose origin is
/// (`ox`, `oy`) in image space, clipped to the canvas. `None` if it lies outside.
fn bounds(a: &Annotation, ox: f32, oy: f32, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for prim in prims(a) {
        let (points, pad) = match &prim {
            Prim::Polyline { points, width, .. } => (points, width / 2.0 + 2.0),
            Prim::Polygon { points } => (points, 2.0),
        };
        for p in points.iter() {
            x0 = x0.min(p.x - pad);
            y0 = y0.min(p.y - pad);
            x1 = x1.max(p.x + pad);
            y1 = y1.max(p.y + pad);
        }
    }
    let x0 = (x0 - ox).floor().max(0.0);
    let y0 = (y0 - oy).floor().max(0.0);
    let x1 = (x1 - ox).ceil().min(w as f32);
    let y1 = (y1 - oy).ceil().min(h as f32);
    (x1 > x0 && y1 > y0).then_some((x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
}

fn draw(pm: &mut Pixmap, a: &Annotation, t: Transform) {
    let c = a.color();
    let mut paint = Paint::default();
    paint.set_color_rgba8(c.r, c.g, c.b, 255);
    paint.anti_alias = true;

    for prim in prims(a) {
        match prim {
            Prim::Polyline { points, width, closed } => {
                if points.is_empty() {
                    continue;
                }
                if points.len() == 1 {
                    let p = points[0];
                    if let Some(path) = PathBuilder::from_circle(p.x, p.y, width / 2.0) {
                        pm.fill_path(&path, &paint, FillRule::Winding, t, None);
                    }
                    continue;
                }
                let mut pb = PathBuilder::new();
                pb.move_to(points[0].x, points[0].y);
                for p in &points[1..] {
                    pb.line_to(p.x, p.y);
                }
                if closed {
                    pb.close();
                }
                let Some(path) = pb.finish() else { continue };
                let stroke = SkStroke {
                    width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                };
                pm.stroke_path(&path, &paint, &stroke, t, None);
            }
            Prim::Polygon { points } => {
                if points.len() < 3 {
                    continue;
                }
                let mut pb = PathBuilder::new();
                pb.move_to(points[0].x, points[0].y);
                for p in &points[1..] {
                    pb.line_to(p.x, p.y);
                }
                pb.close();
                if let Some(path) = pb.finish() {
                    pm.fill_path(&path, &paint, FillRule::Winding, t, None);
                }
            }
        }
    }
}

fn to_pixmap(img: &RgbaImage) -> Pixmap {
    let (w, h) = img.dimensions();
    let mut pm = Pixmap::new(w, h).expect("non-empty image");
    for (dst, src) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(img.as_raw().as_chunks::<4>().0) {
        let a = src[3] as u32;
        dst[0] = ((src[0] as u32 * a + 127) / 255) as u8;
        dst[1] = ((src[1] as u32 * a + 127) / 255) as u8;
        dst[2] = ((src[2] as u32 * a + 127) / 255) as u8;
        dst[3] = src[3];
    }
    pm
}

fn from_pixmap(pm: &Pixmap) -> RgbaImage {
    let mut out = Vec::with_capacity(pm.data().len());
    for px in pm.pixels() {
        let c = px.demultiply();
        out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    RgbaImage::from_raw(pm.width(), pm.height(), out).expect("size matches")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Document, Pt, RectI, Rgba, Shape, ShapeKind, Stroke, Tool};

    fn white(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255]))
    }

    #[test]
    fn highlighter_self_overlap_is_uniform() {
        let mut doc = Document::default();
        // A loop that crosses its own first segment at (50, 50).
        doc.push(Annotation::Stroke(Stroke {
            tool: Tool::Highlighter,
            color: Rgba::rgb(0xFFD400),
            width: 10.0,
            points: [(10., 50.), (90., 50.), (90., 90.), (50., 90.), (50., 10.)]
                .map(|(x, y)| Pt::new(x, y))
                .to_vec(),
        }));
        let out = flatten(&white(100, 100), doc.state());
        let once = out.get_pixel(30, 50).0;
        let twice = out.get_pixel(50, 50).0;
        assert_eq!(once, twice, "self-overlap must not darken");
        assert_ne!(once, [255, 255, 255, 255]);
    }

    #[test]
    fn cropped_layers_match_uncropped() {
        // Translucent strokes crossing the crop edge, on a non-uniform image: the
        // cropped export must equal the same window of the uncropped export.
        let mut img = white(120, 90);
        for (x, y, p) in img.enumerate_pixels_mut() {
            p.0 = [(x * 2) as u8, (y * 2) as u8, 128, 255];
        }
        let mut doc = Document::default();
        for (i, &(color, y)) in [(0xFFD400, 30.), (0x5CE1E6, 45.)].iter().enumerate() {
            doc.push(Annotation::Stroke(Stroke {
                tool: Tool::Highlighter,
                color: Rgba::rgb(color),
                width: 12.0 + i as f32,
                points: vec![Pt::new(-5., y), Pt::new(60., y + 20.), Pt::new(125., y)],
            }));
        }
        let full = flatten(&img, doc.state());
        let crop = RectI { x: 17, y: 23, w: 70, h: 50 };
        doc.set_crop(Some(crop));
        let part = flatten(&img, doc.state());
        assert_eq!(part.dimensions(), (70, 50));
        let mut touched = 0;
        for (x, y, p) in part.enumerate_pixels() {
            // Layers of different sizes may take different tiny-skia pipelines, so
            // allow a little rounding difference.
            let q = full.get_pixel(x + 17, y + 23);
            let diff = p.0.iter().zip(q.0).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0);
            assert!(diff <= 3, "pixel {x},{y}: {p:?} vs {q:?}");
            touched += usize::from(p != img.get_pixel(x + 17, y + 23));
        }
        assert!(touched > 500, "strokes must be drawn inside the crop");
    }

    #[test]
    fn rotate_then_annotate_then_crop() {
        // 4x2 image, left half red. Rotated CW it is 2x4 with the red on top.
        let mut img = white(4, 2);
        for y in 0..2 {
            for x in 0..2 {
                img.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
            }
        }
        let mut doc = Document::default();
        doc.rotate_cw(4, 2);
        doc.set_crop(Some(RectI { x: 0, y: 0, w: 2, h: 2 }));
        let out = flatten(&img, doc.state());
        assert_eq!(out.dimensions(), (2, 2));
        assert!(out.pixels().all(|p| p.0 == [255, 0, 0, 255]));
    }

    #[test]
    fn shapes_draw() {
        let mut doc = Document::default();
        for kind in [ShapeKind::Line, ShapeKind::Rect, ShapeKind::Ellipse, ShapeKind::Arrow] {
            doc.push(Annotation::Shape(Shape {
                tool: crate::Tool::Pencil, kind,
                color: Rgba::rgb(0x000000),
                width: 4.0,
                a: Pt::new(10.0, 10.0),
                b: Pt::new(90.0, 90.0),
            }));
        }
        let out = flatten(&white(100, 100), doc.state());
        assert_eq!(out.get_pixel(50, 10).0, [0, 0, 0, 255], "rect top edge");
        assert_eq!(out.get_pixel(90, 90).0[0], 0, "arrow tip");
    }
}
